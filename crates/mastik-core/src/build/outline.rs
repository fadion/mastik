//! The path kernel with no document: simplifying, freehand fitting, offsetting
//! and stroking an outline, as polygons flattened and refitted with curves.

use crate::node::{NodeKind, Stroke};
use crate::op::OpError;

/// How far *Simplify* may move a path's outline, in the layer's own units: half a
/// pixel at 100%.
pub const SIMPLIFY_ACCURACY: f64 = 0.5;

/// The least accuracy [`simplify_outline_within`] fits to: the outline is
/// flattened finer than this first, so a smaller one would chase the chords.
pub const SIMPLIFY_MIN_ACCURACY: f64 = 0.05;

/// The sharpest turn, in degrees, *Simplify* smooths over. A sharper one stays a
/// corner, so a drawn polyline loses its jitter and a real corner survives.
pub const SIMPLIFY_CORNER_DEG: f64 = 15.0;

/// The miter limit of the joins *Offset path* draws: a sharper corner's mitre is
/// clipped square at this many times the distance from it.
pub const OFFSET_MITER_LIMIT: f64 = 4.0;

/// The refit *Simplify* makes of a drawn outline, with no document: what
/// [`simplify_path`](super::simplify_path) writes when it has fewer segments than the path it replaces.
///
/// Each subpath is flattened and refitted with `fit`'s cubics, as *Offset path*'s
/// polygons are: `kurbo::simplify` wants a smooth source, and on a drawn polyline
/// it looped and strayed tens of units from the outline.
pub fn simplify_outline(path: &kurbo::BezPath) -> kurbo::BezPath {
    simplify_outline_within(path, SIMPLIFY_ACCURACY)
}

/// [`simplify_outline`] within `accuracy` of the outline rather than
/// [`SIMPLIFY_ACCURACY`]: the Clean up card's *Simplify*. A larger accuracy drops
/// more points and strays further.
pub fn simplify_outline_within(path: &kurbo::BezPath, accuracy: f64) -> kurbo::BezPath {
    let accuracy = accuracy.max(SIMPLIFY_MIN_ACCURACY);
    let mut out = kurbo::BezPath::new();
    for sub in crate::geometry::subpaths(path) {
        let closed = matches!(sub.elements().last(), Some(kurbo::PathEl::ClosePath));
        let Some(flat) = polyline(&sub, Flatten::chords(OFFSET_FLATTEN), 2) else {
            out.extend(sub.iter());
            continue;
        };
        let mut points: Vec<kurbo::Point> =
            flat.iter().map(|p| kurbo::Point::new(p[0], p[1])).collect();
        if closed && points.len() > 2 && points.first() == points.last() {
            points.pop();
        }
        let fitted = match closed && points.len() >= 3 {
            true => crate::fit::fit_closed(&points, accuracy, SIMPLIFY_CORNER_DEG),
            false => crate::fit::fit_open(&points, accuracy, SIMPLIFY_CORNER_DEG),
        };
        out.extend(straightened(&fitted, accuracy).iter());
    }
    out
}

/// The sharpest turn, in degrees, the pencil's fit smooths over. Wider than
/// [`SIMPLIFY_CORNER_DEG`]: read over the pencil's coarser reach, a hand's shake on a
/// small loop turns by more than 15°, and a corner drawn on purpose by far more.
pub const FREEHAND_CORNER_DEG: f64 = 45.0;

/// A freehand trail fitted as *Simplify* fits, within `accuracy`: what the pencil
/// draws. The samples at `corners` stay corner anchors however little they turn,
/// and `closed` fits the trail as a loop with no seam. Empty under two samples.
///
/// A closed trail with kept corners starts its loop at the first of them, so the
/// seam falls where there is a corner anyway.
pub fn freehand_outline(
    points: &[kurbo::Point],
    closed: bool,
    corners: &[usize],
    accuracy: f64,
) -> kurbo::BezPath {
    let n = points.len();
    if n < 2 {
        return kurbo::BezPath::new();
    }
    let mut stops: Vec<usize> = corners.iter().copied().filter(|&i| i < n).collect();
    stops.sort_unstable();
    stops.dedup();
    if closed && n >= 3 && stops.is_empty() {
        let fitted = crate::fit::fit_closed(points, accuracy, FREEHAND_CORNER_DEG);
        return straightened(&fitted, accuracy);
    }
    let runs: Vec<Vec<kurbo::Point>> = if closed && n >= 3 {
        (0..stops.len())
            .map(|k| {
                let end = stops.get(k + 1).copied().unwrap_or(stops[0] + n);
                (stops[k]..=end).map(|i| points[i % n]).collect()
            })
            .collect()
    } else {
        let mut ends = vec![0];
        ends.extend(stops.into_iter().filter(|&i| i > 0 && i + 1 < n));
        ends.push(n - 1);
        ends.windows(2)
            .map(|w| points[w[0]..=w[1]].to_vec())
            .collect()
    };
    let mut out = kurbo::BezPath::new();
    for run in runs.iter().filter(|r| r.len() >= 2) {
        let piece = crate::fit::fit_open(run, accuracy, FREEHAND_CORNER_DEG);
        // Each run after the first carries on from the corner the last one ended on.
        let skip = usize::from(!out.elements().is_empty());
        out.extend(piece.iter().skip(skip));
    }
    if closed && !out.elements().is_empty() {
        out.close_path();
    }
    straightened(&out, accuracy)
}

