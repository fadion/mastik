//! The Stroke card: one two-row unit per stroke, the options popover behind each
//! unit, the dash list, and the writes that keep several layers' strokes agreeing.

use super::*;

impl MastikApp {
    /// The Stroke panel: one two-row unit per stroke — its colour, then its
    /// position, weight and the button holding the rest.
    ///
    /// The two rows travel together through a reorder. Over a disagreeing
    /// selection it collapses to one stand-in unit, as [`Self::inspector_fill`]
    /// does, plus [`Self::mixed_stroke_properties`].
    pub(super) fn inspector_stroke(
        &mut self,
        ui: &mut egui::Ui,
        scope: PaintScope,
        shown: &PaintShown<Keyed<Stroke>>,
        fresh: bool,
    ) {
        let strokes = shown.list();
        let ghosts = self.has_ghosts(scope.node(), |n| &n.paint().strokes);
        let brushed = match scope {
            PaintScope::Node(id) => self.session.doc.get(id).and_then(|n| n.brush()).is_some(),
            PaintScope::Selection => false,
        };
        self.sync_paint_collapse(
            Card::Stroke,
            shown.unpainted() && !ghosts && !brushed,
            fresh,
        );
        let action = Some(if shown.is_mixed() {
            ui::HeadAction::inert(
                icon::PLUS,
                "These layers have different strokes — no list to add to",
            )
        } else {
            ui::HeadAction::new(icon::PLUS, "Add a stroke")
        });
        let targets = self.paint_style_targets(scope);
        let add = self.style_card(
            ui,
            Card::Stroke,
            StyleSlot::Strokes,
            &targets,
            action,
            |app, ui| {
                // A live brush heads the section; the strokes it stands in for
                // stay, dimmed, so removing it gives them back as they were.
                let dimmed = match scope {
                    PaintScope::Node(id) => app.brush_row(ui, id),
                    PaintScope::Selection => false,
                };
                if dimmed {
                    ui.multiply_opacity(HIDDEN_OPACITY);
                }
                if shown.is_mixed() {
                    paint_unit(
                        ui,
                        app,
                        true,
                        |app, ui| app.mixed_paint_row(ui, PaintList::Stroke),
                        |app, ui| app.mixed_stroke_properties(ui, scope),
                    );
                    return;
                }
                let source = match scope {
                    PaintScope::Node(id) => app.source_list(id, |n| &n.paint().strokes),
                    PaintScope::Selection => None,
                };
                if strokes.is_empty() && source.as_ref().is_none_or(Vec::is_empty) {
                    if brushed {
                        return;
                    }
                    ui::empty_note(ui, "No stroke");
                    return;
                }
                let anchor = scope.anchor(app);
                let states = source
                    .as_ref()
                    .map(|s| mastik_core::reset::item_states(s, strokes));
                let (mut remove, mut toggle, mut reset) = (None, None, None);
                let mut edit: Option<(usize, Stroke)> = None;
                let carrying = app.carrying(PaintList::Stroke, anchor);
                let order = app.paint_order(ui, PaintList::Stroke, anchor, strokes.len());
                let mut slots = paint::Slots::default();
                for (pos, &index) in order.iter().enumerate() {
                    let s = &strokes[index];
                    let shown = app
                        .session
                        .doc
                        .resolve_brush(scope.drawn_at(app), &s.brush)
                        .into_owned();
                    let salt = ("stroke-row", index);
                    let last = pos + 1 == order.len();
                    let ((out, changed), rect) =
                        carried_unit(ui, carrying == Some(index), salt, |ui| {
                            paint_unit(
                                ui,
                                app,
                                last,
                                |app, ui| {
                                    app.paint_row(
                                        ui,
                                        RowCtx {
                                            id: anchor,
                                            slot: scope.slot(PaintList::Stroke, index),
                                            visible: s.visible,
                                            grip: Some((PaintList::Stroke, index)),
                                            reorderable: strokes.len() > 1,
                                            census: None,
                                            mixed: None,
                                            item: states.as_ref().map(|s| s[index]),
                                        },
                                        &shown,
                                    )
                                },
                                |app, ui| app.stroke_properties(ui, scope, index, s),
                            )
                        });
                    slots.push(rect.top(), rect.bottom());
                    remove = remove.or(out.remove.then_some(index));
                    toggle = toggle.or(out.toggle.then_some(index));
                    edit = edit.or(changed.map(|s| (index, s)));
                    reset = reset.or(out.reset.then_some(index));
                }
                // The main's strokes this instance removed, as ghost rows.
                let mut restore = None;
                let mut pushed = None;
                for gone in source
                    .as_deref()
                    .map(|s| mastik_core::reset::removed_items(s, strokes))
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
                    let list = Operation::SetStrokes {
                        id,
                        strokes: Vec::new(),
                    };
                    app.push_item_removal(id, &list, item);
                }
                if let Some((from, to)) =
                    app.finish_paint_drag(ui, PaintList::Stroke, anchor, slots)
                {
                    app.write_strokes(scope, paint::reordered(strokes, from, to));
                    // Index-keyed chrome is renumbered so open popups follow their stroke.
                    let n = strokes.len();
                    app.remap_paint_indices(anchor, PaintList::Stroke, |i| {
                        paint::reordered_index(n, from, to, i)
                    });
                } else if let (Some(_), Some(src)) = (restore, source.as_deref()) {
                    app.past_rewrite(|app| app.write_strokes(scope, src.to_vec()));
                } else if let (Some(item), Some(src)) =
                    (reset.map(|i| strokes[i].id), source.as_deref())
                {
                    let list = mastik_core::reset::reset_item(src, strokes, item);
                    app.past_rewrite(|app| app.write_strokes(scope, list));
                } else if let Some(i) = toggle {
                    let mut next = strokes.to_vec();
                    next[i].visible = !next[i].visible;
                    app.write_strokes(scope, next);
                } else if let Some(i) = remove {
                    let mut next = strokes.to_vec();
                    next.remove(i);
                    app.write_strokes(scope, next);
                    app.remap_paint_indices(anchor, PaintList::Stroke, |j| {
                        paint::removed_index(i, j)
                    });
                } else if let Some((i, s)) = edit {
                    let mut next = strokes.to_vec();
                    next[i].value = s;
                    app.write_strokes(scope, next);
                }
            },
        );
        if add {
            self.open_paint_panel(Card::Stroke);
            let mut next = strokes.to_vec();
            next.push(Keyed::new(
                self.session.ids.mint_item(),
                Stroke {
                    brush: paint::new_solid().into(),
                    ..Default::default()
                },
            ));
            self.write_strokes(scope, next);
            self.pending_picker = Some((
                scope.anchor(self),
                scope.slot(PaintList::Stroke, strokes.len()),
            ));
        }
    }
    /// The stroke-position cells, for both stroke rows: three square cells each
    /// drawing where the band sits on the outline ([`ui::StrokeGlyph::Align`]).
    ///
    /// `shown` is `None` when the strokes disagree, and nothing is lit. With
    /// `aligns` false (an open shape) Inside and Outside are dim with their reason
    /// and Centre stays. Returns what was picked this frame.
    pub(super) fn align_cells(
        ui: &mut egui::Ui,
        aligns: bool,
        shown: Option<StrokeAlign>,
    ) -> Option<StrokeAlign> {
        let lit = shown
            .and_then(|a| ALIGN_CELLS.iter().position(|(c, _)| *c == a))
            .unwrap_or(ALIGN_CELLS.len());
        let live = |i: usize| aligns || ALIGN_CELLS[i].0 == StrokeAlign::Center;
        ui::segmented_tipped(
            ui,
            ui::segmented_square_w(ALIGN_CELLS.len()),
            ui::SEGMENT_CELL_H,
            ALIGN_CELLS.len(),
            lit,
            live,
            |i| match live(i) {
                true => ALIGN_CELLS[i].1,
                false => OPEN_ALIGN_REASON,
            },
            |p, i, rect, on| {
                let g = ui::StrokeGlyph::Align(ALIGN_CELLS[i].0);
                paint_stroke_cell(p, rect, g, ui::segment_ink_live(on, live(i)));
            },
        )
        .map(|i| ALIGN_CELLS[i].0)
    }
    /// The mixed unit's second row: the position and the weight every stroke in
    /// scope shares, or "Mixed" for whichever they do not — laid out exactly as the
    /// per-stroke row, its two buttons dimmed rather than dropped (they have no
    /// mixed reading and are keyed by list index), keeping the widths.
    pub(super) fn mixed_stroke_properties(&mut self, ui: &mut egui::Ui, scope: PaintScope) {
        let ids = self.session.selection.ids().to_vec();
        let align = self.shown_over_strokes(|s| s.align);
        let widths = self.shown_over_strokes(|s| s.width);
        let shared_align = align.agreed();
        let shared_width = widths.agreed();
        let aligns = self.stroke_rule(scope, mastik_core::geometry::stroke_align_applies);
        let mut picked: Option<StrokeAlign> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            picked = Self::align_cells(ui, aligns, shared_align);
            // Dragged from `Spread::base`, not zero, so a scrub over a `bare` target accumulates.
            let mut width = shared_width.or_else(|| widths.base()).unwrap_or(0.0);
            let rw = value_field(
                ui,
                egui::vec2(
                    ui.available_width() - ui::CONTROL_H * 2.0 - ui::CARD_COL_GAP * 2.0,
                    ui::CONTROL_H,
                ),
                Prefix::Icon(icon::STROKE_WEIGHT),
                &mut width,
                Scrub::whole(0.5).range(0.0..=ui::MAX_STROKE_WIDTH),
                |d| {
                    if shared_width.is_none() {
                        return d.custom_formatter(|_, _| "Mixed".into());
                    }
                    d.custom_formatter(ui::number(2))
                },
            )
            .on_hover_text("Weight of every stroke in the selection");
            if ui::interacting(&rw) {
                // Weight is master over per-side widths (`weight_all_tx`).
                let tx = weight_all_tx(&self.session.doc, &ids, width);
                self.named_valve("Stroke weight", icon::STROKE_WEIGHT, &rw, tx);
            }
            ui::field_button(
                ui,
                icon::SLIDERS_HORIZONTAL,
                ui::CONTROL_H,
                ui::FieldButton::Disabled,
            )
            .on_hover_text("One stroke at a time: dash, trim, width, cap, join and ends");
            ui::field_button(
                ui,
                icon::SIDES_SEPARATE,
                ui::CONTROL_H,
                ui::FieldButton::Disabled,
            )
            .on_hover_text("One stroke at a time: which sides the stroke is on");
        });
        if let Some(a) = picked {
            let tx = mastik_core::build::edit_strokes_all(&self.session.doc, &ids, |s| s.align = a);
            self.session.name_step("Stroke position", icon::SQUARE_HALF);
            self.commit_edit(tx);
        }
    }
    /// One stroke's second row: where the width sits relative to the outline, the
    /// width itself, the sides button and the options button
    /// ([`Self::stroke_menu_popup`]).
    ///
    /// Returns the stroke as edited, or `None`; the caller owns the list and
    /// writes it.
    pub(super) fn stroke_properties(
        &mut self,
        ui: &mut egui::Ui,
        scope: PaintScope,
        index: usize,
        stroke: &Stroke,
    ) -> Option<Stroke> {
        let aligns = self.stroke_rule(scope, mastik_core::geometry::stroke_align_applies);
        let sides_apply = self.stroke_rule(scope, mastik_core::geometry::stroke_sides_apply);
        let joins = self.stroke_rule(scope, mastik_core::geometry::stroke_join_applies);
        // Open, not "open or set": a collapsed row keeps its setting (`FieldButton::Set`).
        let shown = sides_apply && self.stroke_sides_open.contains(&index);
        let mut out = None;
        let dim = if stroke.visible { 1.0 } else { HIDDEN_OPACITY };
        ui.scope(|ui| {
            ui.multiply_opacity(dim);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let picked = Self::align_cells(ui, aligns, Some(stroke.align));
                if let Some(align) = picked.filter(|a| *a != stroke.align) {
                    // The step's name, as over several layers.
                    self.session.name_step("Stroke position", icon::SQUARE_HALF);
                    out = Some(Stroke {
                        align,
                        ..stroke.clone()
                    });
                }
                let field_w = ui.available_width() - ui::CONTROL_H * 2.0 - ui::CARD_COL_GAP * 2.0;
                // Bound, the weight is a chip — a layer's own stroke only.
                let key = match (scope, self.session.doc.get(scope.anchor(self))) {
                    // Not on `Custom` sides, where a bind would not land.
                    (PaintScope::Node(id), Some(n)) => n
                        .paint()
                        .strokes
                        .get(index)
                        .filter(|s| !mastik_core::build::draws_own_sides(n.kind(), s))
                        .map(|s| super::super::binding::FieldKey::StrokeWidth { id, item: s.id }),
                    _ => None,
                };
                if !key.is_some_and(|k| self.bound_field_ui(ui, k, field_w, &None)) {
                    let mut width = stroke.width;
                    // Keyed on a layer's own stroke; `key_mark` refuses per-side widths,
                    // which have no one width (`Refusal::OwnSides`).
                    let keyed = match (scope, self.session.doc.get(scope.anchor(self))) {
                        (PaintScope::Node(id), Some(n)) => n
                            .paint()
                            .strokes
                            .get(index)
                            .map(|s| (id, MotionProperty::StrokeWidth(s.id))),
                        _ => None,
                    };
                    let key_mark = keyed.and_then(|(id, p)| self.key_mark(id, p));
                    let tipped = key_mark.is_none();
                    let (rw, act) = ui::value_field_keyed(
                        ui,
                        egui::vec2(field_w, ui::CONTROL_H),
                        Prefix::Icon(icon::STROKE_WEIGHT),
                        None,
                        key_mark,
                        None,
                        &mut width,
                        Scrub::whole(0.5).range(0.0..=ui::MAX_STROKE_WIDTH),
                        |d| d.custom_formatter(ui::number(2)),
                    );
                    let rw = match tipped {
                        true => rw.on_hover_text("Stroke weight"),
                        false => rw,
                    };
                    if let Some((id, p)) = keyed {
                        self.motion_field_act(id, p, act);
                    }
                    if let Some(k) = key {
                        self.field_doors(ui, k, &rw);
                    }
                    // Through the valve, not `out`, so a drag previews every frame.
                    // Editing the weight flattens `Custom` per-side widths onto it.
                    self.stroke_valve_as(
                        &rw,
                        scope,
                        index,
                        ("Stroke weight", icon::STROKE_WEIGHT),
                        |s| set_stroke_weight(s, width),
                    );
                }
                let open = self.popovers.stroke_menu == Some(index);
                let more = Self::stroke_options_button(ui, open);
                if more.clicked() {
                    self.popovers.stroke_menu = if open { None } else { Some(index) };
                }
                if let Some(s) = self.stroke_menu_popup(ui, &more, scope, index, stroke, joins) {
                    out = Some(s);
                }
                let state = sides_button_state(sides_apply, shown, stroke.sides);
                if ui::field_button(ui, icon::SIDES_SEPARATE, ui::CONTROL_H, state)
                    .on_hover_text(match state {
                        ui::FieldButton::Disabled => "Only a rectangle has four sides".into(),
                        ui::FieldButton::On => "One value for all sides".to_string(),
                        ui::FieldButton::Set => format!("Stroke on: {}", sides_label(stroke.sides)),
                        // `Danger` and `Primary` are unreachable; the arm keeps the
                        // match exhaustive.
                        ui::FieldButton::Off
                        | ui::FieldButton::Danger
                        | ui::FieldButton::Primary => "Which sides the stroke is on".into(),
                    })
                    .clicked()
                    && sides_apply
                {
                    if shown {
                        self.stroke_sides_open.retain(|i| *i != index);
                    } else {
                        self.stroke_sides_open.push(index);
                    }
                }
            });
            if shown && let Some(s) = self.stroke_sides_row(ui, scope, index, stroke) {
                out = Some(s);
            }
        });
        out
    }
    /// The sliders button that opens one stroke's popover, lit while it is `open`.
    pub(super) fn stroke_options_button(ui: &mut egui::Ui, open: bool) -> egui::Response {
        ui::field_button(
            ui,
            icon::SLIDERS_HORIZONTAL,
            ui::CONTROL_H,
            ui::FieldButton::on_if(open),
        )
        .on_hover_text("Dash, trim, width, cap, join and ends")
    }
    /// The sides selector under one stroke's properties row, and — on `Custom` —
    /// the four per-side widths. Rows in the card, not a popup, so the values read
    /// beside the weight and travel with a reordering drag.
    fn stroke_sides_row(
        &mut self,
        ui: &mut egui::Ui,
        scope: PaintScope,
        index: usize,
        stroke: &Stroke,
    ) -> Option<Stroke> {
        let mut out = None;
        let mut sides = stroke.sides;
        let drawn_width = self.drawn_stroke_width(scope, stroke);
        // Inside `paint_unit` the parent's spacing is zero, and a scope's spacing
        // only goes between its own items.
        ui.add_space(ui::CARD_ROW_GAP);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
            ui::combo_height(ui);
            let combo = egui::ComboBox::from_id_salt(("stroke-sides", index))
                .icon(ui::combo_chevron)
                .width(ui.available_width())
                .selected_text(ui::glyph_and_text(sides_glyph(sides), sides_label(sides)));
            combo.show_ui(ui, |ui| {
                ui::menu_rows(ui);
                for option in [
                    StrokeSides::All,
                    StrokeSides::Top,
                    StrokeSides::Right,
                    StrokeSides::Bottom,
                    StrokeSides::Left,
                    // Seeded from what the stroke draws, so picking Custom changes nothing.
                    stroke.sides.as_custom(drawn_width),
                ] {
                    // By label, since the Custom entry carries live widths.
                    let lit = sides_label(sides) == sides_label(option);
                    if ui
                        .selectable_label(lit, sides_label(option))
                        .on_hover_text(sides_hint(option))
                        .clicked()
                    {
                        sides = option;
                    }
                }
            });
        });
        if sides != stroke.sides {
            // Made `Custom`, a bound weight detaches in the edit, at the width it drew.
            let custom = matches!(sides, StrokeSides::Custom { .. });
            out = Some(Stroke {
                sides,
                width: if custom { drawn_width } else { stroke.width },
                width_var: if custom { None } else { stroke.width_var },
                ..stroke.clone()
            });
        }
        // The four independent widths; `0` switches a side off.
        if let StrokeSides::Custom {
            top,
            right,
            bottom,
            left,
        } = sides
        {
            let mut values = [top, right, bottom, left];
            // Outside the scope above, so the gap and pitch are owed again.
            ui.add_space(ui::CARD_ROW_GAP);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                for pair in [
                    [(0_usize, icon::SIDE_TOP), (1, icon::SIDE_RIGHT)],
                    [(3_usize, icon::SIDE_LEFT), (2, icon::SIDE_BOTTOM)],
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        let w = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
                        for (slot, glyph) in pair {
                            let mut v = values[slot];
                            let resp = value_field(
                                ui,
                                egui::vec2(w, ui::CONTROL_H),
                                Prefix::Icon(glyph),
                                &mut v,
                                Scrub::whole(0.5).range(0.0..=ui::MAX_STROKE_WIDTH),
                                |d| d.custom_formatter(ui::number(2)),
                            );
                            values[slot] = v.max(0.0);
                            let [t, r, b, l] = values;
                            self.stroke_valve(&resp, scope, index, move |s| {
                                s.sides = StrokeSides::Custom {
                                    top: t,
                                    right: r,
                                    bottom: b,
                                    left: l,
                                };
                            });
                        }
                    });
                }
            });
        }
        out
    }
    /// Drop every piece of Stroke-panel chrome keyed by list index.
    ///
    /// For a change of subject only; a reorder or removal uses
    /// [`Self::remap_paint_indices`] so the chrome follows its stroke.
    pub(super) fn forget_stroke_chrome(&mut self) {
        self.popovers.stroke_menu = None;
        self.stroke_sides_open.clear();
        self.popovers.stroke_dash_text = None;
    }
    /// Whether a per-kind stroke rule holds for everything the panel is writing to.
    ///
    /// Over a selection, only when every target can honour it.
    pub(super) fn stroke_rule(&self, scope: PaintScope, applies: fn(&NodeKind) -> bool) -> bool {
        match scope {
            PaintScope::Node(id) => applies(
                self.session
                    .display_node(id)
                    .map(|n| n.kind())
                    .unwrap_or(&NodeKind::Group),
            ),
            PaintScope::Selection => {
                let targets = mastik_core::build::paint_targets(
                    &self.session.doc,
                    self.session.selection.ids(),
                );
                !targets.is_empty()
                    && targets.iter().all(|id| {
                        self.session
                            .display_node(*id)
                            .is_some_and(|n| applies(n.kind()))
                    })
            }
        }
    }
    /// Build the transaction that writes `strokes` over whatever the panel is
    /// showing — one node, or every paint target in the selection.
    ///
    /// Nothing when the committed list already says this (not the display one,
    /// which mid-drag carries the value). Over a selection, `strokes` is
    /// [`Self::strokes_in_scope`]'s anchor after the change, retargeted per target.
    pub(super) fn strokes_tx(
        &mut self,
        scope: PaintScope,
        strokes: Vec<Keyed<Stroke>>,
    ) -> Transaction {
        match scope {
            PaintScope::Node(id) => {
                let committed = self
                    .session
                    .doc
                    .get(id)
                    .map(|n| n.paint().strokes.as_slice());
                if committed == Some(strokes.as_slice()) {
                    return Transaction(Vec::new());
                }
                Transaction(vec![Operation::SetStrokes { id, strokes }])
            }
            PaintScope::Selection => {
                let anchor = self.strokes_in_scope(PaintScope::Selection);
                mastik_core::build::retarget_strokes_all(
                    &self.session.doc,
                    self.session.selection.ids(),
                    &anchor,
                    &strokes,
                    &mut self.session.ids,
                )
            }
        }
    }
    /// The width `stroke` draws at: a bound one's number on a layer's own strokes,
    /// its literal otherwise (a selection's list is resolved already).
    pub(super) fn drawn_stroke_width(&self, scope: PaintScope, stroke: &Stroke) -> f64 {
        let (PaintScope::Node(id), Some(var)) = (scope, stroke.width_var) else {
            return stroke.width;
        };
        let doc = &self.session.doc;
        match doc.get(id) {
            Some(_) => doc.stroke_width_drawn_in(doc.variables(), id, var),
            None => stroke.width,
        }
    }
    /// Put a scrubbed number on stroke `index` through the edit valve.
    ///
    /// Every draggable stroke number goes through here rather than the row's `out`,
    /// so a drag previews every frame.
    pub(super) fn stroke_valve(
        &mut self,
        resp: &egui::Response,
        scope: PaintScope,
        index: usize,
        edit: impl FnOnce(&mut Stroke),
    ) {
        self.stroke_valve_as(resp, scope, index, ("Stroke", icon::STROKE), edit);
    }

    /// [`Self::stroke_valve`] under the step name and glyph a number has over
    /// several layers too, so one act keeps one name (the weight is
    /// *Stroke weight* everywhere).
    pub(super) fn stroke_valve_as(
        &mut self,
        resp: &egui::Response,
        scope: PaintScope,
        index: usize,
        (name, glyph): (&'static str, &'static str),
        edit: impl FnOnce(&mut Stroke),
    ) {
        let mut next = self.strokes_in_scope(scope);
        if let Some(slot) = next.get_mut(index) {
            edit(slot);
        }
        let tx = self.strokes_tx(scope, next);
        self.named_valve(name, glyph, resp, tx);
    }
    /// The three caps as drawn cells `width` wide, pointing the way `at_end` says,
    /// `tips` naming each. Answers the cap picked, if it is not `current`.
    fn cap_cells(
        ui: &mut egui::Ui,
        width: f32,
        current: Cap,
        at_end: bool,
        tips: &'static [&'static str; 3],
    ) -> Option<Cap> {
        let lit = CAPS.iter().position(|c| *c == current).unwrap_or(0);
        ui::segmented_tipped(
            ui,
            width,
            ui::SEGMENT_CELL_H,
            CAPS.len(),
            lit,
            |_| true,
            |i| tips[i],
            |p, i, rect, on| {
                let g = ui::StrokeGlyph::Cap {
                    cap: CAPS[i],
                    at_end,
                };
                paint_stroke_cell(p, rect, g, ui::segment_ink(on));
            },
        )
        .map(|i| CAPS[i])
        .filter(|c| *c != current)
    }
    /// One end's dropdown, `width` wide: its face the marker `current` drawn
    /// pointing the way that end does, named in the tooltip; its list every
    /// marker drawn and named. `at_end` picks the end, which also keys the
    /// dropdown with `salt`. Answers the marker picked.
    fn end_combo(
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        at_end: bool,
        width: f32,
        current: Marker,
    ) -> (egui::Response, Option<Marker>) {
        /// The room a row's drawn marker takes before its name.
        const GAP: f32 = 6.0;
        let marker = |m: Marker| ui::StrokeGlyph::Line {
            dashes: &[],
            start: if at_end { Marker::None } else { m },
            end: if at_end { m } else { Marker::None },
        };
        let glyph_w = marker(current).size().x;
        let pad = ui.spacing().button_padding.x;
        let mut chosen = current;
        let h = ui.spacing().interact_size.y;
        let resp = ui
            .allocate_ui(egui::vec2(width, h), |ui| {
                egui::ComboBox::from_id_salt((salt, at_end))
                    .icon(ui::combo_chevron)
                    .width(width)
                    .truncate()
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        ui::menu_rows(ui);
                        for m in Marker::ALL {
                            let mut text = egui::text::LayoutJob::default();
                            text.append(
                                m.label(),
                                glyph_w + GAP,
                                egui::TextFormat::simple(
                                    egui::FontId::proportional(ui::CONTROL_PT),
                                    color::text(),
                                ),
                            );
                            let r = ui.selectable_label(chosen == m, text);
                            let at = egui::Align2::LEFT_CENTER.align_size_within_rect(
                                marker(m).size(),
                                r.rect.shrink2(egui::vec2(pad, 0.0)),
                            );
                            ui::stroke_glyph(ui.painter(), at, marker(m), theme::text::dim());
                            if r.clicked() {
                                chosen = m;
                            }
                        }
                    })
                    .response
            })
            .inner;
        // In the text's ink; a disabled group fades its painter by itself.
        let face = egui::Align2::LEFT_CENTER.align_size_within_rect(
            marker(current).size(),
            resp.rect.shrink2(egui::vec2(pad, 0.0)),
        );
        ui::stroke_glyph(ui.painter(), face, marker(current), color::text());
        let end = if at_end { "end" } else { "start" };
        let resp = match current {
            Marker::None => resp.on_hover_text(format!("No marker at the {end}")),
            m => resp.on_hover_text(format!("{} at the {end}", m.label())),
        };
        (resp, (chosen != current).then_some(chosen))
    }

    /// The stroke popover's Ends group: the start and end dropdowns with their
    /// words, a button that swaps them (caps too), each end's cap under its
    /// marker, and the Size both are drawn at. Dimmed, without the cap row,
    /// with its reason, on a shape with no open end, so the popover keeps one
    /// height; Size is dimmed while both ends are bare.
    fn stroke_popover_ends(
        &mut self,
        ui: &mut egui::Ui,
        inner: f32,
        scope: PaintScope,
        index: usize,
        s: &Stroke,
    ) -> Option<Stroke> {
        const CELL: f32 = ui::CONTROL_H;
        let applies = self.stroke_rule(scope, mastik_core::marker::applies);
        let mut out = None;
        const WHY: &str = "Only a line, an arc, a spiral or an open path has ends";
        ui::disable_unless_why(ui, applies, WHY, |ui| {
            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
            ui::block_eyebrow(ui, "Ends");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                ui::combo_height(ui);
                let w = (inner - CELL - ui::CARD_COL_GAP * 2.0) / 2.0;
                let end = |ui: &mut egui::Ui, at_end: bool, current: Marker| {
                    let (_, picked) =
                        Self::end_combo(ui, ("stroke-end-menu", index), at_end, w, current);
                    picked.map(|m| set_end(s, at_end, m))
                };
                if let Some(st) = end(ui, false, s.start) {
                    out = Some(st);
                }
                let bare = s.ends_alike();
                let swap = ui::field_button(
                    ui,
                    icon::ARROWS_LEFT_RIGHT,
                    CELL,
                    if bare {
                        ui::FieldButton::Disabled
                    } else {
                        ui::FieldButton::Off
                    },
                )
                .on_hover_text(match bare {
                    true => "Both ends are the same",
                    false => "Swap the ends",
                });
                if swap.clicked() && !bare {
                    out = Some(s.swapped_ends());
                }
                if let Some(st) = end(ui, true, s.end) {
                    out = Some(st);
                }
            });
            // Each end's cap under its marker; the swap button's column stays
            // empty. Only where there are ends: a closed shape's one cap sits
            // above the Join row.
            if applies {
                ui.add_space(ui::CARD_ROW_GAP - ui::SECTION_LABEL_GAP);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    let w = (inner - CELL - ui::CARD_COL_GAP * 2.0) / 2.0;
                    let (start_cap, end_cap) = s.caps();
                    const START: [&str; 3] = [
                        "Straight cap at the start",
                        "Rounded cap at the start",
                        "Extended cap at the start",
                    ];
                    const END: [&str; 3] = [
                        "Straight cap at the end",
                        "Rounded cap at the end",
                        "Extended cap at the end",
                    ];
                    if let Some(cap) = Self::cap_cells(ui, w, start_cap, false, &START) {
                        out = Some(Stroke {
                            cap,
                            end_cap: (cap != end_cap).then_some(end_cap),
                            ..s.clone()
                        });
                    }
                    ui.allocate_exact_size(egui::vec2(CELL, CELL), egui::Sense::hover());
                    if let Some(cap) = Self::cap_cells(ui, w, end_cap, true, &END) {
                        out = Some(Stroke {
                            end_cap: (cap != start_cap).then_some(cap),
                            ..s.clone()
                        });
                    }
                });
            }
            ui.add_space(ui::CARD_ROW_GAP - ui::SECTION_LABEL_GAP);
            // Under the group's own gate, which a second `disable` would fade twice.
            ui::disable_unless(ui, !(s.start.is_none() && s.end.is_none()), |ui| {
                let range = mastik_core::marker::SIZE_RANGE;
                let mut percent = s.marker_size * 100.0;
                let resp = value_field(
                    ui,
                    egui::vec2(inner, CELL),
                    Prefix::Label("Size"),
                    &mut percent,
                    Scrub::whole(1.0).range(range.start() * 100.0..=range.end() * 100.0),
                    |d| d.suffix("%").max_decimals(0),
                )
                .on_hover_text("How large both ends are drawn; 100% is three stroke widths");
                self.stroke_valve(&resp, scope, index, move |st| {
                    st.marker_size = mastik_core::marker::clamped_size(percent / 100.0);
                });
            });
        });
        out
    }

    /// The stroke popover's Trim group: where along the outline the stroke starts
    /// and stops drawing, in percent, each keyable on a layer's own stroke.
    /// Dimmed, with its reason, on a stroke laid side by side, which has no one
    /// outline to trim.
    fn stroke_popover_trim(
        &mut self,
        ui: &mut egui::Ui,
        inner: f32,
        scope: PaintScope,
        index: usize,
        s: &Stroke,
    ) {
        const CELL: f32 = ui::CONTROL_H;
        let per_side =
            !s.sides.is_all() && self.stroke_rule(scope, mastik_core::geometry::stroke_sides_apply);
        const WHY: &str = "A stroke laid side by side has no one outline to trim";
        ui::disable_unless_why(ui, !per_side, WHY, |ui| {
            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
            ui::block_eyebrow(ui, "Trim");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let w = (inner - ui::CARD_COL_GAP) / 2.0;
                for at_end in [false, true] {
                    let (label, tip) = match at_end {
                        false => ("Start", "Where along the outline the stroke starts"),
                        true => ("End", "Where along the outline the stroke stops"),
                    };
                    let mut percent = match at_end {
                        false => s.trim.start,
                        true => s.trim.end,
                    } * 100.0;
                    let keyed = match (scope, self.session.doc.get(scope.anchor(self))) {
                        (PaintScope::Node(id), Some(n)) => n.paint().strokes.get(index).map(|k| {
                            let p = match at_end {
                                false => MotionProperty::TrimStart(k.id),
                                true => MotionProperty::TrimEnd(k.id),
                            };
                            (id, p)
                        }),
                        _ => None,
                    };
                    let key_mark = keyed.and_then(|(id, p)| self.key_mark(id, p));
                    let tipped = key_mark.is_none();
                    let (resp, act) = ui::value_field_keyed(
                        ui,
                        egui::vec2(w, CELL),
                        Prefix::Label(label),
                        None,
                        key_mark,
                        None,
                        &mut percent,
                        Scrub::whole(1.0).range(0.0..=100.0),
                        |d| d.suffix("%").max_decimals(1),
                    );
                    let resp = match tipped {
                        true => resp.on_hover_text(tip),
                        false => resp,
                    };
                    if let Some((id, p)) = keyed {
                        self.motion_field_act(id, p, act);
                    }
                    self.stroke_valve(&resp, scope, index, move |st| {
                        let v = (percent / 100.0).clamp(0.0, 1.0);
                        match at_end {
                            false => st.trim.start = v,
                            true => st.trim.end = v,
                        }
                    });
                }
            });
        });
    }

    /// The stroke popover's Width group: one row of five silhouettes, *Even* and
    /// the four presets, and under a profile how to edit it on the canvas
    /// (`crate::overlays::width_handles`). A profile a handle has moved off every preset is
    /// *Custom*: no cell is lit and the note says so. Dimmed, with its reason, on a
    /// stroke laid side by side, which draws even.
    fn stroke_popover_width(
        &mut self,
        ui: &mut egui::Ui,
        inner: f32,
        scope: PaintScope,
        s: &Stroke,
    ) -> Option<Stroke> {
        use mastik_core::profile::Preset;
        const TIPS: [&str; 5] = ["Even", "Taper both", "Taper start", "Taper end", "Bulge"];
        let per_side =
            !s.sides.is_all() && self.stroke_rule(scope, mastik_core::geometry::stroke_sides_apply);
        let presets: Vec<Option<mastik_core::profile::WidthProfile>> = std::iter::once(None)
            .chain(Preset::ALL.map(|p| Some(p.profile())))
            .collect();
        let mut out = None;
        const WHY: &str = "A stroke laid side by side has no one outline to taper";
        ui::disable_unless_why(ui, !per_side, WHY, |ui| {
            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
            ui::block_eyebrow(ui, "Width");
            let custom = s.profile.as_ref().is_some_and(|p| p.preset().is_none());
            let lit = presets
                .iter()
                .position(|p| *p == s.profile)
                .unwrap_or(presets.len());
            // A preset is a starting point, not a link: picking one replaces the
            // points, a custom profile's too.
            if let Some(i) = ui::segmented_tipped(
                ui,
                inner,
                ui::SEGMENT_CELL_H,
                presets.len(),
                lit,
                |_| true,
                |i| TIPS[i],
                |p, i, rect, on| {
                    let g = ui::StrokeGlyph::Profile(presets[i].as_ref());
                    paint_stroke_cell(p, rect, g, ui::segment_ink(on));
                },
            ) && i != lit
            {
                out = Some(Stroke {
                    profile: presets[i].clone(),
                    ..s.clone()
                });
            }
            if s.profile.is_none() {
                return;
            }
            ui.add_space(ui::CARD_ROW_GAP - ui::SECTION_LABEL_GAP);
            let ids = self.session.selection.ids();
            let note = width_handles_note(&self.session.doc, ids, scope, custom);
            ui::note_line(ui, icon::CURSOR, theme::text::dim(), note, None);
        });
        out
    }

    /// One stroke's options, behind the sliders button: the dash modes, the
    /// specimen, trim, the width profile, cap, join and ends.
    ///
    /// An `Area`, so opening it does not push the strokes below down.
    fn stroke_menu_popup(
        &mut self,
        ui: &mut egui::Ui,
        head: &egui::Response,
        scope: PaintScope,
        index: usize,
        s: &Stroke,
        joins: bool,
    ) -> Option<Stroke> {
        // Every popover's width, which the picker's clearance also reads.
        const MENU_W: f32 = crate::app::POPOVER_W;
        /// One control height for all the chrome.
        const CELL: f32 = ui::CONTROL_H;
        if self.popovers.stroke_menu != Some(index) {
            return None;
        }
        let mut out = None;
        let mut close = false;
        let ctx = ui.ctx().clone();
        // So a click in an ends dropdown's own list does not read as a click outside;
        // asked by layer order, since the combo has already closed itself.
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let anchor = Self::popover_anchor(&ctx, head.rect, MENU_W);
        let drawn_width = self.drawn_stroke_width(scope, s);
        let locked = !ui.is_enabled();
        let menu = egui::Area::new(egui::Id::unique(("stroke-menu", index)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            // A low stroke row could otherwise hang the popover off the bottom.
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    if locked {
                        super::super::styles::lock(ui);
                    }
                    let inner = ui::menu_inner_w(MENU_W, ui::POPOVER_PAD);
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = ui::POPOVER_SECTION_GAP;

                    // --- which kind of pattern ---------------------------------
                    let style = s.dash_style();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::TABS_CLOSE_GAP;
                        let tabs = inner - ui::CLOSE_BUTTON_W - ui::TABS_CLOSE_GAP;
                        let current = DashStyle::ALL.iter().position(|d| *d == style).unwrap_or(0);
                        // Each tab draws a pattern of its kind; the readout names the stroke's own.
                        const TAB_DASHES: [&[f64]; 4] =
                            [&[], &[0.0, 1.0], &[2.0, 1.0], &[7.0, 2.0, 2.0, 2.0]];
                        if let Some(i) = ui::segmented_tipped(
                            ui,
                            tabs,
                            ui::SEGMENT_CELL_H,
                            4,
                            current,
                            |_| true,
                            |i| DashStyle::ALL[i].label(),
                            |p, i, rect, on| {
                                let g = ui::StrokeGlyph::Line {
                                    dashes: TAB_DASHES[i],
                                    start: Marker::None,
                                    end: Marker::None,
                                };
                                paint_stroke_cell(p, rect, g, ui::segment_ink(on));
                            },
                        ) {
                            let sized = Stroke {
                                width: drawn_width,
                                ..s.clone()
                            };
                            out = Some(Stroke {
                                dashes: pattern_for(DashStyle::ALL[i], &sized),
                                ..s.clone()
                            });
                            self.popovers.stroke_dash_text = None;
                        }
                        if ui::close_button(ui).clicked() {
                            close = true;
                        }
                    });

                    // --- the specimen and its readout --------------------------
                    let closed = !self.stroke_rule(scope, mastik_core::marker::applies);
                    self.stroke_specimen(ui, inner, scope, index, s, closed, joins);

                    // --- the numbers this kind of pattern needs ----------------
                    // None under Solid; `settle_size` below places the popover on
                    // the frame its height changes.
                    if style != DashStyle::Solid {
                        match style {
                            DashStyle::Solid => {}
                            DashStyle::Dotted => {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                                    let mut spacing = s.dot_spacing();
                                    let resp = value_field(
                                        ui,
                                        egui::vec2(inner - CELL - ui::CARD_COL_GAP, CELL),
                                        Prefix::Icon(icon::ARROWS_OUT_LINE_HORIZONTAL),
                                        &mut spacing,
                                        Scrub::whole(0.5).range(0.0..=ui::MAX_STROKE_WIDTH),
                                        |d| d.custom_formatter(ui::number(2)),
                                    )
                                    .on_hover_text("Centre-to-centre spacing");
                                    // A dot is a zero-length dash, so the gap is centre-to-centre.
                                    self.stroke_valve(&resp, scope, index, move |st| {
                                        st.dashes = vec![0.0, spacing.max(0.0)];
                                    });
                                    if let Some(st) = self.dash_fit_button(ui, CELL, s) {
                                        out = Some(st);
                                    }
                                });
                            }
                            DashStyle::Dashed => {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                                    let (mut length, mut spacing) = s.dash_length_spacing();
                                    let fw = (inner - CELL - ui::CARD_COL_GAP * 2.0) / 2.0;
                                    let rl = value_field(
                                        ui,
                                        egui::vec2(fw, CELL),
                                        Prefix::Icon(icon::DASH_LENGTH),
                                        &mut length,
                                        Scrub::whole(0.5).range(0.0..=ui::MAX_STROKE_WIDTH),
                                        |d| d.custom_formatter(ui::number(2)),
                                    )
                                    .on_hover_text("Dash length");
                                    let held = spacing;
                                    self.stroke_valve(&rl, scope, index, move |st| {
                                        st.dashes = vec![length.max(0.0), held];
                                    });
                                    let rs = value_field(
                                        ui,
                                        egui::vec2(fw, CELL),
                                        Prefix::Icon(icon::ARROWS_OUT_LINE_HORIZONTAL),
                                        &mut spacing,
                                        Scrub::whole(0.5).range(0.0..=ui::MAX_STROKE_WIDTH),
                                        |d| d.custom_formatter(ui::number(2)),
                                    )
                                    .on_hover_text("Gap between dashes");
                                    self.stroke_valve(&rs, scope, index, move |st| {
                                        st.dashes = vec![length.max(0.0), spacing.max(0.0)];
                                    });
                                    if let Some(st) = self.dash_fit_button(ui, CELL, s) {
                                        out = Some(st);
                                    }
                                });
                            }
                            DashStyle::Custom => {
                                if let Some(st) = self.dash_list_field(ui, inner, CELL, index, s) {
                                    out = Some(st);
                                }
                            }
                        }
                        // Where along the path the pattern starts, for every patterned style;
                        // signed, as SVG's `stroke-dashoffset` is.
                        {
                            let mut offset = s.dash_offset;
                            let resp = value_field(
                                ui,
                                egui::vec2(inner, CELL),
                                Prefix::Icon(icon::DASH_OFFSET),
                                &mut offset,
                                Scrub::whole(0.5)
                                    .range(-ui::MAX_STROKE_WIDTH..=ui::MAX_STROKE_WIDTH),
                                |d| d.custom_formatter(ui::number(2)),
                            )
                            .on_hover_text("Dash offset — slides the pattern along the path");
                            self.stroke_valve(&resp, scope, index, move |st| {
                                st.dash_offset = offset;
                            });
                        }
                    }

                    // --- the stretch of the outline it draws -------------------
                    self.stroke_popover_trim(ui, inner, scope, index, s);

                    // --- the width along the path ------------------------------
                    if let Some(st) = self.stroke_popover_width(ui, inner, scope, s) {
                        out = Some(st);
                    }

                    // --- the caps and the corners, common to all four ----------
                    // An open shape's caps sit under Ends, one per end; a closed
                    // one keeps one cap here, for its dashes, and writes both.
                    if closed {
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                            ui::block_eyebrow(ui, "Cap");
                            const TIPS: [&str; 3] = ["Straight cap", "Rounded cap", "Extended cap"];
                            if let Some(cap) = Self::cap_cells(ui, inner, s.cap, true, &TIPS) {
                                out = Some(Stroke {
                                    cap,
                                    end_cap: None,
                                    ..s.clone()
                                });
                            }
                        });
                    }

                    // A disabled scope also fades `segmented`, which paints straight
                    // onto the painter.
                    const WHY: &str = "Only a shape with corners takes a join";
                    ui::disable_unless_why(ui, joins, WHY, |ui| {
                        // The label's gap; the miter field is topped up to `CARD_ROW_GAP` below.
                        ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                        let current = JOINS.iter().position(|j| *j == s.join).unwrap_or(0);
                        ui::block_eyebrow(ui, "Join");
                        if let Some(i) = ui::segmented_tipped(
                            ui,
                            inner,
                            ui::SEGMENT_CELL_H,
                            JOINS.len(),
                            current,
                            |_| true,
                            |i| join_label(JOINS[i]),
                            |p, i, rect, on| {
                                let g = ui::StrokeGlyph::Join(JOINS[i]);
                                paint_stroke_cell(p, rect, g, ui::segment_ink(on));
                            },
                        ) {
                            out = Some(Stroke {
                                join: JOINS[i],
                                ..s.clone()
                            });
                        }
                        // Only under Miter, and only where a join means anything: `Miter`
                        // is the default, so without the `joins` test an ellipse would
                        // show a dimmed field that looks usable.
                        if joins && s.join == Join::Miter {
                            // The scope carries the label's gap; this tops up to the
                            // Transform card's row pitch.
                            ui.add_space(ui::CARD_ROW_GAP - ui::SECTION_LABEL_GAP);
                            let shown = mastik_core::node::miter_degrees_of_ratio(s.miter_limit);
                            let mut degrees = shown;
                            // Whether the specimen's sharp corner keeps its point.
                            let note = stroke_specimen::miter_note(s);
                            let note = ui::Suffix {
                                text: &note,
                                clickable: false,
                                tooltip: "",
                            };
                            let (resp, _) = ui::value_field_suffixed(
                                ui,
                                egui::vec2(inner, CELL),
                                Prefix::Icon(icon::ANGLE),
                                Some(note),
                                &mut degrees,
                                Scrub::whole(0.25).range(mastik_core::MIN_MITER_DEGREES..=180.0),
                                |d| d.suffix("°").custom_formatter(ui::number(2)),
                            );
                            let resp = resp
                                // A smaller angle permits a longer spike; 180° bevels everything.
                                .on_hover_text("Corners sharper than this are bevelled");
                            // Stored as the ratio kurbo and SVG take. Written only when
                            // the angle moved: the `asin`/`sin` round trip is not
                            // bit-exact, so converting unconditionally would write a
                            // ratio a few ulps off on every defocus, past `strokes_tx`'s
                            // equality guard and into the undo stack.
                            self.stroke_valve(&resp, scope, index, move |st| {
                                if degrees != shown {
                                    st.miter_limit =
                                        mastik_core::node::miter_ratio_of_degrees(degrees);
                                }
                            });
                        }
                    });
                    if let Some(st) = self.stroke_popover_ends(ui, inner, scope, index, s) {
                        out = Some(st);
                    }
                });
            })
            .response;
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        // `on_picker` matters: a stroke row's swatch opens the detached picker, an
        // `egui::Window` at `Order::Middle` — below this `Area`, so the overlay term
        // says no, and a separate layer, so `on_menu` says no too.
        // A press on the stroke's width handles or its path keeps it open too, as
        // the picker's gradient handles keep the picker.
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let on_picker = ctx
            .pointer_interact_pos()
            .is_some_and(|p| self.width_claims(p, rect, ppp))
            || ctx
                .pointer_interact_pos()
                .and_then(|p| ctx.layer_id_at(p))
                .is_some_and(|l| l.id == super::super::picker::layer_id());
        // Recorded every frame, never from inside the short-circuiting `&&`.
        let press_away =
            super::super::press_began_away(&ctx, menu.layer_id.id, menu.rect, head.rect);
        if close
            || super::super::dismissed_by_click(super::super::ClickAway {
                // The primary button only: this popover holds scrubbable fields, and a
                // scrub is cancelled with a right-click, which must not also dismiss.
                clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
                over_overlay,
                on_menu: menu.contains_pointer(),
                on_head: head.contains_pointer(),
                on_picker,
                in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
                press_away,
            })
        {
            self.popovers.stroke_menu = None;
            self.popovers.stroke_dash_text = None;
        } else if ui::popover_escaped(&ctx) {
            // Closed after the body: its fields read the same press as given up.
            self.popovers.stroke_menu = None;
            self.popovers.stroke_dash_text = None;
        } else {
            ui::keep_popover_escape(&ctx);
        }
        out
    }
    /// The fit-to-corners toggle, shared by the dotted and dashed rows.
    ///
    /// A flag honoured at the render boundary, so it stays true across a resize
    /// and the fields keep showing what was typed (§6.3).
    fn dash_fit_button(&mut self, ui: &mut egui::Ui, cell: f32, s: &Stroke) -> Option<Stroke> {
        let resp = ui::field_button(
            ui,
            icon::BOUNDING_BOX,
            cell,
            ui::FieldButton::on_if(s.dash_fit),
        )
        .on_hover_text("Stretch the pattern so it lands on the corners");
        resp.clicked().then(|| Stroke {
            dash_fit: !s.dash_fit,
            ..s.clone()
        })
    }
    /// The custom dash list: comma-separated lengths read as on, off, on, off…
    ///
    /// Buffered and applied on defocus, or each keystroke would be an undo step.
    /// An unparseable list leaves the model alone rather than turning the stroke
    /// solid, and stays in the field ringed, its reason under it, until it is
    /// fixed or `Escape` drops it, as every field that refuses what was typed.
    fn dash_list_field(
        &mut self,
        ui: &mut egui::Ui,
        width: f32,
        cell: f32,
        index: usize,
        s: &Stroke,
    ) -> Option<Stroke> {
        let editing = matches!(&self.popovers.stroke_dash_text, Some((i, _)) if *i == index);
        let mut text = match &self.popovers.stroke_dash_text {
            Some((i, t)) if *i == index => t.clone(),
            _ => dash_list_text(&s.dashes),
        };
        let mut out = None;
        let id = egui::Id::unique(("stroke-dash-list", index));
        let focused = ui.ctx().memory(|m| m.has_focus(id));
        let refused = editing && !focused && parse_dash_list(&text).is_none();
        let field = ui::GlyphField {
            refused,
            id: Some(id),
            ..ui::GlyphField::new(icon::LIST_DASHES, "5, 10")
        };
        let (resp, _) = ui::text_field_glyph(ui, egui::vec2(width, cell), &mut text, field);
        // valve-gate-not-a-commit: a TextEdit; changed() only stashes, lost_focus() parses.
        if resp.gained_focus() || resp.changed() {
            self.popovers.stroke_dash_text = Some((index, text.clone()));
        }
        if editing && resp.lost_focus() {
            let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
            match parse_dash_list(&text) {
                // Kept, ringed, until fixed; `Escape` lets it go.
                None if !escaped => {}
                None => self.popovers.stroke_dash_text = None,
                Some(dashes) => {
                    self.popovers.stroke_dash_text = None;
                    // Compared against the printed text: the print rounds, so a bare
                    // click would rewrite an imported `5.0000000001` to `5`.
                    if text != dash_list_text(&s.dashes) && ui::defocus_commits(&resp) {
                        out = Some(Stroke {
                            dashes,
                            ..s.clone()
                        });
                    }
                }
            }
        }
        resp.on_hover_text("Lengths alternating ink and gap, e.g. 5, 10, 15");
        if refused {
            ui::field_refusal(ui, "Type lengths separated by commas, like 5, 10");
        }
        out
    }
}

