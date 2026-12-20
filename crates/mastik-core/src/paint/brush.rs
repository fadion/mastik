//! The model's brush: a solid, a gradient, a picture, a pattern or a mesh, and
//! the gradient's stop rules.

use crate::image::{ImageId, ImageRef};
use serde::{Deserialize, Serialize};

/// The model's paint: a solid, a gradient, a picture, a pattern or a mesh gradient.
///
/// The first three variants have `peniko::Brush`'s names and payloads (the picture
/// over an [`ImageRef`] instead of pixels), so they serialise as peniko's did and
/// every saved document loads unchanged. A pattern and a mesh have no peniko
/// counterpart: the render boundary draws a pattern by walking its source and a
/// mesh as a picture of its patches (`mastik_render::color::brush_to_backend`).
///
/// The picture's arm is the large one: its adjustments carry four curves inline,
/// so `ImageAdjust` stays `Copy` for the panels that preview it every frame.
#[expect(
    clippy::large_enum_variant,
    reason = "boxing the picture would put an allocation on every image fill to \
              shrink the solid and gradient ones, and lose `ImageAdjust: Copy`"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Brush {
    Solid(peniko::Color),
    Gradient(GradientBrush),
    Image(ImageBrush),
    Pattern(crate::pattern::PatternPaint),
    Mesh(crate::mesh::MeshGradient),
}

impl Default for Brush {
    fn default() -> Self {
        Brush::Solid(peniko::Color::TRANSPARENT)
    }
}

impl From<peniko::Color> for Brush {
    fn from(c: peniko::Color) -> Self {
        Brush::Solid(c)
    }
}

impl From<GradientBrush> for Brush {
    fn from(g: GradientBrush) -> Self {
        Brush::Gradient(g)
    }
}

impl From<ImageBrush> for Brush {
    fn from(i: ImageBrush) -> Self {
        Brush::Image(i)
    }
}

impl From<crate::pattern::PatternPaint> for Brush {
    fn from(p: crate::pattern::PatternPaint) -> Self {
        Brush::Pattern(p)
    }
}

impl From<crate::mesh::MeshGradient> for Brush {
    fn from(m: crate::mesh::MeshGradient) -> Self {
        Brush::Mesh(m)
    }
}

impl Brush {
    /// Whether every number in the brush is finite (`OpError::NonFinite`).
    ///
    /// The paint half of invariant 8: everything `serde_json` would refuse to write.
    pub fn is_finite(&self) -> bool {
        fn color_ok(c: peniko::color::AlphaColor<peniko::color::Srgb>) -> bool {
            c.components.iter().all(|f| f.is_finite())
        }
        fn stops_ok(g: &peniko::Gradient) -> bool {
            g.stops
                .iter()
                .all(|s| s.offset.is_finite() && color_ok(s.color.to_alpha_color()))
        }
        match self {
            Brush::Solid(c) => color_ok(*c),
            Brush::Gradient(g) => {
                crate::limits::affine_is_finite(g.transform)
                    && gradient_kind_is_finite(&g.gradient)
                    && stops_ok(&g.gradient)
                    // `valid_opacity`, not `is_finite`: a finite out-of-range value
                    // would distort every stop and survive a round trip.
                    && crate::limits::valid_opacity(g.opacity)
            }
            Brush::Image(i) => i.sampler.alpha.is_finite() && i.image.is_finite(),
            Brush::Pattern(p) => p.is_valid(),
            Brush::Mesh(m) => m.is_valid(),
        }
    }

    /// Whether every backend and the SVG draw the brush alike: not a gradient
    /// with no stop, which a CPU raster paints black and the rest leave out, nor
    /// a radial one with a radius below 0.
    pub fn is_drawable(&self) -> bool {
        let Brush::Gradient(g) = self else {
            return true;
        };
        let radii = match g.gradient.kind {
            peniko::GradientKind::Radial(p) => p.start_radius >= 0.0 && p.end_radius >= 0.0,
            _ => true,
        };
        !g.gradient.stops.is_empty() && radii
    }

    /// The brush made drawable, for the loader: a gradient with no stop is a
    /// clear colour, as it was drawn, and a radius below 0 is held at 0.
    pub fn repaired_gradient(&self) -> Brush {
        match self {
            Brush::Gradient(g) if g.gradient.stops.is_empty() => {
                Brush::Solid(peniko::Color::TRANSPARENT)
            }
            Brush::Gradient(g) => {
                let mut g = g.clone();
                if let peniko::GradientKind::Radial(p) = &mut g.gradient.kind {
                    p.start_radius = p.start_radius.max(0.0);
                    p.end_radius = p.end_radius.max(0.0);
                }
                Brush::Gradient(g)
            }
            other => other.clone(),
        }
    }
}

