//! *Blend shapes* (`blend::blend`) over pairs of the catalogue's shapes and step
//! counts; every result checked against what the blend promises rather than a
//! stored answer:
//!
//! - the two shapes end the group, first lowest, their world outlines as they
//!   were, with the asked number of steps between;
//! - the steps are an even progression: every control point moves by the same
//!   amount from one step to the next, and carried one step past either end the
//!   progression traces that shape's outline;
//! - with paint blended, the steps near each end take its rule and windings:
//!   carried one step past it they fill exactly what it fills, by the oracle in
//!   `common`; and each step's colour and opacity are the mix a fraction
//!   `k / (n + 1)` of the way, monotone in every channel.

use crate::common::scene::{Scene, fill_of};
use crate::common::{self, Fill};
use mastik_core::blend::{self, Blend, Refusal};
use mastik_core::kurbo::{Affine, BezPath, PathEl, Point, Shape};
use mastik_core::peniko::Color;
use mastik_core::{Brush, FillRule, NodeId, Operation, Transaction, item::keyed_by_position};

const RED: Color = Color::from_rgb8(220, 40, 40);
const BLUE: Color = Color::from_rgb8(40, 60, 220);

/// A shape's world outline and fill rule.
type Shaped = (BezPath, FillRule);

/// The pairs: two shapes, each with its fill rule, the second moved off the
/// first.
fn pairs() -> Vec<(String, Shaped, Shaped)> {
    let shapes: std::collections::HashMap<_, _> = common::closed_shapes().into_iter().collect();
    let at = |n: &str, dx: f64| Affine::translate((dx, 40.0)) * shapes[n].clone();
    let nz = FillRule::NonZero;
    [
        ("circle r50", "square"),
        ("star", "pentagon"),
        ("triangle", "rounded rect"),
        ("ellipse", "L"),
        ("blob", "C"),
        ("pen square", "circle reversed"),
        ("plus", "comb"),
        ("donut", "donut"),
        ("two squares", "two squares"),
        ("triangle reversed", "sliver triangle"),
        ("thin rect", "triangle with extra points"),
    ]
    .into_iter()
    .map(|(a, b)| (format!("{a} → {b}"), (at(a, 0.0), nz), (at(b, 400.0), nz)))
    .chain([
        (
            "donut → donut, even-odd".to_string(),
            (at("donut", 0.0), FillRule::EvenOdd),
            (at("donut", 300.0).reverse_subpaths(), nz),
        ),
        (
            // A non-zero solid of two rings wound one way: the runs paired with the
            // donut's hole turn, and the steps near it must turn them back.
            "donut → solid of two rings".to_string(),
            (at("donut", 0.0), nz),
            (
                Affine::translate((300.0, 40.0)) * {
                    let mut p = common::circle((0.0, 0.0), 100.0);
                    p.extend(common::circle((0.0, 0.0), 45.0).iter());
                    p
                },
                nz,
            ),
        ),
    ])
    .collect()
}

/// Every control point of `path`, in order, and its elements' kinds.
fn points(path: &BezPath) -> (Vec<Point>, Vec<u8>) {
    let (mut pts, mut kinds) = (Vec::new(), Vec::new());
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                kinds.push(0);
                pts.push(p);
            }
            PathEl::LineTo(p) => {
                kinds.push(1);
                pts.push(p);
            }
            PathEl::QuadTo(p, q) => {
                kinds.push(2);
                pts.extend([p, q]);
            }
            PathEl::CurveTo(p, q, r) => {
                kinds.push(3);
                pts.extend([p, q, r]);
            }
            PathEl::ClosePath => kinds.push(4),
        }
    }
    (pts, kinds)
}

/// `path` with every control point moved to `pts`, in order.
fn with_points(path: &BezPath, pts: &[Point]) -> BezPath {
    let mut it = pts.iter().copied();
    let mut next = || it.next().unwrap();
    BezPath::from_vec(
        path.elements()
            .iter()
            .map(|el| match el {
                PathEl::MoveTo(_) => PathEl::MoveTo(next()),
                PathEl::LineTo(_) => PathEl::LineTo(next()),
                PathEl::QuadTo(..) => PathEl::QuadTo(next(), next()),
                PathEl::CurveTo(..) => PathEl::CurveTo(next(), next(), next()),
                PathEl::ClosePath => PathEl::ClosePath,
            })
            .collect(),
    )
}

/// The step one past `near`, away from `far`: every control point carried on by
/// the move from `far` to `near`.
fn past(near: &BezPath, far: &BezPath) -> BezPath {
    let (p, q) = (points(near).0, points(far).0);
    let on: Vec<Point> = p.iter().zip(&q).map(|(a, b)| *a + (*a - *b)).collect();
    with_points(near, &on)
}