/// The stroke popover's note under a profile, `custom` or a preset's, for the
/// selection `ids` whose paint is `scope`'s. The width handles show on one
/// selected layer that draws the stroke itself (`MastikApp::edited_profile`): not
/// a group, whose stroke is its contents', nor a path a live brush draws in
/// place of.
fn width_handles_note(
    doc: &mastik_core::Document,
    ids: &[NodeId],
    scope: PaintScope,
    custom: bool,
) -> &'static str {
    let contents = matches!(scope, PaintScope::Selection);
    match (ids, custom) {
        ([id], _) if mastik_core::live_brush::hides_strokes(doc, *id) => {
            "The brush draws in place of the strokes."
        }
        ([_], true) if contents => {
            "Custom, from the handles on the path. Select a layer inside to drag them."
        }
        ([_], false) if contents => "Select a layer inside to drag its width handles.",
        ([_], true) => {
            "Custom, from the handles on the path. Drag them, or click the path to add one."
        }
        ([_], false) => "Drag the width handles on the path. Click the path to add one.",
        (_, true) => "Custom, from the handles on the path. Select one layer to drag them.",
        (_, false) => "Select one layer to drag its width handles.",
    }
}

fn join_label(j: Join) -> &'static str {
    match j {
        Join::Miter => "Miter",
        Join::Round => "Round",
        Join::Bevel => "Bevel",
    }
}