/// The coordinates a gradient's own kind carries. Exhaustive with no wildcard, so
/// a new peniko kind stops the build here.
fn gradient_kind_is_finite(g: &peniko::Gradient) -> bool {
    match &g.kind {
        peniko::GradientKind::Linear(p) => [p.start.x, p.start.y, p.end.x, p.end.y]
            .iter()
            .all(|f| f.is_finite()),
        peniko::GradientKind::Radial(p) => {
            [
                p.start_center.x,
                p.start_center.y,
                p.end_center.x,
                p.end_center.y,
            ]
            .iter()
            .all(|f| f.is_finite())
                && p.start_radius.is_finite()
                && p.end_radius.is_finite()
        }
        peniko::GradientKind::Sweep(p) => {
            p.center.x.is_finite()
                && p.center.y.is_finite()
                && p.start_angle.is_finite()
                && p.end_angle.is_finite()
        }
    }
}

/// The image half of [`Brush`], for the call sites that build one.
pub type ImageBrush = peniko::ImageBrush<ImageRef>;

/// The gradient half of [`Brush`]: peniko's gradient, plus the affine that maps
/// the space it was authored in onto the shape's own.
///
/// **Why the model needs a transform peniko does not have**: a
/// `peniko::RadialGradientPosition` is two *circles*, but an elliptical gradient
/// is the ordinary case in real files, and an ellipse is a circle under a
/// non-uniform transform that both backends already take (§15 D412). It sits on
/// the brush rather than on [`crate::node::Fill`] since a `Stroke` carries a
/// `Brush` too.
///
/// **Wire-compatible by `#[serde(flatten)]`, which is load-bearing**: saved
/// gradients load unchanged
/// (`a_gradient_written_before_the_transform_existed_still_reads`). **Read through
/// [`GradientBrushWire`]**, which makes the stops monotonic
/// ([`make_stops_monotonic`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "GradientBrushWire")]
pub struct GradientBrush {
    /// The ramp, its kind and its geometry, in the space `transform` maps from.
    #[serde(flatten)]
    pub gradient: peniko::Gradient,
    /// Gradient space → the shape's local space. The identity for everything the
    /// app authors; non-identity comes from an import (`svg_in`'s
    /// `gradientTransform` and `objectBoundingBox` units) and rides along while
    /// stops are edited.
    ///
    /// A *similarity* is not stored here: a rotation or uniform scale is baked
    /// into the two circles, and only a squash survives as a transform.
    #[serde(default, skip_serializing_if = "is_identity")]
    pub transform: kurbo::Affine,
    /// The whole ramp's opacity, `0.0..=1.0`, multiplied over every stop's own
    /// alpha at paint time (§15 D767).
    ///
    /// **A field rather than a rewrite of the stops**: scaling every stop's alpha
    /// is not invertible through zero, so taking a `[1.0, 0.0]` fade to 0% and back
    /// came back flat and opaque. This matches the image brush, whose
    /// `peniko::ImageSampler::alpha` is a multiplier beside the pixels.
    ///
    /// Wire-compatible like `transform`: `default` plus `skip_serializing_if`, so
    /// saved gradients load unchanged and re-save byte-identical (invariant 9).
    ///
    /// **Clamped by its reader, not trusted from the file** (§15 D713):
    /// `Brush::is_finite` carries its range and `paint::alpha_of` clamps.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
}

/// A [`GradientBrush`] as read, before its stops are made monotonic. The same
/// keys and defaults as the brush.
#[derive(Deserialize)]
struct GradientBrushWire {
    #[serde(flatten)]
    gradient: peniko::Gradient,
    #[serde(default)]
    transform: kurbo::Affine,
    #[serde(default = "one")]
    opacity: f32,
}

impl From<GradientBrushWire> for GradientBrush {
    fn from(w: GradientBrushWire) -> Self {
        let mut gradient = w.gradient;
        make_stops_monotonic(&mut gradient.stops);
        Self {
            gradient,
            transform: w.transform,
            // Held to range: the operations refuse a value outside, so one kept
            // from a file would make every undo, paste and edit of its layer fail.
            opacity: w.opacity.clamp(0.0, 1.0),
        }
    }
}

