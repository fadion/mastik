//! Curves fitted to a polygon: Schneider's algorithm ("An Algorithm for
//! Automatically Fitting Digitized Curves", Graphics Gems, 1990).
//!
//! The polygon is cut at its corners, and each run between two is fitted with as
//! few cubics as keep every one of its points, and the trail between two of
//! them, within the accuracy, tying no loop wider than it: a cubic is
//! least-squares fitted along the run's end tangents, reparameterised a few times
//! when it is close, and split at its worst point when it is not. Unlike
//! `kurbo::simplify`, which wants a smooth source, this reads a polyline as the
//! samples it is.

use kurbo::{BezPath, CubicBez, ParamCurve, ParamCurveDeriv, Point, Vec2};

/// The closed polygon `points` as cubics within `accuracy` of each point, keeping
/// a corner wherever it turns by more than `corner_deg`.
pub fn fit_closed(points: &[Point], accuracy: f64, corner_deg: f64) -> BezPath {
    let n = points.len();
    let mut out = BezPath::new();
    if n < 3 {
        return out;
    }
    let at = |i: usize| points[i % n];
    let corners = corners(points, true, accuracy, corner_deg);
    // With no corner the loop runs on smoothly through where it is cut, so both
    // ends of the one run share a tangent.
    let (starts, smooth) = match corners.is_empty() {
        true => (vec![0], true),
        false => (corners, false),
    };
    out.move_to(at(starts[0]));
    for (k, &s) in starts.iter().enumerate() {
        let e = starts.get(k + 1).copied().unwrap_or(starts[0] + n);
        let run = densified(&(s..=e).map(at).collect::<Vec<_>>(), spacing(accuracy));
        let (t1, t2) = if smooth {
            let reach = (10.0 * accuracy).min(length(points, true) / 12.0);
            let behind = (1..n)
                .map(|k| at(n - k))
                .find(|p| (*p - at(0)).hypot() >= reach)
                .unwrap_or(at(n - 1));
            let ahead = (1..n)
                .map(at)
                .find(|p| (*p - at(0)).hypot() >= reach)
                .unwrap_or(at(1));
            let t = through(behind, at(0), ahead);
            (t, -t)
        } else {
            (
                lead(&run, accuracy),
                lead(&run.iter().rev().copied().collect::<Vec<_>>(), accuracy),
            )
        };
        fit_run(&run, t1, t2, accuracy, 0, &mut out);
    }
    out.close_path();
    out
}

/// The open polyline `points` as cubics within `accuracy` of each point, keeping
/// a corner wherever it turns by more than `corner_deg`.
pub fn fit_open(points: &[Point], accuracy: f64, corner_deg: f64) -> BezPath {
    let n = points.len();
    let mut out = BezPath::new();
    if n < 2 {
        return out;
    }
    let mut stops: Vec<usize> = std::iter::once(0)
        .chain(
            corners(points, false, accuracy, corner_deg)
                .into_iter()
                .filter(|&i| i > 0 && i < n - 1),
        )
        .collect();
    stops.push(n - 1);
    out.move_to(points[0]);
    for w in stops.windows(2) {
        let run = densified(&points[w[0]..=w[1]], spacing(accuracy));
        let back: Vec<Point> = run.iter().rev().copied().collect();
        fit_run(
            &run,
            lead(&run, accuracy),
            lead(&back, accuracy),
            accuracy,
            0,
            &mut out,
        );
    }
    out
}

