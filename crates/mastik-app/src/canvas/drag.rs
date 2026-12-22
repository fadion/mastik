//! The Select tool's drag: what a press grabs, the live preview while it moves,
//! the commit on release, and the transactions behind them — the Alt-drag
//! copy, a move and where it drops, resize, skew and rotate, and the marquee.

use super::*;

impl MastikApp {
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
            self.doc_now.drag = Drag::Pivot { target };
            return;
        }

        // Prototype mode's link dots, over the box handles they sit on. A
        // hovered layer's dot selects it, so the Interactions card shows the link.
        if let Some((from, edge)) = self.link_knob_at(grab, rect, ppp) {
            if self.session.selection.single() != Some(from) {
                self.session.selection.set(vec![from]);
            }
            self.doc_now.drag = Drag::Link { from, edge };
            return;
        }

        // A manual overlay's ghost, over the artwork it hangs above.
        if self.ghost_at(grab)
            && let Some(p) = self.overlay_placing()
        {
            self.doc_now.drag = Drag::OverlayAt {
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
            self.doc_now.drag = Drag::ProtoMark {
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
            self.doc_now.drag = Drag::LineEnd { id, which };
            return;
        }

        if let Some(id) = self.grab_rail_handle(grab, rect, ppp) {
            self.doc_now.drag = Drag::RailOffset { id };
            return;
        }

        if let Some(h) = handles {
            let skewing = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
            match h.armed(grab, skewing) {
                Some(Armed::Resize(handle)) => {
                    self.doc_now.drag = Drag::Resize {
                        target: h.target,
                        handle,
                    };
                    return;
                }
                Some(Armed::Skew(handle)) => {
                    self.doc_now.drag = Drag::Skew {
                        target: h.target,
                        handle,
                        press: world,
                        lean: Affine::IDENTITY,
                    };
                    return;
                }
                Some(Armed::Rotate(_)) => {
                    let v = world - h.pivot;
                    self.doc_now.drag = Drag::Rotate {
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
                self.doc_now.drag = Drag::Move { anchor: world };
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
                self.doc_now.drag = Drag::Move { anchor: world };
            }
            None => {
                self.entered_group = None;
                self.doc_now.drag = Drag::Marquee {
                    // The press, not where the drag was recognised.
                    origin: grab_world,
                    mode: MarqueeMode::from_modifiers(shift, ui.input(|i| i.modifiers.alt)),
                    base: Box::new(self.session.selection.clone()),
                    points: None,
                    lasso: self.switches.lasso.then(|| vec![grab_world]),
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
        if matches!(self.doc_now.drag, Drag::Gradient { .. }) {
            self.update_gradient_drag(world, shift);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.doc_now.drag, Drag::Mesh { .. } | Drag::MeshPick { .. }) {
            self.update_mesh_drag(world, shift, alt);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.doc_now.drag, Drag::EffectHandle { .. }) {
            self.update_handle_drag(world, shift);
            ui.ctx().request_repaint();
            return;
        }
        if matches!(self.doc_now.drag, Drag::WidthPoint { .. }) {
            self.update_width_drag(world, shift, alt);
            ui.ctx().request_repaint();
            return;
        }
        // The ghost follows the pointer in whole points, snapping as a moved
        // layer does; the chrome ghost is rebuilt from it next frame.
        if let Drag::OverlayAt { grab, from, .. } = self.doc_now.drag {
            let (to, _) = self.snapped_overlay(from, grab, world, shift);
            if let Drag::OverlayAt { now, .. } = &mut self.doc_now.drag {
                *now = to;
            }
            ui.ctx().request_repaint();
            return;
        }
        if let Drag::ProtoMark {
            mark, grab, from, ..
        } = self.doc_now.drag
        {
            let alt = ui.input(|i| i.modifiers.alt);
            let (to, _) = self.moved_proto_mark(mark, grab, from, world, shift, alt);
            if let Drag::ProtoMark { now, .. } = &mut self.doc_now.drag {
                *now = to;
            }
            ui.ctx().request_repaint();
            return;
        }
        match &self.doc_now.drag {
            Drag::Pan => self.pan_by_drag(ui, resp),
            Drag::Move { anchor } => {
                let raw = world - *anchor;
                // Alt turns the move into a copy at any point in the drag; synced
                // first, since whether the originals are snap targets hangs on it.
                self.sync_alt_clone(alt);
                let (delta, _) = self.snapped_move(raw, shift);
                match &mut self.doc_now.alt_clone {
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
                // A scale moves the frame's own guides, which draw from their
                // own preview, not `RenderOverrides`.
                self.doc_now.guide_previews.clear();
                self.preview_guide(&tx);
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
                if let Drag::Skew { lean: slot, .. } = &mut self.doc_now.drag {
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
                if let Drag::Rotate { turn: slot, .. } = &mut self.doc_now.drag {
                    *slot = turn;
                }
            }
            Drag::Create { .. } => {
                // The mid-draw keys act before the box is rebuilt from the gesture.
                self.reshape_create(ui, world);
                let Drag::Create { start, shape, .. } = &self.doc_now.drag else {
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
                } = &self.doc_now.drag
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
        let drag = std::mem::replace(&mut self.doc_now.drag, Drag::None);
        // Only a cancel unwinds the auto-scroll.
        self.autopan_total = Vec2::ZERO;
        // A Scale drag's guide preview: the commit below, or none, replaces it.
        self.doc_now.guide_previews.clear();
        let Some(world) = world else {
            self.doc_now.alt_clone = None;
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
                    self.doc_now.drag = Drag::Move { anchor };
                    let built = match &self.doc_now.alt_clone {
                        Some(_) => self.clone_tx(delta),
                        None => self.move_tx(delta),
                    };
                    self.doc_now.drag = Drag::None;
                    match &self.doc_now.alt_clone {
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
                            // An in-flow item's drag commits only its new slot, as the
                            // layers panel's drop does, and is named as that is: the
                            // shift its layout gives it is no move to transform again.
                            let moves = built
                                .0
                                .iter()
                                .any(|op| matches!(op, Operation::SetTransform { .. }));
                            let step = if moves { "Move" } else { "Reorder" };
                            self.session.name_step(step, icon::ARROWS_OUT_CARDINAL);
                            if self.session.commit(built)
                                && let Some(why) = refused_set
                            {
                                self.session.info(why);
                            }
                        }
                    }
                }
                self.doc_now.alt_clone = None;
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
                self.doc_now.drag = drag;
                let built = self.band_drag_tx(world, shift, alt);
                self.doc_now.drag = Drag::None;
                let drawn = self.session.doc.resolved_display(id).map(|d| d.spacing());
                match built {
                    Some((tx, value, slots))
                        if !drawn.is_some_and(|s| slots.iter().all(|i| s[*i] == value)) =>
                    {
                        let cut = self.band_drag_cut(&tx);
                        let label = match band {
                            crate::overlays::spacing::BandKind::Padding(_) => "Padding",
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
                self.doc_now.drag = drag;
                self.finish_loose_drag(world, shift);
            }
            drag @ Drag::ShapeHandle { .. } => {
                self.doc_now.drag = drag;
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
                    self.doc_now.drag = drag_create_again(&drag, id, start);
                    let (from, to) = self.create_box(shape, start, world, shift, alt);
                    self.commit_create(id, shape, from, to);
                } else if shape == Tool::Text {
                    // An out-and-back drag is a click, and for text that still plants
                    // a caret (a shape abandons it); egui's drag threshold exceeds
                    // `MIN_CREATE_PX`, so only a return to the origin gets here.
                    self.doc_now.drag = Drag::None;
                    self.begin_text(start);
                } else if shape == Tool::Image {
                    self.doc_now.drag = Drag::None;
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
            self.doc_now.alt_clone = None;
            return;
        }
        if self.doc_now.alt_clone.is_some() {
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
                mastik_core::document::remap_subtree(&template, &mut self.session.ids)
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
        self.doc_now.alt_clone = (!copies.is_empty()).then_some(AltClone {
            copies,
            delta: Vec2::ZERO,
        });
    }

    /// The transaction that drops the prepared copy `delta` from its original.
    /// The copy lands in the frame the move's rule picks ([`Self::move_destination`]),
    /// just above its original among its siblings, appended otherwise; the ghost
    /// previews in the same slot (`render::Ghost::index`).
    pub(super) fn clone_tx(&self, delta: Vec2) -> Transaction {
        let Some(clone) = &self.doc_now.alt_clone else {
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
    pub(crate) fn move_destination(&self, id: NodeId, delta: Vec2) -> Option<NodeId> {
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
                .filter(|d| mastik_core::query::is_within(doc, *d, p))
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
                    .filter(|(f, _)| mastik_core::query::is_within(doc, *f, fence))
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
        match self.doc_now.drag {
            Drag::Move { anchor } => Some(anchor + delta),
            _ => Some(self.session.resolved.world_bounds(id)?.center() + delta),
        }
    }

    /// Whether world point `at` is inside container `id`'s own box through its
    /// world transform, so a rotated container answers for its turned box.
    pub(super) fn pointer_in(&self, id: NodeId, at: Point) -> bool {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let (Some(local), Some(world)) = (
            mastik_core::query::local_box(doc, res, id),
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
            mastik_core::query::local_box(doc, res, id),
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
            .doc_now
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
        if self.doc_now.alt_clone.is_none() {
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
    /// stroke width has no answer for two factors ([`edit::Scaling`]).
    fn keep_ratio(&self, target: Target, shift: bool) -> bool {
        let doc = &self.session.doc;
        let locked = self.tool == Tool::Scale
            || match target {
                Target::Layer(id) => edit::proportions_locked(doc, &[id]),
                Target::Selection => edit::proportions_locked(doc, self.session.selection.ids()),
            };
        locked != shift
    }

    /// The terms of a handle drag: the ratio lock, Alt, and what the active tool
    /// says it means — the whole difference between Select and Scale.
    pub(super) fn resize_opts(&self, target: Target, shift: bool, alt: bool) -> edit::Resize {
        edit::Resize {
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
        opts: edit::Resize,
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
                            edit::resize_selection(doc, res, &roots, sel, handle, world, opts)
                        }
                        None => Transaction(Vec::new()),
                    }
                });
            }
        };
        // A handle stands on the box the playhead draws; the resize reads the
        // committed box, so the pointer is carried back onto it.
        let world = self.session.unposed_point(id, world);
        edit::resize_layer(doc, res, id, handle, world, opts)
    }

    /// Lean the dragged side, holding the one facing it still.
    ///
    /// A skew always goes into the transform: a shape or group leans on its own
    /// local box, a multi-selection on the frame its handles stand on as one
    /// parallelogram.
    pub(super) fn skew_tx(
        &self,
        target: Target,
        handle: Handle,
        press: Point,
        world: Point,
        snap_to_steps: bool,
    ) -> (Transaction, Affine) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let drag = edit::SideDrag { press, at: world };
        match target {
            Target::Layer(id) => match mastik_core::query::local_box(doc, res, id) {
                Some(local) => (
                    edit::skew_to_handle(doc, res, id, local, handle, drag, snap_to_steps),
                    Affine::IDENTITY,
                ),
                None => (Transaction(Vec::new()), Affine::IDENTITY),
            },
            Target::Selection => {
                // Leaned in the frame the handles stand on, turned or leaned
                // before, and posed by the playhead as the chrome draws it, the
                // moves carried back onto the committed layers, as a resize is.
                let mut lean = Affine::IDENTITY;
                let tx = self.session.as_drawn(|doc, res| {
                    let roots = build::outermost(doc, self.session.selection.ids());
                    let Some(sel) = self
                        .session
                        .selection_resize_box_in(doc, res)
                        .filter(|s| build::affine_is_invertible(s.frame))
                    else {
                        return Transaction(Vec::new());
                    };
                    let to_frame = sel.frame.inverse();
                    let drag = edit::SideDrag {
                        press: to_frame * press,
                        at: to_frame * world,
                    };
                    // One shear for the shapes and the frame drawn round them.
                    let Some(s) = edit::side_shear(sel.extent, handle, drag, snap_to_steps) else {
                        return Transaction(Vec::new());
                    };
                    lean = sel.frame * s * to_frame;
                    edit::skew_selection(doc, res, &roots, lean)
                });
                (tx, lean)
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
                edit::rotate_node(doc, res, id, pivot, angle),
                Affine::IDENTITY,
            ),
            Target::Selection => {
                let roots = build::outermost(doc, self.session.selection.ids());
                (
                    edit::rotate_selection(doc, res, &roots, pivot, angle),
                    edit::turn_about(pivot, angle),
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
            // bounds are cut to the clip first. Both where the playhead draws
            // them, as a click takes a layer where it is drawn.
            let clip = self.session.playhead_clip_box(child);
            let shown_bounds = self
                .session
                .playhead_bounds(child)
                .and_then(|b| match clip {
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
                    // The loop carried onto the committed layer, as a click's
                    // point is.
                    let carried: Option<Vec<Point>> = self
                        .session
                        .unposing(child)
                        .map(|u| trail.iter().map(|p| u * *p).collect());
                    let trail = carried.as_deref().unwrap_or(trail);
                    shown_bounds.zip(reach).is_some_and(|(b, r)| overlaps(b, r))
                        && mastik_core::query::touches_loop(res, doc, child, trail, flatness)
                }
                None => shown_bounds.is_some_and(|b| overlaps(b, area)),
            };
            // Locks are filtered in `marquee_candidates`. Visibility is the node's
            // own flag only, so a layer in a hidden group stays selectable
            // (`context-menus.md` §5.9), as the playhead shows it.
            let selectable = self.session.shown_at_playhead(child);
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
                !crate::app::is_chart(doc, f)
                    && self.session.shown_at_playhead(f)
                    && self.may_select_in_bulk(f)
            })
            .filter(|&f| {
                // Where the playhead draws it, as the band is drawn over it.
                let (Some(w), Some(b)) = (
                    self.session.drawn_world(f),
                    mastik_core::query::local_box(doc, res, f),
                ) else {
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
                    Some(trail) => mastik_core::query::inside_loop(trail, c),
                    None => c.x >= area.x0 && c.x <= area.x1 && c.y >= area.y0 && c.y <= area.y1,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod select_drag_tests {
    use super::*;
    use crate::app::MastikApp;
    use crate::canvas::headless_app_tests::app_with_two_rects;

    const AREA: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const ALT_SHIFT: egui::Modifiers = egui::Modifiers {
        alt: true,
        shift: true,
        ..egui::Modifiers::NONE
    };

    /// One frame through `normal_mode_input` with `ALT_SHIFT` held.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        frame_with(ctx, app, ALT_SHIFT, events);
    }

    fn frame_with(
        ctx: &egui::Context,
        app: &mut MastikApp,
        modifiers: egui::Modifiers,
        events: Vec<egui::Event>,
    ) {
        let input = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(AREA),
                events,
                ..Default::default()
            },
            modifiers,
        );
        let _ = ctx.run_ui(input, |ui| {
            let resp = ui.interact(
                AREA,
                egui::Id::unique("alt-shift-probe"),
                egui::Sense::click_and_drag(),
            );
            app.normal_mode_input(ui, &resp, AREA, 1.0);
        });
    }

    /// A Scale-tool drag previews the frame's own guides where its commit puts
    /// them, and a cancel or the release leaves no guide preview behind.
    /// flip: the `Drag::Resize` arm without `preview_guide` → fails at "scaled
    /// with the frame".
    #[test]
    fn a_scale_drag_previews_the_frames_guides() {
        use mastik_core::{Guide, GuideAxis, GuideId, NodeKind, Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let page = app.session.doc.first_page();
        let (frame, g) = (app.session.ids.mint(), GuideId(app.session.ids.mint()));
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::AddGuide {
                guide: Guide {
                    id: g,
                    axis: GuideAxis::Vertical,
                    position: 50.0,
                    color: None,
                    owner: frame,
                },
            },
        ])));
        app.tool = crate::tools::Tool::Scale;
        app.session.selection.set_one(frame);
        let drag = || Drag::Resize {
            target: crate::gesture::Target::Layer(frame),
            handle: mastik_core::edit::Handle::Right,
        };
        let shown = |app: &MastikApp| {
            let guide = *app.session.doc.guide(g).expect("the guide");
            app.shown_guide(&guide).position
        };
        let pull = |app: &mut MastikApp| {
            let _ = ctx.run_ui(Default::default(), |ui| {
                let resp = ui.interact(AREA, egui::Id::unique("scale-probe"), egui::Sense::drag());
                app.update_drag(ui, &resp, Point::new(200.0, 50.0), false, false);
            });
        };
        app.doc_now.drag = drag();
        pull(&mut app);
        assert_eq!(shown(&app), 100.0, "scaled with the frame");
        app.cancel_gesture(&ctx);
        assert_eq!(shown(&app), 50.0, "a cancel puts it back");

        app.doc_now.drag = drag();
        pull(&mut app);
        app.finish_drag(Some(Point::new(200.0, 50.0)), false, false);
        assert!(
            app.doc_now.guide_previews.is_empty(),
            "the release drops it"
        );
        assert_eq!(shown(&app), 100.0, "where the commit put it");
    }

    /// An Alt+Shift drag on a selected layer leaves a copy, moved along one axis only.
    /// flip: restore the Alt+Shift early return in `begin_select_drag` → fails at the count.
    #[test]
    fn an_alt_shift_drag_duplicates_along_one_axis() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.selection.set(vec![a]);
        let root = app.session.doc.first_page();
        let press = app.to_screen(Point::new(50.0, 50.0), AREA, 1.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: ALT_SHIFT,
        };

        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(press)]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        let to = press + egui::vec2(60.0, 10.0);
        for step in [press + egui::vec2(30.0, 5.0), to, to] {
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(step)]);
        }
        frame(&ctx, &mut app, vec![button(to, false)]);

        let children = app.session.doc.get(root).unwrap().children().to_vec();
        assert_eq!(children.len(), 3, "the drag has to leave a copy");
        let copy = *children.iter().find(|&&c| c != a && c != b).unwrap();
        let moved = app.session.doc.get(copy).unwrap().transform().translation();
        assert_eq!(moved.y, 0.0, "Shift locks the copy to the horizontal");
        assert!(moved.x > 0.0, "and it travels along it ({moved:?})");
        assert_eq!(
            app.session.doc.get(a).unwrap().transform().translation(),
            Vec2::ZERO,
            "the original stays put"
        );
    }

    /// An Alt-drag copy dragged past its original takes the row's gap: the original
    /// stays put, so it is a spacing neighbour like any other layer.
    /// flip: `snapped_move` leaving the selection out of the targets during an Alt-drag
    /// → fails at "the row's gap".
    #[test]
    fn an_alt_drag_copy_takes_the_gap_of_the_row_it_extends() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300: a gap of 100.
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.selection.set(vec![b]);
        let root = app.session.doc.first_page();
        let at = |app: &MastikApp, x, y| app.to_screen(Point::new(x, y), AREA, 1.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: ALT_SHIFT,
        };

        // The move's anchor is where the drag clears egui's threshold, so the drag
        // starts with a step past it; from there, 202 to the right is 2 past where
        // the row's gap puts the copy.
        let press = at(&app, 250.0, 50.0);
        let start = at(&app, 258.0, 50.0);
        let to = at(&app, 460.0, 50.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(press)]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        for step in [start, to, to] {
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(step)]);
        }
        frame(&ctx, &mut app, vec![button(to, false)]);

        let children = app.session.doc.get(root).unwrap().children().to_vec();
        assert_eq!(children.len(), 3, "the drag has to leave a copy");
        let copy = *children.iter().find(|&&c| c != a && c != b).unwrap();
        let left = app.session.resolved.world_bounds(copy).unwrap().min_x();
        assert!(
            (left - 400.0).abs() < 1e-9,
            "the copy takes the row's gap, 100 past `b`, not {left}"
        );
    }

    /// A row whose first box is off-screen still lends its gap to a box moved past
    /// its end.
    /// flip: `snapped_move` leaving `beyond` empty → fails at "off-screen".
    #[test]
    fn a_gap_copied_from_off_screen_still_snaps() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300: a gap of 100.
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let root = app.session.doc.first_page();
        let c = app.session.ids.mint();
        let kind = app.session.doc.get(b).unwrap().kind().clone();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: c,
            parent: root,
            index: 2,
            kind,
            transform: Some(Affine::translate((500.0, 0.0))),
            name: None,
        }])));
        app.session.selection.set(vec![c]);
        // The view spans x 150..950, so `a` is off-screen and `b` and `c` are not.
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(550.0, 50.0);
        let view = app.session.camera.viewport(app.canvas_px).view;
        let a_box = app.session.resolved.world_bounds(a).unwrap();
        assert!(
            a_box.max_x() < view.min_x(),
            "`a` must be off-screen: {view:?}"
        );

        // 3 past where the row's gap puts `c`'s left edge, 400.
        let (delta, _) = app.snapped_move(Vec2::new(-97.0, 0.0), false);
        assert!(
            (delta.x + 100.0).abs() < 1e-9,
            "the gap set off-screen is the one taken, not {delta:?}"
        );
    }

    /// While the Align card aligns by visual centre, a moved triangle snaps its
    /// centroid onto a neighbour's centre; with the toggle off it does not.
    /// flip: `snapped_move` leaving `Snapping::visual` empty → fails at "by its centroid".
    #[test]
    fn a_move_snaps_by_the_visual_centre_while_the_toggle_is_on() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300, centre 250.
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(350.0, 50.0);
        let root = app.session.doc.first_page();
        let play = app.session.ids.mint();
        let mut path = mastik_core::kurbo::BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((90.0, 50.0));
        path.line_to((0.0, 100.0));
        path.close_path();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: play,
                parent: root,
                index: 2,
                kind: NodeKind::Path {
                    path,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: mastik_core::symmetry::PathMirror::NONE,
                },
                transform: Some(Affine::translate((500.0, 0.0))),
                name: None,
            },
            Operation::SetFills {
                id: play,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                    visible: true,
                }]),
            },
        ])));
        app.session.selection.set(vec![play]);
        let centre =
            mastik_core::centroid::visual_centre(&app.session.doc, &app.session.resolved, play)
                .expect("a centre")
                .at();
        assert!(
            (centre.x - 530.0).abs() < 1e-6,
            "a third in from the flat side: {centre:?}"
        );

        // The box lands at 217..307, every feature 7 or more from `b`'s; the
        // centroid at 247 is 3 short of its centre.
        let raw = Vec2::new(-283.0, 0.0);
        assert_eq!(app.snapped_move(raw, false).0.x, -283.0, "off, by its box");
        app.align_visual = true;
        let (delta, marks) = app.snapped_move(raw, false);
        assert!((delta.x + 280.0).abs() < 1e-6, "by its centroid: {delta:?}");
        assert!(
            marks.guides.iter().any(|g| (g.at - 250.0).abs() < 1e-6),
            "the line on the centre: {:?}",
            marks.guides
        );
    }

    /// A set's origin placed at its top-left corner snaps there, is what the
    /// rotate ring, a quarter turn and a flip turn the set about, stays on that
    /// world point through each, and goes when the selection changes.
    /// flip: `rotate_selection_quarter` ignoring `selection_pivot_world` → fails at
    /// "turned about the corner"; `flip` ignoring it → fails at "mirrored about the
    /// corner"; `keep_selection_pivot` a no-op → fails at "the origin stays put
    /// through a flip" (a turn keeps the fraction by itself).
    #[test]
    fn a_sets_placed_origin_is_what_it_turns_and_mirrors_about() {
        let ctx = crate::theme::test_context();
        // `a` at 0..100 and `b` at 200..300, both 0..100 down: the set's box is 0..300.
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.zoom = 1.0;
        app.session.camera.center = Point::new(150.0, 50.0);
        app.session.selection.set(vec![a, b]);
        app.show_pivot = true;
        assert_eq!(app.pivot_target(), Some(Target::Selection));
        assert_eq!(
            app.set_pivot_at(Point::new(150.0, 50.0)),
            None,
            "the centre clears"
        );
        let corner = app.set_pivot_at(Point::new(2.0, -1.0));
        assert_eq!(corner, Some(Vec2::ZERO), "snapped to the top-left");
        app.session.selection.set_pivot(corner);
        let h = app.selection_handles(AREA, 1.0).expect("the set's handles");
        assert!(
            h.pivot.distance(Point::ZERO) < 1e-9,
            "the ring turns about it: {:?}",
            h.pivot
        );

        let union = |app: &MastikApp| {
            [a, b]
                .iter()
                .filter_map(|id| app.session.resolved.world_bounds(*id))
                .reduce(|p, q| p.union(q))
                .unwrap()
        };
        let stays = |app: &MastikApp, why: &str| {
            let p = app.session.selection_pivot_world().expect("still placed");
            assert!(
                p.distance(Point::ZERO) < 1e-6,
                "the origin stays put {why}: {p:?}"
            );
        };
        app.rotate_selection_quarter(std::f64::consts::FRAC_PI_2);
        let u = union(&app);
        assert!(
            (u.x0 + 100.0).abs() < 1e-6 && u.x1.abs() < 1e-6 && (u.y1 - 300.0).abs() < 1e-6,
            "turned about the corner: {u:?}"
        );
        stays(&app, "through a quarter turn");
        app.rotate_selection_quarter(-std::f64::consts::FRAC_PI_2);

        app.flip(mastik_core::build::Axis::X);
        let u = union(&app);
        assert!(
            (u.x0 + 300.0).abs() < 1e-6 && u.x1.abs() < 1e-6,
            "mirrored about the corner: {u:?}"
        );
        stays(&app, "through a flip");

        app.session.selection.set(vec![a, b]);
        assert_eq!(
            app.session.selection.pivot(),
            None,
            "a new selection, a new origin"
        );
    }

    /// Undoing a flip or a quarter turn about a set's placed origin puts the origin
    /// (and the turned frame) back where the step found them, and redo brings the
    /// step's own back. flip: `undo` not calling `rewind_turn` → fails at "after
    /// undoing the flip".
    #[test]
    fn undoing_a_turn_about_a_sets_origin_keeps_the_origin() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.session.selection.set(vec![a, b]);
        app.session.selection.set_pivot(Some(Vec2::ZERO));
        let at = |app: &MastikApp| app.session.selection_pivot_world().expect("still placed");
        assert!(
            at(&app).distance(Point::ZERO) < 1e-6,
            "placed: {:?}",
            at(&app)
        );

        app.flip(mastik_core::build::Axis::X);
        assert_eq!(
            app.session.selection.pivot(),
            Some(Vec2::new(1.0, 0.0)),
            "re-stored"
        );
        app.undo();
        assert!(
            at(&app).distance(Point::ZERO) < 1e-6,
            "the origin is on its corner after undoing the flip: {:?}",
            at(&app)
        );
        app.redo();
        assert_eq!(
            app.session.selection.pivot(),
            Some(Vec2::new(1.0, 0.0)),
            "redo"
        );
        app.undo();

        app.rotate_selection_quarter(std::f64::consts::FRAC_PI_2);
        app.undo();
        assert_eq!(
            app.session.selection.frame(),
            Affine::IDENTITY,
            "the frame upright again"
        );
        assert!(
            at(&app).distance(Point::ZERO) < 1e-6,
            "after undoing the turn: {:?}",
            at(&app)
        );
    }

    /// A set turned or leaned on the canvas stands upright again after undo, and a
    /// History jump puts back only what the steps it crosses filed.
    /// flip: `finish_drag`'s rotate arm without `note_selection_turn` → fails at
    /// "the ring's turn undone"; `jump_history` forgetting every turn → fails at
    /// "a jump past a fill keeps the frame".
    #[test]
    fn a_canvas_turn_of_a_set_is_undone_with_its_frame() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.session.selection.set(vec![a, b]);
        let union = app
            .session
            .resolved
            .world_bounds(a)
            .unwrap()
            .union(app.session.resolved.world_bounds(b).unwrap());
        let pivot = union.center();
        app.doc_now.drag = Drag::Rotate {
            target: Target::Selection,
            pivot,
            start: 0.0,
            turn: Affine::IDENTITY,
        };
        app.finish_drag(Some(pivot + Vec2::new(50.0, 80.0)), false, false);
        let turned = app.session.selection.frame();
        assert!(turned != Affine::IDENTITY, "the fixture turns the set");
        app.undo();
        assert_eq!(
            app.session.selection.frame(),
            Affine::IDENTITY,
            "the ring's turn undone"
        );
        app.redo();
        assert_eq!(app.session.selection.frame(), turned, "and redone");

        let press = Point::new(union.center().x, union.min_y());
        app.doc_now.drag = Drag::Skew {
            target: Target::Selection,
            handle: Handle::Top,
            press,
            lean: Affine::IDENTITY,
        };
        app.finish_drag(Some(Point::new(press.x + 60.0, press.y)), false, false);
        let leaned = app.session.selection.frame();
        app.undo();
        assert_eq!(app.session.selection.frame(), turned, "the lean undone");
        app.redo();
        assert_eq!(app.session.selection.frame(), leaned);

        let fill = |app: &mut MastikApp, rgb| {
            assert!(app.session.commit(Transaction(vec![Operation::SetFills {
                id: a,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Solid(Color::from_rgb8(rgb, 0, 0)).into(),
                    visible: true,
                }]),
            }])));
        };
        fill(&mut app, 10);
        let first_fill = app.session.history.last_serial();
        fill(&mut app, 20);
        app.jump_history(Some(first_fill));
        assert_eq!(
            app.session.selection.frame(),
            leaned,
            "a jump past a fill keeps the frame"
        );
        app.jump_history(None);
        assert_eq!(
            app.session.selection.frame(),
            Affine::IDENTITY,
            "to the start"
        );
        app.jump_history(Some(first_fill));
        assert_eq!(
            app.session.selection.frame(),
            leaned,
            "and back across both"
        );
    }

    /// A marquee selects while it is dragged, drops a layer the band leaves, holds
    /// a Shift toggle steady across frames, and a cancel restores the selection it
    /// started from.
    /// flip: make `update_drag`'s `Drag::Marquee` arm a no-op → fails at "mid-drag".
    #[test]
    fn a_marquee_selects_live_and_a_cancel_puts_the_selection_back() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        let at = |app: &MastikApp, x, y| app.to_screen(Point::new(x, y), AREA, 1.0);
        let button = |pos, pressed, modifiers| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let ids = |app: &MastikApp| {
            let mut v = app.session.selection.ids().to_vec();
            v.sort();
            v
        };
        let both = {
            let mut v = vec![a, b];
            v.sort();
            v
        };

        // Clear of the rulers: the world origin 200 into the canvas.
        app.session.camera.center -= Vec2::new(200.0, 200.0);
        let start = at(&app, -20.0, -20.0);
        frame_with(&ctx, &mut app, none, vec![egui::Event::PointerMoved(start)]);
        frame_with(
            &ctx,
            &mut app,
            none,
            vec![egui::Event::PointerMoved(start), button(start, true, none)],
        );
        for p in [at(&app, 60.0, 50.0), at(&app, 150.0, 50.0)] {
            frame_with(&ctx, &mut app, none, vec![egui::Event::PointerMoved(p)]);
        }
        assert!(
            matches!(app.doc_now.drag, Drag::Marquee { .. }),
            "the fixture's press has to start a marquee"
        );
        assert_eq!(ids(&app), vec![a], "mid-drag, the band has already taken a");
        let over_b = at(&app, 250.0, 50.0);
        frame_with(
            &ctx,
            &mut app,
            none,
            vec![egui::Event::PointerMoved(over_b)],
        );
        assert_eq!(ids(&app), both, "reaching b takes it too");
        let back = at(&app, 150.0, 50.0);
        frame_with(&ctx, &mut app, none, vec![egui::Event::PointerMoved(back)]);
        assert_eq!(ids(&app), vec![a], "and pulling back lets b go");
        frame_with(&ctx, &mut app, none, vec![button(back, false, none)]);
        assert_eq!(ids(&app), vec![a], "the release keeps what the band showed");

        // Shift toggles against the press-time selection, the same answer every frame.
        let shift = egui::Modifiers::SHIFT;
        app.gesture_cancelled = false;
        frame_with(
            &ctx,
            &mut app,
            shift,
            vec![egui::Event::PointerMoved(start)],
        );
        frame_with(
            &ctx,
            &mut app,
            shift,
            vec![egui::Event::PointerMoved(start), button(start, true, shift)],
        );
        for p in [at(&app, 60.0, 50.0), over_b, over_b, over_b] {
            frame_with(&ctx, &mut app, shift, vec![egui::Event::PointerMoved(p)]);
        }
        assert_eq!(
            ids(&app),
            vec![b],
            "a toggled off and b on, and they stay so"
        );

        assert!(app.cancel_gesture(&ctx));
        assert_eq!(
            ids(&app),
            vec![a],
            "a cancel restores the press-time selection"
        );
    }

    /// Press, move through `path` and stay at its last point, with `modifiers` held;
    /// the button stays down.
    fn drag_through(
        ctx: &egui::Context,
        app: &mut MastikApp,
        modifiers: egui::Modifiers,
        path: &[Point],
    ) {
        let at = |app: &MastikApp, p: Point| app.to_screen(p, AREA, 1.0);
        let start = at(app, path[0]);
        let press = egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers,
        };
        frame_with(ctx, app, modifiers, vec![egui::Event::PointerMoved(start)]);
        frame_with(
            ctx,
            app,
            modifiers,
            vec![egui::Event::PointerMoved(start), press],
        );
        for p in &path[1..] {
            let p = at(app, *p);
            frame_with(ctx, app, modifiers, vec![egui::Event::PointerMoved(p)]);
        }
    }

    /// A lasso takes what its loop goes round, mid-drag, where a box from its press
    /// to the pointer would take nothing.
    /// flip: `apply_marquee` ignoring `lasso` → fails at "the loop took a".
    #[test]
    fn a_lasso_selects_what_its_loop_goes_round() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.center -= Vec2::new(200.0, 200.0);
        app.switches.lasso = true;
        // Round a only, ending straight below the press: the box would have no width.
        let round_a = [
            Point::new(-20.0, -20.0),
            Point::new(60.0, -20.0),
            Point::new(150.0, -20.0),
            Point::new(150.0, 150.0),
            Point::new(60.0, 150.0),
            Point::new(-20.0, 150.0),
        ];
        drag_through(&ctx, &mut app, egui::Modifiers::NONE, &round_a);
        let Drag::Marquee {
            lasso: Some(trail), ..
        } = &app.doc_now.drag
        else {
            panic!("the press has to start a lasso");
        };
        assert!(trail.len() >= 4, "the loop took the moves: {trail:?}");
        assert_eq!(app.session.selection.ids(), &[a], "the loop took a");
    }

    /// In the node tool a marquee selects anchors as it is dragged, and a cancel
    /// puts the points back; a lasso takes only the anchors inside its loop.
    /// flip: `node_input` applying the point marquee only on release → fails at
    /// "mid-drag".
    #[test]
    fn a_point_marquee_selects_live_and_a_lasso_takes_what_it_rounds() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app_with_two_rects(&ctx);
        app.canvas_px = (800, 600);
        app.session.camera.center -= Vec2::new(200.0, 200.0);
        let root = app.session.doc.first_page();
        let id = app.session.ids.mint();
        let mut p = mastik_core::kurbo::BezPath::new();
        p.move_to((0.0, 300.0));
        p.line_to((40.0, 300.0));
        p.line_to((40.0, 330.0));
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 2,
            kind: NodeKind::Path {
                path: p,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: None,
        }])));
        app.session.selection.set_one(id);
        app.choose_tool(Tool::Node);
        let picked = |app: &MastikApp| app.points.on(id).collect::<Vec<_>>();

        drag_through(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            &[Point::new(-10.0, 290.0), Point::new(10.0, 310.0)],
        );
        assert!(
            matches!(app.doc_now.drag, Drag::Marquee { .. }),
            "the press has to start a marquee"
        );
        assert_eq!(picked(&app), vec![(0, 0)], "mid-drag");
        let wider = app.to_screen(Point::new(50.0, 310.0), AREA, 1.0);
        frame_with(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(wider)],
        );
        assert_eq!(picked(&app), vec![(0, 0), (0, 1)]);
        assert!(app.cancel_gesture(&ctx));
        assert!(picked(&app).is_empty(), "a cancel puts the points back");

        app.switches.lasso = true;
        app.gesture_cancelled = false;
        // Round the two right-hand anchors, ending straight below the press.
        drag_through(
            &ctx,
            &mut app,
            egui::Modifiers::NONE,
            &[
                Point::new(30.0, 290.0),
                Point::new(50.0, 290.0),
                Point::new(50.0, 340.0),
                Point::new(30.0, 340.0),
            ],
        );
        assert_eq!(picked(&app), vec![(0, 1), (0, 2)]);
    }
}

