//! Placing an overlay and moving prototype marks on the canvas: the overlay
//! ghost and its snap, the snap points' and scroll triggers' marks, and their
//! drops.

use super::*;

/// One of prototype mode's marks on the canvas that a drag moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ProtoMark {
    /// A snap point of a layer that follows the drag, drawn as a ghost of it.
    Point { node: NodeId, point: ItemId },
    /// The point a scroll trigger fires at, drawn as a line across its frame.
    Past { node: NodeId, reaction: ItemId },
}

impl MastikApp {
    /// The overlay being placed by hand: while prototype mode is on and the
    /// open popover is an *Open overlay* or *Swap overlay* at *Manual* on a layer
    /// of this page. Its offset is the one being dragged or typed, else the saved.
    pub(crate) fn overlay_placing(&self) -> Option<Placing> {
        if !self.prototype_mode() {
            return None;
        }
        let at = self.popovers.action?;
        let doc = &self.session.doc;
        if doc.page_of(at.node) != Some(self.session.page) {
            return None;
        }
        let r = doc
            .get(at.node)?
            .reactions()
            .iter()
            .find(|r| r.id == at.reaction)?;
        let (overlay, settings) = match &find(&r.actions, at.action)?.value {
            Action::OpenOverlay {
                overlay, settings, ..
            }
            | Action::SwapOverlay {
                overlay, settings, ..
            } => (*overlay, *settings),
            _ => return None,
        };
        let OverlayPosition::Manual { x, y } = settings.position else {
            return None;
        };
        let frame = mastik_core::prototype::resolve_target(doc, at.node, overlay);
        if !is_frame(doc, frame) {
            return None;
        }
        let offset = match self.doc_now.drag {
            Drag::OverlayAt { action, now, .. } if action == at => now,
            _ => self
                .proto
                .held_at
                .filter(|(a, _)| *a == at.action)
                .map_or(mastik_core::kurbo::Vec2::new(x, y), |(_, v)| v),
        };
        Some(Placing { at, frame, offset })
    }

    /// Where the overlay being placed sits in world space: its offset from the
    /// top-left of the opening layer's box, at the frame's drawn size.
    pub(crate) fn placing_rect(&self, p: &Placing) -> Option<mastik_core::kurbo::Rect> {
        let q = self.world_quad(p.at.node)?;
        let corner = q.iter().fold(q[0], |m, c| {
            mastik_core::kurbo::Point::new(m.x.min(c.x), m.y.min(c.y))
        });
        let size = self
            .session
            .resolved
            .used_kind(&self.session.doc, p.frame)?
            .box_size()?;
        Some(mastik_core::kurbo::Rect::from_origin_size(
            corner + p.offset,
            size,
        ))
    }

    /// The overlay being placed, drawn as itself at half strength over the page
    /// where it would open: the chrome ghost `draw_canvas` installs each frame.
    pub(crate) fn overlay_ghost(&self) -> Option<(NodeId, mastik_render::Ghost)> {
        let p = self.overlay_placing()?;
        let r = self.placing_rect(&p)?;
        let doc = &self.session.doc;
        let page = self.session.page;
        let mut node =
            mastik_render::ghost_as_drawn(doc, &self.session.resolved, p.frame, PLACING_ACTOR)?;
        node.transform = mastik_core::kurbo::Affine::translate(r.origin().to_vec2());
        node.opacity *= PLACING_ALPHA;
        Some((
            p.frame,
            mastik_render::Ghost {
                parent: page,
                index: doc.get(page)?.children().len(),
                node,
            },
        ))
    }

    /// Whether a press at `screen` takes the placed overlay's ghost, as it was
    /// drawn last frame.
    pub(crate) fn ghost_at(&self, screen: egui::Pos2) -> bool {
        self.prototype_mode()
            && self
                .proto
                .hits
                .ghost_rect
                .get()
                .is_some_and(|r| r.contains(screen))
            && self.overlay_placing().is_some()
    }

    /// The ghost's offset for a drag from `grab` to `world` that began at `from`,
    /// snapped as a moved layer's box is (Shift keeps it to one axis), and the
    /// marks that snap draws. Whole points, as the offset is stored.
    pub(crate) fn snapped_overlay(
        &self,
        from: mastik_core::kurbo::Vec2,
        grab: mastik_core::kurbo::Point,
        world: mastik_core::kurbo::Point,
        shift: bool,
    ) -> (mastik_core::kurbo::Vec2, crate::snap::Marks) {
        let raw = world - grab;
        let axes = crate::snap::move_axes(raw, shift);
        let delta = crate::snap::constrain(raw, axes);
        let whole =
            |v: mastik_core::kurbo::Vec2| mastik_core::kurbo::Vec2::new(v.x.round(), v.y.round());
        let Some(base) = self
            .overlay_placing()
            .and_then(|p| self.placing_rect(&Placing { offset: from, ..p }))
        else {
            return (whole(from + delta), crate::snap::Marks::default());
        };
        let snapped = crate::snap::snap_rect(base + delta, axes, &self.snapping(&[]));
        (whole(from + delta + snapped.adjust), snapped.marks)
    }