/// How far *Offset path*'s and *Outline stroke*'s polygons may stray from the
/// curves they stand for, in units, at most: a small offset or a thin stroke is cut
/// finer still, in proportion.
const OFFSET_FLATTEN: f64 = 0.05;

/// How far *Offset path*'s refit may stray from the offset polygon, in units, at
/// most: a small offset or contour is fitted closer still, in proportion.
const OFFSET_REFIT_ACCURACY: f64 = 0.1;

/// The sharpest turn, in degrees, *Offset path*'s refit runs a curve through. The
/// flattened polygon turns a few degrees at each vertex, a mitre far more.
const OFFSET_REFIT_CORNER_DEG: f64 = 20.0;

/// The longest first step of a staged offset ([`offset_stages`]), in units, unless
/// an eighth of the distance is longer.
const OFFSET_STAGE: f64 = 4.0;

/// The outline `distance` outside `path`, or inside it when negative, the path read
/// with `rule`, with corners mitred and the mitre clipped square at
/// [`OFFSET_MITER_LIMIT`] times the distance from the corner.
///
/// The arithmetic is i_overlay's polygon offset over the flattened outline,
/// refitted with curves after: an offset is all coincident and crossing edges,
/// which a curve boolean gets wrong. The polygon is offset with round joins, true
/// to its curves however coarsely they are cut, in [`offset_stages`]: a growth by
/// two distances is one growth after the other, and an early short step swallows
/// the detail that would make every vertex of a long one overlap thousands. Each
/// real corner's mitre is then added outside the shape, or cut from inside it, as a
/// wedge of its own. An open subpath has no inside, so it grows into a round-capped
/// stroke around it, a dot into a disc, and is left out of a shrink. A shrink that
/// erodes everything is `EmptyGeometry`.
pub fn offset_outline(
    path: &kurbo::BezPath,
    distance: f64,
    rule: crate::node::FillRule,
) -> Result<kurbo::BezPath, OpError> {
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::core::overlay_rule::OverlayRule;
    use i_overlay::float::simplify::SimplifyShape;
    use i_overlay::float::single::SingleFloatOverlay;
    use i_overlay::mesh::float::outline::offset::OutlineOffset;
    use i_overlay::mesh::float::stroke::offset::StrokeOffset;
    use i_overlay::mesh::float::style::{LineCap, LineJoin, OutlineStyle, StrokeStyle};
    if !distance.is_finite() {
        return Err(OpError::NonFinite);
    }
    if distance == 0.0 {
        return Ok(path.clone());
    }
    let (closed, open): (Vec<_>, Vec<_>) = crate::geometry::subpaths(path)
        .into_iter()
        .partition(|s| matches!(s.elements().last(), Some(kurbo::PathEl::ClosePath)));
    let grow = distance > 0.0;
    if !grow && closed.is_empty() {
        return Err(OpError::EmptyGeometry);
    }
    let h = distance.abs();
    let even_odd = rule == crate::node::FillRule::EvenOdd;
    let fill = match even_odd {
        true => FillRule::EvenOdd,
        false => FillRule::NonZero,
    };
    let flat = OFFSET_FLATTEN.min(h / 8.0);
    let how = Flatten {
        swallowed: h,
        ..Flatten::chords(flat)
    };
    let rings: Vec<Vec<[f64; 2]>> = closed.iter().filter_map(|s| polyline(s, how, 3)).collect();
    let (mut lines, mut dots) = (Vec::new(), Vec::new());
    for sub in open.iter().filter(|_| grow) {
        match polyline(sub, how, 2) {
            Some(line) => lines.push(line),
            None => dots.extend(sub.elements().first().and_then(|e| e.end_point())),
        }
    }
    let wedges = offset_wedges(&closed, &open, &rings, even_odd, h, grow, flat);
    let stages = offset_stages(h);
    // Each step's round joins within its share of the tolerance, so that together
    // they stray no further than one would.
    let step = |d: f64| round_step(d, flat / stages.len() as f64);
    let sign = distance.signum();
    // i_overlay asserts on bounds it cannot scale, so a panic is a refusal.
    let contours = std::panic::catch_unwind(|| {
        let h1 = stages[0];
        let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
        if !rings.is_empty() {
            // Read with the node's rule first: the outline wants outer rings one way
            // round and holes the other, which a drawn path does not promise.
            let region = rings.simplify_shape(fill);
            let style = OutlineStyle::new(sign * h1).line_join(LineJoin::Round(step(h1)));
            out.extend(region.outline(&style).into_iter().flatten());
        }
        if !lines.is_empty() {
            let round = LineCap::Round(step(h1));
            let style = StrokeStyle::new(2.0 * h1)
                .start_cap(round.clone())
                .end_cap(round)
                .line_join(LineJoin::Round(step(h1)));
            for line in &lines {
                out.extend(line.stroke(style.clone(), false).into_iter().flatten());
            }
        }
        let disc = |p: &kurbo::Point| dot(*p, h1, kurbo::Cap::Round, flat / stages.len() as f64);
        out.extend(dots.iter().filter_map(disc).map(outer));
        // United, so a stroke over the grown outline does not overlap it.
        let mut region = out.simplify_shape(FillRule::NonZero);
        for &d in &stages[1..] {
            let style = OutlineStyle::new(sign * d).line_join(LineJoin::Round(step(d)));
            region = region.outline(&style);
        }
        match (wedges.is_empty(), grow) {
            (true, _) => region,
            (false, true) => region.overlay(&wedges, OverlayRule::Union, FillRule::NonZero),
            (false, false) => region.overlay(&wedges, OverlayRule::Difference, FillRule::NonZero),
        }
    })
    .map_err(|_| OpError::EmptyGeometry)?;
    let bounds = kurbo::Shape::bounding_box(path);
    let size = bounds.width().max(bounds.height());
    // A grow keeps every contour around the shape, its smallest dot included, and
    // drops only a hole it nearly closed; a shrink drops the crumbs it erodes to.
    let specks = match grow {
        true => Specks::Holes,
        false => Specks::Outers,
    };
    let accuracy = OFFSET_REFIT_ACCURACY.min(h / 4.0);
    let result = refit(contours, accuracy, (0.01 * size).powi(2).min(1.0), specks);
    if result.elements().is_empty() {
        return Err(OpError::EmptyGeometry);
    }
    Ok(result)
}

