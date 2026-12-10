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
            let (count, ink) = crate::data::lists::list_count(doc, id);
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
    /// covers what it paints ([`mastik_core::query::paints_at`]), [`carve`]d out cell by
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
            // Inclusive: a level line's bounds have no height. Asked first, a
            // lookup, so a page of screens in a grid costs a comparison a frame
            // rather than a quad and a visibility walk.
            let near = self.session.preview_world_bounds(*above).is_some_and(|b| {
                b.x0 <= reach.x1 && b.x1 >= reach.x0 && b.y0 <= reach.y1 && b.y1 >= reach.y0
            });
            if !near || !self.shown_visible(*above) {
                continue;
            }
            let frame = doc
                .get(*above)
                .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }));
            if frame {
                #[cfg(test)]
                frame_menu_door_tests::QUADS.with(|n| n.set(n.get() + 1));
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
            if gesture && reshaped_in(doc, over, *above) {
                return vec![label];
            }
            let held = self.session.resolved.world_transform(*above);
            let drawn = self.session.preview_world_transform(*above);
            if let (Some(held), Some(drawn)) = (held, drawn) {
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
                .any(|(id, back)| mastik_core::query::paints_at(res, doc, *id, *back * world))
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

#[cfg(test)]
mod frame_menu_door_tests {
    //! An occupied frame's name tag is a pick, and the context-menu door asks the same
    //! `pick_at_pointer` as the left-click; asserted on that chain, not `canvas_context_menu`.

    use super::*;
    use mastik_core::kurbo::Size;

    thread_local! {
        /// The frames above a tag `uncovered` has measured on this thread.
        pub(super) static QUADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A tag in a row of frames is tested only against the frames near it,
    /// not every frame stacked above it.
    /// flip: `uncovered` measuring every frame above before its box check →
    /// fails at the count.
    #[test]
    fn a_tag_is_tested_against_the_frames_near_it_only() {
        let mut app = MastikApp::headless(&crate::theme::test_context());
        let page = app.session.page;
        let mut first = None;
        for i in 0..60 {
            let id = app.session.ids.mint();
            let x = f64::from(i) * 300.0;
            let tx = mastik_core::edit::create_artboard(
                id,
                page,
                i as usize,
                Affine::IDENTITY,
                Point::new(x, 0.0),
                Point::new(x + 200.0, 200.0),
                mastik_core::peniko::Color::WHITE,
            );
            assert!(app.session.commit(tx));
            first.get_or_insert(id);
        }
        let first = first.unwrap();
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(0.0, 0.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let corner = app.selection_quad(first, rect, 1.0).expect("drawn")[0];
        let label =
            egui::Rect::from_min_size(corner - egui::vec2(0.0, 14.0), egui::vec2(160.0, 12.0));
        QUADS.with(|n| n.set(0));
        assert_eq!(
            app.uncovered(first, label, rect, 1.0),
            vec![label],
            "uncovered"
        );
        assert_eq!(
            QUADS.with(std::cell::Cell::get),
            0,
            "no frame near it measured"
        );
    }

    /// A 200×150 frame at world (100, 100) with one rect inside it, so
    /// `is_occupied_frame` is true and `pick_leaf` skips it.
    fn app_with_an_occupied_frame(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, inside) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 150.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((100.0, 100.0))),
                name: Some("Board".into()),
            },
            Operation::CreateNode {
                id: inside,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 40.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (800, 600);
        (app, frame)
    }

    /// A frame scrolled off the canvas has no tag, so neither the drawing nor a
    /// hover pick lays one out.
    /// flip: drop `frame_label`'s off-canvas return → fails at "scrolled far left".
    #[test]
    fn a_frame_off_the_canvas_has_no_tag() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, frame) = app_with_an_occupied_frame(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tagged = |app: &MastikApp| {
            let mut out = false;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| out = app.frame_label(ui, frame, rect, 1.0).is_some(),
            );
            out
        };
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(100.0, 75.0);
        assert!(tagged(&app), "the fixture: in view, tagged");
        app.session.camera.center = Point::new(6000.0, 75.0);
        assert!(!tagged(&app), "scrolled far left");
        app.session.camera.center = Point::new(100.0, -2000.0);
        assert!(!tagged(&app), "scrolled below");
    }

    /// A frame's tag under a frame stacked above it is cut where that frame
    /// covers it, the uncovered part kept, and shows whole while selected.
    /// flip: `uncovered` skipping the frames above → fails at "covered";
    /// `label_on_top` false for a selection → fails at "selected, on top".
    #[test]
    fn a_frames_tag_is_covered_by_a_frame_above_it() {
        let mut app = MastikApp::headless(&crate::theme::test_context());
        let page = app.session.page;
        let frame = |app: &mut MastikApp, a: Point, b: Point| {
            let id = app.session.ids.mint();
            let index = app.child_count(page);
            let tx = mastik_core::edit::create_artboard(
                id,
                page,
                index,
                Affine::IDENTITY,
                a,
                b,
                mastik_core::peniko::Color::WHITE,
            );
            assert!(app.session.commit(tx));
            id
        };
        let below = frame(&mut app, Point::new(0.0, 0.0), Point::new(200.0, 200.0));
        let above = frame(
            &mut app,
            Point::new(-100.0, -100.0),
            Point::new(100.0, 100.0),
        );
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(0.0, 0.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let corner = app.selection_quad(below, rect, 1.0).expect("drawn")[0];
        // A tag reaching past the frame above's right edge.
        let label =
            egui::Rect::from_min_size(corner - egui::vec2(0.0, 14.0), egui::vec2(160.0, 12.0));
        let cover = egui::Rect::from_points(&app.selection_quad(above, rect, 1.0).unwrap());
        assert!(
            cover.contains(label.min),
            "fixture: the frame above covers the tag's start"
        );
        let pieces = app.uncovered(below, label, rect, 1.0);
        assert!(
            pieces.iter().all(|p| !p.intersects(cover.shrink(0.5))),
            "covered"
        );
        assert!(!pieces.is_empty(), "the part past the cover kept");
        assert_eq!(
            app.uncovered(above, label, rect, 1.0),
            vec![label],
            "nothing above it"
        );
        app.session.selection.set_one(below);
        assert!(app.label_on_top(below), "selected, on top");
    }

    /// A frame's tag under any top-level layer stacked above it is cut where that
    /// layer paints, not where its box reaches: an oval crossing the tag hides the
    /// tag under its ink and leaves it showing in its box's empty corner.
    /// flip: `uncovered` skipping the layers that are not frames → fails at
    /// "under the oval's ink"; `reshaped_in` answering false → fails at "whole
    /// while the oval is reshaped".
    #[test]
    fn a_frames_tag_is_covered_by_what_any_layer_above_paints() {
        let mut app = MastikApp::headless(&crate::theme::test_context());
        let page = app.session.page;
        let id = app.session.ids.mint();
        let tx = mastik_core::edit::create_artboard(
            id,
            page,
            0,
            Affine::IDENTITY,
            Point::new(0.0, 0.0),
            Point::new(200.0, 200.0),
            mastik_core::peniko::Color::WHITE,
        );
        assert!(app.session.commit(tx));
        // An oval 70 across centred at (60, 25): its top reaches y = -10.
        let oval = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: oval,
            parent: page,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(70.0, 70.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((25.0, -10.0))),
            name: None,
        }])));
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(0.0, 0.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let at = |app: &MastikApp, x, y| app.to_screen(Point::new(x, y), rect, 1.0);
        let label = egui::Rect::from_min_max(at(&app, 0.0, -14.0), at(&app, 160.0, -2.0));
        let pieces = app.uncovered(id, label, rect, 1.0);
        let shows = |p: egui::Pos2| pieces.iter().any(|r| r.contains(p));
        assert!(!shows(at(&app, 60.0, -4.0)), "under the oval's ink");
        assert!(
            shows(at(&app, 30.0, -4.0)),
            "in the oval's box but off its ink"
        );
        assert!(shows(at(&app, 120.0, -8.0)), "past the oval");
        // A resize previewed shrinks the oval off the tag: the committed ink no
        // longer covers it, so the tag is drawn whole until the gesture lands.
        app.session
            .set_preview(&Transaction(vec![Operation::SetGeometry {
                id: oval,
                geometry: mastik_core::GeometryPatch::Size(Size::new(4.0, 4.0)),
            }]));
        assert!(app.session.has_gesture_preview(), "fixture: a gesture");
        let pieces = app.uncovered(id, label, rect, 1.0);
        assert_eq!(pieces, vec![label], "whole while the oval is reshaped");
    }

    /// A layer moved inside a top-level group is drawn where the preview puts
    /// it, so the tag is not carved by where it was: drawn whole until the
    /// gesture lands. A move of the group itself still carves through it.
    /// flip: `reshaped_in` ignoring a transform below the top → fails at "whole
    /// while a member moves".
    #[test]
    fn a_frames_tag_reads_a_grouped_layers_move() {
        let mut app = MastikApp::headless(&crate::theme::test_context());
        let page = app.session.page;
        let id = app.session.ids.mint();
        let tx = mastik_core::edit::create_artboard(
            id,
            page,
            0,
            Affine::IDENTITY,
            Point::new(0.0, 0.0),
            Point::new(200.0, 200.0),
            mastik_core::peniko::Color::WHITE,
        );
        assert!(app.session.commit(tx));
        // The same oval as above, in a group stacked over the frame.
        let [group, oval] = [(); 2].map(|_| app.session.ids.mint());
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: page,
                index: 1,
                kind: NodeKind::Group,
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::CreateNode {
                id: oval,
                parent: group,
                index: 0,
                kind: NodeKind::Ellipse {
                    size: Size::new(70.0, 70.0),
                    arc: Default::default(),
                },
                transform: Some(Affine::translate((25.0, -10.0))),
                name: None,
            },
        ])));
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(0.0, 0.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let at = |app: &MastikApp, x, y| app.to_screen(Point::new(x, y), rect, 1.0);
        let label = egui::Rect::from_min_max(at(&app, 0.0, -14.0), at(&app, 160.0, -2.0));
        let under = at(&app, 60.0, -4.0);
        let pieces = app.uncovered(id, label, rect, 1.0);
        assert!(
            !pieces.iter().any(|r| r.contains(under)),
            "fixture: under the grouped oval's ink"
        );
        // Along the tag, so the group still reaches it.
        let away = Affine::translate((105.0, -10.0));
        app.session
            .set_preview(&Transaction(vec![Operation::SetTransform {
                id: oval,
                transform: away,
            }]));
        assert!(app.session.has_gesture_preview(), "fixture: a gesture");
        let pieces = app.uncovered(id, label, rect, 1.0);
        assert_eq!(pieces, vec![label], "whole while a member moves");
        app.session
            .set_preview(&Transaction(vec![Operation::SetTransform {
                id: group,
                transform: Affine::translate((5.0, 0.0)),
            }]));
        let pieces = app.uncovered(id, label, rect, 1.0);
        assert_ne!(pieces, vec![label], "the group's own move carves");
    }

    /// A component set's tag is a tab on the frame's top edge; it adds the variant count
    /// while selected and names a clash, each clashing variant leading with the warning glyph.
    #[test]
    fn a_sets_tag_is_a_tab_with_its_count_and_its_clash() {
        use mastik_core::variant::{VariantProp, VariantSet};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, set) = app_with_an_occupied_frame(&ctx);
        let [a, b] = [(); 2].map(|_| app.session.ids.mint());
        let frame = |id, index| Operation::CreateNode {
            id,
            parent: set,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(20.0, 20.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        };
        let props = VariantSet {
            props: vec![VariantProp::new(
                "Size",
                vec!["Small".into(), "Large".into()],
            )],
        };
        let mut ops = vec![frame(a, 1), frame(b, 2)];
        for id in [a, b] {
            ops.push(Operation::SetComponent {
                id,
                component: true,
            });
        }
        ops.push(Operation::SetVariantSet {
            id: set,
            set: Some(props),
        });
        ops.push(Operation::SetVariant {
            id: a,
            values: vec!["Small".into()],
        });
        ops.push(Operation::SetVariant {
            id: b,
            values: vec!["Large".into()],
        });
        assert!(app.session.commit(Transaction(ops)));

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tag = |app: &MastikApp, id| {
            let mut out = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    let (r, g) = app.frame_label(ui, id, rect, 1.0).expect("a tag");
                    let top = app.selection_quad(id, rect, 1.0).expect("a quad")[0].y;
                    out = Some((r, g.text().to_string(), top));
                },
            );
            out.expect("the closure ran")
        };
        let (r, text, top) = tag(&app, set);
        assert!(
            (r.bottom() - top).abs() < 0.01,
            "fused to the edge: {r:?} over {top}"
        );
        assert!(!text.contains("variants"), "no count at rest: {text:?}");
        app.session.selection.set_one(set);
        assert!(tag(&app, set).1.ends_with("2 variants"));

        assert!(app.session.commit(Transaction(vec![Operation::SetVariant {
            id: b,
            values: vec!["Small".into()],
        }])));
        assert!(tag(&app, set).1.ends_with("2 variants are Small"));
        assert!(tag(&app, b).1.starts_with(icon::WARNING));
        assert!(tag(&app, a).1.starts_with(icon::WARNING));
        // Scoped while the assistant's panel is open, the tab leads with the scope glyph.
        // flip: `frame_label`'s set arm without `scope_mark` → fails here.
        app.scope_assistant_to(set);
        assert!(
            app.assistant.open && app.scoped_to(set),
            "fixture: scoped, panel open"
        );
        let text = tag(&app, set).1;
        assert!(
            text.starts_with(icon::SCOPE_FRAME),
            "the scope glyph leads: {text:?}"
        );
    }

    /// A selected set's `+` has its own hit route: the middle of the bottom edge,
    /// claimed ahead of the artwork and guides, only while the set is selected.
    /// flip: drop the `+` from `chrome_at` → fails at "a guide does not take it".
    #[test]
    fn a_selected_sets_plus_is_its_own_target() {
        let ctx = crate::theme::test_context();
        let (mut app, set) = app_with_a_set(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        app.session.selection.set_one(set);
        let (_, at) = app.set_plus(rect, 1.0).expect("a selected set has its +");
        let q = app.selection_quad(set, rect, 1.0).unwrap();
        assert!(
            (at.y - (q[2].y + q[3].y) / 2.0).abs() < 0.01,
            "on the bottom edge: {at:?} {q:?}"
        );
        assert_eq!(app.set_plus_at(at, rect, 1.0), Some(set));
        assert!(
            app.chrome_at(at, rect, 1.0, &None, false).is_some(),
            "a guide does not take it"
        );
        assert_eq!(
            app.set_plus_at(at + egui::vec2(0.0, -40.0), rect, 1.0),
            None,
            "inside the set is the artwork's"
        );
        app.session.selection.clear();
        assert_eq!(app.set_plus_at(at, rect, 1.0), None, "only while selected");
    }

    /// `app_with_an_occupied_frame`'s frame made a component set of one variant,
    /// *Small* — the frame's id, which is the set's.
    fn app_with_a_set(ctx: &egui::Context) -> (MastikApp, NodeId) {
        use mastik_core::variant::{VariantProp, VariantSet};
        crate::theme::install(ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, set) = app_with_an_occupied_frame(ctx);
        let small = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: small,
                parent: set,
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(20.0, 20.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetComponent {
                id: small,
                component: true,
            },
            Operation::SetVariantSet {
                id: set,
                set: Some(VariantSet {
                    props: vec![VariantProp::new("Size", vec!["Small".into()])],
                }),
            },
            Operation::SetVariant {
                id: small,
                values: vec!["Small".into()],
            },
        ])));
        (app, set)
    }

    /// The variants under `set`, counted.
    fn variants_in(app: &MastikApp, set: NodeId) -> usize {
        let doc = &app.session.doc;
        doc.get(set)
            .map(|n| {
                n.children()
                    .iter()
                    .filter(|c| doc.get(**c).is_some_and(|c| c.component()))
                    .count()
            })
            .unwrap_or(0)
    }

    /// A click on a selected set's `+` adds a variant through `normal_mode_input`;
    /// a click inside the set, off the disc, adds nothing.
    /// flip: delete the `+` arm from `normal_mode_input` → fails at "the click on the + adds one".
    #[test]
    fn a_click_on_a_sets_plus_adds_a_variant() {
        const AREA: egui::Rect = egui::Rect {
            min: egui::Pos2::ZERO,
            max: egui::Pos2::new(800.0, 600.0),
        };
        let ctx = crate::theme::test_context();
        let (mut app, set) = app_with_a_set(&ctx);
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(AREA),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let resp = ui.interact(
                    AREA,
                    egui::Id::unique("set-plus-probe"),
                    egui::Sense::click_and_drag(),
                );
                app.normal_mode_input(ui, &resp, AREA, 1.0);
            });
        };
        let click = |app: &mut MastikApp, at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(app, vec![egui::Event::PointerMoved(at)]);
            frame(app, vec![button(true)]);
            frame(app, vec![button(false)]);
        };
        app.session.selection.set_one(set);
        let (_, at) = app.set_plus(AREA, 1.0).expect("the +");
        assert_eq!(variants_in(&app, set), 1, "the fixture: one variant");

        click(&mut app, at + egui::vec2(0.0, -40.0));
        assert_eq!(
            variants_in(&app, set),
            1,
            "control: a click inside the set, off the disc, adds nothing"
        );
        app.session.selection.set_one(set);
        click(&mut app, at);
        assert_eq!(variants_in(&app, set), 2, "the click on the + adds one");
    }

    /// A press-drag on a selected set's `+` starts nothing and the cursor over it is the
    /// arrow; the disc sits on the bottom-middle resize handle, which only
    /// `begin_select_drag`'s early return keeps from arming.
    /// flip: `begin_select_drag`'s guard made `if false && …` → fails at "the set keeps its box";
    /// `chrome_at`'s `+` rung dropped → fails at "the arrow over the disc".
    #[test]
    fn a_press_drag_on_a_sets_plus_starts_nothing_and_shows_the_arrow() {
        const AREA: egui::Rect = egui::Rect {
            min: egui::Pos2::ZERO,
            max: egui::Pos2::new(800.0, 600.0),
        };
        let ctx = crate::theme::test_context();
        let (mut app, set) = app_with_a_set(&ctx);
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(AREA),
                events,
                ..Default::default()
            };
            let mut cursor = egui::CursorIcon::Default;
            let _ = ctx.run_ui(input, |ui| {
                let resp = ui.interact(
                    AREA,
                    egui::Id::unique("set-plus-drag-probe"),
                    egui::Sense::click_and_drag(),
                );
                app.normal_mode_input(ui, &resp, AREA, 1.0);
                cursor = app
                    .canvas_pointer(ui, &resp, AREA, 1.0)
                    .map_or(egui::CursorIcon::Default, |c| c.0);
            });
            cursor
        };
        app.session.selection.set_one(set);
        let (_, at) = app.set_plus(AREA, 1.0).expect("the +");
        let before = app
            .session
            .resolved
            .world_bounds(set)
            .expect("the set's box");
        let variants = variants_in(&app, set);

        frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        let cursor = frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        assert_eq!(cursor, egui::CursorIcon::Default, "the arrow over the disc");

        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut app, vec![button(at, true)]);
        for step in 1..=10 {
            let p = at + egui::vec2(0.0, 4.0 * step as f32);
            frame(&mut app, vec![egui::Event::PointerMoved(p)]);
        }
        let end = at + egui::vec2(0.0, 40.0);
        frame(&mut app, vec![button(end, false)]);
        frame(&mut app, Vec::new());

        assert_eq!(
            app.session.resolved.world_bounds(set),
            Some(before),
            "the set keeps its box"
        );
        assert_eq!(variants_in(&app, set), variants, "and no variant was added");
        assert!(
            matches!(app.doc_now.drag, Drag::None),
            "nothing is in flight"
        );
    }

    /// The components chrome, read off the frame's shapes: a main's hexagon chip, an
    /// instance's violet hairlines when its main is selected, an entered instance's
    /// violet dashed edge, a selected set's `+` disc.
    /// flip: drop `paint_hexagon_filled` → fails at "one filled hexagon"; draw the entered
    /// edge as four solid segments → fails at "dashed" (run alone, since the first flip
    /// hides it).
    #[test]
    fn the_components_chrome_paints_its_chip_hexagon_hairlines_dashes_and_disc() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let inst = main_with_an_instance(&mut app, main);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let shapes = |app: &MastikApp, labels: bool| {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    if labels {
                        app.draw_frame_labels(ui, ui.painter(), rect, 1.0);
                    } else {
                        app.draw_component_chrome(ui.painter(), rect, 1.0);
                        app.draw_set_plus(ui.painter(), rect, 1.0);
                    }
                },
            );
            out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>()
        };
        let segments = |shapes: &[egui::Shape], ink: egui::Color32| {
            shapes
                .iter()
                .filter(
                    |s| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.color == ink),
                )
                .count()
        };

        // The tags, the instance selected: the only state its tag shows in besides entered.
        app.session.selection.set_one(inst);
        let tags = shapes(&app, true);
        let chips = tags
            .iter()
            .filter(|s| matches!(s, egui::Shape::Rect(r) if r.fill == color::COMPONENT))
            .count();
        assert_eq!(chips, 1, "one chip — the main's, not the instance's");
        let hexagons = tags
            .iter()
            .filter(|s| {
                matches!(s, egui::Shape::Text(t)
                    if t.galley.text() == crate::theme::icon::HEXAGON_FILL
                        && t.fallback_color == color::COMPONENT_INK)
            })
            .count();
        assert_eq!(hexagons, 1, "one filled hexagon, on the main's chip");
        let mut inks: Vec<_> = tags
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() != crate::theme::icon::HEXAGON_FILL => {
                    Some(t.fallback_color)
                }
                _ => None,
            })
            .collect();
        inks.sort_by_key(|c| c.to_array());
        let mut want = vec![color::COMPONENT_INK, color::COMPONENT];
        want.sort_by_key(|c| c.to_array());
        assert_eq!(
            inks, want,
            "the chip's ink and the instance's violet tag (§15 D1001)"
        );

        app.session.selection.set_one(main);
        let chrome = shapes(&app, false);
        assert_eq!(
            segments(&chrome, color::COMPONENT),
            4,
            "four violet hairlines round the one instance"
        );

        app.session.selection.clear();
        app.entered_group = Some(inst);
        let chrome = shapes(&app, false);
        assert!(
            segments(&chrome, color::COMPONENT) > 8,
            "dashed: many short segments, not four sides — {}",
            segments(&chrome, color::COMPONENT)
        );
        app.entered_group = None;

        let (mut app, set) = app_with_a_set(&ctx);
        app.session.selection.set_one(set);
        let (_, at) = app.set_plus(rect, 1.0).expect("the +");
        let chrome = shapes(&app, false);
        assert!(
            chrome.iter().any(|s| matches!(s, egui::Shape::Circle(c)
                if c.fill == theme::color::card() && c.center == at && c.radius == SET_PLUS_R)),
            "the disc on the set's bottom edge"
        );
        assert!(
            chrome.iter().any(|s| matches!(s, egui::Shape::Text(t)
                if t.galley.text() == icon::PLUS && t.visual_bounding_rect().contains(at))),
            "and the plus glyph on it"
        );
    }

    /// `main` made a main by *Create component*, plus an instance of it 300 to its right; returns the instance.
    fn main_with_an_instance(app: &mut MastikApp, main: NodeId) -> NodeId {
        app.session.selection.set_one(main);
        app.create_component();
        assert!(
            app.session.doc.get(main).is_some_and(|n| n.component()),
            "the fixture's main"
        );
        let doc = &app.session.doc;
        let (tx, made) = mastik_core::build::insert_subtrees(
            doc,
            &mut app.session.ids,
            &[mastik_core::Placement {
                nodes: doc.capture_subtree(main).expect("the main"),
                parent: doc.first_page(),
                index: None,
            }],
            mastik_core::kurbo::Vec2::new(300.0, 0.0),
        );
        assert!(app.session.commit(tx));
        made[0]
    }

    /// A frame's tag names the mode it sets after its name (*Board · Dark*), not
    /// one it inherits.
    #[test]
    fn a_frames_tag_names_the_mode_it_sets_and_not_one_it_inherits() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, frame) = app_with_an_occupied_frame(&ctx);
        let (light, dark) = (app.session.ids.mint_mode(), app.session.ids.mint_mode());
        let mode = |id, name: &str| mastik_core::Mode {
            id,
            name: name.into(),
        };
        assert!(app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(light, "Light"),
                index: 0,
                cells: vec![],
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(dark, "Dark"),
                index: 1,
                cells: vec![],
            },
        ])));
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tag = |app: &MastikApp| {
            let mut out = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    let (_, g) = app.frame_label(ui, frame, rect, 1.0).expect("a tag");
                    out = Some(g.text().to_string());
                },
            );
            out.expect("the closure ran")
        };
        assert!(
            !tag(&app).contains('·'),
            "an inherited mode stays off the canvas"
        );
        assert!(app.session.commit(Transaction(vec![Operation::SetModes {
            id: frame,
            modes: vec![dark],
        }])));
        assert!(tag(&app).ends_with("· Dark"), "{:?}", tag(&app));
        // A main's chip names the mode too; flip: the main's arm without `mode_word` fails here.
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetComponent {
                    id: frame,
                    component: true,
                }]))
        );
        assert!(
            tag(&app).contains("· Dark"),
            "a main's chip: {:?}",
            tag(&app)
        );
    }

    /// A main's tag is a hexagon chip counting its instances while selected; an instance's
    /// trails its main's name, or says how to leave when entered; neither turns `color::SELECT`.
    /// flip: `draw_frame_labels` without the two component arms → fails at the hue assertion.
    #[test]
    fn a_mains_tag_is_a_chip_and_an_instances_tag_names_its_main() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let inst = main_with_an_instance(&mut app, main);
        assert!(app.session.commit(Transaction(vec![Operation::SetName {
            id: inst,
            name: "Mine".into(),
        }])));
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tag = |app: &MastikApp, id| {
            let mut out = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    let (_, g) = app.frame_label(ui, id, rect, 1.0).expect("a tag");
                    out = Some(g.text().to_string());
                },
            );
            out.expect("the closure ran")
        };
        app.session.selection.clear();
        let text = tag(&app, main);
        assert!(
            text.starts_with(icon::HEXAGON) && text.ends_with("Board"),
            "the glyph's cell, then the name: {text:?}"
        );
        app.session.selection.set_one(main);
        assert!(tag(&app, main).ends_with("1 instance"));
        app.session.selection.set_one(inst);
        let text = tag(&app, inst);
        assert!(
            text.starts_with(icon::HEXAGON) && text.contains("Mine") && text.ends_with("Board"),
            "renamed, it trails its main's name: {text:?}"
        );
        let child = app.session.doc.get(inst).unwrap().children()[0];
        app.entered_group = Some(inst);
        app.session.selection.set_one(child);
        let text = tag(&app, inst);
        assert!(
            text.contains("Editing Mine")
                && text.ends_with("Esc to leave")
                && !text.contains("Board"),
            "entered, how to leave: {text:?}"
        );
        app.entered_group = None;

        app.session.selection.set(vec![main, inst]);
        let mut inks = Vec::new();
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| app.draw_frame_labels(ui, ui.painter(), rect, 1.0),
        );
        // The main's filled hexagon is a glyph too; only the tags' own text counts.
        for clipped in &out.shapes {
            if let egui::Shape::Text(t) = &clipped.shape
                && t.galley.text() != crate::theme::icon::HEXAGON_FILL
            {
                inks.push(t.fallback_color);
            }
        }
        assert_eq!(inks.len(), 2, "two tags painted: {inks:?}");
        assert!(
            !inks.contains(&color::SELECT),
            "a component's tag never takes the accent: {inks:?}"
        );
    }

    /// A frame's name is light on a dark page and dark on a light one.
    /// flip: `draw_frame_labels` back on `theme::text::muted()` → fails at "dark on light grey".
    #[test]
    fn a_frames_name_takes_ink_against_the_page_ground() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, _) = app_with_an_occupied_frame(&ctx);
        app.session.selection.clear();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut ink_on = |ground: Color| {
            let page = app.session.page;
            assert!(
                app.session
                    .commit(Transaction(vec![Operation::SetPageGround {
                        id: page,
                        ground: Some(ground),
                    }]))
            );
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| app.draw_frame_labels(ui, ui.painter(), rect, 1.0),
            );
            let inks: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.fallback_color),
                    _ => None,
                })
                .collect();
            assert_eq!(inks.len(), 1, "the frame's one tag: {inks:?}");
            inks[0]
        };
        let lightness = |c: egui::Color32| {
            let [r, g, b, a] = c.to_srgba_unmultiplied();
            assert!(a > 0, "the tag is inked");
            (u32::from(r) + u32::from(g) + u32::from(b)) / 3
        };
        let on_dark = ink_on(Color::from_rgba8(30, 30, 30, 255));
        assert!(
            lightness(on_dark) > 128,
            "light on a dark page: {on_dark:?}"
        );
        let on_light = ink_on(Color::from_rgba8(229, 229, 229, 255));
        assert!(
            lightness(on_light) < 128,
            "dark on light grey: {on_light:?}"
        );
    }

    /// A component set's resting outline shows on the untouched page in both
    /// themes.
    /// flip: `draw_frame_labels` stroking the outline in `card_border()` → fails
    /// at the light theme's page.
    #[test]
    fn a_sets_outline_shows_on_the_page_in_both_themes() {
        use crate::theme::color::Theme;
        let ctx = crate::theme::test_context();
        let (app, _) = app_with_a_set(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        for theme in [Theme::Dark, Theme::Light] {
            crate::theme::apply(&ctx, theme);
            let page = crate::ui::color_to_egui(app.session.preview_ground());
            assert_eq!(page, color::canvas(), "{theme:?}: the untouched page");
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| app.draw_frame_labels(ui, ui.painter(), rect, 1.0),
            );
            let edges: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
                    _ => None,
                })
                .collect();
            assert_eq!(edges.len(), 4, "{theme:?}: the set's four edges");
            for ink in edges {
                let c = crate::theme::contrast(ink, page);
                assert!(c >= 1.4, "{theme:?}: the outline is {c:.2} on the page");
            }
        }
    }

    /// A main inside a frame wears no tag, as a nested frame does; a page frame, a
    /// set on the page and that set's variants keep theirs.
    /// flip: `wears_tag` tagging a main wherever it sits → fails at "a main inside a frame".
    #[test]
    fn a_main_inside_a_frame_wears_no_tag() {
        let ctx = crate::theme::test_context();
        let (mut app, board) = app_with_an_occupied_frame(&ctx);
        let root = app.session.doc.first_page();
        let [inner, a, b] = [(); 3].map(|_| app.session.ids.mint());
        let frame = |id, parent, x: f64| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(30.0, 20.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((x, 400.0))),
            name: None,
        };
        assert!(app.session.commit(Transaction(vec![
            frame(inner, board, 0.0),
            frame(a, root, 0.0),
            frame(b, root, 100.0),
        ])));
        for id in [inner, a, b] {
            app.session.selection.set_one(id);
            app.create_component();
            assert!(app.session.doc.get(id).is_some_and(|n| n.component()));
        }
        app.session.selection.set(vec![a, b]);
        app.combine_as_variants();
        let doc = &app.session.doc;
        let set = doc.get(a).and_then(|n| n.parent()).expect("in a set");
        assert!(doc.get(set).is_some_and(|n| n.set().is_some()), "the set");
        assert!(!crate::app::wears_tag(doc, inner), "a main inside a frame");
        assert!(crate::app::wears_tag(doc, board), "the page frame");
        assert!(crate::app::wears_tag(doc, set), "the set on the page");
        assert!(crate::app::wears_tag(doc, a), "its variant");
        // The size badge says what the missing tag would have.
        assert_eq!(size_badge_marks(doc, &[inner]), [icon::HEXAGON_FILL]);
        assert!(size_badge_marks(doc, &[a]).is_empty(), "the tag says it");
    }

    /// Only page frames and mains wear tags: a frame or an instance inside another
    /// frame, a main or an instance has none, while the mains and the instance on
    /// the page keep theirs; an entered instance is tagged wherever it sits.
    /// flip: tag every frame in `wears_tag` → fails at "an instance inside a frame";
    /// `canvas_tags` without the entered instance → fails at "its tag is on the canvas".
    #[test]
    fn nested_frames_and_instances_wear_no_tag() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let (inner, icon) = (app.session.ids.mint(), app.session.ids.mint());
        let root = app.session.doc.first_page();
        let frame = |id, parent, index, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(30.0, 20.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((8.0, 8.0))),
            name: Some(name.into()),
        };
        assert!(app.session.commit(Transaction(vec![
            frame(inner, main, 1, "Inner"),
            frame(icon, root, 1, "Icon"),
        ])));
        app.session.selection.set_one(icon);
        app.create_component();
        let doc = &app.session.doc;
        let (tx, made) = mastik_core::build::insert_subtrees(
            doc,
            &mut app.session.ids,
            &[mastik_core::Placement {
                nodes: doc.capture_subtree(icon).expect("the icon"),
                parent: main,
                index: None,
            }],
            mastik_core::kurbo::Vec2::ZERO,
        );
        assert!(app.session.commit(tx));
        let nested = made[0];
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tagged = |app: &mut MastikApp, id| {
            app.session.selection.set_one(id);
            let mut out = false;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| out = app.frame_label(ui, id, rect, 1.0).is_some(),
            );
            out
        };
        assert!(!tagged(&mut app, nested), "an instance inside a frame");

        let inst = main_with_an_instance(&mut app, main);
        let copy = |app: &MastikApp, name: &str| {
            *app.session
                .doc
                .get(inst)
                .unwrap()
                .children()
                .iter()
                .find(|c| app.session.doc.get(**c).is_some_and(|n| n.name() == name))
                .expect("the instance's copy")
        };
        let (inner_copy, icon_copy) = (copy(&app, "Inner"), copy(&app, "Icon"));
        assert!(tagged(&mut app, main), "the main's chip");
        assert!(tagged(&mut app, icon), "the other main's chip");
        assert!(tagged(&mut app, inst), "the instance's tag");
        assert!(!tagged(&mut app, inner), "a plain frame inside the main");
        assert!(!tagged(&mut app, nested), "an instance inside the main");
        assert!(!tagged(&mut app, inner_copy), "a frame inside the instance");
        assert!(
            !tagged(&mut app, icon_copy),
            "an instance inside the instance"
        );

        // Entered, a nested instance takes a tag, and paints it and answers a click
        // as any other tag does.
        app.entered_group = Some(nested);
        assert!(
            tagged(&mut app, nested),
            "an entered instance inside a frame"
        );
        let mut picked = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                let (r, g) = app.frame_label(ui, nested, rect, 1.0).expect("the tag");
                assert!(g.text().contains("Editing Icon"), "{:?}", g.text());
                picked = app.frame_label_at(ui, r.center(), rect, 1.0);
            },
        );
        assert_eq!(picked, Some(nested), "its tag is on the canvas");
    }

    /// A group instance on its page wears the tag a frame instance does, shown
    /// while it is selected; inside a frame it wears none.
    /// flip: `wears_tag` tagging a group only as a main → fails at "a group instance on its page".
    #[test]
    fn a_group_instance_on_its_page_wears_a_tag() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, board) = app_with_an_occupied_frame(&ctx);
        let root = app.session.doc.first_page();
        let [group, dot] = [(); 2].map(|_| app.session.ids.mint());
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 1,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((40.0, 400.0))),
                name: Some("Badge".into()),
            },
            Operation::CreateNode {
                id: dot,
                parent: group,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ])));
        let inst = main_with_an_instance(&mut app, group);
        let doc = &app.session.doc;
        assert!(matches!(
            doc.get(inst).map(|n| n.kind()),
            Some(NodeKind::Group)
        ));
        assert_eq!(mastik_core::component::instance_root(doc, inst), Some(inst));
        let (tx, made) = mastik_core::build::insert_subtrees(
            doc,
            &mut app.session.ids,
            &[mastik_core::Placement {
                nodes: doc.capture_subtree(group).expect("the main"),
                parent: board,
                index: None,
            }],
            mastik_core::kurbo::Vec2::ZERO,
        );
        assert!(app.session.commit(tx));
        let nested = made[0];
        let doc = &app.session.doc;
        assert!(
            crate::app::wears_tag(doc, inst),
            "a group instance on its page"
        );
        assert!(
            !crate::app::wears_tag(doc, nested),
            "a group instance in a frame"
        );
        assert!(size_badge_marks(doc, &[inst]).is_empty(), "the tag says it");
        assert_eq!(size_badge_marks(doc, &[nested]), [icon::HEXAGON]);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tag = |app: &mut MastikApp, selected: bool| {
            match selected {
                true => app.session.selection.set_one(inst),
                false => app.session.selection.set_one(board),
            }
            let mut out = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    out = app
                        .frame_label(ui, inst, rect, 1.0)
                        .map(|(_, g)| g.text().to_string())
                },
            );
            out
        };
        let shown = tag(&mut app, true);
        assert!(
            shown.as_deref().is_some_and(|t| t.contains("Badge")),
            "a selected group instance: {shown:?}"
        );
        assert_eq!(tag(&mut app, false), None, "unselected, no tag");
    }

    /// An instance's tag shows only while selected or entered (a frame's name and a
    /// main's chip always show), and a selected main does not bring it along.
    /// flip: `frame_label` without its selected-or-entered return → fails at "unselected, no tag".
    #[test]
    fn an_instances_tag_shows_only_while_it_is_selected_or_entered() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let plain = app.session.ids.mint();
        let root = app.session.doc.first_page();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: plain,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(50.0, 50.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((100.0, 400.0))),
            name: Some("Plain".into()),
        }])));
        let inst = main_with_an_instance(&mut app, main);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let tagged = |app: &MastikApp, id| {
            let mut out = false;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| out = app.frame_label(ui, id, rect, 1.0).is_some(),
            );
            out
        };

        app.session.selection.clear();
        assert!(
            tagged(&app, plain),
            "the control: a frame's name, unselected"
        );
        assert!(tagged(&app, main), "the control: a main's chip, unselected");
        assert!(!tagged(&app, inst), "unselected, no tag");
        app.session.selection.set_one(main);
        assert!(!tagged(&app, inst), "nor with only its main selected");
        app.session.selection.set_one(inst);
        assert!(tagged(&app, inst), "selected, its tag");
        let child = app.session.doc.get(inst).unwrap().children()[0];
        app.entered_group = Some(inst);
        app.session.selection.set_one(child);
        assert!(tagged(&app, inst), "entered, its path");
    }

    /// A selected main's outline, handles and size badge take `COMPONENT`; a layer inside
    /// keeps `SELECT`; a mixed selection keeps each outline's hue, handles and badge `SELECT`.
    /// flip: `chrome_hue` always answering `SELECT` → fails at "the main's outline".
    #[test]
    fn a_components_selection_chrome_takes_the_component_hue() {
        use egui::epaint::ColorMode;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let _inst = main_with_an_instance(&mut app, main);
        let child = app.session.doc.get(main).unwrap().children()[0];
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let shapes = |app: &mut MastikApp| {
            let mut shapes = Vec::new();
            for _ in 0..2 {
                shapes = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(rect),
                            ..Default::default()
                        },
                        |ui| app.canvas_ui(ui),
                    )
                    .shapes;
            }
            shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>()
        };
        let outlines = |s: &[egui::Shape], hue| {
            s.iter()
                .filter(|s| {
                    matches!(s, egui::Shape::Path(p)
                        if p.closed && p.fill == egui::Color32::TRANSPARENT
                            && p.stroke.color == ColorMode::Solid(hue))
                })
                .count()
        };
        let handles = |s: &[egui::Shape], hue| {
            s.iter()
                .filter(|s| matches!(s, egui::Shape::Rect(r) if r.stroke.color == hue))
                .count()
        };
        let badge = |s: &[egui::Shape], hue| {
            s.iter()
                .any(|s| matches!(s, egui::Shape::Path(p) if p.closed && p.fill == hue))
        };

        app.session.selection.set_one(main);
        let s = shapes(&mut app);
        assert_eq!(outlines(&s, color::COMPONENT), 1, "the main's outline");
        assert_eq!(handles(&s, color::COMPONENT), 4, "its four handles");
        assert!(badge(&s, color::COMPONENT), "its size badge");

        app.session.selection.set_one(child);
        let s = shapes(&mut app);
        assert_eq!(
            outlines(&s, color::SELECT),
            1,
            "a layer inside keeps SELECT"
        );
        assert_eq!(outlines(&s, color::COMPONENT), 0);
        assert!(badge(&s, color::BADGE));

        app.session.selection.set(vec![main, child]);
        let s = shapes(&mut app);
        assert_eq!(outlines(&s, color::COMPONENT), 1, "mixed: the main's own");
        assert_eq!(handles(&s, color::COMPONENT), 0, "mixed: SELECT handles");
        assert!(badge(&s, color::BADGE), "mixed: the plain badge");
    }

    /// A headless app holding one 40×40 rect on its page, and the rect.
    fn app_with_a_rect() -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(&crate::theme::test_context());
        let page = app.session.page;
        let id = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent: page,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(40.0, 40.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        app.session.mark_clean();
        (app, id)
    }

    /// A double-click on a rect outlines it and takes the node tool to its points;
    /// leaving with nothing edited gives back the rect, under its own id, with no
    /// redo and no unsaved mark.
    /// flip: `settle_trial_outline` never taking back → fails at "the rect again".
    #[test]
    fn a_double_clicked_shape_left_unedited_is_the_shape_again() {
        let (mut app, rect) = app_with_a_rect();
        app.double_click_pick(Some(rect), Point::new(20.0, 20.0));
        let [path] = app.session.selection.ids() else {
            panic!("one layer selected");
        };
        let path = *path;
        assert!(app.is_path(path), "outlined to a path");
        assert_eq!(app.tool, Tool::Node, "editing its points");
        app.settle_trial_outline();
        assert!(
            app.is_path(path),
            "still on trial while its points are edited"
        );

        app.choose_tool(Tool::Select);
        app.settle_trial_outline();
        assert!(
            matches!(
                app.session.doc.get(rect).map(|n| n.kind()),
                Some(NodeKind::Rect { .. })
            ),
            "the rect again"
        );
        assert!(app.session.doc.get(path).is_none(), "the path gone");
        assert_eq!(app.session.selection.ids(), [rect], "the rect selected");
        assert!(!app.session.history.can_redo(), "no redo left behind");
        assert!(!app.session.is_dirty(), "no unsaved mark");
    }

    /// A trial outline saved before it is taken back leaves the document unsaved,
    /// since the file holds the outline.
    /// flip: `rewind` restoring the mark's unsaved flag alone → fails at "unsaved".
    #[test]
    fn a_trial_outline_taken_back_after_a_save_stays_unsaved() {
        let (mut app, rect) = app_with_a_rect();
        app.double_click_pick(Some(rect), Point::new(20.0, 20.0));
        app.session.mark_saved(std::path::PathBuf::from("x.mastik"));
        assert!(!app.session.is_dirty(), "the fixture saved the outline");
        app.choose_tool(Tool::Select);
        app.settle_trial_outline();
        assert!(
            matches!(
                app.session.doc.get(rect).map(|n| n.kind()),
                Some(NodeKind::Rect { .. })
            ),
            "the rect again"
        );
        assert!(app.session.is_dirty(), "unsaved");
    }

    /// Leaving for the library takes an untouched trial outline back first.
    /// flip: `go_to_dashboard` without `end_trial_outline` → fails at "the rect again".
    #[test]
    fn leaving_the_document_takes_a_trial_outline_back() {
        let (mut app, rect) = app_with_a_rect();
        app.double_click_pick(Some(rect), Point::new(20.0, 20.0));
        app.go_to_dashboard();
        assert!(
            matches!(
                app.session.doc.get(rect).map(|n| n.kind()),
                Some(NodeKind::Rect { .. })
            ),
            "the rect again"
        );
        assert!(app.trial_outline.is_none(), "the trial over");
    }

    /// A trial outline whose path was edited stays a path, edit and all, when
    /// editing ends.
    /// flip: `settle_trial_outline` ignoring the revision → fails at "with its edit".
    #[test]
    fn a_double_clicked_shape_once_edited_stays_a_path() {
        let (mut app, rect) = app_with_a_rect();
        app.double_click_pick(Some(rect), Point::new(20.0, 20.0));
        let path = app.session.selection.ids()[0];
        app.points.set_one(path, (0, 0));
        let before = app.session.revision();
        app.nudge_points(Vec2::new(5.0, 0.0));
        let edited = app.session.revision();
        assert_ne!(edited, before, "the fixture moved a point");
        app.session.selection.clear();
        app.settle_trial_outline();
        assert!(app.is_path(path), "kept");
        assert_eq!(app.session.revision(), edited, "with its edit");
        assert!(app.trial_outline.is_none(), "and the trial over");
    }

    /// A double-click on an instance's own background steps in, as `Enter` does.
    /// flip: `double_click_pick` without its instance arm → `entered_group` stays empty.
    #[test]
    fn a_double_click_on_an_instances_background_enters_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let inst = main_with_an_instance(&mut app, main);
        let middle = app
            .session
            .resolved
            .world_bounds(inst)
            .expect("bounds")
            .center();
        assert_eq!(
            app.pick_leaf(middle),
            Some(inst),
            "the fixture: its background"
        );
        app.double_click_pick(Some(inst), middle);
        assert_eq!(app.entered_group, Some(inst));
    }

    /// An instance picks like a group, its empty background included, while its
    /// main (an ordinary occupied frame) leaves the background to the marquee.
    /// flip: `pick_leaf` without its instance clause → `None` on the instance's background.
    #[test]
    fn an_instance_picks_like_a_group() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, main) = app_with_an_occupied_frame(&ctx);
        let inst = main_with_an_instance(&mut app, main);
        let middle = |id| {
            app.session
                .resolved
                .world_bounds(id)
                .expect("bounds")
                .center()
        };
        assert_eq!(app.pick_leaf(middle(main)), None, "a main is a frame (D22)");
        assert_eq!(app.pick_leaf(middle(inst)), Some(inst));
        let child = app.session.doc.get(inst).unwrap().children()[0];
        assert_eq!(
            mastik_core::query::group_chain(&app.session.doc, child, None),
            vec![inst],
            "a click on its child resolves to the instance"
        );
        let main_child = app.session.doc.get(main).unwrap().children()[0];
        assert!(
            mastik_core::query::group_chain(&app.session.doc, main_child, None).is_empty(),
            "a main's child stays directly clickable"
        );
    }

    /// An occupied frame's name tag resolves to the frame through `pick_at_pointer`
    /// (the tag is its only handle); the emptied frame is the control.
    /// flip: `pick_at_pointer` body replaced by `self.pick_leaf(world)` → fails at the first assertion (`None`).
    #[test]
    fn an_occupied_frames_name_tag_resolves_to_the_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (mut app, frame) = app_with_an_occupied_frame(&ctx);

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let ppp = 1.0;
        let mut answers = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                let tag = app
                    .frame_label(ui, frame, rect, ppp)
                    .expect("the frame draws a name tag")
                    .0
                    .center();
                let world = app.to_world(tag, rect, ppp);
                answers = Some((
                    app.pick_at_pointer(ui, tag, world, rect, ppp),
                    app.pick_leaf(world),
                ));
            },
        );
        let (chain, leaf) = answers.expect("the closure ran");

        assert_eq!(
            chain,
            Some(frame),
            "the tag is the only handle an occupied frame has, and both doors must \
             resolve it to the frame"
        );
        assert_eq!(
            leaf, None,
            "fixture: `pick_leaf` alone answers nothing there, which is what sent \
             the menu to `Target::Canvas`"
        );

        let inside = app.session.doc.get(frame).expect("frame").children()[0];
        app.session
            .commit(Transaction(vec![Operation::DeleteNode { id: inside }]));
        assert_eq!(
            app.pick_leaf(Point::new(200.0, 175.0)),
            Some(frame),
            "control: an empty frame is picked by `pick_leaf` on its own body, so \
             the tag was never its only door — this test is about the occupied case"
        );
    }

    /// Where two name tags coincide — a page frame's and a main's laid on it, corner
    /// on corner — the tag painted last (the main's) is the one a click picks; paint order and
    /// pick are asserted together so neither can be flipped alone.
    /// flip: remove `.rev()` from `frame_label_at` → fails at the pick assertion (`Page` for `Header`).
    #[test]
    fn the_name_tag_you_can_read_is_the_one_a_click_picks() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (page, header) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: page,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 400.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Page".into()),
            },
            // On the page above the other, as only a layer on its page wears a tag.
            Operation::CreateNode {
                id: header,
                parent: root,
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 80.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Header".into()),
            },
            Operation::SetComponent {
                id: header,
                component: true,
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.canvas_px = (800, 600);

        assert_eq!(
            app.artboards(),
            vec![page, header],
            "the fixture rests on `artboards()` being depth-first paint order, so \
             the inner frame is last — if that changes, this test is about \
             something else"
        );

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let ppp = 1.0;
        let mut answers = None;
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                let outer = app
                    .frame_label(ui, page, rect, ppp)
                    .expect("the page draws a name tag")
                    .0;
                let inner = app
                    .frame_label(ui, header, rect, ppp)
                    .expect("the header draws a name tag")
                    .0;
                let over = outer.intersect(inner);
                let at = over.center();
                answers = Some((
                    over,
                    at,
                    app.frame_label_at(ui, at, rect, ppp),
                    // Inside both bodies: a tag is drawn outside its frame, so `target_artboard` answers `None` at it.
                    app.target_artboard(Point::new(200.0, 40.0))
                        .map(|(id, _)| id),
                ));
                app.draw_frame_labels(ui, ui.painter(), rect, ppp);
            },
        );
        let (over, at, picked, target) = answers.expect("the closure ran");

        assert!(
            over.width() > 1.0 && over.height() > 1.0,
            "the fixture has to put the two tags on top of each other, or there is \
             no ambiguity to resolve; the overlap was {over:?}"
        );

        let on_screen = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t)
                    if t.galley.rect.translate(t.pos.to_vec2()).contains(at) =>
                {
                    Some(t.galley.text().to_owned())
                }
                _ => None,
            })
            .next_back();
        assert!(
            on_screen.as_deref().is_some_and(|t| t.ends_with("Header")),
            "the inner frame's tag is painted last and is therefore the only word \
             legible at that point: {on_screen:?}"
        );

        assert_eq!(
            picked,
            Some(header),
            "and a click there has to take the frame whose name is under the \
             pointer. `Page` means the word on screen and the frame selected are \
             two different frames — and `hover_target` outlined the wrong one \
             before the click"
        );

        // The control, green either way: every other reader of `artboards()` answers the inner frame.
        assert_eq!(
            target,
            Some(header),
            "control: `target_artboard` takes the last match at the same point"
        );
    }
}
