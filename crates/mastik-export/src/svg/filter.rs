//! Effect stacks as `<filter>` graphs: their ids, the regions they paint in,
//! and the primitives each effect is written as.

use super::*;

/// The effect stack's filter id (§5.3a): one per node, the stack being one graph.
pub(super) fn effect_id(node: NodeId) -> String {
    format!("fx-{}", node.to_wire().replace(':', "_"))
}

/// The box a node's effect filter may paint in, in the wrapper's user space (the
/// node's parent's, see [`origin_outer`]).
///
/// SVG's default region clips any shadow reaching past a tenth of the layer, so it
/// is written from [`Resolved::ink_bounds`], padded by [`working_pad`].
pub(super) fn effect_region(
    res: &Resolved,
    id: NodeId,
    transform: Affine,
    effects: &[Keyed<Effect>],
) -> Option<Rect> {
    // `None` drops the filter and keeps the artwork, like `ScenePainter::push_effect_layer`.
    Some(ink_in(res, id, id, transform)? + Insets::uniform(working_pad(effects, transform)))
}

/// `ink_of`'s ink box in the space `outer` maps `frame`'s local space into, the
/// base of every region this writer emits.
///
/// `None` where `frame` is scaled flat: its inverse is `NaN`s, and an unparseable
/// region means the referencing element is not rendered.
pub(super) fn ink_in(res: &Resolved, ink_of: NodeId, frame: NodeId, outer: Affine) -> Option<Rect> {
    let ink = res.ink_bounds(ink_of)?;
    let world = res.world_transform(frame)?;
    if !mastik_core::build::affine_is_invertible(world) {
        return None;
    }
    Some((outer * world.inverse()).transform_rect_bbox(ink))
}

/// `r` as the ` x y width height` attributes of a region or a `<rect>`.
pub(super) fn region_attrs(r: Rect) -> String {
    format!(
        r#" x="{}" y="{}" width="{}" height="{}""#,
        fmt(r.x0),
        fmt(r.y0),
        fmt(r.width()),
        fmt(r.height()),
    )
}

/// How far outside the layer this stack's inner shadows and sharpens must be able
/// to look. `EffectKind::escape` is `ZERO` for both, but an inner shadow is cast
/// from everything outside the layer and SVG makes results outside the region
/// transparent, so a region at the ink bounds draws nothing. A sharpen's blur at
/// a region that ends on the layer's edge rings far harder in `resvg` than on the
/// canvas; the pad adds no ink, since the composite clamps alpha below zero away.
///
/// Uniform and generous on purpose: too small silently crops, and the final
/// `feComposite operator="in"` confines an inner shadow. `0.0` with neither.
/// The offset counts as written, through `space` (see [`effect_def`]), which a
/// lean stretches past its layer-space length.
pub(super) fn working_pad(effects: &[Keyed<Effect>], space: Affine) -> f64 {
    effects
        .iter()
        .filter(|e| e.visible)
        .filter_map(|e| match &e.kind {
            EffectKind::InnerShadow(s) => Some(
                mastik_core::effect::reach(s.blur)
                    + s.spread.abs()
                    + offset_in(space, s.offset).hypot(),
            ),
            EffectKind::Sharpen { amount, radius } if *amount > 0.0 && *radius > 0.0 => {
                Some(mastik_core::effect::reach(*radius))
            }
            _ => None,
        })
        .fold(0.0, f64::max)
}

/// A shadow's layer-space `offset` through `space`'s linear part, as the filter
/// writes it: it turns, mirrors and leans with the layer.
pub(super) fn offset_in(space: Affine, offset: Vec2) -> Vec2 {
    let [a, b, c, d, _, _] = space.as_coeffs();
    Vec2::new(a * offset.x + c * offset.y, b * offset.x + d * offset.y)
}

/// How many blurred copies [`ramp_graph`] draws a progressive blur from.
pub(super) const RAMP_COPIES: usize = 3;

