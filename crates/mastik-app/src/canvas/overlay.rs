//! The canvas's own chrome, drawn with egui over the Vello texture: hover and
//! key outlines, the node tool's points, measures, layout grids and tracks, the
//! selection frame and its handles, the size badge, the drop indicator, and
//! `draw_canvas`, which lays them all down in order.

use super::*;

impl MastikApp {
    /// Whether the **selection's** chrome is suppressed this frame — outline,
    /// handles, size badge, pivot marker and key layer's trace: a path, image or
    /// pen gesture edited in place ([`Self::editing_in_place`]), or a value being
    /// edited in the inspector (`ChromeHold`). Never hides the pen's own overlay.
    /// [`Self::draw_grid_tracks`] asks the two halves separately.
    pub(crate) fn chrome_hidden(&self) -> bool {
        self.editing_in_place() || self.chrome_hold.holding()
    }

    /// Whether the canvas marks the visual centres: the toggle is on, and nothing is
    /// moving the selection. A drag or a field's scrub previews new geometry the
    /// marks, weighed on the committed document, would lag behind.
    pub(crate) fn visual_marks_shown(&self) -> bool {
        self.align_visual
            && self.mode == Mode::Normal
            && self.drag.is_none()
            && !self.session.has_gesture_preview()
    }

    /// The visual centres of the layers the Align card's centre buttons would move
    /// by weight: the outermost selected, less the key layer, whose centre is the
    /// target. Weighed again only when the document, the selection or its key
    /// changes, and not at all past [`VISUAL_MARKS_MAX`] layers to weigh.
    pub(crate) fn visual_centre_marks(&mut self) -> Vec<Point> {
        let rev = self.session.revision();
        let ids = self.session.selection.ids().to_vec();
        let key = self.session.selection.key();
        if let Some(m) = &self.visual_marks
            && m.rev == rev
            && m.ids == ids
            && m.key == key
        {
            return m.marks.clone();
        }
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let members = mastik_core::build::outermost(doc, &ids);
        let target = key.filter(|_| members.len() > 1);
        let marks: Vec<Point> = match visual_marks_weight(doc, res, &members) > VISUAL_MARKS_MAX {
            true => Vec::new(),
            false => members
                .iter()
                .filter(|id| Some(**id) != target)
                .filter_map(|id| mastik_core::centroid::visual_centre(doc, res, *id))
                .map(|c| c.at())
                .collect(),
        };
        self.visual_marks = Some(VisualMarks {
            rev,
            ids,
            key,
            marks: marks.clone(),
        });
        marks
    }

    /// The first two of [`Self::chrome_hidden`]'s reasons: a path, an image or a
    /// gradient being edited on the canvas, the pen's included, or a warp's
    /// envelope open over the selection.
    pub(crate) fn editing_in_place(&self) -> bool {
        self.pen.is_some()
            || self.edited_path().is_some()
            || self.edited_image().is_some()
            || self.gradient_handles_up()
            || self.warp.is_some()
    }

    /// Outline whatever the pointer is over but has not selected: the exact shape,
    /// so it says what a click will pick; a frame or a group by its box.
    fn draw_hover_outline(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        // Waiting for a path or a brush, only what the click would take rings
        // (`draw_blend_spine`, `draw_brush_path`).
        if !self.hover_chrome_live()
            || self.blend_picking()
            || self.brush_picking()
            || self.pattern_picking()
        {
            return;
        }
        if self.tool == Tool::Text {
            let Some(p) = resp.hover_pos() else { return };
            let Some(id) = self.text_layer_at(self.to_world(p, rect, ppp)) else {
                return;
            };
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
            return;
        }
        // A layer wearing link dots stays ringed while the pointer is on a dot
        // outside it.
        let Some(target) = self
            .link_hover()
            .or_else(|| self.hover_target(ui, rect, ppp, resp))
        else {
            return;
        };

        // 3px, readable over any artwork; a component's in its own hue.
        let stroke = egui::Stroke::new(HOVER_RING_PX, chrome_hue(&self.session.doc, target));
        self.stroke_outlines(
            painter,
            target,
            rect,
            ppp,
            stroke,
            self.outline_view(stroke),
        );
    }

    /// The path the open *Blend shapes* card follows, dashed in the accent, and
    /// while it waits for one, the path under the pointer it would take, ringed
    /// in the accent as the hover outline rings a layer.
    fn draw_blend_spine(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if let Some(id) = self.blend.shown_spine()
            && let Some(path) = self.session.resolved.local_path(&self.session.doc, id)
            && let Some(world) = self.session.preview_world_transform(id)
        {
            let stroke = egui::Stroke::new(1.5, color::SELECT);
            for sub in self.flatten_to_screen(&(world * path), rect, ppp) {
                painter.extend(sub.dashed(stroke, 6.0, 4.0));
            }
        }
        if self.blend_picking()
            && let Some(p) = resp.hover_pos()
            && let Some(id) = self.blend_spine_at(self.to_world(p, rect, ppp))
        {
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
        }
    }

    /// Onion skin's copies for this frame and their stamp, in Motion mode
    /// while it is on (`motion::onion_ghosts`); none, under stamp 0, otherwise.
    /// Built again only when the document, the scope, the playhead or the
    /// selection moved.
    pub(crate) fn onion_now(&mut self) -> (u64, std::sync::Arc<[mastik_render::Ghost]>) {
        let motion = &self.session.motion;
        let Some(at) = motion.at().filter(|_| motion.onion) else {
            self.onion = None;
            return (0, std::sync::Arc::from([]));
        };
        let onion = crate::motion::Onion::of(
            self.onion.take(),
            &self.session.doc,
            &self.session.resolved,
            self.session.revision(),
            at,
            self.session.selection.ids(),
        );
        let out = (onion.stamp, onion.ghosts.clone());
        self.onion = Some(onion);
        out
    }

    /// In Motion mode on a timeline that follows the scroll, the view at the
    /// playhead's offset, dashed in the playhead's accent on the scroller with
    /// its offset on a pill: the canvas never scrolls the frame itself.
    fn draw_scroll_view(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some((scope, at)) = self.session.motion.at() else {
            return;
        };
        let doc = &self.session.doc;
        let Some((scroller, view)) = crate::motion::scroll_view(doc, scope, f64::from(at)) else {
            return;
        };
        let Some(world) = self.session.preview_world_transform(scroller) else {
            return;
        };
        let stroke = egui::Stroke::new(1.5, color::accent());
        let path = world * mastik_core::kurbo::Shape::to_path(&view, 0.1);
        for sub in self.flatten_to_screen(&path, rect, ppp) {
            painter.extend(sub.dashed(stroke, 6.0, 4.0));
        }
        let offset = match view.y0 {
            0.0 => view.x0,
            y => y,
        };
        let corner = self.to_screen(
            world * mastik_core::kurbo::Point::new(view.x1, view.y0),
            rect,
            ppp,
        );
        crate::ui::canvas_pill(
            painter,
            corner + egui::vec2(-4.0, 4.0),
            egui::Align2::RIGHT_TOP,
            &format!("View at {} px", offset.round()),
            color::accent(),
        );
    }

    /// While a pattern waits for its source, the layer under the pointer it would
    /// tile, ringed in the accent; a layer it cannot tile stays unringed and the
    /// status line says why.
    fn draw_pattern_pick(
        &mut self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if !self.pattern_picking() {
            return;
        }
        self.keep_pattern_pick_status();
        let Some(p) = resp.hover_pos() else { return };
        match self.pattern_source_at(self.to_world(p, rect, ppp)) {
            Some(Ok(id)) => {
                let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
                self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
            }
            Some(Err(why)) if self.session.status().text != why.message() => {
                self.session.info(why.message());
            }
            _ => {}
        }
    }

    /// The path the open *Apply brush* card runs along, dashed in the selection
    /// blue, and while it waits for a shape, the shape under the pointer it would
    /// take, ringed as the hover outline rings a layer.
    fn draw_brush_path(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if let Some(id) = self.brush.shown_path()
            && let Some(path) = self.session.resolved.local_path(&self.session.doc, id)
            && let Some(world) = self.session.preview_world_transform(id)
        {
            let stroke = egui::Stroke::new(1.5, color::SELECT);
            for sub in self.flatten_to_screen(&(world * path), rect, ppp) {
                painter.extend(sub.dashed(stroke, 6.0, 4.0));
            }
        }
        if self.brush_picking()
            && let Some(p) = resp.hover_pos()
            && let Some(id) = self.brush_shape_at(self.to_world(p, rect, ppp))
        {
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
        }
    }

    /// Whether the chrome that answers a *resting* pointer is live this frame —
    /// the hover outline, the key layer's trace, the measure overlay. Not during
    /// a gesture, a text session, or while [`Self::chrome_hidden`] holds.
    pub(crate) fn hover_chrome_live(&self) -> bool {
        self.mode == Mode::Normal && self.drag.is_none() && !self.chrome_hidden()
    }

    /// Outline the layer under the pointer in the Layers panel, those the hovered
    /// History row's step touched, the one the command bar's lit completion
    /// names, and those the Clean up or Fill with content box's hovered row
    /// names, in the canvas hover's stroke (a hairline for a whole group of
    /// rows); the selection keeps its own frame.
    fn draw_panel_hover(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let boxed = (self.clean_up.as_ref().map(|b| b.ringed()))
            .or_else(|| self.fill_content.as_ref().map(|b| b.ringed()));
        let (box_ids, soft) = boxed.unwrap_or((&[], false));
        let bind_list = self.var_browser.as_ref().and_then(|b| b.bind_hover);
        let bar_lit = self.command_bar.as_ref().and_then(|b| b.lit_layer());
        let script_lit = self
            .scripts
            .open
            .then_some(self.scripts.code.help.lit_layer)
            .flatten();
        let panels = self
            .layers_hover
            .iter()
            .chain(&self.history_pane.hover)
            .chain(&bind_list)
            .chain(&bar_lit)
            .chain(&script_lit);
        for (&id, width) in panels
            .map(|id| (id, HOVER_RING_PX))
            .chain(box_ids.iter().map(|id| (id, if soft { 1.0 } else { 3.0 })))
        {
            let stroke = egui::Stroke::new(width, chrome_hue(&self.session.doc, id));
            self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
        }
    }

