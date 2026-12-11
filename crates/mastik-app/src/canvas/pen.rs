//! The pen tool's gesture: planting and shaping anchors, moving the run's points
//! under Ctrl, closing, joining and resuming open paths, and the verbs it takes
//! while armed inside a node-tool edit.

use super::*;

impl MastikApp {
    /// The pen's whole gesture loop. Press plants an anchor; dragging pulls its
    /// handles out symmetrically; release settles it. On press, not click, since
    /// a click resolves only after the shaping drag.
    pub(super) fn pen_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let (enter, pressed, released, alt, shift, ctrl, touch) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.modifiers.alt,
                i.modifiers.shift,
                i.modifiers.ctrl || i.modifiers.command,
                i.any_touches(),
            )
        });
        // Escape also finishes, but `MastikApp::escape` owns it.
        if enter {
            self.finish_pen(false);
            return;
        }
        // Ctrl holds the run's points: a press takes an anchor or a handle of it,
        // and no press places one.
        if self.pen_holds_points(ctrl) {
            let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
            if let Some(p) = pointer.filter(|_| pressed && resp.contains_pointer()) {
                if let Some(grab) = self.pen_run_grab(self.to_world(p, rect, ppp)) {
                    self.doc_now.drag = grab;
                }
            } else if let Some(p) = pointer {
                self.pen_point_drag(self.to_world(p, rect, ppp), alt);
            }
            if released && matches!(self.doc_now.drag, Drag::PenPoint { .. }) {
                self.doc_now.drag = Drag::None;
            }
            return;
        }
        // A double-click finishes, dropping the duplicate anchor its second press planted.
        if crate::ui::double_clicked(ui, resp) {
            if let Some(pen) = self.doc_now.pen.as_mut()
                && pen.anchors.len() > 1
            {
                pen.anchors.pop();
            }
            self.finish_pen(false);
            return;
        }

        if pressed
            && resp.contains_pointer()
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            let world = self.to_world(p, rect, ppp);
            if touch {
                // A second finger may yet make this press a pinch's, which takes
                // it back (`undo_pen_touch`); a commit cannot be, so it waits.
                let commits = self.pen_press_commits(world, shift);
                self.pen_touch = Some(crate::gesture::PenTouch {
                    anchors: self.doc_now.pen.as_ref().map(|p| p.anchors.len()),
                    deferred: commits.then_some((world, shift)),
                });
                if !commits {
                    self.pen_press(world, shift);
                }
            } else {
                self.pen_press(world, shift);
            }
        }
        if released && let Some((world, shift)) = self.pen_touch.take().and_then(|t| t.deferred) {
            self.pen_press(world, shift);
        }
        if self.doc_now.pen.as_ref().is_some_and(|p| p.shaping)
            && let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos())
        {
            let retract = f64::from(PEN_PICK_PX) / self.points_per_world();
            // The drag is the outgoing handle; the incoming one mirrors it unless
            // Alt breaks the pair. Within `PEN_PICK_PX` the handle retracts onto the
            // anchor, or a click on a snapped anchor leaves a hair of a curve.
            let tangent = f64::from(TANGENT_SNAP_PX) / self.points_per_world();
            let world = self.to_world(p, rect, ppp);
            if let Some(last) = self.doc_now.pen.as_mut().and_then(|s| s.anchors.last_mut()) {
                let aim = edit::tangent_snap(last, Side::Out, world, tangent);
                last.pull_within(Side::Out, aim, alt, retract);
            }
            ui.ctx().request_repaint();
        }
        if released && let Some(pen) = self.doc_now.pen.as_mut() {
            pen.shaping = false;
        }
    }

    /// The node tool's arrow while the pen holds its run's points: badged as a
    /// point or a handle over one, or through its drag.
    pub(super) fn pen_points_cursor(&self, world: Option<Point>) -> Pointer {
        let grab = match self.doc_now.drag {
            Drag::PenPoint { .. } => Some(&self.doc_now.drag),
            _ => None,
        };
        let hovered = world.and_then(|w| self.pen_run_grab(w));
        let side = match grab.or(hovered.as_ref()) {
            Some(Drag::PenPoint { side, .. }) => Some(*side),
            _ => None,
        };
        node_arrow(match side {
            Some(None) => Some(Badge::Anchor),
            Some(Some(_)) => Some(Badge::Dot),
            None => None,
        })
    }

    /// Whether the pen holds its run's points rather than placing one: `Ctrl`
    /// held, or one of them being dragged, which a let-go `Ctrl` does not end.
    /// Never while the anchor just placed is being shaped.
    pub(crate) fn pen_holds_points(&self, ctrl: bool) -> bool {
        matches!(self.doc_now.drag, Drag::PenPoint { .. })
            || ctrl && !self.doc_now.pen.as_ref().is_some_and(|p| p.shaping)
    }

    /// The point of the pen's run in flight under `world`, as the drag that moves
    /// it: a drawn handle first, then an anchor, within `PEN_PICK_PX`.
    fn pen_run_grab(&self, world: Point) -> Option<Drag> {
        let pen = self.doc_now.pen.as_ref()?;
        let slop = f64::from(PEN_PICK_PX) / self.points_per_world();
        let near = |p: Point| (p - world).hypot();
        let handle = pen
            .anchors
            .iter()
            .enumerate()
            .flat_map(|(i, a)| Side::BOTH.map(|side| (i, side, a.handle(side), a.at)))
            .filter(|(.., p, at)| (*p - *at).hypot() > HANDLE_DRAWN)
            .filter(|(.., p, _)| near(*p) <= slop)
            .min_by(|a, b| near(a.2).total_cmp(&near(b.2)));
        if let Some((index, side, ..)) = handle {
            return Some(Drag::PenPoint {
                index,
                side: Some(side),
                grab: Vec2::ZERO,
                from: pen.anchors.clone(),
            });
        }
        let (index, a) = pen
            .anchors
            .iter()
            .enumerate()
            .filter(|(_, a)| near(a.at) <= slop)
            .min_by(|a, b| near(a.1.at).total_cmp(&near(b.1.at)))?;
        Some(Drag::PenPoint {
            index,
            side: None,
            grab: a.at - world,
            from: pen.anchors.clone(),
        })
    }

    /// Follow a [`Drag::PenPoint`] to `world`: the anchor lands where a pen press
    /// there would, its handles with it; a handle is pulled as the node tool pulls
    /// one, mirrored unless `alt`.
    pub(super) fn pen_point_drag(&mut self, world: Point, alt: bool) {
        let Drag::PenPoint {
            index, side, grab, ..
        } = self.doc_now.drag
        else {
            return;
        };
        let zoom = self.points_per_world();
        let to = match side {
            None => Some(self.pen_point_except(world + grab, false, Some(index)).0),
            Some(_) => None,
        };
        let Some(pen) = self.doc_now.pen.as_mut() else {
            return;
        };
        match (side, to) {
            (None, Some(to)) => {
                if let Some(a) = pen.anchors.get_mut(index) {
                    a.at = to;
                }
            }
            (Some(side), _) => {
                let mut run = [mastik_core::edit::PenSubpath {
                    anchors: std::mem::take(&mut pen.anchors),
                    closed: false,
                }];
                edit::pull_handle(
                    &mut run,
                    (0, index),
                    side,
                    world,
                    alt,
                    f64::from(PEN_PICK_PX) / zoom,
                    f64::from(TANGENT_SNAP_PX) / zoom,
                );
                let [run] = run;
                pen.anchors = run.anchors;
            }
            _ => {}
        }
    }

    /// Where a pen anchor pressed at `world` lands, and the lines explaining it.
    ///
    /// Snaps on both axes through [`Self::point_snapping`]. A node the pen is
    /// extending is no box target, but its other subpaths' anchors and segments are,
    /// so a new subpath lands on the path it joins. Shift instead constrains the
    /// segment to an eighth of a turn from the previous anchor
    /// ([`Self::axial_corner`]); the first has nothing to constrain.
    pub(crate) fn pen_point(&self, world: Point, shift: bool) -> (Point, snap::Marks) {
        self.pen_point_except(world, shift, None)
    }

    /// [`Self::pen_point`] with the run's anchor at `except` left out of the
    /// targets: a Ctrl-moved anchor would otherwise snap back onto its own spot.
    pub(super) fn pen_point_except(
        &self,
        world: Point,
        shift: bool,
        except: Option<usize>,
    ) -> (Point, snap::Marks) {
        if shift && let Some(from) = self.doc_now.pen.as_ref().and_then(|p| p.anchors.last()) {
            return (self.axial_corner(from.at, world), snap::Marks::default());
        }
        let editing = self.doc_now.pen.as_ref().and_then(|p| p.editing.as_ref());
        let moving: Vec<NodeId> = editing.map(|e| vec![e.id]).unwrap_or_default();
        // The run being drawn, by its committed index; the pen's own anchors stand
        // in for it below.
        let drawn: Vec<PointRef> = editing
            .map(|e| {
                let n = e.subpaths.get(e.active).map_or(0, |s| s.anchors.len());
                (0..n).map(|a| (e.active, a)).collect()
            })
            .unwrap_or_default();
        let own = editing.map(|e| (e.id, drawn.as_slice()));
        let mut s = self.point_snapping(&moving, own, world);
        // The run's own anchors so far: a new one lines up with them, or lands on one.
        if self.switches.snap_shapes
            && let Some(pen) = &self.doc_now.pen
        {
            // The anchor just placed is no target while the pointer still rests
            // on it: landing there would make a segment of no length, and its
            // *Anchor* pill would name the point the click itself made.
            let tolerance = s.tolerance();
            let last =
                pen.anchors.len().checked_sub(1).filter(|i| {
                    except.is_none() && pen.anchors[*i].at.distance(world) <= tolerance
                });
            let others = pen.anchors.iter().enumerate();
            let others = others.filter(|(i, _)| Some(*i) != except && Some(*i) != last);
            s.outlines.anchors.extend(others.map(|(_, a)| a.at));
            // Tangents and perpendiculars are drawn from the anchors the new one
            // joins: the run's last, or a Ctrl-moved anchor's neighbours.
            let joined = match except {
                Some(i) => vec![i.checked_sub(1), Some(i + 1)],
                None => vec![pen.anchors.len().checked_sub(1)],
            };
            let joined = joined
                .into_iter()
                .flatten()
                .filter_map(|i| pen.anchors.get(i));
            s.outlines.from.extend(joined.map(|a| a.at));
        }
        let snapped = snap::snap_point(world, (true, true), &s);
        // An anchor near a mirror axis lands on it, where the halves join, unless
        // it already sits on geometry: in a new run and in a mirrored path's own.
        if snapped.mark.is_none() {
            let (on, hit) = self.snap_to_axis(snapped.at);
            if hit {
                return (on, snap::Marks::default());
            }
        }
        (snapped.at, snapped.into())
    }

    fn pen_press(&mut self, world: Point, shift: bool) {
        self.pen_press_exact(world, shift, None);
    }

    /// [`Self::pen_press`], the anchor landing on `exact` unsnapped when it is
    /// given: a click on the mirror's centre grip puts the point on the centre.
    pub(crate) fn pen_press_exact(&mut self, world: Point, shift: bool, exact: Option<Point>) {
        if self.doc_now.pen.is_none() {
            if self.pen_resume(world) {
                return;
            }
            self.pin_mirror_axes(world);
            let at = exact.unwrap_or_else(|| self.pen_point(world, shift).0);
            let (parent, parent_world) = self.draw_target(at);
            self.doc_now.pen = Some(PenState {
                parent,
                parent_world,
                anchors: vec![PenAnchor::corner(at)],
                shaping: true,
                editing: None,
            });
            match self.mirror_status() {
                Some(said) => self.session.info(said),
                None => self.session.info(
                    "Pen: click for a corner, drag for a curve, hold Ctrl to move points; \
                     Enter or double-click to finish",
                ),
            }
            return;
        }
        // Snapped before the close test, so a press closes only where the preview showed.
        let at = exact.unwrap_or_else(|| self.pen_point(world, shift).0);
        let points_per_world = self.points_per_world();
        let Some(pen) = self.doc_now.pen.as_mut() else {
            return;
        };
        let closes =
            edit::pen_close_snap(&pen.anchors, at, points_per_world, f64::from(PEN_PICK_PX));
        if closes.is_some() {
            self.finish_pen(true);
            // `finish_pen` switched to Select; swallow the release, or it arrives
            // as a `clicked()` that re-picks.
            self.gesture_cancelled = true;
            return;
        }
        if let Some(target) = self.pen_join_target(world)
            && self.pen_join(target)
        {
            self.gesture_cancelled = true;
            return;
        }
        let Some(pen) = self.doc_now.pen.as_mut() else {
            return;
        };
        pen.anchors.push(PenAnchor::corner(at));
        pen.shaping = true;
    }

    /// The open endpoint at `world` that a press would join to, if there is one.
    /// Asked by the press and the hover ring. The run's own far end is a close
    /// (`pen_close_snap`), never a join; and a run the mirror will draw the other
    /// half of joins nothing, since a join would land the drawn half alone.
    pub(super) fn pen_join_target(&self, world: Point) -> Option<PenEdit> {
        let pen = self.doc_now.pen.as_ref()?;
        if self
            .mirror_frame(pen.anchors.first().map(|a| a.at))
            .is_some()
        {
            return None;
        }
        let target = self.pen_resume_target_in(world, self.pen_scope())?;
        let same_run = pen
            .editing
            .as_ref()
            .is_some_and(|e| e.id == target.id && e.active == target.active);
        (!same_run).then_some(target)
    }

    /// Whether a pen press at `world` would close or join the run, which commits
    /// it, by the tests [`Self::pen_press`] makes.
    fn pen_press_commits(&self, world: Point, shift: bool) -> bool {
        let Some(pen) = self.doc_now.pen.as_ref() else {
            return false;
        };
        let at = self.pen_point(world, shift).0;
        let ppw = self.points_per_world();
        edit::pen_close_snap(&pen.anchors, at, ppw, f64::from(PEN_PICK_PX)).is_some()
            || self.pen_join_target(world).is_some()
    }

    /// Join the run being drawn to the open endpoint under the pointer, and finish.
    ///
    /// The node already held survives and the other is absorbed and deleted; with
    /// no node held, the target survives. `false` leaves the pen untouched for the
    /// press to place an anchor.
    fn pen_join(&mut self, target: PenEdit) -> bool {
        let Some(pen) = self.doc_now.pen.as_ref() else {
            return false;
        };
        let mut sub = edit::join_runs(
            &pen.anchors,
            &target.subpaths[target.active],
            target.from_start,
        );
        let (host, host_world, subpaths, absorbed) = match &pen.editing {
            Some(edit) => {
                if edit.from_start {
                    // The working copy was reversed to draw; restore the order.
                    sub.reverse();
                }
                let mut list = edit.subpaths.clone();
                list[edit.active] = sub;
                let same = edit.id == target.id;
                if same {
                    list.remove(target.active);
                } else {
                    list.extend(
                        target
                            .subpaths
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| *i != target.active)
                            .map(|(_, s)| s.clone()),
                    );
                }
                (edit.id, edit.world, list, (!same).then_some(target.id))
            }
            None => {
                let mut list = target.subpaths.clone();
                list[target.active] = sub;
                (target.id, target.world, list, None)
            }
        };
        let mut tx = edit::rewrite_path(host, host_world, &subpaths, self.drawn_path(host));
        if tx.0.is_empty() {
            return false;
        }
        if let Some(other) = absorbed {
            tx.0.push(Operation::DeleteNode { id: other });
        }
        self.session.name_step("Edit path", icon::PEN_NIB);
        if !self.session.commit(tx) {
            return false;
        }
        self.doc_now.pen = None;
        self.end_pen_gesture(host);
        self.session.info(match host == target.id {
            true => "Joined two subpaths of this path",
            false => "Joined paths",
        });
        true
    }

    /// Pressing an **open** path's endpoint with the pen (grabbed at
    /// [`PEN_PICK_PX`]) carries on drawing that path. The pen only appends, so
    /// resuming at a start reverses the run (`PenSubpath::reverse`); `shaping`
    /// stays off so the endpoint keeps its handles.
    fn pen_resume(&mut self, world: Point) -> bool {
        let Some(edit) = self.pen_resume_target(world) else {
            return false;
        };
        self.begin_pen_edit(edit);
        self.session
            .info("Resumed path: click to extend; Enter or double-click to finish");
        true
    }

    /// The open path endpoint at `world`, read into the edit that would resume it;
    /// asked by the press and the hover ring.
    pub(super) fn pen_resume_target(&self, world: Point) -> Option<PenEdit> {
        self.pen_resume_target_in(world, None)
    }

    /// The node the pen may reach while it is armed inside an edit, and `None`
    /// when it may reach anything — the standalone tool. Inside an edit every pen
    /// verb stays in the edited node; reaching another layer would be a node merge
    /// with a second join rule (§15 D125).
    pub(crate) fn pen_scope(&self) -> Option<NodeId> {
        self.pen_bias.then(|| self.edited_path()).flatten()
    }

    /// [`Self::pen_resume_target`], restricted to one node when `only` names one.
    pub(crate) fn pen_resume_target_in(
        &self,
        world: Point,
        only: Option<NodeId>,
    ) -> Option<PenEdit> {
        let slop = f64::from(PEN_PICK_PX) / self.points_per_world();
        hit_test(
            &self.session.resolved,
            &self.session.doc,
            self.session.page,
            world,
            slop,
        )
        .iter()
        .filter(|id| only.is_none_or(|want| **id == want))
        .find_map(|id| {
            let NodeKind::Path {
                path, corner_radii, ..
            } = self.session.resolved.used_kind(&self.session.doc, *id)?
            else {
                return None;
            };
            let node_world = self.session.resolved.world_transform(*id)?;
            let mut subpaths = edit::pen_anchors(path, corner_radii);
            edit::map_subpaths(&mut subpaths, node_world);
            let (active, from_start) = subpaths.iter().enumerate().find_map(|(i, sub)| {
                if sub.closed || sub.anchors.len() < 2 {
                    return None;
                }
                let first = (sub.anchors[0].at - world).hypot();
                let last = (sub.anchors[sub.anchors.len() - 1].at - world).hypot();
                (first.min(last) <= slop).then_some((i, first <= last))
            })?;
            Some(PenEdit {
                id: *id,
                world: node_world,
                subpaths,
                active,
                from_start,
                minted: false,
            })
        })
    }

    /// What a press at `world` means while the pen is armed inside an edit — see
    /// [`PenVerb`]. Asked by the press and the cursor.
    pub(super) fn pen_verb(&self, world: Point) -> Option<PenVerb> {
        let id = self.pen_scope()?;
        if let Some(edit) = self.pen_resume_target_in(world, Some(id)) {
            return Some(PenVerb::Continue(Box::new(edit)));
        }
        match self.node_grab(world) {
            Some(NodeGrab::Segment(at, t)) => Some(PenVerb::Insert(at, t)),
            Some(_) => None,
            // Another layer still switches subject (`node_press`); the edited
            // path's own fill counts as empty.
            None => self
                .pick_leaf(world)
                .is_none_or(|under| under == id)
                .then_some(PenVerb::NewSubpath),
        }
    }

    /// Take the press with the verb [`Self::pen_verb`] named. `shift` is the
    /// pen's own constraint (`pen_point`), not the node tool's extend.
    pub(crate) fn pen_verb_press(&mut self, id: NodeId, world: Point, shift: bool, verb: PenVerb) {
        match verb {
            PenVerb::Continue(edit) => {
                self.begin_pen_edit(*edit);
                self.session
                    .info("Carrying on from this end: click to extend, Enter to stop");
            }
            PenVerb::Insert(at, t) => self.insert_point(id, at, t),
            PenVerb::NewSubpath => {
                let Some((world_t, mut subpaths)) = self.edited_subpaths(id) else {
                    return;
                };
                let active = subpaths.len();
                subpaths.push(PenSubpath {
                    anchors: Vec::new(),
                    closed: false,
                });
                self.begin_pen_edit(PenEdit {
                    id,
                    world: world_t,
                    subpaths,
                    active,
                    from_start: false,
                    minted: true,
                });
                // As a standalone run does: a pan mid-run must not move the axes.
                self.pin_mirror_axes(world);
                // Snapped only once `editing` is set, so `pen_point` reads the host
                // as the path being extended for the first anchor too.
                let at = self.pen_point(world, shift).0;
                if let Some(pen) = self.doc_now.pen.as_mut() {
                    pen.anchors = vec![PenAnchor::corner(at)];
                    pen.shaping = true;
                }
                self.session.info(
                    "New subpath in this path — draw it the other way round to cut a hole; \
                     Shift+D reverses one after the fact",
                );
            }
        }
    }

    /// Start a pen gesture on an existing node without changing the tool, so a
    /// node-tool edit is still standing when the gesture ends (`finish_pen`).
    /// The working run is a copy, reversed when the grab was at the start.
    fn begin_pen_edit(&mut self, edit: PenEdit) {
        let parent = self.session.doc.get(edit.id).and_then(|n| n.parent());
        let parent_world = parent
            .and_then(|p| self.session.resolved.world_transform(p))
            .unwrap_or(Affine::IDENTITY);
        self.doc_now.pen = Some(PenState {
            parent: parent.unwrap_or(self.session.page),
            parent_world,
            anchors: edit.working(),
            shaping: false,
            editing: Some(edit),
        });
        self.points.clear();
    }
}