#[cfg(test)]
mod zero_travel_release_tests {
    //! A gesture that ends where it began is no undo step, in every arm of `finish_drag`.
    //! Three mechanisms guard the arms: `Move` has its own epsilon, `Skew` and `Rotate` emit
    //! nothing for a zero drag, `Resize`, `LineEnd` and `RailOffset` fall to `commit_inner`'s
    //! `changes_nothing`. The outcome is asserted, not the route.

    use super::*;
    use mastik_core::kurbo::Size;

    /// Builds one row's app and names the node the gesture acts on.
    type Fixture<'a> = Box<dyn Fn() -> (MastikApp, NodeId) + 'a>;
    /// Builds one row's gesture, given that node.
    type Gesture = Box<dyn Fn(NodeId) -> Drag>;
    /// `(arm name, fixture, gesture, the world point it is released at)`.
    type Case<'a> = (&'static str, Fixture<'a>, Gesture, Point);

    /// A headless app holding one 100 × 60 rect at the origin, selected.
    fn app_with_rect(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E80);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, id)
    }

    /// A selected 400 × 200 frame at the origin laid out as a row (padding 20, gap 10) of
    /// two 40 × 30 rects: the gap band is at x 60–70.
    fn app_with_a_laid_frame(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E83);
        let root = ids.mint();
        let row = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: row,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }];
        for i in 0..2 {
            ops.push(Operation::CreateNode {
                id: ids.mint(),
                parent: row,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 30.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::SetDisplay {
            id: row,
            display: Some(mastik_core::container::Display::Flex(
                mastik_core::container::Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    ..Default::default()
                },
            )),
        });
        let mut doc = Document::new(root);
        doc.apply(&Transaction(ops)).expect("a laid frame");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(row);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, row)
    }

    /// A headless app holding one line from (0, 0) to (100, 0), selected.
    fn app_with_line(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E81);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Line {
                end: Point::new(100.0, 0.0),
            },
            transform: None,
            name: None,
        }]))
        .expect("a line");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, id)
    }

    /// A headless app holding one text node railed to a 200-unit ring, selected.
    fn app_on_a_ring(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x2E82);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let ring = mastik_core::geometry::local_path(&NodeKind::Ellipse {
            size: Size::new(200.0, 200.0),
            arc: mastik_core::EllipseArc::default(),
        })
        .expect("an ellipse has an outline");
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "AROUND".into(),
                style: Box::new(mastik_core::TextStyle {
                    font_family: "Inter".into(),
                    font_size: 16.0,
                    ..Default::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: Some(Box::new(ring)),
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a railed text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.canvas_px = (1200, 1200);
        app.session.camera.zoom = 1.0;
        (app, id)
    }

    /// Every committing arm of `finish_drag`, released where pressed, leaves the undo depth alone.
    /// flip: disable the `changes_nothing` guard in `session::commit_inner` → fails with
    /// `["Resize", "LineEnd", "RailOffset"]`.
    #[test]
    fn no_committing_drag_arm_spends_an_undo_step_on_a_zero_travel_release() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let cases: Vec<Case<'_>> = vec![
            (
                "Move",
                Box::new(|| app_with_rect(&ctx)) as Fixture<'_>,
                Box::new(|_id: NodeId| Drag::Move {
                    anchor: Point::new(50.0, 30.0),
                }) as Gesture,
                Point::new(50.0, 30.0),
            ),
            (
                "Resize",
                Box::new(|| app_with_rect(&ctx)),
                Box::new(|id: NodeId| Drag::Resize {
                    target: Target::Layer(id),
                    handle: Handle::BottomRight,
                }),
                Point::new(100.0, 60.0),
            ),
            (
                "Rotate",
                Box::new(|| app_with_rect(&ctx)),
                Box::new(|id: NodeId| Drag::Rotate {
                    target: Target::Layer(id),
                    pivot: Point::new(50.0, 30.0),
                    start: 0.0,
                    turn: Affine::IDENTITY,
                }),
                Point::new(150.0, 30.0),
            ),
            (
                "Skew",
                Box::new(|| app_with_rect(&ctx)),
                Box::new(|id: NodeId| Drag::Skew {
                    target: Target::Layer(id),
                    handle: Handle::Right,
                    press: Point::new(100.0, 30.0),
                    lean: Affine::IDENTITY,
                }),
                Point::new(100.0, 30.0),
            ),
            (
                "LineEnd",
                Box::new(|| app_with_line(&ctx)),
                Box::new(|id: NodeId| Drag::LineEnd {
                    id,
                    which: LineEnd::End,
                }),
                Point::new(100.0, 0.0),
            ),
            (
                "RailOffset",
                Box::new(|| app_on_a_ring(&ctx)),
                Box::new(|id: NodeId| Drag::RailOffset { id }),
                // `geometry::local_path` opens an ellipse at `MoveTo((200, 100))`.
                Point::new(200.0, 100.0),
            ),
            (
                "Spacing",
                Box::new(|| app_with_a_laid_frame(&ctx)),
                Box::new(|id: NodeId| Drag::Spacing {
                    id,
                    band: crate::overlays::spacing::BandKind::ColumnGap,
                    anchor: Point::new(65.0, 35.0),
                    base: 10.0,
                }),
                Point::new(65.0, 35.0),
            ),
        ];

        let mut spent: Vec<&str> = Vec::new();
        for (name, build, gesture, release) in cases {
            let (mut app, id) = build();
            let before = app.session.history.undo_depth();
            let kind_before = app.session.doc.get(id).map(|n| n.kind().clone());
            let tf_before = app.session.doc.get(id).map(|n| n.transform());

            app.doc_now.drag = gesture(id);
            app.finish_drag(Some(release), false, false);

            assert_eq!(
                app.session.doc.get(id).map(|n| n.kind().clone()),
                kind_before,
                "{name}: the fixture must reach the state — a zero-travel release \
                 has to leave the node alone, or this row is measuring a real edit"
            );
            assert_eq!(
                app.session.doc.get(id).map(|n| n.transform()),
                tf_before,
                "{name}: and its transform too"
            );

            if app.session.history.undo_depth() != before {
                spent.push(name);
            }
        }
        assert!(
            spent.is_empty(),
            "these arms spent an undo step on a gesture that ended where it began: \
             {spent:?}"
        );
    }
}