/// The card row's position cells, left to right, with their tooltips: the band
/// inside the outline, across it, outside it.
const ALIGN_CELLS: [(StrokeAlign, &str); 3] = [
    (
        StrokeAlign::Inside,
        "Inside: the stroke lies within the shape",
    ),
    (
        StrokeAlign::Center,
        "Centre: the stroke straddles the outline",
    ),
    (
        StrokeAlign::Outside,
        "Outside: the stroke lies around the shape",
    ),
];
/// Why an open shape's Inside and Outside cells are dim.
const OPEN_ALIGN_REASON: &str = "Open shapes stroke centred: only closed shapes have an inside";
/// The caps a stroke can wear, in the order their cells sit.
const CAPS: [Cap; 3] = [Cap::Butt, Cap::Round, Cap::Square];
/// The joins, in the order their cells sit.
const JOINS: [Join; 3] = [Join::Miter, Join::Round, Join::Bevel];
/// Designer wording rather than kurbo's `Butt`/`Round`/`Square`.
pub(super) fn cap_label(c: Cap) -> &'static str {
    match c {
        Cap::Butt => "Straight",
        Cap::Round => "Rounded",
        Cap::Square => "Extended",
    }
}
/// Paint `g` in its own box centred on `rect`.
fn paint_stroke_cell(
    p: &egui::Painter,
    rect: egui::Rect,
    g: ui::StrokeGlyph<'_>,
    ink: egui::Color32,
) {
    ui::stroke_glyph(
        p,
        egui::Rect::from_center_size(rect.center(), g.size()),
        g,
        ink,
    );
}
/// `s` with the end `at_end` names (else its start) wearing `m`.
fn set_end(s: &Stroke, at_end: bool, m: Marker) -> Stroke {
    let mut out = s.clone();
    match at_end {
        true => out.end = m,
        false => out.start = m,
    }
    out
}
fn sides_label(s: StrokeSides) -> &'static str {
    match s {
        StrokeSides::All => "All sides",
        StrokeSides::Top => "Top side",
        StrokeSides::Right => "Right side",
        StrokeSides::Bottom => "Bottom side",
        StrokeSides::Left => "Left side",
        StrokeSides::Custom { .. } => "Custom",
    }
}
/// The sides dropdown's face: the drawing of the side the stroke is on, the
/// whole outline for all four, four apart for a width per side.
fn sides_glyph(s: StrokeSides) -> &'static str {
    match s {
        StrokeSides::All => icon::SQUARE,
        StrokeSides::Top => icon::SIDE_TOP,
        StrokeSides::Right => icon::SIDE_RIGHT,
        StrokeSides::Bottom => icon::SIDE_BOTTOM,
        StrokeSides::Left => icon::SIDE_LEFT,
        StrokeSides::Custom { .. } => icon::SIDES_SEPARATE,
    }
}
/// What the sides button says about itself, given whether the kind takes per-side
/// strokes at all, whether the row is open, and what the stroke is set to.
/// [`ui::FieldButton::Set`] is reachable only when closed and not on every side.
pub(super) fn sides_button_state(applies: bool, open: bool, sides: StrokeSides) -> ui::FieldButton {
    if !applies {
        ui::FieldButton::Disabled
    } else if open {
        ui::FieldButton::On
    } else if sides.is_all() {
        ui::FieldButton::Off
    } else {
        ui::FieldButton::Set
    }
}

