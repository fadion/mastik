//! *Distort* (`distort::distort`) — Roughen, Zig-zag and Pucker / Bloat — over the
//! catalogue's shapes and open paths as anchors, whole and on a selected run, with
//! smooth and corner handles. Each result is checked against what the filter
//! promises rather than a stored answer: Roughen moves no point further than its
//! size and draws the same for the same seed, Zig-zag puts each new point half its
//! size off the segment it rides, Pucker / Bloat keeps the anchors and moves each
//! segment's middle toward or away from the centre by its amount, zero leaves a
//! straight-sided outline as drawn, a segment outside the selection is untouched,
//! and nothing goes non-finite.

use crate::common;
use mastik_core::distort::{Filter, distort};
use mastik_core::edit::{PenAnchor, PenSubpath, PointRef, pen_anchors, pen_path};
use mastik_core::kurbo::{BezPath, CubicBez, ParamCurve, ParamCurveNearest, Point, Rect, Vec2};

const EPS: f64 = 1e-6;

/// The inputs: every catalogue shape and open path, plus degenerate runs.
fn inputs() -> Vec<(String, Vec<PenSubpath>)> {
    let mut v: Vec<(String, Vec<PenSubpath>)> = common::closed_shapes()
        .into_iter()
        .chain(common::open_paths())
        .map(|(n, p)| (n.to_string(), pen_anchors(&p, &[])))
        .collect();
    let parse = |d: &str| pen_anchors(&BezPath::from_svg(d).unwrap(), &[]);
    v.push(("a lone point".to_string(), parse("M5,5")));
    v.push((
        "a zero-length side".to_string(),
        parse("M0,0 L0,0 L40,0 L40,30 Z"),
    ));
    v.push((
        "far out".to_string(),
        parse("M1e7,1e7 L1.00001e7,1e7 L1.00001e7,1.00002e7 Z"),
    ));
    v
}

fn filters() -> Vec<(String, Filter)> {
    let mut v = Vec::new();
    for (size, detail) in [(0.0, 0.8), (3.0, 0.0), (5.0, 0.5), (12.0, 1.0)] {
        for seed in [1, 77] {
            v.push((
                format!("roughen {size} at {detail}, seed {seed}"),
                Filter::Roughen { size, detail, seed },
            ));
        }
    }
    for (size, ridges) in [(0.0, 3), (4.0, 1), (6.0, 5), (10.0, 40)] {
        v.push((
            format!("zig-zag {size} × {ridges}"),
            Filter::ZigZag { size, ridges },
        ));
    }
    for amount in [0.0, -1.0, -0.4, 0.3, 1.5] {
        v.push((
            format!("pucker/bloat {amount}"),
            Filter::PuckerBloat { amount },
        ));
    }
    v
}

fn seg(a: &mastik_core::edit::PenAnchor, b: &mastik_core::edit::PenAnchor) -> CubicBez {
    CubicBez::new(a.at, a.at + a.out, b.at + b.back, b.at)
}

/// How far `p` is from the outline `subs` draws.
fn dist(subs: &[PenSubpath], p: Point) -> f64 {
    let path = pen_path(subs);
    let mut d = f64::INFINITY;
    for s in path.segments() {
        d = d.min(s.nearest(p, 1e-9).distance_sq.sqrt());
    }
    // A lone anchor draws no segment.
    for a in subs.iter().flat_map(|s| &s.anchors) {
        d = d.min((a.at - p).hypot());
    }
    d
}

/// The segments of `sub` as `(from, to)` anchor indices.
fn segments(sub: &PenSubpath) -> Vec<(usize, usize)> {
    let n = sub.anchors.len();
    match (sub.closed, n) {
        (_, 0 | 1) => Vec::new(),
        (true, _) => (0..n).map(|i| (i, (i + 1) % n)).collect(),
        (false, _) => (0..n - 1).map(|i| (i, i + 1)).collect(),
    }
}

fn straight_sided(subs: &[PenSubpath]) -> bool {
    subs.iter()
        .flat_map(|s| &s.anchors)
        .all(|a| a.out.hypot() < EPS && a.back.hypot() < EPS)
}

