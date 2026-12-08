//! The Select tool's drag: what a press grabs, the live preview while it moves,
//! the commit on release, and the transactions behind them — the Alt-drag
//! copy, a move and where it drops, resize, skew and rotate, and the marquee.

use super::*;

impl MastikApp {
    /// Whether the selection chrome would claim a press at `screen` — the rungs
    /// [`Self::begin_select_drag`] walks, as a yes/no for `rulers::guide_input`.
    /// A parallel ladder; `a_guide_does_not_steal_a_press_the_chrome_claims`
    /// asserts the two agree.
    pub(super) fn chrome_claims(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
    ) -> bool {
        self.on_pivot(screen, rect, ppp).is_some()
            || self.link_knob_at(screen, rect, ppp).is_some()
            || self.ghost_at(screen)
            || self.proto_mark_at(screen).is_some()
            || self.gradient_claims(screen, rect, ppp)
            || self.mesh_claims(screen, rect, ppp)
            || self.width_claims(screen, rect, ppp)
            || self.set_plus_at(screen, rect, ppp).is_some()
            || self.shape_handle_at(screen, rect, ppp).is_some()
            || (self.line_ends(rect, ppp).is_some()
                && self.grab_line_end(screen, rect, ppp).is_some())
            || self.grab_rail_handle(screen, rect, ppp).is_some()
            || handles
                .as_ref()
                .is_some_and(|h| h.armed(screen, false).is_some())
            || self.spacing_at(screen, rect, ppp).is_some()
            || self.loose_at(screen, rect, ppp).is_some()
    }

    pub(super) fn begin_select_drag(
        &mut self,
        ui: &egui::Ui,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        handles: &Option<Handles>,
        shift: bool,
    ) {
        let world = self.to_world(screen, rect, ppp);

        // What was grabbed is decided at the press origin, not past egui's drag
        // threshold, so it matches what the cursor promised.
        let grab = ui.input(|i| i.pointer.press_origin()).unwrap_or(screen);
        let grab_world = self.to_world(grab, rect, ppp);

        if let Some(target) = self.on_pivot(grab, rect, ppp) {
            self.drag = Drag::Pivot { target };
            return;
        }

        // Prototype mode's link dots, over the box handles they sit on. A
        // hovered layer's dot selects it, so the Interactions card shows the link.
        if let Some((from, edge)) = self.link_knob_at(grab, rect, ppp) {
            if self.session.selection.single() != Some(from) {
                self.session.selection.set(vec![from]);
            }
            self.drag = Drag::Link { from, edge };
            return;
        }

        // A manual overlay's ghost, over the artwork it hangs above.
        if self.ghost_at(grab)
            && let Some(p) = self.overlay_placing()
        {
            self.drag = Drag::OverlayAt {
                action: p.at,
                grab: grab_world,
                from: p.offset,
                now: p.offset,
            };
            return;
        }

        // A snap point's ghost or a scroll trigger's line, over the artwork.
        if let Some(mark) = self.proto_mark_at(grab)
            && let Some(from) = self.proto_mark_value(mark)
        {
            self.drag = Drag::ProtoMark {
                mark,
                grab: grab_world,
                from,
                now: from,
            };
            return;
        }

        // The edited gradient's handles and stops, over the artwork they sit on.
        if self.begin_gradient_drag(grab, rect, ppp) {
            return;
        }
        // The edited mesh's points and handles, and a Shift-drag's box pick.
        if self.begin_mesh_drag(grab, rect, ppp, shift) {
            return;
        }
        // The edited stroke's width handles, likewise.
        if self.begin_width_drag(grab, rect, ppp) {
            return;
        }

        // A press that slides off a set's `+` starts nothing.
        if self.set_plus_at(grab, rect, ppp).is_some() {
            return;
        }

        // A shape's corner or arc dot, ahead of the box handles it may sit on.
        let alt = ui.input(|i| i.modifiers.alt);
        if self.begin_shape_drag(grab, rect, ppp, alt) {
            return;
        }

        if let Some((id, _, _)) = self.line_ends(rect, ppp)
            && let Some(which) = self.grab_line_end(grab, rect, ppp)
        {
            self.drag = Drag::LineEnd { id, which };
            return;
        }

        if let Some(id) = self.grab_rail_handle(grab, rect, ppp) {
            self.drag = Drag::RailOffset { id };
            return;
        }

        if let Some(h) = handles {
            let skewing = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
            match h.armed(grab, skewing) {
                Some(Armed::Resize(handle)) => {
                    self.drag = Drag::Resize {
                        target: h.target,
                        handle,
                    };
                    return;
                }
                Some(Armed::Skew(handle)) => {
                    self.drag = Drag::Skew {
                        target: h.target,
                        handle,
                        press: world,
                        lean: Affine::IDENTITY,
                    };
                    return;
                }
                Some(Armed::Rotate(_)) => {
                    let v = world - h.pivot;
                    self.drag = Drag::Rotate {
                        target: h.target,
                        pivot: h.pivot,
                        start: v.y.atan2(v.x),
                        turn: Affine::IDENTITY,
                    };
                    return;
                }
                None => {}
            }
        }

        // A selected container's gap or padding band, ahead of the artwork, whose
        // Alt+Shift drag is a constrained duplicate.
        if self.begin_spacing_drag(grab, rect, ppp) {
            return;
        }
        // A loose run's gap band or centre dot, ahead of the layers it lies over.
        if self.begin_loose_drag(grab, rect, ppp) {
            return;
        }

        // A selected slice's inside, ahead of the art under it the press would
        // otherwise pass through to.
        if self.selected_slice_at(grab_world).is_some() {
            if !self.selection_locked() {
                self.drag = Drag::Move { anchor: world };
            }
            return;
        }

        // A click's `pick_at_pointer` chain, with a selected frame's whole box
        // ahead of the layers in it: a drag anywhere over a selected frame moves
        // the frame, not what it holds. Ctrl grabs nothing, so the drag draws a
        // marquee over the layers.
        let over = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
        let grabbed = (!over)
            .then(|| {
                self.frame_label_at(ui, grab, rect, ppp)
                    .or_else(|| self.selected_frame_at(grab_world))
                    .or_else(|| self.pick_leaf(grab_world))
                    .or_else(|| self.frame_edge_at(grab_world))
            })
            .flatten();
        match grabbed {
            Some(leaf) => {
                let top = self.pick_for_click(leaf, ui);
                if !self.session.selection.contains(top) {
                    if shift {
                        self.session.selection.add(top);
                    } else {
                        self.session.selection.set_one(top);
                    }
                }
                // A locked selection is not dragged; the press still selected.
                if self.selection_locked() {
                    return;
                }
                self.drag = Drag::Move { anchor: world };
            }
            None => {
                self.entered_group = None;
                self.drag = Drag::Marquee {
                    // The press, not where the drag was recognised.
                    origin: grab_world,
                    mode: MarqueeMode::from_modifiers(shift, ui.input(|i| i.modifiers.alt)),
                    base: Box::new(self.session.selection.clone()),
                    points: None,
                    lasso: self.lasso.then(|| vec![grab_world]),
                };
            }
        }
    }

