//! The colour picker's Mesh face: the line counts and the mixing, the points
//! picked on the canvas (`crate::overlays::mesh_handles`) in the stop bar's place, and the
//! plane, hue and value row below, which edit every picked point at once.

use super::paint::PaintSlot;
use super::picker::STOP_ROW_H;
use crate::app::MastikApp;
use crate::theme::{self, icon};
use crate::ui;
use eframe::egui;
use mastik_core::mesh::{LINES, MeshGradient};
use mastik_core::{Brush, NodeId};
use std::collections::BTreeSet;

impl MastikApp {
    /// The Columns and Rows fields and the ends button, whose menu holds the
    /// mixing alone. The fields count the lines inside the edges, so a plain
    /// mesh reads 0 and each split adds one. A new count lays the lines out
    /// evenly again, each point taking the colour the mesh had there.
    pub(super) fn mesh_controls(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        brush: &Brush,
    ) {
        let Brush::Mesh(m) = brush else {
            return;
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            // As the radial's CX and CY split the room the ends button leaves.
            let fw = (ui.available_width() - ui::CARD_COL_GAP - (ui::CONTROL_H + ui::CARD_COL_GAP))
                / 2.0;
            // The two edge lines are always there and never counted.
            const EDGES: usize = 2;
            let inner = |n: usize| (n - EDGES) as f64;
            let lines = inner(*LINES.start())..=inner(*LINES.end());
            for (tip, glyph, across) in [
                ("Columns inside the edges", icon::COLUMNS, true),
                ("Rows inside the edges", icon::ROWS, false),
            ] {
                let mut n = match across {
                    true => inner(m.cols),
                    false => inner(m.rows),
                };
                let resp = ui::value_field(
                    ui,
                    egui::vec2(fw, ui::CONTROL_H),
                    ui::Prefix::Icon(glyph),
                    &mut n,
                    ui::Scrub::whole(0.1).range(lines.clone()),
                    |d| d.custom_formatter(ui::number(0)),
                )
                .on_hover_text(tip);
                let n = (n.max(0.0).round() as usize + EDGES).clamp(*LINES.start(), *LINES.end());
                let (rows, cols) = match across {
                    true => (m.rows, n),
                    false => (n, m.cols),
                };
                // Laid out from the mesh as committed, not the scrub's preview, so
                // scrubbing back to its counts gives it back unchanged.
                let base = self.committed_mesh(node, slot).unwrap_or_else(|| m.clone());
                let next = match (rows, cols) {
                    n if n == (m.rows, m.cols) => brush.clone(),
                    n if n == (base.rows, base.cols) => Brush::Mesh(base),
                    _ => Brush::Mesh(base.resized(rows, cols)),
                };
                if self.valve_slot(&resp, node, slot, next) && (rows, cols) != (m.rows, m.cols) {
                    self.clear_mesh_points();
                }
            }
            self.ends_button(ui, node, slot, brush);
        });
    }

    /// The picked points in the stop bar's place: a swatch of their colour, how
    /// many and where; with none, how to pick them.
    pub(super) fn mesh_points_row(&mut self, ui: &mut egui::Ui, brush: &Brush, width: f32) {
        const CHIP: f32 = 16.0;
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, STOP_ROW_H), egui::Sense::hover());
        let Brush::Mesh(m) = brush else {
            return;
        };
        let p = ui.painter();
        let font = egui::FontId::proportional(ui::CONTROL_PT);
        let picked = self.mesh_picked_points(brush);
        if picked.is_empty() {
            p.text(
                row.left_center(),
                egui::Align2::LEFT_CENTER,
                "Pick points on the canvas",
                font,
                theme::text::faint(),
            );
            return;
        }
        let colours: Vec<_> = picked.iter().map(|i| m.points[*i].colour).collect();
        let chip = match colours.iter().all(|c| *c == colours[0]) {
            true => ui::Swatch::Solid(ui::color_to_egui(colours[0])),
            false => ui::Swatch::Mixed,
        };
        let at = egui::Rect::from_min_size(
            egui::pos2(row.min.x, row.center().y - CHIP * 0.5),
            egui::vec2(CHIP, CHIP),
        );
        ui::paint_swatch(p, at, theme::color::card(), chip);
        let count = match picked.len() {
            1 => "1 point".to_string(),
            n => format!("{n} points"),
        };
        let counted = p.text(
            egui::pos2(at.max.x + 8.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            count,
            font.clone(),
            theme::text::strong(),
        );
        p.text(
            egui::pos2(counted.max.x + 8.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            picked_where(m, &picked),
            font,
            theme::text::faint(),
        );
    }

    /// The picked points `brush` still has, in the order they were picked.
    pub(crate) fn mesh_picked_points(&self, brush: &Brush) -> Vec<usize> {
        let (Brush::Mesh(m), Some(p)) = (brush, self.doc_now.picker.as_ref()) else {
            return Vec::new();
        };
        p.mesh_points
            .iter()
            .copied()
            .filter(|i| *i < m.points.len())
            .collect()
    }

    /// Whether the open picker's mesh has a point picked.
    pub(super) fn mesh_picked(&self, brush: &Brush) -> bool {
        !self.mesh_picked_points(brush).is_empty()
    }

    /// The point the colour controls read: the first picked, else the first.
    pub(crate) fn mesh_index(&self, brush: &Brush) -> usize {
        self.mesh_picked_points(brush).first().copied().unwrap_or(0)
    }

    /// The mesh a layer's fill or stroke `slot` holds in the document, under any
    /// preview: a selection's shared row read from its first paint target, which
    /// holds it as every target does. `None` for another slot or brush.
    pub(super) fn committed_mesh(
        &self,
        node: NodeId,
        slot: PaintSlot,
    ) -> Option<mastik_core::mesh::MeshGradient> {
        use mastik_core::PaintTarget;
        let doc = &self.session.doc;
        let (node, slot) = match slot {
            PaintSlot::Selection(target, i) => {
                let ids = self.session.selection.ids();
                let first = *mastik_core::build::paint_targets(doc, ids).first()?;
                match target {
                    PaintTarget::Fill => (first, PaintSlot::Fill(i)),
                    PaintTarget::Stroke => (first, PaintSlot::Stroke(i)),
                }
            }
            s => (node, s),
        };
        let paint = doc.get(node)?.paint();
        let source = match slot {
            PaintSlot::Fill(i) => &paint.fills.get(i)?.brush,
            PaintSlot::Stroke(i) => &paint.strokes.get(i)?.brush,
            _ => return None,
        };
        match source.literal()? {
            Brush::Mesh(m) => Some(m.clone()),
            _ => None,
        }
    }

    /// Unpick every mesh point; whether any was picked, for `Escape`'s ladder.
    pub(crate) fn clear_mesh_points(&mut self) -> bool {
        match &mut self.doc_now.picker {
            Some(p) if !p.mesh_points.is_empty() => {
                p.mesh_points.clear();
                true
            }
            _ => false,
        }
    }

    /// `brush` with the colour the controls gave one picked point given to every
    /// picked point, when it is the open picker's mesh and only that point's colour
    /// changed, or none did (the first picked point's own colour asked for again).
    /// Every other brush is returned as it is.
    pub(crate) fn spread_mesh_colour(&self, id: NodeId, slot: PaintSlot, brush: Brush) -> Brush {
        let Brush::Mesh(next) = &brush else {
            return brush;
        };
        let Some(p) = self
            .doc_now
            .picker
            .as_ref()
            .filter(|p| p.node == id && p.slot == slot)
        else {
            return brush;
        };
        let Some(Brush::Mesh(was)) = self.slot_brush(id, slot) else {
            return brush;
        };
        if p.mesh_points.len() < 2 || was.points.len() != next.points.len() {
            return brush;
        }
        let changed: Vec<usize> = (0..next.points.len())
            .filter(|i| was.points[*i] != next.points[*i])
            .collect();
        // The first picked point given the colour it already has still asks for
        // it on every picked point: the controls read it while the rest differ.
        // Not a write that changed the mesh itself (its opacity, smoothing,
        // repeat): that one asks for no colour. Judged against the committed mesh
        // as well, since `was` reads through the preview, and a valve's commit
        // frame writes the value its last frame previewed.
        let committed = self.session.committed_node(id).and_then(|n| {
            let paint = n.paint();
            let b = match slot {
                PaintSlot::Fill(i) => &paint.fills.get(i)?.brush,
                PaintSlot::Stroke(i) => &paint.strokes.get(i)?.brush,
                _ => return None,
            };
            match self.session.doc.resolve_brush(id, b).into_owned() {
                Brush::Mesh(m) => Some(m),
                _ => None,
            }
        });
        let moved_from = |m: &MeshGradient| {
            let mut as_was = m.clone();
            as_was.points.clone_from(&next.points);
            as_was != *next
        };
        let mesh_moved = moved_from(&was) || committed.as_ref().is_some_and(moved_from);
        let one = match changed[..] {
            [one] => one,
            [] if mesh_moved => return brush,
            [] => match p.mesh_points.first() {
                Some(&first) if first < next.points.len() => first,
                _ => return brush,
            },
            _ => return brush,
        };
        let (a, b) = (&was.points[one], &next.points[one]);
        if a.at != b.at || a.handles != b.handles || !p.mesh_points.contains(&one) {
            return brush;
        }
        let mut out = next.clone();
        for i in &p.mesh_points {
            if let Some(q) = out.points.get_mut(*i) {
                q.colour = b.colour;
            }
        }
        Brush::Mesh(out)
    }
}

