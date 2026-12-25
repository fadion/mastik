//! Point editing (`edit::pen`) over the catalogue's shapes and seeded random pen
//! paths, each edit checked against what it promises rather than a stored answer:
//! reading and writing a path keeps its outline; inserting a point, *Add points*,
//! *Split at point* and removing redundant points leave the outline as it was;
//! removing a segment leaves the rest where it was; removing a point keeps every
//! other anchor as it was; *Convert to corner / smooth* keeps its rules; and *Join*
//! fuses exactly the two ends it names.

use crate::common;
use mastik_core::edit::{
    PenAnchor, PenSubpath, PointRef, insert_point, join_ends, joinable_ends, pen_anchors, pen_path,
    pen_radii, redundant_points, remove_points, remove_segments, segment_cubic, segment_ends,
    segment_is_straight, segment_point, set_smoothness, smooth_points, split_at_points,
    split_segments, splittable,
};
use mastik_core::kurbo::{
    BezPath, ParamCurve, ParamCurveArclen, ParamCurveExtrema, ParamCurveNearest, PathSeg, Point,
    Rect, Shape, Vec2,
};

/// How far an outline may move under an edit that promises to change nothing:
/// floating-point noise, far under anything drawn.
const TOL: f64 = 1e-6;

/// How far a filleted outline may move under such an edit: a fillet is trimmed by
/// an arc-length solve good to 1e-4, and a leg cut in two is measured in two.
const FILLET_TOL: f64 = 1e-3;

/// How far removing redundant points may move the outline: it judges a point
/// redundant within 1e-3, so the outline may move about that much.
const REDUNDANT_TOL: f64 = 1e-2;

/// The parameters each segment is cut at.
const TS: [f64; 3] = [0.3, 0.5, 0.77];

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
    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }
}

/// A random pen run of `n` anchors: corners, smooth points, broken pairs and
/// one-sided handles, as the pen and the node tool leave them.
fn random_run(rng: &mut Lcg, n: usize, closed: bool) -> PenSubpath {
    let anchors = (0..n)
        .map(|_| {
            let at = Point::new(rng.range(0.0, 200.0), rng.range(0.0, 200.0));
            let kind = rng.below(10);
            let radius = if rng.next() < 0.25 {
                rng.range(2.0, 25.0)
            } else {
                0.0
            };
            let mut handle = || Vec2::new(rng.range(-60.0, 60.0), rng.range(-60.0, 60.0));
            let mut a = PenAnchor::corner(at);
            match kind {
                0..=3 => {}
                4..=6 => a = PenAnchor::smooth(at, handle()),
                7 | 8 => (a.out, a.back) = (handle(), handle()),
                _ => a.out = handle(),
            }
            a.radius = radius;
            a
        })
        .collect();
    PenSubpath { anchors, closed }
}

/// The inputs: the catalogue's shapes and open paths read as the pen reads them,
/// two open paths side by side, and seeded random runs.
fn inputs() -> Vec<(String, Vec<PenSubpath>)> {
    let mut v: Vec<(String, Vec<PenSubpath>)> = common::closed_shapes()
        .into_iter()
        .chain(common::open_paths())
        .map(|(name, path)| (name.to_string(), pen_anchors(&path, &[])))
        .collect();
    // Rounded corners, which *Split at point*, *Add points* and removing
    // redundant points each leave whole.
    v.push((
        "rect, three corners rounded".to_string(),
        pen_anchors(
            &Rect::new(0.0, 0.0, 160.0, 100.0).to_path(0.1),
            &[12.0, 0.0, 30.0, 5.0],
        ),
    ));
    // A straight run that doubles back on itself: its turning point draws the
    // spike's tip, so it is no redundant point.
    for (name, d) in [
        ("collinear spike", "M0,0 L100,0 L50,0 L50,50"),
        (
            "square with a spike",
            "M0,0 L100,0 L100,50 L160,50 L100,50 L100,100 L0,100 Z",
        ),
    ] {
        let path = BezPath::from_svg(d).expect("path data");
        v.push((name.to_string(), pen_anchors(&path, &[])));
    }
    let open: Vec<_> = common::open_paths();
    for w in open.windows(2) {
        let mut both = pen_anchors(&w[0].1, &[]);
        let shifted = mastik_core::kurbo::Affine::translate((0.0, 150.0)) * w[1].1.clone();
        both.extend(pen_anchors(&shifted, &[]));
        v.push((format!("{} and {}", w[0].0, w[1].0), both));
    }
    // As the pen reads them: an open run's unused outer handles are zero.
    v.extend(
        random_runs().map(|(name, subs)| (name, pen_anchors(&pen_path(&subs), &pen_radii(&subs)))),
    );
    v
}

