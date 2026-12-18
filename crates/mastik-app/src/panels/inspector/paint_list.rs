//! The paint list cards: Fill (the Stroke card lives in `stroke.rs`), Group colours,
//! the one paint row they all draw, its hex field, the mixed row over a disagreeing
//! selection, the row drag, and the list writers and picker opening behind them.

use super::*;

impl MastikApp {
    /// **Group Colors** — every distinct colour inside the selection, listed as
    /// its own editable row.
    ///
    /// Editing a row recolours every use of that colour in scope, fills and
    /// strokes, in one transaction. Serves a multi-selection and a single
    /// container; the scope excludes a selected container itself
    /// ([`Self::group_color_scope`]). Gradients are listed under the solids, keyed
    /// by place (`PaintSlot::GroupGradient`) and edited through `build::repaint`.
    pub(super) fn inspector_group_colors(&mut self, ui: &mut egui::Ui) {
        let ids = self.group_color_scope();
        let colors = mastik_core::build::colors_in(&self.session.doc, &ids);
        let gradients = mastik_core::build::gradients_in(&self.session.doc, &ids);
        if colors.is_empty() && gradients.is_empty() {
            return;
        }
        let root = self.session.page;
        let mut select: Option<Vec<NodeId>> = None;
        self.panel(ui, Card::GroupColours, None, |app, ui| {
            for use_ in &colors {
                let key = use_.color.to_rgba8().to_u8_array();
                let brush = Brush::Solid(use_.color);
                // A census entry: no grip or eye, a count and a select button instead.
                let out = app.paint_row(
                    ui,
                    RowCtx {
                        id: root,
                        slot: PaintSlot::GroupColor(key),
                        visible: true,
                        grip: None,
                        reorderable: false,
                        census: Some(use_.nodes.len()),
                        mixed: None,
                        item: None,
                    },
                    &brush,
                );
                if out.select {
                    select = Some(use_.nodes.clone());
                }
            }
            // Under the solids, not interleaved: each list is sorted on its own.
            for use_ in &gradients {
                let out = app.paint_row(
                    ui,
                    RowCtx {
                        id: root,
                        slot: PaintSlot::GroupGradient(use_.at),
                        visible: true,
                        grip: None,
                        reorderable: false,
                        census: Some(use_.nodes.len()),
                        mixed: None,
                        item: None,
                    },
                    &use_.brush,
                );
                if out.select {
                    select = Some(use_.nodes.clone());
                }
            }
        });
        if let Some(ids) = select {
            self.select_by_color(ids);
        }
    }
    /// Replace the selection with every layer using one colour.
    ///
    /// Resets `entered_group`, since the new members can be anywhere in the tree.
    /// Locked layers are counted and not selected, and the message says so; when
    /// every match is locked nothing moves but the message.
    pub(crate) fn select_by_color(&mut self, ids: Vec<NodeId>) {
        if ids.is_empty() {
            return;
        }
        let counted = ids.len();
        let taken: Vec<NodeId> = ids
            .into_iter()
            .filter(|id| self.may_select_in_bulk(*id))
            .collect();
        let locked = counted - taken.len();
        if taken.is_empty() {
            self.session.info(match counted {
                1 => "The 1 layer with this colour is locked".to_string(),
                n => format!("All {n} layers with this colour are locked"),
            });
            return;
        }
        let n = taken.len();
        self.entered_group = None;
        self.session.selection.set(taken);
        self.session.info(match (n, locked) {
            (1, 0) => "Selected 1 layer with this colour".to_string(),
            (n, 0) => format!("Selected {n} layers with this colour"),
            (n, l) => format!("Selected {n} of {counted} layers with this colour — {l} locked"),
        });
    }
    // --- fill and stroke ---------------------------------------------------
    /// The Fill and Stroke panels for a scope, shown only where they have
    /// somewhere to write (`takes_paint`).
    pub(super) fn inspector_paint_panels(
        &mut self,
        ui: &mut egui::Ui,
        scope: PaintScope,
        fresh: bool,
    ) {
        let fills = self.fills_shown(scope);
        let strokes = self.strokes_shown(scope);
        let paints = match scope {
            PaintScope::Node(id) => match self.session.doc.get(id).map(|n| n.kind()) {
                Some(kind) => kind.takes_paint(),
                None => return,
            },
            PaintScope::Selection => {
                mastik_core::build::any_paint_in(&self.session.doc, self.session.selection.ids())
            }
        };
        if fresh {
            // Index-keyed Stroke chrome would now name another layer's stroke.
            self.forget_stroke_chrome();
        }
        if paints {
            self.inspector_fill(ui, scope, &fills, fresh);
            self.inspector_stroke(ui, scope, &strokes, fresh);
        }
    }
    /// The Fill panel, for one layer or for the whole selection.
    ///
    /// One row per fill, newest on top, and a `+` in the header that adds one. Rows
    /// open the detached picker, because a gradient has to be judged against the
    /// artwork. A disagreeing `shown` draws one stand-in row
    /// ([`Self::mixed_paint_row`]) writing each property to every paint in scope.
    fn inspector_fill(
        &mut self,
        ui: &mut egui::Ui,
        scope: PaintScope,
        shown: &PaintShown<Keyed<Fill>>,
        fresh: bool,
    ) {
        let fills = shown.list();
        // An instance's ghost rows are something to show.
        let ghosts = self.has_ghosts(scope.node(), |n| &n.paint().fills);
        self.sync_paint_collapse(Card::Fill, shown.unpainted() && !ghosts, fresh);
        let action = Some(if shown.is_mixed() {
            ui::HeadAction::inert(
                icon::PLUS,
                "These layers have different fills — no list to add to",
            )
        } else {
            ui::HeadAction::new(icon::PLUS, "Add a fill")
        });
        let targets = self.paint_style_targets(scope);
        let add = self.style_card(
            ui,
            Card::Fill,
            StyleSlot::Fills,
            &targets,
            action,
            |app, ui| {
                if shown.is_mixed() {
                    app.mixed_paint_row(ui, PaintList::Fill);
                    return;
                }
                // Asked before the empty list is: an instance that removed every item still has ghosts.
                let source = match scope {
                    PaintScope::Node(id) => app.source_list(id, |n| &n.paint().fills),
                    PaintScope::Selection => None,
                };
                if fills.is_empty() && source.as_ref().is_none_or(Vec::is_empty) {
                    ui::empty_note(ui, "No fill");
                    return;
                }
                let anchor = scope.anchor(app);
                let states = source
                    .as_ref()
                    .map(|s| mastik_core::reset::item_states(s, fills));
                let (mut remove, mut toggle, mut reset) = (None, None, None);
                let carrying = app.carrying(PaintList::Fill, anchor);
                let order = app.paint_order(ui, PaintList::Fill, anchor, fills.len());
                let mut slots = paint::Slots::default();
                for &index in &order {
                    let salt = ("fill-row", index);
                    let shown = app
                        .session
                        .doc
                        .resolve_brush(scope.drawn_at(app), &fills[index].brush)
                        .into_owned();
                    let (out, rect) = carried_unit(ui, carrying == Some(index), salt, |ui| {
                        app.paint_row(
                            ui,
                            RowCtx {
                                id: anchor,
                                slot: scope.slot(PaintList::Fill, index),
                                visible: fills[index].visible,
                                grip: Some((PaintList::Fill, index)),
                                reorderable: fills.len() > 1,
                                census: None,
                                mixed: None,
                                item: states.as_ref().map(|s| s[index]),
                            },
                            &shown,
                        )
                    });
                    slots.push(rect.top(), rect.bottom());
                    remove = remove.or(out.remove.then_some(index));
                    toggle = toggle.or(out.toggle.then_some(index));
                    reset = reset.or(out.reset.then_some(index));
                }
                // The main's fills this instance removed, as ghost rows.
                let mut restore = None;
                let mut pushed = None;
                for gone in source
                    .as_deref()
                    .map(|s| mastik_core::reset::removed_items(s, fills))
                    .unwrap_or_default()
                {
                    let lead = super::super::component::GhostLead::Chip;
                    let label = paint::source_label(&app.session.doc, &gone.brush);
                    match super::super::component::ghost_row(ui, lead, &label) {
                        Some(ui::ResetOrPush::Reset) => restore = Some(gone.id),
                        Some(ui::ResetOrPush::Push) => pushed = Some(gone.id),
                        None => {}
                    }
                }
                if let (Some(item), PaintScope::Node(id)) = (pushed, scope) {
                    let list = Operation::SetFills {
                        id,
                        fills: Vec::new(),
                    };
                    app.push_item_removal(id, &list, item);
                }
                if let Some((from, to)) = app.finish_paint_drag(ui, PaintList::Fill, anchor, slots)
                {
                    app.write_fill_list(scope, paint::reordered(fills, from, to));
                    let n = fills.len();
                    app.remap_paint_indices(anchor, PaintList::Fill, |i| {
                        paint::reordered_index(n, from, to, i)
                    });
                } else if let (Some(_), Some(src)) = (restore, source.as_deref()) {
                    // A ghost row's restore is the whole list back as the main has it.
                    app.past_rewrite(|app| app.write_fill_list(scope, src.to_vec()));
                } else if let (Some(item), Some(src)) =
                    (reset.map(|i| fills[i].id), source.as_deref())
                {
                    let list = mastik_core::reset::reset_item(src, fills, item);
                    app.past_rewrite(|app| app.write_fill_list(scope, list));
                } else if let Some(i) = toggle {
                    let mut next = fills.to_vec();
                    next[i].visible = !next[i].visible;
                    app.write_fill_list(scope, next);
                } else if let Some(i) = remove {
                    let mut next = fills.to_vec();
                    next.remove(i);
                    app.write_fill_list(scope, next);
                    app.remap_paint_indices(anchor, PaintList::Fill, |j| {
                        paint::removed_index(i, j)
                    });
                }
            },
        );
        if add {
            self.open_paint_panel(Card::Fill);
            let mut next = fills.to_vec();
            // Over a selection every layer gets this one id, so a main and its
            // instance added to together share the item.
            next.push(Keyed::new(
                self.session.ids.mint_item(),
                Fill {
                    brush: paint::new_solid().into(),
                    visible: true,
                },
            ));
            self.write_fill_list(scope, next);
            // Opened next frame by the row, which knows where it lands.
            self.pending_picker =
                Some((scope.anchor(self), scope.slot(PaintList::Fill, fills.len())));
        }
    }
    /// The one row a Fill or Stroke panel shows over a selection whose targets
    /// disagree: the colour they share or the mixed chip, an opacity, an eye, an `x`.
    ///
    /// The same [`Self::paint_row`], told which values it may not state; its grip
    /// is inert. The `x` clears every target, the way back to a live `+`.
    pub(super) fn mixed_paint_row(&mut self, ui: &mut egui::Ui, list: PaintList) {
        let target = list.target();
        let (brush, mixed) = self.mixed_row(target);
        let visible = self.mixed_visible(target);
        let anchor = self.session.page;
        let out = self.paint_row(
            ui,
            RowCtx {
                id: anchor,
                slot: PaintSlot::SelectionAll(target),
                visible,
                grip: Some((list, 0)),
                reorderable: false,
                census: None,
                mixed: Some(mixed),
                item: None,
            },
            &brush,
        );
        let ids = self.session.selection.ids().to_vec();
        let (noun, glyph) = match target {
            mastik_core::PaintTarget::Fill => ("Fill", icon::PAINT_BUCKET),
            mastik_core::PaintTarget::Stroke => ("Stroke", icon::STROKE),
        };
        if out.remove || out.toggle {
            self.session.name_step(noun, glyph);
        }
        if out.remove {
            let tx = match target {
                mastik_core::PaintTarget::Fill => mastik_core::build::set_fills_all(
                    &self.session.doc,
                    &ids,
                    &[],
                    &mut self.session.ids,
                ),
                mastik_core::PaintTarget::Stroke => mastik_core::build::set_strokes_all(
                    &self.session.doc,
                    &ids,
                    &[],
                    &mut self.session.ids,
                ),
            };
            self.commit_edit(tx);
            self.doc_now.picker = None;
        } else if out.toggle {
            let tx = match target {
                mastik_core::PaintTarget::Fill => {
                    mastik_core::build::edit_fills_all(&self.session.doc, &ids, |f| {
                        f.visible = !visible
                    })
                }
                mastik_core::PaintTarget::Stroke => {
                    mastik_core::build::edit_strokes_all(&self.session.doc, &ids, |s| {
                        s.visible = !visible
                    })
                }
            };
            self.commit_edit(tx);
        }
    }
    /// Renumber everything that names a paint by its index in `list`: the picker,
    /// the hex buffer, and for strokes the options popup, sides rows and dash
    /// buffer. `map` answers "where did the paint at this index go", `None` for
    /// one that has gone. Slots in the other list are left alone.
    pub(super) fn remap_paint_indices(
        &mut self,
        anchor: NodeId,
        list: PaintList,
        map: impl Fn(usize) -> Option<usize>,
    ) {
        let moved = |slot: PaintSlot| -> Option<PaintSlot> {
            match (slot, list) {
                (PaintSlot::Fill(i), PaintList::Fill) => map(i).map(PaintSlot::Fill),
                (PaintSlot::Duotone(i, end), PaintList::Fill) => {
                    map(i).map(|i| PaintSlot::Duotone(i, end))
                }
                (PaintSlot::Stroke(i), PaintList::Stroke) => map(i).map(PaintSlot::Stroke),
                (PaintSlot::Selection(t, i), l) if t == l.target() => {
                    map(i).map(|i| PaintSlot::Selection(t, i))
                }
                (untouched, _) => Some(untouched),
            }
        };
        self.remap_slots(anchor, moved);
        if list == PaintList::Stroke {
            self.popovers.stroke_menu = self.popovers.stroke_menu.and_then(&map);
            self.stroke_sides_open = self
                .stroke_sides_open
                .iter()
                .filter_map(|i| map(*i))
                .collect();
            self.popovers.stroke_dash_text = self
                .popovers
                .stroke_dash_text
                .take()
                .and_then(|(i, text)| map(i).map(|i| (i, text)));
        }
    }
    /// Which entry of `list` this panel is currently carrying, if any.
    ///
    /// Keyed on the anchor too: a drag whose selection changed carries nothing.
    pub(super) fn carrying(&self, list: PaintList, anchor: NodeId) -> Option<usize> {
        self.in_flight
            .paint_drag
            .as_ref()
            .filter(|d| d.list == list && d.anchor == anchor)
            .map(|d| d.from)
    }
    /// Advance a paint-row drag against the slots the panel laid out last frame,
    /// and return the model indices to draw the rows in.
    ///
    /// Runs before the rows are drawn, so the slot geometry is last frame's —
    /// exact, since reordering contents does not move the slots.
    pub(super) fn paint_order(
        &mut self,
        ui: &egui::Ui,
        list: PaintList,
        anchor: NodeId,
        n: usize,
    ) -> Vec<usize> {
        let y = ui.ctx().input(|i| i.pointer.interact_pos()).map(|p| p.y);
        let Some(drag) = self
            .in_flight
            .paint_drag
            .as_mut()
            .filter(|d| d.list == list && d.anchor == anchor)
        else {
            return paint::display_order(n, None);
        };
        if let Some(y) = y
            && !drag.slots.is_empty()
            && n > 0
        {
            let shown_at = n - 1 - drag.to.min(n - 1);
            drag.to = paint::landing(n, shown_at, drag.slots.gap(y));
        }
        paint::display_order(n, Some((drag.from, drag.to)))
    }
    /// Record the slots the rows just landed in, and resolve the drag on release
    /// into `(from, to)` model indices.
    ///
    /// `None` except on the release frame, and then only if the paint moved. The
    /// release is read from the pointer: a carried row's `Response`s are empty
    /// ([`carried_unit`]), so `drag_stopped` never arrives.
    pub(super) fn finish_paint_drag(
        &mut self,
        ui: &egui::Ui,
        list: PaintList,
        anchor: NodeId,
        slots: paint::Slots,
    ) -> Option<(usize, usize)> {
        {
            let drag = self
                .in_flight
                .paint_drag
                .as_mut()
                .filter(|d| d.list == list && d.anchor == anchor)?;
            drag.slots = slots;
        }
        if ui.ctx().input(|i| i.pointer.primary_down()) {
            ui::carry_cursor(ui.ctx());
            return None;
        }
        let drag = self.in_flight.paint_drag.take()?;
        (drag.to != drag.from).then_some((drag.from, drag.to))
    }
    /// Put a paint panel in the state its contents call for: closed with nothing in
    /// it, open with something.
    ///
    /// Asserted outright on a new subject and on the empty/non-empty transition
    /// otherwise, so a hand toggle within one selection wins.
    pub(in crate::panels) fn sync_paint_collapse(&mut self, card: Card, empty: bool, fresh: bool) {
        sync_paint_collapse(
            &mut self.collapsed_panels,
            &mut self.paint_auto_collapsed,
            card,
            empty,
            fresh,
        );
    }
    /// Whether the paint panels are looking at a different subject than the last
    /// frame that drew them, recording this one.
    ///
    /// Asked once per frame above [`Self::inspector_paint_panels`] and handed down:
    /// a panel that consumed the edge would leave the next told nothing happened.
    pub(super) fn paint_subject_changed(&mut self) -> bool {
        self.subject_changed("Fill")
    }

