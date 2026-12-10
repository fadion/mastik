//! The pen's anchors: reading a path into them and back, every point edit on them
//! (move, pull, insert, split, join, align, smooth, remove), and the path builders
//! and rewrites that commit the result.

use super::*;

/// The outline a set of pen anchors describes, in **world** space.
///
/// Public because the canvas draws the in-progress path with the function it is
/// committed with.
pub fn pen_outline(anchors: &[PenAnchor], close: bool) -> BezPath {
    let mut path = BezPath::new();
    if anchors.is_empty() {
        return path;
    }
    path.move_to(anchors[0].at);
    let segment = |a: &PenAnchor, b: &PenAnchor, path: &mut BezPath| {
        if a.straight_to(b) {
            path.line_to(b.at);
        } else {
            path.curve_to(a.leaving(), b.arriving(), b.at);
        }
    };
    for pair in anchors.windows(2) {
        segment(&pair[0], &pair[1], &mut path);
    }
    if close && anchors.len() >= 2 {
        segment(&anchors[anchors.len() - 1], &anchors[0], &mut path);
        path.close_path();
    }
    path
}

/// [`pen_outline`] for every subpath in `subpaths`.
///
/// The partner of [`pen_anchors`], not its inverse: the round trip is exact only for
/// paths the pen wrote (a quad comes back as a cubic, a closed subpath with its
/// closing `LineTo` written out), which is why [`rewrite_path`]'s no-op guard
/// canonicalises both sides.
pub fn pen_path(subpaths: &[PenSubpath]) -> BezPath {
    let mut path = BezPath::new();
    for sub in subpaths {
        for el in pen_outline(&sub.anchors, sub.closed).elements() {
            path.push(*el);
        }
    }
    path
}

/// Put `subpaths` through `t` — anchors and both handles.
///
/// A handle is an offset, so it takes the linear part only; transforming the control
/// points does that without a second code path.
pub fn map_subpaths(subpaths: &mut [PenSubpath], t: Affine) {
    for sub in subpaths {
        for a in &mut sub.anchors {
            let (leaving, arriving) = (t * a.leaving(), t * a.arriving());
            a.at = t * a.at;
            a.out = leaving - a.at;
            a.back = arriving - a.at;
        }
    }
}

/// Read a `BezPath` back into the anchors that would draw it — the inverse of
/// [`pen_outline`], and what every point edit needs before it can start.
///
/// Flattened booleans, SVG imports and scaled paths can hold quads and several
/// subpaths:
///
/// - A quad is elevated to the same cubic, so it comes back as an editable anchor pair.
/// - A `ClosePath` whose last point is already the first folds: the duplicate goes
///   and its incoming handle moves onto the first anchor, or every read-and-write
///   would grow an anchor.
///
/// `out` is set only when the segment leaving an anchor is a curve, which keeps
/// [`PenAnchor::is_corner`] agreeing with what came in.
pub fn pen_anchors(path: &BezPath, radii: &[f64]) -> Vec<PenSubpath> {
    /// Below this, two points are the same point.
    const SAME: f64 = 1e-9;

    let mut out: Vec<PenSubpath> = Vec::new();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => out.push(PenSubpath {
                anchors: vec![PenAnchor::corner(p)],
                closed: false,
            }),
            PathEl::LineTo(p) => {
                if let Some(sub) = out.last_mut() {
                    sub.anchors.push(PenAnchor::corner(p));
                }
            }
            PathEl::CurveTo(c1, c2, p) => {
                if let Some(sub) = out.last_mut()
                    && let Some(from) = sub.anchors.last_mut()
                {
                    from.out = c1 - from.at;
                    sub.anchors.push(PenAnchor {
                        at: p,
                        out: Vec2::ZERO,
                        back: c2 - p,
                        radius: 0.0,
                    });
                }
            }
            PathEl::QuadTo(c, p) => {
                if let Some(sub) = out.last_mut()
                    && let Some(from) = sub.anchors.last_mut()
                {
                    let p0 = from.at;
                    from.out = (c - p0) * (2.0 / 3.0);
                    sub.anchors.push(PenAnchor {
                        at: p,
                        out: Vec2::ZERO,
                        back: (c - p) * (2.0 / 3.0),
                        radius: 0.0,
                    });
                }
            }
            PathEl::ClosePath => {
                if let Some(sub) = out.last_mut() {
                    sub.closed = true;
                    let folds = sub.anchors.len() >= 2
                        && (sub.anchors[sub.anchors.len() - 1].at - sub.anchors[0].at).hypot()
                            < SAME;
                    if folds {
                        let dup = sub.anchors.pop().expect("checked len");
                        sub.anchors[0].back = dup.back;
                    }
                }
            }
        }
    }
    // Radii last, after the close fold changes the anchor count.
    let mut base = 0usize;
    for sub in &mut out {
        for (i, a) in sub.anchors.iter_mut().enumerate() {
            a.radius = radii.get(base + i).copied().unwrap_or(0.0).max(0.0);
        }
        base += sub.anchors.len();
    }
    out
}

/// The per-anchor radii of `subpaths`, flattened for the model.
///
/// Trailing zeros are trimmed: an unrounded path must produce an empty vec for
/// byte-stable output (invariant 9), and `rewrite_path`'s no-op comparison relies on it.
pub fn pen_radii(subpaths: &[PenSubpath]) -> Vec<f64> {
    let mut radii: Vec<f64> = subpaths
        .iter()
        .flat_map(|s| s.anchors.iter().map(|a| a.radius.max(0.0)))
        .collect();
    while radii.last().is_some_and(|r| *r <= 0.0) {
        radii.pop();
    }
    radii
}

/// Move every anchor in `points` by `delta`, handles riding along (they are offsets).
pub fn move_points(subpaths: &mut [PenSubpath], points: &[PointRef], delta: Vec2) {
    for (sub, anchor) in points {
        if let Some(a) = subpaths
            .get_mut(*sub)
            .and_then(|s| s.anchors.get_mut(*anchor))
        {
            a.at += delta;
        }
    }
}

/// Aim one anchor's handle at `to`, breaking the mirror when `break_pair`.
///
/// Within `snap` of the anchor the handle retracts onto it, which is how a smooth
/// point becomes a corner again (`is_corner` wants exact zeros); see
/// [`PenAnchor::pull_within`]. `tangent` is the tolerance for [`tangent_snap`].
pub fn pull_handle(
    subpaths: &mut [PenSubpath],
    at: PointRef,
    side: Side,
    to: Point,
    break_pair: bool,
    snap: f64,
    tangent: f64,
) {
    let Some(a) = subpaths.get(at.0).and_then(|s| s.anchors.get(at.1)) else {
        return;
    };
    let to = tangent_snap(a, side, to, tangent);
    if let Some(a) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) {
        a.pull_within(side, to, break_pair, snap);
    }
}