#[cfg(test)]
mod marquee_selectability_tests {
    //! What a rubber band may pick up. The halves of `selectable` differ on purpose: the
    //! lock is effective (a layer in a locked group is refused, as a click is), visibility
    //! is the node's own flag (`context-menus.md` §5.9).

    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// A 10×10 rect under `parent`, at `index`, offset so the three do not overlap.
    fn rect(doc: &mut Document, ids: &mut IdSource, parent: NodeId, index: usize) -> NodeId {
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0 * index as f64, 0.0))),
            name: None,
        }]))
        .expect("a rect");
        id
    }

    /// A plain, a locked and a hidden rect under one artboard, in a headless app.
    fn fixture(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5A11);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("an artboard");

        let plain = rect(&mut doc, &mut ids, board, 0);
        let locked = rect(&mut doc, &mut ids, board, 1);
        let hidden = rect(&mut doc, &mut ids, board, 2);
        doc.apply(&Transaction(vec![
            Operation::SetLocked {
                id: locked,
                locked: true,
            },
            Operation::SetVisible {
                id: hidden,
                visible: false,
            },
        ]))
        .expect("lock one and hide one");
        app.session.adopt_document(doc, None);
        (app, plain, locked, hidden)
    }

    /// A band over all three picks the plain layer only. `may_select_in_bulk` is the lock
    /// rule shared with `select_all`; the visibility term is `apply_marquee`'s alone.
    /// flip: `may_select_in_bulk` returns `true` → fails at the set equality.
    #[test]
    fn a_marquee_takes_neither_a_locked_layer_nor_a_hidden_one() {
        let ctx = crate::theme::test_context();
        let (mut app, plain, locked, hidden) = fixture(&ctx);

        assert!(
            mastik_core::query::is_effectively_locked(&app.session.doc, locked),
            "the fixture's locked layer really is locked"
        );
        assert!(
            !app.session.doc.get(hidden).expect("still there").visible(),
            "and its hidden layer really is hidden"
        );

        // Short of the board's far corner, which would take the board whole.
        app.apply_marquee(
            Point::new(-50.0, -50.0),
            Point::new(150.0, 150.0),
            MarqueeMode::Replace,
            &Default::default(),
            None,
        );
        let got = app.session.selection.ids().to_vec();

        assert_eq!(got, vec![plain], "only the plain layer is picked up");
        assert!(
            !got.contains(&locked),
            "a locked layer is refused by the band exactly as it is by a click \
             (§15 D321) — the filter is `marquee_candidates`' since D746"
        );
        assert!(
            !got.contains(&hidden),
            "and a hidden one is refused by `apply_marquee`'s own visibility \
             term, which is the node's flag and stays here"
        );
    }

    /// `Shift` toggles what the band covers against the selection, `Alt` takes it away,
    /// and a bare band replaces; the modifiers map to modes in that order.
    /// flip: `Toggle` resolved as an add → fails at `{a, c}`.
    #[test]
    fn a_marquee_toggles_with_shift_and_subtracts_with_alt() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x5A12);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("an artboard");
        // Ten wide, at x = 0, 20 and 40.
        let [a, b, c] = [0, 1, 2].map(|i| rect(&mut doc, &mut ids, board, i));
        app.session.adopt_document(doc, None);
        let band = |app: &mut MastikApp, x0: f64, x1: f64, mode| {
            let base = app.session.selection.clone();
            app.apply_marquee(
                Point::new(x0, -5.0),
                Point::new(x1, 15.0),
                mode,
                &base,
                None,
            );
            let mut got = app.session.selection.ids().to_vec();
            got.sort();
            got
        };
        let sorted = |mut v: Vec<NodeId>| {
            v.sort();
            v
        };
        app.session.selection.set(vec![a, b]);
        assert_eq!(
            band(&mut app, 15.0, 55.0, MarqueeMode::Toggle),
            sorted(vec![a, c])
        );
        assert_eq!(band(&mut app, -5.0, 12.0, MarqueeMode::Subtract), vec![c]);
        assert_eq!(band(&mut app, -5.0, 12.0, MarqueeMode::Replace), vec![a]);
        assert_eq!(MarqueeMode::from_modifiers(true, true), MarqueeMode::Toggle);
        assert_eq!(
            MarqueeMode::from_modifiers(false, true),
            MarqueeMode::Subtract
        );
        assert_eq!(
            MarqueeMode::from_modifiers(false, false),
            MarqueeMode::Replace
        );
    }

    /// A 100-wide artboard holding rect `a` at x = 0 and rect `b` at x = 150,
    /// past its edge, the board clipping when `clip`.
    fn board_and_two(ctx: &egui::Context, clip: bool) -> (MastikApp, NodeId, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5A13);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetClip { id: board, clip },
        ]))
        .expect("an artboard");
        let a = rect(&mut doc, &mut ids, board, 0);
        let b = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: b,
            parent: board,
            index: 1,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((150.0, 0.0))),
            name: None,
        }]))
        .expect("a rect past the board's edge");
        app.session.adopt_document(doc, None);
        (app, board, a, b)
    }

    /// A band holding a page frame whole takes the frame, not its contents;
    /// one short of its corner takes the contents as before.
    /// flip: `frames_held_whole` answering nothing → fails at "the frame itself".
    #[test]
    fn a_marquee_holding_a_frame_whole_takes_the_frame() {
        let ctx = crate::theme::test_context();
        let (mut app, board, a, _) = board_and_two(&ctx, true);
        let band = |app: &mut MastikApp, end: f64| {
            app.apply_marquee(
                Point::new(-10.0, -10.0),
                Point::new(end, end),
                MarqueeMode::Replace,
                &Default::default(),
                None,
            );
            app.session.selection.ids().to_vec()
        };
        assert_eq!(band(&mut app, 90.0), vec![a], "short of the corner");
        assert_eq!(band(&mut app, 110.0), vec![board], "the frame itself");
    }

    /// A lasso round a page frame's four corners takes the frame; an Alt band
    /// holding the frame whole takes off the layers selected inside it, and a
    /// Shift band toggles them, rather than acting on the frame; with the frame
    /// itself selected, both act on the frame.
    /// flip: `apply_marquee` taking frames whole in every mode → fails at "Alt
    /// takes the layer off"; keeping no frame whole in those modes → fails at
    /// "Alt takes the selected frame off".
    #[test]
    fn a_shift_or_alt_band_round_a_frame_acts_on_its_layers() {
        let ctx = crate::theme::test_context();
        let (mut app, board, a, _) = board_and_two(&ctx, true);
        let ring = [
            Point::new(-10.0, -10.0),
            Point::new(110.0, -10.0),
            Point::new(110.0, 110.0),
            Point::new(-10.0, 110.0),
        ];
        app.apply_marquee(
            ring[0],
            ring[2],
            MarqueeMode::Replace,
            &Default::default(),
            Some(&ring),
        );
        assert_eq!(app.session.selection.ids(), [board], "the lasso's frame");

        let mut base = crate::session::Selection::default();
        base.set(vec![a]);
        let band = |app: &mut MastikApp, mode| {
            app.apply_marquee(
                Point::new(-10.0, -10.0),
                Point::new(110.0, 110.0),
                mode,
                &base,
                None,
            );
            app.session.selection.ids().to_vec()
        };
        assert!(
            band(&mut app, MarqueeMode::Subtract).is_empty(),
            "Alt takes the layer off"
        );
        assert!(
            !band(&mut app, MarqueeMode::Toggle).contains(&board),
            "Shift toggles the layers, not the frame"
        );

        // With the frame itself selected, the band acts on the frame.
        let mut held = crate::session::Selection::default();
        held.set(vec![board]);
        let band = |app: &mut MastikApp, mode| {
            app.apply_marquee(
                Point::new(-10.0, -10.0),
                Point::new(110.0, 110.0),
                mode,
                &held,
                None,
            );
            app.session.selection.ids().to_vec()
        };
        assert!(
            band(&mut app, MarqueeMode::Subtract).is_empty(),
            "Alt takes the selected frame off"
        );
        assert!(
            band(&mut app, MarqueeMode::Toggle).is_empty(),
            "Shift toggles the selected frame, not its layers beside it"
        );
    }

    /// A clipping frame's layer past its edge is neither hit nor marqueed
    /// there; with the clip off it is both, as it shows.
    /// flip: `hit_test` without its `clipped_away` filter → fails at "not hit
    /// where it is clipped"; `apply_marquee` ignoring `clip_box` → fails at
    /// "nor marqueed".
    #[test]
    fn a_layer_a_frame_clips_away_is_neither_hit_nor_marqueed() {
        let ctx = crate::theme::test_context();
        for clip in [true, false] {
            let (mut app, _, _, b) = board_and_two(&ctx, clip);
            let hits = mastik_core::query::hit_test(
                &app.session.resolved,
                &app.session.doc,
                app.session.page,
                Point::new(155.0, 5.0),
                0.0,
            );
            assert_eq!(
                hits.contains(&b),
                !clip,
                "not hit where it is clipped ({clip})"
            );
            app.apply_marquee(
                Point::new(140.0, -5.0),
                Point::new(170.0, 15.0),
                MarqueeMode::Replace,
                &Default::default(),
                None,
            );
            let got = app.session.selection.ids().to_vec();
            assert_eq!(got.contains(&b), !clip, "nor marqueed ({clip})");
        }
    }

    /// A Shift or Alt band keeps the key layer while it stays selected, as
    /// Shift-click does.
    ///
    /// flip: `apply_marquee` not restoring `base`'s key → fails at "a Shift band
    /// keeps the key".
    #[test]
    fn a_shift_or_alt_marquee_keeps_the_key_layer() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x5A13);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("an artboard");
        // Ten wide, at x = 0, 20 and 40.
        let [a, b, c] = [0, 1, 2].map(|i| rect(&mut doc, &mut ids, board, i));
        app.session.adopt_document(doc, None);
        let band = |app: &mut MastikApp, x0: f64, x1: f64, mode| {
            let base = app.session.selection.clone();
            app.apply_marquee(
                Point::new(x0, -5.0),
                Point::new(x1, 15.0),
                mode,
                &base,
                None,
            );
            app.session.selection.key()
        };
        app.session.selection.set(vec![a, b]);
        app.session.selection.set_key(b);
        assert_eq!(
            band(&mut app, 35.0, 55.0, MarqueeMode::Toggle),
            Some(b),
            "a Shift band keeps the key"
        );
        assert!(app.session.selection.contains(c), "fixture: c added");
        assert_eq!(
            band(&mut app, 35.0, 55.0, MarqueeMode::Subtract),
            Some(b),
            "an Alt band keeps it"
        );
        assert_eq!(
            band(&mut app, 15.0, 25.0, MarqueeMode::Subtract),
            None,
            "until it is the layer taken away"
        );
    }
}

