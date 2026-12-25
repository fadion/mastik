//! *Warp* (`warp::Warp`) over the catalogue's shapes and open paths, through every
//! preset bent both ways along both axes and through free four-corner envelopes:
//! square, moved, sheared, in perspective and seeded random ones. Each result is
//! checked against what the envelope promises rather than a stored answer: a square
//! envelope or a zero bend moves nothing, a free envelope's corners land on the box's
//! corners, a perspective map keeps lines straight, the warped outline stays within
//! `TOLERANCE` of the true image, a preset's handle reads back as its bend, and
//! nothing goes non-finite, far from the origin or on a box with no height.

use crate::common;
use mastik_core::kurbo::{
    BezPath, ParamCurve, ParamCurveNearest, PathEl, PathSeg, Point, Rect, Shape, Vec2,
};
use mastik_core::warp::{Envelope, Preset, TOLERANCE, Warp, corners, max_bend};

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

/// The paths, each placed near the origin and far from it.
fn paths() -> Vec<(String, BezPath)> {
    let mut v = Vec::new();
    for (name, p) in common::closed_shapes()
        .into_iter()
        .chain(common::open_paths())
    {
        v.push((name.to_string(), p.clone()));
        if matches!(name, "circle r50" | "star" | "blob" | "s-curve") {
            let mut far = p;
            far.apply_affine(mastik_core::kurbo::Affine::translate((1e6, -2e6)));
            v.push((format!("{name}, far out"), far));
        }
    }
    v
}

/// The envelopes over `b`: square, every preset at a few bends up to the most it
/// takes, and free corners moved, sheared, in perspective and at random.
fn envelopes(b: Rect, rng: &mut Lcg) -> Vec<(String, Envelope)> {
    let mut v = vec![("square".to_string(), Envelope::Free(corners(b)))];
    for preset in Preset::ALL {
        for vertical in [false, true] {
            let most = max_bend(b, preset, vertical);
            for bend in [0.0, 0.35 * most, -0.6 * most, most, -most] {
                v.push((
                    format!(
                        "{preset:?} {}at {bend:.3}",
                        if vertical { "upright " } else { "" }
                    ),
                    Envelope::Preset {
                        preset,
                        bend,
                        vertical,
                    },
                ));
            }
        }
    }
    let [a, c1, c2, d] = corners(b);
    let (w, h) = (b.width(), b.height());
    let moved = Vec2::new(0.3 * w, -0.2 * h);
    v.push((
        "moved".to_string(),
        Envelope::Free([a + moved, c1 + moved, c2 + moved, d + moved]),
    ));
    let shear = Vec2::new(0.4 * h, 0.0);
    v.push((
        "sheared".to_string(),
        Envelope::Free([a + shear, c1 + shear, c2, d]),
    ));
    v.push((
        "perspective".to_string(),
        Envelope::Free([
            a + Vec2::new(0.3 * w, 0.0),
            c1 - Vec2::new(0.3 * w, 0.0),
            c2 + Vec2::new(0.2 * w, 0.1 * h),
            d - Vec2::new(0.2 * w, -0.1 * h),
        ]),
    ));
    // A box with no area has no unfolded corners to draw.
    let mut k = 0;
    for _ in 0..100 {
        if k == 3 {
            break;
        }
        let mut jitter = || Vec2::new(rng.range(-0.25, 0.25) * w, rng.range(-0.25, 0.25) * h);
        let q = [a + jitter(), c1 + jitter(), c2 + jitter(), d + jitter()];
        let w = Warp {
            bounds: b,
            envelope: Envelope::Free(q),
        };
        if !w.folds() {
            v.push((format!("seeded corners {k}"), Envelope::Free(q)));
            k += 1;
        }
    }
    v
}

/// The control box of a segment, for pruning a nearest-point search.
fn hull(s: &PathSeg) -> Rect {
    let c = s.to_cubic();
    Rect::from_points(c.p0, c.p3).union_pt(c.p1).union_pt(c.p2)
}

