//! Filters: a `<filter>` read as an effect stack — blurs, the sharpen pair, drop
//! and inner shadows — or refused whole.

use super::*;

/// The filter shapes this model can hold, read out of a `<filter>` element.
///
/// Read: a lone `<feGaussianBlur>`, a lone `<feDropShadow>`, the sharpen pair
/// ([`sharpen_amount`]), and the shadow chain that `mastik_export::svg::shadow_graph`
/// emits. [`crate::effect::EffectKind::Filters`]
/// cannot be read back: its `feColorMatrix` does not determine the brightness and
/// contrast that made it. A filter is all or nothing, since a half-read one is wrong
/// silently.
pub(super) struct FilterRead {
    /// In document order, which is stack order, so nothing is sorted.
    pub(super) effects: Vec<crate::effect::Effect>,
    /// Some `stdDeviation` named two unequal numbers; the isotropic mean is used.
    pub(super) uneven: bool,
}

/// The filter region is not modelled and deliberately not reported.
///
/// Every `<filter>` clips to a region and [`crate::effect::EffectKind::LayerBlur`] has
/// none, but regions are nearly always generated to fit the blur, and a naive
/// comparison gives false positives. Judging an authored region needs the shape's
/// bounds, which `chrome` lacks.
const _FILTER_REGION_IS_NOT_MODELLED: () = ();

/// A `<filter>` as an effect stack, or `None` for anything this cannot hold.
///
/// A linear walk in document order: producers emit primitives in the order they
/// compose, so no topological sort; a file naming its results out of order is
/// refused, not misread. `current` is the referencing element's `color`, for
/// `flood_color`'s `currentColor`.
pub(super) fn effects_of<'a>(
    def: roxmltree::Node<'a, '_>,
    css: &Css<'a>,
    current: Color,
) -> Option<FilterRead> {
    // `objectBoundingBox` makes `stdDeviation` a fraction; refuse without the bounds.
    if def.attribute("primitiveUnits") == Some("objectBoundingBox") {
        return None;
    }
    let prims: Vec<_> = def.children().filter(roxmltree::Node::is_element).collect();
    if prims.is_empty() {
        return None;
    }
    let mut out = FilterRead {
        effects: Vec::new(),
        uneven: false,
    };
    // What an `feMerge` is checked against: a shadow read, and a blur of the
    // drawing read.
    let (mut shadowed, mut blurred) = (false, false);
    let mut i = 0;
    while i < prims.len() {
        let p = prims[i];
        shadowed |= starts_shadow(p) || p.has_tag_name("feDropShadow");
        if starts_shadow(p) {
            let (shadow, inner, next) = shadow_chain(&prims, i, css, current, &mut out.uneven)?;
            out.effects.push(crate::effect::Effect::new(if inner {
                crate::effect::EffectKind::InnerShadow(shadow)
            } else {
                crate::effect::EffectKind::DropShadow(shadow)
            }));
            i = next;
        } else if p.has_tag_name("feDropShadow") {
            // The SVG primitive has no spread, so the model's is zero.
            let (dev, uneven) = deviation_of(p.attribute("stdDeviation").unwrap_or("2"))?;
            out.uneven |= uneven;
            out.effects.push(crate::effect::Effect::new(
                crate::effect::EffectKind::DropShadow(crate::effect::Shadow {
                    offset: kurbo::Vec2::new(
                        p.attribute("dx").and_then(parse_len).unwrap_or(2.0),
                        p.attribute("dy").and_then(parse_len).unwrap_or(2.0),
                    ),
                    blur: dev / crate::effect::BLUR_DEVIATION,
                    spread: 0.0,
                    color: flood_color(p, css, current)?,
                    blend: crate::BlendMode::Normal,
                }),
            ));
            i += 1;
        } else if p.has_tag_name("feGaussianBlur") {
            // A shadow's blur was consumed by `shadow_chain`; this one blurs the drawing.
            let (dev, uneven) = deviation_of(p.attribute("stdDeviation")?)?;
            out.uneven |= uneven;
            blurred |= dev > 0.0;
            if let Some(amount) = prims.get(i + 1).and_then(|c| sharpen_amount(p, *c))
                && dev > 0.0
            {
                out.effects.push(crate::effect::Effect::new(
                    crate::effect::EffectKind::Sharpen {
                        amount,
                        radius: dev / crate::effect::BLUR_DEVIATION,
                    },
                ));
                i += 2;
                continue;
            }
            // A zero deviation is the identity, not a skip.
            if dev > 0.0 {
                out.effects.push(crate::effect::Effect::new(
                    crate::effect::EffectKind::layer_blur(dev / crate::effect::BLUR_DEVIATION),
                ));
            }
            i += 1;
        } else if p.has_tag_name("feOffset")
            && p.attribute("dx").is_none()
            && p.attribute("dy").is_none()
        {
            // The writer emits a bare `<feOffset/>` for an all-neutral stack, since a
            // filter with no primitives renders nothing.
            i += 1;
        } else if p.has_tag_name("feMerge") {
            // Assembly, not an effect: its inputs were read already. Only the
            // writer's merge is: one stacking shadows with the drawing as the
            // stack left it. A merge with no shadow, or one laying the unblurred
            // source beside a blur (a glow), would read as a blurred layer.
            let source = p
                .children()
                .filter(|n| n.has_tag_name("feMergeNode"))
                .any(|n| n.attribute("in") == Some("SourceGraphic"));
            if !shadowed || (blurred && source) {
                return None;
            }
            i += 1;
        } else {
            return None;
        }
    }
    Some(out)
}