    /// The layer a resting pointer points *at* — what a click would take and a
    /// measure would measure to. `None` when the tool does not select, the pointer
    /// is off the canvas or over the selection's handles, or the target is selected.
    pub(crate) fn hover_target(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<NodeId> {
        self.pointed_at(ui, rect, ppp, resp)
            .filter(|target| !self.session.selection.contains(*target))
    }

    /// While the command bar types, an `Alt`-press on a layer writes its leap
    /// label into the line at the caret, the selection untouched: a line's
    /// argument by pointing. The press then sits out to its release, so it
    /// neither selects nor starts the `Alt` duplicate-drag.
    pub(super) fn bar_alt_click(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        if self.command_bar.is_none()
            || self.picking()
            || self.mode != Mode::Normal
            || self.gesture_cancelled
        {
            return;
        }
        let (pressed, alt) = ui.input(|i| (i.pointer.primary_pressed(), i.modifiers.alt));
        if !pressed || !alt {
            return;
        }
        let Some(p) = resp.hover_pos() else { return };
        // Only where the canvas is the layer on top, as `pointed_at` reads it.
        if ui.ctx().layer_id_at(p).is_some_and(|l| l != ui.layer_id()) {
            return;
        }
        let world = self.to_world(p, rect, ppp);
        let Some(leaf) = self.pick_at_pointer(ui, p, world, rect, ppp) else {
            return;
        };
        let id = self.pick_preview(leaf, ui);
        self.gesture_cancelled = true;
        if let Some(label) = self.label_for(id)
            && let Some(bar) = self.command_bar.as_mut()
        {
            bar.write_at_caret(label);
        }
    }

    /// [`Self::hover_target`] selected or not: the layer whose leap label the bar
    /// rings or shows.
    pub(crate) fn pointed_at(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<NodeId> {
        if !self.selecting() {
            return None;
        }
        let p = resp.hover_pos()?;
        // egui hovers through an area within its interaction radius of the area's
        // edge, so beside a menu's border the canvas reads as hovered under it. A
        // layer is pointed at only where the canvas's own layer is the one on top.
        if ui.ctx().layer_id_at(p).is_some_and(|l| l != ui.layer_id()) {
            return None;
        }
        // A placed overlay's ghost covers what is under it.
        if self.ghost_at(p) {
            return None;
        }
        if let Some(h) = self.selection_handles(rect, ppp)
            && h.armed(p, false).is_some()
        {
            return None;
        }
        let world = self.to_world(p, rect, ppp);
        let leaf = self.pick_at_pointer(ui, p, world, rect, ppp)?;
        Some(self.pick_preview(leaf, ui))
    }

    /// The node tool's chrome: every anchor of the edited path, and the handles
    /// of the selected ones, replacing the selection box. A square marks a corner,
    /// a circle a smooth point; handles only for selected anchors, as
    /// [`Self::node_grab`] offers.
    pub(super) fn draw_points(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Some(id) = self.edited_path() else { return };
        let Some((_, subpaths)) = self.preview_subpaths(id) else {
            return;
        };
        // A live brush draws in place of the path's strokes, so the path being
        // edited would show nowhere: it is outlined while its points are edited.
        if mastik_core::live_brush::hides_strokes(&self.session.doc, id) {
            let path = mastik_core::edit::pen_path(&subpaths);
            let stroke = egui::Stroke::new(1.0, color::SELECT);
            for sub in self.flatten_to_screen(&path, rect, ppp) {
                painter.add(sub.stroked(stroke));
            }
        }
        // A pen gesture in flight owns the run it holds: overlaid, its circles and
        // these squares would contradict each other. The path's other runs keep
        // their plain markers, so a new run is drawn against the points around it.
        if let Some(pen) = &self.pen {
            let Some(held) = pen.editing.as_ref().filter(|e| e.id == id) else {
                return;
            };
            for (s, sub) in subpaths.iter().enumerate() {
                if s == held.active {
                    continue;
                }
                for an in &sub.anchors {
                    let at = self.to_screen(an.at, rect, ppp);
                    paint_point(painter, at, an.is_corner(), color::POINT, POINT_STROKE_PX);
                }
            }
            return;
        }

        // Segments first, under the points; `node_grab` decides the trace and the
        // anchor's hover fill, so the chrome offers what the press takes.
        let grab = (self.drag.is_none() && !self.gesture_cancelled)
            .then(|| resp.hover_pos())
            .flatten()
            .and_then(|p| self.node_grab(self.to_world(p, rect, ppp)));
        let hovered = match grab {
            Some(NodeGrab::Segment(at, t)) => Some((at, t)),
            _ => None,
        };
        let hovered_anchor = match grab {
            Some(NodeGrab::Anchor(at)) => Some(at),
            _ => None,
        };
        // A dragged segment stays marked after the pointer leaves it.
        let dragging = match self.drag {
            Drag::Segment { at, .. } => Some(at),
            _ => None,
        };
        let traced = hovered
            .map(|(at, _)| (at, egui::Stroke::new(2.0, color::SELECT_DIM)))
            .into_iter()
            .chain(
                self.points
                    .segments(id)
                    .chain(dragging)
                    .map(|at| (at, egui::Stroke::new(2.5, color::SELECT))),
            );
        for (at, stroke) in traced {
            let Some(seg) = tools::segment_cubic(&subpaths, at) else {
                continue;
            };
            let mut path = mastik_core::kurbo::BezPath::new();
            path.move_to(seg.p0);
            path.curve_to(seg.p1, seg.p2, seg.p3);
            for sub in self.flatten_to_screen(&path, rect, ppp) {
                painter.add(sub.stroked(stroke));
            }
        }

        // Under the markers, since an anchor wins the press.
        self.draw_point_box(painter, rect, ppp);

        // A selected segment lights its two ends too (`subject_points`).
        let subject = self.subject_points(id);
        for (s, sub) in subpaths.iter().enumerate() {
            for (a, an) in sub.anchors.iter().enumerate() {
                let at = self.to_screen(an.at, rect, ppp);
                let selected = subject.contains(&(s, a));
                // Handles first, so a marker is never drawn over by its stalk.
                if selected {
                    for side in Side::BOTH {
                        let h = an.handle(side);
                        if (h - an.at).hypot() <= HANDLE_DRAWN {
                            continue;
                        }
                        let to = self.to_screen(h, rect, ppp);
                        painter.line_segment([at, to], egui::Stroke::new(1.0, color::SELECT_DIM));
                        painter.circle_filled(to, HANDLE_DOT_PX, color::SELECT);
                    }
                }
                let fill = if selected {
                    color::SELECT
                } else {
                    color::POINT
                };
                let weight = match hovered_anchor == Some((s, a)) {
                    true => POINT_STROKE_HOVER_PX,
                    false => POINT_STROKE_PX,
                };
                paint_point(painter, at, an.is_corner(), fill, weight);
            }
        }

        // The point a double-click would add, where `insert_point` would split: a
        // split line gives a corner, a split curve a smooth point.
        if let Some((seg, t)) = hovered
            && let Some(p) = tools::segment_point(&subpaths, seg, t)
        {
            let at = self.to_screen(p, rect, ppp);
            let ghost = color::SELECT.gamma_multiply(0.5);
            if tools::segment_is_straight(&subpaths, seg) {
                painter.rect_filled(
                    egui::Rect::from_center_size(at, egui::Vec2::splat(POINT_PX)),
                    egui::CornerRadius::ZERO,
                    ghost,
                );
            } else {
                painter.circle_filled(at, POINT_PX * 0.5, ghost);
            }
        }
    }

    /// The box over the selected points, with the four corner squares that scale
    /// them; the side bands and rotate ring are grabbed but not drawn
    /// ([`Self::node_grab`]). Read live, while the gesture uses the press's box.
    fn draw_point_box(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some(id) = self.edited_path() else { return };
        let Some(box_) = self.point_box(id) else {
            return;
        };
        let quad: Vec<egui::Pos2> = Handle::CORNERS
            .into_iter()
            .map(|h| self.to_screen(box_handle_at(box_, h), rect, ppp))
            .collect();
        painter.add(egui::Shape::closed_line(
            quad.clone(),
            egui::Stroke::new(1.0, color::SELECT_DIM),
        ));
        for at in quad {
            painter.rect_stroke(
                egui::Rect::from_center_size(at, egui::Vec2::splat(HANDLE_PX)),
                egui::CornerRadius::ZERO,
                egui::Stroke::new(HANDLE_STROKE_PX, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }
    }

    /// A warp's envelope (`crate::warp`): its outline, the corners or the bend's
    /// round handle, and, while a handle is in the hand or the pointer is inside,
    /// the mesh lines at thirds that show how the inside follows. A bend in the hand
    /// carries its value in a pill.
    fn draw_warp(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        use mastik_core::kurbo::{BezPath, Shape};
        let Some(s) = &self.warp else { return };
        let w = s.warp();
        let outline = w.outline();
        let pointer = painter
            .ctx()
            .input(|i| i.pointer.latest_pos())
            .map(|p| self.to_world(p, rect, ppp));
        if s.grab.is_some() || pointer.is_some_and(|p| outline.contains(p)) {
            let b = w.bounds;
            let mut mesh = BezPath::new();
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                let x = b.x0 + b.width() * k;
                let y = b.y0 + b.height() * k;
                mesh.move_to((x, b.y0));
                mesh.line_to((x, b.y1));
                mesh.move_to((b.x0, y));
                mesh.line_to((b.x1, y));
            }
            for sub in self.flatten_to_screen(&w.path(&mesh), rect, ppp) {
                painter.add(sub.stroked(egui::Stroke::new(1.0, color::SELECT_DIM)));
            }
        }
        for sub in self.flatten_to_screen(&outline, rect, ppp) {
            painter.add(sub.stroked(egui::Stroke::new(1.0, color::SELECT)));
        }
        // The shape dots' look, corners and bend alike: the envelope's handles are
        // points it is pulled by, not the selection's resize squares. The one in
        // the hand inverts, as a dragged shape dot does.
        let held = match s.grab {
            Some(crate::warp::Grab::Corner { i, .. }) => Some(i),
            Some(crate::warp::Grab::Bend) => Some(0),
            None => None,
        };
        for (k, h) in s.handles().into_iter().enumerate() {
            let at = self.to_screen(h, rect, ppp);
            crate::overlays::paint::paint_dot_handle(
                painter,
                at,
                crate::shape_handles::DOT_R,
                held == Some(k),
            );
        }
        // The value beside the pointer, as a shape dot's drag says it.
        if matches!(s.grab, Some(crate::warp::Grab::Bend))
            && let Some(at) = painter.ctx().input(|i| i.pointer.latest_pos())
        {
            let label = format!("Bend {:.0}%", s.bend * 100.0);
            crate::overlays::paint::paint_label(painter, at, &label, None, color::BADGE);
        }
    }

    /// Trace the key layer, in the hover outline's treatment but `color::KEY`:
    /// "key" is a distinction within a selection, so not a shade of `color::SELECT`.
    fn draw_key_outline(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        if !self.hover_chrome_live() {
            return;
        }
        let Some(key) = self.session.selection.key() else {
            return;
        };
        // The visibility chain, which `stroke_outlines` does not walk.
        if !self.shown_visible(key) {
            return;
        }
        let stroke = egui::Stroke::new(HOVER_RING_PX, color::KEY);
        self.stroke_outlines(painter, key, rect, ppp, stroke, self.outline_view(stroke));
    }

    /// A selected text node's **line box**, dashed in `SELECT_DIM` outside the
    /// trimmed box that carries the handles. Nothing when trim changed nothing
    /// ([`mastik_core::text::TextLayout::untrimmed_bounds`] by equality), which
    /// covers every `Fixed` node.
    fn draw_text_line_boxes(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) {
        let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
        for id in self.session.selection.ids() {
            let Some(layout) = self.session.preview_text_layout(*id) else {
                continue;
            };
            let line_box = layout.untrimmed_bounds();
            if line_box == layout.bounds() {
                continue;
            }
            let Some(world) = self.session.preview_world_transform(*id) else {
                continue;
            };
            let quad = self.local_quad(line_box, world, rect, ppp);
            // `Shape::dashed_line` takes a polyline, so repeat the first corner.
            let mut closed: Vec<egui::Pos2> = quad.iter().map(|p| *p + offset).collect();
            closed.push(closed[0]);
            ui::dashed_poly(painter, &closed, stroke, ui::Dash::Trace);
        }
    }

    /// A railed text node's rail, drawn while the node is selected or edited —
    /// otherwise the curve is invisible once its layer is consumed. Outline only
    /// (the rail has no in-place edit; *Detach from path* is the way back), solid
    /// `SELECT_DIM` since a rail is authored geometry.
    pub(super) fn draw_text_rails(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) {
        let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
        // Plus a live session's node when unselected; filtered, or the usual case
        // draws a translucent rail twice.
        let live = self.text.as_ref().map(|s| s.id);
        let live = live.filter(|id| !self.session.selection.contains(*id));
        for id in self.session.selection.ids().iter().copied().chain(live) {
            let Some(NodeKind::Text {
                on_path: Some(rail),
                ..
            }) = self.session.display_node(id).map(|n| n.kind())
            else {
                continue;
            };
            let Some(world) = self.session.preview_world_transform(id) else {
                continue;
            };
            let mut in_world = rail.as_ref().clone();
            in_world.apply_affine(world);
            for sub in self.flatten_to_screen(&in_world, rect, ppp) {
                let mut shape = sub.stroked(stroke);
                shape.translate(offset);
                painter.add(shape);
            }
        }
    }

    /// A selected text node's baselines, solid `SELECT_DIM`, gated on *Snap to
    /// baselines*. Drawn for a rotated node too, though `baseline_lines` will not
    /// snap to a slanted one.
    pub(super) fn draw_text_baselines(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) {
        if !self.snap_baselines {
            return;
        }
        let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
        for id in self.session.selection.ids() {
            let (Some(layout), Some(world)) = (
                self.session.preview_text_layout(*id),
                self.session.preview_world_transform(*id),
            ) else {
                continue;
            };
            let box_ = layout.bounds();
            for local in &layout.baselines {
                let ends = [box_.min_x(), box_.max_x()]
                    .map(|x| self.to_screen(world * Point::new(x, *local), rect, ppp) + offset);
                painter.line_segment(ends, stroke);
            }
        }
    }

    /// The **measure overlay**: while `Alt` is held, the distances between what is
    /// selected and what the pointer is over, a layer or a ruler guide either way
    /// round; a hovered guide wins over the layer beneath. `Alt` is unambiguous
    /// since gestures own every other `Alt` meaning ([`Self::hover_chrome_live`]).
    /// World bounding boxes, so a rotated layer is measured by its upright box.
    fn draw_measures(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        if !ui.input(|i| i.modifiers.alt) || !self.hover_chrome_live() {
            return;
        }
        let Some(p) = resp.hover_pos() else { return };
        let selected_box = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.session.preview_world_bounds(*id))
            .reduce(|a, b| a.union(b));

        // `Selection` never holds layers and guides at once.
        let measures = match selected_box {
            Some(from) => match self.measure_guide(p, rect, ppp) {
                Some((axis, at)) => measure::to_guide(from, axis, at),
                None => {
                    let to = self
                        .hover_target(ui, rect, ppp, resp)
                        .and_then(|id| self.session.preview_world_bounds(id));
                    match to {
                        Some(to) => measure::between(from, to),
                        None => return,
                    }
                }
            },
            None => {
                let guides = self.session.selection.guides();
                if guides.is_empty() {
                    return;
                }
                let selected = || guides.iter().filter_map(|g| self.measurable_guide(*g));

                match self.measure_guide(p, rect, ppp) {
                    Some(hovered) => {
                        // Two parallel guides share no band, so the line sits at
                        // the middle of `canvas_inner` (`measure::between_guides`).
                        let middle = self.to_world(self.canvas_inner(rect).center(), rect, ppp);
                        let at = match hovered.0 {
                            Axis::Vertical => middle.y,
                            Axis::Horizontal => middle.x,
                        };
                        selected()
                            .filter_map(|sel| measure::between_guides(sel, hovered, at))
                            .collect()
                    }
                    None => {
                        let Some(to) = self
                            .hover_target(ui, rect, ppp, resp)
                            .and_then(|id| self.session.preview_world_bounds(id))
                        else {
                            return;
                        };
                        selected()
                            .flat_map(|(axis, at)| measure::to_guide(to, axis, at))
                            .collect()
                    }
                }
            }
        };
        for m in measures {
            self.draw_measure(painter, rect, ppp, m);
        }
    }

    /// One measure: the line, a tick across each end (so a short measure shows
    /// where it stops once the pill covers its middle), and the number on a pill.
    /// Shared by [`Self::draw_measures`] and the equal-gap snap overlay.
    fn draw_measure(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        m: measure::Measure,
    ) {
        /// Half the length of the tick across each end.
        const TICK_PX: f32 = 3.0;

        let (a, b) = match m.axis {
            Axis::Horizontal => (Point::new(m.from, m.at), Point::new(m.to, m.at)),
            Axis::Vertical => (Point::new(m.at, m.from), Point::new(m.at, m.to)),
        };
        let (a, b) = (self.to_screen(a, rect, ppp), self.to_screen(b, rect, ppp));
        let stroke = egui::Stroke::new(1.0, color::MEASURE);
        painter.line_segment([a, b], stroke);
        let across = match m.axis {
            Axis::Horizontal => egui::vec2(0.0, TICK_PX),
            Axis::Vertical => egui::vec2(TICK_PX, 0.0),
        };
        for end in [a, b] {
            painter.line_segment([end - across, end + across], stroke);
        }

        crate::ui::canvas_pill_padded(
            painter,
            a + (b - a) * 0.5,
            egui::Align2::CENTER_CENTER,
            &measure::label(m.distance()),
            color::MEASURE,
            crate::overlays::paint::PILL_PAD,
        );
    }

    /// The world rectangle a chrome outline of `stroke` can put ink into: the
    /// viewport inflated by the ring's whole width, deliberate slack (as is
    /// dividing points by `Camera::zoom`'s device pixels).
    pub(super) fn outline_view(&self, stroke: egui::Stroke) -> KRect {
        let view = self.session.camera.viewport(self.canvas_px).view;
        let pad = f64::from(stroke.width) / self.session.camera.zoom;
        view.inflate(pad, pad)
    }

    /// Stroke the exact outline of `id`, recursing into containers; `view` (from
    /// [`Self::outline_view`]) rejects off-screen subtrees. `bounds_cover_subtree`
    /// is `scene`'s predicate, but with `preview_world_bounds`, not `ink_bounds`,
    /// since a ring traces the outline only. Hidden nodes (via `display_node`)
    /// skip with their subtree; a hidden ancestor of `id` is the caller's check.
    pub(super) fn stroke_outlines(
        &self,
        painter: &egui::Painter,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
        stroke: egui::Stroke,
        view: KRect,
    ) {
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        if !self.session.display_node(id).is_some_and(|n| n.visible()) {
            return;
        }
        let bounds_cover_subtree = node.children().is_empty()
            || node.clip()
            || matches!(
                node.kind(),
                NodeKind::Group | NodeKind::Root | NodeKind::Boolean { .. }
            );
        if bounds_cover_subtree
            && let Some(b) = self.session.preview_world_bounds(id)
            && !(b.min_x() <= view.max_x()
                && b.max_x() >= view.min_x()
                && b.min_y() <= view.max_y()
                && b.max_y() >= view.min_y())
        {
            return;
        }
        // `Resolved::local_path`, not `geometry::local_path`, so a boolean traces
        // its result. Committed geometry, previewed transform.
        if !matches!(node.kind(), NodeKind::Artboard { .. })
            && let Some(path) = self.session.resolved.local_path(&self.session.doc, id)
            && let Some(world) = self.session.preview_world_transform(id)
        {
            let mut in_world = path;
            in_world.apply_affine(world);
            for sub in self.flatten_to_screen(&in_world, rect, ppp) {
                painter.add(sub.stroked(stroke));
            }
            return;
        }
        // Text, frames and groups have a box but no outline; a boolean with no
        // derived outline is traced by its box, never its operands. A group's
        // leaves each traced made a busy ring of a large one.
        match node.kind() {
            NodeKind::Text { .. }
            | NodeKind::Artboard { .. }
            | NodeKind::Group
            | NodeKind::Boolean { .. } => {
                if let Some(quad) = self.selection_quad(id, rect, ppp) {
                    painter.add(egui::Shape::closed_line(quad.to_vec(), stroke));
                }
            }
            _ => {
                for child in node.children() {
                    self.stroke_outlines(painter, *child, rect, ppp, stroke, view);
                }
            }
        }
    }

    /// The layout columns and rows drawn over every frame that carries them.
    /// Chrome only — not in the scene, any export or the snapshot. Each track is
    /// clipped to the frame's box here, in local space so bands turn with a
    /// rotated frame.
    pub(super) fn draw_layout_grids(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        // Focus mode does not hide the grids, as `rulers::guides_on` for guides.

        // An outer gate, never a write to each `LayoutGrid::visible`, so turning
        // it back on restores every eye.
        if !self.show_layout_grids {
            return;
        }
        for id in self.artboards() {
            let Some(node) = self.session.doc.get(id) else {
                continue;
            };
            if node.grids().is_empty() || !self.shown_visible(id) {
                continue;
            }
            // The display node's kind, so the grid follows a previewed resize.
            let Some(NodeKind::Artboard { size, .. }) =
                self.session.display_node(id).map(|n| n.kind())
            else {
                continue;
            };
            let mut grids = node.grids().to_vec();
            // The in-flight scrub value (`MastikApp::grid_scrub`).
            if let Some((scrubbed, index, held)) = &self.in_flight.grid_scrub
                && scrubbed.contains(&id)
                && let Some(slot) = grids.get_mut(*index)
            {
                slot.value = *held;
            }
            // The colour a picker is dragging (`MastikApp::grid_paint`), after the
            // scrub so its stale colour does not win.
            if let Some((painted, index, color)) = &self.in_flight.grid_paint
                && painted.contains(&id)
                && let Some(slot) = grids.get_mut(*index)
            {
                slot.color = *color;
            }
            let size = *size;
            // Previewed, or a moved frame slides out from under its grid.
            let Some(world) = self.session.preview_world_transform(id) else {
                continue;
            };
            let box_ = KRect::new(0.0, 0.0, size.width, size.height);
            for grid in grids.iter().filter(|g| g.visible) {
                let ink = crate::ui::color_to_egui(grid.color);
                for track in mastik_core::grid_tracks(grid, size) {
                    let band = track.intersect(box_);
                    if band.width() <= 0.0 || band.height() <= 0.0 {
                        continue;
                    }
                    painter.add(egui::Shape::convex_polygon(
                        self.local_quad(band, world, rect, ppp).to_vec(),
                        ink,
                        egui::Stroke::NONE,
                    ));
                }
            }
        }
    }

    /// How far the chrome moves to sit on the Alt-drag copy (which will be
    /// selected on release), in screen points. Zero when no copy is in flight.
    fn alt_clone_offset(&self, rect: egui::Rect, ppp: f32) -> egui::Vec2 {
        let Some(clone) = &self.alt_clone else {
            return egui::Vec2::ZERO;
        };
        let origin = self.to_screen(Point::ZERO, rect, ppp);
        self.to_screen(Point::ZERO + clone.delta, rect, ppp) - origin
    }

    /// Outline the frame a live move would drop the selection into (membership
    /// follows the artwork, [`Self::move_tx`]). Frames only: the root has no box.
    fn draw_frame_drop_outline(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Drag::Move { anchor } = self.drag else {
            return;
        };
        // The release's delta, snapping included.
        let Some(pointer) = resp.interact_pointer_pos() else {
            return;
        };
        let world = self.to_world(pointer, rect, ppp);
        let shift = ui.input(|i| i.modifiers.shift);
        let (delta, _) = self.snapped_move(world - anchor, shift);

        let root = self.session.page;
        let mut seen: Vec<NodeId> = Vec::new();
        for id in build::outermost(&self.session.doc, self.session.selection.ids()) {
            match self.move_destination(id, delta) {
                Some(to) if to != root && !seen.contains(&to) => seen.push(to),
                _ => {}
            }
        }
        let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
        for frame in seen {
            // Committed, or a selected frame's outline would ride the drag.
            if let Some(quad) = self.committed_quad(frame, rect, ppp) {
                painter.add(egui::Shape::closed_line(quad.to_vec(), stroke));
            }
        }
    }

    /// Where a dragged flex item will drop, dashed — the slot read off the preview
    /// ([`mastik_render::RenderOverrides::landings`]) so outline and release agree.
    fn draw_flex_landing(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Drag::Move { anchor } = self.drag else {
            return;
        };
        // Only for the item the release will reorder: an item leaving its frame
        // still has a slot in the preview.
        let Some(pointer) = resp.interact_pointer_pos() else {
            return;
        };
        let shift = ui.input(|i| i.modifiers.shift);
        let (delta, _) = self.snapped_move(self.to_world(pointer, rect, ppp) - anchor, shift);
        let Some((reordered, _)) = self.flex_reorder_of(delta) else {
            return;
        };
        let (_, _, ov) = self.session.render_inputs();
        for (_, world, bx) in ov.landings().iter().filter(|(id, _, _)| *id == reordered) {
            let corners = [
                Point::new(bx.x0, bx.y0),
                Point::new(bx.x1, bx.y0),
                Point::new(bx.x1, bx.y1),
                Point::new(bx.x0, bx.y1),
                Point::new(bx.x0, bx.y0),
            ]
            .map(|c| self.to_screen(*world * c, rect, ppp));
            let stroke = egui::Stroke::new(1.5, color::SELECT);
            ui::dashed_poly(painter, &corners, stroke, ui::Dash::Outline);
        }
    }

    /// Each named area of the selected grid `id`, its name written in its top-left
    /// corner in `SELECT_DIM` at the caption size, inset 4. An area too small on
    /// screen to hold its name goes unlabelled rather than overflowing.
    #[allow(clippy::too_many_arguments)]
    fn draw_area_names(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        id: NodeId,
        grid: &mastik_core::container::LaidGrid,
        world: Affine,
        offset: egui::Vec2,
    ) {
        const INSET: f32 = 4.0;
        let (doc, ..) = self.session.render_inputs();
        let Some(mastik_core::container::Display::Grid(g)) = doc.get(id).and_then(|n| n.display())
        else {
            return;
        };
        for area in &g.areas {
            let (Some((x0, x1)), Some((y0, y1))) = (
                grid.columns.lines_span(area.columns),
                grid.rows.lines_span(area.rows),
            ) else {
                continue;
            };
            let [a, b] = [Point::new(x0, y0), Point::new(x1, y1)]
                .map(|p| self.to_screen(world * p, rect, ppp) + offset);
            let galley = painter.layout_no_wrap(
                area.name.to_string(),
                egui::FontId::proportional(crate::ui::CAPTION_PT),
                color::SELECT_DIM,
            );
            let room = egui::Rect::from_two_pos(a, b);
            if galley.size().x + INSET * 2.0 > room.width()
                || galley.size().y + INSET * 2.0 > room.height()
            {
                continue;
            }
            painter.galley(
                room.min + egui::vec2(INSET, INSET),
                galley,
                color::SELECT_DIM,
            );
        }
    }

    /// A grid container's tracks, read-only: each edge a 1px `SELECT_DIM` line
    /// (dashed for an explicit track, dotted for implicit), each gap a
    /// [`color::GRID_GAP`] band. Not the layout grids of [`Self::draw_layout_grids`].
    ///
    /// For every selected container (from the preview,
    /// [`mastik_render::RenderOverrides::laid_grid`]) and a moved layer's container
    /// ([`mastik_core::build::drop_grid`], the grid the drop reads). Hidden with
    /// [`Self::chrome_hidden`] except under an edit hold of its own layout.
    /// Uncached, since the preview does not move the revision.
    pub(super) fn draw_grid_tracks(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        if self.editing_in_place() {
            return;
        }
        let held = self.chrome_hold.holding();
        let (doc, res, ov) = self.session.render_inputs();
        let mut subjects: Vec<NodeId> = self.session.selection.ids().to_vec();
        if matches!(self.drag, Drag::Move { .. }) {
            for id in self.session.selection.ids() {
                if let Some(parent) = doc.get(*id).and_then(|n| n.parent())
                    && !subjects.contains(&parent)
                {
                    subjects.push(parent);
                }
            }
        }
        // A selected container's lines ride an Alt-drag's copy.
        let copied = self.alt_clone_offset(rect, ppp);
        for id in subjects {
            if !self.shown_visible(id) {
                continue;
            }
            // Under an edit hold, hidden only while the preview restyles this
            // container but not its layout; the hold outlives the preview.
            if held && ov.get(id).is_some_and(|o| o.display.is_none()) {
                continue;
            }
            let selected = self.session.selection.ids().contains(&id);
            let offset = match selected {
                true => copied,
                false => egui::Vec2::ZERO,
            };
            // A moved item's container is placed as committed, as the drop reads it.
            let placed = match selected {
                true => self
                    .session
                    .preview_local_box(id)
                    .zip(self.session.preview_world_transform(id)),
                false => mastik_core::local_box(doc, res, id).zip(res.world_transform(id)),
            };
            let Some((bx, world)) = placed else {
                continue;
            };
            // Culled before the layout pass, which is then saved.
            let seen = |quad: [egui::Pos2; 4]| egui::Rect::from_points(&quad).intersects(rect);
            if !seen(self.local_quad(bx, world, rect, ppp).map(|p| p + offset)) {
                continue;
            }
            let grid = match selected {
                true => ov.laid_grid(doc, res, id),
                false => mastik_core::build::drop_grid(doc, res, id),
            };
            let Some(grid) = grid else {
                continue;
            };
            #[cfg(test)]
            GRIDS_LAID.with(|n| n.set(n.get() + 1));
            let lines = Self::track_lines(&grid, bx);
            for band in lines.gaps {
                let quad = self.local_quad(band, world, rect, ppp).map(|p| p + offset);
                if !seen(quad) {
                    continue;
                }
                painter.add(egui::Shape::convex_polygon(
                    quad.to_vec(),
                    color::GRID_GAP,
                    egui::Stroke::NONE,
                ));
            }
            let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
            for (a, b, explicit) in lines.lines {
                let [a, b] = [a, b].map(|p| self.to_screen(world * p, rect, ppp) + offset);
                // An implicit track's line is dotted, finer than any dash, so it
                // reads as less than the lines the person wrote.
                let (dash, gap) = match explicit {
                    true => ui::Dash::Outline.on_off(),
                    false => (1.5, 2.5),
                };
                if let Some(ends) = Self::dashed_in_view(a, b, rect, dash + gap) {
                    painter.extend(egui::Shape::dashed_line(&ends, stroke, dash, gap));
                }
            }
            if selected {
                self.draw_area_names(painter, rect, ppp, id, &grid, world, offset);
            }
        }
    }

    /// A laid grid's lines and gaps in the container's own space: every track edge
    /// once, across the other axis's run of tracks (`bx` where that axis has none),
    /// marked `true` where an **explicit** track has it; and every space between
    /// neighbouring tracks as a band. Coinciding edges merge.
    pub(super) fn track_lines(grid: &mastik_core::container::LaidGrid, bx: KRect) -> TrackLines {
        use mastik_core::container::LaidTracks;
        let run = |t: &LaidTracks, lo: f64, hi: f64| match (t.spans.first(), t.spans.last()) {
            (Some(first), Some(last)) => (first.0, last.1),
            _ => (lo, hi),
        };
        // The spans are in order, so an edge can only coincide with the last one.
        let edges = |t: &LaidTracks| {
            let first = usize::from(t.before);
            let explicit = first..first + usize::from(t.explicit);
            let mut out: Vec<(f64, bool)> = Vec::new();
            for (i, (a, b)) in t.spans.iter().enumerate() {
                for v in [*a, *b] {
                    match out.last_mut().filter(|(w, _)| (w - v).abs() < 1e-6) {
                        Some(edge) => edge.1 |= explicit.contains(&i),
                        None => out.push((v, explicit.contains(&i))),
                    }
                }
            }
            out
        };
        let gaps = |t: &LaidTracks| -> Vec<(f64, f64)> {
            t.spans
                .windows(2)
                .filter(|w| w[1].0 > w[0].1 + 1e-6)
                .map(|w| (w[0].1, w[1].0))
                .collect()
        };
        let (y0, y1) = run(&grid.rows, bx.y0, bx.y1);
        let (x0, x1) = run(&grid.columns, bx.x0, bx.x1);
        let mut out = TrackLines::default();
        for (x, explicit) in edges(&grid.columns) {
            out.lines
                .push((Point::new(x, y0), Point::new(x, y1), explicit));
        }
        for (y, explicit) in edges(&grid.rows) {
            out.lines
                .push((Point::new(x0, y), Point::new(x1, y), explicit));
        }
        out.gaps.extend(
            gaps(&grid.columns)
                .into_iter()
                .map(|(a, b)| KRect::new(a, y0, b, y1)),
        );
        out.gaps.extend(
            gaps(&grid.rows)
                .into_iter()
                .map(|(a, b)| KRect::new(x0, a, x1, b)),
        );
        out
    }

    /// The part of the screen segment `a`→`b` worth dashing in `view`: cut to the
    /// view grown by one dash `period`, its start pulled back to a whole number of
    /// periods from `a` so the pattern holds still under a pan. `None` where the
    /// segment misses. `dashed_line` emits a segment per dash, so an uncut line
    /// costs its screen length.
    fn dashed_in_view(
        a: egui::Pos2,
        b: egui::Pos2,
        view: egui::Rect,
        period: f32,
    ) -> Option<[egui::Pos2; 2]> {
        let (t0, t1) = Self::clip_segment(a, b, view.expand(period))?;
        let d = b - a;
        let length = d.length();
        if length <= 0.0 {
            return Some([a, b]);
        }
        let start = (t0 * length / period).floor() * period / length;
        Some([a + d * start, a + d * t1])
    }

    /// [`Self::dashed_in_view`] for a polyline: the runs of `pts` worth dashing or
    /// dotting in `view`, each cut to the view grown by one `period` and starting a
    /// whole number of periods along the line from its first point. `dashed_line`
    /// and `dotted_line` start their pattern at a run's start, so the runs draw what
    /// the whole line would, and it holds still under a pan.
    pub(crate) fn polyline_in_view(
        pts: &[egui::Pos2],
        view: egui::Rect,
        period: f32,
    ) -> Vec<Vec<egui::Pos2>> {
        let view = view.expand(period);
        // The length along the line at each point.
        let mut along = Vec::with_capacity(pts.len());
        let mut sum = 0.0_f32;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                sum += (*p - pts[i - 1]).length();
            }
            along.push(sum);
        }
        // The point `s` along the line, on or before segment `i`.
        let at = |s: f32, i: usize| {
            let k = (0..=i).rev().find(|k| along[*k] <= s).unwrap_or(0);
            let len = along[k + 1] - along[k];
            let f = if len > 0.0 { (s - along[k]) / len } else { 0.0 };
            (k, pts[k] + (pts[k + 1] - pts[k]) * f)
        };
        let mut runs = Vec::new();
        let mut run: Vec<egui::Pos2> = Vec::new();
        for i in 0..pts.len().saturating_sub(1) {
            let (a, b) = (pts[i], pts[i + 1]);
            let Some((t0, t1)) = Self::clip_segment(a, b, view) else {
                if !run.is_empty() {
                    runs.push(std::mem::take(&mut run));
                }
                continue;
            };
            if run.is_empty() {
                let s = along[i] + t0 * (along[i + 1] - along[i]);
                let (k, start) = at((s / period).floor() * period, i);
                run.push(start);
                run.extend_from_slice(&pts[k + 1..=i]);
            }
            if t1 < 1.0 {
                run.push(a + (b - a) * t1);
                runs.push(std::mem::take(&mut run));
            } else {
                run.push(b);
            }
        }
        if !run.is_empty() {
            runs.push(run);
        }
        runs
    }

