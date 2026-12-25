//! *Resize* (`edit::resize_layer`, `edit::resize_selection`) from every handle, with
//! and without the aspect lock and Alt, on layers turned, flipped and skewed, nested
//! in transformed groups, and on groups of such layers. Each result is checked
//! against what a resize promises rather than a stored answer: every point the layer
//! draws moves by the one map the handle drag names — the box's scale about the held
//! handle or the centre, in the box's own axes — so the held side stays put, the
//! dragged one reaches the pointer, a drag past the anchor mirrors, and children
//! follow their group. Stroke widths are left alone, and nothing goes non-finite. A
//! drop on or near the anchor leaves a layer a later drag can grow back.

use mastik_core::edit::{Handle, Resize, SelectionBox, resize_layer, resize_selection};
use mastik_core::item::keyed_by_position;
use mastik_core::kurbo::{Affine, BezPath, Point, Rect, Size, Vec2};
use mastik_core::{
    Brush, Document, IdSource, NodeId, NodeKind, Operation, Resolved, Stroke, Transaction,
};

/// How far a point may land from where the map puts it.
const EPS: f64 = 1e-6;

const HANDLES: [Handle; 8] = [
    Handle::TopLeft,
    Handle::Top,
    Handle::TopRight,
    Handle::Right,
    Handle::BottomRight,
    Handle::Bottom,
    Handle::BottomLeft,
    Handle::Left,
];

/// A deterministic generator, so a failure names a seed that reproduces it.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

fn path_kind(svg: &str) -> NodeKind {
    NodeKind::Path {
        path: BezPath::from_svg(svg).unwrap(),
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: mastik_core::symmetry::PathMirror::NONE,
    }
}

fn rect_kind(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    }
}

/// A layer the suite resizes: a leaf kind, or a group of children each with its own
/// transform.
#[derive(Clone)]
enum Subject {
    Leaf(NodeKind),
    Group(Vec<(NodeKind, Affine)>),
}

fn subjects() -> Vec<(&'static str, Subject)> {
    vec![
        ("rect", Subject::Leaf(rect_kind(80.0, 50.0))),
        (
            "ellipse",
            Subject::Leaf(NodeKind::Ellipse {
                size: Size::new(60.0, 90.0),
                arc: Default::default(),
            }),
        ),
        (
            "path off its origin",
            Subject::Leaf(path_kind("M20,10 L90,25 L40,70 Z")),
        ),
        (
            "curved path",
            Subject::Leaf(path_kind(
                "M-30,0 C-30,-40 50,-40 50,0 C50,30 -10,60 -30,0 Z",
            )),
        ),
        (
            "group",
            Subject::Group(vec![
                (
                    rect_kind(40.0, 30.0),
                    Affine::translate((10.0, 5.0)) * Affine::rotate(0.4),
                ),
                (
                    path_kind("M0,0 L30,10 L5,40 Z"),
                    Affine::translate((60.0, 20.0)),
                ),
                (
                    NodeKind::Ellipse {
                        size: Size::new(20.0, 12.0),
                        arc: Default::default(),
                    },
                    Affine::translate((30.0, 60.0)) * Affine::FLIP_X * Affine::rotate(-0.7),
                ),
            ]),
        ),
    ]
}

fn skew(k: f64) -> Affine {
    Affine::new([1.0, 0.0, k, 1.0, 0.0, 0.0])
}

/// The layer's own transforms: placed, turned, flipped, skewed, and all at once.
fn placements() -> Vec<(&'static str, Affine)> {
    vec![
        ("placed", Affine::translate((120.0, 80.0))),
        (
            "turned",
            Affine::translate((200.0, 40.0)) * Affine::rotate(0.5),
        ),
        ("flipped", Affine::translate((150.0, 60.0)) * Affine::FLIP_X),
        ("skewed", Affine::translate((90.0, 30.0)) * skew(0.35)),
        (
            "turned, flipped and skewed",
            Affine::translate((40.0, 220.0)) * Affine::rotate(-1.1) * Affine::FLIP_Y * skew(-0.25),
        ),
    ]
}

