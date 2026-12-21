//! *Align*, *Distribute*, *Distribute spacing*, *Flip* and moves by offset
//! (`build::align`, `distribute`, `distribute_spacing`, `flip`, `flip_about`,
//! `offsets`) over hand-made selections and seeded random ones: turned, skewed and
//! flipped layers, groups, layers inside turned and flipped groups, and a group
//! selected with its own child. Each result is checked against what the command
//! promises rather than a stored answer: aligned edges and centres come out equal,
//! distributed gaps come out equal with the order kept, every member only
//! translates and only along the axis asked, a flip mirrors every member about one
//! line and keeps the selection's box, and a second flip puts everything back.

use crate::common;
use mastik_core::build::{
    Axis, Edge, align, distribute, distribute_spacing, flip, flip_about, offsets, outermost,
};
use mastik_core::kurbo::{Affine, BezPath, Point, Rect, Size, Vec2};
use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction};

/// How far a coordinate may land from where the promise puts it.
const EPS: f64 = 1e-6;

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

fn skew(k: f64) -> Affine {
    Affine::new([1.0, 0.0, k, 1.0, 0.0, 0.0])
}

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    }
}

fn path(svg: &str) -> NodeKind {
    NodeKind::Path {
        path: BezPath::from_svg(svg).unwrap(),
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: mastik_core::symmetry::PathMirror::NONE,
    }
}

/// One selected layer: a leaf, or a group of leaves, at `at`, inside a group at
/// `parent` if any.
#[derive(Clone)]
struct Member {
    kind: Option<NodeKind>,
    children: Vec<(NodeKind, Affine)>,
    at: Affine,
    parent: Option<Affine>,
}

fn leaf(kind: NodeKind, at: Affine) -> Member {
    Member {
        kind: Some(kind),
        children: Vec::new(),
        at,
        parent: None,
    }
}

fn group(children: Vec<(NodeKind, Affine)>, at: Affine) -> Member {
    Member {
        kind: None,
        children,
        at,
        parent: None,
    }
}

fn inside(m: Member, parent: Affine) -> Member {
    Member {
        parent: Some(parent),
        ..m
    }
}

/// A built scene: the document, the selection, and every leaf in it.
struct Scene {
    doc: Document,
    selected: Vec<NodeId>,
    leaves: Vec<NodeId>,
}

/// `members`, built; `with_child` also selects the first group member's first child.
fn build(members: &[Member], with_child: bool) -> Scene {
    let mut ids = IdSource::new(0xA77);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let mut ops = Vec::new();
    let (mut selected, mut leaves, mut child) = (Vec::new(), Vec::new(), None);
    for (k, m) in members.iter().enumerate() {
        let holder = match m.parent {
            Some(t) => {
                let g = ids.mint();
                ops.push(Operation::CreateNode {
                    id: g,
                    parent: root,
                    index: k,
                    kind: NodeKind::Group,
                    transform: Some(t),
                    name: None,
                });
                g
            }
            None => root,
        };
        let id = ids.mint();
        let index = if m.parent.is_some() { 0 } else { k };
        match &m.kind {
            Some(kind) => {
                ops.push(Operation::CreateNode {
                    id,
                    parent: holder,
                    index,
                    kind: kind.clone(),
                    transform: Some(m.at),
                    name: None,
                });
                leaves.push(id);
            }
            None => {
                ops.push(Operation::CreateNode {
                    id,
                    parent: holder,
                    index,
                    kind: NodeKind::Group,
                    transform: Some(m.at),
                    name: None,
                });
                for (i, (kind, t)) in m.children.iter().enumerate() {
                    let c = ids.mint();
                    ops.push(Operation::CreateNode {
                        id: c,
                        parent: id,
                        index: i,
                        kind: kind.clone(),
                        transform: Some(*t),
                        name: None,
                    });
                    leaves.push(c);
                    child.get_or_insert(c);
                }
            }
        }
        selected.push(id);
    }
    doc.apply(&Transaction(ops)).expect("the scene builds");
    if with_child && let Some(c) = child {
        selected.push(c);
    }
    Scene {
        doc,
        selected,
        leaves,
    }
}