    /// The ghost's drop: the offset it was dragged to, in whole points, written
    /// as the action's manual position, one *Overlay* step.
    pub(crate) fn drop_overlay(&mut self, at: ActionAt, now: mastik_core::kurbo::Vec2) {
        let doc = &self.session.doc;
        let Some(n) = doc.get(at.node) else { return };
        let mut list = n.reactions().to_vec();
        let Some(r) = list.iter_mut().find(|r| r.id == at.reaction) else {
            return;
        };
        let Some(k) = find_mut(&mut r.value.actions, at.action) else {
            return;
        };
        let (Action::OpenOverlay { settings, .. } | Action::SwapOverlay { settings, .. }) =
            &mut k.value
        else {
            return;
        };
        let position = OverlayPosition::Manual {
            x: now.x.round(),
            y: now.y.round(),
        };
        if settings.position == position {
            return;
        }
        settings.position = position;
        self.write_reactions(at.node, list, "Overlay", icon::OVERLAY_OPEN);
    }

    /// The placed overlay's ring, over its ghost: the selection's blue, heavier
    /// under the pointer or while dragged. Notes the ghost's screen box for the
    /// next frame's press.
    pub(super) fn draw_placing(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let shown = self.overlay_placing().and_then(|p| {
            let r = self.placing_rect(&p)?;
            let a = self.to_screen(r.origin(), rect, ppp);
            let b = self.to_screen(mastik_core::kurbo::Point::new(r.x1, r.y1), rect, ppp);
            Some(egui::Rect::from_two_pos(a, b))
        });
        self.proto.hits.ghost_rect.set(shown);
        let Some(r) = shown else { return };
        let hot = matches!(self.doc_now.drag, Drag::OverlayAt { .. })
            || ui.ctx().pointer_hover_pos().is_some_and(|p| r.contains(p));
        let w = if hot { 2.0 } else { 1.0 };
        painter.rect_stroke(
            r,
            0.0,
            egui::Stroke::new(w, color::SELECT),
            egui::StrokeKind::Outside,
        );
    }
}

/// The actor a placed overlay's ghost ids are minted under: ids no document
/// holds, read only by the scene walk.
pub(super) const PLACING_ACTOR: u64 = 0x0FE4;
/// How strongly the placed overlay's ghost draws.
pub(super) const PLACING_ALPHA: f32 = 0.5;

/// How far either side of a scroll trigger's line a press takes it, in screen
/// points: the line is a hairline, so it needs a band to be grabbed.
pub(super) const PAST_REACH: f32 = 4.0;

impl MastikApp {
    /// `id`'s box in world space, bounding its quad.
    pub(super) fn world_bounds(&self, id: NodeId) -> Option<mastik_core::kurbo::Rect> {
        let q = self.world_quad(id)?;
        let r = mastik_core::kurbo::Rect::from_points(q[0], q[0]);
        Some(q.iter().fold(r, |r, p| r.union_pt(*p)))
    }

    /// The layer whose marks show: the one selected, in prototype mode.
    pub(super) fn marked_layer(&self) -> Option<NodeId> {
        self.prototype_mode()
            .then(|| self.session.selection.single())
            .flatten()
    }

    /// The value `mark` holds: a snap point's offset, or a scroll trigger's
    /// point in `x`; a drag's under way, else one held in its field, else the
    /// saved one.
    pub(crate) fn proto_mark_value(&self, mark: ProtoMark) -> Option<mastik_core::kurbo::Vec2> {
        if let Drag::ProtoMark { mark: m, now, .. } = self.doc_now.drag
            && m == mark
        {
            return Some(now);
        }
        if let ProtoMark::Point { point, .. } = mark
            && let Some((_, v)) = self.proto.held_point.filter(|(p, _)| *p == point)
        {
            return Some(v);
        }
        let doc = &self.session.doc;
        match mark {
            ProtoMark::Point { node, point } => {
                let f = doc.get(node)?.play().follow.as_ref()?;
                let p = &f.points.iter().find(|k| k.id == point)?.value;
                Some(mastik_core::kurbo::Vec2::new(p.x, p.y))
            }
            ProtoMark::Past { node, reaction } => {
                let n = doc.get(node)?;
                let r = n.reactions().iter().find(|r| r.id == reaction)?;
                match &r.value.trigger {
                    Trigger::ScrollPast { at, .. } => Some(mastik_core::kurbo::Vec2::new(*at, 0.0)),
                    _ => None,
                }
            }
        }
    }

