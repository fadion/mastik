//! The image card while retouching: a *Retouch* head with its ✕ in place of the
//! tab strip, the brush and its numbers, and what the dabs will write.

use super::inspector::{IMAGE_BODY_FALLBACK_H, image_body_h_id, menu_action};
use crate::app::MastikApp;
use crate::retouch::{Brush, SIZE_RANGE};
use crate::theme::{self, icon};
use crate::ui::{self, Prefix, Scrub};
use eframe::egui;
use mastik_core::NodeId;

impl MastikApp {
    /// The card in the retouch mode, in the image card's own `Area` and at its
    /// height, so leaving the mode puts the tabs back where they were.
    pub(super) fn retouch_card(&mut self, ui: &egui::Ui, row: egui::Rect, id: NodeId) {
        const MENU_W: f32 = crate::app::POPOVER_W;
        let ctx = ui.ctx().clone();
        let anchor = Self::popover_anchor(&ctx, row, MENU_W);
        let body_h = ctx
            .data(|d| d.get_temp::<f32>(image_body_h_id(false)))
            .unwrap_or(IMAGE_BODY_FALLBACK_H);
        let (mut close, mut discard) = (false, false);
        egui::Area::new(egui::Id::new(("image-edit", id)))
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
                    let top = ui.cursor().top();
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
                        ui::value_field(
                            ui,
                            egui::vec2(half, ui::CONTROL_H),
                            Prefix::Text("Size"),
                            &mut size,
                            Scrub::whole(0.25).range(lo..=hi),
                            |d| d.custom_formatter(ui::number(0)),
                        )
                        .on_hover_text("The brush across, in the picture's pixels — [ and ] step it");
                        r.size = size as f32;
                        let mut hard = f64::from(r.hardness) * 100.0;
                        ui::value_field(
                            ui,
                            egui::vec2(half, ui::CONTROL_H),
                            Prefix::Text("Hardness"),
                            &mut hard,
                            Scrub::whole(0.25).range(0.0..=100.0),
                            |d| d.suffix("%").custom_formatter(ui::number(0)),
                        )
                        .on_hover_text("How much of the brush paints at full strength before its edge softens");
                        r.hardness = (hard / 100.0) as f32;
                    });
                    if r.brush == Brush::Clone
                        && ui::switch_row(ui, "Aligned", r.aligned, crate::settings::SWITCH_H)
                            .on_hover_text("Keep the source the same distance from the brush from one dab to the next")
                            .clicked()
                    {
                        r.aligned = !r.aligned;
                    }
                    ui.label(
                        egui::RichText::new(r.brush.hint())
                            .size(ui::SMALL_PT)
                            .color(theme::text::faint()),
                    );
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.0;
                        ui.label(ui::eyebrow("This picture"));
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let dabs = match r.dabs() {
                            0 => "No dabs yet".to_string(),
                            n => format!(
                                "{} · Ctrl+Z takes back the last",
                                ui::count_as(n, "dab", "dabs")
                            ),
                        };
                        ui.label(egui::RichText::new(dabs).size(ui::SMALL_PT).color(theme::text::muted()));
                        // Shared pictures say so in amber, as Reduce picture's note does.
                        let (note, ink) = match r.layers {
                            0 | 1 => ("On this layer only".to_string(), theme::text::faint()),
                            n => (
                                format!("On {n} layers, all retouched together"),
                                theme::color::warn(),
                            ),
                        };
                        ui.label(egui::RichText::new(note).size(ui::SMALL_PT).color(ink));
                    });
                    let any = r.dabs() > 0;
                    let used = ui.cursor().top() - top;
                    let foot = ui::MENU_ROW_H + ui::CARD_ROW_GAP;
                    if body_h > used + foot {
                        ui.add_space(body_h - used - foot);
                    }
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if menu_action(ui, any, icon::ARROW_COUNTER_CLOCKWISE, "Discard dabs", &|on| match on {
                            true => "Throw the dabs away and keep the picture as it was".into(),
                            false => "Nothing painted yet".into(),
                        }) {
                            discard = true;
                        }
                    });
                });
            });
        if close || discard {
            self.discard_retouch();
        }
    }
}
