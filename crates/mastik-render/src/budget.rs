//! What an effect layer may cost the two raster backends, in device pixels:
//! the blur deviation a buffer is worth rasterizing at, the kernel and shadow
//! block caps, and the device box an effect layer's buffer covers. The
//! authored-space reach these start from (`effect::stack_escape`,
//! `effect::buffer_escape`, `effect::layer_blur_deviation`) is core's.

use mastik_core::effect::{Effect, EffectKind, layer_blur_deviation};
use mastik_core::item::Keyed;
use mastik_core::kurbo::{self, Insets, Vec2};

/// The largest gaussian deviation an effect layer's buffer is worth rasterizing
/// at, in *buffer* pixels.
///
/// A separable blur costs `O(w · h · σ)`, and σ in device pixels is the authored
/// deviation times the zoom, so cost would grow without bound as someone zooms
/// in. See [`buffer_downscale`] for why bounding it costs no fidelity. Twenty-four
/// is a balance, not a threshold: the kernel is `2⌈3σ⌉+1` = 145 taps.
pub const BLUR_SIGMA_BUDGET: f64 = 24.0;

/// The widest kernel half-width any blur in this project builds, in pixels.
///
/// A net, not a budget: [`BLUR_SIGMA_BUDGET`] yields a radius of 72, and this
/// stops a document (`<feGaussianBlur stdDeviation="1e30">` imports cleanly) from
/// asking `effects::kernel` for an enormous or capacity-overflowing `Vec`. 512 is
/// 7× the budget's radius, so it cannot bite on a reasonable blur.
///
/// Reaching it always means something upstream failed: a layer blur arrives at
/// σ ≤ 24 through [`buffer_downscale`], a shadow through [`shadow_downscale`].
/// A kernel at this cap is a wrong picture, but the cheapest one.
pub const MAX_KERNEL_RADIUS: usize = 512;

/// The largest block a shadow's silhouette may be resampled into, in device
/// pixels.
///
/// Bounds a different cost from [`MAX_KERNEL_RADIUS`], so neither makes the other
/// unnecessary: coarsening is `Θ(k)` in the block factor whatever the kernel does
/// (`effects::coarsen` walks `k × k` samples per coarse cell), so an uncapped `k`
/// is a hang. 4096 is already one coarse cell for almost anything either backend
/// allocates, and keeps `k as i32` (the shader's `Params.radius`) from wrapping
/// negative, which would draw no shadow at all.
pub const MAX_SHADOW_BLOCK: u32 = 4096;

/// How many device pixels one pixel of an effect layer's buffer should cover, so
/// that the blur that layer asks for stays inside [`BLUR_SIGMA_BUDGET`].
///
/// A gaussian of deviation σ carries nothing finer than σ, so a layer blurred by
/// 222 device pixels is fully described by a buffer eight times coarser, whose
/// blur is eight times narrower: the same picture for a sixty-fourth of the
/// convolution. Past the budget the cost stops growing with the zoom.
///
/// Only [`layer_blur_deviation`] may pay for this: the licence to lose resolution
/// is that the output already lost it. A stack that leaves any artwork sharp
/// gets `1.0`, and so does one where a noise follows the last layer blur in list
/// order: that grain is drawn after the blur, at full resolution.
///
/// `1.0` — never less — when the layer is not blurred enough to have earned it.
/// Nothing between 1 and 2: a shallow downscale resamples without the blur being
/// wide enough to hide it and saves little, so an ordinary zoom is left exactly
/// alone.
pub fn buffer_downscale(effects: &[Keyed<Effect>], scale: (f64, f64)) -> f64 {
    let last_blur = effects
        .iter()
        .rposition(|e| e.visible && e.kind.larger_layer_blur().is_some_and(|r| r > 0.0));
    let grain_after = last_blur.is_some_and(|i| {
        effects[i + 1..]
            .iter()
            .any(|e| e.visible && matches!(&e.kind, EffectKind::Noise(n) if n.has_ink()))
    });
    if grain_after {
        return 1.0;
    }
    let sigma = layer_blur_deviation(effects) * scale.0.abs().max(scale.1.abs());
    let k = sigma / BLUR_SIGMA_BUDGET;
    if k < 2.0 { 1.0 } else { k }
}