/// Whether `t` is the identity, for `skip_serializing_if`.
fn is_identity(t: &kurbo::Affine) -> bool {
    *t == kurbo::Affine::IDENTITY
}

/// [`GradientBrush::opacity`]'s default — fully opaque, i.e. "the stops decide".
fn one() -> f32 {
    1.0
}

/// Whether `a` is fully opaque, for `skip_serializing_if`.
fn is_one(a: &f32) -> bool {
    *a == 1.0
}

/// Clamp a gradient's stop offsets up to the running maximum and down to 1, in
/// place.
///
/// **This is SVG's rule**: each offset must be at least the previous, and a
/// smaller one is corrected up. It is **not a sort**: `[0, 0.8, 0.2, 1]` clamps to
/// `[0, 0.8, 0.8, 1]` and sorts to `[0, 0.2, 0.8, 1]`, two different pictures.
///
/// A descending ramp collapses to the first stop's colour in the vello CPU
/// renderer; equal offsets, which this produces, are fine.
///
/// A sort is still right where the *user* is the author, so
/// `panels::paint::with_stops` keeps its `sort_by` (dragging a handle past its
/// neighbour means "put it there"); it only ever sees an already-ordered ramp.
pub fn make_stops_monotonic(stops: &mut [peniko::ColorStop]) {
    // Start at 0, not the first stop's offset: a ramp is defined on `0..=1`, so a
    // negative offset can only come from a hand-edited file.
    let mut hi = 0.0f32;
    for s in stops {
        s.offset = monotonic_offset(&mut hi, s.offset);
    }
}

/// [`make_stops_monotonic`]'s rule as one step, for a caller whose stops are not
/// [`peniko::ColorStop`]s (§15 D564).
///
/// Shared with the app's gradient chips (`ui::paint_ramp`), which would otherwise
/// hold a second copy of the rule and paint a descending ramp mirrored.
///
/// `hi` is the running maximum and is updated; the return is the offset to use,
/// held to `1` at most: past it vello's GPU ramp mixes on, its CPU ramp refuses
/// the gradient and SVG clamps, three pictures. `NaN` takes the running maximum
/// (`f32::max` answers the non-NaN operand) so the ramp stays readable; it should
/// never arrive (`Brush::is_finite`) and both callers are drawing.
pub fn monotonic_offset(hi: &mut f32, offset: f32) -> f32 {
    *hi = hi.max(offset).min(1.0);
    *hi
}

/// How far [`mix_in_srgb`]'s sRGB line may stray from the true mix at a probe
/// before the piece is halved: half an 8-bit level, so the whole ramp stays
/// within one (`mixing_in_srgb_stays_within_a_level`).
const MIX_TOLERANCE: f32 = 0.5 / 255.0;

/// How many times [`mix_in_srgb`] may halve one span: at most 256 pieces, which
/// only a span crossing the gamut's edge needs.
const MIX_MAX_DEPTH: u32 = 8;

