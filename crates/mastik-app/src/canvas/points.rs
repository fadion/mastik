//! The node tool: the edited path and its subpaths, the press and drag that grab
//! anchors, handles, segments and the point box, the point selection, and the
//! verbs and transactions that edit points, down to where a pen gesture ends.

use super::*;

impl MastikApp {
    /// The path the node tool is editing: the selection, when it is a single
    /// `Path` and the tool is armed. Derived from the selection, not a second field.
    pub(crate) fn edited_path(&self) -> Option<NodeId> {
        if self.tool != Tool::Node {
            return None;
        }
        let [id] = *self.session.selection.ids() else {
            return None;
        };
        // The funnel every reader passes through: several doors arm the tool
        // without a lock check.
        if mastik_core::query::is_effectively_locked(&self.session.doc, id) {
            return None;
        }
        matches!(
            self.session.doc.get(id).map(|n| n.kind()),
            Some(NodeKind::Path { .. })
        )
        .then_some(id)
    }

    /// The edited path's subpaths in **world** space from the committed document —
    /// the fixed origin an edit is computed from, since the preview compounds.
    pub(crate) fn edited_subpaths(&self, id: NodeId) -> Option<(Affine, Vec<PenSubpath>)> {
        edit::path_subpaths(&self.session.doc, &self.session.resolved, id)
    }

    /// The same, read **through the preview** — where the points are right now.
    /// For anything that shows a point and for an incremental edit like a scrub
    /// ([`Self::nudge_points_tx`]).
    pub(crate) fn preview_subpaths(&self, id: NodeId) -> Option<(Affine, Vec<PenSubpath>)> {
        let NodeKind::Path {
            path, corner_radii, ..
        } = self.session.display_node(id)?.kind()
        else {
            return None;
        };
        let world = self.session.preview_world_transform(id)?;
        let mut subpaths = edit::pen_anchors(path, corner_radii);
        edit::map_subpaths(&mut subpaths, world);
        Some((world, subpaths))
    }

    /// Write a point edit of `id` made from [`Self::edited_subpaths`], kept
    /// symmetric on a mirrored path (`MastikApp::rewrite_points`).
    pub(crate) fn rewrite_edit(
        &self,
        id: NodeId,
        world: Affine,
        subpaths: Vec<PenSubpath>,
    ) -> Transaction {
        let base = self.edited_subpaths(id).map(|(_, b)| b).unwrap_or_default();
        self.rewrite_points(id, world, &base, subpaths)
    }

    /// [`Self::rewrite_edit`] for an edit made from [`Self::preview_subpaths`]: a
    /// scrub's increment, whose base is last frame's preview.
    fn rewrite_scrub(&self, id: NodeId, world: Affine, subpaths: Vec<PenSubpath>) -> Transaction {
        let base = self
            .preview_subpaths(id)
            .map(|(_, b)| b)
            .unwrap_or_default();
        self.rewrite_points(id, world, &base, subpaths)
    }