/// The vertices of `points` where the outline turns by more than `corner_deg`.
///
/// The turn is read between the points `8 · accuracy` behind and ahead, not the
/// neighbours: a hand-drawn line's jitter turns its neighbours by more than a
/// corner's worth, where a real corner turns at any scale. Of a cluster of
/// vertices that all read as one corner, the sharpest stands for it.
fn corners(points: &[Point], closed: bool, accuracy: f64, corner_deg: f64) -> Vec<usize> {
    let n = points.len();
    // No more than a twelfth of the outline, which a small shape is shorter than.
    let reach = (8.0 * accuracy).min(length(points, closed) / 12.0);
    let cos_corner = corner_deg.to_radians().cos();
    // The point at least `reach` from `i` stepping by `step`, or the last in range.
    let away = |i: usize, back: bool, reach: f64| {
        let mut j = i;
        for _ in 1..n {
            let next = match (back, closed) {
                (true, true) => (j + n - 1) % n,
                (false, true) => (j + 1) % n,
                (true, false) if j > 0 => j - 1,
                (false, false) if j + 1 < n => j + 1,
                _ => break,
            };
            j = next;
            if (points[j] - points[i]).hypot() >= reach {
                break;
            }
        }
        j
    };
    let turn = |i: usize, reach: f64| {
        let (a, b) = (
            points[i] - points[away(i, true, reach)],
            points[away(i, false, reach)] - points[i],
        );
        match a.hypot() > 1e-12 && b.hypot() > 1e-12 {
            true => a.normalize().dot(b.normalize()),
            false => 1.0,
        }
    };
    let cos: Vec<f64> = (0..n).map(|i| turn(i, reach)).collect();
    // The turn between the nearest points that are not this one: at a stroke that
    // doubles back on itself every vertex within `reach` of the tip turns right
    // round over `reach`, and only the tip does so close in.
    let close: Vec<f64> = (0..n).map(|i| turn(i, 1e-9)).collect();
    let candidate = |i: usize| cos[i] < cos_corner;
    let sharper = |j: usize, i: usize, back: bool| {
        cos[j] < cos[i]
            || (cos[j] == cos[i] && (close[j] < close[i] || (close[j] == close[i] && back)))
    };
    (0..n)
        .filter(|&i| candidate(i))
        .filter(|&i| {
            // The sharpest of the candidates within `reach` either side; a tie goes
            // to the one turning sharper close in, then to the first.
            let mut best = true;
            for back in [true, false] {
                let mut j = i;
                for _ in 1..n {
                    let next = match (back, closed) {
                        (true, true) => (j + n - 1) % n,
                        (false, true) => (j + 1) % n,
                        (true, false) if j > 0 => j - 1,
                        (false, false) if j + 1 < n => j + 1,
                        _ => break,
                    };
                    j = next;
                    if j == i || (points[j] - points[i]).hypot() > reach {
                        break;
                    }
                    if candidate(j) && sharper(j, i, back) {
                        best = false;
                    }
                }
            }
            best
        })
        .collect()
}

/// The length of the polyline `points`, round to the start if `closed`.
fn length(points: &[Point], closed: bool) -> f64 {
    let open: f64 = points.windows(2).map(|w| (w[1] - w[0]).hypot()).sum();
    match (closed, points.first(), points.last()) {
        (true, Some(a), Some(b)) => open + (*a - *b).hypot(),
        _ => open,
    }
}

/// The longest stretch of a run the fit checks no point along, in units.
const SPACING: f64 = 2.0;

/// The most points [`densified`] puts along one run: past it the spacing widens, so
/// a run millions of units long costs no more than a long one.
const MAX_DENSIFIED: f64 = 4096.0;

/// The spacing a fit within `accuracy` checks a run at: [`SPACING`], or twenty
/// accuracies where that is less, so a fit of something small is checked as
/// closely for its size.
fn spacing(accuracy: f64) -> f64 {
    SPACING.min(20.0 * accuracy)
}

/// `run` with points added along each edge longer than `spacing`, so a curve
/// fitted across a long straight stretch is checked along it rather than only at
/// its ends, where it could bulge unseen.
fn densified(run: &[Point], spacing: f64) -> Vec<Point> {
    let spacing = spacing.max(length(run, false) / MAX_DENSIFIED);
    let mut out = vec![run[0]];
    for w in run.windows(2) {
        let steps = ((w[1] - w[0]).hypot() / spacing).ceil().max(1.0) as usize;
        out.extend((1..steps).map(|k| w[0].lerp(w[1], k as f64 / steps as f64)));
        // The sample itself, which a lerp to its end can miss by a rounding, so
        // the fit ends exactly on the stroke's last point.
        out.push(w[1]);
    }
    out
}

/// The direction of travel at `b` on the circle through `a`, `b` and `c`, or along
/// `a`–`c` where they are in line. Exact for points on an arc however unevenly
/// they are spaced, where the chord between the neighbours is not. No direction
/// where all three are one point.
fn through(a: Point, b: Point, c: Point) -> Vec2 {
    let chord = unit(c - a);
    let (ab, cb) = (a - b, c - b);
    let d = 2.0 * ab.cross(cb);
    if d.abs() <= 1e-9 * ab.hypot2().max(cb.hypot2()) {
        return chord;
    }
    // The circle's centre, relative to `b`.
    let o = Vec2::new(
        cb.y * ab.hypot2() - ab.y * cb.hypot2(),
        ab.x * cb.hypot2() - cb.x * ab.hypot2(),
    ) / d;
    let t = o.turn_90().normalize();
    if t.dot(chord) < 0.0 { -t } else { t }
}

