//! Numbers and transforms: the number lists of `points`, `viewBox` and filters, the
//! `transform` list with CSS's units, and the origin and box it turns about.

use super::*;

/// `v` split where its values end: at whitespace and commas, and where SVG lets the
/// separator go, before a sign and before a second decimal point (`10-5`, `.5.5`).
fn values(v: &str) -> impl Iterator<Item = &str> {
    v.split(|c: char| c.is_whitespace() || c == ',')
        .flat_map(|word| {
            let b = word.as_bytes();
            let (mut from, mut dotted) = (0, false);
            let mut out = Vec::new();
            for i in 0..b.len() {
                // An exponent's sign is part of its number, and an exponent is whole.
                let exponent = i > from + 1
                    && matches!(b[i - 1], b'e' | b'E')
                    && (b[i - 2].is_ascii_digit() || b[i - 2] == b'.');
                let ends = match b[i] {
                    b'+' | b'-' => i > from && !exponent,
                    b'.' => std::mem::replace(&mut dotted, true),
                    _ => false,
                };
                if ends {
                    out.push(&word[from..i]);
                    (from, dotted) = (i, b[i] == b'.');
                }
            }
            out.push(&word[from..]);
            out
        })
        .filter(|s| !s.is_empty())
}

/// The numbers in a list.
///
/// Non-finite values are dropped, as in [`parse_len`]: `1e999` is infinity, which
/// `Document::apply` refuses, failing the whole import. No finite substitute is right.
pub(super) fn numbers(v: &str) -> Vec<f64> {
    values(v)
        .filter_map(|s| s.parse::<f64>().ok())
        .filter(|f| f.is_finite())
        .collect()
}

/// A `transform` list as read.
pub(super) struct TransformRead {
    /// The product, without the factors that were singular.
    pub(super) affine: Affine,
    /// A factor was singular, so SVG draws nothing under it.
    singular: bool,
    /// A function or an argument did not read, which makes the whole list nothing, as
    /// CSS drops an invalid declaration.
    pub(super) unread: bool,
}

/// An SVG or CSS `transform` list, as one affine. `em` and `of` are the font size and
/// the box its relative lengths are read against.
///
/// Composes left to right on the right (`translate(10) rotate(45)` rotates first, in
/// the translated space); angles are degrees, unlike kurbo's radians.
pub(super) fn parse_transform(v: &str, em: f64, of: Option<Size>) -> TransformRead {
    let mut read = TransformRead {
        affine: Affine::IDENTITY,
        singular: false,
        unread: false,
    };
    let mut rest = v.trim();
    if matches!(rest, "none" | "inherit" | "initial" | "unset" | "revert") {
        return read;
    }
    while !rest.is_empty() {
        let factor = rest.split_once('(').and_then(|(name, tail)| {
            let (args, tail) = tail.split_once(')')?;
            rest = tail.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
            let args: Vec<&str> = values(args).collect();
            transform_function(name.trim(), &args, em, of)
        });
        let Some(t) = factor else {
            return TransformRead {
                affine: Affine::IDENTITY,
                singular: false,
                unread: true,
            };
        };
        // A singular transform is dropped: `build::local_for_world` inverts the
        // parent's world, and the `NaN` it yields makes an unopenable file.
        if !crate::limits::affine_is_invertible(t) {
            read.singular = true;
            continue;
        }
        // Each factor is finite, their product need not be (`scale(1e200)
        // scale(1e200)`); a step that overflows is dropped as a singular one is.
        let next = read.affine * t;
        if crate::limits::affine_is_invertible(next) {
            read.affine = next;
        }
    }
    read
}

