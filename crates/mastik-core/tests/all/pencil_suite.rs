//! The pencil's fit (`build::freehand_outline`, over `fit::fit_open` and
//! `fit::fit_closed`) over drawn strokes: hand-drawn loops and lines, strokes that
//! backtrack, pause, nearly close, are tiny, straight or very long, and seeded
//! random ones. Each fit is checked against what it promises rather than a
//! stored answer: every sample lies within the accuracy of the curve, the curve
//! keeps to the trail between them (as closely for the fit alone, within a few
//! accuracies once the pencil has straightened it), the corners are kept (the
//! ones the stroke turns at and the ones it is told to keep), no cubic loops wider
//! than the accuracy, and it is one subpath, open or closed as asked, from the
//! stroke's first sample to its last.

use crate::common;
use mastik_core::build::{FREEHAND_CORNER_DEG, freehand_outline};
use mastik_core::fit::{fit_closed, fit_open};
use mastik_core::kurbo::{
    BezPath, ParamCurve, ParamCurveExtrema, ParamCurveNearest, PathEl, PathSeg, Point, Rect, Vec2,
};
use std::f64::consts::TAU;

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

/// A drawn stroke and how it is fitted.
struct Stroke {
    points: Vec<Point>,
    closed: bool,
    /// Samples kept as corner anchors, as a held Shift leaves them.
    corners: Vec<usize>,
    accuracy: f64,
    /// Samples the stroke turns at sharply on any scale, which must keep an anchor.
    sharp: Vec<usize>,
}

fn stroke(points: Vec<Point>, closed: bool, accuracy: f64) -> Stroke {
    Stroke {
        points,
        closed,
        corners: Vec::new(),
        accuracy,
        sharp: Vec::new(),
    }
}

/// A deterministic wobble in [-1, 1], for a hand's shake.
fn wobble(i: usize) -> f64 {
    ((i as f64 * 12.9898).sin() * 43758.5453).rem_euclid(1.0) * 2.0 - 1.0
}

/// `n` samples round a circle of radius `r`, `turn` of the way round, shaken by
/// up to `jitter`.
fn arc(c: Point, r: f64, n: usize, turn: f64, jitter: f64) -> Vec<Point> {
    (0..n)
        .map(|i| {
            let a = turn * TAU * i as f64 / n as f64;
            let rr = r + jitter * wobble(i);
            c + Vec2::new(rr * a.cos(), rr * a.sin())
        })
        .collect()
}

/// Samples `step` apart along the polyline through `corners`, each corner a sample.
fn walk(corners: &[Point], step: f64) -> (Vec<Point>, Vec<usize>) {
    let mut pts = vec![corners[0]];
    let mut at = Vec::new();
    for w in corners.windows(2) {
        let n = ((w[1] - w[0]).hypot() / step).ceil().max(1.0) as usize;
        pts.extend((1..=n).map(|k| w[0].lerp(w[1], k as f64 / n as f64)));
        at.push(pts.len() - 1);
    }
    at.pop();
    (pts, at)
}