#[cfg(test)]
mod flex_drag_tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::container::{AlignItems, Display, Flex};
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// Moving one flex item past its neighbour's centre commits one `Reorder` and no
    /// `SetTransform`; short of it, an empty transaction; well below the frame, it leaves the frame.
    /// flip: delete `move_tx`'s reorder arm → fails at "one reorder" with an empty transaction.
    #[test]
    fn moving_a_flex_item_commits_a_reorder_and_nothing_else() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xF1D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, a, b, c) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let create = |id, parent, index, kind| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: None,
            name: None,
        };
        let rect = |w| NodeKind::Rect {
            size: Size::new(w, 30.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(
                frame,
                root,
                0,
                NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
            create(a, frame, 0, rect(40.0)),
            create(b, frame, 1, rect(60.0)),
            create(c, frame, 2, rect(20.0)),
            Operation::SetDisplay {
                id: frame,
                display: Some(Display::Flex(Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    align_items: AlignItems::Start,
                    ..Default::default()
                })),
            },
        ]))
        .expect("the row");
        app.session.adopt_document(doc, None);

        app.session.selection.set_one(a);
        let tx = app.move_tx(Vec2::new(70.0, 0.0));
        assert!(
            matches!(tx.0.as_slice(), [Operation::Reorder { id, index: 1 }] if *id == a),
            "one reorder: {tx:?}"
        );
        assert!(
            app.move_tx(Vec2::new(20.0, 0.0)).0.is_empty(),
            "short of the neighbour: nothing"
        );

        app.session.selection.set(vec![a, b]);
        let tx = app.move_tx(Vec2::new(70.0, 0.0));
        assert!(
            tx.0.is_empty(),
            "two items dropped short of their neighbour: nothing, and no translation \
             is stored: {tx:?}"
        );

        app.session.selection.set_one(a);
        let tx = app.move_tx(Vec2::new(0.0, 400.0));
        assert!(
            tx.0.iter()
                .any(|op| matches!(op, Operation::Reparent { id, .. } if *id == a)),
            "dragged out of the frame, it leaves: {tx:?}"
        );

        app.session.selection.set_one(a);
        let tx = app
            .move_preview_tx(Vec2::new(70.0, 0.0))
            .expect("a preview");
        assert!(
            tx.0.iter()
                .any(|op| matches!(op, Operation::SetTransform { id, .. } if *id == a))
                && tx
                    .0
                    .iter()
                    .any(|op| matches!(op, Operation::Reorder { .. })),
            "one item: under the hand, and its reorder: {tx:?}"
        );
        app.session.selection.set(vec![a, b]);
        let tx = app
            .move_preview_tx(Vec2::new(70.0, 0.0))
            .expect("a preview");
        assert_eq!(
            tx.0.iter()
                .filter(|op| matches!(op, Operation::SetTransform { .. }))
                .count(),
            2,
            "two items: both under the hand, as a block: {tx:?}"
        );
    }
}