/// `to` pulled onto a direction worth having, if it is within `tolerance` of one.
///
/// Two kinds of direction:
///
/// - Collinear with the other handle, which makes the anchor smooth. Offered only
///   when the pair is already broken: on a mirrored anchor the candidate is the
///   direction this handle already points and a slow drag would stick, then jump.
/// - The eight axis and diagonal directions (`canvas::axial_corner`).
///
/// The tolerance is a perpendicular distance, so the target is the same size at both
/// ends of a handle. The length is kept, and a candidate the pointer is behind is
/// skipped, since projecting there would flip the handle through its anchor.
pub fn tangent_snap(a: &PenAnchor, side: Side, to: Point, tolerance: f64) -> Point {
    let v = to - a.at;
    if v.hypot() < 1e-9 || tolerance <= 0.0 {
        return to;
    }
    let other = match side {
        Side::Out => a.back,
        Side::Back => a.out,
    };
    let mut best: Option<(f64, Point)> = None;
    let smooth = (!a.is_smooth() && other.hypot() > 1e-9).then(|| -other.normalize());
    let axes = (0..8).map(|i| {
        let angle = std::f64::consts::FRAC_PI_4 * i as f64;
        Vec2::new(angle.cos(), angle.sin())
    });
    for dir in smooth.into_iter().chain(axes) {
        let along = v.dot(dir);
        if along <= 0.0 {
            continue;
        }
        let landed = a.at + dir * along;
        let off = (to - landed).hypot();
        if off <= tolerance && best.is_none_or(|(d, _)| off < d) {
            best = Some((off, landed));
        }
    }
    best.map_or(to, |(_, p)| p)
}

/// The two anchors a segment runs between — the one it leaves (`at`) and the one
/// it arrives at, which wraps to 0 on the closing segment of a closed subpath.
///
/// `None` when `at` names no segment: an out-of-range index, a subpath too short,
/// or the last anchor of an open run.
pub fn segment_ends(subpaths: &[PenSubpath], at: PointRef) -> Option<(PointRef, PointRef)> {
    let sub = subpaths.get(at.0)?;
    let n = sub.anchors.len();
    if n < 2 || at.1 >= n {
        return None;
    }
    let next = (at.1 + 1) % n;
    (next != 0 || sub.closed).then_some(((at.0, at.1), (at.0, next)))
}

/// Whether the segment leaving `at` is written out as a straight line. Not derivable
/// from [`segment_cubic`], whose cubic for a line has control points at the thirds.
pub fn segment_is_straight(subpaths: &[PenSubpath], at: PointRef) -> bool {
    let Some((a, b)) = segment_ends(subpaths, at) else {
        return false;
    };
    match (
        subpaths.get(a.0).and_then(|s| s.anchors.get(a.1)),
        subpaths.get(b.0).and_then(|s| s.anchors.get(b.1)),
    ) {
        (Some(a), Some(b)) => a.straight_to(b),
        _ => false,
    }
}

/// The segment leaving `at`, as a cubic, so a caller can ask for a position at a
/// parameter without branching on line or curve.
///
/// A straight segment comes back degree-elevated, with control points at the thirds:
/// the degenerate form's parameterisation differs from `geometry::nearest_segment`'s
/// linear `t`; elevated, `B(t)` is `lerp(t)` identically.
pub fn segment_cubic(subpaths: &[PenSubpath], at: PointRef) -> Option<CubicBez> {
    let (a, b) = segment_ends(subpaths, at)?;
    let a = subpaths.get(a.0)?.anchors.get(a.1)?;
    let b = subpaths.get(b.0)?.anchors.get(b.1)?;
    Some(if a.straight_to(b) {
        let third = (b.at - a.at) / 3.0;
        CubicBez::new(a.at, a.at + third, b.at - third, b.at)
    } else {
        CubicBez::new(a.at, a.leaving(), b.arriving(), b.at)
    })
}

/// Where parameter `t` falls on the segment leaving `at`, in `subpaths`' space.
pub fn segment_point(subpaths: &[PenSubpath], at: PointRef, t: f64) -> Option<Point> {
    Some(segment_cubic(subpaths, at)?.eval(t.clamp(0.0, 1.0)))
}

/// Split the segment leaving `at` at parameter `t`, returning the new anchor.
///
/// The curve does not change shape. The new anchor takes no radius and its
/// neighbours keep theirs, since a radius rides on the anchor.
///
/// A straight segment splits by lerp with every handle zero: subdividing the
/// elevated cubic would put control points partway along the line, growing the path
/// on every read and write.
///
/// `None` when `at` names no segment (see [`segment_ends`]).
pub fn insert_point(subpaths: &mut [PenSubpath], at: PointRef, t: f64) -> Option<PointRef> {
    let t = t.clamp(0.0, 1.0);
    let (start, end) = segment_ends(subpaths, at)?;
    let a = *subpaths.get(start.0)?.anchors.get(start.1)?;
    let b = *subpaths.get(end.0)?.anchors.get(end.1)?;
    let inserted = if a.straight_to(&b) {
        PenAnchor::corner(a.at.lerp(b.at, t))
    } else {
        let curve = CubicBez::new(a.at, a.leaving(), b.arriving(), b.at);
        let (left, right) = (curve.subsegment(0.0..t), curve.subsegment(t..1.0));
        let mid = left.p3;
        let sub = subpaths.get_mut(at.0)?;
        sub.anchors[start.1].out = left.p1 - curve.p0;
        sub.anchors[end.1].back = right.p2 - curve.p3;
        PenAnchor {
            at: mid,
            out: right.p1 - mid,
            back: left.p2 - mid,
            radius: 0.0,
        }
    };
    let sub = subpaths.get_mut(at.0)?;
    sub.anchors.insert(at.1 + 1, inserted);
    Some((at.0, at.1 + 1))
}