fn inputs() -> Vec<(String, Stroke)> {
    let mut v: Vec<(String, Stroke)> = Vec::new();
    let o = Point::new(200.0, 200.0);
    for acc in [0.15, 1.5, 6.0] {
        v.push((
            format!("hand-drawn circle at {acc}"),
            stroke(arc(o, 80.0, 180, 1.0, 0.4), true, acc),
        ));
        v.push((
            format!("small loop at {acc}"),
            stroke(arc(o, 6.0, 30, 1.0, 0.1), true, acc),
        ));
        v.push((
            format!("nearly closed circle, left open, at {acc}"),
            stroke(arc(o, 60.0, 120, 0.97, 0.2), false, acc),
        ));
        v.push((
            format!("nearly closed circle, closed, at {acc}"),
            stroke(arc(o, 60.0, 120, 0.97, 0.2), true, acc),
        ));
        v.push((
            format!("overshot circle, closed, at {acc}"),
            stroke(arc(o, 60.0, 130, 1.05, 0.2), true, acc),
        ));
        let line: Vec<Point> = (0..=150)
            .map(|i| Point::new(i as f64 * 2.0, 0.3 * wobble(i)))
            .collect();
        v.push((format!("shaky line at {acc}"), stroke(line, false, acc)));
        let straight: Vec<Point> = (0..=100)
            .map(|i| Point::new(i as f64 * 3.0, i as f64 * 1.5))
            .collect();
        v.push((
            format!("straight line at {acc}"),
            stroke(straight, false, acc),
        ));
        v.push((
            format!("two samples at {acc}"),
            stroke(
                vec![Point::new(0.0, 0.0), Point::new(40.0, 10.0)],
                false,
                acc,
            ),
        ));
        // Out and straight back along itself, and back a little to one side.
        let (there_back, tip) = walk(
            &[
                Point::new(0.0, 0.0),
                Point::new(200.0, 0.0),
                Point::new(0.0, 0.0),
            ],
            2.0,
        );
        v.push((
            format!("backtrack on itself at {acc}"),
            Stroke {
                sharp: tip,
                ..stroke(there_back, false, acc)
            },
        ));
        let (hairpin, tip) = walk(
            &[
                Point::new(0.0, 0.0),
                Point::new(200.0, 0.0),
                Point::new(10.0, 8.0),
            ],
            2.0,
        );
        v.push((
            format!("hairpin at {acc}"),
            Stroke {
                sharp: tip,
                ..stroke(hairpin, false, acc)
            },
        ));
        // A pause: the pointer resting, then shaking in place, mid-stroke and at
        // both ends.
        let mut paused: Vec<Point> = vec![Point::new(0.0, 0.0); 5];
        let curve = arc(Point::new(100.0, 0.0), 100.0, 60, 0.5, 0.0);
        paused.extend(curve.iter().rev().take(30).copied());
        let rest = *paused.last().unwrap();
        paused.extend((0..20).map(|i| rest + Vec2::new(0.05 * wobble(i), 0.05 * wobble(i + 7))));
        paused.extend(curve.iter().rev().skip(30).copied());
        let end = *paused.last().unwrap();
        paused.extend(std::iter::repeat_n(end, 6));
        v.push((
            format!("pausing at {acc}"),
            stroke(paused.clone(), false, acc),
        ));
        v.push((
            format!("pausing, closed, at {acc}"),
            stroke(paused, true, acc),
        ));
        // Every sample the same point, and every sample within a hair of one.
        v.push((
            format!("a dot at {acc}"),
            stroke(vec![Point::new(5.0, 5.0); 12], false, acc),
        ));
        v.push((
            format!("a scribble smaller than the accuracy at {acc}"),
            stroke(
                (0..40)
                    .map(|i| Point::new(0.1 * wobble(i), 0.1 * wobble(i + 3)))
                    .collect(),
                false,
                acc,
            ),
        ));
        // A zigzag whose tips are corners.
        let tips: Vec<Point> = (0..=8)
            .map(|i| Point::new(i as f64 * 40.0, if i % 2 == 0 { 0.0 } else { 60.0 }))
            .collect();
        let (zig, tip) = walk(&tips, 2.0);
        v.push((
            format!("zigzag at {acc}"),
            Stroke {
                sharp: tip,
                ..stroke(zig, false, acc)
            },
        ));
        // A square drawn in one stroke, closed, its corners sharp.
        let sq = [
            Point::new(0.0, 0.0),
            Point::new(120.0, 0.0),
            Point::new(120.0, 120.0),
            Point::new(0.0, 120.0),
            Point::new(0.0, 0.0),
        ];
        let (mut square, mut tip) = walk(&sq, 2.0);
        square.pop();
        tip.push(0);
        v.push((
            format!("square at {acc}"),
            Stroke {
                sharp: tip,
                ..stroke(square, true, acc)
            },
        ));
        // Shift runs: corners kept however little the stroke turns there.
        let wave: Vec<Point> = (0..=200)
            .map(|i| Point::new(i as f64 * 2.0, 30.0 * (i as f64 / 25.0).sin()))
            .collect();
        v.push((
            format!("wave with kept corners at {acc}"),
            Stroke {
                corners: vec![37, 100, 101, 160],
                ..stroke(wave.clone(), false, acc)
            },
        ));
        v.push((
            format!("wave, closed, with kept corners at {acc}"),
            Stroke {
                corners: vec![0, 50, 150],
                ..stroke(wave, true, acc)
            },
        ));
        // A figure eight, crossing itself.
        let eight: Vec<Point> = (0..200)
            .map(|i| {
                let a = TAU * i as f64 / 200.0;
                o + Vec2::new(100.0 * a.sin(), 50.0 * (2.0 * a).sin())
            })
            .collect();
        v.push((format!("figure eight at {acc}"), stroke(eight, true, acc)));
        // A spiral inwards.
        let spiral: Vec<Point> = (0..400)
            .map(|i| {
                let a = 4.0 * TAU * i as f64 / 400.0;
                let r = 150.0 - 0.35 * i as f64;
                o + Vec2::new(r * a.cos(), r * a.sin())
            })
            .collect();
        v.push((format!("spiral at {acc}"), stroke(spiral, false, acc)));
    }
    // Very long: thousands of samples over tens of thousands of units.
    let long: Vec<Point> = (0..6000)
        .map(|i| {
            let x = i as f64 * 5.0;
            Point::new(x, 200.0 * (x / 700.0).sin() + 40.0 * (x / 90.0).sin())
        })
        .collect();
    v.push(("very long wave".into(), stroke(long, false, 1.5)));
    // Seeded random strokes, the hand shaking by less than the accuracy, as the
    // pencil's samples a point apart against its 1.5pt do.
    for seed in 0..600u64 {
        v.push((format!("random seed {seed}"), wandering(seed, false)));
    }
    v
}