#[cfg(test)]
mod pen_readout_tests {
    use super::*;

    /// A pen with corner anchors at `points`, shaping the last or not.
    fn pen(points: &[(f64, f64)], shaping: bool) -> PenState {
        PenState {
            parent: mastik_core::IdSource::new(1).mint(),
            parent_world: Affine::IDENTITY,
            anchors: points
                .iter()
                .map(|&(x, y)| PenAnchor::corner(Point::new(x, y)))
                .collect(),
            shaping,
            editing: None,
        }
    }

    /// The readout quotes the pending segment while hovering, and the placed one
    /// while its anchor is shaped, never the pending one then.
    ///
    /// flip: `pen_segment` ignoring `shaping` → fails at "the placed segment".
    #[test]
    fn the_pen_quotes_the_pending_segment_or_the_one_being_shaped() {
        let next = Some(Point::new(50.0, 50.0));
        assert_eq!(
            pen_segment(&pen(&[(0.0, 0.0), (10.0, 0.0)], false), next),
            Some((Point::new(10.0, 0.0), Point::new(50.0, 50.0)))
        );
        assert_eq!(
            pen_segment(&pen(&[(0.0, 0.0), (10.0, 0.0)], true), next),
            Some((Point::new(0.0, 0.0), Point::new(10.0, 0.0))),
            "the placed segment"
        );
        assert_eq!(pen_segment(&pen(&[(0.0, 0.0)], true), next), None);
        assert_eq!(pen_segment(&pen(&[(0.0, 0.0)], false), None), None);
    }