/// Remove every segment in `cuts`, leaving the anchors either side in place.
///
/// Unlike `remove_points`' healing, a segment removal leaves a gap: a closed subpath
/// becomes open and an open one splits. The handles at each new end are zeroed. A
/// remainder of fewer than two anchors is dropped, as in [`remove_points`]; an empty
/// result means the caller deletes the node.
pub fn remove_segments(subpaths: &[PenSubpath], cuts: &[PointRef]) -> Vec<PenSubpath> {
    /// One run between two cuts, kept only if it still draws something, with the
    /// handles that described the removed segments zeroed off its new ends.
    fn push(out: &mut Vec<PenSubpath>, anchors: &mut Vec<PenAnchor>) {
        let mut anchors = std::mem::take(anchors);
        if anchors.len() < 2 {
            return;
        }
        if let Some(first) = anchors.first_mut() {
            first.back = Vec2::ZERO;
        }
        if let Some(last) = anchors.last_mut() {
            last.out = Vec2::ZERO;
        }
        out.push(PenSubpath {
            anchors,
            closed: false,
        });
    }

    let mut out: Vec<PenSubpath> = Vec::with_capacity(subpaths.len() + 1);
    for (i, sub) in subpaths.iter().enumerate() {
        let mut cut: Vec<usize> = cuts
            .iter()
            .filter(|at| at.0 == i && segment_ends(subpaths, **at).is_some())
            .map(|at| at.1)
            .collect();
        cut.sort_unstable();
        cut.dedup();
        if cut.is_empty() {
            out.push(sub.clone());
            continue;
        }
        let n = sub.anchors.len();
        let order: Vec<usize> = match sub.closed {
            true => (cut[0] + 1..n).chain(0..=cut[0]).collect(),
            false => (0..n).collect(),
        };
        let mut run: Vec<PenAnchor> = Vec::new();
        for j in order {
            run.push(sub.anchors[j]);
            if cut.contains(&j) {
                push(&mut out, &mut run);
            }
        }
        push(&mut out, &mut run);
    }
    out
}

/// Whether a run can be split at the anchor `at`: anywhere on a closed run, and
/// between the ends of an open one, but not at a rounded corner. An open end has
/// nothing to split, and a fillet needs both legs, so an end cannot carry one.
pub fn splittable(subpaths: &[PenSubpath], (s, a): PointRef) -> bool {
    subpaths.get(s).is_some_and(|sub| {
        let n = sub.anchors.len();
        a < n && (sub.closed || (a > 0 && a + 1 < n)) && !rounded(&sub.anchors[a])
    })
}

/// Whether `a` draws a fillet: a radius on a corner or a broken anchor. One on a
/// smooth anchor draws nothing.
fn rounded(a: &PenAnchor) -> bool {
    a.radius > 0.0 && (a.is_corner() || !a.is_smooth())
}

/// Why *Split at point* cannot cut at `points`, or `None` when one of them is
/// [`splittable`].
pub fn split_refusal(subpaths: &[PenSubpath], points: &[PointRef]) -> Option<&'static str> {
    if points.iter().any(|p| splittable(subpaths, *p)) {
        return None;
    }
    let at_a_fillet = points.iter().any(|&(s, a)| {
        subpaths
            .get(s)
            .and_then(|sub| sub.anchors.get(a))
            .is_some_and(rounded)
    });
    Some(match at_a_fillet {
        true => "A rounded corner can't be split",
        false => "An open end has nothing to split",
    })
}

/// Cut each run at the anchors of `points` that [`splittable`] admits — *Split at
/// point*. A closed run opens there and an open one becomes two. The anchor is kept
/// on both sides, its arriving handle on the end that finishes a run and its leaving
/// one on the end that starts the next, so the outline draws as before.
///
/// Also answers, per anchor split, the two ends it left as `(finishing, starting)`
/// in the new numbering.
pub fn split_at_points(
    subpaths: &[PenSubpath],
    points: &[PointRef],
) -> (Vec<PenSubpath>, Vec<(PointRef, PointRef)>) {
    let mut out: Vec<PenSubpath> = Vec::with_capacity(subpaths.len() + points.len());
    let mut pairs = Vec::new();
    for (i, sub) in subpaths.iter().enumerate() {
        let mut cut: Vec<usize> = points
            .iter()
            .filter(|p| p.0 == i && splittable(subpaths, **p))
            .map(|p| p.1)
            .collect();
        cut.sort_unstable();
        cut.dedup();
        if cut.is_empty() {
            out.push(sub.clone());
            continue;
        }
        let n = sub.anchors.len();
        // A closed run is walked from its first cut round to that cut again.
        let order: Vec<usize> = match sub.closed {
            true => (cut[0]..n).chain(0..=cut[0]).collect(),
            false => (0..n).collect(),
        };
        let last = order.len() - 1;
        let mut run: Vec<PenAnchor> = Vec::new();
        // The starting end of the closed run's first cut, paired when the walk
        // comes back round to it.
        let mut opened: Option<PointRef> = None;
        for (k, &j) in order.iter().enumerate() {
            let anchor = sub.anchors[j];
            if !cut.contains(&j) {
                run.push(anchor);
                continue;
            }
            let starting = PenAnchor {
                back: Vec2::ZERO,
                radius: 0.0,
                ..anchor
            };
            if run.is_empty() {
                opened = Some((out.len(), 0));
                run.push(starting);
                continue;
            }
            run.push(PenAnchor {
                out: Vec2::ZERO,
                radius: 0.0,
                ..anchor
            });
            let finishing = (out.len(), run.len() - 1);
            out.push(PenSubpath {
                anchors: std::mem::take(&mut run),
                closed: false,
            });
            if k == last {
                pairs.extend(opened.take().map(|s| (finishing, s)));
            } else {
                pairs.push((finishing, (out.len(), 0)));
                run.push(starting);
            }
        }
        if !run.is_empty() {
            out.push(PenSubpath {
                anchors: run,
                closed: false,
            });
        }
    }
    (out, pairs)
}

/// Bend a segment: pull the point at parameter `t` by `delta`, leaving both
/// anchors where they are.
///
/// The segment's two control points take the whole pull, split so the point at `t`
/// lands under the pointer with the smallest change: with `u = 3(1−t)²t` and
/// `v = 3(1−t)t²`, the minimum-norm solution is `δ₁ = delta·u/(u²+v²)`,
/// `δ₂ = delta·v/(u²+v²)`.
///
/// A straight segment is first elevated as [`segment_cubic`] reports. The anchors'
/// other handles are left alone, so bending beside a smooth point breaks its pair.
/// Near `t = 0` or `1` the bend does nothing rather than diverging.
pub fn bend_segment(subpaths: &mut [PenSubpath], at: PointRef, t: f64, delta: Vec2) {
    let Some((a, b)) = segment_ends(subpaths, at) else {
        return;
    };
    // A bend that has not moved must not elevate a line, which would rewrite the path.
    if delta == Vec2::ZERO {
        return;
    }
    let t = t.clamp(0.0, 1.0);
    let (u, v) = (3.0 * (1.0 - t) * (1.0 - t) * t, 3.0 * (1.0 - t) * t * t);
    let denom = u * u + v * v;
    if denom < 1e-9 {
        return;
    }
    let (d1, d2) = (delta * (u / denom), delta * (v / denom));
    let curve = match segment_cubic(subpaths, at) {
        Some(c) => c,
        None => return,
    };
    // Both read before either is written: both ends can be the same anchor.
    let (from, to) = (curve.p1 + d1, curve.p2 + d2);
    let anchors = (subpaths[a.0].anchors[a.1].at, subpaths[b.0].anchors[b.1].at);
    subpaths[a.0].anchors[a.1].out = from - anchors.0;
    subpaths[b.0].anchors[b.1].back = to - anchors.1;
}