/// How many device pixels one pixel of a **shadow's own silhouette** should
/// cover, so that the shadow's blur stays inside [`BLUR_SIGMA_BUDGET`] too.
///
/// This is [`buffer_downscale`]'s argument applied where that function may not
/// go: the shadow's silhouette is an alpha field on its way to becoming a
/// gaussian of deviation σ, so *that output* carries nothing finer than σ. The
/// resampling happens inside the shadow pass, over the mask, and the sharp
/// artwork is never touched. A sharpen's blurred copy is resampled by the same
/// answer, for the same reason: only its low-pass is read.
///
/// A whole number, because the mask is box-averaged into `k`×`k` blocks, blurred
/// at σ/k and read back bilinearly; `ceil` so σ/k lands at or under the budget.
/// The same deadband as [`buffer_downscale`]; `1` means "blur it as authored".
///
/// Capped at [`MAX_SHADOW_BLOCK`], and a non-finite σ gets the cap rather than
/// `1`: `k.ceil() as u32` saturates, and for σ = `inf` no downscale is certainly
/// wrong. At the cap σ/k is whatever it is; [`MAX_KERNEL_RADIUS`] stops that
/// number hurting, and the two together bound the pass.
pub fn shadow_downscale(sigma_device: f64) -> u32 {
    let k = sigma_device / BLUR_SIGMA_BUDGET;
    // NaN first: `<` cannot classify it, and it means "no answer" rather than
    // "very blurred". `inf.ceil().min(cap)` is the cap, so infinity needs no arm
    // of its own, and `-inf` shares the deadband's `1`.
    if k.is_nan() || k < 2.0 {
        1
    } else {
        k.ceil().min(f64::from(MAX_SHADOW_BLOCK)) as u32
    }
}

/// The device box an effect layer's buffer must cover: the layer's ink box,
/// clipped to the target it will be composited into — but the target **grown by
/// the escape first**.
///
/// Clipping to the bare target would cut the silhouette the shadow is read from,
/// so a layer scrolled half off the top would cast a shadow from the visible
/// sliver alone, and one scrolled fully off none at all.
///
/// The two sides swap: ink landing at the target's right edge is cast from a
/// silhouette `offset` to the *left* of it, a distance packed into `escape.x0`,
/// so the right side grows by `x0` and the left side by `x1`.
///
/// Grown, never shrunk: a large offset makes one inset negative, and pulling the
/// target's edge inwards would cut the layer itself, which is drawn in this
/// buffer too.
///
/// `linear` is the layer's map to device pixels (its translation is ignored).
pub fn buffer_box(
    device_ink: kurbo::Rect,
    target: kurbo::Rect,
    escape: Insets,
    linear: kurbo::Affine,
) -> kurbo::Rect {
    grow_to_escape(device_ink, target, device_escape(escape, linear), 1.0)
}

/// A local `escape` carried to device pixels by `linear`, as the passes draw it:
/// the offset turns with the layer (`shadow_shift` maps it through the whole
/// linear part), while each blur and spread reaches along a device axis by that
/// axis's column norm.
///
/// Read back as one offset and one radius, like `effect::escaped`. A stack's
/// escape is a union of shadows, each a radius `r` around an offset inside the
/// local box, with `r` at most the box's smaller half-extent; the bound is the
/// larger of the two readings at `r = 0` (the whole box mapped as a box) and at
/// that largest `r` (the rest of the box mapped, plus `r` along the axis).
/// Per-axis column norms alone miss the offset a turn carries onto the other axis.
fn device_escape(escape: Insets, linear: kurbo::Affine) -> Insets {
    let [a, b, c, d, _, _] = linear.as_coeffs();
    let off = Vec2::new((escape.x1 - escape.x0) * 0.5, (escape.y1 - escape.y0) * 0.5);
    let rad = Vec2::new((escape.x0 + escape.x1) * 0.5, (escape.y0 + escape.y1) * 0.5);
    let r = rad.x.min(rad.y).max(0.0);
    let half = |p: f64, q: f64, norm: f64| {
        let boxed = p.abs() * rad.x + q.abs() * rad.y;
        let axis = p.abs() * (rad.x - r) + q.abs() * (rad.y - r) + r * norm;
        boxed.max(axis)
    };
    let h = Vec2::new(half(a, c, a.hypot(b)), half(b, d, c.hypot(d)));
    let t = Vec2::new(a * off.x + c * off.y, b * off.x + d * off.y);
    Insets {
        x0: h.x - t.x,
        y0: h.y - t.y,
        x1: h.x + t.x,
        y1: h.y + t.y,
    }
}