/// The seeded random inputs, as made.
fn random_runs() -> impl Iterator<Item = (String, Vec<PenSubpath>)> {
    (0..60u64).map(|seed| {
        let mut rng = Lcg(seed * 7919 + 5);
        let runs = 1 + rng.below(3);
        let subs = (0..runs)
            .map(|_| {
                let n = 2 + rng.below(6);
                let closed = n >= 3 && rng.next() < 0.5;
                random_run(&mut rng, n, closed)
            })
            .collect();
        (format!("random seed {seed}"), subs)
    })
}

/// The furthest a point of `a`'s outline lies from `b`'s, and where.
fn strays(a: &BezPath, b: &BezPath) -> (f64, Point) {
    let segs: Vec<(PathSeg, Rect)> = b
        .segments()
        .map(|s| (s, ParamCurveExtrema::bounding_box(&s)))
        .collect();
    let box_dist = |r: &Rect, p: Point| {
        let dx = (r.x0 - p.x).max(p.x - r.x1).max(0.0);
        let dy = (r.y0 - p.y).max(p.y - r.y1).max(0.0);
        dx.hypot(dy)
    };
    let nearest = |p: Point| {
        let mut best = f64::INFINITY;
        for (s, r) in &segs {
            if box_dist(r, p) < best {
                best = best.min(s.nearest(p, 1e-12).distance_sq.sqrt());
            }
        }
        // A lone `MoveTo` draws a point.
        if segs.is_empty() {
            best = b
                .elements()
                .iter()
                .filter_map(|e| e.end_point())
                .map(|q| (q - p).hypot())
                .fold(f64::INFINITY, f64::min);
        }
        best
    };
    let mut worst = (0.0, Point::ZERO);
    for s in a.segments() {
        for k in 0..=16 {
            let p = s.eval(k as f64 / 16.0);
            let d = nearest(p);
            if d > worst.0 {
                worst = (d, p);
            }
        }
    }
    worst
}

/// What differs between two outlines beyond `tol`, both ways, as a failure.
fn same_outline(what: &str, got: &BezPath, want: &BezPath, tol: f64) -> Option<String> {
    let (d, at) = strays(got, want);
    let (e, at2) = strays(want, got);
    (d > tol || e > tol).then(|| {
        let (d, at) = if d >= e { (d, at) } else { (e, at2) };
        format!(
            "{what}: the outline moves {d:.2e} at ({:.1}, {:.1})",
            at.x, at.y
        )
    })
}

/// The outline `subs` draws, each rounded corner's fillet included.
fn drawn(subs: &[PenSubpath]) -> BezPath {
    mastik_core::geometry::round_corners(&pen_path(subs), &pen_radii(subs))
}

fn count(subs: &[PenSubpath]) -> usize {
    subs.iter().map(|s| s.anchors.len()).sum()
}

/// Every segment of `subs`, by the anchor it leaves.
fn segments(subs: &[PenSubpath]) -> Vec<PointRef> {
    let mut out = Vec::new();
    for (s, sub) in subs.iter().enumerate() {
        for i in 0..sub.anchors.len() {
            if segment_ends(subs, (s, i)).is_some() {
                out.push((s, i));
            }
        }
    }
    out
}