/// Whether a ramp laid on the box runs anywhere: its ends apart, by the
/// tolerance `BlurRamp::radius_at` and the renderers read a ramp with, under
/// which every place is at the start.
pub(super) fn ramp_runs(ramp: &mastik_core::BlurRamp) -> bool {
    let len2 = (ramp.to - ramp.from).hypot2();
    len2 > 1e-24 && len2.is_finite()
}

/// A progressive layer blur as SVG can draw it, writing `result`: the layer
/// blurred at [`RAMP_COPIES`] radii from the start to the end, each kept where a
/// gradient mask says it is the nearest step, and the copies added up. SVG has
/// no variable blur, so between the steps this is a mix of two blurs where the
/// canvas draws one of the radius between: an approximation, reported.
///
/// The masks are `feImage`s of a gradient laid on the ramp's ends, which are in
/// the layer's own space ([`mastik_core::effect::ramps_on_box`]) and reach the
/// filter's through `space`, as the gradient's transform.
pub(super) fn ramp_graph(
    out: &mut String,
    graphic: &str,
    start: f64,
    ramp: &mastik_core::BlurRamp,
    region: Rect,
    space: Affine,
    result: &str,
) {
    let last = (RAMP_COPIES - 1) as f64;
    // Enough stops that the ease's curve survives a gradient's straight pieces.
    const STOPS: usize = 9;
    for k in 0..RAMP_COPIES {
        let radius = start + (ramp.end - start) * k as f64 / last;
        let stops: String = (0..STOPS)
            .map(|i| {
                let t = i as f64 / (STOPS - 1) as f64;
                let at = ramp.ease.at(t) * last;
                let weight = (1.0 - (at - k as f64).abs()).max(0.0);
                format!(
                    "<stop offset='{}' stop-color='white' stop-opacity='{}'/>",
                    fmt_unit(t),
                    fmt_unit(weight)
                )
            })
            .collect();
        let [a, b, c, d, e, f] = space.as_coeffs().map(fmt_unit);
        let image = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='{} {} {} {}' \
             width='{}' height='{}' preserveAspectRatio='none'><linearGradient id='g' \
             gradientUnits='userSpaceOnUse' x1='{}' y1='{}' x2='{}' y2='{}' \
             gradientTransform='matrix({a} {b} {c} {d} {e} {f})'>{stops}</linearGradient>\
             <rect x='{}' y='{}' width='{}' height='{}' fill='url(#g)'/></svg>",
            fmt(region.x0),
            fmt(region.y0),
            fmt(region.width()),
            fmt(region.height()),
            fmt(region.width()),
            fmt(region.height()),
            fmt(ramp.from.x),
            fmt(ramp.from.y),
            fmt(ramp.to.x),
            fmt(ramp.to.y),
            fmt(region.x0),
            fmt(region.y0),
            fmt(region.width()),
            fmt(region.height()),
        );
        let href = image
            .replace('%', "%25")
            .replace('#', "%23")
            .replace('<', "%3C")
            .replace('>', "%3E");
        let _ = writeln!(
            out,
            "      <feGaussianBlur in=\"{graphic}\" stdDeviation=\"{}\" result=\"{result}b{k}\"/>",
            fmt(mastik_core::effect::deviation(radius)),
        );
        let _ = writeln!(
            out,
            "      <feImage href=\"data:image/svg+xml,{href}\" x=\"{}\" y=\"{}\" width=\"{}\" \
             height=\"{}\" preserveAspectRatio=\"none\" result=\"{result}m{k}\"/>",
            fmt(region.x0),
            fmt(region.y0),
            fmt(region.width()),
            fmt(region.height()),
        );
        let kept = match k {
            0 => result.to_string(),
            _ => format!("{result}k{k}"),
        };
        let _ = writeln!(
            out,
            "      <feComposite in=\"{result}b{k}\" in2=\"{result}m{k}\" operator=\"in\" \
             result=\"{kept}\"/>"
        );
        if k > 0 {
            let _ = writeln!(
                out,
                "      <feComposite in=\"{result}\" in2=\"{kept}\" operator=\"arithmetic\" \
                 k1=\"0\" k2=\"1\" k3=\"1\" k4=\"0\" result=\"{result}\"/>"
            );
        }
    }
}