    /// Liang–Barsky: the parameters along `a`→`b` at which it enters and leaves
    /// `view`, `None` where it misses.
    fn clip_segment(a: egui::Pos2, b: egui::Pos2, view: egui::Rect) -> Option<(f32, f32)> {
        let d = b - a;
        let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
        for (p, q) in [
            (-d.x, a.x - view.min.x),
            (d.x, view.max.x - a.x),
            (-d.y, a.y - view.min.y),
            (d.y, view.max.y - a.y),
        ] {
            if p == 0.0 {
                if q < 0.0 {
                    return None;
                }
            } else if p < 0.0 {
                t0 = t0.max(q / p);
            } else {
                t1 = t1.min(q / p);
            }
        }
        (t0 <= t1).then_some((t0, t1))
    }

    /// The selection outline for `id`, from the **preview** layer so it tracks a
    /// gesture.
    pub(crate) fn selection_quad(
        &self,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<[egui::Pos2; 4]> {
        self.quad_of(id, rect, ppp, true)
    }

    /// The same outline from the **committed** document, ignoring any gesture in
    /// flight.
    fn committed_quad(&self, id: NodeId, rect: egui::Rect, ppp: f32) -> Option<[egui::Pos2; 4]> {
        self.quad_of(id, rect, ppp, false)
    }

    /// A node's own box as four screen points, clockwise from its local
    /// top-left. Works for any node, selected or not, and for containers.
    fn quad_of(
        &self,
        id: NodeId,
        rect: egui::Rect,
        ppp: f32,
        preview: bool,
    ) -> Option<[egui::Pos2; 4]> {
        let local = match preview {
            true => self.session.preview_local_box(id)?,
            false => mastik_core::local_box(&self.session.doc, &self.session.resolved, id)?,
        };
        let world = match preview {
            true => self.session.preview_world_transform(id)?,
            false => self.session.resolved.world_transform(id)?,
        };
        Some(self.local_quad(local, world, rect, ppp))
    }

    /// A local-space rectangle through its world transform as four screen points,
    /// clockwise from the top-left; a rotated one stays a rotated quad.
    pub(crate) fn local_quad(
        &self,
        local: KRect,
        world: Affine,
        rect: egui::Rect,
        ppp: f32,
    ) -> [egui::Pos2; 4] {
        [
            (local.min_x(), local.min_y()),
            (local.max_x(), local.min_y()),
            (local.max_x(), local.max_y()),
            (local.min_x(), local.max_y()),
        ]
        .map(|(x, y)| self.to_screen(world * Point::new(x, y), rect, ppp))
    }

    /// The two ends of the selected line, in screen space — the chrome and the grab
    /// targets that replace a box for this one kind ([`lone_line`] says which).
    pub(super) fn line_ends(
        &self,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<(NodeId, egui::Pos2, egui::Pos2)> {
        // The gradient's handles stand in for the line's, as for the box's.
        if self.gradient_handles_up() {
            return None;
        }
        let (id, end) = lone_line(&self.session)?;
        let world = self.session.preview_world_transform(id)?;
        Some((
            id,
            self.to_screen(world * Point::ZERO, rect, ppp),
            self.to_screen(world * end, rect, ppp),
        ))
    }

    /// The selected railed text node and the screen point its type starts at,
    /// where the *slide along the rail* handle sits. Read from the preview layout;
    /// the gesture's arithmetic reads the committed one ([`Drag::RailOffset`]).
    pub(super) fn rail_handle(&self, rect: egui::Rect, ppp: f32) -> Option<(NodeId, egui::Pos2)> {
        let id = self.session.selection.single()?;
        let layout = self.session.preview_text_layout(id)?;
        let at = layout.warp.as_ref()?.start_point()?;
        let world = self.session.preview_world_transform(id)?;
        Some((id, self.to_screen(world * at, rect, ppp)))
    }

    /// Whether `screen` is grabbing that handle.
    pub(super) fn grab_rail_handle(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        // Refused on a locked selection, as the box handles are, and under the
        // gradient's handles.
        if self.selection_locked() || self.gradient_handles_up() {
            return None;
        }
        let (id, at) = self.rail_handle(rect, ppp)?;
        (at.distance(screen) <= HANDLE_PICK_PX).then_some(id)
    }

    /// The transaction sliding `id`'s type along its rail so its start follows
    /// `world`: `committed + nearest / len`. Read from `Resolved`, which a preview
    /// does not touch, or the gesture would be fed its own output. On a closed rail
    /// one drag goes at most half way round.
    pub(super) fn rail_offset_tx(&self, id: NodeId, world: Point) -> Transaction {
        let Some(NodeKind::Text { on_path_offset, .. }) =
            self.session.doc.get(id).map(|n| n.kind())
        else {
            return Transaction(vec![]);
        };
        let Some(layout) = self.session.resolved.text_layout(id) else {
            return Transaction(vec![]);
        };
        let (Some(warp), Some(node_world)) = (
            layout.warp.as_ref(),
            self.session.resolved.world_transform(id),
        ) else {
            return Transaction(vec![]);
        };
        let len = warp.length();
        if len <= 0.0 {
            return Transaction(vec![]);
        }
        let along = warp.nearest(node_world.inverse() * world).0;
        let offset = on_path_offset + along / len;
        // One lap on a closed rail, since `startOffset` need not wrap a negative.
        let offset = match warp.is_closed() {
            true => offset.rem_euclid(1.0),
            false => offset,
        };
        Transaction(vec![Operation::SetGeometry {
            id,
            geometry: mastik_core::GeometryPatch::TextPathOffset(offset),
        }])
    }

    /// Which end of the selected line `screen` is grabbing, if either; the nearer
    /// wins on a short line.
    pub(super) fn grab_line_end(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<LineEnd> {
        // A line's endpoints are its handles: refused on a locked selection.
        if self.selection_locked() {
            return None;
        }
        let (_, start, end) = self.line_ends(rect, ppp)?;
        [(LineEnd::Start, start), (LineEnd::End, end)]
            .into_iter()
            .map(|(which, at)| (which, at.distance(screen)))
            .filter(|(_, d)| *d <= HANDLE_PICK_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(which, _)| which)
    }

    /// The oriented box a **multi-selection's** chrome sits on: its frame transform
    /// and its extent in that frame's axes, shared by the handles and the size pill.
    ///
    /// Over the members' geometry quads, not ink bounds: a quad transforms
    /// exactly, so with `frame = G · F` the gesture cancels
    /// (`frame⁻¹ · (G · Wᵢ) = F⁻¹ · Wᵢ`) and the box does not grow as the set turns.
    pub(super) fn selection_frame_box(&self) -> Option<(Affine, KRect)> {
        let frame = self.selection_frame();
        let extent = self.selection_frame_extent(frame, |id| {
            Some((
                self.session.preview_local_box(id)?,
                self.session.preview_world_transform(id)?,
            ))
        })?;
        Some((frame, extent))
    }

    /// A multi-selection's frame transform: the stored orientation with the gesture
    /// in flight composed on top — the one place those are combined.
    pub(super) fn selection_frame(&self) -> Affine {
        self.drag.selection_frame().unwrap_or(Affine::IDENTITY) * self.session.selection.frame()
    }

    /// The selection's extent in `frame`'s axes over the members' **quads** from
    /// `quad`. The chrome passes the preview tree, the resize the committed one
    /// as the playhead poses it, never the gesture's preview, or a scaled box
    /// compounds.
    fn selection_frame_extent(
        &self,
        frame: Affine,
        quad: impl Fn(NodeId) -> Option<(KRect, Affine)>,
    ) -> Option<KRect> {
        let inv = frame.inverse();
        let mut out: Option<KRect> = None;
        for id in self.session.selection.ids() {
            // A member with no box (an empty group) contributes nothing.
            let Some((local, world)) = quad(*id) else {
                continue;
            };
            let m = inv * world;
            for (x, y) in [
                (local.x0, local.y0),
                (local.x1, local.y0),
                (local.x1, local.y1),
                (local.x0, local.y1),
            ] {
                let p = m * Point::new(x, y);
                let cell = KRect::new(p.x, p.y, p.x, p.y);
                out = Some(match out {
                    Some(b) => b.union(cell),
                    None => cell,
                });
            }
        }
        out
    }

    /// The box a multi-selection **resizes** about: the handles' oriented box off
    /// the committed tree. `None` means nothing contributed.
    fn selection_resize_box(&self) -> Option<tools::SelectionBox> {
        self.selection_resize_box_in(&self.session.doc, &self.session.resolved)
    }

    /// [`Self::selection_resize_box`] off `doc` and `res`: the drawn document
    /// inside `EditorSession::as_drawn`, where a Motion-mode gesture measures.
    pub(crate) fn selection_resize_box_in(
        &self,
        doc: &Document,
        res: &Resolved,
    ) -> Option<tools::SelectionBox> {
        let frame = self.session.selection.frame();
        let extent = self.selection_frame_extent(frame, |id| {
            Some((
                mastik_core::local_box(doc, res, id)?,
                res.world_transform(id)?,
            ))
        })?;
        Some(tools::SelectionBox { frame, extent })
    }

    /// A multi-selection's placed transform origin in world space, off the
    /// committed tree, for the verbs that turn or mirror the set about it; `None`
    /// while it sits on the centre or one layer is selected.
    pub(crate) fn selection_pivot_world(&self) -> Option<Point> {
        self.selection_pivot_world_in(&self.session.doc, &self.session.resolved)
    }

    /// [`Self::selection_pivot_world`] off `doc` and `res`.
    pub(crate) fn selection_pivot_world_in(&self, doc: &Document, res: &Resolved) -> Option<Point> {
        let f = self.session.selection.pivot()?;
        let b = self.selection_resize_box_in(doc, res)?;
        Some(b.frame * fraction_in(b.extent, f))
    }

    /// Hold a multi-selection's placed origin on the world point `at` after a
    /// commit turned or mirrored the set about it: a mirror reverses the box
    /// around the origin, so the fraction it was stored as names another point.
    pub(crate) fn keep_selection_pivot(&mut self, at: Point) {
        if let Some(b) = self.selection_resize_box() {
            self.keep_selection_pivot_on(at, b);
        }
    }

    /// [`Self::keep_selection_pivot`] against the box `b`, for a mirror worked
    /// out on the drawn document, whose origin is a drawn point.
    pub(crate) fn keep_selection_pivot_on(&mut self, at: Point, b: tools::SelectionBox) {
        let local = b.frame.inverse() * at;
        let axis = |v: f64, min: f64, extent: f64| match extent > ORIGIN_MIN_EXTENT {
            true => (v - min) / extent,
            false => 0.5,
        };
        let f = Vec2::new(
            axis(local.x, b.extent.x0, b.extent.width()),
            axis(local.y, b.extent.y0, b.extent.height()),
        );
        let centred = (f - Vec2::new(0.5, 0.5)).hypot() < 1e-9;
        self.session.selection.set_pivot((!centred).then_some(f));
    }

    /// The set's frame and placed origin as they are, for [`Self::note_selection_turn`]
    /// once a turn or mirror has committed.
    pub(crate) fn selection_turn_state(&self) -> (Affine, Option<Vec2>) {
        let s = &self.session.selection;
        (s.frame(), s.pivot())
    }

    /// File the frame and origin the step just committed left against that step,
    /// so its undo and redo put them back (`Selection::rewind_turn`).
    pub(crate) fn note_selection_turn(&mut self, before: (Affine, Option<Vec2>)) {
        if let Some(serial) = self.session.history.current() {
            self.session.selection.note_turn(serial, before);
        }
    }

    /// The transform box for the selection: one layer's rotated box, or the
    /// **oriented** box over a set, from the preview. A lone line has none
    /// ([`Self::line_ends`] replaces it), refused on the kind ([`lone_line`]) so it
    /// cannot fail open.
    pub(super) fn selection_handles(&self, rect: egui::Rect, ppp: f32) -> Option<Handles> {
        // The box steps aside for the gradient's handles: hidden handles that still
        // armed would resize from under them.
        if lone_line(&self.session).is_some() || self.gradient_handles_up() {
            return None;
        }
        let (target, box_, world, local_pivot) = match self.session.selection.ids() {
            [] => return None,
            // One `preview_local_box` walk, reused by `preview_pivot_in`.
            [id] => {
                let box_ = self.session.preview_local_box(*id)?;
                (
                    Target::Layer(*id),
                    box_,
                    self.session.preview_world_transform(*id)?,
                    self.session.preview_pivot_in(*id, box_),
                )
            }
            many => {
                // Carried by the frame's transform, never a re-union of upright
                // bounds, which would re-shape as the set shears or turns.
                let _ = many;
                let (frame, box_) = self.selection_frame_box()?;
                let placed = self.session.selection.pivot().map(|f| fraction_in(box_, f));
                (Target::Selection, box_, frame, placed)
            }
        };
        let at = |h: Handle| {
            let (ux, uy) = h.unit();
            world
                * Point::new(
                    box_.min_x() + box_.width() * ux,
                    box_.min_y() + box_.height() * uy,
                )
        };
        Some(Handles {
            target,
            pivot: world * local_pivot.unwrap_or_else(|| box_.center()),
            world,
            corners: Handle::CORNERS.map(|h| (h, self.to_screen(at(h), rect, ppp))),
            locked: self.selection_locked(),
        })
    }

    /// Whether the selection holds an effectively locked layer, which refuses its
    /// handles, a move and its spacing bands. The keyboard nudge does not ask.
    pub(crate) fn selection_locked(&self) -> bool {
        let doc = &self.session.doc;
        self.session
            .selection
            .ids()
            .iter()
            .any(|id| mastik_core::is_effectively_locked(doc, *id))
    }

    pub(super) fn draw_canvas(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        // The mode's own artwork, re-installed every frame, downstream of every way
        // the state can change; before `render_inputs` takes the borrow.
        let ghost = self.image_ghost().or_else(|| self.overlay_ghost());
        self.session.set_chrome_ghost(ghost);
        let onion = self.onion_now();
        self.session.set_onion(onion.0, onion.1);
        let ink = self
            .outline_view
            .then(|| outline_ink(self.session.preview_ground()));
        self.session.set_outline(ink);
        self.session.set_level_of_detail(true);

        // Pixel preview draws through the same path at one unit a pixel. It yields to
        // the eyedropper, which samples the canvas texture at device pixels.
        let preview = (self.pixel_preview && self.dropper_armed().is_none())
            .then(|| pixel_preview(&self.session.camera, self.canvas_px))
            .flatten();
        // Split the borrow so the read-only inputs and the mutable renderer coexist.
        let (camera, px) =
            preview.map_or((self.session.camera, self.canvas_px), |(c, s, _)| (c, s));
        let backdrop = self.session.preview_ground();
        let page = self.session.page;
        let stamps = (
            self.session.revision(),
            self.session.drawn(),
            self.session.shaped(),
        );
        let vision = self.vision_region(&camera, px);
        // The adaptive grid is shaded at device pixels, so never into pixel
        // preview's enlarged texture; a compare shows no grid.
        let lattice = (self.prefs.canvas.grid_adaptive
            && preview.is_none()
            && !self.peeking
            && self.session.compare.is_none())
        .then(|| self.grid_placed(rect, ppp))
        .flatten()
        .map(|p| p.lattice);
        let mut grid_shaded = false;
        // One clock for every moving picture: two copies of a GIF stay in step.
        let time = (!self.pause_animations).then(|| ui.input(|i| i.time));
        let pass = ui.ctx().cumulative_pass_nr();
        let held = (self.poster_hold.as_ref())
            .filter(|(_, at)| at + 1 >= pass)
            .map(|(id, _)| id.clone());
        self.canvas.images_mut().hold(held);
        self.canvas.images_mut().set_time(time);
        let (doc, res, overrides) = self.session.render_inputs();
        let ink = self.session.ink();
        let drawn = self.canvas.render(
            doc, res, overrides, stamps, ink, &camera, px, backdrop, page,
        );
        if let Some(tex) = drawn.map(|t| self.canvas.seen_through(t, vision)) {
            let shaded = lattice.and_then(|l| self.canvas.shade_grid(tex, &l));
            grid_shaded = shaded.is_some();
            let tex = shaded.unwrap_or(tex);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            match preview {
                // Enlarged over the canvas and cut to it; the texture is registered
                // with nearest sampling, which gives the hard pixel edges.
                Some((_, _, placed)) => {
                    let at = |x: f64, y: f64| rect.min + egui::vec2(x as f32, y as f32) / ppp;
                    let over = egui::Rect::from_min_max(
                        at(placed.x0, placed.y0),
                        at(placed.x1, placed.y1),
                    );
                    painter
                        .with_clip_rect(painter.clip_rect().intersect(rect))
                        .image(tex, over, uv, egui::Color32::WHITE);
                }
                None => {
                    painter.image(tex, rect, uv, egui::Color32::WHITE);
                }
            }
        }
        // An adjusted picture is showing a preview: ask for the frame that
        // promotes it, or the soft picture stays until the pointer moves.
        if self.canvas.images().wants_frame() {
            ui.ctx().request_repaint();
        }
        // A moving picture on show is owed its next frame, and only then.
        if let Some(due) = self.canvas.images().next_frame_in() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(due.max(0.0)));
        }
        // The eyedropper reads what was just drawn.
        if self.dropper_frame(ui, resp, rect, ppp) {
            ui.ctx().request_repaint();
        }

        // A peek shows the artwork and the ruler bars, which frame it, and nothing
        // drawn over it.
        if self.peeking {
            self.draw_rulers_and_guides(painter, rect, ppp, None);
            return;
        }

        // A compare draws its own chrome and none of the editing's.
        if self.session.compare.is_some() {
            self.paint_compare(ui, painter, rect, ppp);
            return;
        }

        // Overlays in paint order: the pixel grid over the artwork (already in the
        // texture when shaded), then labels and tracks under everything that
        // answers the pointer, then hover under the selection chrome.
        if !grid_shaded {
            self.draw_pixel_grid(painter, rect, ppp);
        }

        self.draw_layout_grids(painter, rect, ppp);

        self.draw_frame_labels(ui, painter, rect, ppp);

        self.draw_component_chrome(painter, rect, ppp);

        self.draw_grid_tracks(painter, rect, ppp);
        // A dialog or popup over the canvas keeps the pointer from these.
        let over = resp.contains_pointer();
        self.draw_spacing_bands(painter, rect, ppp, over);
        self.draw_loose_spacing(painter, rect, ppp, over);
        self.draw_repeat_gaps(painter, rect, ppp);
        self.draw_shape_handles(painter, rect, ppp);
        self.draw_warp(painter, rect, ppp);
        self.draw_blend_spine(painter, rect, ppp, resp);
        self.draw_scroll_view(painter, rect, ppp);
        self.draw_pattern_pick(painter, rect, ppp, resp);
        self.draw_brush_path(painter, rect, ppp, resp);

        // Before the hover outline, which rings the layer whose link dots show.
        self.note_link_hover(ui, rect, ppp, resp);
        self.draw_hover_outline(ui, painter, rect, ppp, resp);
        self.draw_slices(ui, painter, rect, ppp, resp);
        self.draw_panel_hover(painter, rect, ppp);
        self.draw_assistant_marks(painter, rect, ppp);

        self.draw_frame_drop_outline(ui, painter, rect, ppp, resp);
        self.draw_flex_landing(ui, painter, rect, ppp, resp);

        // During an Alt-drag, a dim outline of the original under the ghost copy.
        if self.alt_clone.is_some() {
            let staying = egui::Stroke::new(1.0, color::SELECT_DIM);
            for id in self.session.selection.ids() {
                if let Some(quad) = self.committed_quad(*id, rect, ppp) {
                    painter.add(egui::Shape::closed_line(quad.to_vec(), staying));
                }
            }
        }

        // Selection outlines from the preview; `chrome_hidden` covers this down to
        // the size badge, a set's `+` excepted.
        let offset = self.alt_clone_offset(rect, ppp);
        let stroke = egui::Stroke::new(1.2, color::SELECT);
        let chrome = !self.chrome_hidden();

        // Text line box, rail, then baselines, under the box and handles.
        if chrome {
            self.draw_text_line_boxes(painter, rect, ppp, offset);
            self.draw_text_rails(painter, rect, ppp, offset);
            self.draw_text_baselines(painter, rect, ppp, offset);
        }
        // A lone line is outlined along itself, never boxed; the kind is asked
        // separately, so a failed transform lookup draws nothing rather than a box.
        let lone = lone_line(&self.session).is_some();
        match self.line_ends(rect, ppp).filter(|_| chrome) {
            Some((_, a, b)) => {
                painter.line_segment([a + offset, b + offset], stroke);
                for at in [a, b] {
                    painter.rect_stroke(
                        egui::Rect::from_center_size(at + offset, egui::Vec2::splat(HANDLE_PX)),
                        egui::CornerRadius::ZERO,
                        egui::Stroke::new(HANDLE_STROKE_PX, color::SELECT),
                        egui::StrokeKind::Middle,
                    );
                }
            }
            // The shape builder draws its faces over the shapes; their own boxes on
            // top would bury the face under the pointer.
            None if chrome && !lone && self.tool != Tool::ShapeBuilder => {
                for id in self.session.selection.ids() {
                    if let Some(quad) = self.selection_quad(*id, rect, ppp) {
                        // Each box in its own layer's hue.
                        let hue = chrome_hue(&self.session.doc, *id);
                        painter.add(egui::Shape::closed_line(
                            quad.map(|p| p + offset).to_vec(),
                            egui::Stroke {
                                color: hue,
                                ..stroke
                            },
                        ));
                    }
                }
            }
            None => {}
        }

        // Where the Align card's visual centres would land, over the boxes and
        // under the handles.
        if chrome && self.visual_marks_shown() {
            for at in self.visual_centre_marks() {
                paint_visual_centre(painter, self.to_screen(at, rect, ppp) + offset);
            }
        }

        // The rail handle: a filled dot where the type starts.
        if chrome
            && self.mode == Mode::Normal
            && let Some((_, at)) = self.rail_handle(rect, ppp)
        {
            painter.circle_filled(at + offset, HANDLE_PX * 0.5, color::SELECT);
        }

        // Transform handles (not while editing text): hollow, so the corner shows.
        if self.mode == Mode::Normal
            && chrome
            && let Some(h) = self.selection_handles(rect, ppp)
        {
            // A multi-selection's box, dimmer than the members' own outlines. The
            // shape builder keeps only this box, as the bound of what it cuts: every
            // press there builds, so the handles would offer what it never does.
            let hue = self.selection_hue();
            let building = self.tool == Tool::ShapeBuilder;
            if h.target == Target::Selection || building {
                let quad: Vec<egui::Pos2> = h.corners.iter().map(|(_, p)| *p + offset).collect();
                let dim = if hue == color::COMPONENT {
                    color::COMPONENT_DIM
                } else {
                    color::SELECT_DIM
                };
                painter.add(egui::Shape::closed_line(quad, egui::Stroke::new(1.0, dim)));
            }
            for (_, pos) in h.corners.iter().filter(|_| !building) {
                painter.rect_stroke(
                    egui::Rect::from_center_size(*pos + offset, egui::Vec2::splat(HANDLE_PX)),
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(HANDLE_STROKE_PX, hue),
                    egui::StrokeKind::Middle,
                );
            }
        }

        // The key layer, over the selection boxes.
        self.draw_key_outline(painter, rect, ppp);

        // The prototype's connectors and link dots, while prototype mode is on.
        if chrome && self.mode == Mode::Normal {
            self.draw_prototype_links(ui, painter, rect, ppp);
            // Annotated layers' marks, their notes on hover.
            self.draw_annotation_marks(ui, painter, rect, ppp, resp);
        }

        // Not under `chrome`: its hit route (`set_plus_at`) works either way.
        self.draw_set_plus(painter, rect, ppp);

        if self.mode == Mode::Normal && chrome {
            self.draw_pivot(ui, painter, rect, ppp, resp);
        }

        // One readout under the selection: a create drag's size, else the origin
        // fields while the crosshair is armed over a layer or a set, else the size
        // badge.
        if self.mode == Mode::Normal && chrome {
            let armed = self.show_pivot && !self.session.selection.is_empty();
            if matches!(self.drag, Drag::Create { .. }) {
                let _ = self.draw_create_badge(ui, painter, rect, ppp, resp);
            } else if armed {
                let _ = self.origin_fields(ui, rect, ppp);
            } else if self.show_size_badge {
                let _ = self.draw_size_badge(painter, rect, ppp, offset);
            }
        }

        // Outside the `chrome` guard: the chrome is hidden for that whole mode.
        let _ = self.crop_exit_pill(ui, rect, ppp);

        // Over the selection chrome, so no hairline crosses the number.
        self.draw_measures(ui, painter, rect, ppp, resp);

        // The bar's leap labels, over everything a layer wears.
        let pointed = self
            .command_bar
            .as_ref()
            .and_then(|_| self.pointed_at(ui, rect, ppp, resp));
        self.draw_line_references(painter, rect, ppp);
        self.draw_leap_labels(painter, rect, ppp, pointed);

        // Snap lines for the live gesture; the pen's come from the hover position,
        // from before its first anchor too.
        let pen_hover = self.pen.is_some() || self.tool == Tool::Pen;
        if let Some(p) = resp
            .interact_pointer_pos()
            .or_else(|| resp.hover_pos().filter(|_| pen_hover))
        {
            let world = self.to_world(p, rect, ppp);
            let (shift, ctrl) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
            // `snap::Marks` for every arm (only a move makes gaps).
            let marks: snap::Marks = match &self.drag {
                Drag::Move { anchor } => self.snapped_move(world - *anchor, shift).1,
                Drag::Resize { target, handle } => {
                    self.snapped_resize(*target, *handle, world).1.into()
                }
                Drag::Points { id, grab, anchor } => {
                    let base = self.anchor_position(*id, *anchor);
                    self.snapped_point(*id, base, Some(*anchor), world - *grab, shift)
                        .1
                }
                // A bend moves control points, which nothing snaps.
                Drag::Segment { id, at, t, grab } if !ctrl => {
                    let base = self.segment_position(*id, *at, *t);
                    self.snapped_point(*id, base, None, world - *grab, shift).1
                }
                Drag::PointBox {
                    id, handle, grab, ..
                } => self.snapped_point_box(*id, *handle, *grab, world).1.into(),
                Drag::LineEnd { id, which } => self.line_end_marks(*id, *which, world, shift),
                Drag::OverlayAt { grab, from, .. } => {
                    self.snapped_overlay(*from, *grab, world, shift).1
                }
                Drag::ProtoMark {
                    mark, grab, from, ..
                } => {
                    let alt = ui.input(|i| i.modifiers.alt);
                    self.moved_proto_mark(*mark, *grab, *from, world, shift, alt)
                        .1
                }
                _ if pen_hover => self.pen_point(world, shift).1,
                _ => snap::Marks::default(),
            };
            // A snap's guide is a distance shown, so it wears the measure's hue.
            let guide_stroke = egui::Stroke::new(1.0, color::MEASURE);
            for g in marks.guides {
                let (a, b) = match g.axis {
                    Axis::Vertical => (Point::new(g.at, g.from), Point::new(g.at, g.to)),
                    Axis::Horizontal => (Point::new(g.from, g.at), Point::new(g.to, g.at)),
                };
                painter.line_segment(
                    [self.to_screen(a, rect, ppp), self.to_screen(b, rect, ppp)],
                    guide_stroke,
                );
            }
            // The gaps an equal-spacing snap made, drawn as Alt-hover measures.
            for m in marks.gaps {
                self.draw_measure(painter, rect, ppp, m);
            }
            if let Some(p) = marks.point {
                let at = self.to_screen(p.at, rect, ppp);
                let cross = p.kind == snap::PointKind::Intersection;
                draw_snap_target(painter, at, p.kind.label(), cross);
            }
            if let Some(h) = marks.hint {
                draw_snap_hint(painter, self.to_screen(h.at, rect, ppp));
            }
            if shift && let Drag::Handle { id, at, .. } = self.drag {
                self.draw_handle_step(painter, rect, ppp, id, at, world);
            }
        }

        // The points the Clean up card's shown row would take away, in the snaps' red.
        for p in self.cleanup_dropping() {
            painter.circle_filled(
                self.to_screen(*p, rect, ppp),
                DROPPING_DOT_PX,
                color::MEASURE,
            );
        }
        // The points the Distort card's shown row would add, hollow in the selection's
        // blue, as Clean up marks the ones it would drop.
        for p in self.distort_adding() {
            painter.circle_stroke(
                self.to_screen(*p, rect, ppp),
                DROPPING_DOT_PX,
                egui::Stroke::new(1.0, color::SELECT),
            );
        }

        // As chrome, since the renderer's ghost can be culled with the root.
        if let Some(area) = self.create_outline_box(ui, rect, ppp, resp) {
            painter.rect_stroke(
                self.world_rect_to_screen(area, rect, ppp),
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.5, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }

        if let Drag::Marquee {
            lasso: Some(trail), ..
        } = &self.drag
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.draw_lasso(painter, rect, ppp, trail, self.to_world(p, rect, ppp));
        } else if let Drag::Marquee { origin, .. } = &self.drag
            && let Some(p) = resp.interact_pointer_pos()
        {
            let end = self.to_world(p, rect, ppp);
            let area = KRect::new(
                origin.x.min(end.x),
                origin.y.min(end.y),
                origin.x.max(end.x),
                origin.y.max(end.y),
            );
            let r = self.world_rect_to_screen(area, rect, ppp);
            painter.rect_filled(r, egui::CornerRadius::ZERO, color::MARQUEE_FILL);
            painter.rect_stroke(
                r,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.0, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }
        // The in-progress pen path, drawn as the stroke it will become.
        if let Some(pen) = &self.pen {
            let ink = color_to_egui(PEN_STROKE_COLOR);
            let width = (PEN_STROKE_WIDTH * self.session.camera.zoom) as f32 / ppp;
            let seg = egui::Stroke::new(width.max(1.0), ink);
            let outline = tools::pen_outline(&pen.anchors, false);
            // One polyline, or a thick stroke shows notches at butt ends.
            for sub in self.flatten_to_screen(&outline, rect, ppp) {
                painter.add(sub.stroked(seg));
            }

            // The segment the next click would add, at half opacity, to where the
            // anchor would land, or to the first anchor when closing. None while
            // Ctrl holds the run's points: no press places one.
            let (held, ctrl) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
            let holding = self.pen_holds_points(ctrl);
            let pointer = resp
                .hover_pos()
                .filter(|_| !holding)
                .map(|h| self.pen_point(self.to_world(h, rect, ppp), held).0);
            let closing = pointer.and_then(|w| {
                tools::pen_close_snap(
                    &pen.anchors,
                    w,
                    self.points_per_world(),
                    f64::from(PEN_PICK_PX),
                )
            });
            if let (Some(last), Some(to)) = (pen.anchors.last(), closing.or(pointer)) {
                let pending = tools::pen_outline(&[*last, PenAnchor::corner(to)], false);
                let ghost = egui::Stroke::new(seg.width, ink.gamma_multiply(0.45));
                for sub in self.flatten_to_screen(&pending, rect, ppp) {
                    painter.add(sub.stroked(ghost));
                }
            }

            // The handles of the anchor being shaped, or of every anchor while Ctrl
            // holds the points, so each can be taken.
            let shown = match holding {
                true => &pen.anchors[..],
                false => &pen.anchors[pen.anchors.len().saturating_sub(1)..],
            };
            for a in shown.iter().filter(|a| !a.is_corner()) {
                let at = self.to_screen(a.at, rect, ppp);
                let handle = egui::Stroke::new(1.0, color::SELECT_DIM);
                for side in Side::BOTH {
                    if (a.handle(side) - a.at).hypot() <= HANDLE_DRAWN {
                        continue;
                    }
                    let h = self.to_screen(a.handle(side), rect, ppp);
                    painter.line_segment([h, at], handle);
                    painter.circle_filled(h, HANDLE_DOT_PX, color::SELECT);
                }
            }
            // The anchors placed so far, always circles since nothing is settled.
            for (i, a) in pen.anchors.iter().enumerate() {
                let at = self.to_screen(a.at, rect, ppp);
                paint_anchor(painter, at, color::POINT);
                // The armed close target wears a ring.
                if i == 0 && closing.is_some() {
                    painter.circle_stroke(
                        at,
                        SNAP_RING_PX,
                        egui::Stroke::new(SNAP_RING_STROKE_PX, color::SELECT),
                    );
                }
            }

            // Another path's open end, which a press would join, ringed likewise.
            if closing.is_none()
                && !holding
                && let Some(p) = resp.hover_pos()
                && let Some(edit) = self.pen_join_target(self.to_world(p, rect, ppp))
                && let Some(end) = edit.endpoint()
            {
                let at = self.to_screen(end, rect, ppp);
                paint_anchor(painter, at, color::POINT);
                painter.circle_stroke(
                    at,
                    SNAP_RING_PX,
                    egui::Stroke::new(SNAP_RING_STROKE_PX, color::SELECT),
                );
            }

            // The segment's angle and length beside the pointer.
            if let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos())
                && let Some((from, to)) = pen_segment(pen, closing.or(pointer))
                && (to - from).hypot() >= 0.5
            {
                crate::overlays::paint::paint_label(
                    painter,
                    p,
                    &segment_readout(from, to),
                    None,
                    color::BADGE,
                );
            }
            ui.ctx().request_repaint();
        } else if self.drag.is_none()
            && !self.gesture_cancelled
            // Not while Ctrl makes the pen point editing.
            && !ui.input(|i| i.modifiers.ctrl || i.modifiers.command)
            && let Some(p) = resp.hover_pos()
            // The standalone pen reaches any open end; the others via `pen_verb`.
            // Only with nothing in hand, as `draw_points` gates hover.
            && let Some(edit) = match self.tool {
                Tool::Pen => self.pen_resume_target(self.to_world(p, rect, ppp)),
                _ => match self.pen_verb(self.to_world(p, rect, ppp)) {
                    Some(PenVerb::Continue(edit)) => Some(*edit),
                    _ => None,
                },
            }
            && let Some(end) = edit.endpoint()
        {
            // An open endpoint the next press would resume.
            let at = self.to_screen(end, rect, ppp);
            paint_anchor(painter, at, color::POINT);
            painter.circle_stroke(
                at,
                SNAP_RING_PX,
                egui::Stroke::new(SNAP_RING_STROKE_PX, color::SELECT),
            );
        }

        self.draw_pencil(painter, rect, ppp, resp);
        self.mirror_chrome(ui, painter, rect, ppp);
        if self.tool == Tool::ShapeBuilder {
            self.draw_builder(painter, rect, ppp, resp);
        }
        self.draw_knife(painter, rect, ppp);

        // Under the points and handles, which are what a press takes.
        self.draw_combs(painter, rect, ppp);
        self.draw_points(painter, rect, ppp, resp);

        // Image editing's crop window; not inside `draw_points`, which returns
        // unless the node tool has a path.
        // Retouching hides the crop's handles; the brush takes their place.
        match self.retouch.is_some() {
            true => self.draw_retouch_brush(painter, rect, ppp, resp),
            false => self.draw_crop_box(painter, rect, ppp),
        }

        self.draw_gradient_handles(painter, rect, ppp);
        let pointer = resp
            .interact_pointer_pos()
            .map(|p| self.to_world(p, rect, ppp));
        self.draw_mesh_handles(painter, rect, ppp, pointer);
        self.draw_width_handles(painter, rect, ppp);

        // Find and replace's matches, under the edited text's own highlight.
        self.paint_find_marks(painter, rect, ppp);

        // Text caret and selection highlight. The phase is asked unconditionally:
        // `CaretBlink` notices a caret move by being asked.
        let (now, focused) = ui.input(|i| (i.time, i.focused));
        let caret = self.text.as_mut().map(|s| s.caret_phase(now, focused));
        if let Some(session) = &self.text
            && let Some(world) = self.session.preview_world_transform(session.id)
        {
            // Several convex quads per line on a curve: `convex_polygon` mis-draws
            // a concave one.
            for q in session.editor.selection_quads() {
                painter.add(egui::Shape::convex_polygon(
                    self.poly(&q, world, rect, ppp),
                    color::accent().gamma_multiply_u8(70),
                    egui::Stroke::NONE,
                ));
            }
            // Misspelled words, just under each word's baseline.
            if self.prefs.spell_check {
                let editor = &session.editor;
                let caret = (!editor.has_selection()).then(|| editor.selected_range().start);
                let runs = editor.locale_runs();
                for r in self.spell.misspelled(editor.content(), &runs, caret) {
                    for q in editor.squiggle_quads(r) {
                        let p = self.poly(&q, world, rect, ppp);
                        ui::paint_squiggle(painter, p[3], p[2]);
                    }
                }
            }
            // Only the caret blinks; the highlight shows even unfocused.
            if caret.is_some_and(|(on, _)| on) {
                let caret_width = 1.5 / self.session.camera.zoom.max(f64::EPSILON);
                for q in session.editor.caret_quads(caret_width) {
                    painter.add(egui::Shape::convex_polygon(
                        self.poly(&q, world, rect, ppp),
                        color::accent(),
                        egui::Stroke::NONE,
                    ));
                }
            }
        }
        // Repaint at the next blink flip; `None` (unfocused) asks for nothing.
        if let Some((_, Some(after))) = caret {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(after));
        }

        self.draw_drop_indicator(ui, painter, rect, ppp);
        self.draw_preparing(ui, painter, rect, ppp, resp);

        // Over everything.
        self.draw_rulers_and_guides(painter, rect, ppp, resp.hover_pos());

        if resp.dragged() {
            ui.ctx().request_repaint();
        }
    }

