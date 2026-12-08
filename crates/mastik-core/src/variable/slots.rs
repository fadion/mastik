//! The binding slots a node holds beside its literals: corners, spacing, size,
//! limits and a text's fields.

use super::*;

/// A rectangle's four corner bindings, in [`kurbo::RoundedRectRadii`]'s order —
/// top-left, top-right, bottom-right, bottom-left (§15 D1039).
///
/// **On the node rather than in `NodeKind::Rect`**, beside the literal radii it
/// stands in for. A bound corner's literal is written 0 by the verb that binds
/// one (`crate::build::bind_corners_ops`) and is never drawn: `Resolved`'s used kind
/// carries the resolved radius, and every geometry reader already reads that.
pub type CornerVars = [Option<VarId>; 4];

/// A layout's gap and padding bindings (§15 D1058), in
/// [`crate::container::Display::spacing`]'s order — column gap, row gap, then
/// padding top, right, bottom, left.
///
/// **On the node beside `display`, as [`CornerVars`] sits beside the radii**:
/// a bound slot's literal is written 0 by the verb that binds it
/// (`crate::build::bind_spacing_ops`) and never laid out — every layout view
/// reads the display through [`crate::Document::resolved_display`]. Inert on a
/// node with no layout; taking the layout away clears it
/// (`crate::build::keep_spacing_bindings`).
pub type SpacingVars = [Option<VarId>; 6];

/// A layer's width and height bindings, in that order (§15 D1061).
///
/// **On the node beside the kind's `size`, as [`CornerVars`] sits beside the
/// radii**: a bound axis's literal is written 0 by the verb that binds it
/// (`crate::build::bind_size_ops`), so a main and a copy bound alike compare
/// equal, and is never drawn — every layout view and `Resolved`'s used kind read
/// the kind through [`crate::Document::resolved_kind`]. Only the five kinds with a
/// stored `size` bind, and only on an axis whose size the user sets
/// (`crate::build::size_axes_authored`); an axis something else comes to size
/// is detached (`crate::build::keep_size_bindings`).
pub type SizeVars = [Option<VarId>; 2];

/// A layout item's size-limit bindings — min width, max width, min height, max
/// height — held in the item itself (`crate::container::LayoutItem::limit_vars`).
///
/// A bound limit is px: its variable's number, never below 0, and its literal
/// `Px(0)` (`crate::build::bind_limit_ops`). An item write keeps a binding that
/// writes the literal or the number drawn and detaches any other value
/// (`crate::build::keep_limit_bindings`).
pub type LimitVars = [Option<VarId>; 4];

/// A text layer's bindings, slot by slot ([`TEXT_CONTENT`] … [`TEXT_PARAGRAPH_SPACING`]):
/// the content and family to string variables, the size, weight,
/// line height, letter spacing and paragraph spacing to number variables.
///
/// **On the node beside the kind, as [`SizeVars`] sits beside the size**: a
/// bound field's literal is written empty or 0 by the verb that binds it
/// (`crate::build::bind_text_ops`) — the content with **no spans and no
/// paragraph spans**, since a byte range cannot index a string whose length
/// changes with the mode, and a default with no runs of its own over it — so a
/// main and a copy bound alike compare equal, and is never drawn: every reader
/// that shapes, draws or exports the text reads the kind through
/// [`crate::Document::resolved_kind`]. Only a `Text` binds.
///
/// **The content binding is the text, whole**: an edit of the text — on the
/// canvas, through a component's text property, or a range styled — detaches it
/// to what was written (`crate::build::keep_text_bindings`). **Every other
/// binding is the node's default**, as a text style's values are: a
/// run or paragraph given a value of its own keeps it, and applying a text
/// style, which holds plain values, detaches the slots it holds
/// ([`TEXT_STYLED`]). A number binding reads its variable as the number the
/// field shows, in the literal's unit: a line height, letter spacing or
/// paragraph spacing in `%` is that many hundredths of an em.
pub type TextVars = [Option<VarId>; 7];

/// [`TextVars`]' slots.
pub const TEXT_CONTENT: usize = 0;
pub const TEXT_FAMILY: usize = 1;
pub const TEXT_SIZE: usize = 2;
pub const TEXT_WEIGHT: usize = 3;
pub const TEXT_LINE_HEIGHT: usize = 4;
pub const TEXT_LETTER_SPACING: usize = 5;
pub const TEXT_PARAGRAPH_SPACING: usize = 6;

/// The [`TextVars`] slots a text style holds — the character defaults — which
/// applying one detaches.
pub const TEXT_STYLED: std::ops::RangeInclusive<usize> = TEXT_FAMILY..=TEXT_LETTER_SPACING;

