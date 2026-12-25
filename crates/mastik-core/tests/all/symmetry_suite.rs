//! A symmetric path under point editing (`symmetry::symmetric_edit`,
//! `symmetry::insert_images`, `symmetry::with_images`), over paths drawn with a
//! mirror (`edit::mirror::mirrored`) or about a centre (`edit::mirror::Radial`),
//! the catalogue's symmetric shapes, and seeded random runs. Each path takes a
//! seeded sequence of point edits, as the node tool makes them: move a point,
//! pull a handle, convert, round, bend a segment, add a point, delete one. After every
//! edit the path must still have the symmetry it was drawn with (`symmetry::kept`
//! keeps it), and whatever `kept` reports must be true of the outline, checked by
//! mapping the outline itself across each axis or about the centre.

use crate::common;
use mastik_core::edit::mirror::{Radial, mirrored};
use mastik_core::edit::{
    PenAnchor, PenSubpath, PointRef, Side, bend_segment, insert_point, move_points, pen_anchors,
    pen_path, pen_radii, pull_handle, remove_points, segment_ends, set_smoothness,
};
use mastik_core::geometry::round_corners;
use mastik_core::kurbo::{
    Affine, BezPath, ParamCurve, ParamCurveExtrema, ParamCurveNearest, PathSeg, Point, Rect, Vec2,
};
use mastik_core::symmetry::{
    PathMirror, insert_images, kept, origin, radial_centre, reflection, symmetric_edit, turn_about,
    with_images,
};

/// The edits each path takes.
const STEPS: usize = 30;

/// How far a rounded outline may lie from its image over the bare one.
const FILLET_TOL: f64 = 1e-3;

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
    fn vec(&mut self, r: f64) -> Vec2 {
        Vec2::new(self.range(-r, r), self.range(-r, r))
    }
}

/// One input: the path, the symmetry it was drawn with, and the seed of its edits.
struct Case {
    subs: Vec<PenSubpath>,
    mirror: PathMirror,
    seed: u64,
}

/// A random run of `n` anchors in the box `area`: corners, half of them rounded,
/// smooth points and broken pairs.
fn random_run(rng: &mut Lcg, n: usize, area: Rect, closed: bool) -> PenSubpath {
    let anchors = (0..n)
        .map(|_| {
            let at = Point::new(rng.range(area.x0, area.x1), rng.range(area.y0, area.y1));
            let kind = rng.below(3);
            let (out, back) = (rng.vec(40.0), rng.vec(40.0));
            match kind {
                0 => PenAnchor {
                    radius: if rng.next() < 0.5 {
                        rng.range(2.0, 25.0)
                    } else {
                        0.0
                    },
                    ..PenAnchor::corner(at)
                },
                1 => PenAnchor::smooth(at, out),
                _ => PenAnchor {
                    out,
                    back,
                    ..PenAnchor::corner(at)
                },
            }
        })
        .collect();
    PenSubpath { anchors, closed }
}

/// As the model holds it: written and read back, so the outer handles of an
/// open run are zero.
fn canonical(subs: &[PenSubpath]) -> Vec<PenSubpath> {
    pen_anchors(&pen_path(subs), &pen_radii(subs))
}