    pub(super) fn update_drag(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        world: Point,
        shift: bool,
        alt: bool,
    ) {
        // Ahead of the match, which borrows the drag it reads.
        if matches!(self.drag, Drag::Gradient { .. }) {
            self.update_gradient_drag(world, shift);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.drag, Drag::Mesh { .. } | Drag::MeshPick { .. }) {
            self.update_mesh_drag(world, shift, alt);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.drag, Drag::EffectHandle { .. }) {
            self.update_handle_drag(world, shift);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.drag, Drag::WidthPoint { .. }) {
            self.update_width_drag(world, shift, alt);
            ui.ctx().request_repaint();
            return;
        }
        // The ghost follows the pointer in whole points, snapping as a moved
        // layer does; the chrome ghost is rebuilt from it next frame.
        if let Drag::OverlayAt { grab, from, .. } = self.drag {
            let (to, _) = self.snapped_overlay(from, grab, world, shift);
            if let Drag::OverlayAt { now, .. } = &mut self.drag {
                *now = to;
            }
            ui.ctx().request_repaint();
            return;
        }
        if let Drag::ProtoMark {
            mark, grab, from, ..
        } = self.drag
        {
            let alt = ui.input(|i| i.modifiers.alt);
            let (to, _) = self.moved_proto_mark(mark, grab, from, world, shift, alt);
            if let Drag::ProtoMark { now, .. } = &mut self.drag {
                *now = to;
            }
            ui.ctx().request_repaint();
            return;
        }
        match &self.drag {
            Drag::Pan => self.pan_by_drag(ui, resp),
            Drag::Move { anchor } => {
                let raw = world - *anchor;
                // Alt turns the move into a copy at any point in the drag; synced
                // first, since whether the originals are snap targets hangs on it.
                self.sync_alt_clone(alt);
                let (delta, _) = self.snapped_move(raw, shift);
                match &mut self.alt_clone {
                    Some(clone) => {
                        clone.delta = delta;
                        let tx = self.clone_tx(delta);
                        let leaving = !self.leaving_their_frames(delta).is_empty();
                        self.session.set_preview_escaping_ghosts(&tx, leaving);
                    }
                    None => {
                        if let Some(tx) = self.move_preview_tx(delta) {
                            let leaving = self.leaving_their_frames(delta);
                            self.session.set_preview_escaping(&tx, &leaving);
                        }
                    }
                }
            }
            Drag::Resize { target, handle } => {
                let (at, _) = self.snapped_resize(*target, *handle, world);
                let tx =
                    self.resize_tx(*target, *handle, at, self.resize_opts(*target, shift, alt));
                self.session.set_preview(&tx);
                // The Transform card's Scale field reads out the drag; its valve
                // fires only on the field's own engagement.
                if self.tool == Tool::Scale {
                    self.scale_pct = self.live_scale_pct().unwrap_or(100.0);
                }
            }
            Drag::LineEnd { id, which } => {
                let tx = self.line_end_tx(*id, *which, world, shift);
                self.session.set_preview(&tx);
            }
            Drag::RailOffset { id } => {
                let tx = self.rail_offset_tx(*id, world);
                self.session.set_preview(&tx);
            }
            // Modifiers are read every frame, so they can change mid-drag.
            Drag::Spacing { .. } => {
                if let Some((tx, ..)) = self.band_drag_tx(world, shift, alt) {
                    self.session.set_preview(&tx);
                }
            }
            Drag::LooseGap { .. } | Drag::LooseReorder { .. } => {
                if let Some((tx, _)) = self.loose_drag_tx(world, shift) {
                    self.session.set_preview(&tx);
                }
            }
            Drag::ShapeHandle { .. } => self.preview_shape_drag(world, shift),
            // `node_input` and `pen_input` run first and own their drags end to end.
            Drag::Points { .. }
            | Drag::Handle { .. }
            | Drag::Segment { .. }
            | Drag::PointBox { .. }
            | Drag::PointRotate { .. }
            | Drag::PenPoint { .. } => {}
            // Unsnapped to guides, since the pointer stands for an angle.
            Drag::Skew {
                target,
                handle,
                press,
                ..
            } => {
                let (target, handle, press) = (*target, *handle, *press);
                let (tx, lean) = self.skew_tx(target, handle, press, world, shift);
                self.session.set_preview(&tx);
                // Stored from the transaction's own computation so the drawn frame agrees.
                if let Drag::Skew { lean: slot, .. } = &mut self.drag {
                    *slot = lean;
                }
            }
            Drag::Rotate {
                target,
                pivot,
                start,
                ..
            } => {
                let (target, pivot, start) = (*target, *pivot, *start);
                let (tx, turn) = self.rotate_tx(target, pivot, start, world, shift);
                self.session.set_preview(&tx);
                if let Drag::Rotate { turn: slot, .. } = &mut self.drag {
                    *slot = turn;
                }
            }
            Drag::Create { .. } => {
                // The mid-draw keys act before the box is rebuilt from the gesture.
                self.reshape_create(ui, world);
                let Drag::Create { start, shape, .. } = &self.drag else {
                    return;
                };
                let (from, to) = self.create_box(*shape, *start, world, shift, alt);
                if let Some(tx) = self.create_tx(from, to) {
                    self.session.set_preview(&tx);
                }
            }
            // Selects as it goes, so the layers it takes light up under it.
            Drag::Marquee { .. } => {
                self.extend_lasso(world);
                let Drag::Marquee {
                    origin,
                    mode,
                    base,
                    lasso,
                    ..
                } = &self.drag
                else {
                    return;
                };
                let (origin, mode, base, lasso) = (*origin, *mode, base.clone(), lasso.clone());
                self.apply_marquee(origin, world, mode, &base, lasso.as_deref());
            }
            // Guide and crop drags are owned by `guide_input`/`image_edit_input`;
            // a pivot drag has nothing to preview through the renderer; a gradient's
            // returned above, and so did a ramp's and a width handle's.
            Drag::Gradient { .. }
            | Drag::Mesh { .. }
            | Drag::MeshPick { .. }
            | Drag::EffectHandle { .. }
            | Drag::WidthPoint { .. }
            | Drag::CropPan { .. }
            | Drag::CropResize { .. }
            | Drag::Pivot { .. }
            | Drag::Link { .. }
            | Drag::OverlayAt { .. }
            | Drag::ProtoMark { .. }
            | Drag::Guide(_)
            | Drag::TextSelect
            | Drag::None => {}
        }
        ui.ctx().request_repaint();
    }