/// Everything wrong with `filter` over `subs` (on `selected`, or the whole).
fn distort_case(
    subs: &[PenSubpath],
    filter: Filter,
    smooth: bool,
    selected: &[PointRef],
) -> Vec<String> {
    let mut out = Vec::new();
    let got = distort(subs, selected, filter, smooth);
    let finite = |p: Point| p.x.is_finite() && p.y.is_finite();
    if got
        .subpaths
        .iter()
        .flat_map(|s| &s.anchors)
        .any(|a| !finite(a.at) || !finite(a.out.to_point()) || !finite(a.back.to_point()))
    {
        return vec!["an anchor went non-finite".to_string()];
    }
    if got.subpaths.len() != subs.len() {
        return vec![format!(
            "{} subpaths from {}",
            got.subpaths.len(),
            subs.len()
        )];
    }
    let mag = subs
        .iter()
        .flat_map(|s| &s.anchors)
        .map(|a| a.at.x.abs().max(a.at.y.abs()))
        .fold(1.0, f64::max);
    let tol = EPS * mag;
    let whole = selected.is_empty();
    let picked = |s: usize, i: usize| whole || selected.contains(&(s, i));
    // A segment is in scope when both its anchors are picked.
    let in_scope = |s: usize, (i, j): (usize, usize)| picked(s, i) && picked(s, j);
    let added_count: usize = got
        .subpaths
        .iter()
        .zip(subs)
        .map(|(g, s)| g.anchors.len() - s.anchors.len().min(g.anchors.len()))
        .sum();
    if added_count != got.added.len() {
        out.push(format!(
            "{} anchors gained, {} reported added",
            added_count,
            got.added.len()
        ));
    }
    match filter {
        Filter::PuckerBloat { amount } => {
            let centre = subs
                .iter()
                .flat_map(|s| s.anchors.iter().map(|a| a.at))
                .fold(None::<Rect>, |r, p| {
                    Some(r.map_or(Rect::from_points(p, p), |r| r.union_pt(p)))
                })
                .map_or(Point::ZERO, |r| r.center());
            for (s, (was, now)) in subs.iter().zip(&got.subpaths).enumerate() {
                if was.anchors.len() != now.anchors.len()
                    || was
                        .anchors
                        .iter()
                        .zip(&now.anchors)
                        .any(|(a, b)| a.at != b.at)
                {
                    out.push(format!("subpath {s}'s anchors moved or changed count"));
                    continue;
                }
                for (i, j) in segments(was) {
                    let (m0, m1) = (
                        seg(&was.anchors[i], &was.anchors[j]).eval(0.5),
                        seg(&now.anchors[i], &now.anchors[j]).eval(0.5),
                    );
                    let want = match in_scope(s, (i, j)) {
                        true => m0 + (m0 - centre) * amount,
                        false => m0,
                    };
                    if (m1 - want).hypot() > tol {
                        out.push(format!(
                            "segment {s}.{i}'s middle is at ({:.3}, {:.3}), not ({:.3}, {:.3})",
                            m1.x, m1.y, want.x, want.y
                        ));
                    }
                }
            }
            if amount == 0.0 && got.subpaths != subs {
                out.push("a zero amount changed the path".to_string());
            }
        }
        Filter::Roughen { size, .. } | Filter::ZigZag { size, .. } => {
            let reach = match filter {
                Filter::ZigZag { .. } => size / 2.0,
                _ => size,
            };
            for a in got.subpaths.iter().flat_map(|s| &s.anchors) {
                let d = dist(subs, a.at);
                if d > reach + tol + 1e-3 {
                    out.push(format!(
                        "a point at ({:.3}, {:.3}) is {d:.4} from the outline, more than {reach}",
                        a.at.x, a.at.y
                    ));
                    break;
                }
            }
            if let Filter::ZigZag { .. } = filter {
                // Zig-zag keeps the anchors it was given; each added point lies on
                // its segment's normal, half the size out.
                for (s, (was, now)) in subs.iter().zip(&got.subpaths).enumerate() {
                    for a in &was.anchors {
                        if !now.anchors.iter().any(|b| (b.at - a.at).hypot() <= tol) {
                            out.push(format!("subpath {s} lost the anchor at {:?}", a.at));
                            break;
                        }
                    }
                }
                // On straight sides each ridge point is exactly half the size off
                // the side it rides, though another side may come nearer.
                if straight_sided(subs) {
                    let sides: Vec<_> = pen_path(subs).segments().collect();
                    for p in &got.added {
                        let rides = sides.iter().any(|s| {
                            let d = s.nearest(*p, 1e-9).distance_sq.sqrt();
                            (d - size / 2.0).abs() <= tol + 1e-6
                        });
                        if !rides {
                            out.push(format!(
                                "the ridge point at ({:.3}, {:.3}) is not {} off any side",
                                p.x,
                                p.y,
                                size / 2.0
                            ));
                            break;
                        }
                    }
                }
            }
            // Zero size on a straight-sided path with corner handles draws the same.
            if size == 0.0 && !smooth && straight_sided(subs) {
                for p in got.subpaths.iter().flat_map(|s| &s.anchors).map(|a| a.at) {
                    if dist(subs, p) > tol {
                        out.push(format!("a zero filter moved a point to {p:?}"));
                        break;
                    }
                }
                let back = pen_path(&got.subpaths);
                for q in back
                    .segments()
                    .flat_map(|s| (1..8).map(move |k| s.eval(k as f64 / 8.0)))
                {
                    if dist(subs, q) > tol {
                        out.push(format!("a zero filter bent a side through {q:?}"));
                        break;
                    }
                }
            }
            // Outside the selection nothing changes: a segment out of scope keeps the
            // handles between its anchors, and its anchors too, but for a picked one
            // *Roughen* moves.
            if !whole {
                let stays = |s: usize, k: usize, was: &PenAnchor, now: &PenAnchor| {
                    let moves = matches!(filter, Filter::Roughen { .. }) && picked(s, k);
                    match picked(s, k) {
                        true => moves || was.at == now.at,
                        false => was == now,
                    }
                };
                for (s, (was, now)) in subs.iter().zip(&got.subpaths).enumerate() {
                    for (i, j) in segments(was) {
                        if in_scope(s, (i, j)) {
                            continue;
                        }
                        let (a, b) = (&was.anchors[i], &was.anchors[j]);
                        let found = segments(now).into_iter().any(|(x, y)| {
                            let (x, y) = (&now.anchors[x], &now.anchors[y]);
                            x.out == a.out
                                && y.back == b.back
                                && stays(s, i, a, x)
                                && stays(s, j, b, y)
                        });
                        if !found {
                            out.push(format!("segment {s}.{i}, outside the selection, changed"));
                        }
                    }
                }
            }
            // A segment with no length, between two anchors that share a place, draws
            // nothing: a handle on it would loop out and back.
            for (s, sub) in got.subpaths.iter().enumerate() {
                for (i, j) in segments(sub) {
                    let (a, b) = (&sub.anchors[i], &sub.anchors[j]);
                    let given = subs[s]
                        .anchors
                        .iter()
                        .any(|w| w.at == a.at && w.out == a.out);
                    if i != j && a.at == b.at && !given && a.out != Vec2::ZERO {
                        out.push(format!("a loop out of {:?} and back", a.at));
                    }
                }
            }
        }
    }
    out
}