/// The amount of the sharpen `mastik_export::svg` writes as `blur` then `comp`:
/// an arithmetic composite of the blur's input with its result, `k2 = 1 + a`,
/// `k3 = −a`, `k1 = k4 = 0`. Anything else, another tool's unsharp mask with other
/// coefficients included, is `None` and read as what it is.
fn sharpen_amount(blur: roxmltree::Node<'_, '_>, comp: roxmltree::Node<'_, '_>) -> Option<f64> {
    if !comp.has_tag_name("feComposite")
        || comp.attribute("operator") != Some("arithmetic")
        || comp.attribute("in") != blur.attribute("in")
        || comp.attribute("in2") != Some(blur.attribute("result")?)
    {
        return None;
    }
    // An absent `k` is zero, per SVG.
    let k = |name| comp.attribute(name).map_or(Some(0.0), parse_len);
    let (k1, k2, k3, k4) = (k("k1")?, k("k2")?, k("k3")?, k("k4")?);
    let amount = -k3;
    // The writer rounds `a` once and writes both from it, so the sum is 1 to
    // float noise.
    (k1 == 0.0
        && k4 == 0.0
        && amount > 0.0
        && amount <= crate::effect::MAX_SHARPEN
        && (k2 + k3 - 1.0).abs() < 1e-9)
        .then_some(amount)
}

/// Whether `p` begins a shadow chain rather than acting on the layer itself.
///
/// The silhouette is a `feColorMatrix` keeping only alpha (this app's writer, since
/// `SourceAlpha` would ignore earlier stack changes) or `SourceAlpha` itself.
fn starts_shadow(p: roxmltree::Node<'_, '_>) -> bool {
    p.attribute("in") == Some("SourceAlpha") || is_alpha_matrix(p)
}

/// The 20-value `feColorMatrix` that keeps alpha and discards colour.
fn is_alpha_matrix(p: roxmltree::Node<'_, '_>) -> bool {
    if !p.has_tag_name("feColorMatrix") || p.attribute("type").unwrap_or("matrix") != "matrix" {
        return false;
    }
    let v = numbers(p.attribute("values").unwrap_or_default());
    // Row four takes the source's alpha, the rest are zero: an opaque black stencil.
    v.len() == 20
        && v.iter()
            .enumerate()
            .all(|(n, c)| *c == if n == 18 { 1.0 } else { 0.0 })
}