/// The furthest either outline strays from the other, sampled along both.
fn apart(a: &BezPath, b: &BezPath) -> f64 {
    use mastik_core::kurbo::{ParamCurve, ParamCurveNearest};
    let one_way = |from: &BezPath, to: &BezPath| {
        let segs: Vec<_> = to.segments().collect();
        from.segments()
            .flat_map(|s| (0..=16).map(move |i| s.eval(i as f64 / 16.0)))
            .map(|p| {
                segs.iter()
                    .map(|s| s.nearest(p, 1e-9).distance_sq)
                    .fold(f64::INFINITY, f64::min)
                    .sqrt()
            })
            .fold(0.0, f64::max)
    };
    one_way(a, b).max(one_way(b, a))
}

/// Where `got` and `want` fill differently over `area`, by the oracle.
fn differs(got: &Fill, want: &Fill, area: mastik_core::kurbo::Rect) -> Option<(usize, Point)> {
    let mut first = None;
    let mut n = 0;
    for i in 0..=common::GRID {
        for j in 0..=common::GRID {
            let p = Point::new(
                area.x0 + area.width() * i as f64 / common::GRID as f64,
                area.y0 + area.height() * j as f64 / common::GRID as f64,
            );
            if let (Some(a), Some(b)) = (got.contains(p), want.contains(p))
                && a != b
            {
                n += 1;
                first.get_or_insert(p);
            }
        }
    }
    first.map(|p| (n, p))
}

/// A scene holding the pair, the first red at half opacity, the second blue.
fn scene(a: &(BezPath, FillRule), b: &(BezPath, FillRule)) -> (Scene, NodeId, NodeId) {
    let mut s = Scene::new();
    let ia = s.path(&a.0, a.1);
    let ib = s.path(&b.0, b.1);
    let fill = |id, c: Color| Operation::SetFills {
        id,
        fills: keyed_by_position([mastik_core::Fill {
            brush: Brush::Solid(c).into(),
            visible: true,
        }]),
    };
    s.doc
        .apply(&Transaction(vec![
            fill(ia, RED),
            fill(ib, BLUE),
            Operation::SetOpacity {
                id: ia,
                opacity: 0.5,
            },
        ]))
        .unwrap();
    (s, ia, ib)
}

/// The world outline of `id`.
fn world(s: &Scene, id: NodeId) -> BezPath {
    let res = mastik_core::Resolved::rebuild(&s.doc);
    res.world_transform(id).unwrap() * res.local_path(&s.doc, id).unwrap()
}

/// The pair blended in `steps` steps with paint on or off: the group's children.
fn blended(
    a: &(BezPath, FillRule),
    b: &(BezPath, FillRule),
    steps: usize,
    paint: bool,
) -> Result<(Scene, Vec<NodeId>, [NodeId; 2]), Refusal> {
    let (mut s, ia, ib) = scene(a, b);
    let res = mastik_core::Resolved::rebuild(&s.doc);
    let b = Blend {
        steps,
        paint,
        ..Blend::DEFAULT
    };
    let (tx, group) = blend::blend(&s.doc, &res, &mut s.ids, &[ia, ib], b)?;
    s.doc.apply(&tx).expect("the blend applies");
    let kids = s.doc.get(group).unwrap().children().to_vec();
    Ok((s, kids, [ia, ib]))
}

/// The solid colour of `id`'s first fill.
fn colour(s: &Scene, id: NodeId) -> Option<Color> {
    match s
        .doc
        .get(id)?
        .paint()
        .fills
        .first()?
        .value
        .brush
        .literal()?
    {
        Brush::Solid(c) => Some(*c),
        _ => None,
    }
}