    /// The selected layer's snap points as ghosts: each point's mark, its name,
    /// and the box the layer has there, in world space.
    pub(super) fn snap_ghosts(&self) -> Vec<(ProtoMark, String, mastik_core::kurbo::Rect)> {
        let Some(id) = self.marked_layer() else {
            return Vec::new();
        };
        let doc = &self.session.doc;
        let (Some(f), Some(b)) = (
            doc.get(id).and_then(|n| n.play().follow.clone()),
            self.world_bounds(id),
        ) else {
            return Vec::new();
        };
        f.points
            .iter()
            .filter_map(|k| {
                let mark = ProtoMark::Point {
                    node: id,
                    point: k.id,
                };
                Some((mark, k.value.name.clone(), b + self.proto_mark_value(mark)?))
            })
            .collect()
    }

    /// The selected layer's scroll triggers as lines, only the picked block's
    /// when one is: each one's mark, its frame's box in world space, its
    /// point, and whether the frame scrolls sideways.
    pub(super) fn past_lines(&self) -> Vec<(ProtoMark, mastik_core::kurbo::Rect, f64, bool)> {
        let Some(id) = self.marked_layer() else {
            return Vec::new();
        };
        let doc = &self.session.doc;
        let Some(n) = doc.get(id) else {
            return Vec::new();
        };
        let picked = self.picked_block(id);
        n.reactions()
            .iter()
            .filter(|r| picked.is_none_or(|b| b == r.id))
            .filter_map(|r| {
                let Trigger::ScrollPast { frame, .. } = &r.value.trigger else {
                    return None;
                };
                let frame = mastik_core::prototype::resolve_target(doc, id, *frame);
                let mark = ProtoMark::Past {
                    node: id,
                    reaction: r.id,
                };
                let at = self.proto_mark_value(mark)?.x;
                Some((mark, self.world_bounds(frame)?, at, sideways(doc, frame)))
            })
            .collect()
    }

    /// The selected scrolling frame's rest points as lines across it, in world
    /// space: each child's edge it rests on (by *Align*), or each whole page's
    /// edge through its content.
    pub(super) fn snap_edges(&self) -> Vec<[mastik_core::kurbo::Point; 2]> {
        use mastik_core::kurbo::Point;
        let Some(id) = self.marked_layer() else {
            return Vec::new();
        };
        let doc = &self.session.doc;
        let Some(n) = doc.get(id) else {
            return Vec::new();
        };
        let play = n.play();
        let Some(fr) = self.world_bounds(id) else {
            return Vec::new();
        };
        if play.snap == Snap::None {
            return Vec::new();
        }
        let kids: Vec<mastik_core::kurbo::Rect> = n
            .children()
            .iter()
            .filter(|c| {
                doc.get(**c)
                    .is_some_and(|c| c.visible() && c.play().pin != Pin::Fixed)
            })
            .filter_map(|c| self.world_bounds(*c))
            .collect();
        let mut out = Vec::new();
        for across in [true, false] {
            let on = match across {
                true => matches!(play.scroll, ScrollAxis::Horizontal | ScrollAxis::Both),
                false => matches!(play.scroll, ScrollAxis::Vertical | ScrollAxis::Both),
            };
            if !on {
                continue;
            }
            let line = |at: f64| match across {
                true => [Point::new(at, fr.y0), Point::new(at, fr.y1)],
                false => [Point::new(fr.x0, at), Point::new(fr.x1, at)],
            };
            match play.snap {
                Snap::None => {}
                Snap::Children => {
                    for k in &kids {
                        let (a, b) = match across {
                            true => (k.x0, k.x1),
                            false => (k.y0, k.y1),
                        };
                        out.push(line(match play.snap_align {
                            SnapAlign::Start => a,
                            SnapAlign::Centre => (a + b) / 2.0,
                            SnapAlign::End => b,
                        }));
                    }
                }
                Snap::Pages => {
                    let (start, size) = match across {
                        true => (fr.x0, fr.width()),
                        false => (fr.y0, fr.height()),
                    };
                    let end = kids
                        .iter()
                        .map(|k| if across { k.x1 } else { k.y1 })
                        .fold(start + size, f64::max);
                    let mut at = start + size;
                    while size > 0.0 && at < end && out.len() < 200 {
                        out.push(line(at));
                        at += size;
                    }
                }
            }
        }
        out
    }

