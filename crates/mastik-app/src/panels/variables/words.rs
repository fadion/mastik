//! A variable's parts in words: its field families and scope, a collection's
//! head and mode count, a layer count, a string as a row quotes it.

use super::GROUP_H;
use crate::theme::{self, icon};
use crate::ui;
use eframe::egui;
use mastik_core::variable::{Field, Scope, VarKind, Variable};

/// A field family as the scope popover lists it.
pub(crate) fn field_label(f: Field) -> &'static str {
    match f {
        Field::Size => "Width and height",
        Field::Limits => "Min and max size",
        Field::Spacing => "Gaps and padding",
        Field::Corner => "Corner radius",
        Field::StrokeWidth => "Stroke width",
        Field::Opacity => "Opacity",
        Field::Effect => "Effect numbers",
        Field::Type => "Size, line height, spacing",
        Field::Weight => "Weight",
        Field::Fill => "Fill",
        Field::Stroke => "Stroke",
        Field::Content => "Text content",
        Field::Family => "Font family",
        Field::FlexDirection => "Flex direction",
        Field::FlexWrap => "Flex wrap",
        Field::Visible => "Visibility",
    }
}

/// The families *Every … field* binds: every one of `kind`'s but those only a
/// scope naming them binds ([`Field::needs_scope`]).
pub(super) fn every_field(kind: VarKind) -> Scope {
    Scope::of(Field::of_kind(kind).filter(|f| !f.needs_scope()))
}

/// The inspector card a number family sits under in the scope popover; `None`
/// for a colour's or a string's, which list flat.
pub(super) fn field_group(f: Field) -> Option<&'static str> {
    match f {
        Field::Size | Field::Limits => Some("Size"),
        Field::Spacing => Some("Layout"),
        Field::Corner | Field::StrokeWidth => Some("Shape"),
        Field::Opacity | Field::Effect => Some("Appearance"),
        Field::Type | Field::Weight => Some("Type"),
        _ => None,
    }
}

/// What a variable's scope says in a sentence — *gaps and padding, corner
/// radius* — or `None` when it binds every field of its kind.
pub(crate) fn scope_line(v: &Variable) -> Option<String> {
    let s = v.scope?;
    let words: Vec<String> = s
        .fields()
        .filter(|f| f.kind() == v.kind)
        .map(|f| field_label(f).to_lowercase())
        .collect();
    Some(match words.is_empty() {
        true => "nothing".to_string(),
        false => words.join(", "),
    })
}

/// [`scope_line`] for a refusal: what it binds, every field when unscoped.
pub(crate) fn scope_words(v: &Variable) -> String {
    scope_line(v).unwrap_or_else(|| "every field".to_string())
}

/// A collection's header in a list naming several — the `--` list's and a
/// search's: its glyph and name, small and dim.
pub(crate) fn collection_head(ui: &mut egui::Ui, name: &str) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), GROUP_H),
        egui::Sense::hover(),
    );
    let p = ui.painter();
    let ink = theme::text::dim();
    p.text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon::DATABASE,
        theme::icon_font(13.0),
        ink,
    );
    p.text(
        egui::pos2(rect.left() + 26.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(ui::CAPTION_PT),
        ink,
    );
}

/// What the picker says of a collection beside its name: how many modes it has,
/// never their names, which would crowd the collection's own out of the row.
pub(super) fn modes_summary(c: &mastik_core::variable::Collection) -> String {
    match c.modes.len() {
        1 => "1 mode".to_string(),
        n => format!("{n} modes"),
    }
}

/// *Select 3 layers*, *Select 1 layer*, *No layers use it*.
pub(super) fn layers_label(n: usize) -> String {
    match n {
        0 => "No layers use it".into(),
        1 => "Select 1 layer".into(),
        n => format!("Select {n} layers"),
    }
}

/// A string as a row shows it: **quoted**, D1038 G's *"a quoted string"* —
/// what tells it from a number or a word like *true* with no type column —
/// on one line, a line break a space.
pub(crate) fn string_text(s: &str) -> String {
    format!("\u{201C}{}\u{201D}", s.replace(['\r', '\n'], " "))
}

pub(crate) use crate::ui::number_text;
