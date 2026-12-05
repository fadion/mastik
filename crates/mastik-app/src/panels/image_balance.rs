//! The image card's Balance fold: a tone strip over three signed rows, the
//! colour balance `ImageAdjust::balance` holds.

use super::inspector::{AmountRow, image_amount_row};
use super::paint::{self, PaintSlot};
use crate::app::MastikApp;
use crate::ui;
use eframe::egui;
use mastik_core::{BalanceAxis, BalanceTone, Brush, ImageRef, NodeId};

/// Where the fold remembers which tone its rows edit, per layer.
fn tone_id(id: NodeId) -> egui::Id {
    egui::Id::unique(("image-balance-tone", id))
}

impl MastikApp {
    /// The Balance fold's body: the tone strip, a dot on each tone with an amount
    /// off zero, and the picked tone's three axes as rows `field_w` wide.
    pub(super) fn image_balance_rows(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        img: &ImageRef,
        field_w: f32,
    ) {
        let a = img.adjust;
        let picked = ui
            .ctx()
            .data(|d| d.get_temp::<usize>(tone_id(id)))
            .unwrap_or(0)
            .min(BalanceTone::ALL.len() - 1);
        let moved = BalanceTone::ALL.map(|t| a.balance[t.index()].iter().any(|v| *v != 0.0));
        let width = field_w + ui::CARD_COL_GAP + ui::CONTROL_H;
        if let Some(i) = ui::segmented(
            ui,
            width,
            ui::SEGMENT_CELL_H,
            BalanceTone::ALL.len(),
            picked,
            |p, i, rect, on| {
                ui::segment_label_marked(p, rect, BalanceTone::ALL[i].label(), on, moved[i])
            },
        ) {
            ui.ctx().data_mut(|d| d.insert_temp(tone_id(id), i));
        }
        let tone = BalanceTone::ALL[picked];
        for axis in BalanceAxis::ALL {
            let row = AmountRow {
                label: axis.label(),
                hint: axis.hint(),
                range: -1.0..=1.0,
                scale: 100.0,
                degrees: false,
            };
            let value = a.balance[tone.index()][axis.index()];
            let (resp, v, reset) = image_amount_row(ui, field_w, &row, value);
            self.valve_slot(
                &resp,
                id,
                slot,
                paint::map_image(brush, |r| r.adjust.set_balance(tone, axis, v)),
            );
            if reset {
                self.write_slot(
                    id,
                    slot,
                    paint::map_image(brush, |r| r.adjust.set_balance(tone, axis, 0.0)),
                );
            }
        }
    }
}