/// The group the layer sits in, if any.
fn parents() -> Vec<(&'static str, Option<Affine>)> {
    vec![
        ("at the root", None),
        (
            "in a turned group",
            Some(Affine::translate((300.0, -50.0)) * Affine::rotate(0.8)),
        ),
        (
            "in a flipped group",
            Some(Affine::translate((-40.0, 10.0)) * Affine::FLIP_Y),
        ),
        (
            "in a skewed, turned group",
            Some(Affine::translate((15.0, 25.0)) * Affine::rotate(-0.3) * skew(0.2)),
        ),
    ]
}

fn stroked(id: NodeId) -> Operation {
    Operation::SetStrokes {
        id,
        strokes: keyed_by_position([Stroke {
            brush: Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
            width: 3.0,
            ..Default::default()
        }]),
    }
}

/// A document holding `subject` at `at`, inside a group at `parent` if any: the
/// document, the resized layer, and the leaves whose outlines the oracle follows.
fn build(subject: &Subject, at: Affine, parent: Option<Affine>) -> (Document, NodeId, Vec<NodeId>) {
    let mut ids = IdSource::new(0x5E5);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let mut ops = Vec::new();
    let holder = match parent {
        Some(t) => {
            let g = ids.mint();
            ops.push(Operation::CreateNode {
                id: g,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(t),
                name: None,
            });
            g
        }
        None => root,
    };
    let id = ids.mint();
    let mut leaves = Vec::new();
    match subject {
        Subject::Leaf(kind) => {
            ops.push(Operation::CreateNode {
                id,
                parent: holder,
                index: 0,
                kind: kind.clone(),
                transform: Some(at),
                name: None,
            });
            ops.push(stroked(id));
            leaves.push(id);
        }
        Subject::Group(children) => {
            ops.push(Operation::CreateNode {
                id,
                parent: holder,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(at),
                name: None,
            });
            for (k, (kind, t)) in children.iter().enumerate() {
                let c = ids.mint();
                ops.push(Operation::CreateNode {
                    id: c,
                    parent: id,
                    index: k,
                    kind: kind.clone(),
                    transform: Some(*t),
                    name: None,
                });
                ops.push(stroked(c));
                leaves.push(c);
            }
        }
    }
    doc.apply(&Transaction(ops)).expect("the fixture builds");
    (doc, id, leaves)
}

/// The drag's modifiers, named.
fn modifiers() -> [(&'static str, Resize); 4] {
    [
        ("plain", Resize::geometry(false, false)),
        ("aspect locked", Resize::geometry(true, false)),
        ("from the centre", Resize::geometry(false, true)),
        ("locked from the centre", Resize::geometry(true, true)),
    ]
}

/// The map a drag of `handle` to `p` promises, both in the space `b` is measured in:
/// the dragged handle's coordinate goes to the pointer's along each axis it owns,
/// about the opposite side, or the centre with Alt. The lock takes the larger
/// factor for a corner and gives a side's other axis the same, each axis keeping
/// its own sign; an axis the handle does not own and the lock does not drive holds.
fn promised(b: Rect, handle: Handle, p: Point, opts: Resize) -> Affine {
    let (ux, uy) = handle.unit();
    let owns = |u: f64| u != 0.5;
    let axis = |u: f64, lo: f64, hi: f64, at: f64| -> (f64, f64) {
        let dragged = lo + u * (hi - lo);
        let anchor = match opts.symmetric {
            true => 0.5 * (lo + hi),
            false => lo + (1.0 - u) * (hi - lo),
        };
        ((at - anchor) / (dragged - anchor), anchor)
    };
    let (mut sx, mut ax) = (1.0, b.x0);
    let (mut sy, mut ay) = (1.0, b.y0);
    if owns(ux) {
        (sx, ax) = axis(ux, b.x0, b.x1, p.x);
    }
    if owns(uy) {
        (sy, ay) = axis(uy, b.y0, b.y1, p.y);
    }
    if opts.symmetric {
        (ax, ay) = (b.center().x, b.center().y);
    }
    if opts.keep_ratio {
        let s = match (owns(ux), owns(uy)) {
            (true, true) => sx.abs().max(sy.abs()),
            (true, false) => sx.abs(),
            _ => sy.abs(),
        };
        sx = s.copysign(sx);
        sy = s.copysign(sy);
    }
    Affine::translate((ax, ay)) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-ax, -ay))
}