/// Where the `picked` points of `m` sit, as the row says it: `Row 2 · Columns
/// 2–3`, counted from 1.
fn picked_where(m: &MeshGradient, picked: &[usize]) -> String {
    let rows: BTreeSet<usize> = picked.iter().map(|i| i / m.cols + 1).collect();
    let cols: BTreeSet<usize> = picked.iter().map(|i| i % m.cols + 1).collect();
    format!(
        "{} · {}",
        lines("Row", "Rows", &rows),
        lines("Column", "Columns", &cols)
    )
}

/// One line, a run as `2–4`, or a list as `1, 3`.
fn lines(one: &str, many: &str, at: &BTreeSet<usize>) -> String {
    let v: Vec<usize> = at.iter().copied().collect();
    match v.as_slice() {
        [only] => format!("{one} {only}"),
        [first, .., last] if last - first + 1 == v.len() => format!("{many} {first}–{last}"),
        _ => {
            let list: Vec<String> = v.iter().map(usize::to_string).collect();
            format!("{many} {}", list.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The row names one line, a run and a scattered set the way the app writes them.
    #[test]
    fn the_picked_points_row_says_where_they_are() {
        let m = MeshGradient::grid(3, 4, |_, _| mastik_core::peniko::Color::BLACK);
        assert_eq!(picked_where(&m, &[5, 6]), "Row 2 · Columns 2–3");
        assert_eq!(picked_where(&m, &[0]), "Row 1 · Column 1");
        assert_eq!(picked_where(&m, &[0, 8, 3]), "Rows 1, 3 · Columns 1, 4");
    }

    /// Switching a radial to a mesh gives each corner the colour the radial drew
    /// there: past its edge, so the last stop, not the middle of the ramp.
    /// flip: `paint::mesh_from` sampling with `offset_at` (projected onto the axis)
    /// → fails at the top-left corner.
    #[test]
    fn a_radial_becomes_a_mesh_of_what_it_drew_at_the_corners() {
        use super::super::paint::{PaintKind, convert, default_brush};
        use mastik_core::kurbo::Size;
        use mastik_core::peniko::Color;
        let size = Size::new(100.0, 100.0);
        let radial = default_brush(
            PaintKind::Radial,
            vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
            size,
        );
        let Brush::Mesh(m) = convert(&radial, PaintKind::Mesh, size) else {
            panic!("a mesh");
        };
        assert_eq!((m.rows, m.cols), (2, 2));
        assert_eq!(m.point(0, 0).unwrap().colour, Color::WHITE, "top left");
        assert_eq!(m.point(1, 1).unwrap().colour, Color::WHITE, "bottom right");
    }

    /// A shared mesh row over two selected layers lays a Columns scrub from the
    /// mesh as committed, not from the scrub's preview.
    /// flip: `committed_mesh` answering `None` for a selection's row → fails at
    /// "the committed mesh".
    #[test]
    fn a_shared_rows_scrub_starts_from_the_committed_mesh() {
        use mastik_core::kurbo::Size;
        use mastik_core::peniko::Color;
        use mastik_core::{Fill, NodeKind, Operation, Transaction, item::keyed_by_position};
        let ctx = crate::theme::test_context();
        let mut app = crate::app::MastikApp::headless(&ctx);
        let page = app.session.doc.first_page();
        let mesh = MeshGradient::grid(2, 2, |_, _| Color::BLACK);
        let fills = |m: &MeshGradient| {
            keyed_by_position([Fill {
                brush: Brush::Mesh(m.clone()).into(),
                visible: true,
            }])
        };
        let [a, b] = std::array::from_fn(|_| app.session.ids.mint());
        let mut ops = Vec::new();
        for (i, id) in [a, b].into_iter().enumerate() {
            ops.push(Operation::CreateNode {
                id,
                parent: page,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
            ops.push(Operation::SetFills {
                id,
                fills: fills(&mesh),
            });
        }
        assert!(app.commit_edit(Transaction(ops)));
        app.session.selection.set(vec![a, b]);
        let wider = mesh.resized(2, 3);
        let preview = [a, b].map(|id| Operation::SetFills {
            id,
            fills: fills(&wider),
        });
        app.session.set_preview(&Transaction(preview.to_vec()));
        let slot = PaintSlot::Selection(mastik_core::PaintTarget::Fill, 0);
        assert_eq!(
            app.committed_mesh(page, slot),
            Some(mesh),
            "the committed mesh"
        );
    }
}