/// A sharpen's amount as [`effect_def`] writes it, rounded to the export's finest
/// precision.
pub(super) fn sharpen_written(amount: f64) -> f64 {
    let unit = 10f64.powi(i32::from(mastik_core::export::MAX_PRECISION));
    (amount * unit).round() / unit
}

/// The `<filter>` for one node's effect stack.
///
/// Two stages, as `mastik_render::effects::run`: the layer's own appearance, then
/// every shadow cast from that. `color-interpolation-filters="sRGB"` is mandatory;
/// the `linearRGB` default would differ from the canvas.
///
/// `space` maps the layer's own space into the filter's; its linear part carries
/// each shadow's offset, which turns with the layer as on the canvas.
pub(super) fn effect_def(
    name: &str,
    effects: &[Keyed<Effect>],
    region: Rect,
    space: Affine,
) -> String {
    let mut out = format!(
        "    <filter id=\"{name}\" filterUnits=\"userSpaceOnUse\" \
         color-interpolation-filters=\"sRGB\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\">\n",
        fmt(region.x0),
        fmt(region.y0),
        fmt(region.width()),
        fmt(region.height()),
    );
    // Stage one: what the layer itself looks like, every texture first.
    let mut graphic = "SourceGraphic".to_string();
    for (n, e) in effects.iter().enumerate() {
        if let EffectKind::Texture(t) = &e.kind
            && e.visible
            && t.has_ink()
        {
            let r = format!("fx{n}");
            texture_graph(&mut out, &graphic, t, &r);
            graphic = r;
        }
    }
    for (n, e) in effects.iter().enumerate() {
        if !e.visible {
            continue;
        }
        let r = format!("fx{n}");
        match &e.kind {
            EffectKind::Filters(f) if !f.is_neutral() => {
                let values = mastik_render::effects::filter_matrix(f)
                    .iter()
                    .map(|v| fmt_unit(*v as f64))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = writeln!(
                    out,
                    "      <feColorMatrix in=\"{graphic}\" type=\"matrix\" values=\"{values}\" result=\"{r}\"/>"
                );
                graphic = r;
            }
            // A ramp whose ends coincide is even at its start, as the renderers
            // read it, where a degenerate gradient would weigh every copy by its
            // last stop.
            EffectKind::LayerBlur {
                radius,
                ramp: Some(ramp),
            } if e.kind.is_progressive() && ramp_runs(ramp) => {
                ramp_graph(&mut out, &graphic, *radius, ramp, region, space, &r);
                graphic = r;
            }
            EffectKind::LayerBlur { radius, .. } if *radius > 0.0 => {
                let _ = writeln!(
                    out,
                    "      <feGaussianBlur in=\"{graphic}\" stdDeviation=\"{}\" result=\"{r}\"/>",
                    fmt(mastik_core::effect::deviation(*radius)),
                );
                graphic = r;
            }
            // `effects::sharpen`'s unsharp mask: `k2·layer + k3·blur`, which
            // `feComposite` clamps as the renderers do. The amount is rounded to
            // four places once and both coefficients written from it, so they sum
            // to exactly 1, the shape `svg_in::sharpen_amount` reads back; `1 + a`
            // and `−a` rounded apart need not. An amount that rounds to 0 is left
            // out: the reader refuses a zero `k3`, and with it the whole stack.
            EffectKind::Sharpen { amount, radius }
                if *radius > 0.0 && sharpen_written(*amount) > 0.0 =>
            {
                let amount = &sharpen_written(*amount);
                let _ = writeln!(
                    out,
                    "      <feGaussianBlur in=\"{graphic}\" stdDeviation=\"{}\" result=\"{r}b\"/>",
                    fmt(mastik_core::effect::deviation(*radius)),
                );
                let _ = writeln!(
                    out,
                    "      <feComposite in=\"{graphic}\" in2=\"{r}b\" operator=\"arithmetic\" \
                     k1=\"0\" k2=\"{}\" k3=\"{}\" k4=\"0\" result=\"{r}\"/>",
                    fmt_unit(1.0 + amount),
                    fmt_unit(-amount),
                );
                graphic = r;
            }
            EffectKind::Noise(n) if n.has_ink() => {
                noise_graph(&mut out, &graphic, n, &r);
                graphic = r;
            }
            _ => {}
        }
    }

    // Stage two: the shadows, every one of them cast from `graphic`.
    let mut behind: Vec<String> = Vec::new();
    let mut over: Vec<String> = Vec::new();
    for (n, e) in effects.iter().enumerate() {
        if !e.visible {
            continue;
        }
        let (s, inner) = match &e.kind {
            EffectKind::DropShadow(s) => (s, false),
            EffectKind::InnerShadow(s) => (s, true),
            _ => continue,
        };
        if s.color.components[3] <= 0.0 {
            continue;
        }
        let r = shadow_graph(&mut out, &graphic, s, offset_in(space, s.offset), n, inner);
        if inner { &mut over } else { &mut behind }.push(r);
    }

    if behind.is_empty() && over.is_empty() {
        // A filter with no primitives renders the element as nothing, so a stack
        // whose every entry was skipped would erase the layer; a bare `feOffset`
        // is the shortest "unchanged".
        if graphic == "SourceGraphic" {
            out.push_str("      <feOffset/>\n");
        }
    } else {
        // Bottom to top: drop shadows, the layer, inner shadows — each group in
        // panel order.
        out.push_str("      <feMerge>\n");
        for r in behind.iter().chain(std::iter::once(&graphic)).chain(&over) {
            let _ = writeln!(out, "        <feMergeNode in=\"{r}\"/>");
        }
        out.push_str("      </feMerge>\n");
    }
    out.push_str("    </filter>\n");
    out
}