fn box_dist(b: &Rect, p: Point) -> f64 {
    let dx = (b.x0 - p.x).max(p.x - b.x1).max(0.0);
    let dy = (b.y0 - p.y).max(p.y - b.y1).max(0.0);
    dx.hypot(dy)
}

/// A path's segments bucketed on a grid of cells `reach` wide, so a nearest-point
/// search within `reach` reads only the cells about the point: a refit can run to
/// thousands of segments.
struct Near {
    segs: Vec<(PathSeg, Rect)>,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    /// Segments whose box spans too many cells to bucket, read every time.
    wide: Vec<usize>,
    cell: f64,
}

impl Near {
    fn new(path: &BezPath, reach: f64) -> Self {
        let segs: Vec<(PathSeg, Rect)> = path.segments().map(|s| (s, hull(&s))).collect();
        let cell = reach;
        let (mut cells, mut wide) = (std::collections::HashMap::new(), Vec::new());
        for (k, (_, b)) in segs.iter().enumerate() {
            let at = |v: f64| (v / cell).floor() as i64;
            let (x0, x1, y0, y1) = (
                at(b.x0 - reach),
                at(b.x1 + reach),
                at(b.y0 - reach),
                at(b.y1 + reach),
            );
            if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > 4096 {
                wide.push(k);
                continue;
            }
            for i in x0..=x1 {
                for j in y0..=y1 {
                    cells.entry((i, j)).or_insert_with(Vec::new).push(k);
                }
            }
        }
        Self {
            segs,
            cells,
            wide,
            cell,
        }
    }

    /// How far `p` is from the path, or `reach` if it is no nearer than that.
    fn dist_within(&self, p: Point, reach: f64) -> f64 {
        let key = (
            (p.x / self.cell).floor() as i64,
            (p.y / self.cell).floor() as i64,
        );
        self.cells
            .get(&key)
            .into_iter()
            .flatten()
            .chain(&self.wide)
            .map(|k| &self.segs[*k])
            .filter(|(_, b)| box_dist(b, p) < reach)
            .map(|(s, _)| s.nearest(p, 1e-9).distance_sq.sqrt())
            .fold(reach, f64::min)
    }
}

