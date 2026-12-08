//! The image card's Adjustments rows: one metered amount and its reset, shared
//! with the Balance fold.

use crate::theme::icon;
use crate::ui::{self, Prefix, Scrub};
use eframe::egui;

/// A signed integer for an adjustment field: `+12`, `-8`, `0` (offsets from a
/// neutral zero, so zero takes no sign).
fn signed_number(v: f64, _: std::ops::RangeInclusive<usize>) -> String {
    let n = v.round() as i64;
    match n > 0 {
        true => format!("+{n}"),
        false => n.to_string(),
    }
}

/// How an Adjustments-tab amount reads: its word, tooltip, the model's range and
/// what the panel shows at the model's `1.0`.
pub(in crate::panels) struct AmountRow {
    pub label: &'static str,
    pub hint: &'static str,
    pub range: std::ops::RangeInclusive<f32>,
    pub scale: f64,
    /// Hue reads in degrees.
    pub degrees: bool,
}

/// One amount's row on the Adjustments tab: a metered field `field_w` wide and
/// its reset, `ui::CONTROL_H` tall. `value` is the model's; answers the field's
/// response with the value it now holds, and whether the reset was clicked.
pub(in crate::panels) fn image_amount_row(
    ui: &mut egui::Ui,
    field_w: f32,
    row: &AmountRow,
    value: f32,
) -> (egui::Response, f32, bool) {
    let at_rest = value == 0.0;
    let scale = row.scale;
    let mut shown = f64::from(value) * scale;
    let (lo, hi) = (*row.range.start(), *row.range.end());
    let one_sided = lo == 0.0;
    let degrees = row.degrees;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
        let resp = ui::value_field_metered(
            ui,
            egui::vec2(field_w, ui::CONTROL_H),
            Prefix::Text(row.label),
            // An amount fills from the left; an offset grows either way from the
            // middle.
            match one_sided {
                true => ui::Meter::Amount(value),
                false => ui::Meter::Signed(value),
            },
            &mut shown,
            Scrub::whole(0.25).range(f64::from(lo) * scale..=f64::from(hi) * scale),
            |d| match (degrees, one_sided) {
                (true, _) => d.suffix("°").custom_formatter(signed_number),
                (_, true) => d.custom_formatter(ui::number(0)),
                (_, false) => d.custom_formatter(signed_number),
            },
        )
        .on_hover_text(row.hint);
        // Dimmed at rest; re-asked after the click because a dim `icon_button`
        // still senses one.
        let reset = ui::icon_button(
            ui,
            icon::ARROW_COUNTER_CLOCKWISE,
            ui::CONTROL_H,
            ui::RESET_GLYPH_PT,
            false,
            !at_rest,
        )
        .on_hover_text(match at_rest {
            true => format!("{} is already at rest", row.label),
            false => format!("Reset {}", row.label.to_lowercase()),
        })
        .clicked()
            && !at_rest;
        (resp, (shown / scale) as f32, reset)
    })
    .inner
}