    /// Angle as a Line's Rotation field reads it, clockwise as y grows down, with
    /// no `-0°`; length rounded to whole units.
    ///
    /// flip: `segment_readout` without its `+ 0.0` → fails at the last assertion.
    #[test]
    fn a_segment_reads_as_its_angle_and_length() {
        let o = Point::ZERO;
        assert_eq!(segment_readout(o, Point::new(30.0, 40.0)), "53° · 50");
        assert_eq!(segment_readout(o, Point::new(10.0, -10.0)), "-45° · 14");
        assert_eq!(segment_readout(o, Point::new(-10.0, 0.0)), "180° · 10");
        assert_eq!(segment_readout(o, Point::new(10.0, -0.001)), "0° · 10");
    }

    /// Backspace on a resumed run takes back the anchor placed in it, then cancels
    /// the run, never reaching the path's own anchors.
    /// flip: `pen_backspace` popping whatever the run holds → fails at "cancelled".
    #[test]
    fn backspace_on_a_resumed_run_stops_at_the_paths_own_anchors() {
        let ctx = crate::theme::test_context();
        let mut app = crate::app::MastikApp::headless(&ctx);
        let own: Vec<PenAnchor> = [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]
            .iter()
            .map(|&(x, y)| PenAnchor::corner(Point::new(x, y)))
            .collect();
        let mut state = pen(&[], false);
        state.anchors = own.clone();
        state.anchors.push(PenAnchor::corner(Point::new(30.0, 0.0)));
        state.editing = Some(PenEdit {
            id: mastik_core::IdSource::new(2).mint(),
            world: Affine::IDENTITY,
            subpaths: vec![mastik_core::edit::PenSubpath {
                anchors: own.clone(),
                closed: false,
            }],
            active: 0,
            from_start: false,
            minted: false,
        });
        app.doc_now.pen = Some(state);
        app.pen_backspace();
        let left = app.doc_now.pen.as_ref().map(|p| p.anchors.len());
        assert_eq!(left, Some(3), "the placed anchor goes");
        app.pen_backspace();
        assert!(app.doc_now.pen.is_none(), "cancelled");
    }