/// `g` restated as sRGB stops close enough together that mixing them in sRGB draws
/// the ramp its own space mixes, and its space set to sRGB. Its stops are made
/// monotonic first. Unchanged but for that when it already mixes in sRGB.
///
/// For every reader that only mixes in sRGB: vello's GPU ramp, SVG 1.1 and the
/// design-file writers. Doing it for the CPU backend too keeps the PNG and the canvas
/// one picture.
pub fn mix_in_srgb(g: &mut peniko::Gradient) {
    use peniko::color::{ColorSpaceTag, DynamicColor};
    make_stops_monotonic(&mut g.stops);
    if g.interpolation_cs == ColorSpaceTag::Srgb {
        return;
    }
    let premultiplied =
        g.interpolation_alpha_space == peniko::InterpolationAlphaSpace::Premultiplied;
    let in_srgb = |c: DynamicColor| {
        let mut c = c.convert(ColorSpaceTag::Srgb);
        // A mix of two sRGB colours can leave the sRGB gamut in Oklab.
        for v in &mut c.components {
            *v = v.clamp(0.0, 1.0);
        }
        c
    };
    // Both renderers mix sRGB stops premultiplied, so the error is measured there.
    let pre = |c: DynamicColor| {
        c.to_alpha_color::<peniko::color::Srgb>()
            .premultiply()
            .components
    };
    let mut out: Vec<peniko::ColorStop> = Vec::new();
    for pair in g.stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (cs, hue) = (g.interpolation_cs, g.hue_direction);
        let mix: Box<dyn Fn(f32) -> DynamicColor> = if premultiplied {
            let m = a.color.interpolate(b.color, cs, hue);
            Box::new(move |t| in_srgb(m.eval(t)))
        } else {
            let m = a.color.interpolate_unpremultiplied(b.color, cs, hue);
            Box::new(move |t| in_srgb(m.eval(t)))
        };
        out.push(peniko::ColorStop {
            offset: a.offset,
            color: mix(0.0),
        });
        // A hard stop (two at one offset) needs its two ends, not pieces between.
        if b.offset <= a.offset {
            continue;
        }
        // Halve a piece while the straight sRGB line across it misses the mix at
        // any of three probes; the pieces come out in order, left first.
        let mut todo = vec![(0.0f32, 1.0f32, 0u32)];
        while let Some((t0, t1, depth)) = todo.pop() {
            let (c0, c1) = (pre(mix(t0)), pre(mix(t1)));
            let off = (1..4).any(|k| {
                let u = k as f32 / 4.0;
                let want = pre(mix(t0 + (t1 - t0) * u));
                (0..4).any(|ch| (c0[ch] + (c1[ch] - c0[ch]) * u - want[ch]).abs() > MIX_TOLERANCE)
            });
            if off && depth < MIX_MAX_DEPTH {
                let mid = (t0 + t1) / 2.0;
                todo.push((mid, t1, depth + 1));
                todo.push((t0, mid, depth + 1));
            } else if t1 < 1.0 {
                out.push(peniko::ColorStop {
                    offset: a.offset + (b.offset - a.offset) * t1,
                    color: mix(t1),
                });
            }
        }
    }
    if let Some(last) = g.stops.last() {
        out.push(peniko::ColorStop {
            offset: last.offset,
            color: in_srgb(last.color),
        });
    }
    g.stops = out.as_slice().into();
    g.interpolation_cs = ColorSpaceTag::Srgb;
}

/// The colour gradient `g` draws at offset `t`, mixed as the renderers mix it:
/// in its interpolation space and hue direction, premultiplied when its alpha
/// space says so. What a stop added at `t` takes so the ramp does not change.
pub fn ramp_at(g: &peniko::Gradient, t: f32) -> peniko::Color {
    use peniko::color::{ColorSpaceTag, DynamicColor};
    let srgb = |c: DynamicColor| {
        let mut c = c.convert(ColorSpaceTag::Srgb);
        for v in &mut c.components {
            *v = v.clamp(0.0, 1.0);
        }
        c.to_alpha_color::<peniko::color::Srgb>()
    };
    let mut stops = g.stops.to_vec();
    make_stops_monotonic(&mut stops);
    // No stop draws nothing, as every backend draws it.
    let (Some(first), Some(last)) = (stops.first().copied(), stops.last().copied()) else {
        return peniko::Color::TRANSPARENT;
    };
    if t <= first.offset {
        return srgb(first.color);
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.offset {
            let span = b.offset - a.offset;
            let f = if span > f32::EPSILON {
                (t - a.offset) / span
            } else {
                0.0
            };
            let (cs, hue) = (g.interpolation_cs, g.hue_direction);
            let c = match g.interpolation_alpha_space {
                peniko::InterpolationAlphaSpace::Premultiplied => {
                    a.color.interpolate(b.color, cs, hue).eval(f)
                }
                _ => a
                    .color
                    .interpolate_unpremultiplied(b.color, cs, hue)
                    .eval(f),
            };
            return srgb(c);
        }
    }
    srgb(last.color)
}

impl From<peniko::Gradient> for GradientBrush {
    /// A gradient authored in the shape's own space, which is every gradient the
    /// app itself makes.
    fn from(gradient: peniko::Gradient) -> Self {
        Self {
            gradient,
            transform: kurbo::Affine::IDENTITY,
            // Opaque: the stops carry their own alpha.
            opacity: 1.0,
        }
    }
}

/// A brush showing `id` with the default sampling.
pub fn image_brush(id: ImageId) -> Brush {
    Brush::Image(ImageBrush {
        image: ImageRef::new(id),
        sampler: peniko::ImageSampler::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ramp with no stop reads clear, as every backend draws it.
    /// flip: `ramp_at` answering black for no stop → fails at "clear".
    #[test]
    fn an_empty_ramp_reads_clear() {
        let g = peniko::Gradient::new_linear((0.0, 0.0), (10.0, 0.0));
        assert!(g.stops.is_empty(), "fixture: no stop");
        assert_eq!(ramp_at(&g, 0.5), peniko::Color::TRANSPARENT, "clear");
    }
}