/// Every anchor of `subs`.
fn anchors(subs: &[PenSubpath]) -> Vec<PointRef> {
    let mut out = Vec::new();
    for (s, sub) in subs.iter().enumerate() {
        out.extend((0..sub.anchors.len()).map(|i| (s, i)));
    }
    out
}

fn anchor(subs: &[PenSubpath], (s, i): PointRef) -> PenAnchor {
    subs[s].anchors[i]
}

/// The outline `subs` stands for, built segment by segment from the anchors rather
/// than by the writer under test.
fn by_hand(subs: &[PenSubpath]) -> BezPath {
    let mut path = BezPath::new();
    for s in subs {
        let Some(first) = s.anchors.first() else {
            continue;
        };
        path.move_to(first.at);
        for w in s.anchors.windows(2) {
            path.curve_to(w[0].at + w[0].out, w[1].at + w[1].back, w[1].at);
        }
        if s.closed {
            let last = s.anchors.last().expect("an anchor");
            path.curve_to(last.at + last.out, first.at + first.back, first.at);
            path.close_path();
        }
    }
    path
}

/// The first read of an input loses nothing of the outline it came from: a
/// catalogue path as it is written, a random run as its anchors stand.
///
/// flip: `pen_anchors` dropping the arriving handle of a closing curve that folds
/// onto the first anchor → fails at "the first read" ("circle r50").
#[test]
fn reading_a_path_keeps_its_outline() {
    let mut cases: Vec<(String, BezPath)> = common::closed_shapes()
        .into_iter()
        .chain(common::open_paths())
        .map(|(name, path)| (name.to_string(), path))
        .collect();
    cases.extend(random_runs().map(|(name, subs)| (name, by_hand(&subs))));
    common::run_all(&cases, |source: &BezPath| {
        let read = pen_path(&pen_anchors(source, &[]));
        same_outline("the first read", &read, source, TOL)
            .into_iter()
            .collect()
    });
    // And the writer, which the random inputs pass through first.
    let runs: Vec<(String, Vec<PenSubpath>)> = random_runs().collect();
    common::run_all(&runs, |subs: &Vec<PenSubpath>| {
        same_outline("the first write", &pen_path(subs), &by_hand(subs), TOL)
            .into_iter()
            .collect()
    });
}

/// Reading a written path gives the same anchors back, and the outline holds.
fn round_trip(subs: &[PenSubpath], out: &mut Vec<String>) {
    let path = pen_path(subs);
    let back = pen_anchors(&path, &pen_radii(subs));
    if back != subs {
        out.push("reading the written path gives other anchors".into());
    }
    out.extend(same_outline("read back", &pen_path(&back), &path, TOL));
}