/// Everything wrong with `w` carrying `path`.
fn warp_case(path: &BezPath, w: &Warp) -> Vec<String> {
    let mut out = Vec::new();
    let b = w.bounds;
    let mag = b.x0.abs().max(b.x1.abs()).max(b.y0.abs()).max(b.y1.abs());
    // Points this far out round to coarser than the tolerance, as the warp allows.
    let tol = TOLERANCE.max(16.0 * f64::EPSILON * mag);
    let warped = w.path(path);
    if warped
        .elements()
        .iter()
        .flat_map(|e| match *e {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => vec![p],
            PathEl::QuadTo(a, p) => vec![a, p],
            PathEl::CurveTo(a, c, p) => vec![a, c, p],
            PathEl::ClosePath => vec![],
        })
        .any(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return vec!["the warped outline went non-finite".to_string()];
    }
    let subs = |p: &BezPath| mastik_core::geometry::subpaths(p).len();
    if subs(&warped) != subs(path) {
        out.push(format!("{} subpaths from {}", subs(&warped), subs(path)));
    }
    // The refit covers the true image, sampled along every input segment.
    let reach = 10.0 * tol;
    let near = Near::new(&warped, reach);
    let mut image = Vec::new();
    for seg in path.segments() {
        for k in 0..=24 {
            image.push(w.map(seg.eval(k as f64 / 24.0)));
        }
    }
    let worst = image
        .iter()
        .map(|p| (near.dist_within(*p, reach), *p))
        .fold((0.0, Point::ZERO), |m, x| if x.0 > m.0 { x } else { m });
    if worst.0 > tol {
        out.push(format!(
            "the refit strays {:.4} from the true image at ({:.2}, {:.2})",
            worst.0, worst.1.x, worst.1.y
        ));
    }
    // And back: nothing drawn past the image, which is taken as a fine polyline, held
    // looser by how far its own chords cut its curves.
    let mut trail = BezPath::new();
    let mut sag = 0.0_f64;
    for seg in path.segments() {
        const STEPS: usize = 128;
        let at = |k: f64| w.map(seg.eval(k / STEPS as f64));
        let mut last = at(0.0);
        trail.move_to(last);
        for k in 1..=STEPS {
            let (mid, next) = (at(k as f64 - 0.5), at(k as f64));
            sag = sag.max((last.midpoint(next) - mid).hypot());
            trail.line_to(next);
            last = next;
        }
    }
    // The bounds a stray is searched for within have to clear the sag too.
    let reach = reach + sag;
    let near = Near::new(&trail, reach);
    let worst = warped
        .segments()
        .flat_map(|s| (0..=8).map(move |k| s.eval(k as f64 / 8.0)))
        .map(|p| (near.dist_within(p, reach), p))
        .fold((0.0, Point::ZERO), |m, x| if x.0 > m.0 { x } else { m });
    if worst.0 > tol + sag {
        out.push(format!(
            "the refit draws {:.4} off the true image at ({:.2}, {:.2})",
            worst.0, worst.1.x, worst.1.y
        ));
    }
    if w.is_identity() {
        let worst = path
            .segments()
            .flat_map(|s| (0..=8).map(move |k| s.eval(k as f64 / 8.0)))
            .map(|p| (w.map(p) - p).hypot())
            .fold(0.0, f64::max);
        if worst > 1e-9 * (1.0 + mag) {
            out.push(format!("an identity envelope moved a point {worst:.3e}"));
        }
    }
    // A box with no height has its far corners on its near ones: nothing to land.
    if let Envelope::Free(q) = w.envelope
        && b.area() > 0.0
    {
        for (k, (c, want)) in corners(b).iter().zip(q).enumerate() {
            let got = w.map(*c);
            if (got - want).hypot() > 1e-9 * (1.0 + mag) {
                out.push(format!("corner {k} lands at {got:?}, not {want:?}"));
            }
        }
        // Lines stay lines: a polygon's every side is one line still. A closing
        // side a rounding long, as an ellipse's outline ends, may close to nothing.
        let lines = |p: &BezPath| {
            p.segments()
                .filter(
                    |s| matches!(s, PathSeg::Line(l) if (l.p1 - l.p0).hypot() > 1e-6 * (1.0 + mag)),
                )
                .count()
        };
        if lines(&warped) != lines(path) {
            out.push(format!(
                "{} straight sides from {}",
                lines(&warped),
                lines(path)
            ));
        }
        // And any line through the box maps to points on one line.
        for (u0, v0, u1, v1) in [
            (0.1, 0.2, 0.9, 0.7),
            (0.5, 0.0, 0.3, 1.0),
            (0.0, 0.5, 1.0, 0.5),
        ] {
            let at = |u: f64, v: f64| Point::new(b.x0 + u * b.width(), b.y0 + v * b.height());
            let (p, r) = (w.map(at(u0, v0)), w.map(at(u1, v1)));
            for t in [0.2, 0.5, 0.8] {
                let m = w.map(at(u0 + t * (u1 - u0), v0 + t * (v1 - v0)));
                let off = (r - p).cross(m - p).abs() / (r - p).hypot().max(1e-12);
                if off > 1e-7 * (1.0 + mag) {
                    out.push(format!("a straight line bends by {off:.3e}"));
                }
            }
        }
        if !w.folds() && w.outline().area().abs() <= 0.0 {
            out.push("an unfolded envelope has no area".to_string());
        }
    }
    out
}

/// Every path through every envelope keeps the warp's promises.
/// flip: `Warp::path` closing an open run → fails at "off the true image".
#[test]
fn warp_keeps_its_promises() {
    let mut rng = Lcg(0x3A7);
    let mut cases = Vec::new();
    for (name, path) in paths() {
        let b = path.bounding_box();
        for (en, envelope) in envelopes(b, &mut rng) {
            cases.push((
                format!("{name}, {en}"),
                (
                    path.clone(),
                    Warp {
                        bounds: b,
                        envelope,
                    },
                ),
            ));
        }
    }
    common::run_all(&cases, |(p, w)| warp_case(p, w));
}