/// Everything wrong with blending `a` into `b` in `steps` steps.
fn blend_case(a: &(BezPath, FillRule), b: &(BezPath, FillRule), steps: usize) -> Vec<String> {
    let mut out = Vec::new();
    let (s, kids, [ia, ib]) = match blended(a, b, steps, false) {
        Ok(done) => done,
        Err(e) => return vec![format!("refused: {e:?}")],
    };
    if kids.len() != steps + 2 || kids[0] != ia || kids[kids.len() - 1] != ib {
        return vec![format!(
            "the group holds {kids:?}, not the two around {steps} steps"
        )];
    }
    let area =
        a.0.bounding_box()
            .union(b.0.bounding_box())
            .inflate(10.0, 10.0);
    for (id, (shape, rule), end) in [(ia, a, "first"), (ib, b, "second")] {
        if let Some((n, p)) = differs(
            &fill_of(&world(&s, id), *rule),
            &fill_of(shape, *rule),
            area,
        ) {
            out.push(format!(
                "the {end} shape moved: {n} points, first ({:.1}, {:.1})",
                p.x, p.y
            ));
        }
    }
    let paths: Vec<BezPath> = kids[1..=steps].iter().map(|id| world(&s, *id)).collect();
    let read: Vec<(Vec<Point>, Vec<u8>)> = paths.iter().map(points).collect();
    if read.iter().any(|r| r.1 != read[0].1) {
        out.push("the steps are not built alike".into());
        return out;
    }
    let scale = area.width().max(area.height());
    let tol = 1e-9 * scale.max(1.0) * 100.0;
    for k in 2..steps {
        let off = read[k]
            .0
            .iter()
            .zip(&read[k - 1].0)
            .zip(&read[k - 2].0)
            .map(|((p, q), r)| ((*p - *q) - (*q - *r)).hypot())
            .fold(0.0, f64::max);
        if off > tol {
            out.push(format!("step {} breaks the progression by {off:e}", k + 1));
        }
    }
    // With paint off every step wears the first shape's windings, so only the
    // outline is compared past the second.
    if steps >= 2 {
        let before = past(&paths[0], &paths[1]);
        let after = past(&paths[steps - 1], &paths[steps - 2]);
        for (path, (shape, _), end) in [(before, a, "first"), (after, b, "second")] {
            let off = apart(&path, shape);
            if off > 0.05 {
                out.push(format!(
                    "a step past the end misses the {end} shape's outline by {off:.3}"
                ));
            }
        }
    }
    // Paint on: each step its nearer shape's rule and windings, and the mixed
    // colour and opacity.
    let (p, painted, _) = match blended(a, b, steps, true) {
        Ok(done) => done,
        Err(e) => {
            out.push(format!("refused with paint: {e:?}"));
            return out;
        }
    };
    let on: Vec<BezPath> = painted[1..=steps].iter().map(|id| world(&p, *id)).collect();
    let rule_of = |id: NodeId| p.doc.get(id).unwrap().fill_rule();
    // The two nearest an end lie on its side of the half way, from three steps.
    if steps >= 3 {
        for (near, far, (shape, rule), end) in
            [(0, 1, a, "first"), (steps - 1, steps - 2, b, "second")]
        {
            let fill = fill_of(&past(&on[near], &on[far]), rule_of(painted[near + 1]));
            if let Some((n, q)) = differs(&fill, &fill_of(shape, *rule), area) {
                out.push(format!(
                    "with paint, a step past the end fills otherwise than the {end} shape: {n} \
                     points, first ({:.1}, {:.1})",
                    q.x, q.y
                ));
            }
        }
    }
    let mut last = [0.0f32; 5];
    for (k, &id) in painted.iter().enumerate().take(steps + 1).skip(1) {
        let t = k as f32 / (steps + 1) as f32;
        let (Some(c), opacity) = (colour(&p, id), p.doc.get(id).unwrap().opacity()) else {
            out.push(format!("step {k} has no solid fill"));
            continue;
        };
        let want: [f32; 4] = std::array::from_fn(|i| {
            RED.components[i] + (BLUE.components[i] - RED.components[i]) * t
        });
        let now = [
            c.components[0],
            c.components[1],
            c.components[2],
            c.components[3],
            opacity,
        ];
        if (0..4).any(|i| (now[i] - want[i]).abs() > 1e-5)
            || (opacity - (0.5 + 0.5 * t)).abs() > 1e-5
        {
            out.push(format!("step {k} wears {now:?}, not the mix at {t}"));
        }
        let rising = |i: usize| match i {
            4 => true,
            _ => BLUE.components[i] >= RED.components[i],
        };
        if k > 1 && (0..5).any(|i| (now[i] - last[i]) * if rising(i) { 1.0 } else { -1.0 } < -1e-6)
        {
            out.push(format!("step {k}'s paint turns back"));
        }
        last = now;
    }
    out
}

/// Every pair blended at several step counts keeps its ends and steps evenly
/// between them, in shape and in paint.
///
/// flip: `between` interpolating at `t * t` → fails at the progression and past
/// the ends; `mix` taking `1 - t` → the paint; `blend` building the steps near the
/// second shape from the turned runs → "donut → solid of two rings".
#[test]
fn blends_match_the_oracle() {
    let cases: Vec<(String, (Shaped, Shaped, usize))> = pairs()
        .into_iter()
        .flat_map(|(name, a, b)| {
            [1, 2, 5, 13].map(|n| (format!("{name}, {n} steps"), (a.clone(), b.clone(), n)))
        })
        .collect();
    common::run_all(&cases, |(a, b, n)| blend_case(a, b, *n));
}

/// Shapes of different numbers of parts are refused, not blended.
#[test]
fn shapes_of_different_parts_are_refused() {
    let shapes: std::collections::HashMap<_, _> = common::closed_shapes().into_iter().collect();
    let a = (shapes["circle r50"].clone(), FillRule::NonZero);
    let b = (
        Affine::translate((300.0, 0.0)) * shapes["two squares"].clone(),
        FillRule::NonZero,
    );
    assert_eq!(blended(&a, &b, 3, true).err(), Some(Refusal::Parts));
}