/// The upright box the selected anchors occupy (not their handles). `None` below two
/// points, and for a flat box: its corners would land on the extreme points, where
/// the point wins the press (`canvas::NodeGrab`), so the handles could not be grabbed.
pub fn points_box(subpaths: &[PenSubpath], points: &[PointRef]) -> Option<Rect> {
    if points.len() < 2 {
        return None;
    }
    points
        .iter()
        .filter_map(|(s, a)| Some(subpaths.get(*s)?.anchors.get(*a)?.at))
        .map(|p| Rect::from_points(p, p))
        .reduce(|a, b| a.union(b))
        .filter(|b| b.width() > MIN_EXTENT && b.height() > MIN_EXTENT)
}

/// A run being drawn, with `arriving` attached to its tail.
///
/// The opposite orientation to `PenEdit::working`'s: the pen appends to us, so the
/// grabbed endpoint must come first. `from_start` says the grab was at index 0,
/// which needs no reversal.
pub fn join_runs(head: &[PenAnchor], arriving: &PenSubpath, from_start: bool) -> PenSubpath {
    let mut tail = arriving.clone();
    if !from_start {
        tail.reverse();
    }
    PenSubpath {
        anchors: head.iter().copied().chain(tail.anchors).collect(),
        closed: false,
    }
}

/// The two **open ends** a point selection names, or `None` when it does not name
/// exactly two — the subject *Join* acts on (`context-menus.md` §6.5).
///
/// The menu row's gate and [`join_ends`]' precondition, spelled once so a live row
/// cannot reach a refusal. Three refusals:
///
/// - A closed run has no ends.
/// - An anchor in the middle of a run is not an end; joining there is a split first.
/// - A two-anchor run cannot be closed: the closing segment would retrace its only
///   one, a shape with no interior. Splicing it onto a different run is fine.
pub fn joinable_ends(subpaths: &[PenSubpath], points: &[PointRef]) -> Option<(PointRef, PointRef)> {
    let [a, b] = points else { return None };
    let open_end = |&(s, i): &PointRef| {
        let sub = subpaths.get(s)?;
        let last = sub.anchors.len().checked_sub(1)?;
        (!sub.closed && (i == 0 || i == last)).then_some(())
    };
    open_end(a)?;
    open_end(b)?;
    if a.0 == b.0 && subpaths.get(a.0).is_some_and(|s| s.anchors.len() < 3) {
        return None;
    }
    (a != b).then_some((*a, *b))
}

/// Fuse the two open ends [`joinable_ends`] found, and say which segment the join
/// created (Illustrator's *Join*):
///
/// - Both ends of one run: the run closes, and the new segment is the closing one,
///   which `geometry::anchor_runs` names by the last anchor.
/// - Ends of two runs: they splice into one open run at the lower subpath index.
///
/// Orientation is [`join_runs`]'s. Nothing is merged: coincident ends stay two
/// anchors with a zero-length segment, as the pen's own join leaves them
/// (`canvas::pen_join`).
pub fn join_ends(
    subpaths: &[PenSubpath],
    a: PointRef,
    b: PointRef,
) -> Option<(Vec<PenSubpath>, PointRef)> {
    let mut list = subpaths.to_vec();
    if a.0 == b.0 {
        let sub = list.get_mut(a.0)?;
        sub.closed = true;
        let last = sub.anchors.len().checked_sub(1)?;
        return Some((list, (a.0, last)));
    }
    let mut head = list.get(a.0)?.clone();
    if a.1 == 0 {
        head.reverse();
    }
    let seam = head.anchors.len().checked_sub(1)?;
    let joined = join_runs(&head.anchors, list.get(b.0)?, b.1 == 0);
    let (keep, gone) = (a.0.min(b.0), a.0.max(b.0));
    list[keep] = joined;
    list.remove(gone);
    Some((list, (keep, seam)))
}

/// Turn the selected anchors about `pivot` by `angle` radians.
///
/// Handles turn with their anchors and keep their length. As in [`map_subpaths`], the
/// `Affine` goes through the control points, which keeps a zero-length handle at zero.
pub fn rotate_points(subpaths: &mut [PenSubpath], points: &[PointRef], pivot: Point, angle: f64) {
    let t = Affine::translate(pivot.to_vec2())
        * Affine::rotate(angle)
        * Affine::translate(-pivot.to_vec2());
    for at in points {
        let Some(a) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) else {
            continue;
        };
        let (leaving, arriving) = (t * a.leaving(), t * a.arriving());
        a.at = t * a.at;
        a.out = leaving - a.at;
        a.back = arriving - a.at;
    }
}

/// Scale the selected anchors about `box_`, as a handle drag on it asks.
///
/// The arithmetic is [`resize_factors`]'. Handles scale componentwise with their
/// anchors, since they are offsets. Radii are left alone (§5.6).
pub fn resize_points(
    subpaths: &mut [PenSubpath],
    points: &[PointRef],
    box_: Rect,
    handle: Handle,
    p: Point,
    opts: Resize,
) {
    let (sx, sy, anchor) = resize_factors(box_, handle, p, opts.keep_ratio, opts.symmetric);
    for at in points {
        let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) else {
            continue;
        };
        an.at = Point::new(
            anchor.x + (an.at.x - anchor.x) * sx,
            anchor.y + (an.at.y - anchor.y) * sy,
        );
        an.out = Vec2::new(an.out.x * sx, an.out.y * sy);
        an.back = Vec2::new(an.back.x * sx, an.back.y * sy);
    }
}

/// One coordinate of an anchor, on `axis`.
fn coord(p: Point, axis: Axis) -> f64 {
    match axis {
        Axis::X => p.x,
        Axis::Y => p.y,
    }
}

fn offset(axis: Axis, d: f64) -> Vec2 {
    match axis {
        Axis::X => Vec2::new(d, 0.0),
        Axis::Y => Vec2::new(0.0, d),
    }
}

/// The extent of `points` along `axis`, or `None` below two points.
fn span(subpaths: &[PenSubpath], points: &[PointRef], axis: Axis) -> Option<(f64, f64)> {
    let mut vals = points
        .iter()
        .filter_map(|(s, a)| subpaths.get(*s)?.anchors.get(*a))
        .map(|an| coord(an.at, axis));
    let first = vals.next()?;
    let (lo, hi) = vals.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (points.len() >= 2).then_some((lo, hi))
}

