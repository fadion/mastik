//! Paint: solid colours and gradients, the document's gradients, clips and ids
//! collected up front, and a gradient resolved against the shape it paints.

use super::*;

impl Paint {
    /// The affine that carries this paint's gradient from the coordinates it was
    /// written in to the shape's own space. Identity for a solid. Shared so the
    /// report and the brush cannot disagree.
    fn mapping(&self, bounds: kurbo::Rect, local: Affine) -> Affine {
        match self {
            Paint::Solid(_) => Affine::IDENTITY,
            Paint::Gradient(_, units, xform) => {
                let onto = match units {
                    GradientUnits::ObjectBounding => {
                        Affine::translate((bounds.x0, bounds.y0))
                            * Affine::scale_non_uniform(bounds.width(), bounds.height())
                    }
                    GradientUnits::User => local.inverse(),
                };
                onto * *xform
            }
        }
    }

    /// Whether this is a radial gradient whose mapping is not a similarity, so its
    /// ellipse has to ride on [`crate::image::GradientBrush::transform`] rather than
    /// be baked into the two circles.
    ///
    /// Tests the ratio of the mapping's singular values, not whether the matrix looks
    /// diagonal (a rotation is representable; see [`transform_gradient`]). The
    /// threshold is numerical noise, not a visibility judgement.
    fn squashed_radial(&self, bounds: kurbo::Rect, local: Affine) -> bool {
        if !matches!(
            self,
            Paint::Gradient(g, _, _) if matches!(g.kind, peniko::GradientKind::Radial(_))
        ) {
            return false;
        }
        let [a, b, c, d, _, _] = self.mapping(bounds, local).as_coeffs();
        let sum = a * a + b * b + c * c + d * d;
        let diff = ((a * a + b * b - c * c - d * d).powi(2) + 4.0 * (a * c + b * d).powi(2)).sqrt();
        let (hi, lo) = (((sum + diff) * 0.5).sqrt(), ((sum - diff) * 0.5).sqrt());
        lo > 1e-9 && hi / lo > 1.000_001
    }

    /// Fold an opacity into the paint, and resolve a gradient against the shape it is
    /// on.
    ///
    /// `local` is the shape's placement inside its element's user space (a rect's
    /// `x`/`y`); our brush is in the shape's own space, a `userSpaceOnUse` gradient in
    /// the space that placement was measured in.
    pub(super) fn brush(&self, bounds: kurbo::Rect, local: Affine, alpha: f32) -> Brush {
        match self {
            Paint::Solid(c) => Brush::Solid(c.multiply_alpha(alpha)),
            Paint::Gradient(g, _, _) => {
                let mut g = (**g).clone();
                let m = self.mapping(bounds, local);
                // Baked where exact: linear points take any affine, radial circles only
                // a similarity, so only a squash survives as a carried transform.
                let transform = if self.squashed_radial(bounds, local) {
                    m
                } else {
                    g.kind = transform_gradient(g.kind, m);
                    Affine::IDENTITY
                };
                if alpha < 1.0 {
                    for s in g.stops.iter_mut() {
                        s.color = s.color.multiply_alpha(alpha);
                    }
                }
                Brush::Gradient(crate::image::GradientBrush {
                    gradient: g,
                    transform,
                    // Already baked into the stops above; carrying it would apply it twice.
                    opacity: 1.0,
                })
            }
        }
    }
}