    /// Whether the panel `key` names is looking at a different subject than the
    /// last frame it asked, recording this one — one entry each in
    /// [`MastikApp::synced_selection`].
    pub(in crate::panels) fn subject_changed(&mut self, key: &'static str) -> bool {
        let now = self.session.selection.ids();
        if self.synced_selection.get(key).is_some_and(|s| s == now) {
            return false;
        }
        self.synced_selection.insert(key, now.to_vec());
        true
    }
    /// Open a paint panel because a `+` just put something in it.
    pub(in crate::panels) fn open_paint_panel(&mut self, card: Card) {
        open_paint_panel(
            &mut self.collapsed_panels,
            &mut self.paint_auto_collapsed,
            card,
        );
    }
    /// What the Stroke panel is showing for a scope: the layer's own list, the one
    /// the selection shares, or a disagreement.
    pub(in crate::panels) fn strokes_shown(&self, scope: PaintScope) -> PaintShown<Keyed<Stroke>> {
        match scope {
            // One layer never disagrees with itself.
            PaintScope::Node(id) => PaintShown::List(
                self.session
                    .display_node(id)
                    .map(|n| n.paint().strokes.clone())
                    .unwrap_or_default(),
            ),
            PaintScope::Selection => {
                mastik_core::build::shared_strokes(&self.session.doc, self.session.selection.ids())
            }
        }
    }
    /// What the Fill panel is showing for a scope, with each entry's visibility, so
    /// a write that only changes brushes does not switch a hidden paint back on.
    pub(in crate::panels) fn fills_shown(&self, scope: PaintScope) -> PaintShown<Keyed<Fill>> {
        match scope {
            PaintScope::Node(id) => PaintShown::List(
                self.session
                    .display_node(id)
                    .map(|n| n.paint().fills.clone())
                    .unwrap_or_default(),
            ),
            PaintScope::Selection => {
                mastik_core::build::shared_fills(&self.session.doc, self.session.selection.ids())
            }
        }
    }
    /// The stroke rows a scope is showing — none when they disagree, since a mixed
    /// panel draws no indexed row.
    pub(in crate::panels) fn strokes_in_scope(&self, scope: PaintScope) -> Vec<Keyed<Stroke>> {
        self.strokes_shown(scope).list().to_vec()
    }
    /// The fill rows a scope is showing. [`Self::strokes_in_scope`]'s twin.
    pub(in crate::panels) fn fills_in_scope(&self, scope: PaintScope) -> Vec<Keyed<Fill>> {
        self.fills_shown(scope).list().to_vec()
    }
    /// A transaction that rewrites the brush of **every** fill (or stroke) of every
    /// paint target in the selection.
    ///
    /// The mixed row's colour writes all come through here. None replaces a list,
    /// so none can cost a layer its second fill. `pub(crate)` for `picker::hex_row`
    /// and `picker::document_swatches`.
    pub(crate) fn edit_paints_all(
        &self,
        target: mastik_core::PaintTarget,
        brush_of: impl Fn(&Brush) -> Brush,
    ) -> Transaction {
        let (doc, ids) = (&self.session.doc, self.session.selection.ids());
        mastik_core::build::edit_brushes_all(doc, ids, target, brush_of)
    }
    /// Every fill in scope's value for one property, as shown — a [`Spread`].
    ///
    /// Through `display_node`, or a scrub on the mixed row would re-read the
    /// pre-gesture value every frame. As in `build::shared_over_fills`, a target
    /// with no fill disagrees with every value.
    pub(super) fn shown_over_fills<T>(&self, of: impl Fn(&Fill) -> T) -> Spread<T> {
        self.shown_over(|p| &p.fills, of)
    }
    /// [`Self::shown_over_fills`]'s twin for strokes, over the same targets —
    /// frames included, whose outline strokes.
    pub(super) fn shown_over_strokes<T>(&self, of: impl Fn(&Stroke) -> T) -> Spread<T> {
        self.shown_over(|p| &p.strokes, of)
    }
    /// The walk both `shown_over_*` are, so the `bare` fold has one home. Reads
    /// `display_node`, so a value mid-drag reads as what is on screen.
    fn shown_over<P, T>(
        &self,
        list: impl Fn(&mastik_core::Paint) -> &[Keyed<P>],
        of: impl Fn(&P) -> T,
    ) -> Spread<T> {
        let mut spread = Spread::default();
        for id in mastik_core::build::paint_targets(&self.session.doc, self.session.selection.ids())
        {
            let Some(node) = self.session.display_node(id) else {
                continue;
            };
            let paint = self.session.doc.resolved_paint(id, node.paint());
            let paints = list(&paint);
            // A bare target contributes no value, so it would read as agreement (§9.4).
            spread.bare |= paints.is_empty();
            spread.values.extend(paints.iter().map(|k| of(&k.value)));
        }
        spread
    }
    /// Every paint's brush, as shown — what the mixed row's controls and the picker read.
    fn shown_brushes(&self, target: mastik_core::PaintTarget) -> Spread<Brush> {
        match target {
            mastik_core::PaintTarget::Fill => self.shown_over_fills(|f| f.brush.drawn().clone()),
            mastik_core::PaintTarget::Stroke => {
                self.shown_over_strokes(|s| s.brush.drawn().clone())
            }
        }
    }
    /// What the mixed row says about itself, and what its controls operate from.
    /// The alpha is compared as a byte, the precision the hex field and the save
    /// format work in.
    pub(in crate::panels) fn mixed_row(
        &self,
        target: mastik_core::PaintTarget,
    ) -> (Brush, MixedRow) {
        let brushes = self.shown_brushes(target);
        let byte = |b: &Brush| (paint::alpha_of(b) * 255.0).round() as u8;
        let alpha = brushes.map(byte);
        let mixed = MixedRow {
            brush: brushes.agreed().is_none(),
            alpha: alpha.agreed().is_none(),
        };
        // `base`, not `agreed`: the controls need a real value while the row says "Mixed".
        let brush = brushes
            .base()
            .unwrap_or_else(|| paint::with_alpha(&paint::new_solid(), 1.0));
        (brush, mixed)
    }
    /// Whether any paint in scope is switched on — what the mixed row's eye shows.
    ///
    /// `any`, not `all`: with some hidden there is still ink, and the click hides
    /// the rest. `!= Some(false)` is that "any".
    pub(super) fn mixed_visible(&self, target: mastik_core::PaintTarget) -> bool {
        match target {
            mastik_core::PaintTarget::Fill => {
                self.shown_over_fills(|f| f.visible).agreed() != Some(false)
            }
            mastik_core::PaintTarget::Stroke => {
                self.shown_over_strokes(|s| s.visible).agreed() != Some(false)
            }
        }
    }
    /// A single paint row: swatch (opens the picker), hex, opacity, remove.
    /// Returns what the row's controls asked for ([`RowOut`]).
    ///
    /// The hex beside the swatch is a text field (a gradient's is a label that
    /// opens the picker). Hidden dims the row to [`HIDDEN_OPACITY`] but never the
    /// swatch: [`swatch`] masks its corners in the ground colour, which a
    /// multiplied opacity would turn translucent.
    pub(super) fn paint_row(&mut self, ui: &mut egui::Ui, ctx: RowCtx, brush: &Brush) -> RowOut {
        let RowCtx {
            id,
            slot,
            visible,
            grip,
            reorderable,
            census,
            mixed,
            item,
        } = ctx;
        let targeted = self
            .doc_now
            .picker
            .as_ref()
            .is_some_and(|p| p.node == id && p.slot == slot);
        let mut out = RowOut::default();
        let mut open = false;
        // Acted on below, outside the scope, since the closure holds `&mut self`.
        let mut enter_image = false;
        let anchor = ui.cursor().min;
        let scope = ui.scope(|ui| {
            ui.multiply_opacity(if visible { 1.0 } else { HIDDEN_OPACITY });
            ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let size = egui::vec2(ui.available_width() - ui::CONTROL_H - ui::CARD_COL_GAP, ui::CONTROL_H);
                // Asked before the field is laid out.
                let hot =
                    ui.rect_contains_pointer(egui::Rect::from_min_size(ui.cursor().min, size));
                field_row_active(ui, size, targeted, |ui| {
                    ui.spacing_mut().item_spacing.x = PAINT_CHIP_GAP;
                    if let Some((list, index)) = grip {
                        // Only the start is read here; once carried the responses are empty.
                        let g = ui::grip(ui, reorderable, size.y);
                        if g.drag_started() {
                            self.in_flight.paint_drag = Some(PaintDrag {
                                anchor: id,
                                list,
                                from: index,
                                to: index,
                                slots: paint::Slots::default(),
                            });
                            // The stroke menu's `Area` would not follow the row.
                            self.popovers.stroke_menu = None;
                            self.popovers.stroke_dash_text = None;
                        }
                    }
                    let stops = super::super::picker::ramp(brush);
                    // The row's content height; 28 would grow a bound row by 2.
                    const CHIP_ROW_H: f32 = ui::CONTROL_H - ui::FIELD_BORDER_H;
                    let unknown = mixed.is_some_and(|m| m.brush);
                    // Asked here so the `&mut self.thumbs` and `&self.canvas` borrows stay disjoint.
                    let thumb = match brush {
                        mastik_core::Brush::Image(img) if !unknown => {
                            self.thumbs
                                .texture(ui.ctx(), self.canvas.images(), &img.image, PAINT_CHIP)
                        }
                        // A pattern's chip is its source's thumbnail.
                        mastik_core::Brush::Pattern(p) if !unknown => {
                            self.pattern_swatch(ui.ctx(), p.source)
                        }
                        _ => None,
                    };
                    let paint = match paint::kind_of(brush) {
                        _ if unknown => Swatch::Mixed,
                        PaintKind::Solid => Swatch::Solid(stops[0].1),
                        // An undecodable or budget-deferred picture shows the ramp.
                        PaintKind::Image => match thumb {
                            Some(id) => Swatch::Picture {
                                id,
                                alpha: paint::image_alpha(brush),
                            },
                            None => Swatch::Ramp(&stops),
                        },
                        PaintKind::Pattern => match thumb {
                            Some(id) => Swatch::Picture {
                                id,
                                alpha: paint::alpha_of(brush),
                            },
                            None => Swatch::Ramp(&stops),
                        },
                        PaintKind::Mesh => match paint::mesh_corners(brush) {
                            Some(c) => Swatch::Mesh(c.map(ui::color_to_egui)),
                            None => Swatch::Ramp(&stops),
                        },
                        _ => Swatch::Ramp(&stops),
                    };
                    let chip = ui
                        .scope(|ui| {
                            ui.set_opacity(1.0);
                            swatch(ui, PAINT_CHIP, color::field(), paint)
                        })
                        .inner;
                    // An image's chip opens image editing, not the picker. Only the
                    // topmost visible picture is the mode's subject, and a lock makes
                    // `begin_image_edit` refuse.
                    let picture = !unknown && paint::kind_of(brush) == PaintKind::Image;
                    let locked_layer = mastik_core::query::is_effectively_locked(&self.session.doc, id);
                    let door = picture
                        && !locked_layer
                        && row_edits_the_mode_s_picture(&self.session.doc, id, slot);
                    // A row over several layers edits no one picture.
                    let several = matches!(
                        slot,
                        PaintSlot::Selection(..) | PaintSlot::SelectionAll(_)
                    );
                    let closed_tip = match several {
                        true => "Select one layer to edit its picture",
                        false => "Image paint — editing works on the topmost picture",
                    };
                    // A video's row says so, where a picture's says *Image*.
                    let video = paint::image_of(brush)
                        .and_then(|r| self.session.doc.image(&r.id))
                        .is_some_and(|e| e.format.is_video());
                    let edit_tip = match video {
                        true => "Edit this video — crop it, move it, scale it",
                        false => "Edit this picture — crop it, move it, scale it",
                    };
                    let chip = chip.on_hover_text(if unknown {
                        "These layers have different paints — pick one colour for all of them"
                    } else if picture && locked_layer {
                        "This layer is locked — unlock it to edit the picture"
                    } else if door {
                        edit_tip
                    } else if picture {
                        closed_tip
                    } else if matches!(brush, mastik_core::Brush::Pattern(_)) {
                        "Edit this pattern"
                    } else {
                        "Edit this paint"
                    });
                    if chip.clicked() {
                        if picture {
                            enter_image = true;
                        } else {
                            open = true;
                        }
                    }
                    let key = super::super::binding::FieldKey::Paint { id, slot };
                    let typing = matches!(&self.doc_now.paint_hex, Some((n, s, _)) if *n == id && *s == slot)
                        || self.vars.retype.as_ref().is_some_and(|r| r.key == key);
                    // Every layer bound, not all to one: the *Mixed* capsule.
                    let mixed_vars = self.field_mixed_vars(key).filter(|_| !typing);
                    // A bound or mixed chip's width: what the `%`, the × and the
                    // item slot leave, as they painted last pass; before that, at
                    // the `%` field's least width.
                    let trailing_id = ui.scope_id().with("paint-row-trailing");
                    let trailing_w = ui.ctx().data(|d| d.get_temp::<egui::Vec2>(trailing_id)).map_or_else(
                        || {
                            let slot_w = match item {
                                Some(_) => super::super::component::ITEM_SLOT_W + PAINT_CHIP_GAP,
                                None => 0.0,
                            };
                            ui.spacing().interact_size.x + PAINT_CHIP_GAP + ui::CLOSE_BUTTON_W + slot_w
                        },
                        |v| v.x,
                    );
                    let reserve = trailing_w + PAINT_CHIP_GAP;
                    let chip_w = |ui: &egui::Ui| (ui.available_width() - reserve).max(ui::CONTROL_H);
                    match paint::kind_of(brush) {
                        _ if let Some(vars) = &mixed_vars => {
                            let w = chip_w(ui);
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(w, CHIP_ROW_H), egui::Sense::hover());
                            self.mixed_chip(ui, key, vars, rect);
                        }
                        // An unknown colour always takes the hex, even over a gradient stand-in.
                        _ if unknown => self.paint_hex_field(ui, id, slot, brush, true),
                        // Bound, the chip replaces the hex until a key is typed onto it.
                        PaintKind::Solid => {
                            match self.field_var(key).filter(|_| !typing) {
                                Some(var) => {
                                    let w = chip_w(ui);
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(w, CHIP_ROW_H),
                                        egui::Sense::hover(),
                                    );
                                    self.field_chip(ui, key, var, rect);
                                }
                                None => self.paint_hex_field(ui, id, slot, brush, false),
                            }
                        }
                        // A clickable label, no hex, stepping into image editing.
                        PaintKind::Image => {
                            let word = egui::RichText::new(match video {
                                true => "Video".to_string(),
                                false => paint::label_of(brush),
                            })
                            .size(ui::CONTROL_PT)
                            .color(theme::text::strong());
                            let label = ui::label_act(ui, word, ui::LabelCut::Whole)
                                .on_hover_text(if door {
                                    edit_tip
                                } else if locked_layer {
                                    "This layer is locked — unlock it to edit the picture"
                                } else {
                                    closed_tip
                                });
                            if label.clicked() {
                                enter_image = true;
                            }
                        }
                        // The kind alone, as a gradient's row says it; the chip
                        // shows the source. A source that is gone turns it the
                        // warning ink.
                        PaintKind::Pattern => {
                            let doc = &self.session.doc;
                            let gone = match brush {
                                mastik_core::Brush::Pattern(p) => doc.get(p.source).is_none(),
                                _ => false,
                            };
                            let ink = match gone {
                                true => color::warn(),
                                false => theme::text::strong(),
                            };
                            let word = egui::RichText::new(paint::label_of(brush))
                                .size(ui::CONTROL_PT)
                                .color(ink);
                            let label = ui::label_act(ui, word, ui::LabelCut::Whole)
                                .on_hover_text(match gone {
                                    true => "The source was deleted. Pick another to draw again",
                                    false => "Edit this pattern",
                                });
                            if label.clicked() {
                                open = true;
                            }
                        }
                        _ => {
                            let word = egui::RichText::new(paint::label_of(brush))
                                .size(ui::CONTROL_PT)
                                .color(theme::text::strong());
                            let label = ui::label_act(ui, word, ui::LabelCut::Whole)
                                .on_hover_text("Edit this gradient");
                            if label.clicked() {
                                open = true;
                            }
                        }
                    }
                    let trailing = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // A census row ends in a count: no one paint to fade or remove.
                        if let Some(layers) = census {
                            ui.label(
                                egui::RichText::new(match layers {
                                    1 => "1 match".to_string(),
                                    n => format!("{n} matches"),
                                })
                                .size(ui::SMALL_PT)
                                .color(theme::text::dim()),
                            );
                            return;
                        }
                        // An instance's item slot: nothing, a dot, `+`, or ↺ on hover.
                        if let Some(state) = item {
                            out.reset = super::super::component::item_slot(ui, state, hot);
                        }
                        if icon_button_as(ui, icon::X, IconButton::RowAct, false, true)
                            .on_hover_text("Remove this paint")
                            .clicked()
                        {
                            out.remove = true;
                        }
                        let hazy = mixed.is_some_and(|m| m.alpha);
                        // A bound paint's `%` is the binding's multiplier, not the alpha drawn.
                        let bound_alpha = self.field_alpha(super::super::binding::FieldKey::Paint { id, slot });
                        let mut typed = f64::from(match bound_alpha {
                            Some(a) => a * 100.0,
                            None => paint::alpha_of(brush) * 100.0,
                        });
                        // `ui::bare_drag_value`'s parser drops a typed `%` on both branches.
                        let resp = ui::bare_drag_value(ui, &mut typed, |value| {
                            let value = value
                                .speed(ui::scrub(0.5))
                                .max_decimals(0)
                                .range(0.0..=100.0);
                            // egui appends a suffix after the formatter.
                            if hazy {
                                value.custom_formatter(|_, _| "Mixed".into())
                            } else {
                                value.suffix("%")
                            }
                        });
                        let pct = typed as f32;
                        match slot {
                            // Into each paint, not the slot's write, which would carry
                            // the stand-in brush to every layer.
                            PaintSlot::SelectionAll(target) => {
                                // Seeded from `Spread::base()`: the valve writes
                                // nothing until the number is moved. Called every
                                // frame, as the commit lands on the one it lets go.
                                let a = (pct / 100.0).clamp(0.0, 1.0);
                                let tx =
                                    self.edit_paints_all(target, move |b| paint::with_alpha(b, a));
                                self.name_slot_step(id, slot);
                                self.edit_valve(&resp, tx);
                                self.session.forget_step_name();
                            }
                            _ if bound_alpha.is_some() => {
                                let a = (pct / 100.0).clamp(0.0, 1.0);
                                let tx = self.rebind_alpha_tx(id, slot, a);
                                self.name_slot_step(id, slot);
                                self.edit_valve(&resp, tx);
                                self.session.forget_step_name();
                            }
                            _ => {
                                let next = paint::with_alpha(brush, pct / 100.0);
                                self.valve_slot(&resp, id, slot, next);
                            }
                        }
                    });
                    // Kept for the next pass's chip; a pass laid at another width is
                    // discarded, so the chip never shows overlapping the `%`.
                    let painted = trailing.response.rect.size();
                    if (painted.x - trailing_w).abs() > 0.5 {
                        ui.ctx().request_discard("paint row trailing width");
                    }
                    ui.ctx().data_mut(|d| d.insert_temp(trailing_id, painted));
                });
                // The eye sits outside the field: it is about the row, not the colour.
                if grip.is_some() {
                    let (glyph, tip) = if visible {
                        (icon::EYE, "Hide this paint")
                    } else {
                        (icon::EYE_SLASH, "Show this paint")
                    };
                    if ui::field_button(ui, glyph, ui::CONTROL_H, ui::FieldButton::Off)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        out.toggle = true;
                    }
                } else if let Some(layers) = census {
                    // The eye's slot: a reticle that selects the colour's layers.
                    if ui::field_button(
                        ui,
                        icon::SCAN,
                        ui::CONTROL_H,
                        ui::FieldButton::enabled_if(layers > 0),
                    )
                    .on_hover_text(match layers {
                        1 => "Select the layer using this colour".to_string(),
                        n => format!("Select all {n} layers using this colour"),
                    })
                    .clicked()
                    {
                        out.select = true;
                    }
                }
            });
            self.image_card_anchor(ui, id, slot, brush, mixed.is_some_and(|m| m.brush));
        });
        out.rect = scope.response.rect;
        // A `+` on the panel header asked for this row before it existed.
        if open || self.pending_picker.take_if(|p| *p == (id, slot)).is_some() {
            self.open_picker(ui, id, slot, anchor);
        }
        if enter_image && row_edits_the_mode_s_picture(&self.session.doc, id, slot) {
            self.begin_image_edit(id);
        }
        out
    }

    /// The editable hex for a solid paint row.
    ///
    /// Buffered and applied on defocus, so "6D" is not committed on the way to
    /// "6D8CD9". Any CSS colour reads (`colour_text`). Alpha is the row's opacity
    /// field. `mixed` shows the word, which does not parse, so typing over it needs
    /// no special case.
    pub(in crate::panels) fn paint_hex_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        mixed: bool,
    ) {
        let current = paint::stops_of(brush)[0].1;
        // A bound chip typed over hands its first key here to start the buffer.
        let key = super::super::binding::FieldKey::Paint { id, slot };
        let retyped = self.vars.retype.as_ref().is_some_and(|r| r.key == key);
        if let Some(rt) = self
            .vars
            .retype
            .as_mut()
            .filter(|r| r.key == key && r.focus)
        {
            rt.focus = false;
            self.doc_now.paint_hex = Some((id, slot, rt.text.clone()));
        }
        let bound = self.field_var(key);
        let editing = matches!(&self.doc_now.paint_hex, Some((n, s, _)) if *n == id && *s == slot);
        let mut text = match &self.doc_now.paint_hex {
            Some((_, _, buf)) if editing => buf.clone(),
            _ if mixed => "Mixed".to_string(),
            _ => hex_of(current),
        };
        let edit_id = egui::Id::unique(("paint-hex", id, format!("{slot:?}")));
        // `--name` is longer than any hex.
        let limit = if text.starts_with('-') {
            usize::MAX
        } else {
            ui::COLOUR_CHAR_LIMIT
        };
        // A refused `--name` tail dims as it is typed.
        use mastik_core::variable::VarKind;
        let font = egui::FontId::proportional(ui::CONTROL_PT);
        let table = self.session.doc.variables();
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
            let at =
                super::super::binding::refused(table, VarKind::Color, buf.as_str()).map(|r| r.1);
            super::super::binding::refusal_galley(ui, buf.as_str(), at, &font)
        };
        // As tall as the paint row it sits in.
        let row_h = ui
            .max_rect()
            .height()
            .min(ui::CONTROL_H - ui::FIELD_BORDER_H);
        let pad = ui::edit_frame(ui, &font, row_h, 0.0);
        let out = pad.show(
            ui,
            ui::HEX_FIELD_W,
            pad.single_line(&mut text)
                .id(edit_id)
                .char_limit(limit)
                .font(font.clone())
                .layouter(&mut layouter),
        );
        let at = super::super::binding::refused(table, VarKind::Color, &text).map(|r| r.1);
        super::super::binding::underline_refusal(ui, &out, at);
        let resp = out.response;
        if retyped && !resp.has_focus() && editing {
            resp.request_focus();
        }
        if retyped && resp.gained_focus() {
            self.vars.retype = None;
            super::super::binding::caret_to_end(ui.ctx(), edit_id, &text);
        } else {
            ui::select_all_on_focus(ui, &resp, &text);
        }
        if resp.gained_focus() || resp.changed() {
            self.doc_now.paint_hex = Some((id, slot, text.clone()));
        }
        // `Enter` on a refused `--` goes back through the retype buffer, which
        // refocuses it, since a single-line `TextEdit` drops focus.
        let refused_enter =
            resp.lost_focus() && at.is_some() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if refused_enter {
            self.vars.retype = Some(super::super::binding::Retype {
                key,
                text: text.clone(),
                focus: true,
            });
        }
        if resp.has_focus() || retyped || refused_enter {
            self.bind_typing(ui.ctx(), key, &text, resp.rect);
        }
        if resp.secondary_clicked()
            && let Some(at) = resp.interact_pointer_pos()
            && !mixed
        {
            self.vars.field_menu = Some((key, at, resp.rect));
        }
        // On every way out, `Escape` included; falling back to `hex_of` strips a typed `#`.
        if resp.lost_focus() && !refused_enter {
            self.doc_now.paint_hex = None;
        }
        // Not valved: `6D8` is a real colour on the way to `6D8CD9`.
        if ui::defocus_commits(&resp) {
            // Compared as bytes: an off-lattice colour would round-trip changed by a
            // bare click, and `lost_focus()` fires on two frames. `mixed` always
            // writes. A hex over a binding is a literal that detaches it, so a bound
            // field writes outright rather than through `edited_brush`.
            // A typed alpha sets the opacity too; a colour without one keeps it.
            let unchanged = !mixed && bound.is_none() && colour_text::matches(&text, current);
            let typed = colour_text::parse(&text);
            if let Some(why) = colour_text::refusal(&text) {
                self.session.info(why);
            }
            let typed_alpha = typed.and_then(|t| t.alpha).filter(|_| slot.takes_alpha());
            if let Some(t) = typed.filter(|_| !unchanged) {
                let rgb = t.color(1.0);
                self.remember_colour(rgb);
                if bound.is_some() {
                    let lit = rgb.with_alpha(typed_alpha.unwrap_or(current.components[3]));
                    let ids = match slot {
                        PaintSlot::Selection(..) => self.session.selection.ids().to_vec(),
                        _ => vec![id],
                    };
                    let (target, index) = match slot {
                        PaintSlot::Fill(i) => (PaintTarget::Fill, i),
                        PaintSlot::Stroke(i) => (PaintTarget::Stroke, i),
                        PaintSlot::Selection(t, i) => (t, i),
                        _ => return,
                    };
                    let tx = mastik_core::build::set_brush_at_all(
                        &self.session.doc,
                        &ids,
                        target,
                        index,
                        |_, _| lit.into(),
                    );
                    self.name_slot_step(id, slot);
                    self.commit_edit(tx);
                    return;
                }
                // Without a typed alpha, each paint keeps its own opacity.
                if let PaintSlot::SelectionAll(target) = slot {
                    let tx = self.edit_paints_all(target, move |b| {
                        Brush::Solid(
                            rgb.with_alpha(typed_alpha.unwrap_or_else(|| paint::alpha_of(b))),
                        )
                    });
                    self.name_slot_step(id, slot);
                    self.commit_edit(tx);
                    return;
                }
                let alpha = typed_alpha.unwrap_or(current.components[3]);
                let next = paint::with_stops(brush, vec![(0.0, rgb.with_alpha(alpha))]);
                self.write_slot(id, slot, next);
            }
        }
    }
    /// Carry the picker and the hex buffer across a renumbering of an index-keyed
    /// list, or drop them where the row they named went.
    pub(super) fn remap_slots(
        &mut self,
        anchor: NodeId,
        moved: impl Fn(PaintSlot) -> Option<PaintSlot>,
    ) {
        let next = self
            .doc_now
            .picker
            .as_ref()
            .filter(|p| p.node == anchor)
            .map(|p| moved(p.slot));
        match next {
            Some(None) => self.doc_now.picker = None,
            Some(Some(slot)) => {
                if let Some(p) = &mut self.doc_now.picker {
                    p.slot = slot;
                }
            }
            None => {}
        }
        if let Some((node, slot, buf)) = self.doc_now.paint_hex.take() {
            // A buffer hanging off another node is not in this list at all.
            self.doc_now.paint_hex = if node == anchor {
                moved(slot).map(|slot| (node, slot, buf))
            } else {
                Some((node, slot, buf))
            };
        }
    }
    /// A single colour as a colour field draws it ([`ui::COLOUR_CHIP`], hex,
    /// opacity), not the Fill row's larger paint chip, for a shadow
    /// ([`PaintSlot::Effect`]), a layout grid ([`PaintSlot::Grid`]), an overlay's
    /// shade ([`PaintSlot::Backdrop`]) or a duotone end ([`PaintSlot::Duotone`],
    /// which passes `alpha` false: its alpha is not read).
    /// `tip` names what the chip edits.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::panels) fn slot_color_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: PaintSlot,
        size: egui::Vec2,
        color: mastik_core::peniko::Color,
        alpha: bool,
        tip: &'static str,
    ) {
        let targeted = self
            .doc_now
            .picker
            .as_ref()
            .is_some_and(|p| p.node == id && p.slot == slot);
        let mut open = false;
        let anchor = ui.cursor().min;
        field_row_active(ui, size, targeted, |ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            // Outside the caller's fade, for `paint_row`'s corner-mask reason.
            let chip = ui
                .scope(|ui| {
                    ui.set_opacity(1.0);
                    swatch(
                        ui,
                        ui::COLOUR_CHIP,
                        color::field(),
                        Swatch::Solid(ui::color_to_egui(color)),
                    )
                })
                .inner;
            if chip.on_hover_text(tip).clicked() {
                open = true;
            }
            let brush = Brush::Solid(color);
            self.paint_hex_field(ui, id, slot, &brush, false);
            if !alpha {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut pct = f64::from(color.components[3]) * 100.0;
                let resp = ui::bare_drag_value(ui, &mut pct, |d| {
                    d.suffix("%")
                        .speed(ui::scrub(0.5))
                        .max_decimals(0)
                        .range(0.0..=100.0)
                });
                let next = Brush::Solid(color.with_alpha((pct / 100.0) as f32));
                self.valve_slot(&resp, id, slot, next);
            });
        });
        if open {
            self.open_picker(ui, id, slot, anchor);
        }
    }
    /// Replace a scope's fill (or stroke) list outright — the panel's one list writer.
    ///
    /// Over a selection `list` is an edit of the shared `anchor`, which `all`
    /// retargets onto each target's own item ids. No empty-transaction guard:
    /// `commit_inner` drops one.
    fn write_paint_list<P>(
        &mut self,
        scope: PaintScope,
        list: Vec<Keyed<P>>,
        anchor: Vec<Keyed<P>>,
        one: impl Fn(NodeId, Vec<Keyed<P>>) -> Operation,
        all: impl Fn(
            &mastik_core::Document,
            &[NodeId],
            &[Keyed<P>],
            &[Keyed<P>],
            &mut mastik_core::IdSource,
        ) -> Transaction,
    ) {
        let tx = match scope {
            PaintScope::Node(id) => Transaction(vec![one(id, list)]),
            PaintScope::Selection => all(
                &self.session.doc,
                self.session.selection.ids(),
                &anchor,
                &list,
                &mut self.session.ids,
            ),
        };
        self.commit_edit(tx);
    }
    /// The layers a Fill or Stroke card in `scope` writes — what its style is
    /// read off and applied to.
    pub(super) fn paint_style_targets(&self, scope: PaintScope) -> Vec<NodeId> {
        match scope {
            PaintScope::Node(id) => vec![id],
            PaintScope::Selection => {
                mastik_core::build::paint_targets(&self.session.doc, self.session.selection.ids())
            }
        }
    }
    pub(super) fn write_fill_list(&mut self, scope: PaintScope, fills: Vec<Keyed<Fill>>) {
        let anchor = self.fills_in_scope(scope);
        if !self.session.has_step_name() {
            self.session.name_step("Fill", icon::PAINT_BUCKET);
        }
        self.write_paint_list(
            scope,
            fills,
            anchor,
            |id, fills| Operation::SetFills { id, fills },
            mastik_core::build::retarget_fills_all,
        );
    }
    pub(super) fn write_strokes(&mut self, scope: PaintScope, strokes: Vec<Keyed<Stroke>>) {
        let anchor = self.strokes_in_scope(scope);
        if !self.session.has_step_name() {
            self.session.name_step("Stroke", icon::STROKE);
        }
        self.write_paint_list(
            scope,
            strokes,
            anchor,
            |id, strokes| Operation::SetStrokes { id, strokes },
            mastik_core::build::retarget_strokes_all,
        );
    }
    /// Open (or retarget) the detached picker on a slot.
    ///
    /// A new picker lands in the popover lane, a little above `anchor`, the top-left
    /// of the row it came from; where it was last dragged is not remembered
    /// (`Picker::spawn`). An already-open picker keeps its position and is retargeted.
    pub(crate) fn open_picker(
        &mut self,
        ui: &egui::Ui,
        id: NodeId,
        slot: PaintSlot,
        anchor: egui::Pos2,
    ) {
        match &mut self.doc_now.picker {
            Some(p) => p.retarget(id, slot),
            None => {
                let screen = ui.ctx().input(|i| i.content_rect());
                let left = screen.min.x + ui::SCREEN_MARGIN;
                let top = screen.min.y + ui::SCREEN_MARGIN;
                // Left of the cards and of any open popover, a popover's gap away.
                let from = self.picker_lane_right(ui.ctx());
                let spawn = egui::pos2(
                    (from - super::super::picker::WIDTH - crate::app::POPOVER_GAP).max(left),
                    // A little above the row, clear of the bottom edge.
                    (anchor.y - 40.0).clamp(
                        top,
                        (screen.max.y - super::super::picker::HEIGHT_HINT).max(top),
                    ),
                );
                self.doc_now.picker = Some(Picker::new(id, slot, spawn));
            }
        }
    }
}