fn scenes() -> Vec<(String, Vec<Member>, bool)> {
    let tri = || path("M0,0 L40,10 L15,35 Z");
    let curve = || path("M0,0 C30,-20 60,20 50,40 C30,50 -10,30 0,0 Z");
    let mut v = vec![
        (
            "three upright rects".to_string(),
            vec![
                leaf(rect(40.0, 30.0), Affine::translate((0.0, 0.0))),
                leaf(rect(20.0, 50.0), Affine::translate((70.0, 15.0))),
                leaf(rect(35.0, 20.0), Affine::translate((200.0, -10.0))),
            ],
            false,
        ),
        (
            "turned, skewed and flipped".to_string(),
            vec![
                leaf(
                    rect(60.0, 25.0),
                    Affine::translate((10.0, 40.0)) * Affine::rotate(0.5),
                ),
                leaf(
                    NodeKind::Ellipse {
                        size: Size::new(30.0, 45.0),
                        arc: Default::default(),
                    },
                    Affine::translate((120.0, 0.0)) * skew(0.4),
                ),
                leaf(tri(), Affine::translate((230.0, 90.0)) * Affine::FLIP_X),
                leaf(
                    curve(),
                    Affine::translate((300.0, 20.0)) * Affine::rotate(-1.2),
                ),
            ],
            false,
        ),
        (
            "groups and layers in turned groups".to_string(),
            vec![
                group(
                    vec![
                        (rect(30.0, 20.0), Affine::rotate(0.3)),
                        (tri(), Affine::translate((40.0, 10.0)) * Affine::FLIP_Y),
                    ],
                    Affine::translate((-50.0, 60.0)) * Affine::rotate(0.7),
                ),
                inside(
                    leaf(
                        rect(50.0, 30.0),
                        Affine::translate((20.0, 5.0)) * Affine::rotate(0.2),
                    ),
                    Affine::translate((150.0, 30.0)) * Affine::rotate(-0.6),
                ),
                inside(
                    leaf(curve(), Affine::translate((5.0, 5.0))),
                    Affine::translate((260.0, 100.0)) * Affine::FLIP_X * skew(0.25),
                ),
            ],
            false,
        ),
        (
            "a group selected with its child".to_string(),
            vec![
                group(
                    vec![
                        (rect(30.0, 20.0), Affine::translate((0.0, 0.0))),
                        (tri(), Affine::translate((50.0, 30.0))),
                    ],
                    Affine::translate((0.0, 0.0)),
                ),
                leaf(rect(25.0, 25.0), Affine::translate((150.0, 70.0))),
                leaf(
                    curve(),
                    Affine::translate((240.0, -30.0)) * Affine::rotate(0.9),
                ),
            ],
            true,
        ),
        (
            "overlapping, under a wide background".to_string(),
            vec![
                leaf(rect(300.0, 200.0), Affine::translate((0.0, 0.0))),
                leaf(rect(80.0, 40.0), Affine::translate((20.0, 30.0))),
                leaf(rect(90.0, 60.0), Affine::translate((60.0, 50.0))),
                leaf(rect(70.0, 30.0), Affine::translate((150.0, 120.0))),
            ],
            false,
        ),
    ];
    let mut rng = Lcg(0xA11);
    for s in 0..8 {
        let n = 3 + (rng.next() * 5.0) as usize;
        let members = (0..n)
            .map(|_| {
                let at = Affine::translate((rng.range(-200.0, 400.0), rng.range(-150.0, 300.0)))
                    * Affine::rotate(rng.range(-3.0, 3.0))
                    * if rng.next() < 0.3 {
                        Affine::FLIP_X
                    } else {
                        Affine::IDENTITY
                    };
                let kind = match (rng.next() * 3.0) as usize {
                    0 => rect(rng.range(5.0, 90.0), rng.range(5.0, 90.0)),
                    1 => tri(),
                    _ => curve(),
                };
                let m = leaf(kind, at);
                match rng.next() < 0.3 {
                    true => inside(
                        m,
                        Affine::translate((rng.range(-50.0, 50.0), 0.0))
                            * Affine::rotate(rng.range(-1.0, 1.0)),
                    ),
                    false => m,
                }
            })
            .collect();
        v.push((format!("seeded {s}"), members, false));
    }
    v
}