/// Inserting a point on a segment changes nothing drawn, a rounded corner's
/// fillet included; the point lands where the segment was at `t`, a line stays
/// lines, and removing redundant points takes it out again.
///
/// flip: `geometry::leg` ending at the first anchor → fails at the drawn outline
/// ("rect, three corners rounded").
fn insert(subs: &[PenSubpath], out: &mut Vec<String>) {
    let before = drawn(subs);
    let nothing_redundant = redundant_points(subs).1.is_empty();
    for at in segments(subs) {
        for t in TS {
            let what = format!("insert at {at:?} t={t}");
            let mut e = subs.to_vec();
            let want = segment_point(subs, at, t).expect("a segment");
            if insert_point(&mut e, at, t) != Some((at.0, at.1 + 1)) {
                out.push(format!("{what}: a different anchor answered"));
                continue;
            }
            let new = (at.0, at.1 + 1);
            if (anchor(&e, new).at - want).hypot() > TOL {
                out.push(format!("{what}: the point is off the segment"));
            }
            if count(&e) != count(subs) + 1 {
                out.push(format!(
                    "{what}: {} anchors from {}",
                    count(&e),
                    count(subs)
                ));
            }
            if segment_is_straight(subs, at)
                && !(segment_is_straight(&e, at) && segment_is_straight(&e, new))
            {
                out.push(format!("{what}: a line split into curves"));
            }
            out.extend(same_outline(&what, &pen_path(&e), &pen_path(subs), TOL));
            out.extend(same_outline(&what, &drawn(&e), &before, FILLET_TOL));
            // Removing redundant points keeps a rounded corner's neighbours.
            let (a, b) = segment_ends(subs, at).expect("a segment");
            let rounded = anchor(subs, a).radius != 0.0 || anchor(subs, b).radius != 0.0;
            if nothing_redundant && !rounded {
                let (cleaned, gone) = redundant_points(&e);
                if count(&cleaned) != count(subs) {
                    out.push(format!(
                        "{what}: removing redundant points leaves {} anchors of {}",
                        count(&cleaned),
                        count(subs)
                    ));
                } else if !gone.iter().any(|p| (*p - want).hypot() < TOL) {
                    out.push(format!("{what}: another point went than the one inserted"));
                }
            }
        }
    }
}

/// *Add points* cuts every segment into equal pieces without changing what draws.
fn add_points(subs: &[PenSubpath], out: &mut Vec<String>) {
    let before = drawn(subs);
    let lines = |p: &BezPath| {
        p.segments()
            .filter(|s| matches!(s, PathSeg::Line(_)))
            .count()
    };
    for pieces in [2, 3] {
        let what = format!("add points ×{pieces}");
        let e = split_segments(subs, pieces);
        out.extend(same_outline(&what, &drawn(&e), &before, FILLET_TOL));
        let (mut want_anchors, mut want_lines) = (count(subs), 0);
        for at in segments(subs) {
            let len = segment_cubic(subs, at).expect("a segment").arclen(1e-6);
            let cut = if len > f64::EPSILON { pieces } else { 1 };
            want_anchors += cut - 1;
            if segment_is_straight(subs, at) {
                want_lines += cut;
            }
        }
        if count(&e) != want_anchors {
            out.push(format!(
                "{what}: {} anchors, wanted {want_anchors}",
                count(&e)
            ));
        }
        if lines(&pen_path(&e)) != want_lines {
            out.push(format!(
                "{what}: {} lines, wanted {want_lines}",
                lines(&pen_path(&e))
            ));
        }
    }
}

/// Removing redundant points keeps the outline, keeps only anchors that were
/// there, and leaves nothing for a second pass.
fn redundant(subs: &[PenSubpath], out: &mut Vec<String>) {
    let before = drawn(subs);
    let (e, gone) = redundant_points(subs);
    out.extend(same_outline(
        "redundant points",
        &drawn(&e),
        &before,
        REDUNDANT_TOL,
    ));
    if count(&e) + gone.len() != count(subs) {
        out.push("redundant points: the anchors gone and kept do not add up".into());
    }
    let was: Vec<Point> = subs
        .iter()
        .flat_map(|s| s.anchors.iter().map(|a| a.at))
        .collect();
    if e.iter()
        .flat_map(|s| &s.anchors)
        .any(|a| !was.iter().any(|w| (*w - a.at).hypot() < TOL))
    {
        out.push("redundant points: an anchor moved".into());
    }
    let again = redundant_points(&e).1;
    if !again.is_empty() {
        out.push(format!(
            "redundant points: a second pass removes {}",
            again.len()
        ));
    }
}