/// One transform function, or `None` when its name, an argument or their number does
/// not read. The 3D functions that stay in the plane are read as their 2D ones.
fn transform_function(name: &str, args: &[&str], em: f64, of: Option<Size>) -> Option<Affine> {
    let x = |s: &str| length(s, em, of, Axis::X);
    let y = |s: &str| length(s, em, of, Axis::Y);
    let factor = |s: &str| parse_opacity(s);
    let skew = |x: f64, y: f64| {
        let tan = |a: f64| a.to_radians().tan();
        Affine::new([1.0, tan(y), tan(x), 1.0, 0.0, 0.0])
    };
    Some(match (name.to_ascii_lowercase().as_str(), args) {
        ("matrix", [_, _, _, _, _, _]) => {
            let n: Option<Vec<f64>> = args.iter().map(|s| parse_len(s)).collect();
            Affine::new(n?.try_into().ok()?)
        }
        ("translate" | "translatex", [tx]) => Affine::translate((x(tx)?, 0.0)),
        ("translatey", [ty]) => Affine::translate((0.0, y(ty)?)),
        ("translate", [tx, ty]) | ("translate3d", [tx, ty, _]) => {
            Affine::translate((x(tx)?, y(ty)?))
        }
        ("scale", [s]) => Affine::scale(factor(s)?),
        ("scale", [sx, sy]) | ("scale3d", [sx, sy, _]) => {
            Affine::scale_non_uniform(factor(sx)?, factor(sy)?)
        }
        ("scalex", [s]) => Affine::scale_non_uniform(factor(s)?, 1.0),
        ("scaley", [s]) => Affine::scale_non_uniform(1.0, factor(s)?),
        ("translatez" | "scalez", [_]) => Affine::IDENTITY,
        ("rotate" | "rotatez", [a]) => Affine::rotate(angle(a)?.to_radians()),
        // Rotation about a point.
        ("rotate", [a, cx, cy]) => {
            let centre = kurbo::Vec2::new(x(cx)?, y(cy)?);
            Affine::translate(centre)
                * Affine::rotate(angle(a)?.to_radians())
                * Affine::translate(-centre)
        }
        ("skewx" | "skew", [a]) => skew(angle(a)?, 0.0),
        ("skewy", [a]) => skew(0.0, angle(a)?),
        ("skew", [a, b]) => skew(angle(a)?, angle(b)?),
        _ => return None,
    })
}

/// An angle in degrees, in any of CSS's units or none.
fn angle(s: &str) -> Option<f64> {
    // `grad` before `rad`, which it ends with.
    let units = [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 180.0 / std::f64::consts::PI),
        ("turn", 360.0),
    ];
    let (n, k) = units
        .iter()
        .find_map(|(u, k)| s.strip_suffix(u).map(|n| (n, *k)))
        .unwrap_or((s, 1.0));
    n.parse::<f64>()
        .ok()
        .map(|n| n * k)
        .filter(|n| n.is_finite())
}

/// A `transform-origin`: one or two of the keywords, lengths and percentages of
/// `of`, `x` first unless the keywords say otherwise; `None` when it does not read.
fn origin(v: &str, em: f64, of: Option<Size>) -> Option<kurbo::Vec2> {
    let (w, h) = of.map_or((0.0, 0.0), |s| (s.width, s.height));
    let mut x = None;
    let mut y = None;
    let mut loose = Vec::new();
    for word in v.split_whitespace().take(2) {
        match word {
            "left" => x = Some(0.0),
            "right" => x = Some(w),
            "top" => y = Some(0.0),
            "bottom" => y = Some(h),
            "center" => loose.push(None),
            other => loose.push(Some(other)),
        }
    }
    // The unclaimed words fill x, then y, in order; `center` is the middle.
    for word in loose {
        let (slot, axis, mid) = match x {
            None => (&mut x, Axis::X, w / 2.0),
            Some(_) => (&mut y, Axis::Y, h / 2.0),
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(match word {
            None => mid,
            Some(len) => length(len, em, of, axis)?,
        });
    }
    Some(kurbo::Vec2::new(x.unwrap_or(w / 2.0), y.unwrap_or(h / 2.0)))
}

/// `t` turned about `origin`, or `t` alone where that overflows.
fn about(t: Affine, origin: kurbo::Vec2) -> Affine {
    let turned = Affine::translate(origin) * t * Affine::translate(-origin);
    match crate::limits::affine_is_invertible(turned) {
        true => turned,
        false => t,
    }
}

/// The box a `transform-box` names for an SVG element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TransformBox {
    /// The nearest viewport, the initial value.
    View,
    /// The element's own geometry.
    Fill,
    /// Its geometry with its stroke, read as [`Self::Fill`] and reported.
    Stroke,
}