/// What a scene is put through.
#[derive(Clone, Copy, Debug)]
enum Op {
    AlignToUnion(Axis, Edge),
    AlignTo(Axis, Edge),
    Distribute(Axis),
    Spacing(Axis, Option<usize>, f64),
    Flip(Axis),
    FlipAbout(Axis),
    Offsets,
}

fn ops() -> Vec<Op> {
    let mut v = Vec::new();
    for axis in [Axis::X, Axis::Y] {
        for edge in [Edge::Min, Edge::Mid, Edge::Max] {
            v.push(Op::AlignToUnion(axis, edge));
            v.push(Op::AlignTo(axis, edge));
        }
        v.push(Op::Distribute(axis));
        for anchor in [None, Some(0), Some(1), Some(2)] {
            for gap in [0.0, 12.5, -4.0] {
                v.push(Op::Spacing(axis, anchor, gap));
            }
        }
        v.push(Op::Flip(axis));
        v.push(Op::FlipAbout(axis));
    }
    v.push(Op::Offsets);
    v
}

/// The container an `AlignTo` aligns to.
const TARGET: Rect = Rect::new(-37.5, 12.25, 412.0, 333.0);
/// The world point a `FlipAbout` mirrors across.
const ABOUT: Point = Point::new(77.7, -31.4);

fn union(res: &Resolved, ids: &[NodeId]) -> Rect {
    ids.iter()
        .filter_map(|id| res.world_bounds(*id))
        .reduce(|a, b| a.union(b))
        .expect("a box")
}

fn lead(r: Rect, axis: Axis) -> f64 {
    match axis {
        Axis::X => r.x0,
        Axis::Y => r.y0,
    }
}

fn trail(r: Rect, axis: Axis) -> f64 {
    match axis {
        Axis::X => r.x1,
        Axis::Y => r.y1,
    }
}

fn mirror(axis: Axis, c: Point) -> Affine {
    let flip = match axis {
        Axis::X => Affine::FLIP_X,
        Axis::Y => Affine::FLIP_Y,
    };
    Affine::translate(c.to_vec2()) * flip * Affine::translate(-c.to_vec2())
}

fn close(a: Affine, b: Affine) -> bool {
    a.as_coeffs()
        .iter()
        .zip(b.as_coeffs())
        .all(|(x, y)| (x - y).abs() <= EPS * (1.0 + x.abs()))
}

/// The world translation that took each member from `rb` to `ra`, or what broke:
/// a member that turned or stretched, or whose leaves moved apart.
fn translations(
    scene: &Scene,
    members: &[NodeId],
    rb: &Resolved,
    ra: &Resolved,
) -> Result<Vec<Vec2>, String> {
    let mut out = Vec::new();
    for m in members {
        let mut d: Option<Vec2> = None;
        for leaf in scene
            .leaves
            .iter()
            .filter(|l| **l == *m || is_under(&scene.doc, **l, *m))
        {
            let (w0, w1) = (
                rb.world_transform(*leaf).unwrap(),
                ra.world_transform(*leaf).unwrap(),
            );
            let here = w1.translation() - w0.translation();
            if !close(Affine::translate(here) * w0, w1) {
                return Err("a member turned or stretched".to_string());
            }
            match d {
                Some(d) if (d - here).hypot() > EPS * (1.0 + d.hypot()) => {
                    return Err("a member's leaves moved apart".to_string());
                }
                _ => d = Some(here),
            }
        }
        out.push(d.unwrap_or(Vec2::ZERO));
    }
    Ok(out)
}

fn is_under(doc: &Document, id: NodeId, ancestor: NodeId) -> bool {
    let mut at = doc.get(id).and_then(|n| n.parent());
    while let Some(p) = at {
        if p == ancestor {
            return true;
        }
        at = doc.get(p).and_then(|n| n.parent());
    }
    false
}

fn eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS * (1.0 + a.abs().max(b.abs()))
}