    pub(super) fn node_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let (pressed, released, shift, alt, ctrl) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.modifiers.shift,
                i.modifiers.alt,
                i.modifiers.ctrl || i.modifiers.command,
            )
        });
        // With the edit's pen armed, Ctrl held is point editing instead, as the
        // standalone pen's Ctrl moves its run's points; Ctrl's own meanings here
        // (pull handles, bend) are then not on.
        let pen_points = self.pen_bias && ctrl;
        let ctrl = ctrl && !self.pen_bias;
        if pressed
            && resp.contains_pointer()
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            self.node_press(self.to_world(p, rect, ppp), shift, alt, ctrl, !pen_points);
        }
        let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos()) else {
            return;
        };
        let world = self.to_world(p, rect, ppp);
        // A double-click on a segment inserts an anchor, cancelling the drag the
        // second press armed.
        if crate::ui::double_clicked(ui, resp)
            && let Drag::Segment { id, at, t, .. } = self.doc_now.drag
        {
            self.doc_now.drag = Drag::None;
            self.insert_point(id, at, t);
            return;
        }
        match self.doc_now.drag {
            Drag::Points { id, grab, anchor } => {
                let base = self.anchor_position(id, anchor);
                let (delta, _) = self.snapped_point(id, base, Some(anchor), world - grab, shift);
                let tx = self.points_tx(id, delta);
                self.session.set_preview(&tx);
                if released {
                    self.doc_now.drag = Drag::None;
                    // Empty when the pointer never moved: a click leaves no undo step.
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::Handle {
                id,
                at,
                side,
                press,
            } => {
                // A press that never travelled is a click on the dot: no edit.
                if !self.gesture_travelled(world - press) {
                    if released {
                        self.doc_now.drag = Drag::None;
                        self.session.clear_gesture_preview();
                    }
                    return;
                }
                let from = self
                    .edited_subpaths(id)
                    .and_then(|(_, s)| Some(s.get(at.0)?.anchors.get(at.1)?.handle(side)))
                    .unwrap_or(press);
                let tx = self.handle_tx(id, at, side, from + (world - press), alt, shift);
                self.session.set_preview(&tx);
                if released {
                    self.doc_now.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            // Plain moves; Ctrl (read live) shapes the curvature.
            Drag::Segment { id, at, t, grab } => {
                let raw = world - grab;
                // A bend moves control points and does not snap.
                let delta = match ctrl {
                    true => raw,
                    false => {
                        let base = self.segment_position(id, at, t);
                        self.snapped_point(id, base, None, raw, shift).0
                    }
                };
                let tx = self.segment_tx(id, at, t, delta, ctrl);
                self.session.set_preview(&tx);
                if released {
                    self.doc_now.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::PointBox {
                id,
                handle,
                box_,
                grab,
            } => {
                // A press that never travelled scales nothing.
                if !self.gesture_travelled(world - grab) {
                    if released {
                        self.doc_now.drag = Drag::None;
                        self.session.clear_gesture_preview();
                    }
                    return;
                }
                let (at, _) = self.snapped_point_box(id, handle, grab, world);
                let tx = self.point_box_tx(id, handle, box_, at, shift, alt);
                self.session.set_preview(&tx);
                if released {
                    self.doc_now.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::PointRotate { id, pivot, start } => {
                let tx = self.point_rotate_tx(id, pivot, start, world, shift);
                self.session.set_preview(&tx);
                if released {
                    self.doc_now.drag = Drag::None;
                    self.session.name_step("Edit path", icon::BEZIER_CURVE);
                    self.session.commit(tx);
                }
            }
            Drag::Marquee { origin, mode, .. } => {
                self.extend_lasso(world);
                self.marquee_points(origin, world, mode);
                if released {
                    self.doc_now.drag = Drag::None;
                }
            }
            _ => {}
        }
    }

    /// What the node tool would grab at `world`.
    ///
    /// Handles outrank anchors, but only a drawn one counts, matching
    /// `draw_points`: a subject anchor's ([`Self::subject_points`]) non-zero
    /// handle. A corner's zero-length handles would otherwise turn a second click
    /// into a curve; `Ctrl`+drag does that.
    pub(super) fn node_grab(&self, world: Point) -> Option<NodeGrab> {
        let id = self.edited_path()?;
        let (_, subpaths) = self.edited_subpaths(id)?;
        let slop = f64::from(PEN_PICK_PX) / self.points_per_world();
        let anchors = || {
            subpaths.iter().enumerate().flat_map(|(s, sub)| {
                sub.anchors
                    .iter()
                    .enumerate()
                    .map(move |(a, an)| ((s, a), an))
            })
        };
        let nearest = |a: &(NodeGrab, Point), b: &(NodeGrab, Point)| {
            (a.1 - world).hypot().total_cmp(&(b.1 - world).hypot())
        };
        // A selected segment's ends draw their handles, so they offer them too.
        let subject = self.subject_points(id);
        let handle = anchors()
            .filter(|(at, _)| subject.contains(at))
            .flat_map(|(at, an)| {
                Side::BOTH.map(|side| (NodeGrab::Handle(at, side), an.handle(side), an.at))
            })
            .filter(|(_, p, at)| (*p - *at).hypot() > HANDLE_DRAWN)
            .map(|(grab, p, _)| (grab, p))
            .filter(|(_, p)| (*p - world).hypot() <= slop)
            .min_by(nearest);
        if let Some((grab, _)) = handle {
            return Some(grab);
        }
        let anchor = anchors()
            .map(|(at, an)| (NodeGrab::Anchor(at), an.at))
            .filter(|(_, p)| (*p - world).hypot() <= slop)
            .min_by(nearest);
        if let Some((grab, _)) = anchor {
            return Some(grab);
        }
        let zoom = self.points_per_world();
        if let Some(box_) = self.point_box(id) {
            let corner = Handle::CORNERS
                .into_iter()
                .map(|h| (NodeGrab::Box(h), box_handle_at(box_, h)))
                .filter(|(_, p)| (*p - world).hypot() <= f64::from(HANDLE_PICK_PX) / zoom)
                .min_by(nearest);
            if let Some((grab, _)) = corner {
                return Some(grab);
            }
            // Sides are invisible bands, after the corners (a corner lies in two).
            let side = Handle::EDGES
                .into_iter()
                .map(|h| (NodeGrab::Box(h), box_edge_distance(box_, h, world)))
                .filter(|(_, d)| *d <= f64::from(EDGE_PICK_PX) / zoom)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((grab, _)) = side {
                return Some(grab);
            }
            // `Handles::rotate_zone`'s rule in world space.
            let ring = (
                f64::from(HANDLE_PICK_PX) / zoom,
                f64::from(ROTATE_RING_PX) / zoom,
            );
            if !box_.contains(world)
                && Handle::CORNERS.into_iter().any(|h| {
                    let d = (box_handle_at(box_, h) - world).hypot();
                    d > ring.0 && d <= ring.0 + ring.1
                })
            {
                return Some(NodeGrab::BoxRotate);
            }
        }
        // Finally the ink, numbered by core's own walk (`geometry::nearest_segment`).
        // Rejected first against the control hull, which contains the ink, so the
        // per-frame `BezPath` build is skipped off the path. Not a revision-keyed
        // cache: a preview changes without moving `EditorSession::revision`.
        let hull = subpaths
            .iter()
            .flat_map(|s| s.anchors.iter())
            .flat_map(|a| [a.at, a.leaving(), a.arriving()])
            .fold(None::<KRect>, |acc, p| {
                Some(match acc {
                    Some(r) => r.union_pt(p),
                    None => KRect::from_points(p, p),
                })
            })?;
        if !hull.inflate(slop, slop).contains(world) {
            return None;
        }
        self.segment_walks.set(self.segment_walks.get() + 1);
        let hit = geometry::nearest_segment(&edit::pen_path(&subpaths), world)?;
        (hit.distance <= slop).then_some(NodeGrab::Segment((hit.subpath, hit.anchor), hit.t))
    }

    /// The box over the selected points, in world space — the frame a scale
    /// gesture is measured in. Two points at least, read from the preview so it
    /// tracks the drag; a single selected segment gets none (it has its own
    /// move and bend).
    pub(super) fn point_box(&self, id: NodeId) -> Option<KRect> {
        if self.points.segment_count(id) == 1 {
            return None;
        }
        let points: Vec<PointRef> = self.subject_points(id);
        if points.len() < 2 {
            return None;
        }
        let (_, subpaths) = self.preview_subpaths(id)?;
        edit::points_box(&subpaths, &points)
    }

    /// `pen` lets an armed pen claim the press first ([`PenVerb`]).
    fn node_press(&mut self, world: Point, shift: bool, alt: bool, ctrl: bool, pen: bool) {
        let id = match self.edited_path() {
            Some(id) => id,
            None => {
                // Nothing under edit yet: this press picks a path (the leaf) only.
                match self.pick_leaf(world).filter(|id| self.is_path(*id)) {
                    Some(id) => self.session.selection.set_one(id),
                    None => self.session.selection.clear(),
                }
                self.points.clear();
                return;
            }
        };
        // The pen's verbs first, when armed; [`PenVerb`] declines targets it does not claim.
        if let Some(verb) = self.pen_verb(world).filter(|_| pen) {
            self.pen_verb_press(id, world, shift, verb);
            return;
        }
        match self.node_grab(world) {
            Some(NodeGrab::Handle(at, side)) => {
                self.doc_now.drag = Drag::Handle {
                    id,
                    at,
                    side,
                    press: world,
                };
            }
            // `Ctrl`+drag pulls handles out of the anchor, mirrored unless `Alt`.
            Some(NodeGrab::Anchor(at)) if ctrl => {
                self.points.set_one(id, at);
                self.doc_now.drag = Drag::Handle {
                    id,
                    at,
                    side: Side::Out,
                    press: world,
                };
            }
            // No `Alt`+click removal: a destructive click is one slipped modifier away.
            Some(NodeGrab::Anchor(at)) if shift => self.points.toggle(id, at),
            Some(NodeGrab::Anchor(at)) => {
                // An already-selected anchor keeps the set: a multi-point drag can
                // start from any member.
                if !self.points.contains(id, at) {
                    self.points.set_one(id, at);
                }
                self.doc_now.drag = Drag::Points {
                    id,
                    grab: world,
                    anchor: at,
                };
            }
            // Captured at press: a per-frame read would be the box being moved.
            Some(NodeGrab::Box(handle)) => {
                if let Some(box_) = self.point_box(id) {
                    self.doc_now.drag = Drag::PointBox {
                        id,
                        handle,
                        box_,
                        grab: world,
                    };
                }
            }
            Some(NodeGrab::BoxRotate) => {
                if let Some(box_) = self.point_box(id) {
                    let pivot = box_.center();
                    let v = world - pivot;
                    self.doc_now.drag = Drag::PointRotate {
                        id,
                        pivot,
                        start: v.y.atan2(v.x),
                    };
                }
            }
            // Shift extends the segment selection without arming a drag.
            Some(NodeGrab::Segment(at, _)) if shift => self.points.toggle_segment(id, at),
            Some(NodeGrab::Segment(at, t)) => {
                if !self.points.contains_segment(id, at) {
                    self.points.set_segment(id, at);
                }
                self.doc_now.drag = Drag::Segment {
                    id,
                    at,
                    t,
                    grab: world,
                };
            }
            // Nothing grabbed: another path under the pointer becomes the subject.
            None if self
                .pick_leaf(world)
                .is_some_and(|p| p != id && self.is_path(p)) =>
            {
                if let Some(other) = self.pick_leaf(world) {
                    self.session.selection.set_one(other);
                }
                self.points.clear();
            }
            // Otherwise a marquee over points (`node_input` interprets it).
            None => {
                self.doc_now.drag = Drag::Marquee {
                    origin: world,
                    mode: MarqueeMode::from_modifiers(shift, alt),
                    base: Box::new(self.session.selection.clone()),
                    points: Some(Box::new(self.points.clone())),
                    lasso: self.switches.lasso.then(|| vec![world]),
                };
            }
        }
    }

    /// Select the anchors inside the marquee's box or loop, live, by `mode` as the
    /// layer marquee does, applied afresh each frame to the points held at the
    /// press. Anchors only: a handle belongs to its point.
    fn marquee_points(&mut self, origin: Point, end: Point, mode: MarqueeMode) {
        let Some(id) = self.edited_path() else { return };
        let Some((_, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let Drag::Marquee {
            points: Some(base),
            lasso,
            ..
        } = &self.doc_now.drag
        else {
            return;
        };
        let mut next = (**base).clone();
        let area = KRect::new(
            origin.x.min(end.x),
            origin.y.min(end.y),
            origin.x.max(end.x),
            origin.y.max(end.y),
        );
        let inside = |p: Point| match lasso {
            Some(trail) => mastik_core::query::inside_loop(trail, p),
            None => area.contains(p),
        };
        if mode == MarqueeMode::Replace {
            next.clear();
        }
        for (s, sub) in subpaths.iter().enumerate() {
            for (a, an) in sub.anchors.iter().enumerate() {
                let on = next.contains(id, (s, a));
                let flip = match mode {
                    MarqueeMode::Replace => !on,
                    MarqueeMode::Toggle => true,
                    MarqueeMode::Subtract => on,
                };
                if inside(an.at) && flip {
                    next.toggle(id, (s, a));
                }
            }
        }
        self.points = next;
    }

    /// Whether `id` is a `Path` — the node tool's only subject.
    pub(super) fn is_path(&self, id: NodeId) -> bool {
        matches!(
            self.session.doc.get(id).map(|n| n.kind()),
            Some(NodeKind::Path { .. })
        )
    }

    /// The anchors the node tool is acting on: the selected set, or for a selected
    /// segment the two anchors it runs between. Delete alone reads the segment
    /// itself: removing a segment leaves a gap, removing its points heals.
    pub(crate) fn subject_points(&self, id: NodeId) -> Vec<PointRef> {
        let segments: Vec<PointRef> = self.points.segments(id).collect();
        if segments.is_empty() {
            return self.points.on(id).collect();
        }
        let Some((_, subpaths)) = self.edited_subpaths(id) else {
            return Vec::new();
        };
        // Two selected segments that meet share an anchor, which must not move twice.
        let mut ends: Vec<PointRef> = segments
            .iter()
            .filter_map(|at| edit::segment_ends(&subpaths, *at))
            .flat_map(|(a, b)| [a, b])
            .collect();
        ends.sort_unstable();
        ends.dedup();
        ends
    }

    /// The selected anchors of `id`, in world space — what the inspector's X/Y
    /// reads and what align counts.
    pub(crate) fn selected_point_positions(&self, id: NodeId) -> Vec<Point> {
        let Some((_, subpaths)) = self.preview_subpaths(id) else {
            return Vec::new();
        };
        self.subject_points(id)
            .into_iter()
            .filter_map(|(s, a)| Some(subpaths.get(s)?.anchors.get(a)?.at))
            .collect()
    }

    /// The one selected anchor and its control point on `side`, in world space —
    /// what the inspector's handle fields read, from the preview. Exactly one
    /// anchor, or nothing (the fields dim).
    pub(crate) fn selected_handle(&self, id: NodeId, side: Side) -> Option<(PointRef, Point)> {
        let [at] = *self.subject_points(id) else {
            return None;
        };
        let (_, subpaths) = self.preview_subpaths(id)?;
        let an = subpaths.get(at.0)?.anchors.get(at.1)?;
        Some((at, an.handle(side)))
    }

    /// Move one control point by `delta` from where the **preview** has it — the
    /// handle counterpart of `nudge_points_tx`. The mirror is preserved per
    /// [`PenAnchor::is_smooth`], since a field has no `Alt`; no retract or tangent snap.
    pub(crate) fn nudge_handle_tx(
        &self,
        id: NodeId,
        at: PointRef,
        side: Side,
        delta: Vec2,
    ) -> Transaction {
        let Some((world, mut subpaths)) = self.preview_subpaths(id) else {
            return Transaction::default();
        };
        let Some(an) = subpaths.get(at.0).and_then(|s| s.anchors.get(at.1)) else {
            return Transaction::default();
        };
        let (to, break_pair) = (an.handle(side) + delta, !an.is_smooth());
        if let Some(an) = subpaths.get_mut(at.0).and_then(|s| s.anchors.get_mut(at.1)) {
            an.pull_side(side, to, break_pair);
        }
        self.rewrite_scrub(id, world, subpaths)
    }

    /// Align the selected points: the align row's verb, redirected from layers to
    /// points while the node tool is up. One commit.
    pub(crate) fn align_points(&mut self, axis: build::Axis, edge: build::Edge) {
        self.name_step_as(crate::menu::Item::Align(axis, edge));
        self.edit_points(Some("Aligned"), None, |subpaths, points| {
            edit::align_points(subpaths, points, axis, edge)
        });
    }

    /// Distribute the selected points along `axis`, as [`Self::align_points`] aligns them.
    pub(crate) fn distribute_points(&mut self, axis: build::Axis) {
        self.name_step_as(crate::menu::Item::Distribute(axis));
        self.edit_points(Some("Distributed"), None, |subpaths, points| {
            edit::distribute_points(subpaths, points, axis)
        });
    }

    /// *Make corner* / *Make smooth* over the point selection
    /// (`docs/context-menus.md` §6.5), as one commit; the rule is
    /// `edit::set_smoothness`.
    pub(crate) fn set_point_smoothness(&mut self, smooth: bool) {
        let verb = if smooth { "Smoothed" } else { "Cornered" };
        self.name_step_as(crate::menu::Item::SetSmooth(smooth));
        self.edit_points(Some(verb), None, |subpaths, points| {
            edit::set_smoothness(subpaths, points, smooth)
        });
    }

    /// Step the point selection one anchor along the path — `Tab` and
    /// `Shift`+`Tab` (`app::dispatch`): one flat wrapping order over the whole
    /// path, from the subject's last point. Silent; reveals where it lands.
    pub(crate) fn step_point(&mut self, forward: bool) {
        let Some(id) = self.edited_path() else { return };
        let Some((_, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let order: Vec<PointRef> = subpaths
            .iter()
            .enumerate()
            .flat_map(|(s, sub)| (0..sub.anchors.len()).map(move |a| (s, a)))
            .collect();
        if order.is_empty() {
            return;
        }
        let from = self
            .subject_points(id)
            .last()
            .and_then(|at| order.iter().position(|o| o == at));
        let next = match (from, forward) {
            (Some(i), true) => (i + 1) % order.len(),
            (Some(i), false) => (i + order.len() - 1) % order.len(),
            (None, true) => 0,
            (None, false) => order.len() - 1,
        };
        self.points.set_one(id, order[next]);
        self.reveal_selection();
    }

    /// Arrow-key nudge of the selected points (`app::dispatch`). Silent, so a held
    /// key writes no status line per repeat; the camera stays put, as a layer
    /// nudge's does.
    pub(crate) fn nudge_points(&mut self, delta: Vec2) {
        self.edit_points(None, Some("nudge-points"), |subpaths, points| {
            edit::move_points(subpaths, points, delta)
        });
    }

    /// Run `edit` over the edited path's world-space subpaths and commit the
    /// result, saying `done` if anything changed.
    ///
    /// `run` names the verb when consecutive calls should undo as one step (an
    /// arrow-key nudge; `EditorSession::commit_run`).
    fn edit_points(
        &mut self,
        done: Option<&str>,
        run: Option<&'static str>,
        edit: impl FnOnce(&mut [PenSubpath], &[PointRef]),
    ) {
        let Some(id) = self.edited_path() else { return };
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let points: Vec<PointRef> = self.subject_points(id);
        edit(&mut subpaths, &points);
        let tx = self.rewrite_edit(id, world, subpaths);
        if tx.0.is_empty() {
            return;
        }
        let applied = match run {
            Some(verb) => self.session.commit_run(tx, verb),
            None => self.session.commit(tx),
        };
        if applied && let Some(done) = done {
            self.session.info(done);
        }
    }

    /// The transaction one numeric-spacing edit produces for the point subject;
    /// absolute, so it reads the committed subpaths.
    pub(crate) fn point_spacing_tx(&self, axis: build::Axis, gap: f64) -> Transaction {
        let Some(id) = self.edited_path() else {
            return Transaction::default();
        };
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<_> = self.subject_points(id);
        edit::space_points(&mut subpaths, &points, axis, gap);
        self.rewrite_edit(id, world, subpaths)
    }

    /// The gaps the spacing field shows, from [`Self::preview_subpaths`], or a
    /// field's own drag could not move it.
    pub(crate) fn point_spacings(&self, axis: build::Axis) -> Vec<f64> {
        let Some(id) = self.edited_path() else {
            return Vec::new();
        };
        let Some((_, subpaths)) = self.preview_subpaths(id) else {
            return Vec::new();
        };
        edit::point_spacings(&subpaths, &self.subject_points(id), axis)
    }

    /// Move every selected point of `id` by a drag's total `delta`, from the
    /// committed path. Empty when nothing changed, which keeps a click off the
    /// undo stack.
    pub(crate) fn points_tx(&self, id: NodeId, delta: Vec2) -> Transaction {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<_> = self.subject_points(id);
        edit::move_points(&mut subpaths, &points, delta);
        self.rewrite_edit(id, world, subpaths)
    }

    /// The corner radius the radius field should show for `id`, and whether any
    /// anchor it would write to is a corner at all (`None` dims the field). The
    /// largest, so adding a corner never makes the field jump down.
    pub(crate) fn corner_radius_of(&self, id: NodeId, points: Option<&[PointRef]>) -> Option<f64> {
        let (_, subpaths) = self.preview_subpaths(id)?;
        let mut any = false;
        let mut most: f64 = 0.0;
        for (s, sub) in subpaths.iter().enumerate() {
            for (a, an) in sub.anchors.iter().enumerate() {
                if points.is_some_and(|p| !p.contains(&(s, a))) || !an.is_corner() {
                    continue;
                }
                any = true;
                most = most.max(an.radius);
            }
        }
        any.then_some(most)
    }

    /// Set the corner radius on `id` — the selected points, or every corner when
    /// `points` is `None`. Corner anchors only: one with live handles has no
    /// corner to cut. Measured from the preview, because a field scrubs against it.
    pub(crate) fn corner_radius_tx(
        &self,
        id: NodeId,
        points: Option<&[PointRef]>,
        radius: f64,
    ) -> Transaction {
        let Some((world, mut subpaths)) = self.preview_subpaths(id) else {
            return Transaction::default();
        };
        for (s, sub) in subpaths.iter_mut().enumerate() {
            for (a, an) in sub.anchors.iter_mut().enumerate() {
                if points.is_some_and(|p| !p.contains(&(s, a))) || !an.is_corner() {
                    continue;
                }
                an.radius = radius.max(0.0);
            }
        }
        self.rewrite_scrub(id, world, subpaths)
    }

    /// Move the selected points by `delta` from where the preview has them. The
    /// counterpart to `points_tx`: a drag hands over its total since the press
    /// (applied to the committed path), a scrubbed field one frame's increment
    /// (applied to the preview, or it never accumulates).
    pub(crate) fn nudge_points_tx(&self, id: NodeId, delta: Vec2) -> Transaction {
        let Some((world, mut subpaths)) = self.preview_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<_> = self.subject_points(id);
        edit::move_points(&mut subpaths, &points, delta);
        self.rewrite_scrub(id, world, subpaths)
    }

    /// The delta a node-tool drag should apply, and the marks explaining it. The
    /// aimed point `base` snaps, not the box round the set; Shift constrains as in
    /// [`Self::snapped_move`]. The path's box is left out of the targets since it
    /// moves with the points, but its anchors and segments that stay put are in
    /// ([`Self::point_snapping`]). When `grabbed` is the anchor at `base`, its
    /// neighbours that stay put are what tangent and perpendicular snaps are drawn
    /// from.
    pub(super) fn snapped_point(
        &self,
        id: NodeId,
        base: Option<Point>,
        grabbed: Option<PointRef>,
        raw: Vec2,
        shift: bool,
    ) -> (Vec2, snap::Marks) {
        if !self.gesture_travelled(raw) {
            return (raw, snap::Marks::default());
        }
        let axes = snap::move_axes(raw, shift);
        let delta = snap::constrain(raw, axes);
        let Some(base) = base else {
            return (delta, snap::Marks::default());
        };
        let want = base + delta;
        // A mirrored path's images move too.
        let moving = self.with_mirrored_points(id, &self.subject_points(id));
        let mut s = self.point_snapping(&[id], Some((id, &moving)), want);
        if self.switches.snap_shapes
            && let Some(at) = grabbed
            && let Some((_, subpaths)) = self.edited_subpaths(id)
        {
            s.outlines.from = joined_anchors(&subpaths, at, &moving);
        }
        let result = snap::snap_point(want, axes, &s);
        (delta + (result.at - want), result.into())
    }

    /// Whether a gesture has travelled far enough to be one — the gate on every
    /// snap in the node tool, since a snap on an unmoved click would edit the
    /// document and `rewrite_path` cannot catch it. The threshold is [`MIN_CREATE_PX`].
    pub(super) fn gesture_travelled(&self, raw: Vec2) -> bool {
        raw.hypot() * self.points_per_world() >= MIN_CREATE_PX
    }

    /// Where the anchor `at` of `id` sits in the **committed** document — the
    /// origin a canvas drag's total delta is measured from.
    pub(super) fn anchor_position(&self, id: NodeId, at: PointRef) -> Option<Point> {
        let (_, subpaths) = self.edited_subpaths(id)?;
        Some(subpaths.get(at.0)?.anchors.get(at.1)?.at)
    }

    /// The pointer a point-box scale should use, and the lines explaining it. Only
    /// the handle's own axes ([`Self::resize_axes`]) snap — a side band must not
    /// draw a guide for the axis it cannot move — behind [`Self::snapped_point`]'s
    /// travel guard.
    pub(super) fn snapped_point_box(
        &self,
        id: NodeId,
        handle: Handle,
        grab: Point,
        world: Point,
    ) -> (Point, Vec<snap::Guide>) {
        if !self.gesture_travelled(world - grab) {
            return (world, Vec::new());
        }
        let axes = self.resize_axes(Target::Layer(id), handle);
        let snapped = snap::snap_point(world, axes, &self.snapping(&[id]));
        (snapped.at, snapped.guides)
    }

    /// The point on a segment the press grabbed, committed-side.
    pub(super) fn segment_position(&self, id: NodeId, at: PointRef, t: f64) -> Option<Point> {
        let (_, subpaths) = self.edited_subpaths(id)?;
        edit::segment_point(&subpaths, at, t)
    }

    /// Move or bend the segment leaving `at`; `delta` is the total travel since
    /// the press. One function because `Ctrl` switches verbs mid-drag.
    fn segment_tx(&self, id: NodeId, at: PointRef, t: f64, delta: Vec2, bend: bool) -> Transaction {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        if bend {
            edit::bend_segment(&mut subpaths, at, t, delta);
        } else {
            edit::move_points(&mut subpaths, &self.subject_points(id), delta);
        }
        self.rewrite_edit(id, world, subpaths)
    }

    /// Scale the selected points about the box the press captured: Shift holds the
    /// ratio, Alt the centre; always geometry scaling.
    fn point_box_tx(
        &self,
        id: NodeId,
        handle: Handle,
        box_: KRect,
        world: Point,
        shift: bool,
        alt: bool,
    ) -> Transaction {
        let Some((wt, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let points: Vec<PointRef> = self.subject_points(id);
        edit::resize_points(
            &mut subpaths,
            &points,
            box_,
            handle,
            world,
            edit::Resize::geometry(shift, alt),
        );
        self.rewrite_edit(id, wt, subpaths)
    }

    /// Turn the selected points about the box's centre. Shift snaps to
    /// `ROTATE_SNAP` steps; otherwise unsnapped.
    fn point_rotate_tx(
        &self,
        id: NodeId,
        pivot: Point,
        start: f64,
        world: Point,
        shift: bool,
    ) -> Transaction {
        let Some((wt, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let v = world - pivot;
        let mut angle = v.y.atan2(v.x) - start;
        if shift {
            angle = (angle / ROTATE_SNAP).round() * ROTATE_SNAP;
        }
        edit::rotate_points(&mut subpaths, &self.subject_points(id), pivot, angle);
        self.rewrite_edit(id, wt, subpaths)
    }

    /// Insert an anchor into the segment leaving `at`, at parameter `t`, and select
    /// it — the insert renumbers the subpath, so the old set would be stale.
    pub(super) fn insert_point(&mut self, id: NodeId, at: PointRef, t: f64) {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        // A mirrored path takes the point's images too (`mirrored_inserts`); the
        // one asked for is found again by where it landed.
        let inserts = self.mirrored_inserts(id, at, t);
        let wanted = edit::segment_point(&subpaths, at, t);
        let many = inserts.len() > 1;
        let mut new = None;
        for (seg, u) in inserts {
            new = edit::insert_point(&mut subpaths, seg, u).or(new);
        }
        let Some(mut new) = new else {
            return;
        };
        if let Some(p) = wanted.filter(|_| many) {
            let refs = subpaths.iter().enumerate().flat_map(|(s, sub)| {
                sub.anchors
                    .iter()
                    .enumerate()
                    .map(move |(i, a)| ((s, i), a.at))
            });
            if let Some((r, _)) =
                refs.min_by(|x, y| (x.1 - p).hypot().total_cmp(&(y.1 - p).hypot()))
            {
                new = r;
            }
        }
        let tx = self.rewrite_edit(id, world, subpaths);
        if !self.session.has_step_name() {
            self.session.name_step("Add point", icon::PLUS);
        }
        if self.session.commit(tx) {
            self.points.set_one(id, new);
            self.session.info("Point added");
        }
    }

    /// The segment under `world` and the parameter along it, or `None` when the
    /// pointer is on a point, the box over them, or nothing of this path. The one
    /// query behind *Add point here* (`context-menus.md` §6.5), wrapping
    /// [`Self::node_grab`] so the row means what a click there would do.
    pub(crate) fn segment_at(&self, world: Point) -> Option<(PointRef, f64)> {
        match self.node_grab(world)? {
            NodeGrab::Segment(at, t) => Some((at, t)),
            _ => None,
        }
    }

    /// Insert an anchor at `world` on the edited path, for the menu row that has a
    /// position where the keyboard has none.
    pub(crate) fn add_point_at(&mut self, world: Point) {
        let Some(id) = self.edited_path() else { return };
        let Some((at, t)) = self.segment_at(world) else {
            return;
        };
        self.insert_point(id, at, t);
    }

    /// The path and the two open ends *Join* would fuse — the row's gate and the
    /// verb's own subject, asked once (`edit::joinable_ends`).
    pub(crate) fn join_subject(&self) -> Option<(NodeId, PointRef, PointRef)> {
        let id = self.edited_path()?;
        let (_, subpaths) = self.edited_subpaths(id)?;
        let points: Vec<PointRef> = self.points.on(id).collect();
        let (a, b) = edit::joinable_ends(&subpaths, &points)?;
        Some((id, a, b))
    }

    /// The path and the selected anchors *Split at point* cuts at
    /// (`edit::splittable`), or the sentence its row and button dim with
    /// (`edit::split_refusal`).
    pub(crate) fn split_subject(&self) -> Result<(NodeId, Vec<PointRef>), &'static str> {
        const NO_POINT: &str = "Select a point to split at";
        let id = self.edited_path().ok_or(NO_POINT)?;
        let (_, subpaths) = self.edited_subpaths(id).ok_or(NO_POINT)?;
        let points: Vec<PointRef> = self.points.on(id).collect();
        if points.is_empty() {
            return Err(NO_POINT);
        }
        let points = self.with_mirrored_points(id, &points);
        match edit::split_refusal(&subpaths, &points) {
            None => Ok((id, points)),
            Some(why) => Err(why),
        }
    }

    /// Cut the edited path at its selected anchors (`edit::split_at_points`). Of
    /// the two ends each split leaves, the one whose run leaves toward `pointer`
    /// stays selected, so the next drag pulls the ends apart; with no pointer, the
    /// starting end. One undo step.
    pub(crate) fn split_points(&mut self, pointer: Option<Point>) {
        let Ok((id, points)) = self.split_subject() else {
            return;
        };
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let (list, pairs) = edit::split_at_points(&subpaths, &points);
        let tx = edit::rewrite_path(id, world, &list, self.drawn_path(id));
        self.name_step_as(crate::menu::Item::SplitAtPoint);
        if tx.0.is_empty() || !self.session.commit(tx) {
            return;
        }
        // The neighbour each end's run leads to.
        let toward = |(s, a): PointRef, step: isize| -> Option<Point> {
            Some(list.get(s)?.anchors.get(a.checked_add_signed(step)?)?.at)
        };
        let kept: Vec<PointRef> = pairs
            .iter()
            .map(|&(finishing, starting)| {
                let near = |end, step| {
                    pointer
                        .zip(toward(end, step))
                        .map_or(f64::INFINITY, |(p, n)| p.distance(n))
                };
                match near(finishing, -1) < near(starting, 1) {
                    true => finishing,
                    false => starting,
                }
            })
            .collect();
        self.points.clear();
        for at in kept {
            self.points.toggle(id, at);
        }
        self.session.info(match pairs.len() {
            1 => "Split the path at the point".to_owned(),
            n => format!("Split the path at {n} points"),
        });
    }

    /// What *Join paths* would fuse: two selected, unlocked path layers, the one kept
    /// (the key layer, else the first selected) and the one folded into it, with the
    /// nearest pair of open ends between them in world space. Else the sentence the
    /// menu row dims with.
    pub(crate) fn join_layers_subject(
        &self,
    ) -> Result<(NodeId, NodeId, PointRef, PointRef), &'static str> {
        let sel = &self.session.selection;
        let [a, b] = sel.ids() else {
            return Err("Needs two path layers");
        };
        let keep = sel.key().filter(|k| k == a || k == b).unwrap_or(*a);
        let other = if keep == *a { *b } else { *a };
        let doc = &self.session.doc;
        if [keep, other]
            .iter()
            .any(|id| mastik_core::query::is_effectively_locked(doc, *id))
        {
            return Err("One of these paths is locked");
        }
        let (ra, rb) =
            edit::path_join_ends(&self.session.doc, &self.session.resolved, keep, other)?;
        Ok((keep, other, ra, rb))
    }

    /// *Join paths*: the second path layer's subpaths move into the first, and the
    /// nearest pair of open ends between them splice into one run
    /// ([`Self::join_layers_subject`], `edit::join_paths`). The kept layer keeps its
    /// paint and name; the other goes. One undo step.
    pub(crate) fn join_layers(&mut self) {
        let Ok((keep, other, _, _)) = self.join_layers_subject() else {
            return;
        };
        let Ok(tx) = edit::join_paths(&self.session.doc, &self.session.resolved, keep, other)
        else {
            return;
        };
        if self.session.commit(tx) {
            self.session.selection.set_one(keep);
            self.session.info("Joined two paths");
        }
    }

    /// Join the two selected open ends — `context-menus.md` §6.5's last row, the
    /// selection-driven twin of the pen's join. The new segment becomes the
    /// selection, since the edit renumbers the run.
    pub(crate) fn join_points(&mut self) {
        let Some((id, a, b)) = self.join_subject() else {
            return;
        };
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let Some((list, seam)) = edit::join_ends(&subpaths, a, b) else {
            return;
        };
        let tx = edit::rewrite_path(id, world, &list, self.drawn_path(id));
        self.name_step_as(crate::menu::Item::Join);
        if !tx.0.is_empty() && self.session.commit(tx) {
            self.points.set_segment(id, seam);
            self.session.info(match a.0 == b.0 {
                true => "Closed this subpath",
                false => "Joined two subpaths of this path",
            });
        }
    }

    /// Remove the selected segments, and with them the runs' closure or, on an
    /// open path, their continuity — the counterpart to Delete's healing removal
    /// of a *point* (`delete_points`).
    fn remove_segments(&mut self, id: NodeId, cuts: &[PointRef]) {
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let left = edit::remove_segments(&subpaths, cuts);
        // Nothing left to draw: delete the node rather than keep an empty layer.
        if left.is_empty() {
            self.points.clear();
            self.delete_selection();
            return;
        }
        let tx = edit::rewrite_path(id, world, &left, self.drawn_path(id));
        // Named as the point menu's row reads with a segment selected.
        self.session.name_step("Delete segment", icon::TRASH);
        if !tx.0.is_empty() && self.session.commit(tx) {
            // The cut renumbers, so the set is dropped rather than remapped.
            self.points.clear();
            self.session.info("Segment removed");
        }
    }

    /// Pull the handle `side` of the anchor `at` to `to`; Alt breaks the pair. With
    /// Shift the handle steps to an eighth of a turn on the canvas
    /// ([`Self::handle_step`]), and the soft pull onto the axes and the partner
    /// handle is off, since the step already decides the angle.
    pub(super) fn handle_tx(
        &self,
        id: NodeId,
        at: PointRef,
        side: Side,
        to: Point,
        alt: bool,
        shift: bool,
    ) -> Transaction {
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return Transaction::default();
        };
        let zoom = self.points_per_world();
        let snap = f64::from(PEN_PICK_PX) / zoom;
        let (to, tangent) = match shift.then(|| self.handle_step(id, at, to)).flatten() {
            Some(stepped) => (stepped, 0.0),
            None => (to, f64::from(TANGENT_SNAP_PX) / zoom),
        };
        edit::pull_handle(&mut subpaths, at, side, to, alt, snap, tangent);
        self.rewrite_edit(id, world, subpaths)
    }

    /// Where a Shift-dragged handle of the anchor `at` lands for the pointer at `to`:
    /// on the nearest eighth of a turn from the anchor, measured on the canvas so 0°,
    /// 45° and 90° are across, diagonal and up, its length the pointer's projection.
    /// `None` when the anchor is gone.
    pub(super) fn handle_step(&self, id: NodeId, at: PointRef, to: Point) -> Option<Point> {
        let (_, subpaths) = self.edited_subpaths(id)?;
        let anchor = subpaths.get(at.0)?.anchors.get(at.1)?.at;
        Some(self.axial_corner(anchor, to))
    }

    /// The angle a Shift-dragged handle stepped to: a dashed line through its anchor
    /// along it, both ways, in the snaps' red, and the angle on a pill beside the
    /// anchor, counted as the pen's segment readout counts it.
    pub(super) fn draw_handle_step(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        id: NodeId,
        at: PointRef,
        pointer: Point,
    ) {
        let (Some(end), Some(anchor)) = (
            self.handle_step(id, at, pointer),
            self.anchor_position(id, at),
        ) else {
            return;
        };
        let (a, e) = (
            self.to_screen(anchor, rect, ppp),
            self.to_screen(end, rect, ppp),
        );
        let along = e - a;
        if along.length() < 1.0 {
            return;
        }
        let reach = along.normalized() * (along.length() + HANDLE_STEP_OVERHANG_PX);
        let ink = egui::Stroke::new(1.0, color::MEASURE);
        ui::dashed_poly(painter, &[a - reach, a + reach], ink, ui::Dash::Trace);
        // As [`segment_readout`] and the Rotation field count: clockwise from
        // the right, since y grows down, −180…180. `+ 0.0` turns a `-0` into `0`.
        let degrees = f64::from(along.y)
            .atan2(f64::from(along.x))
            .to_degrees()
            .round()
            + 0.0;
        crate::ui::canvas_pill(
            painter,
            a + egui::vec2(SNAP_CHIP_GAP, -SNAP_CHIP_GAP),
            egui::Align2::LEFT_BOTTOM,
            &format!("{degrees}°"),
            color::MEASURE,
        );
    }

    /// The **committed** outline and radii of `id` as drawn, for `rewrite_path`'s
    /// no-op comparison — both, so a radius scrubbed away and back is no undo step.
    /// Drawn, as `edited_subpaths` reads it, so a click on a stretched path writes
    /// nothing.
    pub(crate) fn drawn_path(&self, id: NodeId) -> Option<(&mastik_core::kurbo::BezPath, &[f64])> {
        match self.session.resolved.used_kind(&self.session.doc, id)? {
            NodeKind::Path {
                path, corner_radii, ..
            } => Some((path, corner_radii)),
            _ => None,
        }
    }

    /// Remove the selected points, healing each subpath — the node tool's Delete,
    /// intercepted in `app::dispatch` or `Action::Delete` would delete the layer.
    pub(crate) fn delete_points(&mut self) {
        let Some(id) = self.edited_path() else { return };
        // `PointSet` holds points or segments, never both.
        let cuts: Vec<PointRef> = self.points.segments(id).collect();
        if !cuts.is_empty() {
            self.remove_segments(id, &cuts);
            return;
        }
        let Some((world, subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let points: Vec<_> = self.points.on(id).collect();
        if points.is_empty() {
            return;
        }
        // A mirrored path loses each point's image with it, and stays mirrored.
        let points = self.with_mirrored_points(id, &points);
        let left = edit::remove_points(&subpaths, &points);
        // Nothing left to draw: delete the node rather than keep an empty layer.
        if left.is_empty() {
            self.points.clear();
            self.delete_selection();
            return;
        }
        let tx = edit::rewrite_path(id, world, &left, None);
        if self.session.commit(tx) {
            // Every later index has shifted; a partial set carried across would be wrong.
            self.points.clear();
        }
    }

    /// Turn a path's subpaths round — `Shift+D`, the node tool's direction verb.
    /// The subject is each run with a selected point, or every run when none is,
    /// and a selected path works outside point editing too. The point selection is
    /// remapped (`PointSet::reverse_within`), since reversing is a permutation.
    pub(crate) fn reverse_subpaths(&mut self) {
        let Some(id) = self.edited_path().or_else(|| {
            let [id] = *self.session.selection.ids() else {
                return None;
            };
            // The lock check `edited_path` carries; `is_path` is a kind predicate.
            if mastik_core::query::is_effectively_locked(&self.session.doc, id) {
                return None;
            }
            self.is_path(id).then_some(id)
        }) else {
            return;
        };
        let Some((world, mut subpaths)) = self.edited_subpaths(id) else {
            return;
        };
        let picked = edit::subpaths_touched(&self.subject_points(id));
        let which: Vec<usize> = match picked.is_empty() {
            true => (0..subpaths.len()).collect(),
            false => picked,
        };
        edit::reverse_subpaths(&mut subpaths, &which);
        let mut tx = edit::rewrite_path(id, world, &subpaths, self.drawn_path(id));
        // A whole one-run path's ends trade places, so its markers, caps and
        // width profile go with them and the stroke draws as it did.
        if subpaths.len() == 1
            && !tx.0.is_empty()
            && let Some(node) = self.session.doc.get(id)
            && node
                .paint()
                .strokes
                .iter()
                .any(|s| !s.ends_alike() || s.profile.is_some())
        {
            let mut strokes = node.paint().strokes.clone();
            for s in &mut strokes {
                s.value = s.value.swapped_ends();
                s.value.profile = s.value.profile.as_ref().map(|p| p.reversed());
            }
            tx.0.push(mastik_core::Operation::SetStrokes { id, strokes });
        }
        self.name_step_as(crate::menu::Item::ReverseSubpaths);
        if tx.0.is_empty() || !self.session.commit(tx) {
            return;
        }
        for s in &which {
            if let Some(sub) = subpaths.get(*s) {
                self.points
                    .reverse_within(id, *s, sub.anchors.len(), sub.closed);
            }
        }
        self.session.info(match which.len() {
            1 => "Subpath reversed",
            _ => "Path direction reversed",
        });
    }

    /// Take back the last anchor placed, and cancel the path when the first one
    /// goes — the pen's Backspace (`app::dispatch`). Undo cannot: nothing is
    /// committed until the path is finished. A resumed run takes back only the
    /// anchors placed in it, never the path's own; with none left it is cancelled.
    pub(crate) fn pen_backspace(&mut self) {
        let Some(pen) = self.doc_now.pen.as_mut() else {
            return;
        };
        let own = match &pen.editing {
            Some(edit) if !edit.minted => edit
                .subpaths
                .get(edit.active)
                .map_or(0, |s| s.anchors.len()),
            _ => 0,
        };
        if own == 0 || pen.anchors.len() > own {
            pen.anchors.pop();
            pen.shaping = false;
        } else {
            pen.anchors.clear();
        }
        if pen.anchors.is_empty() {
            self.doc_now.pen = None;
            self.session.info("Pen cancelled");
        }
    }

    pub(crate) fn finish_pen(&mut self, close: bool) {
        // Read while the run still names the parent its first press fixed, which
        // a Ctrl-moved first anchor does not change.
        let frame = self.mirror_frame(
            self.doc_now
                .pen
                .as_ref()
                .and_then(|p| p.anchors.first())
                .map(|a| a.at),
        );
        let Some(pen) = self.doc_now.pen.take() else {
            return;
        };
        let resumed = pen.editing.is_some();
        let mut saved_plain = false;
        let (id, tx, done) = match pen.editing {
            Some(mut edit) => {
                let mut sub = mastik_core::edit::PenSubpath {
                    anchors: pen.anchors,
                    closed: close,
                };
                // Back into the direction it was read in (`PenEdit::subpaths`).
                if edit.from_start {
                    sub.reverse();
                }
                // A minted run left too short goes, not a lone `MoveTo` (`PenEdit::minted`).
                if edit.minted && sub.anchors.len() < 2 {
                    edit.subpaths.remove(edit.active);
                } else if edit.minted {
                    // A new run inside the path mirrors as a new path does: across
                    // the path's own axes when it is mirrored (`mirror_frame`),
                    // about the frame read before the run was taken.
                    let run = self.mirror_run_in(frame, sub);
                    edit.subpaths.splice(edit.active..=edit.active, run);
                } else {
                    edit.subpaths[edit.active] = sub;
                }
                let current = self.drawn_path(edit.id);
                let tx = edit::rewrite_path(edit.id, edit.world, &edit.subpaths, current);
                (edit.id, tx, "Extended path")
            }
            None => {
                let id = self.session.ids.mint();
                let index = self.child_count(pen.parent);
                // The mirror draws the other half, joined where the run meets the axis.
                let run = self.mirror_run_in(
                    frame,
                    mastik_core::edit::PenSubpath {
                        anchors: pen.anchors,
                        closed: close,
                    },
                );
                let mut tx = edit::create_paths(
                    id,
                    pen.parent,
                    index,
                    pen.parent_world,
                    &run,
                    edit::solid_stroke(PEN_STROKE_COLOR, PEN_STROKE_WIDTH),
                );
                // Saved mirrored, so point editing keeps it so, as the parent's own
                // axes; a frame turned off a quarter turn has none to keep it by.
                if let Some(frame) = frame {
                    let (mirror, dropped) =
                        crate::tools::mirror::local_mirror(&frame, pen.parent_world);
                    crate::tools::mirror::mark_mirrored(&mut tx, mirror);
                    saved_plain = dropped;
                }
                (id, tx, "Created path")
            }
        };
        if tx.0.is_empty() {
            // A too-short new path leaves the pen armed; a resumed one ends its gesture.
            if resumed {
                self.end_pen_gesture(id);
            }
            return;
        }
        let label = if resumed { "Edit path" } else { "Add path" };
        if self.session.commit_aside(tx, label, icon::PEN_NIB) {
            self.end_pen_gesture(id);
            match saved_plain {
                true => self.session.info(crate::tools::mirror::SAVED_PLAIN),
                false => self.session.info(done),
            }
        }
    }

    /// Where a finished pen gesture leaves you: holding `id`; the node tool stays
    /// in its edit, the standalone pen drops to Select. The point set goes either
    /// way, since the run was renumbered.
    pub(super) fn end_pen_gesture(&mut self, id: NodeId) {
        self.session.selection.set_one(id);
        if self.tool == Tool::Node {
            self.points.clear();
            return;
        }
        self.choose_tool(Tool::Select);
    }
}

#[cfg(test)]
mod locked_path_verb_tests {
    //! A locked path refuses `reverse_subpaths` on both its doors: `edited_path`
    //! (the node tool's path) and the `or_else` fallback for a single selected `Path`.

    use super::*;

    /// A three-anchor open path, selected, not yet locked.
    fn app_with_a_path(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((40.0, 0.0));
        p.line_to((40.0, 30.0));
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Path {
                path: p,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    fn stored(app: &MastikApp, id: NodeId) -> String {
        let NodeKind::Path { path, .. } = app.session.doc.get(id).expect("a live node").kind()
        else {
            panic!("a Path");
        };
        path.to_svg()
    }

    /// `Shift+D` on a locked, merely selected path changes nothing and spends no
    /// undo step; the `Select` tool is the fixture because `Node` reaches the first door.
    /// flip: remove the lock check from the `or_else` arm → fails at "a locked path is not reversed".
    #[test]
    fn a_locked_path_is_not_reversed_by_the_selection_door() {
        let ctx = crate::theme::test_context();

        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        let before = stored(&app, id);
        app.reverse_subpaths();
        assert_ne!(
            stored(&app, id),
            before,
            "control: the verb reverses an unlocked selected path"
        );

        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        app.session
            .try_commit(Transaction(vec![Operation::SetLocked { id, locked: true }]))
            .expect("locking commits");
        assert_eq!(
            app.edited_path(),
            None,
            "fixture: the first door already refuses, so this is only about the second"
        );
        let before = stored(&app, id);
        let depth = app.session.history.undo_depth();
        app.reverse_subpaths();
        assert_eq!(stored(&app, id), before, "a locked path is not reversed");
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "and no undo step is spent on it"
        );
    }

    /// Reversing a one-run path swaps each stroke's ends with it, in the same undo
    /// step, so an arrow still points the way it did.
    /// flip: `reverse_subpaths` without its stroke swap → fails at "the ends swap".
    #[test]
    fn reversing_a_path_swaps_its_strokes_ends() {
        use mastik_core::Marker;
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        app.session
            .try_commit(Transaction(vec![Operation::SetStrokes {
                id,
                strokes: mastik_core::item::keyed_by_position([mastik_core::Stroke {
                    end: Marker::Arrow,
                    ..Default::default()
                }]),
            }]))
            .expect("an arrow");
        let depth = app.session.history.undo_depth();
        app.reverse_subpaths();
        let s = &app.session.doc.get(id).unwrap().paint().strokes[0];
        assert_eq!(
            (s.start, s.end),
            (Marker::Arrow, Marker::None),
            "the ends swap"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "in one step");
    }

    /// Reversing a one-run path mirrors a width profile with it, even with
    /// bare ends: a taper at the start is still at the same end of the line.
    /// flip: `reverse_subpaths` without `WidthProfile::reversed` → fails at
    /// "the taper stays put".
    #[test]
    fn reversing_a_path_mirrors_its_width_profile() {
        use mastik_core::profile::Preset;
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_path(&ctx);
        app.tool = Tool::Select;
        app.session
            .try_commit(Transaction(vec![Operation::SetStrokes {
                id,
                strokes: mastik_core::item::keyed_by_position([mastik_core::Stroke {
                    profile: Some(Preset::TaperStart.profile()),
                    ..Default::default()
                }]),
            }]))
            .expect("a taper");
        app.reverse_subpaths();
        let s = &app.session.doc.get(id).unwrap().paint().strokes[0];
        assert_eq!(
            s.profile.as_ref().and_then(|p| p.preset()),
            Some(Preset::TaperEnd),
            "the taper stays put"
        );
    }
}

#[cfg(test)]
mod point_box_snap_tests {
    //! A point box's side handles snap the axis they travel along.

    use super::*;
    use crate::app::MastikApp;

    /// A side handle draws no guide for the axis it cannot move; asserts guides, not position.
    /// flip: `snapped_point_box` passes `(true, true)` → fails at the `Right` case (two guides).
    #[test]
    fn a_side_handle_snaps_one_axis_and_a_corner_snaps_both() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);

        let mut ids = mastik_core::IdSource::new(0x5A1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        // Not a ruler guide: `snap_point` emits no `Guide` mark for those.
        let target = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: target,
            parent: root,
            index: 1,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(mastik_core::kurbo::Affine::translate((300.0, 300.0))),
            name: None,
        }]))
        .expect("something to snap to");
        app.session.adopt_document(doc, None);
        app.canvas_px = (1200, 1200);
        app.session.camera.center = Point::new(300.0, 300.0);

        let grab = Point::new(100.0, 100.0);
        let world = Point::new(300.4, 300.4);
        let axes_of = |handle| {
            let (_, guides) = app.snapped_point_box(id, handle, grab, world);
            let mut on: Vec<mastik_core::measure::Axis> = guides.iter().map(|g| g.axis).collect();
            on.sort_by_key(|a| format!("{a:?}"));
            on.dedup();
            on
        };

        assert_eq!(
            axes_of(Handle::Right),
            vec![mastik_core::measure::Axis::Vertical],
            "a right handle travels along x only, so only the vertical guide is its"
        );
        assert_eq!(
            axes_of(Handle::Bottom),
            vec![mastik_core::measure::Axis::Horizontal],
            "and a bottom handle along y only"
        );
        assert_eq!(
            axes_of(Handle::BottomRight).len(),
            2,
            "a corner still snaps both"
        );
    }
}
