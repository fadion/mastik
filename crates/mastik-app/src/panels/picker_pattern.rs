//! The colour picker's Pattern face: the source tiled, a live preview, and the
//! layout, gap, scale and offset.

use super::paint::{PaintKind, PaintSlot};
use crate::app::MastikApp;
use crate::ui;
use eframe::egui;
use mastik_core::{Brush, NodeId};

impl MastikApp {
    /// The kind the picker's head lights: Pattern while a pattern waits for its
    /// first source, else `kind`.
    pub(super) fn shown_kind(&self, kind: PaintKind) -> PaintKind {
        match self.picker.as_ref().is_some_and(|p| p.pattern_wait) {
            true => PaintKind::Pattern,
            false => kind,
        }
    }

    /// The Pattern cell picked: a pattern of the last source used in this
    /// document, or, with none, the Pattern face waiting on its source list.
    pub(super) fn pick_pattern_kind(&mut self, node: NodeId, slot: PaintSlot, brush: &Brush) {
        if matches!(brush, Brush::Pattern(_)) {
            return;
        }
        match self.last_pattern_source(node) {
            Some(source) => {
                let mut p = mastik_core::pattern::PatternPaint::new(source);
                p.opacity = super::paint::alpha_of(brush);
                self.write_slot(node, slot, Brush::Pattern(p));
            }
            None => {
                if let Some(p) = &mut self.picker {
                    p.pattern_wait = true;
                }
            }
        }
    }

    /// The source a pattern fill used most recently in this document that `node`
    /// may tile, by the highest id among the layers using it.
    fn last_pattern_source(&self, node: NodeId) -> Option<NodeId> {
        let doc = &self.session.doc;
        mastik_core::pattern::users(doc)
            .into_iter()
            .filter(|(s, _)| mastik_core::pattern::refusal(doc, node, *s).is_none())
            .max_by_key(|(_, users)| users.iter().max().copied())
            .map(|(s, _)| s)
    }

    /// The Pattern face, `h` tall so the picker keeps one height across faces.
    pub(super) fn pattern_face(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        w: f32,
        h: f32,
    ) {
        let _ = (node, slot, brush);
        ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let _ = ui::CONTROL_H;
    }
}