/// A seeded random stroke: a smooth wandering path, sampled as a hand moves it,
/// shaken by up to 0.6 units within the accuracy, or by up to twice the accuracy
/// when `past`.
fn wandering(seed: u64, past: bool) -> Stroke {
    let mut rng = Lcg(seed * 7919 + 3);
    let n = 40 + (rng.next() * 300.0) as usize;
    let mut p = Point::new(rng.range(0.0, 300.0), rng.range(0.0, 300.0));
    let mut heading = rng.range(0.0, TAU);
    let mut turn = 0.0;
    let step = rng.range(0.5, 6.0);
    let acc = [0.3, 1.5, 4.0][(rng.next() * 3.0) as usize % 3];
    let shake = match past {
        true => rng.range(0.0, 2.0 * acc),
        false => rng.range(0.0, 0.6).min(acc),
    };
    let mut pts = Vec::with_capacity(n);
    for _ in 0..n {
        turn = 0.8 * turn + rng.range(-0.15, 0.15);
        heading += turn;
        // Now and then the hand stops, or turns sharply.
        if rng.next() < 0.03 {
            heading += rng.range(-2.5, 2.5);
        }
        let moving = rng.next() > 0.05;
        if moving {
            p += Vec2::new(heading.cos(), heading.sin()) * step;
        }
        pts.push(p + Vec2::new(rng.range(-shake, shake), rng.range(-shake, shake)));
    }
    let closed = rng.next() < 0.3;
    stroke(pts, closed, acc)
}

/// The distance from `p` to the path whose segments and their boxes are `segs`.
fn to_curve(segs: &[(PathSeg, Rect)], p: Point) -> f64 {
    let box_dist = |r: &Rect| {
        let dx = (r.x0 - p.x).max(p.x - r.x1).max(0.0);
        let dy = (r.y0 - p.y).max(p.y - r.y1).max(0.0);
        dx.hypot(dy)
    };
    let mut best = f64::INFINITY;
    for (s, r) in segs {
        if box_dist(r) < best {
            best = best.min(s.nearest(p, 1e-12).distance_sq.sqrt());
        }
    }
    best
}

/// The distance from `p` to the polyline `edges`.
fn to_trail(edges: &[(Point, Point)], p: Point) -> f64 {
    edges
        .iter()
        .map(|(a, b)| {
            let ab = *b - *a;
            let t = ((p - *a).dot(ab) / ab.hypot2().max(1e-18)).clamp(0.0, 1.0);
            (*a + ab * t - p).hypot()
        })
        .fold(f64::INFINITY, f64::min)
}