/// Align the selected anchors along `axis`, against the box **they** occupy.
///
/// Against their own extent, the only candidate: unlike layers (`align_target`),
/// points have no container but the path, whose box is derived from them.
pub fn align_points(subpaths: &mut [PenSubpath], points: &[PointRef], axis: Axis, edge: Edge) {
    let Some((lo, hi)) = span(subpaths, points, axis) else {
        return;
    };
    let to = match edge {
        Edge::Min => lo,
        Edge::Mid => (lo + hi) * 0.5,
        Edge::Max => hi,
    };
    for at in points {
        let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) else {
            continue;
        };
        an.at += offset(axis, to - coord(an.at, axis));
    }
}

/// Space the selected anchors evenly along `axis`.
///
/// Equal positions, where layers get equal gaps (a point has no width), so this is a
/// lerp between the extremes. Fewer than three does nothing: the end points are pinned.
pub fn distribute_points(subpaths: &mut [PenSubpath], points: &[PointRef], axis: Axis) {
    if points.len() < 3 {
        return;
    }
    let Some((lo, hi)) = span(subpaths, points, axis) else {
        return;
    };
    let order = points_along(subpaths, points, axis);
    let step = (hi - lo) / (order.len() - 1).max(1) as f64;
    for (i, (at, was)) in order.iter().enumerate() {
        let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) else {
            continue;
        };
        an.at += offset(axis, lo + step * i as f64 - was);
    }
}

/// How long a handle invented for a smooth anchor is, as a fraction of the chord to
/// the neighbour it faces: the standard third, so it suits any path size.
const SMOOTH_HANDLE_FRACTION: f64 = 1.0 / 3.0;

/// Make the selected anchors corners or smooth points — Illustrator's *Convert to
/// corner / smooth*, and the menu rows over `context-menus.md` §6.5.
///
/// Two cases, and only the second invents anything:
///
/// - The anchor already has a handle: "smooth" means mirror, keeping the longer
///   handle, which was aimed on purpose.
/// - It has none: the tangent is the chord `next − prev`, at
///   [`SMOOTH_HANDLE_FRACTION`] of the shorter leg (a longer handle loops).
///
/// Both handles get the same length: a smooth anchor is `back == −out` exactly
/// (`is_smooth`), and an unequal collinear pair would be pulled apart by the next
/// handle drag. An endpoint of an open subpath gets one handle, since smoothness is a
/// property of a joint between two segments. The corner radius is left alone: on a
/// smooth anchor it draws nothing (`geometry::fillet`) and returns with the corner.
pub fn set_smoothness(subpaths: &mut [PenSubpath], points: &[PointRef], smooth: bool) {
    for at in points {
        let Some(sub) = subpaths.get(at.0) else {
            continue;
        };
        let Some(handles) = (if smooth {
            smoothed_handles(sub, at.1)
        } else {
            sub.anchors.get(at.1).map(|_| (Vec2::ZERO, Vec2::ZERO))
        }) else {
            continue;
        };
        if let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) {
            (an.out, an.back) = handles;
        }
    }
}

/// The `(out, back)` a smoothed anchor `i` of `sub` should carry, or `None` when
/// there is nothing to derive one from — a lone anchor, or a chord of zero length.
fn smoothed_handles(sub: &PenSubpath, i: usize) -> Option<(Vec2, Vec2)> {
    let an = sub.anchors.get(i)?;
    let n = sub.anchors.len();
    let prev = if i > 0 {
        Some(i - 1)
    } else if sub.closed && n > 1 {
        Some(n - 1)
    } else {
        None
    };
    let next = if i + 1 < n {
        Some(i + 1)
    } else if sub.closed && n > 1 {
        Some(0)
    } else {
        None
    };
    // Already shaped: mirror the handle that was aimed on purpose. The missing side
    // of an endpoint stays zero; a lone anchor keeps the mirrored pair.
    let (out, back) = (an.out, an.back);
    if out.hypot() > 1e-9 || back.hypot() > 1e-9 {
        let long = if out.hypot() >= back.hypot() {
            out
        } else {
            -back
        };
        return Some(match (prev.is_some(), next.is_some()) {
            (false, true) => (long, Vec2::ZERO),
            (true, false) => (Vec2::ZERO, -long),
            _ => (long, -long),
        });
    }
    fresh_handles(sub, i)
}

/// The `(out, back)` anchor `i` of `sub` gets made smooth from scratch, whatever
/// handles it has: along the line between its neighbours, each a third of the
/// shorter leg, or along its one leg at an open end.
fn fresh_handles(sub: &PenSubpath, i: usize) -> Option<(Vec2, Vec2)> {
    let an = sub.anchors.get(i)?;
    let n = sub.anchors.len();
    let prev = match (i > 0, sub.closed && n > 1) {
        (true, _) => Some(i - 1),
        (false, true) => Some(n - 1),
        (false, false) => None,
    };
    let next = match (i + 1 < n, sub.closed && n > 1) {
        (true, _) => Some(i + 1),
        (false, true) => Some(0),
        (false, false) => None,
    };
    let leg = |j: usize| sub.anchors.get(j).map(|o| o.at - an.at);
    match (prev.and_then(leg), next.and_then(leg)) {
        (Some(back_leg), Some(out_leg)) => {
            let dir = out_leg - back_leg;
            (dir.hypot() > 1e-9).then(|| {
                let unit = dir / dir.hypot();
                let len = out_leg.hypot().min(back_leg.hypot()) * SMOOTH_HANDLE_FRACTION;
                (unit * len, -unit * len)
            })
        }
        (Some(leg), None) => {
            (leg.hypot() > 1e-9).then(|| (Vec2::ZERO, leg * SMOOTH_HANDLE_FRACTION))
        }
        (None, Some(leg)) => {
            (leg.hypot() > 1e-9).then(|| (leg * SMOOTH_HANDLE_FRACTION, Vec2::ZERO))
        }
        (None, None) => None,
    }
}

/// *Smooth selected*: move each anchor of `points`' handles `amount` (0–1) of the
/// way from where they are to [`fresh_handles`]' — all the way is *Make smooth*
/// from scratch, none leaves them.
pub fn smooth_points(subpaths: &mut [PenSubpath], points: &[PointRef], amount: f64) {
    let amount = amount.clamp(0.0, 1.0);
    for &(s, a) in points {
        let Some((out, back)) = subpaths.get(s).and_then(|sub| fresh_handles(sub, a)) else {
            continue;
        };
        if let Some(an) = subpaths.get_mut(s).and_then(|sub| sub.anchors.get_mut(a)) {
            an.out = an.out.lerp(out, amount);
            an.back = an.back.lerp(back, amount);
        }
    }
}

/// How far, in world units, the outline may move for a point to count as changing
/// nothing ([`redundant_points`]).
const REDUNDANT_EPS: f64 = 1e-3;