fn transform_gradient(kind: peniko::GradientKind, t: Affine) -> peniko::GradientKind {
    let p = |v: peniko::kurbo::Point| {
        let q = t * Point::new(v.x, v.y);
        peniko::kurbo::Point::new(q.x, q.y)
    };
    // A radius scales by `sqrt(|determinant|)`, not the diagonal: Inkscape's rotated
    // highlight `matrix(0, -1.33, -1.33, 0, …)` has `a == d == 0` and would collapse.
    let s = t.determinant().abs().sqrt() as f32;
    match kind {
        peniko::GradientKind::Linear(l) => {
            // Mapping the endpoints is not mapping the gradient: iso-lines stay
            // perpendicular to `start → end` only under a similarity, so a non-square
            // `objectBoundingBox` would tilt the bands. Transform the covector instead:
            // the parameter at `q` is `(q − T·start) · u`, `u = Tₗᵢₙ⁻ᵀ·d / |d|²`.
            let d = l.end - l.start;
            let len2 = d.hypot2();
            let c = t.as_coeffs();
            let inv = Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
                .inverse()
                .as_coeffs();
            // The inverse transpose: the off-diagonal entries swap.
            let u =
                kurbo::Vec2::new(inv[0] * d.x + inv[1] * d.y, inv[2] * d.x + inv[3] * d.y) / len2;
            let start = p(l.start);
            // A zero-length gradient or singular transform has no direction to correct.
            let end = if len2 > 0.0 && u.hypot2() > 0.0 && crate::limits::affine_is_invertible(t) {
                let e = start + u / u.hypot2();
                peniko::kurbo::Point::new(e.x, e.y)
            } else {
                p(l.end)
            };
            peniko::GradientKind::Linear(peniko::LinearGradientPosition { start, end })
        }
        peniko::GradientKind::Radial(r) => {
            peniko::GradientKind::Radial(peniko::RadialGradientPosition {
                start_center: p(r.start_center),
                start_radius: r.start_radius * s,
                end_center: p(r.end_center),
                end_radius: r.end_radius * s,
            })
        }
        peniko::GradientKind::Sweep(w) => {
            peniko::GradientKind::Sweep(peniko::SweepGradientPosition {
                center: p(w.center),
                ..w
            })
        }
    }
}

/// A gradient and everything it inherits from, nearest first.
///
/// SVG's gradient inheritance is per attribute: a gradient with no `x1` takes the
/// referenced one's, one with no `<stop>` children takes its stops. Inkscape writes
/// every gradient this way. A broken link costs only the attributes behind it, as in
/// a browser; the depth cap of eight stops a cycle.
fn gradient_chain<'a, 'input>(
    el: roxmltree::Node<'a, 'input>,
    ids: &rustc_hash::FxHashMap<&'a str, roxmltree::Node<'a, 'input>>,
) -> Vec<roxmltree::Node<'a, 'input>> {
    let mut out = vec![el];
    for _ in 0..8 {
        let cur = *out.last().expect("seeded with `el`");
        let Some(href) = cur
            .attribute("href")
            .or_else(|| cur.attribute(("http://www.w3.org/1999/xlink", "href")))
        else {
            break;
        };
        let Some(next) = href
            .trim()
            .strip_prefix('#')
            .and_then(|id| ids.get(id))
            .copied()
        else {
            break;
        };
        let name = next.tag_name().name();
        if name != "linearGradient" && name != "radialGradient" {
            break;
        }
        if out.iter().any(|n| n.id() == next.id()) {
            break;
        }
        out.push(next);
    }
    out
}

/// One gradient element as it reads before anything is painted with it.
struct GradientDef<'a> {
    /// Its stops and spread; the kind is a placeholder until [`Coords::resolve`].
    ramp: peniko::Gradient,
    coords: Coords<'a>,
    units: GradientUnits,
    xform: Affine,
}