/// Everything a fit of `s` promises and `fitted` breaks, the samples allowed
/// `reach` of it and the curve `stray` of the trail.
fn fit_case(s: &Stroke, fitted: &BezPath, reach: f64, stray: f64) -> Vec<String> {
    let mut out = Vec::new();
    let pts = &s.points;
    let n = pts.len();
    if n < 2 {
        if !fitted.elements().is_empty() {
            out.push("a stroke of under two samples draws something".into());
        }
        return out;
    }
    let subs = mastik_core::geometry::subpaths(fitted);
    let closes = |p: &BezPath| matches!(p.elements().last(), Some(PathEl::ClosePath));
    if subs.len() != 1 {
        out.push(format!("{} subpaths", subs.len()));
        return out;
    }
    let closed = s.closed && n >= 3;
    if closes(fitted) != closed {
        out.push(format!("closed is {}, asked {closed}", closes(fitted)));
    }
    let anchors: Vec<Point> = fitted
        .elements()
        .iter()
        .filter_map(|e| e.end_point())
        .collect();
    if !closed {
        let (first, last) = (anchors[0], anchors[anchors.len() - 1]);
        if first != pts[0] || last != pts[n - 1] {
            out.push(format!(
                "runs from ({:.2}, {:.2}) to ({:.2}, {:.2}), not the stroke's ends",
                first.x, first.y, last.x, last.y
            ));
        }
    }
    let segs: Vec<(PathSeg, Rect)> = fitted
        .segments()
        .map(|g| (g, ParamCurveExtrema::bounding_box(&g)))
        .collect();
    // Every sample is within reach of the curve.
    let (worst, at) = pts
        .iter()
        .map(|p| (to_curve(&segs, *p), *p))
        .fold((0.0, Point::ZERO), |m, x| if x.0 > m.0 { x } else { m });
    if worst > reach {
        out.push(format!(
            "the sample at ({:.1}, {:.1}) is {worst:.3} from the curve, over {reach:.3}",
            at.x, at.y
        ));
    }
    // The curve keeps by the trail between them.
    let mut edges: Vec<(Point, Point)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
    if closed {
        edges.push((pts[n - 1], pts[0]));
    }
    let mut far = (0.0, Point::ZERO);
    for (g, _) in &segs {
        for k in 0..=24 {
            let p = g.eval(k as f64 / 24.0);
            let d = to_trail(&edges, p);
            if d > far.0 {
                far = (d, p);
            }
        }
    }
    if far.0 > stray {
        out.push(format!(
            "the curve strays {:.3} from the trail at ({:.1}, {:.1}), {:.2} accuracies",
            far.0,
            far.1.x,
            far.1.y,
            far.0 / s.accuracy
        ));
    }
    // Kept corners are anchors where the samples were; sharp turns keep one near.
    for &i in &s.corners {
        if !anchors.iter().any(|a| (*a - pts[i]).hypot() < 1e-9) {
            out.push(format!("the kept corner at sample {i} is no anchor"));
        }
    }
    for &i in &s.sharp {
        if !anchors.iter().any(|a| (*a - pts[i]).hypot() <= reach) {
            out.push(format!(
                "the corner at ({:.1}, {:.1}) is lost",
                pts[i].x, pts[i].y
            ));
        }
    }
    // A cubic that crosses itself in a loop wider than the accuracy has looped; a
    // smaller one is a sharp turn drawn within it.
    for (g, _) in &segs {
        if let Some((p, size)) = self_crossing(&g.to_cubic())
            && size > s.accuracy
        {
            out.push(format!(
                "a curve loops {size:.2} wide at ({:.1}, {:.1})",
                p.x, p.y
            ));
            break;
        }
    }
    out
}

/// Where `c` crosses itself, if it does, and how far the loop it closes gets
/// from there: two of its chords at 64 steps that are not neighbours cross.
fn self_crossing(c: &mastik_core::kurbo::CubicBez) -> Option<(Point, f64)> {
    let pts: Vec<Point> = (0..=64).map(|k| c.eval(k as f64 / 64.0)).collect();
    let cross = |a: Point, b: Point, p: Point, q: Point| {
        let (r, s) = (b - a, q - p);
        let den = r.cross(s);
        if den.abs() < 1e-12 {
            return None;
        }
        let t = (p - a).cross(s) / den;
        let u = (p - a).cross(r) / den;
        (t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0).then(|| a + r * t)
    };
    for i in 0..64 {
        for j in i + 2..64 {
            if let Some(x) = cross(pts[i], pts[i + 1], pts[j], pts[j + 1]) {
                let size = pts[i + 1..=j]
                    .iter()
                    .map(|p| (*p - x).hypot())
                    .fold(0.0, f64::max);
                return Some((x, size));
            }
        }
    }
    None
}