/// The anchors whose removal leaves the outline as it is, taken out, and where each
/// stood. Three kinds, each checked against the run as it is after the ones before:
///
/// - one on a zero-length segment, the twin of the anchor before it;
/// - one between two lines it lies straight along;
/// - one splitting what is one cubic in two, its handles in line and the curves
///   either side the two halves of a single cubic.
///
/// A rounded corner draws more than its anchor, so it is kept, and so are its two
/// neighbours, since its fillet is clamped to half of each leg and a longer leg
/// would round it further. A run's open ends and its last two anchors stay too.
pub fn redundant_points(subpaths: &[PenSubpath]) -> (Vec<PenSubpath>, Vec<Point>) {
    use std::collections::VecDeque;
    let mut out = Vec::with_capacity(subpaths.len());
    let mut gone = Vec::new();
    for sub in subpaths {
        // The run so far, its last anchor checked against each next one as it
        // comes: a removal there lets the anchor before meet a new neighbour,
        // which the loop then looks at in turn. Linear, where removing from the
        // middle of a `Vec` was quadratic.
        let mut kept: VecDeque<PenAnchor> = VecDeque::with_capacity(sub.anchors.len());
        let mut left = sub.anchors.len();
        for &next in &sub.anchors {
            let mut c = next;
            while kept.len() >= 2 && left + kept.len() > 2 {
                let (a, b) = (kept[kept.len() - 2], kept[kept.len() - 1]);
                let Some((out_a, back_c)) = merged_handles(a, b, c) else {
                    break;
                };
                kept.pop_back();
                if let Some(a) = kept.back_mut() {
                    a.out = out_a;
                }
                c.back = back_c;
                gone.push(b.at);
            }
            kept.push_back(c);
            left -= 1;
        }
        // A closed run's seam: its last anchor between the one before and the
        // first, then its first between the last and the second, until neither goes.
        while sub.closed && kept.len() > 2 {
            let n = kept.len();
            if let Some((out_a, back_c)) = merged_handles(kept[n - 2], kept[n - 1], kept[0]) {
                gone.push(kept[n - 1].at);
                kept.pop_back();
                kept[n - 2].out = out_a;
                kept[0].back = back_c;
            } else if let Some((out_a, back_c)) = merged_handles(kept[n - 1], kept[0], kept[1]) {
                gone.push(kept[0].at);
                kept.pop_front();
                kept[n - 2].out = out_a;
                kept[0].back = back_c;
            } else {
                break;
            }
        }
        out.push(PenSubpath {
            anchors: kept.into(),
            closed: sub.closed,
        });
    }
    (out, gone)
}

/// The handles `a` leaves on and `c` arrives on once `b` between them goes, if `b`
/// changes nothing ([`redundant_points`]): never a rounded `b`, nor one beside a
/// rounded corner.
fn merged_handles(a: PenAnchor, b: PenAnchor, c: PenAnchor) -> Option<(Vec2, Vec2)> {
    if [a.radius, b.radius, c.radius].iter().any(|r| *r != 0.0) {
        return None;
    }
    let near = |u: Vec2| u.hypot() <= REDUNDANT_EPS;
    // A twin of the anchor before: `a` takes over `b`'s way out.
    if near(b.at - a.at) && near(a.out) && near(b.back) {
        return Some((b.out, c.back));
    }
    if near(b.at - c.at) && near(b.out) && near(c.back) {
        return Some((a.out, b.back));
    }
    let straight = [a.out, b.back, b.out, c.back].into_iter().all(near);
    if straight {
        let (ab, bc) = (b.at - a.at, c.at - b.at);
        let off = ab.cross(bc).abs() / (ab + bc).hypot().max(f64::EPSILON);
        return (off <= REDUNDANT_EPS && ab.dot(bc) > 0.0).then_some((Vec2::ZERO, Vec2::ZERO));
    }
    let (lb, lo) = (b.back.hypot(), b.out.hypot());
    if lb <= REDUNDANT_EPS || lo <= REDUNDANT_EPS {
        return None;
    }
    // Where along the one cubic `b` would sit, from how its handles divide.
    let t = lb / (lb + lo);
    let p1 = a.at + a.out / t;
    let p2 = c.at + c.back / (1.0 - t);
    let whole = CubicBez::new(a.at, p1, p2, c.at);
    let left = CubicBez::new(a.at, a.at + a.out, b.at + b.back, b.at);
    let right = CubicBez::new(b.at, b.at + b.out, c.at + c.back, c.at);
    let same = |x: CubicBez, y: CubicBez| {
        [(x.p0, y.p0), (x.p1, y.p1), (x.p2, y.p2), (x.p3, y.p3)]
            .iter()
            .all(|(u, v)| u.distance(*v) <= REDUNDANT_EPS)
    };
    (same(whole.subsegment(0.0..t), left) && same(whole.subsegment(t..1.0), right))
        .then_some((p1 - a.at, p2 - c.at))
}

/// *Add points*: cut every segment into `pieces` of equal length, the new anchors
/// smooth where the segment curves, so the outline draws as before. The two legs
/// of a rounded corner stay whole: its fillet is clamped to half of each leg, so a
/// shorter leg would round it less.
pub fn split_segments(subpaths: &[PenSubpath], pieces: usize) -> Vec<PenSubpath> {
    use crate::kurbo::ParamCurveArclen;
    let pieces = pieces.max(1);
    let mut out = Vec::with_capacity(subpaths.len());
    for (s, sub) in subpaths.iter().enumerate() {
        let n = sub.anchors.len();
        let mut anchors: Vec<PenAnchor> = Vec::with_capacity(n * pieces);
        // The arriving handle the last piece of a curve leaves the next anchor.
        let mut arriving: Option<Vec2> = None;
        for i in 0..n {
            let mut here = sub.anchors[i];
            if let Some(back) = arriving.take() {
                here.back = back;
            }
            anchors.push(here);
            let Some(curve) = segment_cubic(subpaths, (s, i)) else {
                continue;
            };
            let length = curve.arclen(1e-6);
            let j = (i + 1) % n;
            let rounded = sub.anchors[i].radius != 0.0 || sub.anchors[j].radius != 0.0;
            if pieces < 2 || length <= f64::EPSILON || rounded {
                continue;
            }
            let straight = sub.anchors[i].out == Vec2::ZERO && sub.anchors[j].back == Vec2::ZERO;
            let mut cuts = vec![0.0];
            cuts.extend(
                (1..pieces).map(|k| curve.inv_arclen(length * k as f64 / pieces as f64, 1e-6)),
            );
            cuts.push(1.0);
            let parts: Vec<CubicBez> = cuts
                .windows(2)
                .map(|w| curve.subsegment(w[0]..w[1]))
                .collect();
            let handle = |v: Vec2| if straight { Vec2::ZERO } else { v };
            if let Some(last) = anchors.last_mut() {
                last.out = handle(parts[0].p1 - parts[0].p0);
            }
            for w in parts.windows(2) {
                anchors.push(PenAnchor {
                    at: w[1].p0,
                    out: handle(w[1].p1 - w[1].p0),
                    back: handle(w[0].p2 - w[0].p3),
                    radius: 0.0,
                });
            }
            let end = parts[parts.len() - 1];
            let back = handle(end.p2 - end.p3);
            // The closing segment arrives at the run's first anchor, already placed.
            match j == 0 {
                true => anchors[0].back = back,
                false => arriving = Some(back),
            }
        }
        out.push(PenSubpath {
            anchors,
            closed: sub.closed,
        });
    }
    out
}