/// The direction a run leaves its first point in: towards the first point half a
/// unit along, or five `accuracy`s where that is less, which averages out the
/// polygon's jitter. None for a run that never leaves its first point.
fn lead(run: &[Point], accuracy: f64) -> Vec2 {
    let reach = run
        .iter()
        .skip(1)
        .find(|p| (**p - run[0]).hypot() >= (5.0 * accuracy).min(0.5))
        .unwrap_or(&run[run.len() - 1]);
    unit(*reach - run[0])
}

/// `v` scaled to unit length, or zero for no direction at all: a normalised zero
/// is NaN, which would reach every point of the fit.
fn unit(v: Vec2) -> Vec2 {
    match v.hypot() > 0.0 {
        true => v / v.hypot(),
        false => Vec2::ZERO,
    }
}

/// Append cubics through `pts` to `out`, leaving along `t1` and arriving back
/// along `t2` (both pointing into the run).
fn fit_run(pts: &[Point], t1: Vec2, t2: Vec2, accuracy: f64, depth: u32, out: &mut BezPath) {
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    let span = (last - first).hypot();
    // Two points: a cubic along the tangents, or the chord itself where that bows
    // out past the accuracy, there being no point left to split at.
    if pts.len() <= 2 {
        let bowed = CubicBez::new(first, first + t1 * span / 3.0, last + t2 * span / 3.0, last);
        let (a, b) = match max_error(pts, &[0.0, 1.0], &bowed).0 <= accuracy {
            true => (bowed.p1, bowed.p2),
            false => (first.lerp(last, 1.0 / 3.0), first.lerp(last, 2.0 / 3.0)),
        };
        out.curve_to(a, b, last);
        return;
    }
    // A recursion that is not converging, as on a trail a shake past the accuracy
    // doubles back on, where each split peels a point or two off an end: lines
    // through the points that keep the rest within the accuracy.
    if depth > 24 {
        let mut from = first;
        for i in kept_corners(pts, accuracy).into_iter().skip(1) {
            out.curve_to(
                from.lerp(pts[i], 1.0 / 3.0),
                from.lerp(pts[i], 2.0 / 3.0),
                pts[i],
            );
            from = pts[i];
        }
        return;
    }
    // A run its chord already passes within the accuracy of is a line, not a curve
    // that follows its jitter.
    let chord = last - first;
    if span > 1e-9
        && pts.iter().all(|p| {
            let t = ((*p - first).dot(chord) / (span * span)).clamp(0.0, 1.0);
            (first + chord * t - *p).hypot() <= accuracy
        })
    {
        out.curve_to(
            first.lerp(last, 1.0 / 3.0),
            first.lerp(last, 2.0 / 3.0),
            last,
        );
        return;
    }
    let mut u = chord_lengths(pts);
    let mut c = generate(pts, &u, t1, t2);
    let (mut worst, mut split) = max_error(pts, &u, &c);
    if worst < accuracy {
        out.curve_to(c.p1, c.p2, c.p3);
        return;
    }
    // Chord length is a poor parameter where the points are unevenly spaced, as a
    // polygon offset's are, so a fit within reach is reparameterised first.
    if worst < 50.0 * accuracy {
        for _ in 0..12 {
            u = reparameterised(pts, &u, &c);
            c = generate(pts, &u, t1, t2);
            (worst, split) = max_error(pts, &u, &c);
            if worst < accuracy {
                out.curve_to(c.p1, c.p2, c.p3);
                return;
            }
        }
    }
    // The neighbours a few accuracies away, within the run: next-door points carry
    // a drawn line's jitter into the tangent.
    let reach = (10.0 * accuracy).min(length(pts, false) / 12.0);
    let behind = (0..split)
        .rev()
        .find(|&j| (pts[j] - pts[split]).hypot() >= reach)
        .unwrap_or(0);
    let ahead = (split + 1..pts.len())
        .find(|&j| (pts[j] - pts[split]).hypot() >= reach)
        .unwrap_or(pts.len() - 1);
    let centre = -through(pts[behind], pts[split], pts[ahead]);
    fit_run(&pts[..=split], t1, centre, accuracy, depth + 1, out);
    fit_run(&pts[split..], -centre, t2, accuracy, depth + 1, out);
}