fn inputs() -> Vec<(String, Case)> {
    let mut v = Vec::new();
    let case = |subs: Vec<PenSubpath>, mirror: PathMirror, seed: u64| Case {
        subs: canonical(&subs),
        mirror,
        seed,
    };
    let vertical = PathMirror {
        vertical: true,
        ..PathMirror::NONE
    };
    let horizontal = PathMirror {
        horizontal: true,
        ..PathMirror::NONE
    };
    let both = PathMirror {
        vertical: true,
        horizontal: true,
        ..PathMirror::NONE
    };
    // The catalogue's shapes symmetric about their box's centre lines.
    let shapes: std::collections::HashMap<_, _> = common::closed_shapes().into_iter().collect();
    for (name, mirror) in [
        ("circle r50", both),
        ("square", both),
        ("thin rect", both),
        ("rounded rect", both),
        ("pen square", both),
        ("plus", both),
        ("donut", both),
        ("pentagon", vertical),
        ("star", vertical),
        ("pentagon", PathMirror::around(5, true)),
        ("star", PathMirror::around(5, true)),
        ("square", PathMirror::around(4, true)),
    ] {
        let subs = pen_anchors(&shapes[name], &[]);
        for seed in 0..40 {
            v.push((
                format!("{name} {mirror:?} seed {seed}"),
                case(subs.clone(), mirror, seed),
            ));
        }
    }
    let at = Point::new(100.0, 100.0);
    for seed in 0..400u64 {
        let mut rng = Lcg(seed * 7919 + 11);
        let n = 2 + rng.below(4);
        // A run drawn on the left of the vertical axis, above the horizontal one.
        let mut run = random_run(&mut rng, n, Rect::new(0.0, 0.0, 95.0, 95.0), false);
        // Ends dropped on the axes so the images join into one run.
        let (start_on, end_on) = (rng.next() < 0.5, rng.next() < 0.6);
        let last = run.anchors.len() - 1;
        if start_on {
            run.anchors[0].at.x = at.x;
        }
        if end_on {
            run.anchors[last].at.x = at.x;
        }
        v.push((
            format!("mirrored seed {seed}"),
            case(mirrored(run.clone(), true, false, at, 1e-3), vertical, seed),
        ));
        let mut quarter = run.clone();
        if start_on {
            quarter.anchors[0].at.y = rng.range(0.0, 95.0);
        }
        if end_on {
            quarter.anchors[last].at = Point::new(rng.range(0.0, 95.0), at.y);
        }
        v.push((
            format!("both axes seed {seed}"),
            case(mirrored(quarter, true, true, at, 1e-3), both, seed),
        ));
        // A quarter from where the axes cross to a point on one of them, or off both.
        let mut petal = run.clone();
        petal.anchors[0].at = at;
        if end_on {
            petal.anchors[last].at = Point::new(rng.range(0.0, 95.0), at.y);
        }
        v.push((
            format!("both axes from the centre seed {seed}"),
            case(mirrored(petal, true, true, at, 1e-3), both, seed),
        ));
        let mut flat = run.clone();
        if end_on {
            flat.anchors[last].at = Point::new(rng.range(0.0, 95.0), at.y);
        }
        v.push((
            format!("horizontal seed {seed}"),
            case(mirrored(flat, false, true, at, 1e-3), horizontal, seed),
        ));
        let n = 3 + rng.below(3);
        let closed = random_run(&mut rng, n, Rect::new(0.0, 0.0, 90.0, 190.0), true);
        v.push((
            format!("closed and its image seed {seed}"),
            case(mirrored(closed, true, false, at, 1e-3), vertical, seed),
        ));
        // Copies about a centre, each a run from the centre or from anywhere.
        let copies = 3 + rng.below(6) as u8;
        let reflect = rng.next() < 0.5;
        let radial = Radial {
            at,
            copies,
            reflect,
            phase: -std::f64::consts::FRAC_PI_2,
        };
        let n = 2 + rng.below(3);
        let mut petal = random_run(&mut rng, n, Rect::new(60.0, 0.0, 140.0, 80.0), false);
        if rng.next() < 0.5 {
            petal.anchors[0].at = at;
        }
        v.push((
            format!("radial seed {seed}"),
            case(
                radial.turned(petal, 1e-3),
                PathMirror::around(copies, reflect),
                seed,
            ),
        ));
    }
    v
}

/// The furthest a point of `a`'s outline lies from `b`'s.
fn strays(a: &BezPath, b: &BezPath) -> f64 {
    let segs: Vec<(PathSeg, Rect)> = b
        .segments()
        .map(|s| (s, ParamCurveExtrema::bounding_box(&s)))
        .collect();
    let box_dist = |r: &Rect, p: Point| {
        let dx = (r.x0 - p.x).max(p.x - r.x1).max(0.0);
        let dy = (r.y0 - p.y).max(p.y - r.y1).max(0.0);
        dx.hypot(dy)
    };
    let mut worst: f64 = 0.0;
    for s in a.segments() {
        for k in 0..=12 {
            let p = s.eval(k as f64 / 12.0);
            let mut best = f64::INFINITY;
            for (t, r) in &segs {
                if box_dist(r, p) < best {
                    best = best.min(t.nearest(p, 1e-12).distance_sq.sqrt());
                }
            }
            worst = worst.max(best);
        }
    }
    worst
}

/// What `kept` says `subs` has that its outline does not: each axis mirrored
/// through the centre of the control box, each copy turned about the anchors'
/// mean.
fn untrue(subs: &[PenSubpath], m: PathMirror) -> Option<String> {
    let path = pen_path(subs);
    let b = path.control_box();
    let tol = 1e-5 * (1.0 + b.width().max(b.height()));
    let c = b.center();
    // As drawn, its corners rounded: a fillet is trimmed by an arc-length solve good
    // to 1e-4, so an outline with one is held less close.
    let radii = pen_radii(subs);
    let tol = match radii.iter().any(|r| *r > 0.0) {
        true => tol + FILLET_TOL,
        false => tol,
    };
    let drawn = round_corners(&path, &radii);
    let off = |map: Affine| {
        let image = map * drawn.clone();
        strays(&drawn, &image).max(strays(&image, &drawn))
    };
    let mut maps = Vec::new();
    if m.vertical {
        maps.push(("the vertical axis", reflection(true, c.x)));
    }
    if m.horizontal {
        maps.push(("the horizontal axis", reflection(false, c.y)));
    }
    if m.is_radial() {
        let step = std::f64::consts::TAU / f64::from(m.copies);
        maps.push(("a turn", turn_about(radial_centre(&path), step)));
    }
    maps.into_iter().find_map(|(what, map)| {
        let d = off(map);
        (d > tol).then(|| format!("{what} is claimed, but the outline is {d:.2e} off it"))
    })
}

