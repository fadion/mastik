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

use crate::common::scene::{Rng, Scene, chords, fill_of};
use crate::common::{self, Fill};
use mastik_core::kurbo::{BezPath, ParamCurve, Point, Rect, Shape, Vec2};
use mastik_core::{FillRule, Resolved, knife};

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

/// The shapes: the catalogue's, read non-zero, and those whose fill rule matters,
/// subpaths that cross themselves among them.
fn shapes() -> Vec<(String, BezPath, FillRule)> {
    let square = |x: f64, y: f64, s: f64| Rect::new(x, y, x + s, y + s).to_path(0.1);
    let mut overlapping = square(0.0, 0.0, 100.0);
    overlapping.extend(square(50.0, 50.0, 100.0).iter());
    let mut nested = square(0.0, 0.0, 100.0);
    nested.extend(square(30.0, 30.0, 40.0).iter());
    let at = |k: usize| {
        let a = k as f64 / 10.0 * std::f64::consts::TAU - std::f64::consts::TAU / 4.0;
        (100.0 * a.cos(), 100.0 * a.sin())
    };
    let pentagram = common::polygon(&(0..5).map(|k| at(4 * k)).collect::<Vec<_>>());
    let bowtie = common::polygon(&[(0.0, 0.0), (100.0, 60.0), (100.0, 0.0), (0.0, 60.0)]);
    // An anchor where it crosses itself.
    let anchored = common::polygon(&[
        (0.0, 0.0),
        (50.0, 30.0),
        (100.0, 60.0),
        (100.0, 0.0),
        (0.0, 60.0),
    ]);
    // Two squares sharing a band far thinner than any face the shape builder keeps.
    let mut hair = square(0.0, 0.0, 100.0);
    hair.extend(square(99.96, 0.0, 100.0).iter());
    let eight = BezPath::from_svg(
        "M0,50 C0,-10 100,110 100,50 C100,-10 0,110 0,50 Z M150,0 C330,120 70,120 250,0 Z",
    )
    .expect("a figure eight, and a cubic that loops through itself");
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
        ("pentagram".into(), pentagram.clone(), FillRule::NonZero),
        ("pentagram even-odd".into(), pentagram, FillRule::EvenOdd),
        ("bowtie".into(), bowtie, FillRule::NonZero),
        ("bowtie anchored".into(), anchored, FillRule::NonZero),
        ("overlap by a hair".into(), hair, FillRule::NonZero),
        ("curved eights".into(), eight.clone(), FillRule::NonZero),
        ("curved eights even-odd".into(), eight, FillRule::EvenOdd),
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
/// segment's chord (crossings lost at a segment's end), overlapping squares
/// (crossing rings left to the surgery), and subpaths that cross themselves.
///
/// flip: `crossings` without `straightened` → fails at "pen square / through a
/// vertex"; without its hit check → "circle r120 / along an edge"; `parted`
/// without `overlapping_faces` → the overlapping squares; `cut_piece` sending each
/// hole to the other loop → the donut; `parted` without `boolean::untangled` →
/// the bowtie and the curved eights; `overlapping_faces` ignoring `untangled` →
/// "pentagram even-odd", and reading `regions` without the slivers → "overlap by a
/// hair".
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