/// Every input through every filter, whole and on a selected run, with smooth and
/// corner handles, keeps the filter's promises.
/// flip: `shape_handles` writing both handles of an anchor it touches → fails at
/// "outside the selection"; giving a segment of no length handles → "a loop out".
#[test]
fn distort_keeps_its_promises() {
    let mut cases = Vec::new();
    for (name, subs) in inputs() {
        // The first subpath's first three anchors: two segments in scope.
        let run: Vec<PointRef> = (0..subs[0].anchors.len().min(3)).map(|i| (0, i)).collect();
        for (fname, filter) in filters() {
            for smooth in [false, true] {
                for (sn, selected) in [("whole", Vec::new()), ("a run", run.clone())] {
                    cases.push((
                        format!("{name}, {fname}, smooth {smooth}, {sn}"),
                        (subs.clone(), filter, smooth, selected),
                    ));
                }
            }
        }
    }
    common::run_all(&cases, |(subs, filter, smooth, selected)| {
        distort_case(subs, *filter, *smooth, selected)
    });
}

/// Roughen draws the same for the same seed, and something else for another.
#[test]
fn roughen_is_the_same_for_the_same_seed() {
    let cases: Vec<(String, Vec<PenSubpath>)> = inputs()
        .into_iter()
        .filter(|(_, s)| s.iter().map(|s| s.anchors.len()).sum::<usize>() > 1)
        .collect();
    common::run_all(&cases, |subs| {
        let rough = |seed| {
            distort(
                subs,
                &[],
                Filter::Roughen {
                    size: 6.0,
                    detail: 0.5,
                    seed,
                },
                true,
            )
        };
        let mut out = Vec::new();
        if rough(9) != rough(9) {
            out.push("one seed drew twice differently".to_string());
        }
        if rough(9) == rough(10) {
            out.push("two seeds drew the same".to_string());
        }
        out
    });
}