    /// A run the mirror draws the other half of offers no join to another
    /// path's open end, which would land the drawn half alone; with the mirror
    /// off it does.
    /// flip: `pen_join_target` without its mirror test → fails at "no join".
    #[test]
    fn a_mirrored_run_joins_nothing() {
        use crate::tools::mirror::{Axes, Mirror};
        let ctx = crate::theme::test_context();
        let mut app = crate::app::MastikApp::headless(&ctx);
        app.canvas_px = (800, 600);
        app.choose_tool(crate::tools::Tool::Pen);
        let page = app.session.page;
        let run = |points: &[(f64, f64)]| PenState {
            parent: page,
            parent_world: Affine::IDENTITY,
            anchors: points
                .iter()
                .map(|&(x, y)| PenAnchor::corner(Point::new(x, y)))
                .collect(),
            shaping: false,
            editing: None,
        };
        app.doc_now.pen = Some(run(&[(300.0, 100.0), (400.0, 100.0)]));
        app.finish_pen(false);
        app.choose_tool(crate::tools::Tool::Pen);
        let end = Point::new(400.0, 100.0);
        app.doc_now.pen = Some(run(&[(60.0, 50.0), (80.0, 70.0)]));
        assert!(
            app.pen_join_target(end).is_some(),
            "the fixture: the open end joins"
        );
        app.session.mirror = Mirror {
            axes: Axes::Vertical,
            at: Some(Point::new(100.0, 0.0)),
            ..Mirror::default()
        };
        assert!(app.pen_join_target(end).is_none(), "no join");
    }
}