/// Every point `id` draws, in world space.
fn world_outline(res: &Resolved, id: NodeId) -> Vec<Point> {
    let w = res.world_transform(id).expect("a placed layer");
    let path = res.shape_path(id).expect("a leaf with an outline");
    (w * path.clone())
        .elements()
        .iter()
        .flat_map(|e| e.end_point())
        .collect()
}

fn stroke_widths(doc: &Document, id: NodeId) -> Vec<f64> {
    doc.get(id)
        .unwrap()
        .paint()
        .strokes
        .iter()
        .map(|s| s.value.width)
        .collect()
}

/// Everything wrong with `after` against `before` moved by `map`.
fn check_follows(
    before: &Document,
    after: &Document,
    leaves: &[NodeId],
    map: Affine,
) -> Vec<String> {
    let (rb, ra) = (Resolved::rebuild(before), Resolved::rebuild(after));
    let mut out = Vec::new();
    for (k, id) in leaves.iter().enumerate() {
        let want: Vec<Point> = world_outline(&rb, *id)
            .into_iter()
            .map(|p| map * p)
            .collect();
        let got = world_outline(&ra, *id);
        if got.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            out.push(format!("leaf {k} went non-finite"));
            continue;
        }
        if want.len() != got.len() {
            out.push(format!(
                "leaf {k} draws {} points, was {}",
                got.len(),
                want.len()
            ));
            continue;
        }
        // Compared as sets: an ellipse's outline starts on its longer axis, so a
        // resize past square starts it a quarter turn round.
        let nearest = |p: Point, among: &[Point]| {
            among
                .iter()
                .map(|q| (p - *q).hypot())
                .fold(f64::INFINITY, f64::min)
        };
        let off = |p: Point, among: &[Point]| nearest(p, among) > EPS * (1.0 + p.to_vec2().hypot());
        if let Some(p) = want.iter().find(|p| off(**p, &got)) {
            out.push(format!(
                "leaf {k} draws nothing at ({:.3}, {:.3}), where the map puts a point; nearest is {:.4} off",
                p.x,
                p.y,
                nearest(*p, &got)
            ));
        } else if let Some(p) = got.iter().find(|p| off(**p, &want)) {
            out.push(format!(
                "leaf {k} draws a point at ({:.3}, {:.3}) the map puts nowhere",
                p.x, p.y
            ));
        }
        // The point sets above cannot see a rect or an ellipse mirrored onto itself,
        // so the orientation is read off the basis: the layer's own axes, against
        // where the map takes them, differ only by the scale its geometry took, a
        // positive one on each axis.
        let (w0, w1) = (
            rb.world_transform(*id).unwrap(),
            ra.world_transform(*id).unwrap(),
        );
        let [a, b, c, d, _, _] = ((map * w0).inverse() * w1).as_coeffs();
        let tol = 1e-6 * (a.abs() + d.abs());
        if a <= 0.0 || d <= 0.0 || b.abs() > tol || c.abs() > tol {
            out.push(format!(
                "leaf {k}'s axes are not where the map takes them: [{a:.4}, {b:.4}, {c:.4}, {d:.4}]"
            ));
        }
        if stroke_widths(before, *id) != stroke_widths(after, *id) {
            out.push(format!(
                "leaf {k}'s stroke went from {:?} to {:?}",
                stroke_widths(before, *id),
                stroke_widths(after, *id)
            ));
        }
    }
    out
}

/// One single-layer drag: the fixture, the handle, the pointer in the layer's own
/// box frame (unit fractions of its box), and the modifiers.
struct Drag {
    subject: Subject,
    at: Affine,
    parent: Option<Affine>,
    handle: Handle,
    to: (f64, f64),
    opts: Resize,
}