/// Set a stroke's weight, re-broadcasting it to every side.
///
/// The weight is the master: the per-side row is an override of it, so editing the
/// weight flattens a `Custom` set of four sides onto the new value, zero sides
/// included. The named single sides carry no widths and are left alone.
pub(in crate::panels) fn set_stroke_weight(stroke: &mut Stroke, width: f64) {
    let width = width.max(0.0);
    stroke.width = width;
    if let StrokeSides::Custom { .. } = stroke.sides {
        stroke.sides = StrokeSides::Custom {
            top: width,
            right: width,
            bottom: width,
            left: width,
        };
    }
}

/// The several-layer weight row's write: `width` onto every stroke in scope
/// through [`set_stroke_weight`], each bound width detached in the edit itself,
/// except a stroke whose bound width already draws `width` (as the opacity row
/// does). Resolved in each layer's own mode, hence
/// [`mastik_core::build::edit_strokes_at_all`], not the id-blind `edit_strokes_all`.
pub(in crate::panels) fn weight_all_tx(
    doc: &mastik_core::Document,
    ids: &[NodeId],
    width: f64,
) -> Transaction {
    mastik_core::build::edit_strokes_at_all(doc, ids, |id, s| {
        let drawn = s
            .width_var
            .map(|v| doc.stroke_width_drawn_in(doc.variables(), id, v));
        if drawn.is_some_and(|d| (d - width.max(0.0)).abs() < 1e-9) {
            return;
        }
        set_stroke_weight(s, width);
        s.width_var = None;
    })
}