/// The selected anchors, paired with where they sit on `axis`, sorted along it.
fn points_along(subpaths: &[PenSubpath], points: &[PointRef], axis: Axis) -> Vec<(PointRef, f64)> {
    let mut order: Vec<(PointRef, f64)> = points
        .iter()
        .filter_map(|at| {
            let an = subpaths.get(at.0)?.anchors.get(at.1)?;
            Some((*at, coord(an.at, axis)))
        })
        .collect();
    order.sort_by(|a, b| a.1.total_cmp(&b.1));
    order
}

/// The distance between each neighbouring pair of selected anchors along `axis`:
/// centre-to-centre, since a point has no edges (`build::gaps_along`'s point twin).
pub fn point_spacings(subpaths: &[PenSubpath], points: &[PointRef], axis: Axis) -> Vec<f64> {
    points_along(subpaths, points, axis)
        .windows(2)
        .map(|pair| pair[1].1 - pair[0].1)
        .collect()
}

/// Put exactly `gap` between each neighbouring pair of selected anchors along
/// `axis`, holding the **first on that axis** where it is.
///
/// The point twin of `build::distribute_spacing`, with no anchor argument since points
/// have no key to designate. Two points are enough: they have one gap.
pub fn space_points(subpaths: &mut [PenSubpath], points: &[PointRef], axis: Axis, gap: f64) {
    if points.len() < 2 || !gap.is_finite() {
        return;
    }
    let order = points_along(subpaths, points, axis);
    let Some(start) = order.first().map(|(_, v)| *v) else {
        return;
    };
    for (i, (at, was)) in order.iter().enumerate() {
        let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) else {
            continue;
        };
        an.at += offset(axis, start + gap * i as f64 - was);
    }
}

/// Remove `points`, healing each subpath by joining the anchors either side.
///
/// Leaving a gap is [`remove_segments`], chosen by which of the two is selected. A
/// subpath left with fewer than two anchors is dropped; an empty result means the
/// caller deletes the node.
pub fn remove_points(subpaths: &[PenSubpath], points: &[PointRef]) -> Vec<PenSubpath> {
    let mut out: Vec<PenSubpath> = Vec::with_capacity(subpaths.len());
    for (i, sub) in subpaths.iter().enumerate() {
        let anchors: Vec<PenAnchor> = sub
            .anchors
            .iter()
            .enumerate()
            .filter(|(j, _)| !points.contains(&(i, *j)))
            .map(|(_, a)| *a)
            .collect();
        if anchors.len() >= 2 {
            out.push(PenSubpath {
                anchors,
                closed: sub.closed,
            });
        }
    }
    out
}

/// The anchor count of each subpath, for the app's `PointSet::retain_valid`. No
/// production caller, like its partner; kept for the tests that pin the truncation.
pub fn subpath_lengths(subpaths: &[PenSubpath]) -> Vec<usize> {
    subpaths.iter().map(|s| s.anchors.len()).collect()
}

/// Which subpaths a set of point (or segment) references lands in, ascending and
/// without repeats — the bridge to verbs whose subject is a whole run.
pub fn subpaths_touched(points: &[PointRef]) -> Vec<usize> {
    let mut out: Vec<usize> = points.iter().map(|(s, _)| *s).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Traverse the named subpaths the other way round.
///
/// Fills are non-zero (`boolean.rs`), so a contained subpath drawn the same way round
/// fills solid and the opposite way cuts a hole. Direction stays the designer's
/// (auto-reversing breaks for partly overlapping runs); the index remap this forces
/// is `PointSet::reverse_within`.
pub fn reverse_subpaths(subpaths: &mut [PenSubpath], which: &[usize]) {
    for i in which {
        if let Some(sub) = subpaths.get_mut(*i) {
            sub.reverse();
        }
    }
}

/// Where the pen should snap to close the path, at pointer position `world`.
///
/// `Some` is the first anchor's position, used both to draw the pending segment and
/// to decide that a press closes, so the snap is a promise the click keeps. Only the
/// first anchor offers a close. `radius_px` is screen pt, so the world tolerance
/// shrinks as the view zooms in.
pub fn pen_close_snap(
    anchors: &[PenAnchor],
    world: Point,
    zoom: f64,
    radius_px: f64,
) -> Option<Point> {
    let first = anchors.first().filter(|_| anchors.len() >= 2)?;
    let near = (first.at - world).hypot() * zoom < radius_px;
    near.then_some(first.at)
}

/// A visible solid stroke of `color` at `width`, every other setting at its default.
pub fn solid_stroke(color: Color, width: f64) -> Stroke {
    Stroke {
        brush: Brush::Solid(color).into(),
        width,
        ..Default::default()
    }
}

/// Create a `Path` node from world-space pen `anchors` under `parent`, carrying the
/// one `stroke` and no fill.
///
/// The node origin sits at the first anchor. `close` joins the last anchor back to
/// the first, through their handles. Fewer than two anchors yields an empty transaction.
#[cfg(test)]
pub fn create_path(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    anchors: &[PenAnchor],
    close: bool,
    stroke: Stroke,
) -> Transaction {
    let one = [PenSubpath {
        anchors: anchors.to_vec(),
        closed: close,
    }];
    create_paths(id, parent, index, parent_world, &one, stroke)
}

/// Create a `Path` node from world-space pen `subpaths` under `parent`, carrying
/// the one `stroke` and no fill — several when a mirrored run does not join.
///
/// The node origin sits at the first subpath's first anchor. A subpath of fewer
/// than two anchors is left out; none left yields an empty transaction.
pub fn create_paths(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    subpaths: &[PenSubpath],
    stroke: Stroke,
) -> Transaction {
    let subpaths: Vec<PenSubpath> = subpaths
        .iter()
        .filter(|s| s.anchors.len() >= 2)
        .cloned()
        .collect();
    let Some(first) = subpaths.first() else {
        return Transaction(vec![]);
    };
    let origin = parent_world.inverse() * first.anchors[0].at;
    let mut path = pen_path(&subpaths);
    path.apply_affine(Affine::translate(-origin.to_vec2()) * parent_world.inverse());
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Path {
                path,
                corner_radii: pen_radii(&subpaths),
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            transform: Some(Affine::translate(origin.to_vec2())),
            name: None,
        },
        Operation::SetStrokes {
            id,
            strokes: keyed_by_position([stroke]),
        },
    ])
}