/// The box-fraction pointers a handle is dragged to: out, in, past the anchor, and
/// seeded ones. A coordinate the handle does not own wanders, which must not matter.
fn pointers(handle: Handle, symmetric: bool, rng: &mut Lcg) -> Vec<(String, (f64, f64))> {
    let (ux, uy) = handle.unit();
    // The anchor in box fractions, and the handle's offset from it.
    let anchor = |u: f64| if symmetric { 0.5 } else { 1.0 - u };
    let along = |u: f64, k: f64| anchor(u) + k * (u - anchor(u));
    let mut v = vec![
        ("out".to_string(), (along(ux, 1.4), along(uy, 1.25))),
        ("in".to_string(), (along(ux, 0.5), along(uy, 0.6))),
        (
            "past the anchor".to_string(),
            (along(ux, -0.7), along(uy, -1.3)),
        ),
        (
            "one axis past".to_string(),
            (along(ux, -0.8), along(uy, 1.1)),
        ),
    ];
    for k in 0..3 {
        // Kept a tenth of the box clear of the anchor, which the floors guard.
        let pick = |rng: &mut Lcg| {
            let k = rng.range(0.1, 2.0);
            if rng.next() < 0.3 { -k } else { k }
        };
        let (kx, ky) = (pick(rng), pick(rng));
        v.push((format!("seeded {k}"), (along(ux, kx), along(uy, ky))));
    }
    v
}

fn drags() -> Vec<(String, Drag)> {
    let mut rng = Lcg(0x0DD5);
    let mut v = Vec::new();
    for (sn, subject) in subjects() {
        for (pn, at) in placements() {
            for (gn, parent) in parents() {
                for handle in HANDLES {
                    for (mn, opts) in modifiers() {
                        for (dn, to) in pointers(handle, opts.symmetric, &mut rng) {
                            v.push((
                                format!("{sn}, {pn}, {gn}, {handle:?} {dn}, {mn}"),
                                Drag {
                                    subject: subject.clone(),
                                    at,
                                    parent,
                                    handle,
                                    to,
                                    opts,
                                },
                            ));
                        }
                    }
                }
            }
        }
    }
    v
}

/// The box frame's point at fractions `(u, v)` of `b`.
fn at_fraction(b: Rect, (u, v): (f64, f64)) -> Point {
    Point::new(b.x0 + u * b.width(), b.y0 + v * b.height())
}

fn drag_case(d: &Drag) -> Vec<String> {
    let (doc, id, leaves) = build(&d.subject, d.at, d.parent);
    let res = Resolved::rebuild(&doc);
    let b = mastik_core::query::local_box(&doc, &res, id).expect("a box");
    let world = res.world_transform(id).unwrap();
    let local = at_fraction(b, d.to);
    let tx = resize_layer(&doc, &res, id, d.handle, world * local, d.opts);
    let mut after = doc.clone();
    if let Err(e) = after.apply(&tx) {
        return vec![format!("the edit was refused: {e:?}")];
    }
    let map = world * promised(b, d.handle, local, d.opts) * world.inverse();
    check_follows(&doc, &after, &leaves, map)
}

/// Every single-layer drag moves what the layer draws by the drag's one map.
#[test]
fn a_resize_moves_every_point_by_the_drags_map() {
    crate::common::run_all(&drags(), drag_case);
}