fn sides_hint(s: StrokeSides) -> &'static str {
    match s {
        StrokeSides::All => "The whole outline, with joined corners",
        StrokeSides::Custom { .. } => "A width per side; 0 for no stroke",
        _ => "This side only, at the weight above",
    }
}

/// The pattern switching to `style` should produce, keeping whatever the current
/// one can supply: Dotted → Dashed → Dotted must come back where it started.
pub(super) fn pattern_for(style: DashStyle, s: &Stroke) -> Vec<f64> {
    let unit = s.width.max(1.0);
    let (length, spacing) = match s.dash_style() {
        DashStyle::Solid => (unit * 3.0, unit * 2.0),
        DashStyle::Dotted => (unit * 3.0, s.dot_spacing()),
        DashStyle::Dashed => s.dash_length_spacing(),
        DashStyle::Custom => (
            s.dashes.first().copied().unwrap_or(unit * 3.0),
            s.dashes.get(1).copied().unwrap_or(unit * 2.0),
        ),
    };
    match style {
        DashStyle::Solid => Vec::new(),
        // Zero length: a true dot, so `spacing` is centre-to-centre. `.max(0.0)`, not
        // `.max(unit)`: a width floor would corrupt an inherited spacing smaller than
        // the width (re-clicking the lit tab too); the `Solid` arm supplies defaults.
        DashStyle::Dotted => vec![0.0, spacing.max(0.0)],
        DashStyle::Dashed => vec![length.max(0.0), spacing.max(0.0)],
        DashStyle::Custom if s.dashes.len() > 2 => s.dashes.clone(),
        DashStyle::Custom => vec![length, spacing, unit, spacing],
    }
}