/// The steps an offset of `h` is made in: a first of [`OFFSET_STAGE`] or an eighth
/// of `h`, whichever is longer, then each as long as all before it together, the
/// last whatever remains — at most four.
fn offset_stages(h: f64) -> Vec<f64> {
    let mut stages = vec![h.min(OFFSET_STAGE.max(h / 8.0))];
    let mut done = stages[0];
    while h - done > 1e-9 * h {
        let step = done.min(h - done);
        stages.push(step);
        done += step;
    }
    stages
}

/// The mitre wedges an offset of `h` adds at the real corners of the subpaths
/// `closed` (flattened as `rings`, read even-odd where `even_odd` says so) and, in a
/// grow, `open`: where two segments meet at an angle, not inside one.
///
/// A grow adds a ring's wedge where it points out of the shape, a shrink cuts it
/// where it points in; an open subpath's joints all grow. A wedge whose tip is
/// within `flat` of the round join already there is left out.
fn offset_wedges(
    closed: &[kurbo::BezPath],
    open: &[kurbo::BezPath],
    rings: &[Vec<[f64; 2]>],
    even_odd: bool,
    h: f64,
    grow: bool,
    flat: f64,
) -> Vec<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    let open = open.iter().filter(|_| grow).map(|s| (s, false));
    for (sub, is_ring) in closed.iter().map(|s| (s, true)).chain(open) {
        let segs: Vec<kurbo::PathSeg> = sub
            .segments()
            .filter(|seg| kurbo::ParamCurveArclen::arclen(seg, 1e-6) > 1e-9)
            .collect();
        let n = segs.len();
        let joints = if is_ring { n } else { n.saturating_sub(1) };
        for i in 0..joints {
            let (a, b) = (&segs[i], &segs[(i + 1) % n]);
            let Some(corner) = Corner::of(a, b) else {
                continue;
            };
            if h * (1.0 / corner.cos_half - 1.0) <= flat {
                continue;
            }
            if is_ring {
                // A step along the wedge's middle, well within the segments' first
                // flattened chords, which lie along their tangents (`polyline`).
                let shorter = kurbo::ParamCurveArclen::arclen(a, 1e-6)
                    .min(kurbo::ParamCurveArclen::arclen(b, 1e-6));
                let reach = 0.1 * flat.min(0.01 * shorter);
                let out_of_shape = !in_rings(rings, corner.p + corner.bisector * reach, even_odd);
                if out_of_shape != grow {
                    continue;
                }
            }
            out.extend(corner.wedge(h, OFFSET_MITER_LIMIT, true).map(outer));
        }
    }
    out
}

/// Whether `q` is inside the closed polygons `rings`, read even-odd where
/// `even_odd` says so and non-zero otherwise.
fn in_rings(rings: &[Vec<[f64; 2]>], q: kurbo::Point, even_odd: bool) -> bool {
    let mut w = 0i32;
    for ring in rings {
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let side = (b[0] - a[0]) * (q.y - a[1]) - (b[1] - a[1]) * (q.x - a[0]);
            if a[1] <= q.y && b[1] > q.y && side > 0.0 {
                w += 1;
            } else if b[1] <= q.y && a[1] > q.y && side < 0.0 {
                w -= 1;
            }
        }
    }
    match even_odd {
        true => w % 2 != 0,
        false => w != 0,
    }
}