/// One random point edit of `subs`, as the node tool makes it on a path
/// symmetric by `mirror`, and its name; `None` when the path is too small for it.
fn edit(
    rng: &mut Lcg,
    subs: &[PenSubpath],
    mirror: PathMirror,
) -> Option<(String, Vec<PenSubpath>)> {
    let points: Vec<PointRef> = subs
        .iter()
        .enumerate()
        .flat_map(|(s, sub)| (0..sub.anchors.len()).map(move |i| (s, i)))
        .collect();
    let segs: Vec<PointRef> = points
        .iter()
        .copied()
        .filter(|p| segment_ends(subs, *p).is_some())
        .collect();
    if points.is_empty() {
        return None;
    }
    let path = pen_path(subs);
    let radii = pen_radii(subs);
    let o = origin(&path, mirror);
    let p = points[rng.below(points.len())];
    let mut e = subs.to_vec();
    let what = match rng.below(8) {
        7 => {
            let r = rng.range(0.0, 30.0);
            e[p.0].anchors[p.1].radius = r;
            format!("round {p:?} by {r:.1}")
        }
        0 | 1 => {
            let d = rng.vec(30.0);
            move_points(&mut e, &[p], d);
            format!("move {p:?} by ({:.1}, {:.1})", d.x, d.y)
        }
        2 => {
            let side = if rng.next() < 0.5 {
                Side::Out
            } else {
                Side::Back
            };
            let a = e[p.0].anchors[p.1].at;
            let to = a + rng.vec(40.0);
            let broken = rng.next() < 0.4;
            pull_handle(&mut e, p, side, to, broken, 0.0, 0.0);
            format!(
                "pull {p:?} {side:?} to ({:.1}, {:.1}), broken {broken}",
                to.x, to.y
            )
        }
        3 => {
            let smooth = rng.next() < 0.6;
            set_smoothness(&mut e, &[p], smooth);
            format!("make {p:?} {}", if smooth { "smooth" } else { "a corner" })
        }
        4 => {
            let seg = *segs.get(rng.below(segs.len().max(1)))?;
            let t = rng.range(0.15, 0.85);
            let d = rng.vec(25.0);
            bend_segment(&mut e, seg, t, d);
            format!("bend {seg:?} at {t:.2} by ({:.1}, {:.1})", d.x, d.y)
        }
        5 => {
            let seg = *segs.get(rng.below(segs.len().max(1)))?;
            let t = rng.range(0.1, 0.9);
            for (s, u) in insert_images(&path, &radii, mirror, o, seg, t) {
                insert_point(&mut e, s, u);
            }
            format!("add a point on {seg:?} at {t:.2}")
        }
        _ => {
            if points.len() <= 8 {
                return None;
            }
            let gone = with_images(&path, &radii, mirror, o, &[p]);
            e = remove_points(&e, &gone);
            format!("delete {p:?} with {gone:?}")
        }
    };
    // An edit that changes every anchor is left alone by design, the axis kept
    // only if it happens to hold: a bend on a run of two anchors is one.
    let flat = |s: &[PenSubpath]| s.iter().flat_map(|s| s.anchors.clone()).collect::<Vec<_>>();
    let (was, now) = (flat(subs), flat(&e));
    if was.len() == now.len() && was.iter().zip(&now).all(|(a, b)| a != b) {
        return None;
    }
    symmetric_edit(subs, &mut e, mirror, o);
    Some((what, e))
}

/// The symmetry `case` was drawn with holds through its edits, and `kept`
/// reports only what is true.
fn symmetry_case(case: &Case) -> Vec<String> {
    let mut subs = case.subs.clone();
    if subs.is_empty() {
        return vec!["drawn, it has no anchors".into()];
    }
    let start = kept(&pen_path(&subs), &pen_radii(&subs), case.mirror);
    if start != case.mirror {
        return vec![format!("drawn, it keeps only {start:?}")];
    }
    let mut rng = Lcg(case.seed * 104_729 + 17);
    let mut done = Vec::new();
    for _ in 0..STEPS {
        let Some((what, e)) = edit(&mut rng, &subs, case.mirror) else {
            continue;
        };
        done.push(what);
        // Deleting every run's last segment deletes the layer.
        if e.is_empty() {
            break;
        }
        let now = kept(&pen_path(&e), &pen_radii(&e), case.mirror);
        if let Some(lie) = untrue(&e, now) {
            return vec![format!("after {}: {lie}", done.join(", "))];
        }
        if now != case.mirror {
            return vec![format!("after {}: it keeps only {now:?}", done.join(", "))];
        }
        subs = e;
    }
    Vec::new()
}

/// Every symmetric path stays so through a sequence of point edits.
/// flip: `image_of` dropping the radius → fails at "it keeps only"; `partners_by`
/// without `crosses` in its tie → "both axes from the centre".
#[test]
fn symmetric_paths_stay_symmetric_under_editing() {
    common::run_all(&inputs(), symmetry_case);
}