/// A selection of two layers, one turned and one in a flipped group, resized about
/// one box: upright, and turned with the frame.
#[test]
fn a_selection_resize_moves_every_member_by_one_map() {
    let mut cases = Vec::new();
    let mut rng = Lcg(0x5E1);
    for (fname, frame) in [
        ("upright", Affine::IDENTITY),
        ("turned frame", Affine::rotate(0.6)),
        ("flipped frame", Affine::FLIP_X * Affine::rotate(-0.2)),
    ] {
        for handle in HANDLES {
            for (mn, opts) in modifiers() {
                for (dn, to) in pointers(handle, opts.symmetric, &mut rng) {
                    cases.push((
                        format!("{fname}, {handle:?} {dn}, {mn}"),
                        (frame, handle, to, opts),
                    ));
                }
            }
        }
    }
    crate::common::run_all(&cases, |&(frame, handle, to, opts)| {
        let mut ids = IdSource::new(0x5E7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, g, b) = (ids.mint(), ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: a,
                parent: root,
                index: 0,
                kind: rect_kind(70.0, 40.0),
                transform: Some(Affine::translate((30.0, 20.0)) * Affine::rotate(0.3)),
                name: None,
            },
            Operation::CreateNode {
                id: g,
                parent: root,
                index: 1,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((200.0, 150.0)) * Affine::FLIP_Y),
                name: None,
            },
            Operation::CreateNode {
                id: b,
                parent: g,
                index: 0,
                kind: path_kind("M0,0 C40,-20 80,30 60,60 L-10,40 Z"),
                transform: Some(Affine::rotate(-0.9) * skew(0.3)),
                name: None,
            },
            stroked(a),
            stroked(b),
        ]))
        .unwrap();
        let res = Resolved::rebuild(&doc);
        let to_frame = frame.inverse();
        let extent = [a, b]
            .iter()
            .flat_map(|id| world_outline(&res, *id))
            .map(|p| to_frame * p)
            .fold(None::<Rect>, |r, p| {
                Some(r.map_or(Rect::from_points(p, p), |r| r.union_pt(p)))
            })
            .unwrap();
        let sel = SelectionBox { frame, extent };
        let local = at_fraction(extent, to);
        let tx = resize_selection(&doc, &res, &[a, g], sel, handle, frame * local, opts);
        let mut after = doc.clone();
        if let Err(e) = after.apply(&tx) {
            return vec![format!("the edit was refused: {e:?}")];
        }
        let map = frame * promised(extent, handle, local, opts) * to_frame;
        check_follows(&doc, &after, &[a, b], map)
    });
}

/// Layers with a side under one unit or of none, which the floors treat apart.
fn thin_subjects() -> Vec<(&'static str, Subject)> {
    vec![
        ("hairline rect", Subject::Leaf(rect_kind(100.0, 0.5))),
        ("level path", Subject::Leaf(path_kind("M0,0 L100,0"))),
        ("upright path", Subject::Leaf(path_kind("M0,0 L0,100"))),
    ]
}

/// The box of `subject` after a drag of `handle` to `to`, in the layer's own space.
fn dragged_box(subject: &Subject, handle: Handle, to: Point, opts: Resize) -> Rect {
    let (mut doc, id, _) = build(subject, Affine::IDENTITY, None);
    let res = Resolved::rebuild(&doc);
    let tx = resize_layer(&doc, &res, id, handle, to, opts);
    doc.apply(&tx).expect("the edit applies");
    let res = Resolved::rebuild(&doc);
    let b = mastik_core::query::local_box(&doc, &res, id).expect("a box");
    res.world_transform(id).unwrap().transform_rect_bbox(b)
}

fn assert_box(got: Rect, want: Rect, what: &str) {
    let off = [
        got.x0 - want.x0,
        got.y0 - want.y0,
        got.x1 - want.x1,
        got.y1 - want.y1,
    ];
    assert!(
        off.iter().all(|d| d.abs() < 1e-6),
        "{what}: {got:?}, wanted {want:?}"
    );
}

/// The one-unit floor never grows a box already thinner than it: locked, a hairline
/// stays as it is when dragged smaller and keeps its ratio when dragged larger, and
/// a drag along it leaves its thickness alone.
/// flip: `resized_box`'s `floor` answering 1.0 for every side → fails at "inward".
#[test]
fn a_drag_on_a_hairline_never_thickens_it() {
    let hairline = Subject::Leaf(rect_kind(100.0, 0.5));
    let corner = Handle::BottomRight;
    let locked = Resize::geometry(true, false);
    let drag = |handle, x, y, opts| dragged_box(&hairline, handle, Point::new(x, y), opts);
    let was = Rect::new(0.0, 0.0, 100.0, 0.5);
    assert_box(drag(corner, 90.0, 0.4, locked), was, "inward");
    assert_box(
        drag(corner, 150.0, 0.5, locked),
        Rect::new(0.0, 0.0, 150.0, 0.75),
        "outward",
    );
    assert_box(
        drag(Handle::Right, 60.0, 0.0, Resize::geometry(false, false)),
        Rect::new(0.0, 0.0, 60.0, 0.5),
        "along it",
    );
}