/// [`TextVars`] binding slot `k` to `var` and nothing else — what
/// `crate::build::bind_text_ops` binds one field with.
pub fn text_vars_at(k: usize, var: VarId) -> TextVars {
    let mut vars = TextVars::default();
    vars[k] = Some(var);
    vars
}

/// [`TextVars`]' slot `k` alone, as `crate::build::detach_text_ops` names slots.
pub fn text_slot_mask(k: usize) -> [bool; 7] {
    std::array::from_fn(|i| i == k)
}

/// Whether `vars` binds any slot a text style holds ([`TEXT_STYLED`]).
pub fn binds_styled(vars: &TextVars) -> bool {
    vars[TEXT_STYLED].iter().any(Option::is_some)
}

/// The kind of variable [`TextVars`] slot `k` binds to.
pub fn text_slot_kind(k: usize) -> VarKind {
    text_slot_field(k).kind()
}

/// The field family [`TextVars`] slot `k` is of.
pub fn text_slot_field(k: usize) -> Field {
    match k {
        TEXT_CONTENT => Field::Content,
        TEXT_FAMILY => Field::Family,
        TEXT_WEIGHT => Field::Weight,
        _ => Field::Type,
    }
}

/// The character attribute a number slot of [`TextVars`] is the default of;
/// `None` for the content, the family and the paragraph spacing.
pub fn text_slot_attr(k: usize) -> Option<crate::typography::CharAttrKind> {
    use crate::typography::CharAttrKind as K;
    match k {
        TEXT_SIZE => Some(K::Size),
        TEXT_WEIGHT => Some(K::Weight),
        TEXT_LINE_HEIGHT => Some(K::LineHeight),
        TEXT_LETTER_SPACING => Some(K::LetterSpacing),
        _ => None,
    }
}

/// Number slot `k` of a text's style and paragraph as its field shows it — a
/// size, a weight, px, or an em length ×100. `None` for a string slot, and for
/// an Auto line height.
pub fn text_slot_number(
    k: usize,
    style: &crate::typography::TextStyle,
    paragraph: &crate::typography::ParagraphStyle,
) -> Option<f64> {
    let shown = |l: crate::typography::Length| match l {
        crate::typography::Length::Px(v) => v,
        crate::typography::Length::Em(m) => m * 100.0,
    };
    match k {
        TEXT_SIZE => Some(style.font_size),
        TEXT_WEIGHT => Some(f64::from(style.weight)),
        TEXT_LINE_HEIGHT => style.line_height.map(shown),
        TEXT_LETTER_SPACING => Some(shown(style.letter_spacing)),
        TEXT_PARAGRAPH_SPACING => Some(shown(paragraph.spacing)),
        _ => None,
    }
}

/// Write `x` — a number as [`text_slot_number`] reads it — into number slot `k`
/// of a text's style or paragraph, in the unit the slot holds (px for an Auto
/// line height). A size is kept to `MIN_FONT_SIZE..=MAX_FONT_SIZE` and a weight
/// to 1–1000, the ranges the fields allow.
pub fn set_text_slot_number(
    k: usize,
    style: &mut crate::typography::TextStyle,
    paragraph: &mut crate::typography::ParagraphStyle,
    x: f64,
) {
    use crate::typography::Length;
    let like = |l: Option<Length>, x: f64| match l {
        Some(Length::Em(_)) => Length::Em(x / 100.0).canonical(),
        _ => Length::Px(x).canonical(),
    };
    match k {
        // `NaN` draws at the floor, where `clamp` would keep it.
        TEXT_SIZE => {
            use crate::typography::{MAX_FONT_SIZE, MIN_FONT_SIZE};
            style.font_size = match x.is_nan() {
                true => MIN_FONT_SIZE,
                false => x.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE),
            }
        }
        TEXT_WEIGHT => style.weight = x.round().clamp(1.0, 1000.0) as u16,
        // A line is never less than no height.
        TEXT_LINE_HEIGHT => style.line_height = Some(like(style.line_height, x.max(0.0))),
        TEXT_LETTER_SPACING => style.letter_spacing = like(Some(style.letter_spacing), x),
        TEXT_PARAGRAPH_SPACING => paragraph.spacing = like(Some(paragraph.spacing), x),
        _ => {}
    }
}