/// A dash list as the custom field shows it.
pub(super) fn dash_list_text(dashes: &[f64]) -> String {
    dashes
        .iter()
        .map(|d| {
            // Trailing `.0` dropped so `5, 10` reads as what was typed.
            if (d.fract()).abs() < 1e-9 {
                format!("{}", d.round())
            } else {
                format!("{d}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parse a comma-separated dash list, or `None` if it says nothing usable.
///
/// `None` rather than an empty vec on failure, so a mistyped character cannot
/// silently turn the stroke solid. All zeroes and negative numbers are failures too.
fn parse_dash_list(text: &str) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    for part in text.split([',', ';', ' ', '\t']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let v: f64 = part.parse().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        out.push(v);
    }
    // One number is legal in SVG but is likelier half of a pair still being typed.
    if out.len() < 2 || out.iter().all(|d| *d <= 0.0) {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod dash_list_tests {
    use super::*;

    /// The custom field reads a comma list as on, off, on, off… verbatim.
    #[test]
    fn a_custom_dash_list_parses_the_way_the_hint_says() {
        assert_eq!(parse_dash_list("5, 10"), Some(vec![5.0, 10.0]));
        assert_eq!(
            parse_dash_list("5, 10, 15"),
            Some(vec![5.0, 10.0, 15.0]),
            "an odd list is legal — it repeats, so the third number is ink again"
        );
        assert_eq!(parse_dash_list("5 10"), Some(vec![5.0, 10.0]));
        assert_eq!(parse_dash_list("  5 ,10 , "), Some(vec![5.0, 10.0]));
        assert_eq!(parse_dash_list("2.5, 1.25"), Some(vec![2.5, 1.25]));
    }

    /// An unusable list is rejected rather than emptied, so a typo cannot turn the stroke solid.
    #[test]
    fn an_unusable_dash_list_is_rejected_rather_than_emptied() {
        for text in [
            "", "   ", "abc", "5, x",
            // A negative length has no meaning, and `-` is a plausible typo for a
            // comma on a numeric keypad.
            "5, -10", "5, nan", // All zeroes would draw nothing at all.
            "0, 0",
            // One number is legal `stroke-dasharray`, but typed it is likelier half
            // of a pair still being typed.
            "5",
        ] {
            assert_eq!(parse_dash_list(text), None, "{text:?} must be rejected");
        }
    }

    /// The field shows what was typed (`5, 10`) rather than what an `f64` prints.
    #[test]
    fn the_dash_list_round_trips_through_its_own_text() {
        for dashes in [
            vec![5.0, 10.0],
            vec![5.0, 10.0, 15.0, 5.0],
            vec![2.5, 1.25],
            vec![0.0, 6.0],
        ] {
            let text = dash_list_text(&dashes);
            assert_eq!(parse_dash_list(&text), Some(dashes.clone()), "{text}");
        }
        assert_eq!(dash_list_text(&[5.0, 10.0]), "5, 10");
        assert_eq!(dash_list_text(&[2.5, 1.0]), "2.5, 1");
    }

    /// Switching modes keeps the numbers: Dotted → Dashed → Dotted comes back where it started.
    #[test]
    fn the_dash_modes_hand_their_numbers_to_each_other() {
        let stroke = |dashes: Vec<f64>| Stroke {
            dashes,
            width: 2.0,
            ..Default::default()
        };
        let dotted = stroke(vec![0.0, 9.0]);
        assert_eq!(dotted.dash_style(), DashStyle::Dotted);
        let dashed = stroke(pattern_for(DashStyle::Dashed, &dotted));
        assert_eq!(dashed.dash_style(), DashStyle::Dashed);
        assert_eq!(
            dashed.dash_length_spacing().1,
            9.0,
            "the dot's period became the dash's gap, so the ink stays put"
        );
        let back = stroke(pattern_for(DashStyle::Dotted, &dashed));
        assert_eq!(back.dashes, dotted.dashes, "round trip lost the spacing");

        let solid = stroke(pattern_for(DashStyle::Solid, &dashed));
        assert_eq!(solid.dash_style(), DashStyle::Solid);
        let fresh = stroke(pattern_for(DashStyle::Dashed, &solid));
        assert_eq!(fresh.dashes, vec![6.0, 4.0], "3 and 2 stroke widths");
        assert!(
            fresh.dashes.iter().all(|d| *d > 0.0),
            "a mode with nothing to inherit must not open on zeroes: {fresh:?}"
        );

        let long = stroke(vec![5.0, 10.0, 15.0, 5.0]);
        assert_eq!(pattern_for(DashStyle::Custom, &long), long.dashes);
        assert_eq!(pattern_for(DashStyle::Custom, &dashed).len(), 4);
    }

    /// A dotted spacing under the stroke width survives the tabs, and re-picking the lit tab is a no-op.
    ///
    /// flip: `.max(unit)` restored in `pattern_for`'s Dotted arm → fails at the one-click `[0.0, 4.0]` assertion.
    #[test]
    fn a_dotted_spacing_under_the_stroke_width_survives_a_mode_round_trip() {
        let stroke = |dashes: Vec<f64>| Stroke {
            dashes,
            width: 4.0,
            ..Default::default()
        };
        let tight = stroke(vec![0.0, 2.0]);
        assert_eq!(
            tight.dash_style(),
            DashStyle::Dotted,
            "fixture: a spacing under the width is still a dotted stroke"
        );
        assert!(
            tight.dot_spacing() < tight.width,
            "fixture: and it must actually be under it, or the clamp cannot fire"
        );

        // One click: the tab that is already lit is a live button.
        assert_eq!(
            pattern_for(DashStyle::Dotted, &tight),
            tight.dashes,
            "re-picking the lit Dotted tab must not move the spacing"
        );
        // The other modes, each asked of a stroke already in it (a setup that
        // clamped first would pass under the defect).
        for style in [DashStyle::Dashed, DashStyle::Custom, DashStyle::Solid] {
            let s = stroke(pattern_for(style, &tight));
            assert_eq!(
                pattern_for(s.dash_style(), &s),
                s.dashes,
                "{style:?}: re-picking the lit tab is a no-op"
            );
        }

        let dashed = stroke(pattern_for(DashStyle::Dashed, &tight));
        let back = stroke(pattern_for(DashStyle::Dotted, &dashed));
        assert_eq!(
            back.dashes, tight.dashes,
            "and the round trip comes back where it started"
        );

        let solid = stroke(pattern_for(DashStyle::Solid, &tight));
        let fresh = stroke(pattern_for(DashStyle::Dotted, &solid));
        assert_eq!(
            fresh.dashes,
            vec![0.0, 8.0],
            "from Solid, the dotted default is two stroke widths"
        );
    }
}

#[cfg(test)]
mod stroke_row_tests {
    use super::*;

    /// A context with the theme's fonts installed.
    fn context() -> egui::Context {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        ctx
    }

    /// Every rect a pass painted whose height is in `range`, top-left first.
    fn painted_rows(output: &egui::FullOutput, range: std::ops::Range<f32>) -> Vec<egui::Rect> {
        let mut out: Vec<egui::Rect> = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if range.contains(&r.rect.height()) => Some(r.rect),
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| {
            a.top()
                .total_cmp(&b.top())
                .then(a.left().total_cmp(&b.left()))
        });
        out
    }

    /// A stroke's two rows sit `ui::CARD_ROW_GAP` apart and two strokes twice that, asserted as exact gaps
    /// (a ratio would pass with banked spacing); `paint_unit` is driven directly.
    #[test]
    fn two_rows_of_one_stroke_sit_half_as_far_apart_as_two_strokes() {
        let ctx = context();
        let mut rows: Vec<egui::Rect> = Vec::new();
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
            let row = |rows: &mut Vec<egui::Rect>, ui: &mut egui::Ui| {
                rows.push(
                    ui.allocate_exact_size(egui::vec2(200.0, 28.0), egui::Sense::empty())
                        .0,
                );
            };
            for unit in 0..3 {
                paint_unit(ui, &mut rows, unit == 2, row, row);
            }
        });
        assert_eq!(rows.len(), 6, "three strokes of two rows each");
        let gaps: Vec<f32> = rows
            .windows(2)
            .map(|w| w[1].top() - w[0].bottom())
            .collect();
        let (within, between) = (gaps[0], gaps[1]);
        assert_eq!(
            gaps,
            vec![within, between, within, between, within],
            "the rhythm is not the same down the list: {gaps:?}"
        );
        assert_eq!(
            within,
            ui::CARD_ROW_GAP,
            "a stroke's two rows must sit exactly as far apart as an image fill's two lines"
        );
        assert_eq!(
            between,
            within * 2.0,
            "two strokes {between} apart against {within} within one is not a group"
        );
    }

    /// A dimmed control is hovered only through a claimant of its own, not the widget or the
    /// scope around it, for both a `ui::menu_item` and a `ui::value_field`.
    #[test]
    fn a_dimmed_control_can_be_hovered_only_through_a_claimant_of_its_own() {
        /// `(the widget, the scope around it, an explicit claimant over the same
        /// rect)` once the pointer has settled on `content` drawn `enabled` or not.
        fn hovers(
            ctx: &egui::Context,
            enabled: bool,
            content: &dyn Fn(&mut egui::Ui) -> egui::Response,
        ) -> (bool, bool, bool) {
            let mut at = None;
            let mut out = (false, false, false);
            for _ in 0..4 {
                let events = at
                    .map(|p| vec![egui::Event::PointerMoved(p)])
                    .unwrap_or_default();
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_max_width(250.0);
                        let scoped = ui.scope(|ui| {
                            if !enabled {
                                ui.disable();
                            }
                            content(ui)
                        });
                        at = Some(scoped.inner.rect.center());
                        let claim = ui.interact(
                            scoped.inner.rect,
                            ui.scope_id().with("dimmed-claim"),
                            egui::Sense::empty(),
                        );
                        out = (
                            scoped.inner.hovered(),
                            scoped.response.hovered(),
                            claim.hovered(),
                        );
                    },
                );
            }
            out
        }
        let ctx = context();
        let row = |ui: &mut egui::Ui| ui::menu_item(ui, icon::CROP, "Edit crop…", ui::MENU_ROW_H);
        let field = |ui: &mut egui::Ui| {
            let mut v = 100.0_f64;
            value_field(
                ui,
                egui::vec2(250.0, 26.0),
                Prefix::Icon(icon::RESIZE),
                &mut v,
                Scrub::whole(0.5).range(1.0..=10_000.0),
                |d| d.suffix("%"),
            )
        };

        for (what, content) in [
            (
                "a menu row",
                &row as &dyn Fn(&mut egui::Ui) -> egui::Response,
            ),
            ("a value field", &field),
        ] {
            // The fixture must reach the hovered state at all.
            let (widget, scope, claim) = hovers(&ctx, true, content);
            assert!(
                widget && claim,
                "{what}: the pointer never landed on it — widget {widget}, claim {claim}"
            );
            assert!(
                !scope,
                "{what}: `Ui::scope`'s response was hovered while live — if this \
                 ever becomes true, the popover is showing two tooltips at once"
            );

            let (widget, scope, claim) = hovers(&ctx, false, content);
            assert!(
                !widget,
                "{what}: a widget inside a disabled Ui reported a hover — if this \
                 becomes true, the second claimant is no longer needed"
            );
            assert!(
                !scope,
                "{what}: `Ui::scope`'s response was hovered — this is the spelling \
                 both dimmed tooltips had first, and it showed nothing"
            );
            assert!(
                claim,
                "{what}: an explicit `Sense::empty()` claimant over the same rect \
                 must see the pointer; it is the only thing that can explain a \
                 dimmed control, and it works by being allocated **last** rather \
                 than by sensing anything (§15 D688)"
            );
        }
    }

    /// The widest number the Scale field can reach (`9999.99%`, since `ui::number(2)` trims
    /// zeros) still clears its half-width field's edge; a `value_field` lays the number out after its prefix.
    #[test]
    fn the_scale_fields_widest_value_clears_its_label() {
        /// The right edge of the rightmost thing a field painted, in its own coordinates.
        fn ink(ctx: &egui::Context, width: f32, mut v: f64) -> f32 {
            let out = ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(width);
                ui::value_field(
                    ui,
                    egui::vec2(width, 26.0),
                    Prefix::Icon(icon::RESIZE),
                    &mut v,
                    Scrub::fine(0.5, 2).range(1.0..=10_000.0),
                    |d| d.suffix("%").custom_formatter(ui::number(2)),
                );
            });
            out.shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.pos.x + t.galley.size().x),
                    _ => None,
                })
                .fold(0.0_f32, f32::max)
        }

        let ctx = context();
        // Mirrors `image_edit_card`'s own `(inner - ui::CARD_COL_GAP) / 2.0`.
        let half =
            (ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD) - ui::CARD_COL_GAP) / 2.0;
        let end = ink(&ctx, half, 9_999.99);
        assert!(
            end < half,
            "`Scale 9999.99%` runs to {end} in a {half}pt field — the number is \
             over the edge and the field is clipping it"
        );
        assert!(
            half - end > 4.0,
            "only {} of right padding against the 10 on the left; the field reads \
             as overfull even though nothing is cut",
            half - end
        );

        // The same field narrowed must overflow, or the test cannot tell a fit from a clip.
        let narrow = ink(&ctx, 70.0, 9_999.99);
        assert!(
            narrow > 70.0,
            "a 70pt field must overflow (ink ends at {narrow}), or this test \
             cannot tell a fit from a clip"
        );
    }

    /// Image editing's card is one column of one height: `ui::segmented` pads a cell by two points
    /// a side, so `TRACK_CELL` is `CELL` minus that. Reproduces the card's column arithmetic;
    /// `image_edit_card` itself is not driven.
    #[test]
    fn the_image_cards_tracks_and_fields_are_one_height() {
        /// What the card's column paints: the two tracks and the field under
        /// them, top to bottom.
        struct Column {
            tabs: egui::Rect,
            modes: egui::Rect,
            field: egui::Rect,
            /// Two more fields inside one bare `ui.scope`, the adjustment rows' structure.
            scoped: (egui::Rect, egui::Rect),
        }
        /// `track_cell` is what the tracks are asked for; `cell` is the fields' height.
        fn column(ctx: &egui::Context, track_cell: f32, cell: f32) -> Column {
            let out = ctx.run_ui(Default::default(), |ui| {
                // `POPOVER_W` less the card's padding and border: the `inner` its controls use.
                ui.set_max_width(ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = IMAGE_CARD_GAP;
                    let inner = ui.available_width();
                    segmented(ui, inner, track_cell, 2, 0, |p, i, r, on| {
                        segment_label(p, r, ["Settings", "Adjustments"][i], on)
                    });
                    segmented(ui, inner, track_cell, 4, 0, |p, i, r, on| {
                        segment_label(p, r, ["Fill", "Fit", "Crop", "Tile"][i], on)
                    });
                    let field = |ui: &mut egui::Ui, name: &str| {
                        ui::field_row(ui, egui::vec2(inner, cell), |ui| {
                            ui.label(name);
                            // The right-to-left tail stretches the frame to its allocated width.
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label("100%");
                                },
                            );
                        });
                    };
                    field(ui, "Scale");
                    // It has to be two rows: a scope's own pitch only shows between items inside it.
                    ui.scope(|ui| {
                        field(ui, "Exposure");
                        field(ui, "Contrast");
                    });
                });
            });
            // Picked by width, ordered by top, de-duplicated because a track paints its
            // box twice (ground, then hairline), which would shift `full[2]`.
            let want = ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD);
            let mut full: Vec<egui::Rect> = Vec::new();
            for r in painted_rows(&out, 0.0..200.0) {
                if (r.width() - want).abs() < 1.01 && !full.contains(&r) {
                    full.push(r);
                }
            }
            assert!(
                full.len() >= 5,
                "the fixture painted {} full-width rects, not the two tracks and \
                 three fields: {full:?}",
                full.len()
            );
            Column {
                tabs: full[0],
                modes: full[1],
                field: full[2],
                scoped: (full[3], full[4]),
            }
        }
        let ctx = context();

        let c = column(&ctx, 26.0 - 4.0, 26.0);
        assert!(
            c.tabs.top() < c.modes.top() && c.modes.top() < c.field.top(),
            "the fixture is not a column: {:?}",
            (c.tabs, c.modes, c.field)
        );
        assert!(
            (c.tabs.height() - c.field.height()).abs() < 0.51,
            "the tab strip paints {} beside a {} field — `segmented` names the \
             cell and pads two either side, so the number it is asked for is four \
             less than the height wanted",
            c.tabs.height(),
            c.field.height()
        );
        assert!(
            (c.modes.height() - c.field.height()).abs() < 0.51,
            "the mode strip paints {} beside a {} field",
            c.modes.height(),
            c.field.height()
        );
        assert!(
            (c.field.height() - 26.0).abs() < 0.51,
            "the fixture's fields are {} tall, not the card's 26 — this test is \
             measuring against the wrong yardstick",
            c.field.height()
        );
        assert!(
            (c.tabs.left() - c.field.left()).abs() < 0.51
                && (c.tabs.right() - c.field.right()).abs() < 0.51
                && (c.modes.left() - c.field.left()).abs() < 0.51,
            "the card's column is ragged: {:?}",
            (c.tabs, c.modes, c.field)
        );

        // One pitch down the whole column, `IMAGE_CARD_GAP`; rows inside a bare
        // `ui.scope` must not use a pitch of the scope's own.
        for (what, gap) in [
            ("tabs → modes", c.modes.top() - c.tabs.bottom()),
            ("modes → field", c.field.top() - c.modes.bottom()),
            ("field → the scope", c.scoped.0.top() - c.field.bottom()),
            (
                "two rows inside one scope",
                c.scoped.1.top() - c.scoped.0.bottom(),
            ),
        ] {
            assert!(
                (gap - IMAGE_CARD_GAP).abs() < 0.51,
                "{what} sits {gap} apart, not the card's {IMAGE_CARD_GAP} — the \
                 report was that seven rows at a pitch of their own read as a \
                 table rather than as seven controls"
            );
        }

        // The likely mistake: `CELL` passed straight through paints 30 against 26.
        let bare = column(&ctx, 26.0, 26.0);
        assert!(
            (bare.tabs.height() - 30.0).abs() < 0.51
                && (bare.tabs.height() - bare.field.height() - 4.0).abs() < 0.51,
            "a cell of 26 must paint 30, four proud of its field — got {} against \
             {}; if this drifts the comment on TRACK_CELL is describing something \
             else",
            bare.tabs.height(),
            bare.field.height()
        );
    }

    /// A stroke's second-row controls are all as tall as its fields: a `ComboBox` left alone
    /// paints 26px against 28. Asserts nothing is off-height rather than counting 28px rects.
    #[test]
    fn a_strokes_controls_are_all_the_same_height_as_its_fields() {
        /// A stroke's second line, with `fix` deciding whether the combos are told their height.
        fn row(ctx: &egui::Context, fix: bool) -> Vec<egui::Rect> {
            let out = ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(268.0);
                for (salt, text) in [("probe-align", "Inside"), ("probe-sides", "All sides")] {
                    ui.scope(|ui| {
                        if fix {
                            ui.spacing_mut().interact_size.y = 28.0;
                            ui.spacing_mut().button_padding.y = 0.0;
                        }
                        egui::ComboBox::from_id_salt(salt)
                            .width(120.0)
                            .selected_text(text)
                            .show_ui(ui, |_| {});
                    });
                }
                ui::field_row(ui, egui::vec2(80.0, 28.0), |ui| {
                    ui.label("1");
                });
                ui::field_button(ui, icon::SLIDERS_HORIZONTAL, 28.0, ui::FieldButton::Off);
                ui::field_button(ui, icon::SIDES_SEPARATE, 28.0, ui::FieldButton::Off);
            });
            painted_rows(&out, 20.0..40.0)
        }
        let ctx = context();
        let odd = |rects: &[egui::Rect]| -> Vec<f32> {
            rects
                .iter()
                .map(|r| r.height())
                .filter(|h| (h - 28.0).abs() > 0.51)
                .collect()
        };
        // Unfixed, a `ComboBox` comes out short; pinned so the probe cannot pass vacuously.
        let broken = odd(&row(&ctx, false));
        assert!(
            !broken.is_empty(),
            "a combo left to size itself should not already match the fields"
        );
        let fixed = odd(&row(&ctx, true));
        assert!(
            fixed.is_empty(),
            "these controls painted {fixed:?} instead of 28 — the combos sat off the \
             fields' baseline"
        );
    }

    /// An Ends dropdown's face is its marker drawn, no name, and keeps its width; the
    /// name is in its tooltip.
    /// flip: `end_combo`'s face given the marker's label → fails at "no word on the face".
    #[test]
    fn an_ends_dropdown_draws_its_marker_and_keeps_its_width() {
        const W: f32 = 60.0;
        let ctx = context();
        let mut faces = Vec::new();
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(268.0);
            ui.horizontal(|ui| {
                for at_end in [false, true] {
                    let (resp, _) =
                        MastikApp::end_combo(ui, "probe-ends", at_end, W, Marker::OpenArrow);
                    faces.push(resp.rect);
                }
            });
        });
        assert_eq!(faces.len(), 2, "both ends drew");
        for r in &faces {
            assert!(
                r.width() <= W + 0.5,
                "the face kept its width: {} against {W}",
                r.width()
            );
        }
        let mut words = Vec::new();
        let mut fills = 0;
        fn walk(s: &egui::Shape, words: &mut Vec<String>, fills: &mut usize) {
            match s {
                egui::Shape::Text(t) => words.push(t.galley.text().to_string()),
                egui::Shape::Path(p) if p.fill != egui::Color32::TRANSPARENT => *fills += 1,
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, words, fills)),
                _ => {}
            }
        }
        out.shapes
            .iter()
            .for_each(|c| walk(&c.shape, &mut words, &mut fills));
        assert!(
            !words.iter().any(|w| w.contains("arrow")),
            "no word on the face: {words:?}"
        );
        assert!(
            fills >= 4,
            "each face drew its run and chevron: {fills} fills"
        );
    }

    /// Every state of a menu row is the same height and width, so nothing in a dropdown moves
    /// when the pointer crosses it, at several display scales.
    ///
    /// A row's frame comes from its widget state, so a stroke or margin that differed between
    /// states would move the row on hover (`ui::popup_rows`). The painted height must
    /// be `ui::MENU_ROW_H` itself: a floor only raises, so this is the tripwire for a caller
    /// that leaves the padding alone. It covers rows egui sizes, not `ui::menu_item` rows.
    #[test]
    fn a_menu_rows_height_does_not_depend_on_its_state() {
        for (ppp, pad) in [
            (1.0_f32, 0.0_f32),
            (1.0, 2.0),
            (1.25, 0.0),
            (1.25, 2.0),
            (1.5, 2.0),
            (2.0, 0.0),
            (2.0, 2.0),
        ] {
            let ctx = context();
            ctx.set_pixels_per_point(ppp);
            let heights = std::cell::RefCell::new(Vec::<(&str, f32)>::new());
            let widths = std::cell::RefCell::new(Vec::<(&str, f32)>::new());
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                ui.spacing_mut().button_padding.y = pad;
                ui.scope(|ui| {
                    ui::menu_rows(ui);
                    // Call sites set the padding beside `menu_rows`, not inside it.
                    ui.spacing_mut().button_padding.y = pad;
                    // Selected and resting differ without a pointer, so no synthetic hover.
                    for (name, selected) in [("selected", true), ("resting", false)] {
                        let resp = ui.selectable_label(
                            selected,
                            ui::glyph_and_text(icon::UNITE_SQUARE, "Union"),
                        );
                        heights.borrow_mut().push((name, resp.rect.height()));
                        widths.borrow_mut().push((name, resp.rect.width()));
                    }
                    // A plain string too: the bug was egui's frame arithmetic.
                    let resp = ui.selectable_label(true, "Selected plain");
                    heights
                        .borrow_mut()
                        .push(("selected plain", resp.rect.height()));
                    let resp = ui.selectable_label(false, "Resting plain");
                    heights
                        .borrow_mut()
                        .push(("resting plain", resp.rect.height()));
                });
            });
            let got = heights.borrow();
            let first = got[0].1;
            for (name, h) in got.iter() {
                assert!(
                    (h - first).abs() < 0.01,
                    "{ppp}x pad={pad}: the {name} row is {h} against {first} — a row whose height \
                     depends on its state shifts every row below it"
                );
            }
            // The floor must be the one deciding, or lowering it does nothing.
            assert!(
                (first - ui::MENU_ROW_H).abs() < 0.01,
                "{ppp}x pad={pad}: a row paints at {first} where the floor is {} — a floor only \
                 ever raises, so a floor under the natural height is not a height at \
                 all and lowering it moves nothing",
                ui::MENU_ROW_H
            );
            let w = widths.borrow();
            let wide = w[0].1;
            for (name, got) in w.iter() {
                // Width matters as much as height: a hovered row wanting more width
                // grows the popup and re-lays out every row, and no floor fixes that axis.
                assert!(
                    (got - wide).abs() < 0.01,
                    "{ppp}x pad={pad}: the {name} row is {got} wide against {wide} — a row whose \
                     width depends on its state widens the popup and moves every row in it"
                );
            }
        }
    }

    /// A `ComboBox`'s `width` is what it paints (its border goes inside), so the sides combo
    /// takes the card's full width; the `ui::FIELD_BORDER_H` allowance would leave a 2px notch.
    #[test]
    fn a_combo_paints_the_width_it_is_given_hairline_included() {
        const CARD: f32 = 268.0;
        let ctx = context();
        let painted = |sub: f32| {
            let out = ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(CARD);
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 28.0;
                    ui.spacing_mut().button_padding.y = 0.0;
                    egui::ComboBox::from_id_salt(("probe-width", sub as i32))
                        .width(ui.available_width() - sub)
                        .selected_text("All sides")
                        .show_ui(ui, |_| {});
                });
            });
            painted_rows(&out, 27.5..28.5)
                .first()
                .map(|r| r.width())
                .unwrap_or(0.0)
        };
        assert!(
            (painted(0.0) - CARD).abs() < 0.51,
            "the full width painted {}, want {CARD}",
            painted(0.0)
        );
        assert!(
            (painted(ui::FIELD_BORDER_H) - (CARD - ui::FIELD_BORDER_H)).abs() < 0.51,
            "taking the hairline off should visibly shorten it, so the allowance is \
             wrong here rather than harmless"
        );
    }

    /// The custom per-side widths are two rows of two, each half the card less the gap (`1fr 1fr`).
    #[test]
    fn the_custom_side_widths_lay_out_two_by_two() {
        const CARD: f32 = 268.0;
        let ctx = context();
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(CARD);
            for pair in [
                [(0_usize, icon::SIDE_TOP), (1, icon::SIDE_RIGHT)],
                [(3_usize, icon::SIDE_LEFT), (2, icon::SIDE_BOTTOM)],
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    let w = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
                    for (i, glyph) in pair {
                        let mut v = i as f64;
                        value_field(
                            ui,
                            egui::vec2(w, 28.0),
                            Prefix::Icon(glyph),
                            &mut v,
                            Scrub::whole(0.5),
                            |d| d,
                        );
                    }
                });
            }
        });
        let painted = painted_rows(&out, 27.5..28.5);
        assert_eq!(painted.len(), 4, "four fields: {painted:?}");
        let tops: Vec<f32> = painted.iter().map(|r| r.top()).collect();
        assert!(
            (tops[0] - tops[1]).abs() < 0.51,
            "the first two must share a line: {tops:?}"
        );
        assert!(
            (tops[2] - tops[3]).abs() < 0.51,
            "and so must the second two: {tops:?}"
        );
        assert!(
            tops[2] > tops[0] + 20.0,
            "the second line has to be below the first: {tops:?}"
        );
        let want = (CARD - 6.0) / 2.0;
        for r in &painted {
            assert!(
                (r.width() - want).abs() < 1.0,
                "field {r:?} is {} wide, want {want}",
                r.width()
            );
        }
        let span = painted[1].right() - painted[0].left();
        assert!(
            (span - CARD).abs() < 1.0,
            "the pair spans {span} of a {CARD} card"
        );
    }

    /// The stroke popover fits four tabs and a close button inside its padding; reads `POPOVER_W`.
    #[test]
    fn the_settings_popup_fits_four_tabs_and_a_close_button() {
        const MENU_W: f32 = crate::app::POPOVER_W;
        let inner = ui::menu_inner_w(MENU_W, ui::POPOVER_PAD);
        // Mirrors the popover's own `inner - ui::CLOSE_BUTTON_W - ui::CARD_COL_GAP`.
        let tabs = inner - ui::CLOSE_BUTTON_W - ui::CARD_COL_GAP;
        let cell = (tabs - 4.0 - 2.0 * 3.0) / 4.0;
        assert!(
            cell >= 44.0,
            "a {cell}px cell is too narrow for \"Custom\" at 10.5pt"
        );
        assert!(
            tabs + ui::CARD_COL_GAP + ui::CLOSE_BUTTON_W <= inner + 0.01,
            "the tab row plus the close button overflows the popup"
        );

        let ctx = context();
        let widest = ctx.fonts_mut(|f| {
            DashStyle::ALL
                .iter()
                .map(|d| {
                    f.layout_no_wrap(
                        d.label().to_owned(),
                        egui::FontId::proportional(ui::SEGMENT_LABEL_PT),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
                })
                .fold(0.0_f32, f32::max)
        });
        assert!(
            widest <= cell - 4.0,
            "the widest tab label inks {widest}px in a {cell}px cell"
        );
    }
}