/// The angle step, as i_overlay's arc-segment-length over radius, that keeps a
/// round join or cap of radius `h` within `tol` of its arc, and under
/// [`OFFSET_MAX_TURN_DEG`] so the refit reads it as a curve.
fn round_step(h: f64, tol: f64) -> f64 {
    (8.0 * tol / h.max(1e-9))
        .sqrt()
        .min(OFFSET_MAX_TURN_DEG.to_radians())
}

/// The most a flattened curve turns at one vertex, in degrees: under
/// [`OFFSET_REFIT_CORNER_DEG`], or the refit would take a small, tight curve for a
/// run of corners and write it as lines.
const OFFSET_MAX_TURN_DEG: f64 = 12.0;

/// Which of i_overlay's contours [`refit`] may drop as specks. Each of its shapes
/// is an outer contour followed by that contour's holes.
#[derive(Clone, Copy)]
enum Specks {
    Outers,
    Holes,
    Any,
}

/// The polygons i_overlay answers with as curves again, for *Offset path* and
/// *Outline stroke*: each contour thinned, fitted with cubics (`fit::fit_closed`)
/// within `accuracy` — closer on a contour too small for it — and its straight
/// stretches written as lines. A contour of the kind `specks` names with less than
/// `speck` square units inside is dropped, an outer one with its holes; so is one
/// with no inside at all.
fn refit(
    shapes: Vec<Vec<Vec<[f64; 2]>>>,
    accuracy: f64,
    speck: f64,
    specks: Specks,
) -> kurbo::BezPath {
    let mut result = kurbo::BezPath::new();
    for shape in shapes {
        for (k, contour) in shape.into_iter().enumerate() {
            let hole = k > 0;
            let mut bounds = kurbo::Rect::from_points(
                (contour[0][0], contour[0][1]),
                (contour[0][0], contour[0][1]),
            );
            for p in &contour {
                bounds = bounds.union_pt(kurbo::Point::new(p[0], p[1]));
            }
            let extent = bounds.width().max(bounds.height());
            // A two-hundredth of the contour: `fit::corners` reads turns over eight
            // accuracies, which on a circle a few times smaller than that turns past
            // a corner at every point, and a dot is a circle, not an egg.
            let accuracy = accuracy.min(extent / 200.0);
            // The polygon offset snaps to an integer grid, which leaves steps a
            // fraction of the refit's accuracy long; their jitter in direction throws
            // the fit.
            let mut points: Vec<kurbo::Point> = Vec::with_capacity(contour.len());
            for p in contour.iter().map(|p| kurbo::Point::new(p[0], p[1])) {
                if points
                    .last()
                    .is_none_or(|q| (p - *q).hypot() >= 2.0 * accuracy)
                {
                    points.push(p);
                }
            }
            let area = 0.5
                * (0..points.len())
                    .map(|i| {
                        points[i]
                            .to_vec2()
                            .cross(points[(i + 1) % points.len()].to_vec2())
                    })
                    .sum::<f64>()
                    .abs();
            let droppable = match specks {
                Specks::Outers => !hole,
                Specks::Holes => hole,
                Specks::Any => true,
            };
            if points.len() < 3 || area <= 1e-6 * extent * extent || (droppable && area < speck) {
                if hole {
                    continue;
                }
                break;
            }
            result.extend(straightened(
                &crate::fit::fit_closed(&points, accuracy, OFFSET_REFIT_CORNER_DEG),
                accuracy,
            ));
        }
    }
    result
}

/// How finely [`polyline`] cuts a curve.
#[derive(Clone, Copy)]
pub(crate) struct Flatten {
    /// How far a chord may stray from its curve, in units.
    tol: f64,
    /// The half-width of a stroke that bevels every vertex, whose bevels must stay
    /// within `tol` of the true parallel too; 0 for none.
    bevel: f64,
    /// The radius under which a curve may turn more than [`OFFSET_MAX_TURN_DEG`]
    /// at one vertex: an offset this far swallows its inner side; 0 for none.
    swallowed: f64,
}

impl Flatten {
    /// Chords within `tol`, for a fill or an offset's polygon.
    pub(crate) fn chords(tol: f64) -> Self {
        Self {
            tol,
            bevel: 0.0,
            swallowed: 0.0,
        }
    }
}

