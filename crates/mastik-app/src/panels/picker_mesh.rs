//! The colour picker's Mesh face: the mesh's line counts and the colour of the
//! points picked on the canvas (`crate::mesh_handles`).

use super::paint::PaintSlot;
use crate::app::MastikApp;
use crate::ui;
use eframe::egui;
use mastik_core::{Brush, NodeId};

impl MastikApp {
    /// The Mesh face, `h` tall so the picker keeps one height across faces.
    pub(super) fn mesh_face(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        w: f32,
        h: f32,
    ) {
        let _ = (node, slot, brush);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Pick points on the canvas",
            egui::FontId::proportional(ui::SMALL_PT),
            crate::theme::text::faint(),
        );
    }
}