#[cfg(test)]
mod stroke_card_geometry_tests {
    //! The Stroke card's own height, measured on the real card.
    use super::*;
    use crate::app::MastikApp;

    const AREA: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(280.0, 900.0),
    };

    /// A headless app with one rect carrying `n` strokes, selected.
    fn app_with_strokes(ctx: &egui::Context, n: usize) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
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
        app.session.adopt_document(doc, None);
        if n > 0 {
            app.session
                .try_commit(Transaction(vec![Operation::SetStrokes {
                    id,
                    strokes: mastik_core::item::keyed_by_position((0..n).map(|i| Stroke {
                        width: 1.0 + i as f64,
                        ..Default::default()
                    })),
                }]))
                .expect("strokes to draw");
        }
        app.session.selection.set_one(id);
        (app, id)
    }

    /// The height the Stroke card occupies for a layer with `n` strokes.
    fn card_height(n: usize) -> f32 {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_with_strokes(&ctx, n);
        let mut height = 0.0;
        // Two passes: ids and sizes settle on the first.
        for _ in 0..2 {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(AREA),
                    ..Default::default()
                },
                |ui| {
                    let scope = PaintScope::Node(id);
                    let shown = app.strokes_shown(scope);
                    let before = ui.min_rect().height();
                    app.inspector_stroke(ui, scope, &shown, false);
                    height = ui.min_rect().height() - before;
                },
            );
            let _ = out;
        }
        height
    }

    /// The card with nothing in its body: the header, the frame and the padding —
    /// everything whose height is not the stroke list.
    fn chrome_height() -> f32 {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _) = app_with_strokes(&ctx, 0);
        let mut height = 0.0;
        for _ in 0..2 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(AREA),
                    ..Default::default()
                },
                |ui| {
                    let before = ui.min_rect().height();
                    app.panel(ui, Card::Stroke, None, |_, _| {});
                    height = ui.min_rect().height() - before;
                },
            );
        }
        height
    }

    /// The last stroke in the card gets no trailing gap: `inspector_stroke` passes `paint_unit`'s
    /// `last` flag correctly.
    ///
    /// A wrong flag adds one gap at every `n`, so differences between card heights agree in both
    /// worlds and only the absolute height past `chrome_height` tells them apart.
    #[test]
    fn the_last_stroke_in_the_card_gets_no_trailing_gap() {
        let (chrome, h1, h2, h3) = (
            chrome_height(),
            card_height(1),
            card_height(2),
            card_height(3),
        );

        assert_eq!(
            h3 - h2,
            h2 - h1,
            "every stroke past the first has to cost the same: {h1}, {h2}, {h3}"
        );

        // One unit is what a card grows by, less the gap that joins it to the one above.
        let unit = (h2 - h1) - ui::CARD_ROW_GAP;
        assert_eq!(
            h1 - chrome,
            unit,
            "a card holding one stroke must be exactly one unit tall past its \
             chrome ({chrome}); {} means the last unit is still allocating its \
             trailing gap",
            h1 - chrome
        );
    }

    /// A stroke unit's two rows end on the same x, a relation between rows rather than a number.
    #[test]
    fn a_stroke_units_two_rows_end_on_the_same_x() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_with_strokes(&ctx, 1);
        let mut rights: Vec<f32> = Vec::new();
        for _ in 0..2 {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(AREA),
                    ..Default::default()
                },
                |ui| {
                    let scope = PaintScope::Node(id);
                    let shown = app.strokes_shown(scope);
                    app.inspector_stroke(ui, scope, &shown, false);
                },
            );
            // Every stroked control box in the card, grouped into rows by centre y,
            // keeping each row's **rightmost** edge: the last control says where the
            // column ends.
            let mut boxes: Vec<(f32, f32)> = Vec::new();
            fn walk(s: &egui::Shape, v: &mut Vec<(f32, f32)>) {
                match s {
                    egui::Shape::Rect(r)
                        if r.stroke.width > 0.0
                            && r.rect.height() >= 18.0
                            && r.rect.height() <= 34.0
                            && r.rect.width() >= 14.0 =>
                    {
                        v.push((r.rect.center().y, r.rect.right()))
                    }
                    egui::Shape::Vec(x) => x.iter().for_each(|s| walk(s, v)),
                    _ => {}
                }
            }
            for cs in &out.shapes {
                walk(&cs.shape, &mut boxes);
            }
            boxes.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mut rows: Vec<(f32, f32)> = Vec::new();
            for (y, right) in boxes {
                match rows.last_mut() {
                    Some(row) if (row.0 - y).abs() < 4.0 => row.1 = row.1.max(right),
                    _ => rows.push((y, right)),
                }
            }
            rights = rows.into_iter().map(|(_, r)| r).collect();
        }
        assert!(
            rights.len() >= 2,
            "the fixture: a stroke unit draws more than one row of controls, got \
             {rights:?}"
        );
        let mut edges = rights.clone();
        edges.sort_by(|a, b| a.partial_cmp(b).unwrap());
        edges.dedup();
        assert_eq!(
            edges.len(),
            1,
            "every row of one stroke unit ends on the same x; {rights:?} means a \
             row is computing its own gap"
        );
    }
}