/// `effects::noise` as primitives over `graphic`, its result named `r`.
///
/// `feTurbulence`; a matrix stretching each channel about mid-grey into an
/// opaque `u`, as `Noise::shade` does; from `u`, the colour laid on (`n`, `u`
/// itself for a multicolour noise) and how much of it shows (`m`'s alpha), cut
/// by the density floor on the turbulence's own alpha. Then the opaque colour
/// blended over the layer and cut to it, mixed with the layer by `m` as `in` and
/// `out` composites summed.
pub(super) fn noise_graph(out: &mut String, graphic: &str, n: &mastik_core::Noise, r: &str) {
    let n = n.clamped();
    out.push_str(&turbulence(
        n.base_frequency(),
        mastik_core::noise::NOISE_OCTAVES,
        n.seed,
        &format!("{r}t"),
    ));
    let k = f64::from(mastik_core::noise::NOISE_CONTRAST);
    let (k, c) = (fmt_unit(k), fmt_unit(0.5 - 0.5 * k));
    let mut matrix = |input: &str, values: String, result: &str| {
        let _ = writeln!(
            out,
            "      <feColorMatrix in=\"{input}\" type=\"matrix\" values=\"{values}\" result=\"{result}\"/>"
        );
    };
    matrix(
        &format!("{r}t"),
        format!("{k} 0 0 0 {c}  0 {k} 0 0 {c}  0 0 {k} 0 {c}  0 0 0 0 1"),
        &format!("{r}u"),
    );
    let colour = match n.multi {
        true => {
            matrix(
                &format!("{r}u"),
                format!(
                    "0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 0 {}",
                    fmt_unit(n.opacity)
                ),
                &format!("{r}m"),
            );
            format!("{r}u")
        }
        false => {
            let [from, to] = n.colors.map(|c| c.components.map(f64::from));
            let row =
                |i: usize| format!("{} 0 0 0 {}", fmt_unit(to[i] - from[i]), fmt_unit(from[i]));
            matrix(
                &format!("{r}u"),
                format!("{}  {}  {}  0 0 0 0 1", row(0), row(1), row(2)),
                &format!("{r}n"),
            );
            matrix(
                &format!("{r}u"),
                format!("0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  {}", row(3)),
                &format!("{r}m"),
            );
            format!("{r}n")
        }
    };
    let mut strength = format!("{r}m");
    if let Some(floor) = n.density_floor() {
        // A step on the turbulence's alpha: 1 from the floor's level up, 0 below.
        let slope = mastik_core::noise::DENSITY_SLOPE;
        let edge = (f64::from(floor) - 0.5) / 255.0;
        let _ = writeln!(
            out,
            "      <feComponentTransfer in=\"{r}t\" result=\"{r}g\">\n        \
             <feFuncA type=\"linear\" slope=\"{}\" intercept=\"{}\"/>\n      \
             </feComponentTransfer>",
            fmt(slope),
            fmt_fixed(-slope * edge, 4),
        );
        let _ = writeln!(
            out,
            "      <feComposite in=\"{r}m\" in2=\"{r}g\" operator=\"in\" result=\"{r}k\"/>"
        );
        strength = format!("{r}k");
    }
    let _ = writeln!(
        out,
        "      <feBlend in=\"{colour}\" in2=\"{graphic}\" mode=\"{}\" result=\"{r}b\"/>\n      \
         <feComposite in=\"{r}b\" in2=\"{graphic}\" operator=\"in\" result=\"{r}c\"/>\n      \
         <feComposite in=\"{r}c\" in2=\"{strength}\" operator=\"in\" result=\"{r}x\"/>\n      \
         <feComposite in=\"{graphic}\" in2=\"{strength}\" operator=\"out\" result=\"{r}y\"/>\n      \
         <feComposite in=\"{r}x\" in2=\"{r}y\" operator=\"arithmetic\" \
         k1=\"0\" k2=\"1\" k3=\"1\" k4=\"0\" result=\"{r}\"/>",
        n.blend.css(),
    );
}