/// *Split at point* opens the run there without changing what draws, leaves its
/// two ends on the anchor with no handle facing the gap, and *Join* on those two
/// ends gives the outline back.
fn split_and_join(subs: &[PenSubpath], out: &mut Vec<String>) {
    let before = drawn(subs);
    for at in anchors(subs) {
        if !splittable(subs, at) {
            continue;
        }
        let what = format!("split at {at:?}");
        let (e, pairs) = split_at_points(subs, &[at]);
        out.extend(same_outline(&what, &drawn(&e), &before, TOL));
        let closed = subs[at.0].closed;
        let want_subs = subs.len() + usize::from(!closed);
        if e.len() != want_subs || count(&e) != count(subs) + 1 {
            out.push(format!(
                "{what}: {} runs of {} anchors, from {} of {}",
                e.len(),
                count(&e),
                subs.len(),
                count(subs)
            ));
            continue;
        }
        if e.iter().filter(|s| s.closed).count()
            != subs.iter().filter(|s| s.closed).count() - usize::from(closed)
        {
            out.push(format!("{what}: a run's closure changed"));
        }
        let [(finishing, starting)] = pairs[..] else {
            out.push(format!("{what}: {} pairs of ends", pairs.len()));
            continue;
        };
        let (f, s) = (anchor(&e, finishing), anchor(&e, starting));
        if (f.at - s.at).hypot() > TOL || (f.at - anchor(subs, at).at).hypot() > TOL {
            out.push(format!("{what}: the two ends are not on the anchor"));
        }
        if f.out != Vec2::ZERO || s.back != Vec2::ZERO {
            out.push(format!("{what}: a handle faces the gap"));
        }
        let Some((a, b)) = joinable_ends(&e, &[finishing, starting]) else {
            out.push(format!("{what}: the two ends cannot be joined"));
            continue;
        };
        let Some((joined, _)) = join_ends(&e, a, b) else {
            out.push(format!("{what}: join refused"));
            continue;
        };
        out.extend(same_outline(
            &format!("{what}, joined"),
            &drawn(&joined),
            &before,
            TOL,
        ));
        if joined.len() != subs.len() || count(&joined) != count(subs) + 1 {
            out.push(format!("{what}, joined: {} runs", joined.len()));
        }
    }
}

/// *Join* on two ends of different runs splices them into one run carrying
/// every anchor, its new segment running from the one end to the other; on both
/// ends of one run it closes the run and changes no anchor.
fn join(subs: &[PenSubpath], out: &mut Vec<String>) {
    let before = pen_path(subs);
    let ends: Vec<PointRef> = subs
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.closed && s.anchors.len() >= 2)
        .flat_map(|(i, s)| [(i, 0), (i, s.anchors.len() - 1)])
        .collect();
    for &a in &ends {
        for &b in &ends {
            if a == b {
                continue;
            }
            let what = format!("join {a:?} {b:?}");
            let gate = joinable_ends(subs, &[a, b]);
            let short = a.0 == b.0 && subs[a.0].anchors.len() < 3;
            if gate.is_some() == short {
                out.push(format!("{what}: the gate answers {gate:?}"));
                continue;
            }
            let Some((a, b)) = gate else { continue };
            let Some((e, seam)) = join_ends(subs, a, b) else {
                out.push(format!("{what}: join refused"));
                continue;
            };
            if count(&e) != count(subs) {
                out.push(format!(
                    "{what}: {} anchors from {}",
                    count(&e),
                    count(subs)
                ));
            }
            if a.0 == b.0 {
                let mut want = subs.to_vec();
                want[a.0].closed = true;
                if e != want {
                    out.push(format!("{what}: closing changed an anchor"));
                }
                continue;
            }
            if e.len() + 1 != subs.len() {
                out.push(format!("{what}: {} runs from {}", e.len(), subs.len()));
                continue;
            }
            let (from, to) = (anchor(subs, a).at, anchor(subs, b).at);
            match segment_ends(&e, seam) {
                Some((x, y))
                    if (anchor(&e, x).at - from).hypot() < TOL
                        && (anchor(&e, y).at - to).hypot() < TOL => {}
                _ => out.push(format!(
                    "{what}: the new segment is not between the two ends"
                )),
            }
            // Everything drawn before still draws.
            let (d, p) = strays(&before, &pen_path(&e));
            if d > TOL {
                out.push(format!(
                    "{what}: the outline moves {d:.2e} at ({:.1}, {:.1})",
                    p.x, p.y
                ));
            }
        }
    }
    // An end of a closed run and a middle anchor are no ends.
    for (s, sub) in subs.iter().enumerate() {
        let n = sub.anchors.len();
        if sub.closed && n >= 2 && joinable_ends(subs, &[(s, 0), (s, n - 1)]).is_some() {
            out.push(format!("join: run {s} is closed and still offers ends"));
        }
        if !sub.closed && n >= 3 && joinable_ends(subs, &[(s, 0), (s, 1)]).is_some() {
            out.push(format!("join: run {s} offers a middle anchor as an end"));
        }
    }
}