/// Number slot `k`'s literal while bound: 0 in the slot's unit (a weight 0), so
/// a main and a copy bound alike compare equal.
pub fn clear_text_slot_number(
    k: usize,
    style: &mut crate::typography::TextStyle,
    paragraph: &mut crate::typography::ParagraphStyle,
) {
    use crate::typography::Length;
    let zero = |l: Option<Length>| match l {
        Some(Length::Em(_)) => Length::Em(0.0),
        _ => Length::Px(0.0),
    };
    match k {
        TEXT_SIZE => style.font_size = 0.0,
        TEXT_WEIGHT => style.weight = 0,
        TEXT_LINE_HEIGHT => style.line_height = Some(zero(style.line_height)),
        TEXT_LETTER_SPACING => style.letter_spacing = zero(Some(style.letter_spacing)),
        TEXT_PARAGRAPH_SPACING => paragraph.spacing = zero(Some(paragraph.spacing)),
        _ => {}
    }
}

/// `style` and `paragraph` with each slot `vars` binds at its literal: the
/// defaults a text's span lists are kept against while it is edited. A run equal
/// to a bound default's drawn value is a value of its own, since the variable
/// draws another in another mode, so it must not be normalized away against
/// what is drawn.
pub fn span_defaults(
    vars: TextVars,
    style: &crate::typography::TextStyle,
    paragraph: &crate::typography::ParagraphStyle,
) -> (
    crate::typography::TextStyle,
    crate::typography::ParagraphStyle,
) {
    let (mut style, mut paragraph) = (style.clone(), paragraph.clone());
    if vars[TEXT_FAMILY].is_some() {
        style.font_family.clear();
    }
    for (k, var) in vars.iter().enumerate().skip(TEXT_SIZE) {
        if var.is_some() {
            clear_text_slot_number(k, &mut style, &mut paragraph);
        }
    }
    (style, paragraph)
}

/// Whether `a` and `b` (each a text's style and paragraph) hold the same value
/// in slot `k` — a number with its unit, so a line height moved from px to % is
/// another value. False for the content, which neither holds.
pub fn text_slot_eq(
    k: usize,
    a: (
        &crate::typography::TextStyle,
        &crate::typography::ParagraphStyle,
    ),
    b: (
        &crate::typography::TextStyle,
        &crate::typography::ParagraphStyle,
    ),
) -> bool {
    match k {
        TEXT_FAMILY => a.0.font_family == b.0.font_family,
        TEXT_SIZE => a.0.font_size == b.0.font_size,
        TEXT_WEIGHT => a.0.weight == b.0.weight,
        TEXT_LINE_HEIGHT => a.0.line_height == b.0.line_height,
        TEXT_LETTER_SPACING => a.0.letter_spacing == b.0.letter_spacing,
        TEXT_PARAGRAPH_SPACING => a.1.spacing == b.1.spacing,
        _ => false,
    }
}

/// Copy slot `k`'s literal — the content, the family or a number — from text
/// kind `from` to text kind `to`; nothing when either is not a text.
pub fn copy_text_slot(k: usize, from: &crate::NodeKind, to: &mut crate::NodeKind) {
    let (
        crate::NodeKind::Text {
            content: fc,
            style: fs,
            paragraph: fp,
            ..
        },
        crate::NodeKind::Text {
            content,
            style,
            paragraph,
            ..
        },
    ) = (from, to)
    else {
        return;
    };
    match k {
        TEXT_CONTENT => *content = fc.clone(),
        TEXT_FAMILY => style.font_family = fs.font_family.clone(),
        TEXT_SIZE => style.font_size = fs.font_size,
        TEXT_WEIGHT => style.weight = fs.weight,
        TEXT_LINE_HEIGHT => style.line_height = fs.line_height,
        TEXT_LETTER_SPACING => style.letter_spacing = fs.letter_spacing,
        TEXT_PARAGRAPH_SPACING => paragraph.spacing = fp.spacing,
        _ => {}
    }
}

/// [`TextVars`] as the file holds it: the slots up to the last bound one, at
/// least the two the format first had, so a file written before the number
/// slots loads and one binding only strings is written as it was.
pub(crate) mod text_vars_serde {
    use super::{TextVars, VarId};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &TextVars, s: S) -> Result<S::Ok, S::Error> {
        let len = v
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1)
            .max(2);
        v[..len].serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<TextVars, D::Error> {
        let got = Vec::<Option<VarId>>::deserialize(d)?;
        let mut out = TextVars::default();
        if got.len() > out.len() {
            return Err(serde::de::Error::invalid_length(
                got.len(),
                &"at most 7 slots",
            ));
        }
        out[..got.len()].copy_from_slice(&got);
        Ok(out)
    }
}