impl Builder<'_, '_, '_> {
    fn transform_box(&self, el: roxmltree::Node<'_, '_>) -> TransformBox {
        match property(el, "transform-box", &self.gradients.css).map(str::trim) {
            Some("fill-box" | "content-box") => TransformBox::Fill,
            Some("stroke-box" | "border-box") => TransformBox::Stroke,
            _ => TransformBox::View,
        }
    }

    /// Keep the box of `el`'s own geometry, in its user space, where a `transform-box`
    /// or a mask's region asks for it: both are read again once the shape is built.
    pub(super) fn keep_own_box(&mut self, el: roxmltree::Node<'_, '_>, bounds: kurbo::Rect) {
        let masked = property(el, "mask", &self.gradients.css).is_some();
        if masked || self.transform_box(el) != TransformBox::View {
            self.own_boxes.insert(el.id(), bounds);
        }
    }

    /// `el`'s `transform` (attribute, `style` or sheet, CSS's units allowed) about its
    /// `transform-origin`, read against its `transform-box`.
    ///
    /// A shape's own box is known once [`Self::keep_own_box`] has it; a group's,
    /// a `<use>`'s and a text's never is, so theirs is read as the viewport, reported.
    /// Kept out of [`Self::node_ignoring`]'s frame, which each nesting level stacks.
    #[inline(never)]
    pub(super) fn transform_of(&mut self, el: roxmltree::Node<'_, '_>) -> Affine {
        let css = &self.gradients.css;
        let Some(v) = property(el, "transform", css) else {
            return Affine::IDENTITY;
        };
        let kind = self.transform_box(el);
        let own = self.own_boxes.get(&el.id()).copied();
        let (corner, of) = match own.filter(|_| kind != TransformBox::View) {
            Some(b) => (b.origin().to_vec2(), Some(b.size())),
            None => (kurbo::Vec2::ZERO, self.gradients.viewport.get()),
        };
        let at = property(el, "transform-origin", css);
        // The font size takes a walk up the tree, and few files need it.
        let relative = |v: &str| v.contains("em") || v.contains("ex");
        let em = match relative(v) || at.is_some_and(relative) {
            true => font_size_of(el, css),
            false => f64::NAN,
        };
        let read = parse_transform(v, em, of);
        let origin = at.and_then(|v| origin(v, em, of)).unwrap_or_default();
        if read.unread {
            self.skip("transform (unreadable)");
        } else if kind == TransformBox::Stroke || (kind == TransformBox::Fill && own.is_none()) {
            self.approximate("transform-box");
        }
        about(read.affine, corner + origin)
    }

    /// The root `<svg>`'s own `transform`, `size` being the viewport it stands in. It
    /// has a CSS box, so unlike any element inside it turns about that box's centre
    /// unless its `transform-origin` says otherwise.
    pub(super) fn root_transform(
        &mut self,
        root: roxmltree::Node<'_, '_>,
        size: Option<Size>,
    ) -> Affine {
        let css = &self.gradients.css;
        let Some(v) = property(root, "transform", css) else {
            return Affine::IDENTITY;
        };
        let em = font_size_of(root, css);
        let at = property(root, "transform-origin", css).unwrap_or("center");
        let origin = origin(at, em, size).unwrap_or_default();
        let read = parse_transform(v, em, size);
        if read.unread {
            self.skip("transform (unreadable)");
        }
        about(read.affine, origin)
    }

    /// Whether `el`'s `transform` collapses it to nothing (a factor scales by
    /// zero), so SVG draws nothing of it.
    #[inline(never)]
    pub(super) fn collapsed(&self, el: roxmltree::Node<'_, '_>) -> bool {
        property(el, "transform", &self.gradients.css).is_some_and(|v| {
            // Whether a factor is zero does not turn on what its lengths are of.
            parse_transform(v, 1.0, Some(Size::new(1.0, 1.0))).singular
        })
    }
}