/// A preset's handle, read back through `bend_toward`, is the bend that put it
/// there, at every bend the preset takes, on a wide box, a tall one and a square.
#[test]
fn a_presets_handle_reads_back_as_its_bend() {
    let mut cases = Vec::new();
    for b in [
        Rect::new(100.0, 50.0, 300.0, 130.0),
        Rect::new(-20.0, -200.0, 40.0, 220.0),
        Rect::new(0.0, 0.0, 100.0, 100.0),
    ] {
        for preset in Preset::ALL {
            for vertical in [false, true] {
                let most = max_bend(b, preset, vertical);
                for f in [-1.0, -0.7, -0.2, 0.0, 0.15, 0.5, 0.95] {
                    cases.push((
                        format!("{b:?}, {preset:?}, vertical {vertical}, at {f} of the most"),
                        (b, preset, vertical, f * most),
                    ));
                }
            }
        }
    }
    common::run_all(&cases, |&(b, preset, vertical, bend)| {
        let w = |bend| Warp {
            bounds: b,
            envelope: Envelope::Preset {
                preset,
                bend,
                vertical,
            },
        };
        let mut out = Vec::new();
        if w(bend).folds() {
            out.push("a bend within the most the preset takes folds".to_string());
        }
        let Some(handle) = w(bend).handle() else {
            return vec!["a preset has no handle".to_string()];
        };
        match w(0.0).bend_toward(handle) {
            Some((got, over)) => {
                if (got - bend).abs() > 1e-6 || over {
                    out.push(format!(
                        "the handle reads back as {got:.6} (over: {over}), not {bend:.6}"
                    ));
                }
            }
            None => out.push("a preset answered no bend".to_string()),
        }
        out
    });
}

/// A box with no height, a speck of a box, and a box far out: every map stays finite.
#[test]
fn a_degenerate_box_maps_to_finite_points() {
    let mut cases = Vec::new();
    for (bn, b) in [
        ("no height", Rect::new(0.0, 10.0, 200.0, 10.0)),
        ("no width", Rect::new(5.0, 0.0, 5.0, 80.0)),
        ("a point", Rect::new(3.0, 3.0, 3.0, 3.0)),
        ("a speck", Rect::new(0.0, 0.0, 1e-9, 1e-9)),
        ("far out", Rect::new(1e9, 1e9, 1e9 + 50.0, 1e9 + 20.0)),
    ] {
        for preset in Preset::ALL {
            for vertical in [false, true] {
                for bend in [-1.0, 0.5, 1.0] {
                    cases.push((
                        format!("{bn}, {preset:?}, vertical {vertical}, bend {bend}"),
                        Warp {
                            bounds: b,
                            envelope: Envelope::Preset {
                                preset,
                                bend,
                                vertical,
                            },
                        },
                    ));
                }
            }
        }
        cases.push((format!("{bn}, square"), Warp::square(b)));
    }
    common::run_all(&cases, |w| {
        let b = w.bounds;
        let mut p = BezPath::new();
        p.move_to((b.x0, b.y0));
        p.line_to((b.x1, b.y1));
        p.curve_to((b.x0, b.y1), (b.x1, b.y0), (b.center().x, b.center().y));
        p.close_path();
        let points: Vec<Point> = w
            .path(&p)
            .elements()
            .iter()
            .flat_map(|e| e.end_point())
            .chain(w.outline().elements().iter().flat_map(|e| e.end_point()))
            .chain(w.handle())
            .collect();
        match points.iter().find(|q| !q.x.is_finite() || !q.y.is_finite()) {
            Some(q) => vec![format!("a point went to {q:?}")],
            None => Vec::new(),
        }
    });
}