/// `sub` flattened to its distinct points as `how` says, if it has at least `min`
/// of them.
///
/// A vertex where the polygon turns by θ sits `bevel·θ²/8` inside a bevelled
/// stroke's true parallel: each curve is cut until both that and its own chords are
/// within the tolerance, finer the wider the stroke. No vertex turns more than
/// [`OFFSET_MAX_TURN_DEG`] either, short of a curve tighter than `swallowed`: on
/// the side an offset closes in on, a vertex keeps its turn, which the refit must
/// read as a curve. And each curve starts and ends with a chord a tolerance long at
/// most, so the polygon meets a corner along the curve's own tangent, as the
/// corner's mitre does.
pub(crate) fn polyline(sub: &kurbo::BezPath, how: Flatten, min: usize) -> Option<Vec<[f64; 2]>> {
    use kurbo::{ParamCurve, ParamCurveArclen};
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut push = |p: kurbo::Point| {
        if points
            .last()
            .is_none_or(|q| (p - kurbo::Point::new(q[0], q[1])).hypot() > 1e-9)
        {
            points.push([p.x, p.y]);
        }
    };
    if let Some(kurbo::PathEl::MoveTo(p)) = sub.elements().first() {
        push(*p);
    }
    for seg in sub.segments() {
        if let kurbo::PathSeg::Line(l) = seg {
            push(l.p1);
            continue;
        }
        let c = seg.to_cubic();
        let e = (how.tol / seg.arclen(1e-3).max(1e-9)).min(0.01);
        push(c.eval(e));
        cut(&c, e, 1.0 - e, how, 0, &mut push);
        push(c.end());
    }
    (points.len() >= min).then_some(points)
}

/// Push the points of `c` over `t0..t1` after its start, halving the span until
/// it is as flat and turns as little as `how` asks.
fn cut(
    c: &kurbo::CubicBez,
    t0: f64,
    t1: f64,
    how: Flatten,
    depth: u32,
    push: &mut impl FnMut(kurbo::Point),
) {
    use kurbo::{ParamCurve, ParamCurveDeriv};
    let span = c.subsegment(t0..t1);
    let chord = span.p3 - span.p0;
    let len = chord.hypot();
    let off = |p: kurbo::Point| match len > 1e-12 {
        true => chord.cross(p - span.p0).abs() / len,
        false => (p - span.p0).hypot(),
    };
    // A cubic lies within its control polygon: three quarters of the handles'
    // distance from the chord bounds how far it strays.
    let flat = 0.75 * off(span.p1).max(off(span.p2)) <= how.tol;
    let d = c.deriv();
    let (a, b) = (d.eval(t0).to_vec2(), d.eval(t1).to_vec2());
    let turn = a.cross(b).atan2(a.dot(b)).abs();
    // The span's chord over its turn is about its radius of curvature.
    let tight = len < how.swallowed * turn;
    let joined = how.bevel * turn * turn / 8.0 <= how.tol
        && (turn <= OFFSET_MAX_TURN_DEG.to_radians() || tight);
    if depth >= 16 || (flat && joined) {
        push(span.p3);
        return;
    }
    let mid = 0.5 * (t0 + t1);
    cut(c, t0, mid, how, depth + 1, push);
    cut(c, mid, t1, how, depth + 1, push);
}

/// `path` with every cubic whose handles lie on its chord written as the line it is.
/// Runs of lines along one line become one, and a line back to the start just
/// before a close is left to the close, as a drawn path has it.
///
/// On the chord means between its ends too: a handle reaching back past an end
/// draws a spike along the line, the trail doubling back where a hand shook,
/// whose tip the line would drop.
fn straightened(path: &kurbo::BezPath, accuracy: f64) -> kurbo::BezPath {
    // How far a point may sit off a chord and still count as on it: a quarter of
    // the fit's `accuracy`, which a straight stretch fitted with a cubic is within.
    let on = accuracy / 4.0;
    let off = |a: kurbo::Point, b: kurbo::Point, p: kurbo::Point| {
        let ab = b - a;
        let len = ab.hypot().max(1e-12);
        let along = (p - a).dot(ab) / len;
        let past = (-along).max(along - len).max(0.0);
        (ab.cross(p - a).abs() / len).max(past)
    };
    let mut out: Vec<kurbo::PathEl> = Vec::new();
    let mut start = kurbo::Point::ZERO;
    for el in path.elements() {
        match *el {
            kurbo::PathEl::MoveTo(p) => start = p,
            kurbo::PathEl::ClosePath => {
                if let Some(&kurbo::PathEl::LineTo(q)) = out.last()
                    && (q - start).hypot() < 1e-9
                {
                    out.pop();
                }
            }
            _ => {}
        }
        let p0 = out.last().and_then(|e| e.end_point());
        let el = match (*el, p0) {
            (kurbo::PathEl::CurveTo(p1, p2, p3), Some(p0))
                if off(p0, p3, p1).max(off(p0, p3, p2)) < on =>
            {
                kurbo::PathEl::LineTo(p3)
            }
            (el, _) => el,
        };
        // A line carrying on along the one before replaces it.
        if let kurbo::PathEl::LineTo(p) = el
            && let Some(&kurbo::PathEl::LineTo(q)) = out.last()
            && let Some(o) = out.len().checked_sub(2).and_then(|i| out[i].end_point())
            && off(o, p, q) < on
            && (q - o).dot(p - q) > 0.0
        {
            out.pop();
        }
        out.push(el);
    }
    kurbo::BezPath::from_vec(out)
}