/// `effects::texture` as primitives over `graphic`, its result named `r`:
/// `feTurbulence` read by `feDisplacementMap`, red across and green down. The
/// filter's `sRGB` interpolation keeps the map's levels as the backends read them.
pub(super) fn texture_graph(out: &mut String, graphic: &str, t: &mastik_core::Texture, r: &str) {
    let t = t.clamped();
    out.push_str(&turbulence(
        t.base_frequency(),
        u32::from(t.detail),
        t.seed,
        &format!("{r}t"),
    ));
    let _ = writeln!(
        out,
        "      <feDisplacementMap in=\"{graphic}\" in2=\"{r}t\" scale=\"{}\" \
         xChannelSelector=\"R\" yChannelSelector=\"G\" result=\"{r}\"/>",
        fmt(t.scale()),
    );
}

/// Whether `effects` holds a visible noise or texture, whose grain lives in the
/// layer's own space: its filter is then written inside the layer's transform
/// rather than in the parent's space every other stack is written in.
pub(super) fn grained(effects: &[Keyed<Effect>]) -> bool {
    noised(effects) || textured(effects)
}

/// Whether `effects` holds a visible noise.
pub(super) fn noised(effects: &[Keyed<Effect>]) -> bool {
    effects
        .iter()
        .any(|e| e.visible && matches!(&e.kind, EffectKind::Noise(n) if n.has_ink()))
}

/// Whether `effects` holds a visible texture.
pub(super) fn textured(effects: &[Keyed<Effect>]) -> bool {
    effects
        .iter()
        .any(|e| e.visible && matches!(&e.kind, EffectKind::Texture(t) if t.has_ink()))
}

