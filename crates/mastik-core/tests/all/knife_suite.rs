//! The knife (`knife::cut`) over the catalogue's shapes, and some its fill rule
//! reads otherwise, each cut along a catalogue of lines; every result checked
//! against what the knife promises rather than a stored answer:
//!
//! - the pieces fill exactly what the shape filled, by the oracle in `common`;
//! - no two pieces overlap;
//! - each piece lies on one side of the cut: no point of a chord (the line's run
//!   inside the shape between two crossings of it) is inside a piece;
//! - a line that parts nothing leaves the document as it was.
//!
//! The shapes sit on a turned, moved frame, so the world space the line is drawn
//! in is never the parent's.

use crate::common::{self, Fill};
use mastik_core::kurbo::{Affine, BezPath, ParamCurve, Point, Rect, Shape, Size, Vec2};
use mastik_core::{
    Document, FillRule, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction, knife,
};

/// The frame's world transform.
pub fn frame_space() -> Affine {
    Affine::translate((50.0, 30.0)) * Affine::rotate(0.3)
}

/// A page holding one turned, moved frame, which paths are drawn into in world
/// space.
pub struct Scene {
    pub doc: Document,
    pub ids: IdSource,
    pub page: NodeId,
    pub frame: NodeId,
}

impl Scene {
    pub fn new() -> Self {
        let mut ids = IdSource::new(0x4C);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let page = doc.first_page();
        let frame = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(800.0, 600.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(frame_space()),
            name: None,
        }]))
        .expect("the frame");
        Self {
            doc,
            ids,
            page,
            frame,
        }
    }

    /// A path in the frame drawing the world outline `world`, filled by `rule`.
    pub fn path(&mut self, world: &BezPath, rule: FillRule) -> NodeId {
        let id = self.ids.mint();
        let index = self.doc.get(self.frame).unwrap().children().len();
        self.doc
            .apply(&Transaction(vec![
                Operation::CreateNode {
                    id,
                    parent: self.frame,
                    index,
                    kind: NodeKind::Path {
                        path: frame_space().inverse() * world.clone(),
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: Default::default(),
                    },
                    transform: None,
                    name: Some("Shape".into()),
                },
                Operation::SetFillRule { id, rule },
            ]))
            .expect("the path");
        id
    }

    /// The frame's children, each as its world outline and fill rule.
    pub fn layers(&self) -> Vec<(NodeId, BezPath, FillRule)> {
        let res = Resolved::rebuild(&self.doc);
        self.doc
            .get(self.frame)
            .unwrap()
            .children()
            .iter()
            .map(|&id| {
                let outline =
                    res.world_transform(id).unwrap() * res.local_path(&self.doc, id).unwrap();
                (id, outline, self.doc.get(id).unwrap().fill_rule())
            })
            .collect()
    }
}

/// The oracle's reading of `outline` filled by `rule`.
pub fn fill_of(outline: &BezPath, rule: FillRule) -> Fill {
    Fill::new(outline).even_odd(rule == FillRule::EvenOdd)
}

/// A deterministic source of numbers in [0, 1), for the seeded cases.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The points of `trail` every half unit along it.
pub fn walk(trail: &[Point]) -> Vec<Point> {
    let mut out = Vec::new();
    for w in trail.windows(2) {
        let steps = ((w[1] - w[0]).hypot() / 0.5).ceil().max(1.0) as usize;
        out.extend((0..steps).map(|k| w[0].lerp(w[1], k as f64 / steps as f64)));
    }
    out.extend(trail.last());
    out
}

/// The chords of `trail` across the fill `inside` reads, each as its points along
/// the line inside the fill: a run inside it with the line outside it just before
/// and just after.
pub fn chords(trail: &[Point], inside: impl Fn(Point) -> Option<bool>) -> Vec<Vec<Point>> {
    let (mut out, mut run, mut entered) = (Vec::new(), Vec::new(), false);
    for p in walk(trail) {
        match inside(p) {
            Some(false) => {
                if entered && !run.is_empty() {
                    out.push(std::mem::take(&mut run));
                }
                run.clear();
                entered = true;
            }
            Some(true) if entered => run.push(p),
            _ => {}
        }
    }
    out
}