    /// The edge a badge hangs from and the box whose numbers it quotes; shared by
    /// the size badge and the origin fields, which take turns in one slot. A set's
    /// edge comes off the oriented box `selection_frame_box` answers.
    pub(super) fn badge_placement(
        &self,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) -> Option<(BadgeEdge, KRect)> {
        match self.session.selection.ids() {
            [] => None,
            [id] => {
                let quad = self.selection_quad(*id, rect, ppp)?;
                let local = self.session.preview_local_box(*id)?;
                // The edge from the quad itself, so shear costs nothing.
                Some((badge_edge(&quad.map(|p| p + offset))?, local))
            }
            many => {
                // The box the handles sit on; the numbers are its extent.
                let _ = many;
                let (frame, box_) = self.selection_frame_box()?;
                let quad = [
                    (box_.x0, box_.y0),
                    (box_.x1, box_.y0),
                    (box_.x1, box_.y1),
                    (box_.x0, box_.y1),
                ]
                .map(|(x, y)| self.to_screen(frame * Point::new(x, y), rect, ppp) + offset);
                Some((badge_edge(&quad)?, box_))
            }
        }
    }

    /// The `W × H` pill under the selection.
    ///
    /// A single selection reports its own width and height; a set the oriented
    /// box's extent. The pill turns with the shape. A locked layer's badge carries
    /// the filled lock; `offset` moves it onto the Alt-drag copy
    /// ([`Self::alt_clone_offset`]).
    pub(super) fn draw_size_badge(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        offset: egui::Vec2,
    ) -> Option<()> {
        // No badge on a lone line; refused on the kind, so a failed transform
        // lookup cannot fail open.
        if lone_line(&self.session).is_some() {
            return None;
        }

        let ids = self.session.selection.ids();
        let (edge, box_) = self.badge_placement(rect, ppp, offset)?;
        // W × H of the layer, not of the edge the pill landed on.
        let mut label = size_label(box_);
        // A frame that picks its mode by width names the mode its width — the
        // one a resize is previewing — picks.
        if let [id] = ids
            && let Some(mode) = width_mode_label(&self.session.doc, *id, box_.width())
        {
            label = format!("{label} · {mode}");
        }
        let marks = size_badge_marks(&self.session.doc, ids);
        paint_size_pill(painter, edge, label, &marks, self.selection_hue());
        Some(())
    }