/// The ink one stroke lays on `shape` (`kind`'s outline, local space), as a path to
/// fill non-zero: what `scene::paint_strokes` draws, built the same way — per side
/// where the stroke has sides, dash patterns resolved against each piece, an
/// inside or outside stroke laid at twice the width and cut to the shape read
/// with `rule` (the layer's `Node::fill_rule`, as the canvas cuts it), and its
/// markers united with it, so the result is one shape.
pub fn stroke_ink(
    kind: &NodeKind,
    shape: &kurbo::BezPath,
    s: &Stroke,
    rule: crate::FillRule,
) -> Option<kurbo::BezPath> {
    let markers = s.markers();
    use crate::node::StrokeAlign;
    if s.width.is_nan() || s.width <= 0.0 {
        return None;
    }
    let align = if crate::geometry::stroke_align_applies(kind) {
        s.align
    } else {
        StrokeAlign::Center
    };
    // Each path the stroke lays, dashed already, and the width it is laid at.
    let mut laid_paths: Vec<(kurbo::BezPath, f64)> = Vec::new();
    // The narrowest width it shows, which sets how fine the ink is cut and fitted.
    let mut thinnest = s.width;
    let mut lay = |path: &kurbo::BezPath, width: f64| {
        thinnest = thinnest.min(width);
        let laid = if align == StrokeAlign::Center {
            width
        } else {
            width * 2.0
        };
        let dots = crate::geometry::Dots::Substitute;
        let runs = crate::geometry::dash_fit_pieces(s, width, path, dots).unwrap_or_else(|| {
            vec![(
                path.clone(),
                crate::geometry::resolved_dashes(s, width, path),
            )]
        });
        for (sub, dashes) in runs {
            let laid_path = if dashes.is_empty() {
                sub
            } else {
                kurbo::BezPath::from_iter(kurbo::dash(sub.iter(), s.dash_offset, &dashes))
            };
            laid_paths.push((laid_path, laid));
        }
    };
    // A profile lays its own pieces along the whole path (`crate::profile`); it
    // is never laid per side.
    let profiled: Option<Vec<Vec<[f64; 2]>>> = match s.drawn_profile(kind) {
        Some(profile) => {
            let path = crate::geometry::stroked_path(kind, shape, s.width, markers, s.trim);
            let dashes = crate::geometry::resolved_dashes(s, s.width, &path);
            let laid = crate::profile::Laid {
                width: if align == StrokeAlign::Center {
                    s.width
                } else {
                    s.width * 2.0
                },
                profile,
                caps: s.caps(),
                join: s.join,
                miter_limit: s.miter_limit,
                dashes: &dashes,
                dash_offset: s.dash_offset,
            };
            let ink = crate::profile::ink(&path, &laid, OFFSET_FLATTEN.min(s.width / 32.0));
            Some(
                crate::geometry::subpaths(&ink)
                    .iter()
                    .filter_map(|sub| polyline(sub, Flatten::chords(OFFSET_FLATTEN), 3))
                    .collect(),
            )
        }
        None => None,
    };
    match crate::geometry::effective_sides(kind, s).per_side(s.width) {
        _ if profiled.is_some() => {}
        None => lay(
            &crate::geometry::stroked_path(kind, shape, s.width, markers, s.trim),
            s.width,
        ),
        Some(sides) => {
            for (side, width) in sides {
                if let Some(edge) = crate::geometry::side_path(kind, side) {
                    lay(&edge, width);
                }
            }
        }
    }
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::core::overlay_rule::OverlayRule;
    use i_overlay::float::simplify::SimplifyShape;
    use i_overlay::float::single::SingleFloatOverlay;
    let heads: Vec<Vec<[f64; 2]>> =
        crate::geometry::marker_ink(kind, shape, s.width, markers, s.trim)
            .map(|ink| {
                let tol = OFFSET_FLATTEN.min(thinnest / 8.0);
                crate::geometry::subpaths(&ink)
                    .iter()
                    .filter_map(|sub| polyline(sub, Flatten::chords(tol), 3))
                    .collect()
            })
            .unwrap_or_default();
    // i_overlay asserts on bounds it cannot scale, so a panic draws nothing.
    let shapes = std::panic::catch_unwind(|| {
        let mut band: Vec<Vec<[f64; 2]>> = profiled.unwrap_or_default();
        for (path, width) in &laid_paths {
            band.extend(stroke_polygons(path, width / 2.0, s));
        }
        let band = match heads.is_empty() {
            true => band.simplify_shape(FillRule::NonZero),
            false => band.overlay(&heads, OverlayRule::Union, FillRule::NonZero),
        };
        let cut = match align {
            StrokeAlign::Center => return band,
            StrokeAlign::Inside => OverlayRule::Intersect,
            StrokeAlign::Outside => OverlayRule::Difference,
        };
        let tol = OFFSET_FLATTEN.min(thinnest / 8.0);
        let region: Vec<Vec<[f64; 2]>> = crate::geometry::subpaths(shape)
            .iter()
            .filter_map(|sub| polyline(sub, Flatten::chords(tol), 3))
            .collect();
        // The band is simplified already, so it reads alike under either rule;
        // the region is read as its fill reads it.
        let read = match rule {
            crate::FillRule::NonZero => FillRule::NonZero,
            crate::FillRule::EvenOdd => FillRule::EvenOdd,
        };
        band.overlay(&region, cut, read)
    })
    .ok()?;
    // Every piece of ink is kept, a dot of a thin dotted stroke included, down to
    // what is too small to see at any zoom.
    let h = thinnest / 2.0;
    let speck = (0.1 * h).powi(2).min(1.0);
    let ink = refit(
        shapes,
        OFFSET_REFIT_ACCURACY.min(h / 4.0),
        speck,
        Specks::Any,
    );
    (!ink.elements().is_empty()).then_some(ink)
}