/// Removing a segment keeps the rest of the outline and every anchor, opens the
/// run there, and the segment no longer draws.
fn remove_segment(subs: &[PenSubpath], out: &mut Vec<String>) {
    let before = pen_path(subs);
    for at in segments(subs) {
        let what = format!("remove segment {at:?}");
        let e = remove_segments(subs, &[at]);
        let sub = &subs[at.0];
        let n = sub.anchors.len();
        let kept = |k: usize| if k >= 2 { k } else { 0 };
        let want = count(subs) - n
            + match sub.closed {
                true => n,
                false => kept(at.1 + 1) + kept(n - at.1 - 1),
            };
        if count(&e) != want {
            out.push(format!("{what}: {} anchors, wanted {want}", count(&e)));
        }
        if e.iter().filter(|s| s.closed).count()
            != subs.iter().filter(|s| s.closed).count() - usize::from(sub.closed)
        {
            out.push(format!("{what}: a run's closure is wrong"));
        }
        let (d, p) = strays(&pen_path(&e), &before);
        if d > TOL {
            out.push(format!(
                "{what}: what is left moves {d:.2e} at ({:.1}, {:.1})",
                p.x, p.y
            ));
        }
        // The segment's middle is gone, unless the rest passes there too.
        let mid = segment_point(subs, at, 0.5).expect("a segment");
        let elsewhere = segments(subs).into_iter().filter(|s| *s != at).any(|s| {
            segment_cubic(subs, s).is_some_and(|c| c.nearest(mid, 1e-12).distance_sq < 1.0)
        });
        let left = pen_path(&e)
            .segments()
            .map(|s| s.nearest(mid, 1e-12).distance_sq.sqrt())
            .fold(f64::INFINITY, f64::min);
        if !elsewhere && left < 0.5 {
            out.push(format!("{what}: the segment still draws"));
        }
    }
}

/// Removing a point keeps every other anchor exactly, in order, and the run's
/// closure; a run left with one anchor goes.
fn remove_point(subs: &[PenSubpath], out: &mut Vec<String>) {
    for at in anchors(subs) {
        let what = format!("remove point {at:?}");
        let e = remove_points(subs, &[at]);
        let mut want = subs.to_vec();
        want[at.0].anchors.remove(at.1);
        if want[at.0].anchors.len() < 2 {
            want.remove(at.0);
        }
        if e != want {
            out.push(format!(
                "{what}: the anchors left are not the others as they were"
            ));
        }
    }
}