/// A gradient's coordinates as written, since a percentage of `userSpaceOnUse` units is
/// of the viewport of the element painted.
enum Coords<'a> {
    /// `x1`, `y1`, `x2`, `y2`.
    Linear([Option<&'a str>; 4]),
    /// `cx`, `cy`, `r`, `fx`, `fy`.
    Radial([Option<&'a str>; 5]),
}

impl Coords<'_> {
    /// The gradient's geometry, percentages read against `of`. An attribute that is
    /// missing or does not read is its default, itself a percentage in SVG.
    fn resolve(&self, of: Option<Size>) -> peniko::GradientKind {
        let read = |v: Option<&str>, axis: Axis, default: f64| {
            // An `em` has no font here, and reads as unreadable.
            v.and_then(|v| length(v, f64::NAN, of, axis))
                .filter(|v| v.is_finite())
                .or_else(|| length(&format!("{default}%"), f64::NAN, of, axis))
                .unwrap_or(default / 100.0)
        };
        let at = peniko::kurbo::Point::new;
        match *self {
            Coords::Linear([x1, y1, x2, y2]) => {
                peniko::GradientKind::Linear(peniko::LinearGradientPosition {
                    start: at(read(x1, Axis::X, 0.0), read(y1, Axis::Y, 0.0)),
                    end: at(read(x2, Axis::X, 100.0), read(y2, Axis::Y, 0.0)),
                })
            }
            Coords::Radial([cx, cy, r, fx, fy]) => {
                let centre = at(read(cx, Axis::X, 50.0), read(cy, Axis::Y, 50.0));
                // A radius below 0 is no circle; held at 0, as the door holds it.
                // Held to the model's length limit too: the brush stores it as
                // an `f32`, and the paint's arithmetic must stay finite.
                let r = read(r, Axis::Other, 50.0).clamp(0.0, crate::limits::GEOMETRY_LIMIT);
                // `fx`/`fy` (the focal point) default to the centre.
                let focus = at(
                    fx.map_or(centre.x, |v| read(Some(v), Axis::X, 50.0)),
                    fy.map_or(centre.y, |v| read(Some(v), Axis::Y, 50.0)),
                );
                peniko::GradientKind::Radial(peniko::RadialGradientPosition {
                    start_center: focus,
                    start_radius: 0.0,
                    end_center: centre,
                    end_radius: r as f32,
                })
            }
        }
    }
}

/// Every gradient in the document, by id.
///
/// Collected up front, because a `fill` may reference a gradient defined after it.
pub(super) struct Gradients<'a, 'input> {
    by_id: rustc_hash::FxHashMap<&'a str, GradientDef<'a>>,
    /// `<clipPath>` and `<mask>` elements by id, kept as nodes: their contents are
    /// built by the same walk as a shape.
    clips: rustc_hash::FxHashMap<&'a str, roxmltree::Node<'a, 'input>>,
    /// Every element carrying an id, which `<use href="#x">` needs.
    pub(super) ids: rustc_hash::FxHashMap<&'a str, roxmltree::Node<'a, 'input>>,
    /// The document's `<style>` rules — see [`Css`].
    pub(super) css: Css<'a>,
    /// Whether the document holds a `<pattern>`, which this reader does not read. This
    /// app's writer emits every image fill as one, so without the report a re-imported
    /// picture silently becomes a black rectangle.
    pub(super) patterns: bool,
    /// Whether any `fill` or `stroke` carried a value this reader could not parse. A
    /// `Cell` because `resolve` sets it through a shared reference.
    pub(super) unreadable_paint: std::cell::Cell<bool>,
    /// Whether any gradient's stop list was resampled down to [`MAX_GRADIENT_STOPS`].
    pub(super) resampled: bool,
    /// Whether any gradient's `gradientTransform` did not read.
    pub(super) unread_transform: bool,
    /// The nearest viewport's size in user units, which a percentage length and a
    /// nested `<svg>`'s missing `width`/`height` are read against; `None` when the
    /// root declares none. A `Cell` because the walk moves it as `resolve` reads it.
    pub(super) viewport: std::cell::Cell<Option<Size>>,
}

/// The most stops this reader keeps from one `<linearGradient>`/`<radialGradient>`.
///
/// Bounds a gradient's payload, which neither `nodes_limit` nor [`MAX_SVG_NODES`]
/// sees: every shape naming a gradient gets its own copy of the list, in the
/// `Document` and the saved JSON. Real gradients are single digits to dozens.
pub(super) const MAX_GRADIENT_STOPS: usize = 256;

impl<'a, 'input> Gradients<'a, 'input> {
    pub(super) fn collect(
        doc: &'a roxmltree::Document<'input>,
        sheets: &'a rustc_hash::FxHashMap<roxmltree::NodeId, String>,
    ) -> Self {
        let mut by_id = rustc_hash::FxHashMap::default();
        let mut clips = rustc_hash::FxHashMap::default();
        let mut ids = rustc_hash::FxHashMap::default();
        let mut css = Css::default();
        let mut resampled = false;
        let mut unread_transform = false;
        let mut patterns = false;
        for el in doc.descendants().filter(roxmltree::Node::is_element) {
            let name = el.tag_name().name();
            patterns |= name == "pattern";
            // A sheet of another `type` is not CSS, and a browser ignores it.
            let css_type = el
                .attribute("type")
                .is_none_or(|t| matches!(t.trim(), "" | "text/css"));
            if name == "style" && css_type {
                // Every text child, not `text()`: the legacy `<style><!-- … --></style>`
                // idiom would otherwise end the sheet and blacken every classed shape.
                if let Some(sheet) = sheets.get(&el.id()) {
                    let (rules, complex) = parse_css(sheet);
                    css.rules.extend(rules);
                    css.complex |= complex;
                }
            }
            let Some(id) = el.attribute("id") else {
                continue;
            };
            if name == "clipPath" || name == "mask" {
                clips.entry(id).or_insert(el);
            }
            // First wins for all three id maps, as in a browser.
            ids.entry(id).or_insert(el);
        }
        for el in doc.descendants().filter(roxmltree::Node::is_element) {
            let name = el.tag_name().name();
            if name != "linearGradient" && name != "radialGradient" {
                continue;
            }
            let Some(id) = el.attribute("id") else {
                continue;
            };
            let chain = gradient_chain(el, &ids);
            let mut stops: Vec<peniko::ColorStop> = chain
                .iter()
                .find_map(|n| {
                    let s: Vec<peniko::ColorStop> = n
                        .children()
                        .filter(|c| c.has_tag_name("stop"))
                        .filter_map(|c| stop_of(c, &css))
                        .collect();
                    (!s.is_empty()).then_some(s)
                })
                .unwrap_or_default();
            if stops.is_empty() {
                continue;
            }
            // SVG corrects a descending offset up, so the model holds what the file means.
            crate::image::make_stops_monotonic(&mut stops);
            // Resampled evenly rather than truncated (which squeezes the ramp into the
            // front) or refused (which loses the paint).
            if stops.len() > MAX_GRADIENT_STOPS {
                let n = stops.len();
                stops = (0..MAX_GRADIENT_STOPS)
                    .map(|i| stops[i * (n - 1) / (MAX_GRADIENT_STOPS - 1)])
                    .collect();
                resampled = true;
            }
            let attr = |n: &str| chain.iter().find_map(|g| g.attribute(n));
            let units = match attr("gradientUnits") {
                Some("userSpaceOnUse") => GradientUnits::User,
                _ => GradientUnits::ObjectBounding,
            };
            let xform = attr("gradientTransform").map_or(Affine::IDENTITY, |v| {
                let read = parse_transform(v, f64::NAN, None);
                unread_transform |= read.unread;
                read.affine
            });
            let coords = match name {
                "linearGradient" => Coords::Linear(["x1", "y1", "x2", "y2"].map(attr)),
                _ => Coords::Radial(["cx", "cy", "r", "fx", "fy"].map(attr)),
            };
            let mut g = peniko::Gradient::new_linear((0.0, 0.0), (0.0, 0.0));
            g.extend = match attr("spreadMethod") {
                Some("reflect") => peniko::Extend::Reflect,
                Some("repeat") => peniko::Extend::Repeat,
                _ => peniko::Extend::Pad,
            };
            // SVG mixes stop colours and stop opacities apart, which draws otherwise
            // than the model's premultiplied mix only where a span changes both.
            let changes_both = stops.windows(2).any(|w| {
                let [[a, b, c, x], [d, e, f, y]] = [w[0], w[1]].map(|s| s.color.components);
                (a, b, c) != (d, e, f) && x != y
            });
            if changes_both {
                g.interpolation_alpha_space = peniko::InterpolationAlphaSpace::Unpremultiplied;
            }
            g.stops = stops.as_slice().into();
            by_id.entry(id).or_insert(GradientDef {
                ramp: g,
                coords,
                units,
                xform,
            });
        }
        Self {
            by_id,
            clips,
            ids,
            css,
            resampled,
            unread_transform,
            patterns,
            unreadable_paint: std::cell::Cell::new(false),
            viewport: std::cell::Cell::new(None),
        }
    }

    /// Resolve a `<use>`'s `href`, a bare `#id` rather than a `url(#id)`.
    pub(super) fn element(&self, href: &str) -> Option<roxmltree::Node<'a, 'input>> {
        self.ids.get(href.trim().strip_prefix('#')?).copied()
    }

    /// Resolve a `fill="url(#id)"` value, its coordinates read against the viewport
    /// of the element it paints.
    fn get(&self, value: &str) -> Option<(peniko::Gradient, GradientUnits, Affine)> {
        let def = self.by_id.get(reference(value)?)?;
        let mut g = def.ramp.clone();
        // In the shape's box a percentage is of its side, which is 1.
        let of = match def.units {
            GradientUnits::ObjectBounding => Some(Size::new(1.0, 1.0)),
            GradientUnits::User => self.viewport.get(),
        };
        g.kind = def.coords.resolve(of);
        Some((g, def.units, def.xform))
    }

    /// Resolve a `clip-path="url(#id)"` or `mask="url(#id)"` value.
    pub(super) fn clip(&self, value: &str) -> Option<roxmltree::Node<'a, 'input>> {
        self.clips.get(reference(value)?).copied()
    }

    /// Resolve a `filter="url(#id)"` value to the `<filter>` it names; the tag check
    /// stops `filter="url(#some-gradient)"` from resolving.
    pub(super) fn filter(&self, value: &str) -> Option<roxmltree::Node<'a, 'input>> {
        let el = *self.ids.get(reference(value)?)?;
        el.has_tag_name("filter").then_some(el)
    }
}

/// One `<stop>` as a colour stop, or `None` where it is not one.
///
/// The offset rejects NaN (`clamp` propagates it and `serde_json` writes `null`) but
/// not infinities: `1e999` means "at the end" and clamps to 1.0. A NaN offset drops
/// to 0.0 like a missing one rather than losing the stop.
fn stop_of(el: roxmltree::Node<'_, '_>, css: &Css<'_>) -> Option<peniko::ColorStop> {
    let prop = |name: &str| property(el, name, css);
    let offset = prop("offset")
        .and_then(|v| {
            v.strip_suffix('%')
                .and_then(|p| p.trim().parse::<f64>().ok().map(|n| n / 100.0))
                .or_else(|| v.trim().parse::<f64>().ok())
        })
        .filter(|f| !f.is_nan())
        .unwrap_or(0.0);
    // `currentColor` is the stop's own `color`, inherited through its ancestors.
    let current = || {
        std::iter::successors(Some(el), |n| n.parent_element())
            .find_map(|n| property(n, "color", css).and_then(parse_paint_color))
            .unwrap_or(Color::BLACK)
    };
    let color = match prop("stop-color") {
        Some(v) if is_current_color(v) => current(),
        v => v.and_then(parse_paint_color).unwrap_or(Color::BLACK),
    };
    let alpha = prop("stop-opacity")
        .and_then(parse_opacity)
        .unwrap_or(1.0)
        .clamp(0.0, 1.0) as f32;
    Some(peniko::ColorStop {
        offset: offset.clamp(0.0, 1.0) as f32,
        color: color.multiply_alpha(alpha).into(),
    })
}

/// Whether `v` is the keyword `currentColor`, in any case, as browsers write it.
pub(super) fn is_current_color(v: &str) -> bool {
    v.trim().eq_ignore_ascii_case("currentcolor")
}

/// A `fill`/`stroke` value: `none`, a colour, `currentColor`, or a gradient
/// reference.
pub(super) fn parse_paint(v: &str, current: Color, gradients: &Gradients<'_, '_>) -> Option<Paint> {
    let v = v.trim();
    if v == "none" || v == "transparent" {
        return None;
    }
    if is_current_color(v) {
        return Some(Paint::Solid(current));
    }
    if v.starts_with("url(") {
        // A reference that does not resolve uses the fallback colour, else is `none`.
        if let Some((g, units, xform)) = gradients.get(v) {
            return Some(Paint::Gradient(Box::new(g), units, xform));
        }
        let fallback = v
            .strip_prefix("url(")
            .and_then(|rest| rest.find(')').map(|i| rest[i + 1..].trim()))?;
        return match fallback {
            v if is_current_color(v) => Some(Paint::Solid(current)),
            other => parse_paint_color(other).map(Paint::Solid),
        };
    }
    parse_paint_color(v).map(Paint::Solid)
}

/// The whole CSS colour grammar, via `peniko::color`, but for the legacy comma
/// forms of `rgb()` and `hsl()`, read here by CSS Color 4's rules.
pub(super) fn parse_paint_color(v: &str) -> Option<Color> {
    let v = v.trim();
    if let Some(legacy) = legacy_color(v) {
        return legacy;
    }
    peniko::color::parse_color(v)
        .ok()
        .map(|c| c.to_alpha_color::<peniko::color::Srgb>())
}

/// A comma-separated `rgb()`, `rgba()`, `hsl()` or `hsla()`, or `None` for any
/// other form. Its three channels are all numbers or all percentages (a mix
/// does not read), its alpha either; every value clamps to its range.
fn legacy_color(v: &str) -> Option<Option<Color>> {
    let open = v.find('(')?;
    let name = v[..open].trim().to_ascii_lowercase();
    let args = v[open + 1..].strip_suffix(')')?;
    if !args.contains(',') || !matches!(name.as_str(), "rgb" | "rgba" | "hsl" | "hsla") {
        return None;
    }
    let parts: Vec<&str> = args.split(',').map(str::trim).collect();
    let num = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite());
    let pct = |s: &str| s.strip_suffix('%').and_then(num).map(|p| p / 100.0);
    let alpha = match parts.get(3) {
        None => Some(1.0),
        Some(a) => pct(a).or_else(|| num(a)),
    };
    let read = || -> Option<Color> {
        let alpha = alpha?.clamp(0.0, 1.0) as f32;
        if parts.len() > 4 || parts.len() < 3 {
            return None;
        }
        let [a, b, c] = [parts[0], parts[1], parts[2]];
        let rgb = if name.starts_with("rgb") {
            match [a, b, c].map(pct) {
                [Some(r), Some(g), Some(b)] => [r, g, b],
                _ => {
                    let [r, g, b] = [a, b, c].map(num);
                    [r? / 255.0, g? / 255.0, b? / 255.0]
                }
            }
        } else {
            // `grad` before `rad`, which it ends with.
            let hue = [
                ("deg", 1.0),
                ("grad", 0.9),
                ("rad", 180.0 / std::f64::consts::PI),
                ("turn", 360.0),
            ]
            .iter()
            .find_map(|(unit, k)| a.strip_suffix(unit).map(|n| num(n).map(|n| n * k)))
            .unwrap_or_else(|| num(a));
            let h = hue?.rem_euclid(360.0) / 360.0;
            let (s, l) = (pct(b)?.clamp(0.0, 1.0), pct(c)?.clamp(0.0, 1.0));
            let q = if l < 0.5 {
                l * (1.0 + s)
            } else {
                l + s - l * s
            };
            let p = 2.0 * l - q;
            let channel = |t: f64| {
                let t = t.rem_euclid(1.0);
                match t {
                    t if t < 1.0 / 6.0 => p + (q - p) * 6.0 * t,
                    t if t < 0.5 => q,
                    t if t < 2.0 / 3.0 => p + (q - p) * (2.0 / 3.0 - t) * 6.0,
                    _ => p,
                }
            };
            [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
        };
        let [r, g, b] = rgb.map(|c| c.clamp(0.0, 1.0) as f32);
        Some(Color::new([r, g, b, alpha]))
    };
    Some(read())
}