    /// Each video being prepared where it will land, and one the Image tool
    /// holds where it is being drawn: its first frame once decoded, dashed
    /// round, and in its middle a pill reading the progress (*Waiting* before
    /// it starts) with a 3 px line under it. Chrome, not a layer: nothing on
    /// it is selectable, and it goes
    /// when the video lands or is stopped.
    fn draw_preparing(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        /// The progress line's thickness, and its air under the pill.
        const LINE: f32 = 3.0;
        const LINE_GAP: f32 = 2.0;
        let inner = self.canvas_inner(rect);
        let painter = painter.with_clip_rect(inner);
        let drawn = match self.drag {
            Drag::Create {
                shape: Tool::Image, ..
            } if self.pending_images.is_empty() => self
                .create_outline_box(ui, rect, ppp, resp)
                .and_then(|b| self.pending_video_placeholder(b)),
            _ => None,
        };
        for p in self.preparing_placeholders().into_iter().chain(drawn) {
            let screen = self.world_rect_to_screen(p.world, rect, ppp);
            // Covering the box, as a Fill frames it: a shape it replaces may
            // not have the video's proportions.
            if let Some((tex, px)) = p.first
                && px.x > 0.0
                && px.y > 0.0
                && screen.height() > 0.0
            {
                let (box_aspect, aspect) = (screen.aspect_ratio(), px.x / px.y);
                let half = match aspect > box_aspect {
                    true => egui::vec2(0.5 * box_aspect / aspect, 0.5),
                    false => egui::vec2(0.5, 0.5 * aspect / box_aspect),
                };
                let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), half * 2.0);
                painter.image(tex, screen, uv, egui::Color32::WHITE);
            }
            crate::ui::dashed_rect(&painter, screen, egui::Stroke::new(1.5, color::SELECT));
            let word = match p.queued {
                true => "Waiting".to_owned(),
                false => format!("Preparing · {}%", p.pct),
            };
            // The pill and its line centred together on the box.
            let centre = screen.center() - egui::vec2(0.0, (LINE_GAP + LINE) * 0.5);
            let pill = crate::ui::canvas_pill(
                &painter,
                centre,
                egui::Align2::CENTER_CENTER,
                &word,
                color::BADGE,
            );
            let track = egui::Rect::from_min_size(
                egui::pos2(pill.left(), pill.bottom() + LINE_GAP),
                egui::vec2(pill.width(), LINE),
            );
            let radius = LINE * 0.5;
            painter.rect_filled(track, radius, color::BADGE.gamma_multiply(0.3));
            let mut filled = track;
            filled.set_width(track.width() * p.done.clamp(0.0, 1.0));
            painter.rect_filled(filled, radius, color::BADGE);
        }
    }

    /// Announce a drag of files over the window and what a release would do: place
    /// a new layer, or replace the picture of the shape it lands on. It asks the
    /// release's own questions (`drop_point`, `image_drop_target`). The border goes
    /// round the target frame, falling back to [`Self::canvas_inner`]. The count is
    /// of files, since bytes are not read until the drop.
    fn draw_drop_indicator(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        /// The border drawn inside the canvas edge, when there is no frame to
        /// put one round instead.
        const BORDER: f32 = 2.0;
        let (files, svgs, pdfs) = ui.input(|i| {
            let hovered = &i.raw.hovered_files;
            (
                hovered.len(),
                hovered.iter().filter(|f| hovers_svg(f)).count(),
                hovered.iter().filter(|f| hovers_pdf(f)).count(),
            )
        });
        if files == 0 {
            return;
        }
        // One gate for outline and words, `drop_images_at`'s own: a single picture on
        // the shape. An SVG or a PDF makes layers instead.
        let at = self.drop_point(ui.ctx());
        // One data file over an instance a list can be made of: `drop_chart_data`'s
        // own question, ringed and worded as the list it makes.
        let data_file = ui.input(|i| {
            let f = i.raw.hovered_files.first()?;
            let name = f.path.as_ref()?.file_name()?.to_string_lossy().into_owned();
            mastik_core::chart::table_io::Format::of_name(&name).map(|_| name)
        });
        if files == 1
            && let Some(name) = data_file
            && let Some(instance) = at.and_then(|p| self.list_drop_target(p))
        {
            let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
            self.stroke_outlines(
                painter,
                instance,
                rect,
                ppp,
                stroke,
                self.outline_view(stroke),
            );
            if let Some(c) = self
                .session
                .preview_world_bounds(instance)
                .map(|b| b.center())
            {
                paint_drop_label(
                    painter,
                    self.canvas_inner(rect),
                    self.to_screen(c, rect, ppp),
                    &format!("Make a list from {name}"),
                );
            }
            return;
        }
        let replacing = at
            .filter(|_| files == 1 && svgs + pdfs == 0)
            .and_then(|p| self.image_drop_target(Some(p)));
        // The hover outline's weight and hue, so it does not read as selected.
        let anchor = match replacing {
            Some((id, _)) => {
                let stroke = egui::Stroke::new(HOVER_RING_PX, color::SELECT);
                self.stroke_outlines(painter, id, rect, ppp, stroke, self.outline_view(stroke));
                self.session.preview_world_bounds(id).map(|b| b.center())
            }
            None => None,
        };
        // Where the picture goes: the shape, the drop point, or the view centre.
        let world = anchor.or(at).unwrap_or_else(|| self.viewport_centre());
        // `canvas_inner`, not `rect`, so neither mark crosses the rulers.
        let inner = self.canvas_inner(rect);
        let frame = self
            .target_artboard(world)
            .and_then(|(id, _)| self.committed_quad(id, rect, ppp))
            .filter(|quad| inner.contains_rect(egui::Rect::from_points(quad)));
        match frame {
            Some(quad) => {
                painter.add(egui::Shape::closed_line(
                    quad.to_vec(),
                    egui::Stroke::new(HOVER_RING_PX, color::SELECT),
                ));
            }
            None => {
                painter.rect_stroke(
                    inner,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(BORDER, color::SELECT),
                    egui::StrokeKind::Inside,
                );
            }
        }
        let name =
            replacing.map(|(id, _)| crate::private::layer(&self.session.doc, id).into_owned());
        paint_drop_label(
            painter,
            inner,
            self.to_screen(world, rect, ppp),
            &drop_label(files, svgs, pdfs, name.as_deref()),
        );
    }

    /// Flatten a world-space path to screen points at a screen-pixel tolerance.
    /// Each [`Polyline`] records whether its subpath closes: `Shape::line` leaves
    /// the closing edge undrawn.
    pub(crate) fn flatten_to_screen(
        &self,
        path: &mastik_core::kurbo::BezPath,
        rect: egui::Rect,
        ppp: f32,
    ) -> Vec<Polyline> {
        use mastik_core::kurbo::PathEl;
        const SCREEN_TOLERANCE: f64 = 0.25;
        let tolerance = SCREEN_TOLERANCE / self.session.camera.zoom.max(f64::EPSILON);
        let mut out: Vec<Polyline> = Vec::new();
        mastik_core::kurbo::flatten(path, tolerance, |el| match el {
            PathEl::MoveTo(p) => out.push(Polyline {
                pts: vec![self.to_screen(p, rect, ppp)],
                closed: false,
            }),
            PathEl::LineTo(p) => {
                if let Some(sub) = out.last_mut() {
                    sub.pts.push(self.to_screen(p, rect, ppp));
                }
            }
            PathEl::ClosePath => {
                if let Some(sub) = out.last_mut() {
                    sub.closed = true;
                }
            }
            _ => {}
        });
        out
    }

    /// A world-space rect as an axis-aligned screen rect.
    pub(crate) fn world_rect_to_screen(&self, b: KRect, rect: egui::Rect, ppp: f32) -> egui::Rect {
        egui::Rect::from_min_max(
            self.to_screen(Point::new(b.min_x(), b.min_y()), rect, ppp),
            self.to_screen(Point::new(b.max_x(), b.max_y()), rect, ppp),
        )
    }

    /// A local polygon's corners in screen space, correct under rotation (§15 D407).
    fn poly(&self, ps: &[Point], world: Affine, rect: egui::Rect, ppp: f32) -> Vec<egui::Pos2> {
        ps.iter()
            .map(|p| self.to_screen(world * *p, rect, ppp))
            .collect()
    }
}