fn case(scene_members: &[Member], with_child: bool, op: Op) -> Vec<String> {
    let scene = build(scene_members, with_child);
    let doc = &scene.doc;
    let rb = Resolved::rebuild(doc);
    let members = outermost(doc, &scene.selected);
    let tx = match op {
        Op::AlignToUnion(a, e) => align(doc, &rb, &scene.selected, union(&rb, &members), a, e),
        Op::AlignTo(a, e) => align(doc, &rb, &scene.selected, TARGET, a, e),
        Op::Distribute(a) => distribute(doc, &rb, &scene.selected, a),
        Op::Spacing(a, k, gap) => distribute_spacing(
            doc,
            &rb,
            &scene.selected,
            a,
            k.and_then(|k| members.get(k).copied()),
            gap,
        ),
        Op::Flip(a) => flip(doc, &rb, &scene.selected, a),
        Op::FlipAbout(a) => flip_about(doc, &rb, &scene.selected, a, ABOUT),
        Op::Offsets => {
            let deltas: Vec<Vec2> = (0..members.len())
                .map(|i| Vec2::new(13.25 * i as f64 - 7.0, -4.5 * i as f64 + 2.0))
                .collect();
            offsets(doc, &rb, &members, &deltas)
        }
    };
    let mut after = doc.clone();
    if let Err(e) = after.apply(&tx) {
        return vec![format!("the edit was refused: {e:?}")];
    }
    let ra = Resolved::rebuild(&after);
    let boxes0: Vec<Rect> = members
        .iter()
        .map(|id| rb.world_bounds(*id).unwrap())
        .collect();
    let boxes1: Vec<Rect> = members
        .iter()
        .map(|id| ra.world_bounds(*id).unwrap())
        .collect();
    let mut out = Vec::new();

    if let Op::Flip(axis) | Op::FlipAbout(axis) = op {
        let c = match op {
            Op::FlipAbout(_) => ABOUT,
            _ => union(&rb, &members).center(),
        };
        let m = mirror(axis, c);
        for leaf in &scene.leaves {
            let (w0, w1) = (
                rb.world_transform(*leaf).unwrap(),
                ra.world_transform(*leaf).unwrap(),
            );
            if !close(m * w0, w1) {
                out.push("a leaf is not the mirror image of where it was".to_string());
                break;
            }
        }
        if matches!(op, Op::Flip(_)) {
            let (u0, u1) = (union(&rb, &members), union(&ra, &members));
            if [
                (u0.x0, u1.x0),
                (u0.y0, u1.y0),
                (u0.x1, u1.x1),
                (u0.y1, u1.y1),
            ]
            .iter()
            .any(|(a, b)| !eq(*a, *b))
            {
                out.push(format!("the selection's box moved from {u0:?} to {u1:?}"));
            }
        }
        // Twice is the identity.
        let again = match op {
            Op::FlipAbout(a) => flip_about(&after, &ra, &scene.selected, a, ABOUT),
            _ => flip(&after, &ra, &scene.selected, axis),
        };
        let mut twice = after.clone();
        twice.apply(&again).expect("the second flip applies");
        let rt = Resolved::rebuild(&twice);
        for leaf in &scene.leaves {
            if !close(
                rb.world_transform(*leaf).unwrap(),
                rt.world_transform(*leaf).unwrap(),
            ) {
                out.push("a second flip did not put a leaf back".to_string());
                break;
            }
        }
        return out;
    }

    let moves = match translations(&scene, &members, &rb, &ra) {
        Ok(m) => m,
        Err(e) => return vec![e],
    };
    let off_axis = |axis: Axis, d: Vec2| match axis {
        Axis::X => d.y,
        Axis::Y => d.x,
    };
    match op {
        Op::AlignToUnion(axis, edge) | Op::AlignTo(axis, edge) => {
            let target = match op {
                Op::AlignTo(..) => TARGET,
                _ => union(&rb, &members),
            };
            let want = |r: Rect| match edge {
                Edge::Min => lead(r, axis),
                Edge::Max => trail(r, axis),
                Edge::Mid => 0.5 * (lead(r, axis) + trail(r, axis)),
            };
            for (k, b) in boxes1.iter().enumerate() {
                if !eq(want(*b), want(target)) {
                    out.push(format!(
                        "member {k}'s {edge:?} edge is at {:.4}, the target's at {:.4}",
                        want(*b),
                        want(target)
                    ));
                }
            }
            for (k, d) in moves.iter().enumerate() {
                if off_axis(axis, *d).abs() > EPS {
                    out.push(format!("member {k} moved across the axis by {d:?}"));
                }
            }
        }
        Op::Distribute(axis) | Op::Spacing(axis, ..) => {
            for (k, d) in moves.iter().enumerate() {
                if off_axis(axis, *d).abs() > EPS {
                    out.push(format!("member {k} moved across the axis by {d:?}"));
                }
            }
            let order = |boxes: &[Rect]| {
                let mut o: Vec<usize> = (0..boxes.len()).collect();
                o.sort_by(|a, b| lead(boxes[*a], axis).total_cmp(&lead(boxes[*b], axis)));
                o
            };
            let o0 = order(&boxes0);
            // Ties in the lead may sort either way, so the order is checked by lead.
            for w in o0.windows(2) {
                if lead(boxes1[w[1]], axis) < lead(boxes1[w[0]], axis) - EPS {
                    out.push(format!("members {} and {} swapped", w[0], w[1]));
                }
            }
            let gaps: Vec<f64> = o0
                .windows(2)
                .map(|w| lead(boxes1[w[1]], axis) - trail(boxes1[w[0]], axis))
                .collect();
            match op {
                Op::Distribute(_) if members.len() >= 3 => {
                    let (first, last) = (o0[0], *o0.last().unwrap());
                    if moves[first].hypot() > EPS {
                        out.push("the first member moved".to_string());
                    }
                    let span0 = boxes0
                        .iter()
                        .map(|b| trail(*b, axis))
                        .fold(f64::MIN, f64::max)
                        - lead(boxes0[first], axis);
                    let occupied: f64 = boxes0
                        .iter()
                        .map(|b| trail(*b, axis) - lead(*b, axis))
                        .sum();
                    if span0 >= occupied {
                        if gaps.iter().any(|g| !eq(*g, gaps[0])) {
                            out.push(format!("the gaps are not equal: {gaps:?}"));
                        }
                        let span1 = boxes1
                            .iter()
                            .map(|b| trail(*b, axis))
                            .fold(f64::MIN, f64::max)
                            - lead(boxes1[first], axis);
                        if !eq(span0, span1) {
                            out.push(format!("the span went from {span0:.4} to {span1:.4}"));
                        }
                    } else {
                        // Overlapping: the leading edges are spaced evenly instead.
                        if moves[last].hypot() > EPS {
                            out.push("the last member moved".to_string());
                        }
                        let leads: Vec<f64> = o0.iter().map(|i| lead(boxes1[*i], axis)).collect();
                        let step = leads[1] - leads[0];
                        if leads.windows(2).any(|w| !eq(w[1] - w[0], step)) {
                            out.push(format!(
                                "the leading edges are not evenly spaced: {leads:?}"
                            ));
                        }
                    }
                }
                Op::Spacing(_, k, gap) if members.len() >= 2 => {
                    if gaps.iter().any(|g| !eq(*g, gap)) {
                        out.push(format!("the gaps are {gaps:?}, not {gap}"));
                    }
                    let held = k.filter(|k| *k < members.len()).unwrap_or(o0[0]);
                    if moves[held].hypot() > EPS {
                        out.push(format!("the anchor, member {held}, moved"));
                    }
                }
                _ => {
                    if moves.iter().any(|d| d.hypot() > EPS) {
                        out.push("too few members, yet something moved".to_string());
                    }
                }
            }
        }
        Op::Offsets => {
            for (k, d) in moves.iter().enumerate() {
                let want = Vec2::new(13.25 * k as f64 - 7.0, -4.5 * k as f64 + 2.0);
                if (*d - want).hypot() > EPS * (1.0 + want.hypot()) {
                    out.push(format!("member {k} moved {d:?}, asked {want:?}"));
                }
            }
        }
        Op::Flip(_) | Op::FlipAbout(_) => unreachable!(),
    }
    out
}

/// Every scene put through every command keeps that command's promises.
#[test]
fn arranging_keeps_its_promises() {
    let mut cases = Vec::new();
    for (name, members, with_child) in scenes() {
        for op in ops() {
            cases.push((format!("{name}, {op:?}"), (members.clone(), with_child, op)));
        }
    }
    common::run_all(&cases, |(m, w, op)| case(m, *w, *op));
}