/// The indices of the points of `pts` a polyline needs to pass every other within
/// `accuracy`, its ends included, in order (Ramer–Douglas–Peucker).
fn kept_corners(pts: &[Point], accuracy: f64) -> Vec<usize> {
    let last = pts.len() - 1;
    let mut keep = vec![false; pts.len()];
    (keep[0], keep[last]) = (true, true);
    let mut spans = vec![(0, last)];
    while let Some((a, b)) = spans.pop() {
        let (p, q) = (pts[a], pts[b]);
        let pq = q - p;
        let far = (a + 1..b)
            .map(|i| {
                let s = ((pts[i] - p).dot(pq) / pq.hypot2().max(1e-18)).clamp(0.0, 1.0);
                ((p + pq * s - pts[i]).hypot(), i)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, i)) = far
            && d > accuracy
        {
            keep[i] = true;
            spans.extend([(a, i), (i, b)]);
        }
    }
    (0..=last).filter(|&i| keep[i]).collect()
}

/// Each point's parameter by cumulative chord length, from 0 to 1.
fn chord_lengths(pts: &[Point]) -> Vec<f64> {
    let mut u = Vec::with_capacity(pts.len());
    let mut total = 0.0;
    u.push(0.0);
    for w in pts.windows(2) {
        total += (w[1] - w[0]).hypot();
        u.push(total);
    }
    u.iter().map(|d| d / total.max(1e-12)).collect()
}

/// The cubic through the run's ends along `t1` and `t2` whose handle lengths fit
/// the points at parameters `u` best, by least squares.
fn generate(pts: &[Point], u: &[f64], t1: Vec2, t2: Vec2) -> CubicBez {
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (p, &t) in pts.iter().zip(u) {
        let s = 1.0 - t;
        let (b0, b1, b2, b3) = (s * s * s, 3.0 * t * s * s, 3.0 * t * t * s, t * t * t);
        let (a1, a2) = (t1 * b1, t2 * b2);
        c00 += a1.dot(a1);
        c01 += a1.dot(a2);
        c11 += a2.dot(a2);
        let tmp = p.to_vec2() - (first.to_vec2() * (b0 + b1) + last.to_vec2() * (b2 + b3));
        x0 += a1.dot(tmp);
        x1 += a2.dot(tmp);
    }
    let det = c00 * c11 - c01 * c01;
    let span = (last - first).hypot();
    let (mut l, mut r) = if det.abs() > 1e-12 {
        ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det)
    } else {
        (span / 3.0, span / 3.0)
    };
    // A handle of no length, or one pointing backwards, is the least-squares fit
    // going wrong; Schneider's fallback is a third of the chord. So is one longer
    // than the whole run: on a few points round a sharp turn the least squares
    // can pass through each at its parameter on a curve flung hundreds of units
    // out between them. And so are two handles that cross, which tie the curve
    // in a loop.
    let run: f64 = pts.windows(2).map(|w| (w[1] - w[0]).hypot()).sum();
    let crossed = handles_cross(first, first + t1 * l, last + t2 * r, last);
    if l < 1e-6 * span || r < 1e-6 * span || l > run || r > run || crossed {
        (l, r) = (span / 3.0, span / 3.0);
    }
    CubicBez::new(first, first + t1 * l, last + t2 * r, last)
}

/// Whether the handle `a`–`b` crosses the handle `c`–`d` between their ends.
fn handles_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (r, s) = (b - a, d - c);
    let den = r.cross(s);
    if den.abs() < 1e-12 {
        return false;
    }
    let t = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0
}

/// The largest distance from a point to where the cubic puts it, or from the
/// cubic between two neighbouring points to the trail between them, or across a
/// loop the cubic ties, and the index of the point there (never an end, so a split
/// always shortens the run).
///
/// The last two because a stroke shaking by more than the accuracy over points
/// closer than it can be fitted by a cubic that passes each in turn and bulges
/// between two of them, or, where the shake doubles the trail back, loops.
fn max_error(pts: &[Point], u: &[f64], c: &CubicBez) -> (f64, usize) {
    let last = pts.len() - 1;
    let interior = |i: usize| i.clamp(1, last.max(2) - 1);
    let mut worst = (0.0, pts.len() / 2);
    if let Some((mid, size)) = cubic_loop(c) {
        let at = (0..=last)
            .min_by(|&a, &b| (u[a] - mid).abs().total_cmp(&(u[b] - mid).abs()))
            .unwrap_or(0);
        worst = (size, interior(at));
    }
    for i in 1..last {
        let d = (c.eval(u[i]) - pts[i]).hypot();
        if d > worst.0 {
            worst = (d, i);
        }
    }
    for i in 0..last {
        let (a, b) = (pts[i], pts[i + 1]);
        let ab = b - a;
        for f in [0.25, 0.5, 0.75] {
            let p = c.eval(u[i] + (u[i + 1] - u[i]) * f);
            let s = ((p - a).dot(ab) / ab.hypot2().max(1e-18)).clamp(0.0, 1.0);
            let d = (a + ab * s - p).hypot();
            if d > worst.0 {
                let at = if f < 0.5 { i } else { i + 1 };
                worst = (d, interior(at));
            }
        }
    }
    worst
}

