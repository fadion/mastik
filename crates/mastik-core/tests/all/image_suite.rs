//! A picture's orientation, crop and adjustments (`image`, `image::adjust`) over
//! catalogues of states and seeded settings; every result checked against what
//! they promise rather than a stored answer:
//!
//! - orientation is the group of the square's eight symmetries: four quarter
//!   turns, or two of either flip, are no change; each state maps the source box
//!   exactly onto the oriented one; a press composes in the frame's own axes; and
//!   a reoriented picture shows the same part of the source as before;
//! - a crop panned, scaled or clamped stays inside the source, and keeps its
//!   aspect;
//! - settings that are neutral, literally or in effect, change no pixel; any
//!   usable settings keep every channel inside `0..=1`, and a tone curve through
//!   rising points never turns back.

use crate::common::scene::Rng;
use mastik_core::image::{crop_clamped, crop_panned, crop_scaled, whole_crop};
use mastik_core::kurbo::{Affine, Point, Rect, Vec2};
use mastik_core::{Adjustment, CurvePoints, ImageAdjust, ImageId, ImageOrient, ImageRef, OrientOp};

const OPS: [OrientOp; 3] = [OrientOp::FlipH, OrientOp::FlipV, OrientOp::Turn];

/// The eight orientations, as written.
fn states() -> Vec<ImageOrient> {
    (0..8)
        .map(|i| ImageOrient {
            quarters: i % 4,
            mirrored: i >= 4,
        })
        .collect()
}

/// How far apart two affines are, coefficient by coefficient.
fn off(a: Affine, b: Affine) -> f64 {
    a.as_coeffs()
        .iter()
        .zip(b.as_coeffs())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

/// What a press does to the oriented picture, in the frame's own axes, for an
/// oriented box of `w` × `h`.
fn press(op: OrientOp, w: f64, h: f64) -> Affine {
    match op {
        OrientOp::FlipH => Affine::new([-1.0, 0.0, 0.0, 1.0, w, 0.0]),
        OrientOp::FlipV => Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, h]),
        // Clockwise on screen, y down: (x, y) to (h - y, x).
        OrientOp::Turn => Affine::new([0.0, 1.0, -1.0, 0.0, h, 0.0]),
    }
}