    /// Prototype mode's marks for the selected layer: a scrolling frame's rest
    /// edges; each snap point as a dashed ghost of the layer's box with its name;
    /// each scroll trigger's point as a dashed line across its frame, a knob at
    /// its leading end and the point on a tag at the other. Notes what a press
    /// can take for the next frame.
    pub(super) fn draw_proto_marks(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let hover = canvas_pointer(ui);
        let dragged = match self.doc_now.drag {
            Drag::ProtoMark { mark, .. } => Some(mark),
            _ => None,
        };
        // Cut to the view: each dash is a shape of its own. Outlines, as the
        // marks stand for a place, not ink.
        let dashed = |pts: &[egui::Pos2], stroke| {
            let (on, off) = ui::Dash::Outline.on_off();
            for run in Self::polyline_in_view(pts, rect, on + off) {
                ui::dashed_poly(painter, &run, stroke, ui::Dash::Outline);
            }
        };
        for [a, b] in self.snap_edges() {
            let pts = [self.to_screen(a, rect, ppp), self.to_screen(b, rect, ppp)];
            dashed(&pts, egui::Stroke::new(1.0, color::SELECT_DIM));
        }
        let mut drawn = Vec::new();
        for (mark, name, r) in self.snap_ghosts() {
            let s = self.world_rect_to_screen(r, rect, ppp);
            let hot = dragged == Some(mark) || hover.is_some_and(|p| s.contains(p));
            let stroke = egui::Stroke::new(if hot { 2.0 } else { 1.0 }, color::SELECT);
            let corners = [
                s.left_top(),
                s.right_top(),
                s.right_bottom(),
                s.left_bottom(),
                s.left_top(),
            ];
            dashed(&corners, stroke);
            let at = s.left_top() - egui::vec2(0.0, 2.0);
            ui::canvas_pill(painter, at, egui::Align2::LEFT_BOTTOM, &name, color::BADGE);
            drawn.push((mark, s));
        }
        for (mark, fr, at, side) in self.past_lines() {
            use mastik_core::kurbo::Point;
            let (a, b) = match side {
                true => (Point::new(fr.x0 + at, fr.y0), Point::new(fr.x0 + at, fr.y1)),
                false => (Point::new(fr.x0, fr.y0 + at), Point::new(fr.x1, fr.y0 + at)),
            };
            let (a, b) = (self.to_screen(a, rect, ppp), self.to_screen(b, rect, ppp));
            let band = egui::Rect::from_two_pos(a, b).expand(PAST_REACH);
            let hot = dragged == Some(mark) || hover.is_some_and(|p| band.contains(p));
            let stroke = egui::Stroke::new(if hot { 2.0 } else { 1.0 }, color::SELECT);
            dashed(&[a, b], stroke);
            // Painted as a link dot is, at rest and taken.
            let r = if hot { KNOB_HOT_R } else { KNOB_R };
            crate::overlays::paint::paint_dot_handle(painter, a, r, hot);
            let (tag_at, align) = match side {
                true => (b + egui::vec2(0.0, 4.0), egui::Align2::CENTER_TOP),
                false => (b + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER),
            };
            let words = ui::number(0)(at, 0..=0);
            ui::canvas_pill(painter, tag_at, align, &words, color::BADGE);
            drawn.push((mark, band));
        }
        *self.proto.hits.marks_drawn.borrow_mut() = drawn;
    }

    /// The mark a press at `screen` takes, as the canvas drew them last frame,
    /// the topmost first.
    pub(crate) fn proto_mark_at(&self, screen: egui::Pos2) -> Option<ProtoMark> {
        if !self.prototype_mode() {
            return None;
        }
        let drawn = self.proto.hits.marks_drawn.borrow();
        let hit = drawn.iter().rev().find(|(_, r)| r.contains(screen));
        hit.map(|(m, _)| *m)
            .filter(|m| self.proto_mark_value(*m).is_some())
    }

