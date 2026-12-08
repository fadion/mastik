//! The kit of the bars floating over the canvas: the contrast check's, the vision
//! simulation's and the compare bar's row ([`bar_frame`], [`separator`],
//! [`bar_scope_button`], [`cell`]), and the path bar's vertical rail
//! ([`rail_frame`], [`rail_separator`]), whose rule the tool rail shares.

use crate::theme::{self, color, icon};
use eframe::egui;

/// A canvas bar's height; its row is this less the frame's two points of margin.
pub(crate) const BAR_H: f32 = 34.0;

/// A canvas bar's ground: a menu card's, rounder, inset for one row.
pub(crate) fn bar_frame() -> egui::Frame {
    crate::ui::menu_frame(0.0)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin {
            left: 12,
            right: 6,
            top: 1,
            bottom: 1,
        })
}

/// A hairline between the bar's groups, with 3 points of its own on each side
/// beyond the row's spacing.
pub(crate) fn separator(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(7.0, 16.0), egui::Sense::hover());
    let line = egui::Rect::from_center_size(r.center(), egui::vec2(1.0, 16.0));
    ui.painter().rect_filled(line, 0.0, color::text_a(30));
}

/// The bar's scope button, naming what is checked: a [`crate::ui::button_face`] at
/// [`crate::ui::TOOLBAR_H`], the frame glyph in the face's ink and the name in the
/// value ink. A click checks again, on the selection when there is one
/// (`selected`), else on the frame in view, and the tooltip says which; answers
/// whether it was clicked.
pub(crate) fn bar_scope_button(ui: &mut egui::Ui, name: &str, selected: bool) -> bool {
    use crate::ui::{FIELD_PAD_X, Scale};
    const GAP: f32 = 5.0;
    let glyph_pt = Scale::Toolbar.glyph_pt();
    let font = egui::FontId::proportional(Scale::Toolbar.text_pt());
    let galley = ui
        .painter()
        .layout_no_wrap(name.to_string(), font, color::text());
    let w = FIELD_PAD_X + glyph_pt + GAP + galley.size().x + FIELD_PAD_X;
    let (rect, resp, fg) = crate::ui::button_face(
        ui,
        egui::vec2(w, crate::ui::TOOLBAR_H),
        crate::ui::FieldButton::Off,
    );
    let p = ui.painter();
    p.text(
        egui::pos2(rect.left() + FIELD_PAD_X + glyph_pt / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon::FRAME,
        theme::icon_font(glyph_pt),
        fg,
    );
    p.galley(
        egui::pos2(
            rect.left() + FIELD_PAD_X + glyph_pt + GAP,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color::text(),
    );
    resp.on_hover_text(if selected {
        "Retry on the selection"
    } else {
        "Retry on the frame in view"
    })
    .clicked()
}

/// A left-aligned cell of fixed width in the bar's row.
pub(crate) fn cell(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui)) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, BAR_H - 2.0), egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut child);
}

/// A rail's ground (the path bar's): the rail's fill, as a floating card draws it.
pub(crate) fn rail_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(color::card())
        .stroke(egui::Stroke::new(
            1.0,
            theme::color::text_on(color::card(), 15),
        ))
        .shadow(crate::ui::CARD_SHADOW)
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(0, 9))
}

/// A rule between groups of a rail's buttons — the tool rail's and the path bar's.
pub(crate) fn rail_separator(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 1.0), egui::Sense::empty());
    ui.painter()
        .rect_filled(r, egui::CornerRadius::ZERO, theme::color::text_a(31));
    ui.add_space(4.0);
}
