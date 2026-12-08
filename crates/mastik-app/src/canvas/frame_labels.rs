//! Frame name tags, set and list tabs, the set's `+` and the components chrome:
//! where each tag sits, what it says, what covers it and how it is painted.

use super::*;

impl MastikApp {
    /// The frame whose name tag is under `screen`. `.rev()`: the list is paint
    /// order and [`Self::draw_frame_labels`] lets the last tag win the pixel.
    pub(super) fn frame_label_at(
        &self,
        ui: &egui::Ui,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        // Where a tag shows: a covered part answers for what covers it.
        self.canvas_tags().into_iter().rev().find(|id| {
            self.frame_label(ui, *id, rect, ppp).is_some_and(|(r, _)| {
                r.contains(screen)
                    && (self.label_on_top(*id)
                        || self
                            .uncovered(*id, r, rect, ppp)
                            .iter()
                            .any(|p| p.contains(screen)))
            })
        })
    }

    /// Every layer whose tag the canvas shows, in paint order: those that wear one
    /// ([`MastikApp::tagged`]), then the entered instance, which takes one wherever
    /// it sits and paints last.
    pub(super) fn canvas_tags(&self) -> Vec<NodeId> {
        let mut ids = self.tagged();
        // A list frame wears its tab while selected, wherever it sits on the page.
        let doc = &self.session.doc;
        for l in mastik_core::list::lists(doc) {
            if !ids.contains(&l) && doc.page_of(l) == Some(self.session.page) && self.list_tabbed(l)
            {
                ids.push(l);
            }
        }
        if let Some(entered) = self.entered_instance() {
            ids.retain(|id| *id != entered);
            ids.push(entered);
        }
        ids
    }

    /// Whether list `l` wears its tab off the page's top level: while selected,
    /// as every content badge does. The List card says when its table is empty.
    fn list_tabbed(&self, l: NodeId) -> bool {
        self.session.selection.contains(l)
    }