/// Write world-space `subpaths` back into the existing `Path` node `id`, whose
/// own world transform is `node_world`.
///
/// The partner of [`create_paths`] for the resume case, except that the transform is
/// not touched: extending the start of a path must not move its origin.
///
/// Fewer than two anchors in every subpath yields an empty transaction, and so does
/// a rewrite that matches `current`, the path the node already holds: resuming and
/// pressing Escape must leave the document untouched. It relies on the caller handing
/// the subpath back in the orientation it was read in (`canvas::finish_pen`).
pub fn rewrite_path(
    id: NodeId,
    node_world: Affine,
    subpaths: &[PenSubpath],
    current: Option<(&BezPath, &[f64])>,
) -> Transaction {
    if !subpaths.iter().any(|s| s.anchors.len() >= 2) {
        return Transaction(vec![]);
    }
    let mut path = pen_path(subpaths);
    path.apply_affine(node_world.inverse());
    let corner_radii = pen_radii(subpaths);
    // Both sides go to the pen's canonical form first: the `pen_anchors` → `pen_path`
    // round trip adds a `LineTo` to the ordinary SVG spelling of a closed shape, so
    // comparing raw would rewrite on a bare click. The forms differ only in
    // zero-length segments and zero radii, so a match never drops an edit. They
    // are compared in world space, each through the same arithmetic: a world that
    // is not an integer translation does not round-trip, so the local path read
    // back would differ from the stored one by an ulp.
    let canonical = current.map(|(c, r)| {
        let mut subs = pen_anchors(c, r);
        let radii = pen_radii(&subs);
        map_subpaths(&mut subs, node_world);
        (pen_path(&subs), radii)
    });
    let drawn = pen_path(subpaths);
    if canonical.is_some_and(|(c, r)| c.elements() == drawn.elements() && r == corner_radii) {
        return Transaction(vec![]);
    }
    Transaction(vec![Operation::SetGeometry {
        id,
        geometry: GeometryPatch::Path {
            path,
            corner_radii,
            mirror: None,
        },
    }])
}

/// The path `id` is drawn as, as world-space subpaths, with its world transform.
///
/// **Drawn, not stored**: a path pinned on both edges of an axis is drawn with
/// its points stretched (`container::inset_stretch`), and an edit must act on
/// what is on screen. The edit's `SetGeometry` then writes the drawn points back
/// as the stored ones, in the edit's own undo step.
pub fn path_subpaths(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
) -> Option<(Affine, Vec<PenSubpath>)> {
    let NodeKind::Path {
        path, corner_radii, ..
    } = res.used_kind(doc, id)?
    else {
        return None;
    };
    let world = res.world_transform(id)?;
    let mut subpaths = pen_anchors(path, corner_radii);
    map_subpaths(&mut subpaths, world);
    Some((world, subpaths))
}

/// Why two paths cannot be joined: one has no open end.
pub const NO_OPEN_ENDS: &str = "Both paths need an open end";

/// The nearest pair of open ends between the paths `keep` and `other`, in world
/// space: an end of `keep`'s subpaths, and one of `other`'s numbered as if its
/// subpaths followed `keep`'s.
pub fn path_join_ends(
    doc: &Document,
    res: &Resolved,
    keep: NodeId,
    other: NodeId,
) -> Result<(PointRef, PointRef), &'static str> {
    let (_, ka) = path_subpaths(doc, res, keep).ok_or(NO_OPEN_ENDS)?;
    let (_, kb) = path_subpaths(doc, res, other).ok_or(NO_OPEN_ENDS)?;
    let ends = |subs: &[PenSubpath]| -> Vec<(PointRef, Point)> {
        let mut out = Vec::new();
        for (s, sub) in subs.iter().enumerate() {
            if sub.closed || sub.anchors.len() < 2 {
                continue;
            }
            let last = sub.anchors.len() - 1;
            out.push(((s, 0), sub.anchors[0].at));
            out.push(((s, last), sub.anchors[last].at));
        }
        out
    };
    let mut best: Option<(f64, PointRef, PointRef)> = None;
    for (ra, pa) in ends(&ka) {
        for (rb, pb) in ends(&kb) {
            let d = (pa - pb).hypot();
            if best.is_none_or(|(bd, ..)| d < bd) {
                best = Some((d, ra, (rb.0 + ka.len(), rb.1)));
            }
        }
    }
    let (_, ra, rb) = best.ok_or(NO_OPEN_ENDS)?;
    Ok((ra, rb))
}

/// *Join paths*: `other`'s subpaths move into `keep`, the nearest pair of open ends
/// between them spliced into one run ([`path_join_ends`], [`join_ends`]). `keep`
/// keeps its paint and name; `other` is deleted as *Delete* deletes it.
pub fn join_paths(
    doc: &Document,
    res: &Resolved,
    keep: NodeId,
    other: NodeId,
) -> Result<Transaction, &'static str> {
    let (a, b) = path_join_ends(doc, res, keep, other)?;
    let (Some((world, mut list)), Some((_, theirs))) = (
        path_subpaths(doc, res, keep),
        path_subpaths(doc, res, other),
    ) else {
        return Err(NO_OPEN_ENDS);
    };
    list.extend(theirs);
    let (list, _) = join_ends(&list, a, b).ok_or(NO_OPEN_ENDS)?;
    let mut tx = rewrite_path(keep, world, &list, None);
    tx.0.push(Operation::DeleteNode { id: other });
    tx.0.extend(crate::component::relink_for_delete(doc, &[other]));
    Ok(tx)
}

/// A point edit of the path `id` written back: `subpaths` is `base` edited, both in
/// world space. A path mirrored across its own axes is made symmetric again first
/// (`symmetry::symmetric_edit`), so editing one side moves its image. Compared
/// against the path as drawn, as [`path_subpaths`] reads it.
pub fn rewrite_points(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    world: Affine,
    base: &[PenSubpath],
    mut subpaths: Vec<PenSubpath>,
) -> Transaction {
    let Some(NodeKind::Path {
        path,
        corner_radii,
        mirror,
        ..
    }) = res.used_kind(doc, id)
    else {
        return Transaction(Vec::new());
    };
    if !mirror.is_none() {
        let to_local = world.inverse();
        let mut base = base.to_vec();
        map_subpaths(&mut base, to_local);
        map_subpaths(&mut subpaths, to_local);
        let at = crate::symmetry::origin(&pen_path(&base), *mirror);
        crate::symmetry::symmetric_edit(&base, &mut subpaths, *mirror, at);
        map_subpaths(&mut subpaths, world);
    }
    rewrite_path(id, world, &subpaths, Some((path, corner_radii)))
}