/// One fractal `<feTurbulence>` primitive named `result`, its base frequencies at
/// nine places: they multiply every coordinate the noise is read at, so four
/// would move a large layer's noise by a visible fraction of a cell.
pub(super) fn turbulence(freq: (f64, f64), octaves: u32, seed: i32, result: &str) -> String {
    let f = |v: f64| fmt_fixed(v, 9);
    let freq = match freq.0 == freq.1 {
        true => f(freq.0),
        false => format!("{} {}", f(freq.0), f(freq.1)),
    };
    format!(
        "      <feTurbulence type=\"fractalNoise\" baseFrequency=\"{freq}\" \
         numOctaves=\"{octaves}\" seed=\"{seed}\" result=\"{result}\"/>\n",
    )
}

/// The primitives for one shadow, returning its result's name; `offset` is the
/// shadow's offset in the filter's space. An inner shadow inverts the silhouette
/// and clips the result back into the layer's alpha.
pub(super) fn shadow_graph(
    out: &mut String,
    graphic: &str,
    s: &Shadow,
    offset: Vec2,
    n: usize,
    inner: bool,
) -> String {
    let a = format!("fxa{n}");
    let t = format!("fxt{n}");
    // The layer's alpha as a black silhouette — `SourceAlpha`, but from `graphic`
    // since earlier effects may have changed the layer.
    let _ = writeln!(
        out,
        "      <feColorMatrix in=\"{graphic}\" type=\"matrix\" \
         values=\"0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0\" result=\"{a}\"/>"
    );
    let mut src = a.clone();
    if inner {
        // Everything *outside* the layer, which is what an inner shadow casts
        // from. `tableValues="1 0"` is alpha inverted.
        let _ = writeln!(
            out,
            "      <feComponentTransfer in=\"{src}\" result=\"{t}\">\n        \
             <feFuncA type=\"table\" tableValues=\"1 0\"/>\n      </feComponentTransfer>"
        );
        src = t.clone();
    }
    if s.spread != 0.0 {
        // `feMorphology` is a square kernel, so a large spread on a curved shape
        // comes out slightly boxier than on the canvas; it is SVG's only spread
        // primitive, and dropping spread would get the size visibly wrong.
        let op = if (s.spread > 0.0) != inner {
            "dilate"
        } else {
            "erode"
        };
        let m = format!("fxm{n}");
        let _ = writeln!(
            out,
            "      <feMorphology in=\"{src}\" operator=\"{op}\" radius=\"{}\" result=\"{m}\"/>",
            fmt(s.spread.abs()),
        );
        src = m;
    }
    let o = format!("fxo{n}");
    let _ = writeln!(
        out,
        "      <feOffset in=\"{src}\" dx=\"{}\" dy=\"{}\" result=\"{o}\"/>",
        fmt(offset.x),
        fmt(offset.y),
    );
    let mut shape = o;
    if s.blur > 0.0 {
        let b = format!("fxb{n}");
        let _ = writeln!(
            out,
            "      <feGaussianBlur in=\"{shape}\" stdDeviation=\"{}\" result=\"{b}\"/>",
            fmt(mastik_core::effect::deviation(s.blur)),
        );
        shape = b;
    }
    // Colour it: flood the region, cut to the silhouette. `feDropShadow` has no
    // spread and cannot read from `graphic`.
    let f = format!("fxf{n}");
    let c = format!("fxc{n}");
    let _ = writeln!(
        out,
        "      <feFlood flood-color=\"{}\" flood-opacity=\"{}\" result=\"{f}\"/>",
        hex(s.color),
        fmt_unit(s.color.components[3] as f64),
    );
    let _ = writeln!(
        out,
        "      <feComposite in=\"{f}\" in2=\"{shape}\" operator=\"in\" result=\"{c}\"/>"
    );
    if inner {
        // Confine it to the layer, or the inverted silhouette paints outside it.
        let k = format!("fxk{n}");
        let _ = writeln!(
            out,
            "      <feComposite in=\"{c}\" in2=\"{a}\" operator=\"in\" result=\"{k}\"/>"
        );
        k
    } else {
        c
    }
}