    /// Where a frame's name tag sits, and its text: above the top-left corner and
    /// *outside* the frame, so it never covers artwork.
    pub(crate) fn frame_label(
        &self,
        ui: &egui::Ui,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<(egui::Rect, std::sync::Arc<egui::Galley>)> {
        const PT: f32 = LABEL_PT;
        const INSET_X: f32 = 5.0;
        const GAP_Y: f32 = 5.0;

        let node = self.session.doc.get(id)?;
        let is_main = node.component();
        let entered = self.entered_instance() == Some(id);
        let is_list = node.list().is_some();
        // An entered instance is tagged wherever it sits: the tag says how to leave.
        // A list is tagged where `canvas_tags` puts it, so an annotation's mark
        // never hangs off a tab that is not drawn.
        let tabbed = is_list && self.list_tabbed(id);
        if !crate::app::wears_tag(&self.session.doc, id) && !entered && !tabbed {
            return None;
        }
        if !self.shown_visible(id) {
            return None;
        }
        let corner = self.selection_quad(id, rect, ppp)?[0];
        // A tag off the canvas is not laid out. It sits within three lines above
        // the corner and runs right from it, no wider than `reach`: the name plus
        // room for a mode, a count or a main's name, at a generous advance a glyph.
        let shown = crate::private::layer(&self.session.doc, id);
        let reach = (shown.chars().count() + 80) as f32 * PT * 1.5;
        if corner.x > rect.right()
            || corner.x + reach < rect.left()
            || corner.y < rect.top()
            || corner.y - 3.0 * PT > rect.bottom()
        {
            return None;
        }
        let doc = &self.session.doc;
        // A component set's tag is a tab: glyph, name, then the clash or (while
        // selected) the variant count. `PLACEHOLDER` leaves the ink to
        // `Painter::galley`, so one layout draws selected or not.
        let is_set = node.set().is_some();
        let clashing = mastik_core::variant::set_of(doc, id)
            .is_some_and(|s| mastik_core::variant::clashes(doc, s).contains(&id));
        let mut job = egui::text::LayoutJob::default();
        let glyph = |job: &mut egui::text::LayoutJob, g: &str, ink| {
            job.append(g, 0.0, egui::TextFormat::simple(theme::icon_font(PT), ink));
        };
        let words = |job: &mut egui::text::LayoutJob, t: &str, lead: f32, ink| {
            job.append(
                t,
                lead,
                egui::TextFormat::simple(egui::FontId::proportional(PT), ink),
            );
        };
        // Every mode the node sets follows its name on every tag, dim, in
        // collection order; an inherited one stays off the canvas.
        let t = doc.variables();
        let modes: Vec<&str> = t
            .modes()
            .filter(|m| node.modes().contains(&m.id))
            .map(|m| m.name.as_str())
            .collect();
        let mode_word = |job: &mut egui::text::LayoutJob, ink| {
            if !modes.is_empty() {
                words(job, &format!("· {}", modes.join(" · ")), 4.0, ink);
            }
        };
        // The frame the assistant works in leads its tag with the scope glyph
        // while the panel is open, the one mark it makes on the canvas.
        let scoped = self.assistant.open && !self.prefs.private && self.scoped_to(id);
        let scope_mark = |job: &mut egui::text::LayoutJob| {
            if scoped {
                glyph(job, icon::SCOPE_FRAME, egui::Color32::PLACEHOLDER);
            }
        };
        if is_list {
            // A list's tag is a set's tab: the data glyph, its name and the rows
            // it draws, or *No rows* in the warning ink, or *Missing data*.
            scope_mark(&mut job);
            glyph(&mut job, icon::TABLE, egui::Color32::PLACEHOLDER);
            words(&mut job, &shown, 4.0, egui::Color32::PLACEHOLDER);
            let (count, ink) = crate::list_data::list_count(doc, id);
            words(&mut job, &format!("\u{b7} {count}"), 4.0, ink);
        } else if is_set {
            scope_mark(&mut job);
            glyph(&mut job, icon::VARIANT_SET, egui::Color32::PLACEHOLDER);
            words(&mut job, &shown, 4.0, egui::Color32::PLACEHOLDER);
            mode_word(&mut job, theme::text::dim());
            if let Some(clash) = crate::panels::clash_text(doc, id) {
                job.append(
                    icon::WARNING,
                    8.0,
                    egui::TextFormat::simple(theme::icon_font(PT), theme::text::strong()),
                );
                words(&mut job, &clash, 3.0, theme::text::strong());
            } else if self.session.selection.contains(id) {
                let n = mastik_core::variant::variants(doc, id).len();
                let count = crate::ui::count(n, "variant");
                words(&mut job, &count, 8.0, theme::text::dim());
            }
        } else if is_main {
            // A filled hexagon on a violet chip: the outline glyph holds the cell
            // unpainted and `draw_frame_labels` paints `ui::paint_hexagon_filled` in it.
            scope_mark(&mut job);
            if clashing {
                glyph(&mut job, icon::WARNING, egui::Color32::PLACEHOLDER);
            }
            glyph(&mut job, icon::HEXAGON, egui::Color32::TRANSPARENT);
            words(&mut job, &shown, 4.0, egui::Color32::PLACEHOLDER);
            mode_word(&mut job, color::COMPONENT_INK_DIM);
            if self.session.selection.contains(id) {
                let n = self.instances_of(id).len();
                let count = crate::ui::count(n, "instance");
                words(&mut job, &count, 8.0, color::COMPONENT_INK_DIM);
            }
        } else if mastik_core::component::instance_root(doc, id) == Some(id) {
            // An instance: outline hexagon and a violet label, trailing its main's
            // name when renamed, or saying how to leave when entered. Only while
            // selected or entered, since it picks like a group and the tag is no handle.
            if !self.session.selection.contains(id) && !entered {
                return None;
            }
            scope_mark(&mut job);
            glyph(&mut job, icon::HEXAGON, egui::Color32::PLACEHOLDER);
            if entered {
                words(
                    &mut job,
                    &format!("Editing {shown}"),
                    4.0,
                    egui::Color32::PLACEHOLDER,
                );
                words(&mut job, "· Esc to leave", 4.0, color::COMPONENT_DIM);
            } else {
                words(&mut job, &shown, 4.0, egui::Color32::PLACEHOLDER);
                mode_word(&mut job, color::COMPONENT_DIM);
                let main = mastik_core::component::main_of(doc, id);
                let main_name = main
                    .and_then(|m| doc.get(m))
                    .map(|m| m.name().to_string())
                    .unwrap_or_default();
                if let Some(main) = main
                    && !main_name.is_empty()
                    && main_name != node.name()
                {
                    let main_name = crate::private::layer(doc, main);
                    words(&mut job, &main_name, 6.0, color::COMPONENT_DIM);
                }
            }
        } else {
            scope_mark(&mut job);
            if clashing {
                glyph(&mut job, icon::WARNING, egui::Color32::PLACEHOLDER);
            }
            words(
                &mut job,
                &shown,
                if clashing || scoped { 4.0 } else { 0.0 },
                egui::Color32::PLACEHOLDER,
            );
            mode_word(&mut job, ground_text(self.session.preview_ground(), 179));
        }
        // No wider than the frame's top edge, so a long name never runs over the
        // next frame's tag; a tag always keeps room for its glyph and a few letters.
        let quad = self.selection_quad(id, rect, ppp)?;
        let edge = (quad[1] - quad[0]).length() - INSET_X;
        job.wrap = egui::text::TextWrapping {
            max_width: edge.max(PT * 4.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let galley = ui.painter().layout_job(job);
        let size = galley.size();
        if is_set || is_list {
            // Fused to the frame's top edge.
            let min = egui::pos2(corner.x, corner.y - size.y - SET_TAB_PAD.y * 2.0);
            let tab = egui::Rect::from_min_size(min, size + SET_TAB_PAD * 2.0);
            return Some((tab, galley));
        }
        if is_main {
            // A point wider at the right while it ends on the name, not the count.
            let tail = if self.session.selection.contains(id) {
                0.0
            } else {
                1.0
            };
            let min = egui::pos2(
                corner.x + INSET_X - CHIP_PAD.x,
                corner.y - GAP_Y - size.y - CHIP_PAD.y * 2.0,
            );
            return Some((
                egui::Rect::from_min_size(min, size + CHIP_PAD * 2.0 + egui::vec2(tail, 0.0)),
                galley,
            ));
        }
        let min = egui::pos2(corner.x + INSET_X, corner.y - GAP_Y - size.y);
        Some((egui::Rect::from_min_size(min, size), galley))
    }

    /// The instance the user is working inside — the nearest instance root at or
    /// above [`MastikApp::entered_group`] — whose tag is a path and whose edge is
    /// dashed. At or above, so the chrome stays while the user steps further in.
    fn entered_instance(&self) -> Option<NodeId> {
        self.entered_group
            .and_then(|g| mastik_core::component::instance_root(&self.session.doc, g))
    }

    /// The hue of the whole selection's chrome (handles, size badge): `COMPONENT`
    /// when every selected layer is a main or an instance, `SELECT` otherwise.
    pub(super) fn selection_hue(&self) -> egui::Color32 {
        let ids = self.session.selection.ids();
        if !ids.is_empty()
            && ids
                .iter()
                .all(|id| chrome_hue(&self.session.doc, *id) == color::COMPONENT)
        {
            color::COMPONENT
        } else {
            color::SELECT
        }
    }

    /// Where the `+` of the one selected component set sits: the middle of its
    /// bottom edge, or `None` when the selection is not a single set on screen.
    pub(super) fn set_plus(&self, rect: egui::Rect, ppp: f32) -> Option<(NodeId, egui::Pos2)> {
        let set = self.session.selection.single()?;
        if !mastik_core::variant::is_set(&self.session.doc, set) || !self.shown_visible(set) {
            return None;
        }
        let q = self.selection_quad(set, rect, ppp)?;
        Some((set, q[2] + (q[3] - q[2]) / 2.0))
    }

    /// The selected set whose `+` is under `screen` — a disc of [`SET_PLUS_R`]
    /// and the pick slop.
    pub(super) fn set_plus_at(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        let (set, at) = self.set_plus(rect, ppp)?;
        (at.distance(screen) <= SET_PLUS_R + PICK_SLOP_PX).then_some(set)
    }

    /// A selected set's `+`: a disc on its bottom edge's middle, in the tab's
    /// ground and border, lifted by the hover ground under the pointer as a
    /// floating button is; a click adds a variant. Drawn over the selection outline.
    pub(super) fn draw_set_plus(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some((_, at)) = self.set_plus(rect, ppp) else {
            return;
        };
        let hovered = painter
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|p| p.distance(at) <= SET_PLUS_R + PICK_SLOP_PX);
        painter.circle(
            at,
            SET_PLUS_R,
            theme::color::card(),
            egui::Stroke::new(1.0, theme::color::card_border()),
        );
        if hovered {
            painter.circle_filled(at, SET_PLUS_R - 0.5, color::hover());
        }
        painter.text(
            at,
            egui::Align2::CENTER_CENTER,
            icon::PLUS,
            theme::icon_font(crate::ui::CLOSE_GLYPH_PT),
            match hovered {
                true => color::text(),
                false => theme::text::strong(),
            },
        );
    }

    /// The components chrome over the artwork, violet so that it reads over any
    /// fill and stroke beneath:
    /// - **a selected main's instances** each get a hairline round their box;
    /// - **an entered instance** keeps a dashed boundary; its tag
    ///   ([`Self::frame_label`]) says how to leave.
    pub(super) fn draw_component_chrome(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let doc = &self.session.doc;
        let hair = egui::Stroke::new(1.0, color::COMPONENT);
        let outline = |q: [egui::Pos2; 4]| {
            for i in 0..4 {
                painter.line_segment([q[i], q[(i + 1) % 4]], hair);
            }
        };
        for main in self.session.selection.ids() {
            if !doc.get(*main).is_some_and(|n| n.component()) {
                continue;
            }
            for inst in self.instances_of(*main) {
                // Another page's are not on this canvas.
                if doc.page_of(inst) == Some(self.session.page)
                    && self.shown_visible(inst)
                    && let Some(q) = self.selection_quad(inst, rect, ppp)
                {
                    outline(q);
                }
            }
        }
        let Some(entered) = self.entered_instance() else {
            return;
        };
        let Some(q) = self.selection_quad(entered, rect, ppp) else {
            return;
        };
        let edge = egui::Stroke::new(1.0, color::COMPONENT);
        let closed = [q[0], q[1], q[2], q[3], q[0]];
        ui::dashed_poly(painter, &closed, edge, ui::Dash::Outline);
    }

    /// Every frame's name, drawn under the selection chrome.
    pub(crate) fn draw_frame_labels(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        for id in self.canvas_tags() {
            let Some((label, galley)) = self.frame_label(ui, id, rect, ppp) else {
                continue;
            };
            // The assistant's scoped frame takes the selection's ink; a main's chip
            // and an instance's tag stay violet, their scope glyph the mark.
            let scoped = self.assistant.open && !self.prefs.private && self.scoped_to(id);
            let is_set = self.session.doc.get(id).is_some_and(|n| n.set().is_some());
            // A set's resting hairline lies on the page round the set, not in its tab.
            if is_set && let Some(q) = self.selection_quad(id, rect, ppp) {
                let ink = set_outline(self.session.preview_ground());
                let stroke = egui::Stroke::new(1.0, ink);
                for i in 0..4 {
                    painter.line_segment([q[i], q[(i + 1) % 4]], stroke);
                }
            }
            // A tag sits in the stacking of its frame: what is drawn above that
            // frame covers it, except while it is selected, so a dragged frame keeps
            // its name in sight.
            let pieces = match self.label_on_top(id) {
                true => vec![label],
                false => self.uncovered(id, label, rect, ppp),
            };
            for piece in pieces {
                let clipped = painter.with_clip_rect(piece.intersect(painter.clip_rect()));
                self.paint_frame_label(&clipped, id, label, galley.clone(), scoped);
            }
        }
    }

    /// Whether `id`'s tag draws and picks over everything: selected, the
    /// entered instance, whose tag says how to leave, or the assistant's scope.
    pub(super) fn label_on_top(&self, id: NodeId) -> bool {
        self.session.selection.contains(id)
            || self.entered_instance() == Some(id)
            || (self.assistant.open && !self.prefs.private && self.scoped_to(id))
    }

    /// The parts of tag rect `label` that no top-level layer stacked above `id`'s
    /// own top-level layer covers, on screen.
    ///
    /// A frame covers its box (a box stands in for a rotated one). Any other layer
    /// covers what it paints ([`mastik_core::paints_at`]), [`carve`]d out cell by
    /// cell, read through its gesture in flight so a dragged layer covers where
    /// it is drawn. `paints_at` reads the committed shapes, so while a gesture
    /// draws a layer near the tag otherwise than moved — reshaped, restacked,
    /// or as a ghost — the tag is drawn whole until the gesture lands.
    pub(super) fn uncovered(
        &self,
        id: NodeId,
        label: egui::Rect,
        rect: egui::Rect,
        ppp: f32,
    ) -> Vec<egui::Rect> {
        let doc = &self.session.doc;
        let top = doc
            .ancestors(id)
            .take_while(|a| *a != self.session.page)
            .last()
            .unwrap_or(id);
        let Some(siblings) = doc.get(self.session.page).map(|n| n.children()) else {
            return vec![label];
        };
        let Some(at) = siblings.iter().position(|s| *s == top) else {
            return vec![label];
        };
        let mut pieces = vec![label];
        let (_, _, over) = self.session.render_inputs();
        let gesture = self.session.has_gesture_preview();
        let page = self.session.page;
        if gesture && (over.children_of(page).is_some() || over.ghosts_of(page).next().is_some()) {
            return pieces;
        }
        // The tag's world box, to pass over the layers nowhere near it.
        let corners = [label.left_top(), label.right_bottom()].map(|p| self.to_world(p, rect, ppp));
        let reach = mastik_core::kurbo::Rect::from_points(corners[0], corners[1]);
        // Each painted layer that reaches the tag, with the map from where the
        // gesture draws it to where the document holds it.
        let mut shapes: Vec<(NodeId, mastik_core::kurbo::Affine)> = Vec::new();
        for above in &siblings[at + 1..] {
            if !self.shown_visible(*above) {
                continue;
            }
            let frame = doc
                .get(*above)
                .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }));
            if frame {
                let Some(q) = self.selection_quad(*above, rect, ppp) else {
                    continue;
                };
                let cover = egui::Rect::from_points(&q);
                pieces = pieces
                    .into_iter()
                    .flat_map(|p| rect_minus(p, cover))
                    .collect();
                if pieces.is_empty() {
                    return pieces;
                }
                continue;
            }
            // Inclusive: a level line's bounds have no height.
            let near = self.session.preview_world_bounds(*above).is_some_and(|b| {
                b.x0 <= reach.x1 && b.x1 >= reach.x0 && b.y0 <= reach.y1 && b.y1 >= reach.y0
            });
            if near && gesture && reshaped_in(doc, over, *above) {
                return vec![label];
            }
            let held = self.session.resolved.world_transform(*above);
            let drawn = self.session.preview_world_transform(*above);
            if let (true, Some(held), Some(drawn)) = (near, held, drawn) {
                shapes.push((*above, held * drawn.inverse()));
            }
        }
        if shapes.is_empty() {
            return pieces;
        }
        let res = &self.session.resolved;
        carve(&pieces, |p| {
            let world = self.to_world(p, rect, ppp);
            shapes
                .iter()
                .any(|(id, back)| mastik_core::paints_at(res, doc, *id, *back * world))
        })
    }

    /// One frame's tag at `label`, into `painter` (clipped to what shows of it).
    fn paint_frame_label(
        &self,
        painter: &egui::Painter,
        id: NodeId,
        label: egui::Rect,
        galley: std::sync::Arc<egui::Galley>,
        scoped: bool,
    ) {
        // A main's violet chip and filled hexagon, selected or not.
        if self.session.doc.get(id).is_some_and(|n| n.component()) {
            painter.rect_filled(label, 3.0, color::COMPONENT);
            let at = label.min + CHIP_PAD;
            if let Some(cell) = galley.rows.first().and_then(|r| {
                r.glyphs
                    .iter()
                    .find(|g| g.chr.to_string() == icon::HEXAGON)
                    .map(|g| g.logical_rect().translate(r.pos.to_vec2()))
            }) {
                // A point above the cell's centre, which sat low.
                crate::ui::paint_hexagon_filled(
                    painter,
                    at + cell.center().to_vec2() - egui::vec2(0.0, 1.0),
                    LABEL_PT,
                    color::COMPONENT_INK,
                );
            }
            painter.galley(at, galley, color::COMPONENT_INK);
            return;
        }
        // An instance's tag, violet selected or not.
        if mastik_core::component::instance_root(&self.session.doc, id) == Some(id) {
            painter.galley(label.min, galley, color::COMPONENT);
            return;
        }
        let is_set = self.session.doc.get(id).is_some_and(|n| n.set().is_some());
        let is_list = self.session.doc.get(id).is_some_and(|n| n.list().is_some());
        if is_set || is_list {
            // A set's or a list's tab, neutral selected or not, its text the
            // selection's ink while scoped. A list's has no hairline: the
            // selection draws its box.
            painter.rect(
                label,
                egui::CornerRadius {
                    nw: 3,
                    ne: 3,
                    sw: 0,
                    se: 0,
                },
                theme::color::card(),
                egui::Stroke::new(1.0, theme::color::card_border()),
                egui::StrokeKind::Inside,
            );
            let ink = if scoped {
                color::SELECT
            } else {
                theme::text::strong()
            };
            painter.galley(label.min + SET_TAB_PAD, galley, ink);
            return;
        }
        let ink = if self.session.selection.contains(id) || scoped {
            color::SELECT
        } else {
            // The dark theme's muted alpha in either theme: the page, not the
            // chrome, sets this ink.
            ground_text(self.session.preview_ground(), MUTED_ON_PAGE)
        };
        painter.galley(label.min, galley, ink);
    }
}