/// The loop `c` ties where it crosses itself, if it does: the parameter halfway
/// round it, and how far the loop gets from the crossing.
///
/// With `c` as `a t³ + b t² + c₁ t + d`, `c(s) = c(t)` for `s ≠ t` is
/// `a (σ² − π) + b σ + c₁ = 0` in `σ = s + t` and `π = s t`: two equations,
/// linear in `π`, so `σ` falls out of their cross product.
fn cubic_loop(c: &CubicBez) -> Option<(f64, f64)> {
    let (p0, p1, p2, p3) = (
        c.p0.to_vec2(),
        c.p1.to_vec2(),
        c.p2.to_vec2(),
        c.p3.to_vec2(),
    );
    let a = p3 - p0 + (p1 - p2) * 3.0;
    let b = (p0 - p1 * 2.0 + p2) * 3.0;
    let c1 = (p1 - p0) * 3.0;
    let ba = b.cross(a);
    let scale = a.hypot2().max(b.hypot2()).max(c1.hypot2());
    if ba.abs() <= 1e-12 * scale || a.hypot2() <= 1e-18 * scale {
        return None;
    }
    let sigma = -c1.cross(a) / ba;
    // `σ² − π` from the component of `a` further from zero.
    let rest = match a.x.abs() >= a.y.abs() {
        true => -(b.x * sigma + c1.x) / a.x,
        false => -(b.y * sigma + c1.y) / a.y,
    };
    let pi = sigma * sigma - rest;
    let disc = sigma * sigma - 4.0 * pi;
    if disc <= 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let (s, t) = ((sigma - root) / 2.0, (sigma + root) / 2.0);
    // A crossing just past an end still draws a loop, all but closed at that end.
    if s < -LOOP_PAST_END || t > 1.0 + LOOP_PAST_END {
        return None;
    }
    let (s, t) = (s.max(0.0), t.min(1.0));
    let at = c.eval(s);
    let size = (0..=64)
        .map(|k| (c.eval(s + (t - s) * k as f64 / 64.0) - at).hypot())
        .fold(0.0, f64::max);
    Some(((s + t) / 2.0, size))
}

/// How far past an end, in parameter, [`cubic_loop`] takes a crossing to tie a loop.
const LOOP_PAST_END: f64 = 0.1;
/// `u` moved one Newton step towards each point's nearest parameter on `c`.
fn reparameterised(pts: &[Point], u: &[f64], c: &CubicBez) -> Vec<f64> {
    let (d1, d2) = (c.deriv(), c.deriv().deriv());
    pts.iter()
        .zip(u)
        .map(|(p, &t)| {
            let diff = c.eval(t) - *p;
            let (q1, q2) = (d1.eval(t).to_vec2(), d2.eval(t).to_vec2());
            let den = q1.dot(q1) + diff.dot(q2);
            if den.abs() < 1e-12 {
                t
            } else {
                (t - diff.dot(q1) / den).clamp(0.0, 1.0)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run is checked at a bounded number of points however long it is: two
    /// million units of edge give a few thousand, not a million.
    /// flip: `densified` keeping its spacing on any run → fails at "points".
    #[test]
    fn densified_is_bounded() {
        let run = [
            Point::new(0.0, 0.0),
            Point::new(1e6, 0.0),
            Point::new(1e6, 1e6),
        ];
        let n = densified(&run, SPACING).len();
        assert!(n <= MAX_DENSIFIED as usize + run.len(), "points: {n}");
        let short = densified(&[Point::ZERO, Point::new(10.0, 0.0)], SPACING);
        assert_eq!(short.len(), 6, "a short run keeps its spacing");
    }
}