/// The target grown by a **device** escape scaled by `t`, intersected with the
/// ink: what [`buffer_box_within`] bisects on.
fn grow_to_escape(
    device_ink: kurbo::Rect,
    target: kurbo::Rect,
    escape: Insets,
    t: f64,
) -> kurbo::Rect {
    let grown = kurbo::Rect::new(
        target.x0 - escape.x1.max(0.0) * t,
        target.y0 - escape.y1.max(0.0) * t,
        target.x1 + escape.x0.max(0.0) * t,
        target.y1 + escape.y0.max(0.0) * t,
    );
    device_ink.intersect(grown)
}

/// [`buffer_box`], with the escape given up as far as necessary to keep the
/// buffer inside `budget` device pixels.
///
/// The escape is in device pixels, so it grows with the zoom without bound: at
/// 32× an 18-unit shadow blur takes a viewport-sized buffer to almost three times
/// the page's area, past vello's fixed intermediate buffers, where the shader
/// hangs and the GPU resets.
///
/// What is given up is the far tail of a shadow cast from off-screen, which then
/// fades short. It bites at every zoom, not only the extreme one, since a layer
/// covering the viewport is already at the budget; the loss is the faint end of a
/// gaussian (worst channel error 1/255 against an unclamped CPU render).
///
/// Both backends call this: backends that chose different buffer boxes would blur
/// the same drawing differently.
pub fn buffer_box_within(
    device_ink: kurbo::Rect,
    target: kurbo::Rect,
    escape: Insets,
    linear: kurbo::Affine,
    budget: f64,
) -> kurbo::Rect {
    let escape = device_escape(escape, linear);
    let full = grow_to_escape(device_ink, target, escape, 1.0);
    if full.area() <= budget {
        return full;
    }
    // Monotonic in `t`, so twenty halvings land within a pixel of the largest
    // escape that fits. Bisection rather than a solve: the area is piecewise
    // quadratic in `t` (the box intersects the layer's ink).
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        if grow_to_escape(device_ink, target, escape, mid).area() <= budget {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    grow_to_escape(device_ink, target, escape, lo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::effect::{BlurRamp, Shadow, buffer_escape, deviation};
    use mastik_core::item::keyed_by_position;
    use mastik_core::peniko::Color;

    /// The buffer shrinks by the factor the deviation overshoots by, so σ in
    /// buffer pixels lands on the budget at any zoom; unbounded, a deep zoom
    /// outlasts Windows' two-second GPU reset.
    #[test]
    fn a_blurs_kernel_stops_growing_once_the_buffer_starts_shrinking() {
        let fx = keyed_by_position([Effect::new(EffectKind::layer_blur(55.5))]);
        // 1x: deviation 27.75, under the budget's deadband, so nothing changes.
        assert_eq!(buffer_downscale(&fx, (1.0, 1.0)), 1.0);
        for zoom in [4.0, 8.0, 16.0, 64.0, 1000.0] {
            let k = buffer_downscale(&fx, (zoom, zoom));
            let sigma = deviation(55.5) * zoom / k;
            assert!(
                (sigma - BLUR_SIGMA_BUDGET).abs() < 1e-9,
                "at {zoom}x the buffer sigma is {sigma}, not the budget"
            );
        }
    }

    /// The deadband keeps an ordinary zoom pixel-identical: below 2x the blur is
    /// not wide enough to hide the resampling.
    #[test]
    fn a_shallow_downscale_is_declined_rather_than_taken() {
        let fx = keyed_by_position([Effect::new(EffectKind::layer_blur(55.5))]);
        // Just under 2x, and just over.
        assert_eq!(buffer_downscale(&fx, (1.7, 1.7)), 1.0);
        assert!(buffer_downscale(&fx, (1.8, 1.8)) > 2.0);
    }

    /// Only a layer blur may buy a downscale: a shadow composites behind artwork
    /// that stays sharp, so counting its deviation would visibly soften the
    /// drawing.
    #[test]
    fn a_shadows_blur_does_not_buy_a_downscale() {
        let huge = Shadow {
            blur: 400.0,
            ..Default::default()
        };
        for kind in [
            EffectKind::DropShadow(huge.clone()),
            EffectKind::InnerShadow(huge.clone()),
        ] {
            let fx = keyed_by_position([Effect::new(kind)]);
            assert_eq!(
                buffer_downscale(&fx, (8.0, 8.0)),
                1.0,
                "the layer under this shadow is still sharp"
            );
            assert_eq!(layer_blur_deviation(&fx), 0.0);
        }
        // And a stack holding both is bounded by the *layer* blur, not the shadow's.
        let fx = keyed_by_position([
            Effect::new(EffectKind::layer_blur(55.5)),
            Effect::new(EffectKind::DropShadow(huge)),
        ]);
        assert_eq!(layer_blur_deviation(&fx), deviation(55.5));
    }

    /// A hidden effect buys nothing, as with `Effect::escape`: an undrawn row
    /// cannot license losing resolution.
    #[test]
    fn a_hidden_blur_does_not_buy_a_downscale() {
        let fx = keyed_by_position([Effect {
            kind: EffectKind::layer_blur(55.5),
            visible: false,
            vars: Default::default(),
        }]);
        assert_eq!(buffer_downscale(&fx, (8.0, 8.0)), 1.0);
    }

    /// A noise after the last layer blur leaves grain sharp and buys no
    /// downscale; one before it is blurred with the layer and keeps it.
    #[test]
    fn a_noise_after_the_blur_takes_back_its_downscale() {
        let blur = || Effect::new(EffectKind::layer_blur(55.5));
        let noise = || Effect::new(EffectKind::Noise(mastik_core::Noise::default()));
        let after = keyed_by_position([blur(), noise()]);
        let before = keyed_by_position([noise(), blur()]);
        assert_eq!(buffer_downscale(&after, (8.0, 8.0)), 1.0);
        assert!(buffer_downscale(&before, (8.0, 8.0)) > 2.0);
    }

    /// A progressive blur licenses a downscale only as far as its sharper end.
    #[test]
    fn a_ramp_downscales_by_its_weaker_end() {
        let stack = keyed_by_position([Effect::new(EffectKind::LayerBlur {
            radius: 0.0,
            ramp: Some(BlurRamp::down(40.0)),
        })]);
        assert_eq!(buffer_downscale(&stack, (64.0, 64.0)), 1.0);
    }

    /// Whenever the buffer fits, `buffer_box_within` is `buffer_box` exactly.
    /// `budget` is a page count; reading it as the layer's own area would clamp
    /// here.
    #[test]
    fn an_escape_that_fits_inside_the_page_is_left_alone() {
        let page = kurbo::Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let ink = kurbo::Rect::new(100.0, 100.0, 500.0, 400.0);
        let escape = Insets::uniform(60.0);
        assert_eq!(
            buffer_box_within(ink, page, escape, kurbo::Affine::IDENTITY, 1920.0 * 1080.0),
            buffer_box(ink, page, escape, kurbo::Affine::IDENTITY),
        );
    }

    /// A layer that covers the page gives up its escape, never the page itself.
    /// The area assertion is what the budget is for; the cover assertion is the
    /// safety rule, since `t = 0` is the target itself.
    ///
    /// flip: `buffer_box_within` returning the bisection's `hi` rather than `lo` →
    /// fails at the area assertion.
    #[test]
    fn a_layer_covering_the_page_gives_up_its_escape_rather_than_the_gpu() {
        let page = kurbo::Rect::new(0.0, 0.0, 3520.0, 1980.0);
        let budget = 3520.0 * 1980.0;
        // The layer's ink is far bigger than the view, as at any deep zoom.
        let ink = kurbo::Rect::new(-40000.0, -40000.0, 40000.0, 40000.0);
        let got = buffer_box_within(
            ink,
            page,
            Insets::uniform(27.0),
            kurbo::Affine::scale(32.0),
            budget,
        );
        assert!(
            got.area() <= budget,
            "buffer is {}x{} = {} against a budget of {budget}",
            got.width(),
            got.height(),
            got.area()
        );
        assert!(
            got.contains_rect(page.intersect(ink)),
            "the visible part of the layer must still be in the buffer, got {got:?}"
        );
    }

    /// The clamp keeps as much escape as fits: with room for twice the target's
    /// area the buffer comes back close to the budget.
    ///
    /// flip: `buffer_box_within` returning `t = 0` on any overflow → passes the
    /// test above and fails at the `0.99 * budget` assertion.
    #[test]
    fn the_clamp_spends_the_whole_budget_it_is_given() {
        let page = kurbo::Rect::new(0.0, 0.0, 1000.0, 1000.0);
        let ink = kurbo::Rect::new(-9000.0, -9000.0, 9000.0, 9000.0);
        let budget = 2_000_000.0;
        let got = buffer_box_within(
            ink,
            page,
            Insets::uniform(500.0),
            kurbo::Affine::IDENTITY,
            budget,
        );
        assert!(got.area() <= budget, "{} over budget", got.area());
        assert!(
            got.area() > 0.99 * budget,
            "only {} of a {budget} budget was spent",
            got.area()
        );
    }

    /// A shadow cast onto the page from a layer past its right edge, under a turn
    /// and an uneven scale, keeps its whole silhouette in the buffer: the local
    /// offset `(0, 200)` lands 600 device pixels to the left.
    ///
    /// flip: `device_escape` scaling each inset by its axis's column norm → fails
    /// at the silhouette assertion.
    #[test]
    fn a_turned_unevenly_scaled_layer_casts_its_shadow_from_past_the_page() {
        let page = kurbo::Rect::new(0.0, 0.0, 1000.0, 1000.0);
        // A scale of 3 across a 90° turn: local y runs to device −x at 3×.
        let linear = kurbo::Affine::scale_non_uniform(3.0, 1.0)
            * kurbo::Affine::rotate(std::f64::consts::FRAC_PI_2);
        let shift = linear * kurbo::Point::new(0.0, 200.0);
        assert!((shift.x + 600.0).abs() < 1e-9 && shift.y.abs() < 1e-9);
        // A 100 × 100 layer, 300 × 100 on the device, right of the page.
        let silhouette = kurbo::Rect::new(1200.0, 400.0, 1500.0, 500.0);
        let ink = kurbo::Rect::new(500.0, 300.0, 1600.0, 600.0);
        let fx = keyed_by_position([Effect::new(EffectKind::DropShadow(Shadow {
            offset: Vec2::new(0.0, 200.0),
            blur: 4.0,
            spread: 0.0,
            color: Color::BLACK,
            blend: mastik_core::BlendMode::Normal,
        }))]);
        let got = buffer_box(ink, page, buffer_escape(&fx), linear);
        assert!(
            got.contains_rect(silhouette),
            "the silhouette {silhouette:?} must be in the buffer, got {got:?}"
        );
        // The axis-aligned control is the same box it always was.
        let still = buffer_box(ink, page, Insets::uniform(30.0), kurbo::Affine::scale(2.0));
        assert_eq!(still, ink.intersect(page.inflate(60.0, 60.0)));
    }
}