/// The polygons a stroke of half-width `h` with `s`'s joins and caps lays along
/// `path`, as i_overlay strokes the flattened path: their union is the ink.
///
/// The flattening's own vertices are bevelled, within [`OFFSET_FLATTEN`] (or a
/// quarter of `h`, if less) of the curve's true parallel. A real corner gets `s`'s
/// join: round, a bevel, or a mitre added as its own wedge while it is within the
/// mitre limit. i_overlay's mitre clips past the limit where a rendered stroke
/// bevels.
fn stroke_polygons(path: &kurbo::BezPath, h: f64, s: &Stroke) -> Vec<Vec<[f64; 2]>> {
    use i_overlay::mesh::float::stroke::offset::StrokeOffset;
    use i_overlay::mesh::float::style::{LineCap, LineJoin, StrokeStyle};
    let tol = OFFSET_FLATTEN.min(h / 4.0);
    let cap = |c: kurbo::Cap| match c {
        kurbo::Cap::Butt => LineCap::Butt,
        kurbo::Cap::Round => LineCap::Round(round_step(h, tol)),
        kurbo::Cap::Square => LineCap::Square,
    };
    let join = match s.join {
        kurbo::Join::Round => LineJoin::Round(round_step(h, tol)),
        _ => LineJoin::Bevel,
    };
    let style = StrokeStyle::new(2.0 * h)
        .start_cap(cap(s.caps().0))
        .end_cap(cap(s.caps().1))
        .line_join(join);
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    for sub in crate::geometry::subpaths(path) {
        let closed = matches!(sub.elements().last(), Some(kurbo::PathEl::ClosePath));
        let segs: Vec<kurbo::PathSeg> = sub
            .segments()
            .filter(|seg| kurbo::ParamCurveArclen::arclen(seg, 1e-6) > 1e-9)
            .collect();
        let how = Flatten {
            bevel: h,
            ..Flatten::chords(tol)
        };
        let Some(mut points) = polyline(&sub, how, 2) else {
            // A dot, as a zero-length dash is: only its caps draw it.
            if let Some(kurbo::PathEl::MoveTo(p)) = sub.elements().first() {
                out.extend(dot(*p, h, s.cap, tol).map(outer));
            }
            continue;
        };
        if closed && points.len() > 2 && points.first() == points.last() {
            points.pop();
        }
        out.extend(points.stroke(style.clone(), closed).into_iter().flatten());
        if s.join != kurbo::Join::Miter {
            continue;
        }
        let n = segs.len();
        let joints = if closed { n } else { n.saturating_sub(1) };
        for i in 0..joints {
            let (a, b) = (&segs[i], &segs[(i + 1) % n]);
            let wedge = Corner::of(a, b).and_then(|c| c.wedge(h, s.miter_limit, false));
            out.extend(wedge.map(outer));
        }
    }
    out
}