/// *Convert to corner* zeroes one anchor's handles and nothing else; *Convert to
/// smooth* mirrors the longer handle, or invents one along the chord no longer
/// than a third of the shorter leg, gives an open end one handle, and is
/// idempotent; *Smooth selected* all the way is *Convert to smooth* from a corner.
fn convert(subs: &[PenSubpath], out: &mut Vec<String>) {
    let others_same = |e: &[PenSubpath], at: PointRef| {
        anchors(subs)
            .into_iter()
            .filter(|p| *p != at)
            .all(|p| anchor(e, p) == anchor(subs, p))
    };
    for at in anchors(subs) {
        let was = anchor(subs, at);
        let sub = &subs[at.0];
        let n = sub.anchors.len();
        let prev = (at.1 > 0 || sub.closed).then(|| sub.anchors[(at.1 + n - 1) % n].at);
        let next = (at.1 + 1 < n || sub.closed).then(|| sub.anchors[(at.1 + 1) % n].at);

        let mut corner = subs.to_vec();
        set_smoothness(&mut corner, &[at], false);
        let c = anchor(&corner, at);
        if !c.is_corner() || c.at != was.at || !others_same(&corner, at) {
            out.push(format!("corner {at:?}: more changed than its handles"));
        }

        let what = format!("smooth {at:?}");
        let mut smooth = subs.to_vec();
        set_smoothness(&mut smooth, &[at], true);
        let s = anchor(&smooth, at);
        if s.at != was.at || !others_same(&smooth, at) {
            out.push(format!("{what}: more changed than its handles"));
        }
        let mut again = smooth.clone();
        set_smoothness(&mut again, &[at], true);
        if again != smooth {
            out.push(format!("{what}: a second time changes it"));
        }
        let near = |u: Vec2, v: Vec2| (u - v).hypot() <= 1e-9 * (1.0 + u.hypot());
        match (prev, next) {
            (Some(p), Some(q)) => {
                let chord = q - p;
                // A twin of a neighbour has a leg of zero, so a third of it is
                // no handle.
                let shorter = (p - was.at).hypot().min((q - was.at).hypot());
                if was.is_corner() && (chord.hypot() <= 1e-9 || shorter <= 1e-9) {
                    continue;
                }
                if !s.is_smooth() || s.is_corner() {
                    out.push(format!("{what}: not smooth"));
                } else if !was.is_corner() {
                    let long = if was.out.hypot() >= was.back.hypot() {
                        was.out
                    } else {
                        -was.back
                    };
                    if !near(s.out, long) {
                        out.push(format!("{what}: the longer handle was not kept"));
                    }
                } else {
                    if s.out.hypot() > shorter / 3.0 + 1e-9
                        || s.out.cross(chord).abs() > 1e-6 * s.out.hypot() * chord.hypot()
                        || s.out.dot(chord) <= 0.0
                    {
                        out.push(format!(
                            "{what}: the invented handle is not a third along the chord"
                        ));
                    }
                }
            }
            (None, Some(_)) if s.back != Vec2::ZERO => {
                out.push(format!("{what}: an open start grew an arriving handle"));
            }
            (Some(_), None) if s.out != Vec2::ZERO => {
                out.push(format!("{what}: an open end grew a leaving handle"));
            }
            _ => {}
        }

        let mut full = corner.clone();
        smooth_points(&mut full, &[at], 1.0);
        let mut from_corner = corner.clone();
        set_smoothness(&mut from_corner, &[at], true);
        if full != from_corner {
            out.push(format!(
                "smooth selected {at:?}: all the way is not Convert to smooth"
            ));
        }
        let mut none = subs.to_vec();
        smooth_points(&mut none, &[at], 0.0);
        if none != subs {
            out.push(format!(
                "smooth selected {at:?}: none of the way changes it"
            ));
        }
    }
}

/// Everything point editing promises and `subs` breaks.
fn pen_case(subs: &[PenSubpath]) -> Vec<String> {
    let mut out = Vec::new();
    round_trip(subs, &mut out);
    insert(subs, &mut out);
    add_points(subs, &mut out);
    redundant(subs, &mut out);
    split_and_join(subs, &mut out);
    join(subs, &mut out);
    remove_segment(subs, &mut out);
    remove_point(subs, &mut out);
    convert(subs, &mut out);
    out
}

/// Every input keeps point editing's promises.
#[test]
fn point_editing_keeps_its_promises() {
    common::run_all(&inputs(), |subs: &Vec<PenSubpath>| pen_case(subs));
}