/// [`fit_case`] for the fit alone: every sample within the accuracy, and the curve
/// between two of them too, but for a peak between the three places it is checked at.
fn alone_case(s: &Stroke, fitted: &BezPath) -> Vec<String> {
    fit_case(s, fitted, s.accuracy + 1e-9, 1.1 * s.accuracy)
}

/// [`fit_case`] for the pencil, whose straightening moves a curve further.
fn pencil_case(s: &Stroke, fitted: &BezPath) -> Vec<String> {
    fit_case(s, fitted, 1.25 * s.accuracy + 1e-9, 2.5 * s.accuracy)
}

/// What the pencil draws keeps the fit's promises. Its lines are straightened
/// after the fit, which may move them a quarter of the accuracy further.
#[test]
fn the_pencil_keeps_its_promises() {
    common::run_all(&inputs(), |s: &Stroke| {
        let fitted = freehand_outline(&s.points, s.closed, &s.corners, s.accuracy);
        pencil_case(s, &fitted)
    });
}

/// The fit alone, at the pencil's corner angle, puts every sample within its
/// accuracy.
#[test]
fn the_fit_keeps_its_promises() {
    common::run_all(&inputs(), |s: &Stroke| {
        if !s.corners.is_empty() {
            return Vec::new();
        }
        let fitted = match s.closed && s.points.len() >= 3 {
            true => fit_closed(&s.points, s.accuracy, FREEHAND_CORNER_DEG),
            false => fit_open(&s.points, s.accuracy, FREEHAND_CORNER_DEG),
        };
        alone_case(s, &fitted)
    });
}

/// A drawn stroke comes back as few segments as its shape needs: a straight
/// line as one, a hand-drawn circle as a handful of curves.
#[test]
fn the_pencil_reduces_strokes() {
    let inputs: std::collections::HashMap<String, Stroke> = inputs().into_iter().collect();
    for (name, at_most) in [
        ("straight line at 1.5", 1),
        ("shaky line at 1.5", 1),
        ("hand-drawn circle at 1.5", 8),
        ("square at 1.5", 4),
        ("zigzag at 1.5", 8),
        ("backtrack on itself at 1.5", 2),
    ] {
        let s = &inputs[name];
        let fitted = freehand_outline(&s.points, s.closed, &s.corners, s.accuracy);
        let n = fitted.segments().count();
        assert!(
            n <= at_most,
            "{name}: {n} segments, wanted at most {at_most}"
        );
    }
}

/// A hand shaking by up to twice the accuracy, over samples closer than it, can
/// double the trail back; the fit and the pencil still keep every promise.
///
/// flip: `max_error` without `cubic_loop` → fails at "loops"; without its check
/// between samples → "strays" (seeds 1970 and 2208); `fit_run` drawing the chord
/// when its depth runs out → "the sample" (seed 14077), and curving between two
/// points whatever the bow → "strays" (seed 1231); `straightened` taking a
/// handle past an end as on the chord → "the sample", pencil only (seed 82).
#[test]
fn a_shake_past_the_accuracy_keeps_the_promises() {
    // Three later seeds too, whose fit runs out of depth.
    let cases: Vec<(String, Stroke)> = (0..2500u64)
        .chain([14077, 14637, 15297])
        .map(|seed| (format!("shaky seed {seed}"), wandering(seed, true)))
        .collect();
    common::run_all(&cases, |s: &Stroke| {
        let fitted = match s.closed && s.points.len() >= 3 {
            true => fit_closed(&s.points, s.accuracy, FREEHAND_CORNER_DEG),
            false => fit_open(&s.points, s.accuracy, FREEHAND_CORNER_DEG),
        };
        let pencil = freehand_outline(&s.points, s.closed, &s.corners, s.accuracy);
        let mut out = alone_case(s, &fitted);
        out.extend(
            pencil_case(s, &pencil)
                .into_iter()
                .map(|e| format!("pencil: {e}")),
        );
        out
    });
}