/// `polygon` wound as i_overlay winds an outer ring (positive area), so it adds to
/// the stroke's contours under non-zero rather than cancelling where they overlap.
fn outer(mut polygon: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    let n = polygon.len();
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (polygon[i], polygon[(i + 1) % n]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum();
    if area < 0.0 {
        polygon.reverse();
    }
    polygon
}

/// The corner where one segment meets the next at an angle: the point, the unit
/// normals of both segments on the outside of the turn, their bisector, and the
/// cosine of half the angle between the normals.
struct Corner {
    p: kurbo::Point,
    o1: kurbo::Vec2,
    o2: kurbo::Vec2,
    bisector: kurbo::Vec2,
    cos_half: f64,
}

impl Corner {
    /// The corner where `a` ends and `b` begins, if the path turns there short of
    /// doubling back on itself.
    fn of(a: &kurbo::PathSeg, b: &kurbo::PathSeg) -> Option<Self> {
        let (c_in, c_out) = (a.to_cubic(), b.to_cubic());
        let t_in = [c_in.p2, c_in.p1, c_in.p0]
            .into_iter()
            .map(|p| c_in.p3 - p)
            .find(|v| v.hypot() > 1e-9)?
            .normalize();
        let t_out = [c_out.p1, c_out.p2, c_out.p3]
            .into_iter()
            .map(|p| p - c_out.p0)
            .find(|v| v.hypot() > 1e-9)?
            .normalize();
        let cross = t_in.cross(t_out);
        if cross.abs() < 1e-9 {
            return None;
        }
        let side = -cross.signum();
        let (o1, o2) = (t_in.turn_90() * side, t_out.turn_90() * side);
        let bisector = (o1 + o2).normalize();
        let cos_half = o1.dot(bisector);
        (cos_half > 1e-9).then_some(Self {
            p: c_in.p3,
            o1,
            o2,
            bisector,
            cos_half,
        })
    }

    /// The mitre a band of half-width `h` draws on the outside of the corner, as a
    /// polygon. Past `limit` times `h` from the corner it is cut square where `clip`
    /// says so (an offset's `miter-clip`) and left out otherwise (a rendered
    /// stroke's bevel).
    fn wedge(&self, h: f64, limit: f64, clip: bool) -> Option<Vec<[f64; 2]>> {
        let p = self.p;
        let at = |q: kurbo::Point| [q.x, q.y];
        let quad = [
            p,
            p + self.o1 * h,
            p + self.bisector * (h / self.cos_half),
            p + self.o2 * h,
        ];
        if 1.0 / self.cos_half <= limit {
            return Some(quad.map(at).to_vec());
        }
        if !clip {
            return None;
        }
        let reach = |q: kurbo::Point| (q - p).dot(self.bisector) - limit * h;
        let mut out = Vec::new();
        for i in 0..quad.len() {
            let (a, b) = (quad[i], quad[(i + 1) % quad.len()]);
            let (ra, rb) = (reach(a), reach(b));
            if ra <= 0.0 {
                out.push(at(a));
            }
            if (ra <= 0.0) != (rb <= 0.0) {
                out.push(at(a.lerp(b, ra / (ra - rb))));
            }
        }
        Some(out)
    }
}

/// The caps alone of a zero-length dash at `p`, half-width `h`, laid along x, its
/// round cap within `tol` of the circle.
fn dot(p: kurbo::Point, h: f64, cap: kurbo::Cap, tol: f64) -> Option<Vec<[f64; 2]>> {
    match cap {
        kurbo::Cap::Butt => None,
        kurbo::Cap::Round => {
            let steps = ((std::f64::consts::TAU / round_step(h, tol)).ceil() as usize).max(8);
            Some(
                (0..steps)
                    .map(|k| {
                        let a = k as f64 / steps as f64 * std::f64::consts::TAU;
                        [p.x + h * a.cos(), p.y + h * a.sin()]
                    })
                    .collect(),
            )
        }
        kurbo::Cap::Square => Some(vec![
            [p.x - h, p.y - h],
            [p.x + h, p.y - h],
            [p.x + h, p.y + h],
            [p.x - h, p.y + h],
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two hundred bumps three units wide and fifteen tall, closed below: a densely
    /// curved outline, every vertex of which a long offset overlaps with thousands.
    fn wave() -> kurbo::BezPath {
        let mut p = kurbo::BezPath::new();
        p.move_to((0.0, 0.0));
        for i in 0..200 {
            let (x, s) = (3.0 * i as f64, if i % 2 == 0 { 20.0 } else { -20.0 });
            p.curve_to((x, s), (x + 3.0, s), (x + 3.0, 0.0));
        }
        p.line_to((600.0, -60.0));
        p.line_to((0.0, -60.0));
        p.close_path();
        p
    }

    /// An offset's work stays bounded however far it reaches: the flattening of
    /// curves tighter than the distance does not refine with it, and the step over
    /// the dense input is short, at most four steps in all.
    /// flip: `cut` holding curves tighter than the distance to its turn limit →
    /// fails at "vertices"; `offset_stages` as one step → fails at "first step".
    #[test]
    fn an_offset_bounds_its_work() {
        let wave = wave();
        let how = Flatten {
            swallowed: 40.0,
            ..Flatten::chords(OFFSET_FLATTEN)
        };
        let n = polyline(&wave, how, 3).map_or(0, |p| p.len());
        assert!(n <= 15 * 200, "vertices: {n}");
        for h in [1.0, 5.0, 31.0, 40.0, 120.0, 1e4] {
            let stages = offset_stages(h);
            assert!(stages[0] <= OFFSET_STAGE.max(h / 8.0), "first step of {h}");
            assert!(stages.len() <= 4, "steps of {h}: {stages:?}");
            let total: f64 = stages.iter().sum();
            assert!((total - h).abs() < 1e-9 * h, "{h} in all: {stages:?}");
        }
    }
}