/// The lock reads its factor off the side that has a length: a level or upright
/// path shrinks by its end.
/// flip: `resize_factors` taking the larger factor of both axes always → fails at
/// the level path.
#[test]
fn a_locked_drag_shortens_a_level_or_upright_path() {
    let locked = Resize::geometry(true, false);
    for (svg, to, want) in [
        ("M0,0 L100,0", (50.0, 0.0), Rect::new(0.0, 0.0, 50.0, 0.0)),
        ("M0,0 L0,100", (0.0, 50.0), Rect::new(0.0, 0.0, 0.0, 50.0)),
    ] {
        let path = Subject::Leaf(path_kind(svg));
        let got = dragged_box(&path, Handle::BottomRight, to.into(), locked);
        assert_box(got, want, svg);
    }
}

/// A drop on the anchor, or a hair from it, leaves a finite layer with some extent,
/// its held side at the anchor and no axis mirrored, and a second drag of the same
/// handle grows it back on the side it was dragged.
/// flip: `resized_box`'s `edge` answering `held` at equality, or `scale_along`
/// taking its sign from `signum` → fails at a left or top handle with gap 0.
#[test]
fn a_drop_on_the_anchor_leaves_a_layer_that_grows_back() {
    let mut cases = Vec::new();
    for (sn, subject) in subjects().into_iter().chain(thin_subjects()) {
        for (pn, at) in placements() {
            for handle in HANDLES {
                for (mn, opts) in modifiers() {
                    for gap in [0.0f64, 1e-3, 0.3] {
                        cases.push((
                            format!("{sn}, {pn}, {handle:?} to {gap} from the anchor, {mn}"),
                            (subject.clone(), at, handle, opts, gap),
                        ));
                    }
                }
            }
        }
    }
    crate::common::run_all(&cases, |(subject, at, handle, opts, gap)| {
        let (handle, opts, gap) = (*handle, *opts, *gap);
        let (doc, id, leaves) = build(subject, *at, None);
        let res = Resolved::rebuild(&doc);
        let b = mastik_core::query::local_box(&doc, &res, id).unwrap();
        let world = res.world_transform(id).unwrap();
        let (ux, uy) = handle.unit();
        // The anchor in the box frame, then `gap` from it towards the handle.
        let anchor = Point::new(
            if opts.symmetric || ux == 0.5 {
                b.center().x
            } else {
                b.x0 + (1.0 - ux) * b.width()
            },
            if opts.symmetric || uy == 0.5 {
                b.center().y
            } else {
                b.y0 + (1.0 - uy) * b.height()
            },
        );
        // On a side shorter than that, a quarter of the side, so it is a drag inward.
        let toward = Vec2::new(
            if ux == 0.5 {
                0.0
            } else {
                (2.0 * ux - 1.0) * gap.min(0.25 * b.width())
            },
            if uy == 0.5 {
                0.0
            } else {
                (2.0 * uy - 1.0) * gap.min(0.25 * b.height())
            },
        );
        let drop = anchor + toward;
        let mut squashed = doc.clone();
        if let Err(e) = squashed.apply(&resize_layer(&doc, &res, id, handle, world * drop, opts)) {
            return vec![format!("the drop was refused: {e:?}")];
        }
        let rs = Resolved::rebuild(&squashed);
        let mut out = Vec::new();
        for leaf in &leaves {
            if world_outline(&rs, *leaf)
                .iter()
                .any(|p| !p.x.is_finite() || !p.y.is_finite())
            {
                out.push("a leaf went non-finite".to_string());
            }
        }
        let Some(sb) = mastik_core::query::local_box(&squashed, &rs, id) else {
            return vec!["the squashed layer has no box".to_string()];
        };
        let sworld = rs.world_transform(id).unwrap();
        // A side of no length has nothing to lose.
        let lost = |was: f64, is: f64| !is.is_finite() || (was > 0.0 && is <= 0.0);
        if lost(b.width(), sb.width()) || lost(b.height(), sb.height()) {
            out.push(format!("the squashed box is {sb:?}"));
            return out;
        }
        // Drag the same handle back out to where it started.
        let home = world * at_fraction(b, handle.unit());
        let mut grown = squashed.clone();
        if let Err(e) = grown.apply(&resize_layer(&squashed, &rs, id, handle, home, opts)) {
            return vec![format!("the drag back was refused: {e:?}")];
        }
        let rg = Resolved::rebuild(&grown);
        let gb = mastik_core::query::local_box(&grown, &rg, id).unwrap();
        let gworld = rg.world_transform(id).unwrap();
        // Measured in the original box frame, so a flip in the transform cannot hide it.
        let in_frame = |w: Affine, r: Rect| {
            let m = world.inverse() * w;
            Rect::from_points(m * r.origin(), m * Point::new(r.x1, r.y1))
                .union_pt(m * Point::new(r.x0, r.y1))
                .union_pt(m * Point::new(r.x1, r.y0))
        };
        let (s, g) = (in_frame(sworld, sb), in_frame(gworld, gb));
        // A group squashed below a unit is not its children's map: each child's size
        // floors at one unit of its own, so its shape and its way back are not held.
        let whole = matches!(subject, Subject::Leaf(_));
        let aspect = |r: Rect| r.width() / r.height();
        if whole && opts.keep_ratio && (aspect(s) / aspect(b) - 1.0).abs() > 1e-6 {
            out.push(format!(
                "the lock let the squashed box go {:.4} × {:.4}, from {:.1} × {:.1}",
                s.width(),
                s.height(),
                b.width(),
                b.height()
            ));
        }
        if whole {
            let held = |u: f64, lo: f64, hi: f64, at: f64| match (opts.symmetric, u) {
                (true, _) => (0.5 * (lo + hi) - at).abs() < EPS * 100.0,
                (_, 0.0) => (hi - at).abs() < EPS * 100.0,
                (_, 1.0) => (lo - at).abs() < EPS * 100.0,
                _ => true,
            };
            if !held(ux, s.x0, s.x1, anchor.x) || !held(uy, s.y0, s.y1, anchor.y) {
                out.push(format!("the held side left {anchor:?}: {s:?}"));
            }
            let [a, _, _, d, _, _] = (world.inverse() * sworld).as_coeffs();
            if a <= 0.0 || d <= 0.0 {
                out.push(format!("the drop mirrored the layer: [{a:.4}, {d:.4}]"));
            }
        }
        // Grown past the floor, or all the way home: a side already under the floor
        // has less than that to regain.
        let grew =
            |owns: bool, was: f64, s: f64, g: f64| !owns || g > s + 0.5 || (g - was).abs() < 1e-3;
        if !grew(ux != 0.5, b.width(), s.width(), g.width())
            || !grew(uy != 0.5, b.height(), s.height(), g.height())
        {
            out.push(format!(
                "the drag back left it {:.4} × {:.4}, from {:.4} × {:.4}",
                g.width(),
                g.height(),
                s.width(),
                s.height()
            ));
        }
        // The handle went back toward where it was, not to the far side.
        let back = in_frame(gworld, gb);
        let dragged = at_fraction(b, handle.unit());
        let near = |owns: bool, lo: f64, hi: f64, want: f64| {
            !owns
                || (lo - want).abs() < 1e-3 * (1.0 + want.abs())
                || (hi - want).abs() < 1e-3 * (1.0 + want.abs())
        };
        let recovered = near(ux != 0.5, back.x0, back.x1, dragged.x)
            && near(uy != 0.5, back.y0, back.y1, dragged.y);
        // One drag scales by at most `MAX_SCALE` (10⁴), so only a drop a few units
        // clear of the anchor comes back whole in one; nearer, it grows by the cap.
        if whole && !recovered && gap >= 0.3 {
            out.push(format!(
                "the drag back left the box at {back:?}, the handle started at ({:.3}, {:.3})",
                dragged.x, dragged.y
            ));
        }
        out
    });
}