#[cfg(test)]
mod dash_list_field_tests {
    //! Opening the custom dash list and closing it must not rewrite the numbers. Focus is taken
    //! with `request_focus`/`surrender_focus` on the field's explicit id.

    use super::{dash_list_text, parse_dash_list};
    use crate::app::MastikApp;
    use crate::theme;
    use eframe::egui;
    use mastik_core::Stroke;

    fn field_id() -> egui::Id {
        egui::Id::unique(("stroke-dash-list", 0_usize))
    }

    /// Draw the dash field one frame, `focused` deciding whether it holds the keyboard.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        s: &Stroke,
        focused: bool,
        typed: Option<&str>,
    ) -> Option<Stroke> {
        if focused {
            ctx.memory_mut(|m| m.request_focus(field_id()));
        } else {
            ctx.memory_mut(|m| m.surrender_focus(field_id()));
        }
        let mut out = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                if let Some(t) = typed {
                    app.popovers.stroke_dash_text = Some((0, t.to_string()));
                }
                out = app.dash_list_field(ui, 260.0, 24.0, 0, s);
            },
        );
        out
    }

    fn app_and_stroke(ctx: &egui::Context, dashes: Vec<f64>) -> (MastikApp, Stroke) {
        theme::install(ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        (
            MastikApp::headless(ctx),
            Stroke {
                dashes,
                width: 2.0,
                ..Default::default()
            },
        )
    }

    /// A click in and out with nothing typed writes nothing, even where the printed text is lossy.
    ///
    /// flip: dropping the `text != dash_list_text(&s.dashes)` term → fails at the first `assert_eq!` after the frames.
    #[test]
    fn opening_the_dash_list_and_closing_it_does_not_round_the_numbers() {
        let ctx = crate::theme::test_context();
        let (mut app, s) = app_and_stroke(&ctx, vec![5.000_000_000_1, 10.0]);

        // The fixture's printed text does not parse back to the value it came from.
        let printed = dash_list_text(&s.dashes);
        assert_eq!(printed, "5, 10");
        assert_ne!(parse_dash_list(&printed), Some(s.dashes.clone()));

        // Staged, not typed: `request_focus` before a frame leaves `gained_focus` false.
        assert_eq!(frame(&ctx, &mut app, &s, true, None), None, "the click in");
        let out = frame(&ctx, &mut app, &s, false, Some(&printed));
        assert!(
            app.popovers.stroke_dash_text.is_none(),
            "fixture: the field reported lost_focus and cleared its buffer"
        );
        assert_eq!(out, None, "and it wrote nothing back");
    }

    /// A list that does not parse stays in the field when focus leaves, writing
    /// nothing, so it can be fixed rather than retyped.
    /// flip: clear `stroke_dash_text` on every `lost_focus` → fails at "kept".
    #[test]
    fn a_refused_dash_list_is_kept_in_the_field() {
        let ctx = crate::theme::test_context();
        let (mut app, s) = app_and_stroke(&ctx, vec![4.0, 2.0]);
        assert_eq!(
            parse_dash_list("4, x"),
            None,
            "fixture: the text is refused"
        );
        assert_eq!(frame(&ctx, &mut app, &s, true, Some("4, x")), None);
        let out = frame(&ctx, &mut app, &s, false, None);
        assert_eq!(out, None, "nothing written");
        assert_eq!(
            app.popovers.stroke_dash_text,
            Some((0, "4, x".to_string())),
            "kept, ringed, until fixed or dropped"
        );
    }

    /// The focused dash list wears one typing edge, the row's.
    /// flip: `dash_list_field` paints its own `typing_edge` again → fails at "one".
    #[test]
    fn a_focused_dash_list_wears_one_typing_edge() {
        let ctx = crate::theme::test_context();
        let (mut app, s) = app_and_stroke(&ctx, vec![4.0, 2.0]);
        let mut edges = 0;
        for pass in 0..3 {
            ctx.memory_mut(|m| m.request_focus(field_id()));
            let out = ctx.run_ui(Default::default(), |ui| {
                let _ = app.dash_list_field(ui, 260.0, 24.0, 0, &s);
            });
            if pass < 2 {
                continue;
            }
            let mut count = |s: &egui::Shape| {
                if let egui::Shape::Rect(r) = s
                    && r.stroke.color == theme::color::accent_700()
                {
                    edges += 1;
                }
            };
            for c in &out.shapes {
                match &c.shape {
                    egui::Shape::Vec(v) => v.iter().for_each(&mut count),
                    s => count(s),
                }
            }
        }
        assert_eq!(edges, 1, "one");
    }

    /// The control: a typed change still lands.
    #[test]
    fn a_dash_list_the_user_retypes_still_reaches_the_stroke() {
        let ctx = crate::theme::test_context();
        let (mut app, s) = app_and_stroke(&ctx, vec![5.0, 10.0]);
        assert_eq!(frame(&ctx, &mut app, &s, true, None), None);
        let out = frame(&ctx, &mut app, &s, false, Some("5, 20"));
        assert_eq!(
            out.map(|w| w.dashes),
            Some(vec![5.0, 20.0]),
            "a real edit is not a no-op"
        );
    }
}

#[cfg(test)]
mod width_note_tests {
    use super::*;

    /// One selected group's stroke is its contents', whose handles it never
    /// draws, so the note sends the user inside rather than to the handles.
    /// flip: `width_handles_note` reading one selected layer as the handles'
    /// whatever its scope → fails at "a group".
    #[test]
    fn a_groups_width_note_sends_the_user_inside() {
        let root = mastik_core::IdSource::new(0x5E).mint();
        let doc = mastik_core::Document::new(root);
        let note = |scope, custom| width_handles_note(&doc, &[root], scope, custom);
        assert!(note(PaintScope::Node(root), false).starts_with("Drag the width handles"));
        assert!(
            note(PaintScope::Selection, false).contains("inside"),
            "a group"
        );
        assert!(
            note(PaintScope::Selection, true).contains("inside"),
            "a custom one"
        );
        let two = width_handles_note(&doc, &[root, root], PaintScope::Selection, false);
        assert!(two.starts_with("Select one layer"), "several");
    }
}