/// Whether the chords `cut` would part `shape`: one runs from a boundary back to
/// the same one, or closes a loop of boundaries joined by others. A boundary is a
/// set of subpaths whose edges meet; a chord between two of them only joins them,
/// as a cut from a ring into its hole does.
fn chords_part(shape: &BezPath, cut: &[Vec<Point>]) -> Option<usize> {
    let subs = mastik_core::geometry::subpaths(shape);
    let edges: Vec<Vec<(Point, Point)>> = subs.iter().map(common::flat).collect();
    let mut joined: Vec<usize> = (0..subs.len()).collect();
    fn root(joined: &mut [usize], mut i: usize) -> usize {
        while joined[i] != i {
            joined[i] = joined[joined[i]];
            i = joined[i];
        }
        i
    }
    let meet = |a: &[(Point, Point)], b: &[(Point, Point)]| {
        a.iter().any(|(p, q)| {
            b.iter().any(|(r, s)| {
                let (d1, d2) = ((*q - *p).cross(*r - *p), (*q - *p).cross(*s - *p));
                let (d3, d4) = ((*s - *r).cross(*p - *r), (*s - *r).cross(*q - *r));
                d1 * d2 <= 0.0 && d3 * d4 <= 0.0
            })
        })
    };
    for i in 0..subs.len() {
        for j in i + 1..subs.len() {
            if meet(&edges[i], &edges[j]) {
                let (a, b) = (root(&mut joined, i), root(&mut joined, j));
                joined[a] = b;
            }
        }
    }
    let nearest = |p: Point| {
        (0..subs.len())
            .min_by(|&a, &b| {
                let d = |k: usize| {
                    subs[k]
                        .segments()
                        .map(|s| {
                            mastik_core::kurbo::ParamCurveNearest::nearest(&s, p, 1e-6).distance_sq
                        })
                        .fold(f64::INFINITY, f64::min)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap_or(0)
    };
    for (k, chord) in cut.iter().enumerate() {
        let (Some(a), Some(b)) = (chord.first(), chord.last()) else {
            continue;
        };
        let (ra, rb) = (
            root(&mut joined, nearest(*a)),
            root(&mut joined, nearest(*b)),
        );
        if ra == rb {
            return Some(k);
        }
        joined[ra] = rb;
    }
    None
}

/// The shapes: the catalogue's, read non-zero, and those whose fill rule matters.
///
/// A subpath that crosses itself (a pentagram, a bowtie) is left out: the knife
/// reads it as a single-operand union does, which does not resolve the crossing,
/// so a pentagram comes apart in overlapping pieces (non-zero) or pieces filling
/// its hole (even-odd), and a bowtie is not cut.
fn shapes() -> Vec<(String, BezPath, FillRule)> {
    let square = |x: f64, y: f64, s: f64| Rect::new(x, y, x + s, y + s).to_path(0.1);
    let mut overlapping = square(0.0, 0.0, 100.0);
    overlapping.extend(square(50.0, 50.0, 100.0).iter());
    let mut nested = square(0.0, 0.0, 100.0);
    nested.extend(square(30.0, 30.0, 40.0).iter());
    let mut out: Vec<(String, BezPath, FillRule)> = common::closed_shapes()
        .into_iter()
        .map(|(n, p)| (n.to_string(), p, FillRule::NonZero))
        .collect();
    out.extend([
        (
            "overlapping squares".into(),
            overlapping.clone(),
            FillRule::NonZero,
        ),
        (
            "overlapping squares even-odd".into(),
            overlapping,
            FillRule::EvenOdd,
        ),
        ("nested same way".into(), nested.clone(), FillRule::NonZero),
        ("nested same way even-odd".into(), nested, FillRule::EvenOdd),
    ]);
    out
}

/// The lines cut across a shape whose box is `b`, whose path starts at `vertex`
/// and whose first segment runs `edge`.
fn trails(b: Rect, vertex: Point, edge: (Point, Point), seed: u64) -> Vec<(String, Vec<Point>)> {
    let (c, w, h) = (b.center(), b.width(), b.height());
    let reach = (w * w + h * h).sqrt() + 30.0;
    let at = |fx: f64, fy: f64| Point::new(b.x0 + fx * w, b.y0 + fy * h);
    let mut out: Vec<(String, Vec<Point>)> = vec![
        (
            "across".into(),
            vec![
                Point::new(b.x0 - 20.0, c.y + 0.13 * h),
                Point::new(b.x1 + 20.0, c.y + 0.13 * h),
            ],
        ),
        (
            "down".into(),
            vec![
                Point::new(c.x - 0.11 * w, b.y0 - 20.0),
                Point::new(c.x - 0.11 * w, b.y1 + 20.0),
            ],
        ),
        (
            "diagonal".into(),
            vec![
                Point::new(b.x0 - 15.0, b.y0 - 10.0),
                Point::new(b.x1 + 10.0, b.y1 + 15.0),
            ],
        ),
        (
            "zigzag".into(),
            (0..=6)
                .map(|k| {
                    let fy = if k % 2 == 0 { 0.27 } else { 0.71 };
                    Point::new(b.x0 - 20.0 + (w + 40.0) * k as f64 / 6.0, b.y0 + fy * h)
                })
                .collect(),
        ),
        (
            "ending inside".into(),
            vec![Point::new(b.x0 - 20.0, c.y + 3.0), c],
        ),
        (
            "inside only".into(),
            vec![at(0.45, 0.4), at(0.55, 0.6), at(0.4, 0.55)],
        ),
        (
            "missing".into(),
            vec![
                Point::new(b.x0 - 20.0, b.y0 - 20.0),
                Point::new(b.x1 + 20.0, b.y0 - 25.0),
            ],
        ),
        (
            // A freehand X in one stroke, looping round outside.
            "loop".into(),
            vec![
                Point::new(b.x0 - 10.0, b.y0 + 0.3 * h),
                Point::new(b.x1 + 10.0, b.y0 + 0.7 * h),
                Point::new(b.x1 + 10.0, b.y1 + 20.0),
                Point::new(b.x0 - 10.0, b.y1 + 20.0),
                Point::new(b.x0 - 10.0, b.y0 + 0.7 * h),
                Point::new(b.x1 + 10.0, b.y0 + 0.3 * h),
            ],
        ),
    ];
    let unit = |v: Vec2| (v.hypot() > 1e-9).then(|| v.normalize());
    let toward = unit(vertex - c).unwrap_or(Vec2::new(1.0, 0.0));
    out.push((
        "through a vertex".into(),
        vec![vertex + toward * 30.0, vertex - toward * reach],
    ));
    if let Some(u) = unit(edge.1 - edge.0) {
        out.push((
            "along an edge".into(),
            vec![edge.0 - u * 30.0, edge.1 + u * 30.0],
        ));
        out.push((
            "onto an edge".into(),
            vec![edge.0 - u * 30.0, edge.0.midpoint(edge.1)],
        ));
    }
    let mut rng = Rng(seed);
    for k in 0..4 {
        let n = 2 + (rng.next() * 4.0) as usize;
        let pts = (0..n)
            .map(|_| at(1.6 * rng.next() - 0.3, 1.6 * rng.next() - 0.3))
            .collect();
        out.push((format!("random {k}"), pts));
    }
    out
}

/// Everything wrong with cutting `shape`, filled by `rule`, along `trail`.
fn knife_case(shape: &BezPath, rule: FillRule, trail: &[Point]) -> Vec<String> {
    let mut scene = Scene::new();
    let id = scene.path(shape, rule);
    let before = scene.doc.clone();
    let res = Resolved::rebuild(&scene.doc);
    let (tx, cut) = match knife::cut(&scene.doc, &res, &mut scene.ids, scene.page, &[id], trail) {
        Ok(done) => done,
        Err(e) => return vec![format!("the cut failed: {e:?}")],
    };
    let mut out = Vec::new();
    if cut.shapes == 0 {
        if !tx.0.is_empty() {
            out.push("parted nothing, yet changed the document".into());
        }
    } else if let Err(e) = scene.doc.apply(&tx) {
        return vec![format!("the cut did not apply: {e:?}")];
    }
    let original = fill_of(shape, rule);
    let layers = scene.layers();
    if cut.shapes == 0 && scene.doc != before {
        out.push("parted nothing, yet the document moved".into());
    }
    if cut.shapes == 1 && cut.pieces != layers.len() {
        out.push(format!(
            "{} pieces reported, {} made",
            cut.pieces,
            layers.len()
        ));
    }
    let pieces: Vec<Fill> = layers.iter().map(|(_, p, r)| fill_of(p, *r)).collect();
    let area = shape.bounding_box().inflate(10.0, 10.0);
    let (mut wrong, mut overlap, mut first) = (0, 0, None);
    for i in 0..=common::GRID {
        for j in 0..=common::GRID {
            let p = Point::new(
                area.x0 + area.width() * i as f64 / common::GRID as f64,
                area.y0 + area.height() * j as f64 / common::GRID as f64,
            );
            let reads: Vec<Option<bool>> = pieces.iter().map(|f| f.contains(p)).collect();
            if reads.iter().filter(|r| **r == Some(true)).count() > 1 {
                overlap += 1;
            }
            let any = reads.iter().copied().fold(Some(false), common::or);
            if let (Some(want), Some(got)) = (original.contains(p), any)
                && want != got
            {
                wrong += 1;
                first.get_or_insert((p, want));
            }
        }
    }
    if let Some((p, want)) = first {
        out.push(format!(
            "{wrong} points where the pieces differ from the shape, first ({:.1}, {:.1}) should be {}",
            p.x,
            p.y,
            if want { "filled" } else { "empty" }
        ));
    }
    if overlap > 0 {
        out.push(format!("{overlap} points inside two pieces"));
    }
    let cut_along = chords(trail, |p| original.contains(p));
    if cut.shapes == 0 {
        // Nothing parted: right only where every chord merely joins two boundaries.
        if let Some(k) = chords_part(shape, &cut_along) {
            let p = cut_along[k][cut_along[k].len() / 2];
            out.push(format!(
                "parted nothing, yet the chord through ({:.1}, {:.1}) parts the shape",
                p.x, p.y
            ));
        }
        return out;
    }
    let spans: Vec<Point> = cut_along
        .iter()
        .flatten()
        .filter(|p| pieces.iter().any(|f| f.contains(**p) == Some(true)))
        .copied()
        .collect();
    if let Some(p) = spans.first() {
        out.push(format!(
            "{} points of the cut inside a piece, first ({:.1}, {:.1})",
            spans.len(),
            p.x,
            p.y
        ));
    }
    out
}

/// A shape, its fill rule and the line cut across it.
type Case = (BezPath, FillRule, Vec<Point>);

/// Every shape cut along every line: the pieces tile the shape, never overlap,
/// and none spans the cut. The catalogue holds the inputs that exposed the knife's
/// defects: a pen square cut through two corners and a circle along its first
/// segment's chord (crossings lost at a segment's end), and overlapping squares
/// (crossing rings left to the surgery).
///
/// flip: `crossings` without `straightened` → fails at "pen square / through a
/// vertex"; without its hit check → "circle r120 / along an edge"; `parted`
/// without `overlapping_faces` → the overlapping squares; `cut_piece` sending each
/// hole to the other loop → the donut.
#[test]
fn knife_cuts_match_the_oracle() {
    let mut cases: Vec<(String, Case)> = Vec::new();
    for (s, (name, shape, rule)) in shapes().into_iter().enumerate() {
        let segs: Vec<_> = shape.segments().collect();
        let edge = segs
            .first()
            .map_or((Point::ZERO, Point::ZERO), |e| (e.start(), e.end()));
        let vertex = segs.first().map_or(Point::ZERO, |e| e.eval(0.0));
        for (t, trail) in trails(shape.bounding_box(), vertex, edge, 0x9E37 + s as u64) {
            cases.push((format!("{name} / {t}"), (shape.clone(), rule, trail)));
        }
    }
    common::run_all(&cases, |(shape, rule, trail)| {
        knife_case(shape, *rule, trail)
    });
}