    pub(super) fn finish_drag(&mut self, world: Option<Point>, shift: bool, alt: bool) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        // Only a cancel unwinds the auto-scroll.
        self.autopan_total = Vec2::ZERO;
        let Some(world) = world else {
            self.alt_clone = None;
            self.session.clear_preview();
            return;
        };
        match drag {
            Drag::Move { anchor } => {
                let raw = world - anchor;
                if raw.hypot() > 1e-4 {
                    self.sync_alt_clone(alt);
                    let (delta, _) = self.snapped_move(raw, shift);
                    // Built with the drag back in place: whether an in-flow item
                    // leaves its layout is read off the drag's pointer (`move_pointer`).
                    self.drag = Drag::Move { anchor };
                    let built = match &self.alt_clone {
                        Some(_) => self.clone_tx(delta),
                        None => self.move_tx(delta),
                    };
                    self.drag = Drag::None;
                    match &self.alt_clone {
                        Some(clone) => {
                            let roots: Vec<NodeId> = clone.copies.iter().map(|c| c.root).collect();
                            let tx = built;
                            self.session.name_step("Duplicate", icon::COPY_SIMPLE);
                            if self.session.commit(tx) {
                                // The copy is what stays selected.
                                self.session.selection.set(roots);
                            }
                        }
                        None => {
                            // Asked before the commit, so a refused drop says why.
                            let refused_set = self.drops_into_a_set_of_another_kind(delta);
                            self.session.name_step("Move", icon::ARROWS_OUT_CARDINAL);
                            if self.session.commit(built)
                                && let Some(why) = refused_set
                            {
                                self.session.info(why);
                            }
                        }
                    }
                }
                self.alt_clone = None;
            }
            Drag::Resize { target, handle } => {
                let (at, _) = self.snapped_resize(target, handle, world);
                let tx = self.resize_tx(target, handle, at, self.resize_opts(target, shift, alt));
                // The Scale tool's drag is a scale, as its row's is, which
                // *Transform again* learns by the name.
                match self.tool {
                    Tool::Scale => self.session.name_step("Scale", icon::RESIZE),
                    _ => self.session.name_step("Resize", icon::ARROWS_OUT),
                }
                self.session.commit(tx);
            }
            Drag::LineEnd { id, which } => {
                let tx = self.line_end_tx(id, which, world, shift);
                self.session.name_step("Resize", icon::ARROWS_OUT);
                self.session.commit(tx);
            }
            Drag::RailOffset { id } => {
                let tx = self.rail_offset_tx(id, world);
                self.session.name_step("Path offset", icon::TEXT_T);
                self.session.commit(tx);
            }
            Drag::Gradient {
                id,
                slot,
                grab,
                from,
            } => self.finish_gradient_drag(id, slot, grab, &from, world, shift),
            Drag::Mesh {
                id,
                slot,
                grab,
                from,
                press,
            } => self.finish_mesh_drag(id, slot, grab, &from, press, world, (shift, alt)),
            Drag::MeshPick { origin } => self.finish_mesh_pick(origin, world),
            Drag::EffectHandle {
                id,
                index,
                grab,
                from,
                press,
            } => self.finish_handle_drag((id, index, grab), (&from, press), world, shift),
            Drag::WidthPoint {
                id,
                index,
                grab,
                from,
            } => self.finish_width_drag((id, index, grab), &from, world, (shift, alt)),
            // A release where every slot already draws the value commits nothing,
            // compared against the drawn value so a bound slot is right.
            drag @ Drag::Spacing { id, band, .. } => {
                self.drag = drag;
                let built = self.band_drag_tx(world, shift, alt);
                self.drag = Drag::None;
                let drawn = self.session.doc.resolved_display(id).map(|d| d.spacing());
                match built {
                    Some((tx, value, slots))
                        if !drawn.is_some_and(|s| slots.iter().all(|i| s[*i] == value)) =>
                    {
                        let cut = self.band_drag_cut(&tx);
                        let label = match band {
                            crate::spacing::BandKind::Padding(_) => "Padding",
                            _ => "Gap",
                        };
                        self.session
                            .name_step(label, icon::ARROWS_OUT_LINE_HORIZONTAL);
                        if self.session.commit(tx) && !cut.is_empty() {
                            let (styles, mut vars) = self.session.last_detached().clone();
                            vars.extend(cut);
                            vars.sort();
                            vars.dedup();
                            if let Some(said) = crate::session::said_detached(styles, vars) {
                                self.session.info(said);
                            }
                        }
                    }
                    _ => self.session.clear_preview(),
                }
            }
            drag @ (Drag::LooseGap { .. } | Drag::LooseReorder { .. }) => {
                self.drag = drag;
                self.finish_loose_drag(world, shift);
            }
            drag @ Drag::ShapeHandle { .. } => {
                self.drag = drag;
                self.finish_shape_drag(world, shift);
            }
            // `node_input` commits its own release; `pen_input` ends its own.
            Drag::Points { .. }
            | Drag::Handle { .. }
            | Drag::Segment { .. }
            | Drag::PointBox { .. }
            | Drag::PointRotate { .. }
            | Drag::PenPoint { .. } => {}
            Drag::Skew {
                target,
                handle,
                press,
                ..
            } => {
                let (tx, lean) = self.skew_tx(target, handle, press, world, shift);
                self.session.name_step("Skew", icon::SKEW);
                let before = self.session.selection_turn_state();
                if self.session.commit(tx) && matches!(target, Target::Selection) {
                    // A set has no stored frame; keep its lean on the selection.
                    let was = self.session.selection.frame();
                    self.session.selection.set_frame(lean * was);
                    self.session.note_selection_turn(before);
                }
            }
            Drag::Rotate {
                target,
                pivot,
                start,
                ..
            } => {
                let (tx, turn) = self.rotate_tx(target, pivot, start, world, shift);
                self.session.name_step("Rotate", icon::ROTATION);
                let before = self.session.selection_turn_state();
                if self.session.commit(tx) && matches!(target, Target::Selection) {
                    let was = self.session.selection.frame();
                    self.session.selection.set_frame(turn * was);
                    self.session.note_selection_turn(before);
                }
            }
            Drag::Create {
                id, start, shape, ..
            } => {
                let screen_len = (world - start).hypot() * self.points_per_world();
                if screen_len > MIN_CREATE_PX {
                    // `create_tx` reads the still-live gesture, so restore it.
                    self.drag = drag_create_again(&drag, id, start);
                    let (from, to) = self.create_box(shape, start, world, shift, alt);
                    self.commit_create(id, shape, from, to);
                } else if shape == Tool::Text {
                    // An out-and-back drag is a click, and for text that still plants
                    // a caret (a shape abandons it); egui's drag threshold exceeds
                    // `MIN_CREATE_PX`, so only a return to the origin gets here.
                    self.drag = Drag::None;
                    self.begin_text(start);
                } else if shape == Tool::Image {
                    self.drag = Drag::None;
                    self.place_image_at(start);
                }
            }
            Drag::Marquee {
                origin,
                mode,
                base,
                lasso,
                ..
            } => self.apply_marquee(origin, world, mode, &base, lasso.as_deref()),
            // `pivot_at` answers `None` back at the centre, which clears the field.
            Drag::Pivot {
                target: Target::Layer(id),
            } => {
                let pivot = self.pivot_at(id, world);
                if self.session.doc.get(id).is_some_and(|n| n.pivot() != pivot) {
                    self.session
                        .name_step("Move origin", icon::CROSSHAIR_SIMPLE);
                    self.session
                        .commit(Transaction(vec![Operation::SetPivot { id, pivot }]));
                }
            }
            // A set's origin is the session's, as its frame is: no history step.
            Drag::Pivot {
                target: Target::Selection,
            } => {
                let f = self.set_pivot_at(world);
                self.session.selection.set_pivot(f);
            }
            Drag::Link { from, .. } => self.drop_link(from, world),
            Drag::OverlayAt { action, now, .. } => self.drop_overlay(action, now),
            Drag::ProtoMark { mark, now, .. } => self.drop_proto_mark(mark, now),
            // Guide and crop releases are finished by their own input paths.
            Drag::CropPan { .. }
            | Drag::CropResize { .. }
            | Drag::Guide(_)
            | Drag::Pan
            | Drag::TextSelect
            | Drag::None => {}
        }
        self.session.clear_preview();
    }

    /// Prepare the copy an Alt-drag will carry, or throw it away when Alt is
    /// released. The capture runs on the edge; ids are minted once, so every
    /// [`Self::clone_tx`] — each preview frame and the commit — is the same copy (§6.2).
    pub(super) fn sync_alt_clone(&mut self, alt: bool) {
        if !alt {
            self.alt_clone = None;
            return;
        }
        if self.alt_clone.is_some() {
            return;
        }
        let doc = &self.session.doc;
        let mut copies = Vec::new();
        for source in build::outermost(doc, self.session.selection.ids()) {
            let Some(template) = doc.capture_subtree(source) else {
                continue;
            };
            let Some(parent) = doc.get(source).and_then(|n| n.parent()) else {
                continue;
            };
            let Some((mut nodes, root)) =
                mastik_core::remap_subtree(&template, &mut self.session.ids)
            else {
                continue;
            };
            // As duplicate and paste settle a copy: a main's lands as its instance.
            let instance = mastik_core::component::settle_copy(
                doc,
                &template,
                &mut nodes,
                mastik_core::component::MainCopy::Instance,
            );
            copies.push(ClonedSubtree {
                source,
                parent,
                nodes,
                root,
                instance,
            });
        }
        self.alt_clone = (!copies.is_empty()).then_some(AltClone {
            copies,
            delta: Vec2::ZERO,
        });
    }

    /// The transaction that drops the prepared copy `delta` from its original.
    /// The copy lands in the frame the move's rule picks ([`Self::move_destination`]),
    /// just above its original among its siblings, appended otherwise; the ghost
    /// previews in the same slot (`render::Ghost::index`).
    pub(super) fn clone_tx(&self, delta: Vec2) -> Transaction {
        let Some(clone) = &self.alt_clone else {
            return Transaction::default();
        };
        let res = &self.session.resolved;
        let moved = Affine::translate(delta);
        // The indices already inserted at, per parent — not a count: the selection
        // is in pick order, so an earlier insert may land above this one.
        let mut done: Vec<(NodeId, Vec<usize>)> = Vec::new();
        let mut ops = Vec::new();
        // Copies in one transaction cannot see each other's names yet.
        let mut names = build::CopyNames::default();

        for copy in &clone.copies {
            let Some(old_world) = res.world_transform(copy.source) else {
                continue;
            };
            let parent = self
                .move_destination(copy.source, delta)
                .unwrap_or(copy.parent);
            // Just above the original among its siblings; appended in another frame.
            let above = (parent == copy.parent)
                .then(|| {
                    self.session
                        .doc
                        .get(parent)?
                        .children()
                        .iter()
                        .position(|c| *c == copy.source)
                        .map(|i| i + 1)
                })
                .flatten();
            let base_index = above.unwrap_or_else(|| self.child_count(parent));
            let at = match done.iter_mut().find(|(p, _)| *p == parent) {
                Some((_, seen)) => seen,
                None => {
                    done.push((parent, Vec::new()));
                    &mut done.last_mut().expect("just pushed").1
                }
            };
            let shift = at.iter().filter(|i| **i <= base_index).count();
            at.push(base_index);
            ops.push(Operation::InsertSubtree {
                nodes: copy.nodes.clone(),
                parent,
                index: base_index + shift,
            });
            // Through the destination's world transform, which differs once the
            // copy crosses into a frame.
            let to_world = res.world_transform(parent).unwrap_or(Affine::IDENTITY);
            ops.push(Operation::SetTransform {
                id: copy.root,
                transform: to_world.inverse() * moved * old_world,
            });
            if copy.instance {
                continue;
            }
            let was_called = copy
                .nodes
                .iter()
                .find(|n| n.id() == copy.root)
                .map(|n| n.name().to_string())
                .unwrap_or_default();
            ops.extend(names.rename(&self.session.doc, parent, copy.root, &was_called));
        }
        Transaction(ops)
    }

    /// Where `id` would land if the move committed now: `Some(parent)` when the
    /// move changes its parent, `None` when it stays where it is.
    ///
    /// An in-flow item stays while the pointer is inside its container (or, if
    /// pressed on an overflowing part, while its box still meets it) unless a
    /// frame inside the container covers most of its box; any other layer goes to
    /// the frame covering most of its moved box. Only children of the root or a
    /// frame hop, and a layer in a frame inside a group only between that group's
    /// frames. Shared with [`Self::draw_frame_drop_outline`].
    pub(super) fn move_destination(&self, id: NodeId, delta: Vec2) -> Option<NodeId> {
        let doc = &self.session.doc;
        let root = self.session.page;
        let node = doc.get(id)?;
        let parent = node.parent();

        // A layer inside a group stays in it; children of the root or a frame,
        // frames included, may hop.
        let can_hop = parent.is_some_and(|p| {
            p == root
                || matches!(
                    doc.get(p).map(|n| n.kind()),
                    Some(NodeKind::Artboard { .. })
                )
        });
        if !can_hop {
            return None;
        }
        // Where it is drawn: in Motion mode a posed layer lands from the playhead's place.
        let landed = self.session.playhead_bounds(id)? + delta;
        // An in-flow item leaves its layout only when the pointer does: its box
        // may overflow the frame, while the pointer is shared by a block's items.
        if build::is_flex_item(doc, id)
            && let Some(p) = parent
        {
            // A frame inside the item's own container takes it by the half-area
            // rule first, since the pointer over it is always "in the container".
            if let Some(nested) = self
                .frame_covering_except(landed, id)
                .filter(|d| *d != p)
                .filter(|d| mastik_core::is_within(doc, *d, p))
            {
                return Some(nested);
            }
            if self.pointer_in(p, self.move_pointer(id, delta)?) {
                return None;
            }
            let pressed_in = self.pointer_in(p, self.move_pointer(id, Vec2::ZERO)?);
            if !pressed_in && self.box_meets(p, landed) {
                return None;
            }
        }
        if let Some(fence) = group_fence(doc, id) {
            let moving = self.moving_with(id);
            let destination = self.with_frames(|i| {
                // Never the moved layer, one moving with it, or a frame inside either.
                let inside: Vec<(NodeId, KRect)> = i
                    .boxes
                    .iter()
                    .filter(|(f, _)| mastik_core::is_within(doc, *f, fence))
                    .filter(|(f, _)| !within_moving(doc, *f, &moving))
                    .copied()
                    .collect();
                self.covering_that_holds(landed, id, inside, i.components)
            })?;
            return (Some(destination) != parent).then_some(destination);
        }
        // A frame cannot land in itself or its descendants (`Reparent` refuses the cycle).
        let destination = self.frame_covering_except(landed, id).unwrap_or(root);
        (Some(destination) != parent).then_some(destination)
    }

    /// Where the pointer is in world space for a move of `id` by `delta`: the
    /// drag's anchor carried by the delta, else (no drag, as a test asks) the
    /// middle of `id`'s box carried the same way.
    fn move_pointer(&self, id: NodeId, delta: Vec2) -> Option<Point> {
        match self.drag {
            Drag::Move { anchor } => Some(anchor + delta),
            _ => Some(self.session.resolved.world_bounds(id)?.center() + delta),
        }
    }

    /// Whether world point `at` is inside container `id`'s own box through its
    /// world transform, so a rotated container answers for its turned box.
    pub(super) fn pointer_in(&self, id: NodeId, at: Point) -> bool {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let (Some(local), Some(world)) = (
            mastik_core::local_box(doc, res, id),
            res.world_transform(id),
        ) else {
            return false;
        };
        local.contains(world.inverse() * at)
    }

    /// Whether the world rectangle `r` meets container `id`'s own box through its
    /// world transform — [`Self::pointer_in`]'s twin for a box.
    ///
    /// Separating axes over the rectangle's two and the quad's two edge
    /// directions; open intervals, so a box that only touches an edge misses.
    pub(super) fn box_meets(&self, id: NodeId, r: KRect) -> bool {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let (Some(local), Some(world)) = (
            mastik_core::local_box(doc, res, id),
            res.world_transform(id),
        ) else {
            return false;
        };
        let corners = |b: KRect| {
            [
                Point::new(b.x0, b.y0),
                Point::new(b.x1, b.y0),
                Point::new(b.x1, b.y1),
                Point::new(b.x0, b.y1),
            ]
        };
        let quad = corners(local).map(|p| world * p);
        let rect = corners(r);
        let axes = [
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            quad[1] - quad[0],
            quad[3] - quad[0],
        ];
        axes.iter().all(|axis| {
            if axis.hypot2() == 0.0 {
                return true;
            }
            let span = |pts: &[Point; 4]| {
                pts.iter()
                    .map(|p| p.to_vec2().dot(*axis))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                        (lo.min(v), hi.max(v))
                    })
            };
            let ((a0, a1), (b0, b1)) = (span(&quad), span(&rect));
            a0 < b1 && b0 < a1
        })
    }

    /// Which of the moving layers this `delta` would take out of their frame —
    /// the ones the preview draws unclipped. Asked through
    /// [`Self::move_destination`], the release's own question.
    pub(super) fn leaving_their_frames(&self, delta: Vec2) -> Vec<NodeId> {
        build::outermost(&self.session.doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| self.move_destination(*id, delta).is_some())
            .collect()
    }

    /// Whether moving the selection by `delta` is a **reorder in a flex
    /// container** rather than a move — and if so, which item and the `Reorder` it
    /// asks for (`None` inside: it lands where it was).
    ///
    /// One selected in-flow layer the move does not take out of its parent. In a
    /// grid the drop writes lines instead (`build::layout_drop` answers for both).
    /// Several layers are [`Self::flex_block_reorder_of`]'s.
    pub(super) fn flex_reorder_of(&self, delta: Vec2) -> Option<(NodeId, Option<Operation>)> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let [id] = build::outermost(doc, self.session.selection.ids())[..] else {
            return None;
        };
        if !build::is_flex_item(doc, id) || self.move_destination(id, delta).is_some() {
            return None;
        }
        Some((id, build::layout_drop(doc, res, id, delta)))
    }

    /// [`Self::flex_reorder_of`] for **several** layers: when every one is an
    /// in-flow item of the same container and none leaves it, the move drops the
    /// block (`build::layout_drop_many`'s ops, empty when it lands where it was).
    fn flex_block_reorder_of(&self, delta: Vec2) -> Option<Vec<Operation>> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let ids = build::outermost(doc, self.session.selection.ids());
        if ids.len() < 2
            || ids
                .iter()
                .any(|id| self.move_destination(*id, delta).is_some())
        {
            return None;
        }
        build::layout_drop_many(doc, res, &ids, delta)
    }

    /// The transaction a move of the selection by `delta` **previews** — what
    /// [`Self::move_tx`] commits, drawn the way a drag has to be drawn.
    ///
    /// `build::move_by_world`'s translation for every selected layer, so the
    /// dragged layer stays under the hand; one in-flow item, or several of one
    /// container, also gain the reorder or grid lines the release commits, and any
    /// other selection drops the translation of every item that keeps its slot
    /// ([`Self::stays_in_flow`]).
    pub(super) fn move_preview_tx(&self, delta: Vec2) -> Option<Transaction> {
        let mut tx = build::move_by_world(
            &self.session.doc,
            &self.session.resolved,
            self.session.selection.ids(),
            delta,
        )
        .ok()?;
        match self.flex_reorder_of(delta) {
            Some((_, Some(reorder))) => tx.0.push(reorder),
            Some((_, None)) => {}
            None => match self.flex_block_reorder_of(delta) {
                Some(reorders) => tx.0.extend(reorders),
                None => tx.0.retain(|op| match op {
                    Operation::SetTransform { id, .. } => !self.stays_in_flow(*id, delta),
                    _ => true,
                }),
            },
        }
        Some(tx)
    }

    /// Whether `id`, moved by `delta` as one of several, **keeps its slot in its
    /// container's flow** — an in-flow flex item the move does not take out of its
    /// parent. Commit and preview both ask it.
    fn stays_in_flow(&self, id: NodeId, delta: Vec2) -> bool {
        build::is_flex_item(&self.session.doc, id) && self.move_destination(id, delta).is_none()
    }

    /// The transaction that finishes a move: the translation, plus any change
    /// of frame the move implies ([`Self::move_destination`]), as one undo step.
    /// Built by hand because a reparent projects the new transform through the
    /// destination's world transform, not the current parent's.
    pub(super) fn move_tx(&self, delta: Vec2) -> Transaction {
        // An in-flow item commits only its reorder (or grid lines): a stored
        // translation would be invisible until the layout is removed.
        if let Some((_, reorder)) = self.flex_reorder_of(delta) {
            return Transaction(reorder.into_iter().collect());
        }
        if let Some(reorders) = self.flex_block_reorder_of(delta) {
            return Transaction(reorders);
        }
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let moved = Affine::translate(delta);
        // Net change to each parent's child count: a `Reparent` index is validated
        // against the list as it stands when the op runs.
        let mut net: Vec<(NodeId, isize)> = Vec::new();
        let mut ops = Vec::new();

        for id in build::outermost(doc, self.session.selection.ids()) {
            let Some(node) = doc.get(id) else { continue };
            let Some(old_world) = res.world_transform(id) else {
                continue;
            };
            let new_world = moved * old_world;
            let parent = node.parent();

            match self.move_destination(id, delta) {
                Some(to) => {
                    let mut bump =
                        |p: NodeId, by: isize| match net.iter_mut().find(|(q, _)| *q == p) {
                            Some((_, n)) => {
                                let before = *n;
                                *n += by;
                                before
                            }
                            None => {
                                net.push((p, by));
                                0
                            }
                        };
                    let shift = bump(to, 1);
                    if let Some(from) = parent {
                        bump(from, -1);
                    }
                    let index = (self.child_count(to) as isize + shift).max(0) as usize;
                    let to_world = res.world_transform(to).unwrap_or(Affine::IDENTITY);
                    ops.push(Operation::Reparent {
                        id,
                        new_parent: to,
                        index,
                    });
                    ops.push(Operation::SetTransform {
                        id,
                        transform: to_world.inverse() * new_world,
                    });
                }
                None if self.stays_in_flow(id, delta) => {}
                None => ops.push(Operation::SetTransform {
                    id,
                    transform: build::local_for_world(doc, res, id, new_world),
                }),
            }
        }
        Transaction(ops)
    }

    /// The frame that owns `bounds` for a move of `moved`, out of the document's
    /// artboards but those moving with it ([`Self::moving_with`]) and anything
    /// inside them. Excluded before the topmost is chosen: a moved frame lies
    /// over its own moved box, and the frame under it must still be a candidate.
    fn frame_covering_except(&self, bounds: KRect, moved: NodeId) -> Option<NodeId> {
        let doc = &self.session.doc;
        let moving = self.moving_with(moved);
        self.with_frames(|i| {
            let others: Vec<(NodeId, KRect)> = i
                .boxes
                .iter()
                .filter(|(f, _)| !within_moving(doc, *f, &moving))
                .copied()
                .collect();
            self.covering_that_holds(bounds, moved, others, i.components)
        })
    }

    /// [`frame_covering`] over `candidates`, skipping a frame the component rules
    /// (`Self::holds`) would refuse `moved` in, so the frame underneath is still a
    /// candidate. Skipped in a document with no components ([`FrameIndex`]'s `components`).
    ///
    /// [`FrameIndex`]: crate::app::FrameIndex
    fn covering_that_holds(
        &self,
        bounds: KRect,
        moved: NodeId,
        mut candidates: Vec<(NodeId, KRect)>,
        components: bool,
    ) -> Option<NodeId> {
        loop {
            let f = frame_covering(bounds, &candidates)?;
            if !components || self.holds(f, moved) {
                return Some(f);
            }
            candidates.retain(|(g, _)| *g != f);
        }
    }

    /// Whether frame `f` may hold `moved` dropped into it by this move:
    /// `component::can_hold`, and for a main entering a component set, the set
    /// taking every main moving with it (`variant::takes_together`). An Alt-drag
    /// of a main lands an instance of it, which is asked as one.
    fn holds(&self, f: NodeId, moved: NodeId) -> bool {
        let instance_copy = self
            .alt_clone
            .as_ref()
            .is_some_and(|c| c.copies.iter().any(|k| k.source == moved && k.instance));
        if instance_copy {
            return mastik_core::component::can_hold_instance_of(&self.session.doc, f, moved);
        }
        mastik_core::component::can_hold(&self.session.doc, f, moved)
            && self.set_takes_moving(f, moved)
    }

    /// [`Self::holds`]'s second half: `true` unless `moved` is a main entering
    /// the set `f` beside mains of another kind, or of a kind other than the set's.
    /// An Alt-drag asks `moved` alone ([`Self::moving_with`]): its copies are instances.
    fn set_takes_moving(&self, f: NodeId, moved: NodeId) -> bool {
        let doc = &self.session.doc;
        if !mastik_core::variant::is_set(doc, f)
            || !doc
                .get(moved)
                .is_some_and(|n| n.component() && n.parent() != Some(f))
        {
            return true;
        }
        let moving: Vec<NodeId> = self.moving_with(moved).into_iter().collect();
        mastik_core::variant::takes_together(doc, f, &moving)
    }

    /// Whether a move of the selection by `delta` drops a main over a component
    /// set of another kind, which [`Self::covering_that_holds`] passed over — the
    /// one refusal the release explains. Answers the message: [`SET_OF_ANOTHER_KIND`]
    /// for a main of a kind the set's variants are not, [`SET_OF_MIXED_KINDS`] for
    /// mains of two kinds moving into it together (an empty set fits either alone).
    pub(super) fn drops_into_a_set_of_another_kind(&self, delta: Vec2) -> Option<&'static str> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        build::outermost(doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| doc.get(*id).is_some_and(|n| n.component()))
            .find_map(|id| {
                let landed = res.world_bounds(id).map(|b| b + delta)?;
                let moving = self.moving_with(id);
                let mut candidates: Vec<(NodeId, KRect)> = self.with_frames(|i| {
                    i.boxes
                        .iter()
                        .filter(|(f, _)| !within_moving(doc, *f, &moving))
                        .copied()
                        .collect()
                });
                let kind = doc.get(id).expect("filtered on it").kind();
                // The frames `covering_that_holds` passed over, topmost first.
                while let Some(f) = frame_covering(landed, &candidates) {
                    if self.holds(f, id) {
                        return None;
                    }
                    if mastik_core::variant::is_set(doc, f) {
                        if !mastik_core::variant::fits_set(doc, f, kind, Some(id)) {
                            return Some(SET_OF_ANOTHER_KIND);
                        }
                        if !self.set_takes_moving(f, id) {
                            return Some(SET_OF_MIXED_KINDS);
                        }
                    }
                    candidates.retain(|(g, _)| *g != f);
                }
                None
            })
    }

    /// The layers that move with `id` in a move of it — none of them, nor anything
    /// inside them, can be the frame it lands in. `id` and the selection's
    /// outermost roots for a plain move; `id` alone for an Alt-drag. A hash set so
    /// [`within_moving`] needs one walk up per candidate frame.
    fn moving_with(&self, id: NodeId) -> std::collections::HashSet<NodeId> {
        let mut moving = std::collections::HashSet::from([id]);
        if self.alt_clone.is_none() {
            moving.extend(build::outermost(
                &self.session.doc,
                self.session.selection.ids(),
            ));
        }
        moving
    }

    /// The snapped pointer position for a resize, and the lines explaining it.
    /// Snapping the pointer rather than the box keeps the anchored edge still
    /// ([`snap::snap_point`]); the ratio constraint is applied after the snap.
    pub(super) fn snapped_resize(
        &self,
        target: Target,
        handle: Handle,
        world: Point,
    ) -> (Point, Vec<snap::Guide>) {
        let moving: Vec<NodeId> = match target {
            Target::Layer(id) => vec![id],
            Target::Selection => self.session.selection.ids().to_vec(),
        };
        let axes = self.resize_axes(target, handle);
        let result = snap::snap_point(world, axes, &self.snapping(&moving));
        (result.at, result.guides)
    }

    /// Which world axes a resize handle travels along: [`Handle::outward`] mapped
    /// through the box's world transform, so a rotated side snaps on both axes.
    /// Axes it does not travel along are left alone, or the anchored edge would
    /// shift. A multi-selection uses [`Self::selection_frame`].
    pub(super) fn resize_axes(&self, target: Target, handle: Handle) -> (bool, bool) {
        /// Well inside 1/√2, so a 45° edge claims both axes rather than neither.
        const AXIS: f64 = 0.3;
        let (ox, oy) = handle.outward();
        let world = match target {
            Target::Selection => self.selection_frame(),
            Target::Layer(id) => match self.session.preview_world_transform(id) {
                Some(w) => w,
                None => return (ox != 0.0, oy != 0.0),
            },
        };
        let out = world * Point::new(ox, oy) - world * Point::ZERO;
        if out.hypot() < 1e-9 {
            return (ox != 0.0, oy != 0.0);
        }
        let out = out.normalize();
        (out.x.abs() > AXIS, out.y.abs() > AXIS)
    }

    /// Whether a resize of `id` should hold its aspect ratio: Shift XOR the
    /// proportion lock, so Shift frees a locked layer. A multi-selection is locked
    /// only when every member is. The Scale tool counts as locked, since one
    /// stroke width has no answer for two factors ([`tools::Scaling`]).
    fn keep_ratio(&self, target: Target, shift: bool) -> bool {
        let doc = &self.session.doc;
        let locked = self.tool == Tool::Scale
            || match target {
                Target::Layer(id) => tools::proportions_locked(doc, &[id]),
                Target::Selection => tools::proportions_locked(doc, self.session.selection.ids()),
            };
        locked != shift
    }

    /// The terms of a handle drag: the ratio lock, Alt, and what the active tool
    /// says it means — the whole difference between Select and Scale.
    pub(super) fn resize_opts(&self, target: Target, shift: bool, alt: bool) -> tools::Resize {
        tools::Resize {
            keep_ratio: self.keep_ratio(target, shift),
            symmetric: alt,
            scaling: self.tool.scaling(),
        }
    }

    /// How far a resize in flight has scaled the selection, as a percentage, for
    /// the Transform card's Scale field. The previewed box against the committed
    /// one, as the geometric mean of the two factors (as `Scaling::scalar`); an
    /// axis with no extent contributes 1.
    pub(crate) fn live_scale_pct(&self) -> Option<f64> {
        let (roots, before) = self.selection_union()?;
        let after = roots
            .iter()
            .filter_map(|id| self.session.preview_world_bounds(*id))
            .reduce(|a, b| a.union(b))?;
        let ratio = |a: f64, b: f64| if b.abs() < 1e-9 { 1.0 } else { a / b };
        let (sx, sy) = (
            ratio(after.width(), before.width()),
            ratio(after.height(), before.height()),
        );
        Some((sx * sy).abs().sqrt() * 100.0)
    }

    /// The resize transaction for whatever kind of node is being dragged: a
    /// geometry edit on a shape, a recursive scale on a container, each outermost
    /// member about the drawn box for a multi-selection. `opts.symmetric` is Alt
    /// (grow about the centre).
    pub(super) fn resize_tx(
        &self,
        target: Target,
        handle: Handle,
        world: Point,
        opts: tools::Resize,
    ) -> Transaction {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let id = match target {
            Target::Layer(id) => id,
            Target::Selection => {
                // The committed tree, not the gesture's preview (scaling a box
                // being scaled compounds), posed by the playhead as the chrome
                // draws it, the moves carried back onto the committed layers.
                return self.session.as_drawn(|doc, res| {
                    let roots = build::outermost(doc, self.session.selection.ids());
                    match self.session.selection_resize_box_in(doc, res) {
                        Some(sel) => {
                            tools::resize_selection(doc, res, &roots, sel, handle, world, opts)
                        }
                        None => Transaction(Vec::new()),
                    }
                });
            }
        };
        // A handle stands on the box the playhead draws; the resize reads the
        // committed box, so the pointer is carried back onto it.
        let world = self.session.unposed_point(id, world);
        tools::resize_layer(doc, res, id, handle, world, opts)
    }

    /// Lean the dragged side, holding the one facing it still.
    ///
    /// A skew always goes into the transform: a shape or group leans on its own
    /// local box, a multi-selection about the upright union as one parallelogram.
    pub(super) fn skew_tx(
        &self,
        target: Target,
        handle: Handle,
        press: Point,
        world: Point,
        snap_to_steps: bool,
    ) -> (Transaction, Affine) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let drag = tools::SideDrag { press, at: world };
        match target {
            Target::Layer(id) => match mastik_core::local_box(doc, res, id) {
                Some(local) => (
                    tools::skew_to_handle(doc, res, id, local, handle, drag, snap_to_steps),
                    Affine::IDENTITY,
                ),
                None => (Transaction(Vec::new()), Affine::IDENTITY),
            },
            Target::Selection => {
                let roots = build::outermost(doc, self.session.selection.ids());
                let Some(union) = roots
                    .iter()
                    .filter_map(|id| res.world_bounds(*id))
                    .reduce(|a, b| a.union(b))
                else {
                    return (Transaction(Vec::new()), Affine::IDENTITY);
                };
                // One shear for the shapes and the frame drawn round them.
                let Some(shear) = tools::side_shear(union, handle, drag, snap_to_steps) else {
                    return (Transaction(Vec::new()), Affine::IDENTITY);
                };
                (tools::skew_selection(doc, res, &roots, shear), shear)
            }
        }
    }

    /// A multi-selection turns about the shared pivot the handles were built from
    /// (its placed origin, else its box's centre), so the set holds its arrangement.
    pub(super) fn rotate_tx(
        &self,
        target: Target,
        pivot: Point,
        start: f64,
        world: Point,
        snap_to_steps: bool,
    ) -> (Transaction, Affine) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let v = world - pivot;
        let mut angle = v.y.atan2(v.x) - start;
        if snap_to_steps {
            angle = (angle / ROTATE_SNAP).round() * ROTATE_SNAP;
        }
        match target {
            Target::Layer(id) => (
                tools::rotate_node(doc, res, id, pivot, angle),
                Affine::IDENTITY,
            ),
            Target::Selection => {
                let roots = build::outermost(doc, self.session.selection.ids());
                (
                    tools::rotate_selection(doc, res, &roots, pivot, angle),
                    tools::turn_about(pivot, angle),
                )
            }
        }
    }

    /// Selects by the band from `origin` to `end`, or by the `lasso` loop when the
    /// marquee is one, applied by `mode` to `base`, the selection the marquee
    /// started from. Leaves the selection untouched when the answer is what it
    /// already holds, and gives `base` back whole (key layer included) when the
    /// band changes nothing. A Shift or Alt band keeps `base`'s key while it is
    /// still selected.
    pub(crate) fn apply_marquee(
        &mut self,
        origin: Point,
        end: Point,
        mode: MarqueeMode,
        base: &crate::session::Selection,
        lasso: Option<&[Point]>,
    ) {
        let area = KRect::new(
            origin.x.min(end.x),
            origin.y.min(end.y),
            origin.x.max(end.x),
            origin.y.max(end.y),
        );
        // Half a screen pt: finer than the loop's own sampling.
        let flatness = 0.5 / self.points_per_world();
        // A marquee picks frame contents, not the frames, plus loose layers; a
        // plain band's page frame held whole is picked itself, in place of its
        // contents. A Shift or Alt band acts on the contents, so it can still
        // toggle or take off layers selected inside the frame, except on a
        // frame held whole that is selected itself: that frame is what it
        // toggles or takes off, never its layers beside it.
        let mut whole = self.frames_held_whole(area, lasso);
        if mode != MarqueeMode::Replace {
            whole.retain(|f| base.contains(*f));
        }
        let mut picked = whole.clone();
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        for child in self.marquee_candidates() {
            if doc
                .get(child)
                .and_then(|n| n.parent())
                .is_some_and(|p| whole.contains(&p))
            {
                continue;
            }
            // What a clipping frame hides is not there to take: the layer's
            // bounds are cut to the clip first.
            let clip = mastik_core::clip_box(doc, res, child);
            let shown_bounds = res.world_bounds(child).and_then(|b| match clip {
                Some(c) if overlaps(b, c) => Some(b.intersect(c)),
                Some(_) => None,
                None => Some(b),
            });
            // A box takes a layer by its bounds, a lasso by its shape, which a
            // clip narrows only to its box's reach.
            let inside = match lasso {
                Some(trail) => {
                    let reach = trail.iter().fold(None::<KRect>, |r, &p| {
                        Some(r.map_or(KRect::from_points(p, p), |r| r.union_pt(p)))
                    });
                    shown_bounds.zip(reach).is_some_and(|(b, r)| overlaps(b, r))
                        && mastik_core::touches_loop(res, doc, child, trail, flatness)
                }
                None => shown_bounds.is_some_and(|b| overlaps(b, area)),
            };
            // Locks are filtered in `marquee_candidates`. Visibility is the node's
            // own flag only, so a layer in a hidden group stays selectable
            // (`context-menus.md` §5.9).
            let selectable = doc.shown(child);
            if inside && selectable {
                picked.push(child);
            }
        }
        let mut next = base.ids().to_vec();
        match mode {
            MarqueeMode::Replace => next = picked,
            MarqueeMode::Toggle => {
                for id in picked {
                    match next.iter().position(|&n| n == id) {
                        Some(i) => {
                            next.remove(i);
                        }
                        None => next.push(id),
                    }
                }
            }
            MarqueeMode::Subtract => next.retain(|n| !picked.contains(n)),
        }
        if next == base.ids() {
            self.session.selection = base.clone();
        } else if next != self.session.selection.ids() {
            self.session.selection.set(next);
            // `set` clears the key; a Shift or Alt band keeps it while it stays,
            // as Shift-click does (`set_key` ignores one no longer selected).
            if !matches!(mode, MarqueeMode::Replace)
                && let Some(key) = base.key()
            {
                self.session.selection.set_key(key);
            }
        }
    }

    /// The page frames a marquee holds whole: their own box inside the band
    /// `area`, or every corner of it inside the lasso. A chart is left out, as
    /// it is a marquee candidate already, and so is what a marquee may not
    /// select (locked, hidden).
    fn frames_held_whole(&self, area: KRect, lasso: Option<&[Point]>) -> Vec<NodeId> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        self.root_artboards()
            .into_iter()
            .filter(|&f| {
                !crate::app::is_chart(doc, f) && doc.shown(f) && self.may_select_in_bulk(f)
            })
            .filter(|&f| {
                let (Some(w), Some(b)) =
                    (res.world_transform(f), mastik_core::local_box(doc, res, f))
                else {
                    return false;
                };
                let corners = [
                    Point::new(b.x0, b.y0),
                    Point::new(b.x1, b.y0),
                    Point::new(b.x1, b.y1),
                    Point::new(b.x0, b.y1),
                ]
                .map(|c| w * c);
                corners.iter().all(|&c| match lasso {
                    Some(trail) => mastik_core::inside_loop(trail, c),
                    None => c.x >= area.x0 && c.x <= area.x1 && c.y >= area.y0 && c.y <= area.y1,
                })
            })
            .collect()
    }
}