/// One shadow, read from `prims[start..]`. Returns it, whether it is an inner
/// shadow, and the index after the last primitive it consumed.
///
/// The offset and the blur are accepted in either order: this app's writer offsets
/// first, hand-written files blur first.
fn shadow_chain<'a>(
    prims: &[roxmltree::Node<'a, '_>],
    start: usize,
    css: &Css<'a>,
    current: Color,
    uneven: &mut bool,
) -> Option<(crate::effect::Shadow, bool, usize)> {
    let mut i = start;
    if is_alpha_matrix(prims[i]) {
        i += 1;
    }
    let at = |i: usize| prims.get(i).copied();

    let mut inner = false;
    if let Some(p) = at(i)
        && p.has_tag_name("feComponentTransfer")
    {
        let func = p.children().find(|c| c.has_tag_name("feFuncA"))?;
        if func.attribute("type") != Some("table")
            || numbers(func.attribute("tableValues").unwrap_or_default()) != [1.0, 0.0]
        {
            return None;
        }
        inner = true;
        i += 1;
    }

    // The writer picks the operator as `(spread > 0) != inner`.
    let mut spread = 0.0;
    if let Some(p) = at(i)
        && p.has_tag_name("feMorphology")
    {
        let r = numbers(p.attribute("radius").unwrap_or_default());
        let r = match r.as_slice() {
            [a] => *a,
            [x, y] if (x - y).abs() < 1e-9 => *x,
            _ => return None,
        };
        // `erode` is the spec's default for a `feMorphology` with no operator.
        let dilate = p.attribute("operator").unwrap_or("erode") == "dilate";
        spread = if dilate != inner { r } else { -r };
        i += 1;
    }

    let (mut offset, mut blur) = (kurbo::Vec2::ZERO, 0.0);
    let (mut seen_offset, mut seen_blur) = (false, false);
    while let Some(p) = at(i) {
        if p.has_tag_name("feOffset") && !seen_offset {
            offset = kurbo::Vec2::new(
                p.attribute("dx").and_then(parse_len).unwrap_or(0.0),
                p.attribute("dy").and_then(parse_len).unwrap_or(0.0),
            );
            seen_offset = true;
        } else if p.has_tag_name("feGaussianBlur") && !seen_blur {
            let (dev, un) = deviation_of(p.attribute("stdDeviation")?)?;
            *uneven |= un;
            blur = dev / crate::effect::BLUR_DEVIATION;
            seen_blur = true;
        } else {
            break;
        }
        i += 1;
    }
    // Neither moved nor softened is a recolour, not a shadow. Tested on the values (a
    // zero `dx`/`dy` sets the flags yet changes nothing); `spread` is deliberately
    // absent, so a spread-only halo is still refused.
    if offset == kurbo::Vec2::ZERO && blur == 0.0 {
        return None;
    }

    let flood = at(i).filter(|p| p.has_tag_name("feFlood"))?;
    let color = flood_color(flood, css, current)?;
    i += 1;
    let cut = at(i).filter(|p| p.has_tag_name("feComposite"))?;
    if cut.attribute("operator") != Some("in") {
        return None;
    }
    i += 1;
    // A second composite confines an inner shadow to the layer's alpha.
    if inner {
        let keep = at(i).filter(|p| p.has_tag_name("feComposite"))?;
        if keep.attribute("operator") != Some("in") {
            return None;
        }
        i += 1;
    }
    Some((
        crate::effect::Shadow {
            offset,
            blur,
            spread,
            color,
            blend: crate::BlendMode::Normal,
        },
        inner,
        i,
    ))
}

/// A `stdDeviation` as one number, and whether it named two unequal ones.
///
/// Zero is a value, not a refusal: a hard-edged offset shadow (`stdDeviation="0"`) is
/// an ordinary idiom. Negative is refused, per SVG.
fn deviation_of(v: &str) -> Option<(f64, bool)> {
    let (dev, uneven) = match numbers(v).as_slice() {
        [s] => (*s, false),
        [x, y] => ((x + y) * 0.5, (x - y).abs() > 1e-9),
        _ => return None,
    };
    // Clamped to `effect::MAX_BLUR`, which `Document::apply` refuses the import over.
    let cap = crate::effect::MAX_BLUR * crate::effect::BLUR_DEVIATION;
    (dev.is_finite() && dev >= 0.0).then_some((dev.min(cap), uneven))
}

/// `flood-color` and `flood-opacity` as one colour.
///
/// Both are read through [`property`], since Inkscape writes filter primitives through
/// `style=""`.
fn flood_color<'a>(p: roxmltree::Node<'a, '_>, css: &Css<'a>, current: Color) -> Option<Color> {
    let base = match property(p, "flood-color", css) {
        // `parse_paint_color` does not know the keyword.
        Some(v) if is_current_color(v) => current,
        Some(v) => parse_paint_color(v)?,
        None => Color::BLACK,
    };
    let alpha = property(p, "flood-opacity", css)
        .and_then(parse_opacity)
        .unwrap_or(1.0);
    Some(base.with_alpha(alpha.clamp(0.0, 1.0) as f32))
}

/// The id inside a `url(#id)`, and `None` for anything else.
///
/// The paren closing `url(` is the first one: Inkscape writes a fallback after the
/// reference (`url(#g) rgb(0, 0, 0)`).
pub(super) fn reference(value: &str) -> Option<&str> {
    let rest = value.trim().strip_prefix("url(")?;
    let inner = rest[..rest.find(')')?].trim();
    inner
        .trim_matches(|c| c == '"' || c == '\'')
        .strip_prefix('#')
}