#[cfg(test)]
mod paint_hex_field_tests {
    //! What a bare click through the hex field costs.

    use super::*;

    /// `drive_exiting` by the ordinary door, which is `Enter`.
    fn drive(typed: Option<&str>) -> ([f32; 4], usize) {
        let (colour, depth, _) = drive_exiting(typed, egui::Key::Enter);
        (colour, depth)
    }

    /// Drive the field once, optionally typing `typed`, leave it by pressing `exit`, and report the
    /// colour, the undo depth and whether the buffer survived. A fresh `egui::Context` per run, or
    /// the second run's click never takes focus.
    fn drive_exiting(typed: Option<&str>, exit: egui::Key) -> ([f32; 4], usize, bool) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = crate::app::MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xC0);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(80.0, 40.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    // Off the 8-bit lattice, the only kind of colour quantisation shows on.
                    brush: Brush::Solid(mastik_core::peniko::Color::new([0.5, 0.25, 0.125, 1.0]))
                        .into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);

        let brush = app.session.doc.get(id).unwrap().paint().fills[0]
            .brush
            .literal()
            .expect("the fixture's fill is literal")
            .clone();
        let at = egui::Pos2::new(20.0, 20.0);
        let frame = |app: &mut crate::app::MastikApp, events: Vec<egui::Event>| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| app.paint_hex_field(ui, id, PaintSlot::Fill(0), &brush, false),
            );
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
        assert!(
            app.doc_now.paint_hex.is_some(),
            "the click has to reach the field, or this drives nothing"
        );
        if let Some(t) = typed {
            // `select_all_on_focus` has selected the seeded text, so this replaces it.
            frame(&mut app, vec![egui::Event::Text(t.into())]);
        }
        // One more frame than `lost_focus()` is true on, so the settling frame is driven too.
        for _ in 0..3 {
            frame(
                &mut app,
                vec![egui::Event::Key {
                    key: exit,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
        }
        let brush = app.session.doc.get(id).expect("a live node").paint().fills[0]
            .brush
            .literal()
            .expect("the fill stays literal");
        (
            paint::stops_of(brush)[0].1.components,
            app.session.history.undo_depth(),
            app.doc_now.paint_hex.is_some(),
        )
    }

    /// A click into the hex field that types nothing changes nothing: not the colour, the undo
    /// history or the saved bytes (the text is seeded from 8-bit `ui::hex_of`, so compare bytes).
    /// The typed edit is the control.
    #[test]
    fn a_bare_click_through_the_hex_field_changes_nothing() {
        let (colour, depth) = drive(None);
        assert_eq!(
            colour,
            [0.5, 0.25, 0.125, 1.0],
            "a bare click does not change the colour"
        );
        assert_eq!(depth, 0, "and spends no undo step");

        let (typed, depth) = drive(Some("336699"));
        let want = mastik_core::peniko::Color::from_rgba8(0x33, 0x66, 0x99, 255).components;
        assert!(
            typed
                .iter()
                .zip(want.iter())
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "control: a typed colour is written — got {typed:?}, wanted {want:?}"
        );
        assert_eq!(depth, 1, "control: and once, not twice");
    }

    /// A typed `RRGGBBAA` writes its alpha as the fill's opacity; a six-digit hex keeps it.
    /// flip: `typed_alpha` forced to `None` → fails at the eight-digit alpha.
    #[test]
    fn an_eight_digit_hex_sets_the_opacity_too() {
        let (colour, depth) = drive(Some("33669980"));
        assert!(
            (colour[3] - 128.0 / 255.0).abs() < 1e-6,
            "the eight-digit alpha lands — got {colour:?}"
        );
        assert!(
            (colour[0] - 0x33 as f32 / 255.0).abs() < 1e-6,
            "with its colour"
        );
        assert_eq!(depth, 1);
        let (colour, _) = drive(Some("336699"));
        assert_eq!(colour[3], 1.0, "control: a six-digit hex keeps the opacity");
        // The fixture is `[0.5, 0.25, 0.125]`, which `hex_of` rounds to `804020`: an alpha
        // typed over the same colour is still a change.
        let (colour, depth) = drive(Some("80402040"));
        assert!(
            (colour[3] - 64.0 / 255.0).abs() < 1e-6,
            "an alpha-only edit lands"
        );
        assert_eq!(depth, 1);
    }

    /// `Escape` abandons a typed colour: `lost_focus()` alone reads a cancel as a confirm, so
    /// `ui::defocus_commits` says the rule once. It drives the field alone and cannot see the
    /// `Escape` ladder in `MastikApp::escape`.
    #[test]
    fn escape_abandons_a_typed_hex_instead_of_committing_it() {
        let (colour, depth, buffered) = drive_exiting(Some("336699"), egui::Key::Escape);
        assert_eq!(
            colour,
            [0.5, 0.25, 0.125, 1.0],
            "Escape left the colour alone"
        );
        assert_eq!(depth, 0, "and spent no undo step doing it");
        assert!(
            !buffered,
            "and dropped the buffer, so the next click into the row does not \
             reopen the abandoned text"
        );
    }
}