/// Every orientation under every press, and every press repeated to the identity.
///
/// flip: `ImageOrient::applying` giving `FlipV` the quarters `FlipH` takes →
/// fails at "not the press on it".
#[test]
fn orientation_is_the_square_s_symmetries() {
    let (w, h) = (640.0, 360.0);
    let mut failures = Vec::new();
    let all = states();
    for s in &all {
        let a = s.affine(w, h);
        let (ow, oh) = s.oriented_size(w, h);
        let corners = Rect::new(0.0, 0.0, w, h);
        let mapped = [
            Point::new(corners.x0, corners.y0),
            Point::new(corners.x1, corners.y0),
            Point::new(corners.x0, corners.y1),
            Point::new(corners.x1, corners.y1),
        ]
        .map(|p| a * p);
        let got = mapped
            .iter()
            .skip(1)
            .fold(Rect::from_points(mapped[0], mapped[0]), |r, p| {
                r.union_pt(*p)
            });
        if got != Rect::new(0.0, 0.0, ow, oh) {
            failures.push(format!(
                "{s:?} maps the source onto {got:?}, not 0..{ow} × 0..{oh}"
            ));
        }
        if a.determinant().abs() != 1.0 {
            failures.push(format!("{s:?} is not an exact symmetry: {a:?}"));
        }
        for op in OPS {
            let next = s.applying(op);
            let want = press(op, ow, oh) * a;
            if off(next.affine(w, h), want) > 0.0 {
                failures.push(format!(
                    "{s:?} then {op:?} is {next:?}, not the press on it"
                ));
            }
            let times = if op == OrientOp::Turn { 4 } else { 2 };
            let back = (0..times).fold(*s, |o, _| o.applying(op));
            if back.quarters() != s.quarters() || back.mirrored != s.mirrored {
                failures.push(format!("{s:?}: {times} × {op:?} is {back:?}"));
            }
        }
    }
    let mut seen: Vec<[f64; 6]> = all.iter().map(|s| s.affine(w, h).as_coeffs()).collect();
    seen.sort_by(|a, b| a.partial_cmp(b).unwrap());
    seen.dedup();
    if seen.len() != 8 {
        failures.push(format!("{} distinct orientations, not 8", seen.len()));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A picture reoriented with its crop shows the same part of its source: the
/// crop, taken back through the orientation into source pixels, is unchanged.
///
/// flip: `OrientOp::crop_carried` for `Turn` mapping `(x, y)` to `(y, 1 − x)` →
/// fails at the turned crops; the `FlipV` flip above → at the flipped ones.
#[test]
fn a_reoriented_picture_shows_the_same_source() {
    let (w, h) = (640.0, 360.0);
    let mut rng = Rng(0x1A6E);
    let mut failures = Vec::new();
    for k in 0..200 {
        let (x0, y0) = (rng.next() * 0.6, rng.next() * 0.6);
        let crop = Rect::new(
            x0,
            y0,
            x0 + 0.05 + rng.next() * 0.35,
            y0 + 0.05 + rng.next() * 0.35,
        );
        let mut r = ImageRef::new(ImageId("picture".into()));
        r.crop = crop;
        r.orient = states()[k % 8];
        // The crop in source pixels: normalized to the oriented picture, then back.
        let seen = |r: &ImageRef| {
            let (ow, oh) = r.orient.oriented_size(w, h);
            let box_ = Rect::new(
                r.crop.x0 * ow,
                r.crop.y0 * oh,
                r.crop.x1 * ow,
                r.crop.y1 * oh,
            );
            let back = r.orient.affine(w, h).inverse();
            let (a, b) = (
                back * Point::new(box_.x0, box_.y0),
                back * Point::new(box_.x1, box_.y1),
            );
            Rect::from_points(a, b)
        };
        let before = seen(&r);
        let op = OPS[k % 3];
        let after = seen(&r.reoriented(op));
        let apart = [
            before.x0 - after.x0,
            before.y0 - after.y0,
            before.x1 - after.x1,
            before.y1 - after.y1,
        ]
        .iter()
        .fold(0.0f64, |m, v| m.max(v.abs()));
        if apart > 1e-9 {
            failures.push(format!("{:?} {op:?} on {crop:?}: {apart:e} off", r.orient));
        }
        let back =
            (0..if op == OrientOp::Turn { 4 } else { 2 }).fold(r.clone(), |q, _| q.reoriented(op));
        if (back.crop.x0 - crop.x0)
            .abs()
            .max((back.crop.y1 - crop.y1).abs())
            > 1e-12
        {
            failures.push(format!(
                "{op:?} all the way round moves the crop to {:?}",
                back.crop
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether `r` lies inside the source, give or take rounding.
fn inside(r: Rect) -> bool {
    let e = 1e-12;
    r.x0 >= -e
        && r.y0 >= -e
        && r.x1 <= 1.0 + e
        && r.y1 <= 1.0 + e
        && r.width() > 0.0
        && r.height() > 0.0
}

/// A crop panned, scaled or clamped from any start stays inside the source and
/// keeps its aspect; a pan inside it keeps its size.
///
/// flip: `crop_clamped` clamping each edge on its own rather than sliding →
/// fails at the aspect.
#[test]
fn a_crop_stays_inside_the_source() {
    let mut rng = Rng(0xC409);
    let mut failures = Vec::new();
    let wild = |r: &mut Rng| match (r.next() * 6.0) as usize {
        0 => r.next() * 4.0 - 2.0,
        1 => r.next(),
        2 => r.next() * 1e6 - 5e5,
        _ => r.next() * 1.4 - 0.2,
    };
    for k in 0..2000 {
        let (x0, y0) = (wild(&mut rng), wild(&mut rng));
        let crop = Rect::new(
            x0,
            y0,
            x0 + 0.01 + rng.next() * 1.5,
            y0 + 0.01 + rng.next() * 1.5,
        );
        let aspect = crop.width() / crop.height();
        let clamped = crop_clamped(crop);
        if !inside(clamped) {
            failures.push(format!("{k}: clamped {crop:?} to {clamped:?}"));
        }
        // Far off the source, a width is a difference of large numbers and is
        // known only to their rounding.
        let far = [crop.x0, crop.y0, crop.x1, crop.y1]
            .iter()
            .fold(1.0f64, |m, v| m.max(v.abs()));
        let known = 1e-9 + 8.0 * f64::EPSILON * far / crop.width().min(crop.height());
        if ((clamped.width() / clamped.height()) / aspect - 1.0).abs() > known {
            failures.push(format!("{k}: clamping {crop:?} changed its aspect"));
        }
        let start = clamped;
        let by = Vec2::new(rng.next() * 400.0 - 200.0, rng.next() * 400.0 - 200.0);
        let frame = Rect::new(
            0.0,
            0.0,
            50.0 + rng.next() * 300.0,
            50.0 + rng.next() * 300.0,
        );
        let panned = crop_panned(start, by, frame);
        if !inside(panned) {
            failures.push(format!("{k}: panned {start:?} by {by:?} to {panned:?}"));
        }
        if (panned.width() - start.width()).abs() > 1e-12
            || (panned.height() - start.height()).abs() > 1e-12
        {
            failures.push(format!("{k}: a pan resized {start:?} to {panned:?}"));
        }
        let factor = 0.01 + rng.next() * 5.0;
        let scaled = crop_scaled(start, factor);
        if !inside(scaled) {
            failures.push(format!("{k}: scaled {start:?} by {factor} to {scaled:?}"));
        }
        if ((scaled.width() / scaled.height()) / (start.width() / start.height()) - 1.0).abs()
            > 1e-9
        {
            failures.push(format!("{k}: scaling {start:?} changed its aspect"));
        }
    }
    for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
        let r = crop_scaled(whole_crop(), bad);
        if r != whole_crop() {
            failures.push(format!("scaling by {bad} gave {r:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Every colour on a grid of the cube, the corners and every grey.
fn colours() -> Vec<[f32; 3]> {
    let steps = 12;
    let v = |i: usize| i as f32 / steps as f32;
    let mut out: Vec<[f32; 3]> = (0..=steps)
        .flat_map(|r| (0..=steps).flat_map(move |g| (0..=steps).map(move |b| [v(r), v(g), v(b)])))
        .collect();
    out.extend((0..=255).map(|i| [i as f32 / 255.0; 3]));
    out
}

/// Settings that change nothing: the neutral ones, and some that move their
/// sliders but cancel or draw nothing.
fn neutral_settings() -> Vec<(&'static str, ImageAdjust)> {
    let n = ImageAdjust::NEUTRAL;
    let mut diagonal = CurvePoints::EMPTY;
    for p in [[0.2, 0.2], [0.5, 0.5], [0.8, 0.8]] {
        diagonal.insert(p);
    }
    vec![
        ("neutral", n),
        ("duotone colours at no amount", {
            let mut a = n;
            a.duotone_dark = mastik_core::peniko::Color::from_rgb8(200, 10, 10);
            a.duotone_light = mastik_core::peniko::Color::from_rgb8(10, 200, 10);
            a
        }),
        (
            "a master curve on the diagonal",
            ImageAdjust {
                curve: diagonal,
                ..n
            },
        ),
        (
            "channel curves on the diagonal",
            ImageAdjust {
                curves: [diagonal; 3],
                ..n
            },
        ),
        ("saturation doubled, half greyscale", {
            let mut a = n;
            Adjustment::Saturation.set(&mut a, 1.0);
            Adjustment::Greyscale.set(&mut a, 0.5);
            a
        }),
    ]
}

/// Neutral settings, literal or in effect, leave every colour as it was, to
/// within a quarter of an 8-bit step.
///
/// flip: `tone_tables` sampling at `i / TONE_STEPS` rather than over the last
/// step → fails at the diagonal curves.
#[test]
fn neutral_settings_change_no_pixel() {
    let mut failures = Vec::new();
    for (name, a) in neutral_settings() {
        let Some(p) = a.pipeline() else {
            if name != "neutral" && name != "duotone colours at no amount" {
                failures.push(format!("{name}: refused"));
            }
            continue;
        };
        let worst = colours()
            .iter()
            .map(|c| {
                let out = p.apply(*c);
                (0..3).map(|i| (out[i] - c[i]).abs()).fold(0.0f32, f32::max)
            })
            .fold(0.0f32, f32::max);
        if worst > 0.25 / 255.0 {
            failures.push(format!("{name}: a colour moves by {}", worst * 255.0));
        }
    }
    assert!(
        ImageAdjust::NEUTRAL.pipeline().is_none(),
        "neutral draws through no pipeline"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Seeded settings, each in its range: every channel stays inside `0..=1` and
/// finite, and with the curve's points rising and its ends apart in order, every
/// tone table rises.
///
/// flip: `tone_tables` lifting the shadows by `0.6 * s` → fails at "turns back".
#[test]
fn any_usable_settings_stay_in_range_and_tone_curves_rise() {
    let mut rng = Rng(0xAD10);
    let mut failures = Vec::new();
    let mut made = 0;
    for k in 0..400 {
        let mut a = ImageAdjust::NEUTRAL;
        for adj in Adjustment::ALL {
            if rng.next() < 0.35 {
                let r = adj.range();
                adj.set(
                    &mut a,
                    r.start() + (r.end() - r.start()) * rng.next() as f32,
                );
            }
        }
        // Ends apart in order, so the curve rises rather than falls.
        a.black_point *= 0.4;
        a.white_point *= 0.4;
        a.fade *= 0.4;
        a.dim *= 0.4;
        let mut ys: Vec<f32> = (0..(rng.next() * 4.0) as usize)
            .map(|_| rng.next() as f32)
            .collect();
        ys.sort_by(f32::total_cmp);
        for (i, y) in ys.iter().enumerate() {
            a.curve.insert([(i + 1) as f32 / (ys.len() + 1) as f32, *y]);
        }
        let Some(p) = a.pipeline() else {
            failures.push(format!("{k}: in-range settings refused: {a:?}"));
            continue;
        };
        made += 1;
        for c in colours().iter().step_by(7) {
            let out = p.apply(*c);
            if out
                .iter()
                .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            {
                failures.push(format!("{k}: {c:?} came out {out:?}"));
                break;
            }
        }
        if let Some(tables) = p.curve
            && let Some((ch, i)) = tables.iter().enumerate().find_map(|(ch, t)| {
                t.windows(2)
                    .position(|w| w[1] < w[0] - 1e-6)
                    .map(|i| (ch, i))
            })
        {
            failures.push(format!(
                "{k}: channel {ch}'s tone curve turns back at step {i}"
            ));
        }
    }
    assert!(
        made > 300,
        "the seeded settings reached the pipeline: {made}"
    );
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
