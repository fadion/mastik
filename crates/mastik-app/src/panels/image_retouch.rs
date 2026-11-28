//! The image card while retouching: a *Retouch* head with its ✕ in place of the
//! tab strip, the brush and its numbers, the dab count, and Apply and Discard.

use super::inspector::menu_action;
use crate::app::MastikApp;
use crate::retouch::{Brush, SIZE_RANGE};
use crate::theme::{self, icon};
use crate::ui::{self, Prefix, Scrub};
use eframe::egui;
use mastik_core::NodeId;

/// The retouch card's `Area`, its own rather than the image card's: it is
/// shorter, and an `Area` that shrank never grows back for the tabs.
pub(crate) fn retouch_area(id: NodeId) -> egui::Id {
    egui::Id::new(("image-retouch", id))
}

impl MastikApp {
    /// The card in the retouch mode, where the image card stands. Its height
    /// holds across brushes: Aligned shows disabled under Spot heal.
    pub(super) fn retouch_card(&mut self, ui: &egui::Ui, row: egui::Rect, id: NodeId) {
        const MENU_W: f32 = crate::app::POPOVER_W;
        let ctx = ui.ctx().clone();
        let anchor = Self::popover_anchor(&ctx, row, MENU_W);
        let (mut close, mut discard, mut apply, mut scrubbing) = (false, false, false, false);
        let before = self.retouch.as_ref().map(|r| (r.size, r.hardness));
        egui::Area::new(retouch_area(id))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    let inner = ui::menu_inner_w(MENU_W, ui::POPOVER_PAD);
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                    close |= ui::popover_head(ui, "Retouch");
                    let Some(r) = self.retouch.as_mut() else { return };
                    let picked = Brush::ALL.iter().position(|b| *b == r.brush).unwrap_or(0);
                    if let Some(i) = ui::segmented(
                        ui,
                        inner,
                        ui::SEGMENT_CELL_H,
                        Brush::ALL.len(),
                        picked,
                        |p, i, rect, on| ui::segment_label(p, rect, Brush::ALL[i].label(), on),
                    ) {
                        r.brush = Brush::ALL[i];
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        let half = (inner - ui::CARD_COL_GAP) / 2.0;
                        let mut size = f64::from(r.size);
                        let (lo, hi) = (f64::from(*SIZE_RANGE.start()), f64::from(*SIZE_RANGE.end()));
                        let resp = ui::value_field(
                            ui,
                            egui::vec2(half, ui::CONTROL_H),
                            Prefix::Text("Size"),
                            &mut size,
                            Scrub::whole(0.25).range(lo..=hi),
                            |d| d.custom_formatter(ui::number(0)),
                        )
                        .on_hover_text("The brush across, in the picture's pixels — [ and ] step it");
                        scrubbing |= resp.dragged();
                        r.size = size as f32;
                        let mut hard = f64::from(r.hardness) * 100.0;
                        let resp = ui::value_field(
                            ui,
                            egui::vec2(half, ui::CONTROL_H),
                            Prefix::Text("Hardness"),
                            &mut hard,
                            Scrub::whole(0.25).range(0.0..=100.0),
                            |d| d.suffix("%").custom_formatter(ui::number(0)),
                        )
                        .on_hover_text("How much of the brush paints at full strength before its edge softens");
                        scrubbing |= resp.dragged();
                        r.hardness = (hard / 100.0) as f32;
                    });
                    let cloning = r.brush == Brush::Clone;
                    let aligned = ui
                        .add_enabled_ui(cloning, |ui| {
                            ui::switch_row(ui, "Aligned", r.aligned, crate::settings::SWITCH_H)
                        })
                        .inner
                        .on_hover_text("Keep the source the same distance from the brush from one dab to the next")
                        .on_disabled_hover_text("Only Clone copies from a source");
                    if cloning && aligned.clicked() {
                        r.aligned = !r.aligned;
                    }
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let dabs = match r.dabs() {
                            0 => "No dabs yet".to_string(),
                            n => ui::count_as(n, "dab", "dabs"),
                        };
                        ui.label(egui::RichText::new(dabs).size(ui::SMALL_PT).color(theme::text::muted()));
                        // Shared pictures say so in amber, as Reduce picture's note does.
                        if r.layers > 1 {
                            ui.label(
                                egui::RichText::new(format!(
                                    "On {} layers, all retouched together",
                                    r.layers
                                ))
                                .size(ui::SMALL_PT)
                                .color(theme::color::warn()),
                            );
                        }
                    });
                    let any = r.dabs() > 0;
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        apply |= menu_action(ui, any, icon::BANDAIDS, "Apply dabs", &|on| match on {
                            true => "Write the dabs into the picture — undo brings it back".into(),
                            false => "Nothing painted yet".into(),
                        });
                        discard |= menu_action(ui, any, icon::ARROW_COUNTER_CLOCKWISE, "Discard dabs", &|on| match on {
                            true => "Throw the dabs away and keep the picture as it was".into(),
                            false => "Nothing painted yet".into(),
                        });
                    });
                });
            });
        // Armed after a cancel is answered, so the frame it lands on cannot re-arm it.
        if scrubbing
            && !self.gesture_cancelled
            && self.in_flight.retouch_scrub.is_none()
            && let Some(numbers) = before
        {
            self.in_flight.retouch_scrub = Some(numbers);
        }
        if apply {
            self.finish_retouch();
        } else if close || discard {
            self.discard_retouch();
        }
    }
}