    /// Where a mark dragged from `grab` to `world` goes from `from`, and the
    /// marks snapping draws. A ghost keeps to its layer's axis (Shift to the
    /// drag's, under *Both*) and snaps as a moved box does; a line moves along
    /// its frame's scroll from 0 and snaps to its frame's children's leading
    /// edges, Alt holding that off. Whole points, as both are stored.
    pub(crate) fn moved_proto_mark(
        &self,
        mark: ProtoMark,
        grab: mastik_core::kurbo::Point,
        from: mastik_core::kurbo::Vec2,
        world: mastik_core::kurbo::Point,
        shift: bool,
        alt: bool,
    ) -> (mastik_core::kurbo::Vec2, crate::snap::Marks) {
        use mastik_core::kurbo::Vec2;
        let raw = world - grab;
        let doc = &self.session.doc;
        let whole = |v: Vec2| Vec2::new(v.x.round(), v.y.round());
        match mark {
            ProtoMark::Point { node, .. } => {
                let axis = doc
                    .get(node)
                    .and_then(|n| n.play().follow.as_ref().map(|f| f.axis))
                    .unwrap_or_default();
                let axes = match axis {
                    ScrollAxis::Horizontal => (true, false),
                    ScrollAxis::Vertical => (false, true),
                    _ => crate::snap::move_axes(raw, shift),
                };
                let delta = crate::snap::constrain(raw, axes);
                let Some(b) = self.world_bounds(node) else {
                    return (whole(from + delta), crate::snap::Marks::default());
                };
                let snapped =
                    crate::snap::snap_rect(b + from + delta, axes, &self.snapping(&[node]));
                (
                    whole(from + delta + crate::snap::constrain(snapped.adjust, axes)),
                    snapped.marks,
                )
            }
            ProtoMark::Past { node, reaction } => {
                let frame = doc
                    .get(node)
                    .and_then(|n| n.reactions().iter().find(|r| r.id == reaction))
                    .and_then(|r| match &r.value.trigger {
                        Trigger::ScrollPast { frame, .. } => {
                            Some(mastik_core::prototype::resolve_target(doc, node, *frame))
                        }
                        _ => None,
                    });
                let Some((frame, fr)) = frame.and_then(|f| Some((f, self.world_bounds(f)?))) else {
                    return (from, crate::snap::Marks::default());
                };
                let side = sideways(doc, frame);
                let along = |p: mastik_core::kurbo::Point| if side { p.x } else { p.y };
                let start = if side { fr.x0 } else { fr.y0 };
                let mut at = from.x + if side { raw.x } else { raw.y };
                // To a child's leading edge, so *past the hero* is one drag.
                if !alt {
                    let reach = self.snapping(&[]).tolerance();
                    let edges = doc
                        .get(frame)
                        .map(|n| n.children().to_vec())
                        .unwrap_or_default();
                    let near = edges
                        .iter()
                        .filter_map(|c| self.world_bounds(*c))
                        .map(|b| along(b.origin()) - start)
                        .filter(|e| (e - at).abs() <= reach)
                        .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
                    if let Some(e) = near {
                        at = e;
                    }
                }
                (
                    Vec2::new(at.round().max(0.0), 0.0),
                    crate::snap::Marks::default(),
                )
            }
        }
    }

    /// A mark's drop: a snap point's new offset (*Move snap point*) or a scroll
    /// trigger's new point (*Change trigger*), one step.
    pub(crate) fn drop_proto_mark(&mut self, mark: ProtoMark, now: mastik_core::kurbo::Vec2) {
        let doc = &self.session.doc;
        match mark {
            ProtoMark::Point { node, point } => {
                let Some(mut play) = doc.get(node).map(|n| n.play().clone()) else {
                    return;
                };
                let Some(p) = play
                    .follow
                    .as_mut()
                    .and_then(|f| f.points.iter_mut().find(|k| k.id == point))
                else {
                    return;
                };
                if (p.value.x, p.value.y) == (now.x, now.y) {
                    return;
                }
                (p.value.x, p.value.y) = (now.x, now.y);
                self.session
                    .name_step("Move snap point", icon::CROSSHAIR_SIMPLE);
                self.commit_edit(Transaction(vec![Operation::SetPlay { id: node, play }]));
            }
            ProtoMark::Past { node, reaction } => {
                let Some(n) = doc.get(node) else { return };
                let mut list = n.reactions().to_vec();
                let Some(r) = list.iter_mut().find(|r| r.id == reaction) else {
                    return;
                };
                let Trigger::ScrollPast { at, .. } = &mut r.value.trigger else {
                    return;
                };
                if *at == now.x {
                    return;
                }
                *at = now.x;
                self.write_reactions(node, list, "Change trigger", icon::INTERACTION);
            }
        }
    }
}

/// A manual overlay being placed on the canvas: the action placing it, the frame
/// it opens, and its offset from the opening layer's top-left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placing {
    pub at: ActionAt,
    pub frame: NodeId,
    pub offset: mastik_core::kurbo::Vec2,
}