#[cfg(test)]
mod bound_resize_tests {
    //! A resize handle dragged over a bound W detaches it and says so: a real drag through
    //! `canvas_ui`, `keep_size_bindings` cutting the binding, the floating status naming the variable.

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Cell, Document, IdSource, Mode, Operation, Transaction, VarKind, Variable};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const PPP: f32 = 1.0;

    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let time = ctx.input(|i| i.time) + 0.1;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| app.canvas_ui(ui),
        );
    }

    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A 100 × 60 rect with W bound to `size/w` (100), dragged by its right handle, detaches W and says so.
    /// flip: `variables_detached` reads from propagate's mark to the end → fails at "and said so".
    #[test]
    fn dragging_a_bound_width_detaches_it_and_says_so() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x2E8A);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (id, mode, var) = (ids.mint(), ids.mint_mode(), ids.mint_var());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 60.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "size/w".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(100.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("a rect and a number variable");
        let bind = mastik_core::build::bind_size_ops(&doc, id, [Some(var), None]);
        doc.apply(&Transaction(bind)).expect("W bound");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.session.camera.center = Point::new(50.0, 30.0);
        app.session.camera.zoom = 1.0;
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(app.session.doc.get(id).unwrap().size_vars()[0], Some(var));

        let at = |app: &MastikApp, w: Point| app.to_screen(w, RECT, PPP);
        let (from, to) = (Point::new(100.0, 30.0), Point::new(140.0, 30.0));
        let start = at(&app, from);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(start)]);
        frame(&ctx, &mut app, vec![button(start, true)]);
        for step in 1..=8 {
            let p = at(&app, from + (to - from) * (step as f64 / 8.0));
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        }
        let end = at(&app, to);
        frame(&ctx, &mut app, vec![button(end, false)]);
        frame(&ctx, &mut app, Vec::new());

        let doc = &app.session.doc;
        let w = match doc.get(id).unwrap().kind() {
            NodeKind::Rect { size, .. } => size.width,
            _ => unreachable!("a rect"),
        };
        assert!((w - 140.0).abs() < 1e-6, "resized to 140, got {w}");
        assert_eq!(doc.get(id).unwrap().size_vars()[0], None, "W detached");
        assert_eq!(app.session.status().text, "Detached size/w", "and said so");
    }
}
