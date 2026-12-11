//! The Effects card: one row per effect, the popover behind each row, and the
//! writes that keep several layers' stacks agreeing.

use super::*;

/// What an effect row's controls asked for, on [`RowOut`]'s terms: the row
/// reports and the panel decides. No `rect`: a carried row's rect comes from
/// `carried_unit`, which wraps it.
#[derive(Default, Clone, Copy)]
struct EffectRowOut {
    remove: bool,
    toggle: bool,
    /// The row itself was clicked: show or hide its popover.
    open: bool,
    /// An instance's overridden effect asked for its main's back.
    reset: bool,
    /// Its grip began a drag: the row is being carried to a new place in the stack.
    grabbed: bool,
}
/// The track an effect's number `slot` (an `EffectVars` place) keys: a shadow's
/// x, y, blur and spread, or a layer or background blur's radius (a progressive
/// blur's start and end both name it, so both carry its refusal). `None` for an
/// effect no track reaches.
fn effect_property(
    kind: &EffectKind,
    item: mastik_core::ItemId,
    slot: usize,
) -> Option<MotionProperty> {
    use mastik_core::{EFFECT_BLUR, EFFECT_SPREAD, EFFECT_X, EFFECT_Y};
    match kind {
        EffectKind::DropShadow(_) | EffectKind::InnerShadow(_) => match slot {
            EFFECT_X => Some(MotionProperty::ShadowX(item)),
            EFFECT_Y => Some(MotionProperty::ShadowY(item)),
            EFFECT_BLUR => Some(MotionProperty::ShadowBlur(item)),
            EFFECT_SPREAD => Some(MotionProperty::ShadowSpread(item)),
            _ => None,
        },
        EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } => {
            Some(MotionProperty::Blur(item))
        }
        _ => None,
    }
}
/// The glyph an effect row wears; the kinds read as one set.
pub(crate) fn effect_glyph(kind: &EffectKind) -> &'static str {
    match kind {
        EffectKind::DropShadow(_) => icon::DROP_HALF_BOTTOM,
        EffectKind::InnerShadow(_) => icon::DROP_HALF,
        EffectKind::LayerBlur { .. } => icon::LAYER_BLUR,
        EffectKind::Sharpen { .. } => icon::SHARPEN,
        EffectKind::Noise(_) => icon::GRAIN,
        EffectKind::Texture(_) => icon::TEXTURE,
        EffectKind::BackgroundBlur { .. } => icon::SQUARE_DOTS,
        EffectKind::Glass(_) => icon::GLASS,
        EffectKind::Filters(_) => icon::SUN,
    }
}
/// The glyph of an Effects step that rewrote the stack `before` into `after`:
/// the row glyph of the effect it added, removed, changed or moved first.
fn effects_step_glyph(before: &[Keyed<Effect>], after: &[Keyed<Effect>]) -> &'static str {
    after
        .iter()
        .find(|e| !before.contains(e))
        .or_else(|| before.iter().find(|e| !after.contains(e)))
        .or_else(|| {
            after
                .iter()
                .zip(before)
                .find(|(a, b)| a != b)
                .map(|(a, _)| a)
        })
        .or(after.first())
        .map_or(icon::DROP_HALF_BOTTOM, |e| effect_glyph(&e.kind))
}
/// The faint numbers after an effect row's name.
///
/// A shadow's drop and blur (`8 · 16`), so a stack of shadows can be told apart, a
/// blur's radius (a progressive one's two, `24 → 0`), a glass's radius,
/// a sharpen's amount and radius (`60% · 1.5`), a noise's density, a texture's
/// amount, or how many filter channels are off neutral
/// ([`mastik_core::Filters::changed`]).
pub(super) fn effect_summary(kind: &EffectKind) -> String {
    match kind {
        EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => {
            let n = |x: f64| ui::number(2)(x, 0..=2);
            format!("{} · {}", n(s.offset.y), n(s.blur))
        }
        // A progressive blur's two radii, start first.
        EffectKind::LayerBlur { radius, ramp } | EffectKind::BackgroundBlur { radius, ramp } => {
            match ramp {
                Some(r) => format!(
                    "{} → {}",
                    ui::number(2)(*radius, 0..=2),
                    ui::number(2)(r.end, 0..=2)
                ),
                None => ui::number(2)(*radius, 0..=2),
            }
        }
        EffectKind::Glass(g) => ui::number(2)(g.blur, 0..=2),
        EffectKind::Sharpen { amount, radius } => {
            format!("{:.0}% · {}", amount * 100.0, ui::number(2)(*radius, 0..=2))
        }
        EffectKind::Noise(n) => format!("{:.0}%", n.density * 100.0),
        EffectKind::Texture(t) => ui::number(2)(t.amount, 0..=2),
        EffectKind::Filters(f) => f.changed().to_string(),
    }
}
/// What a row's tooltip says: what the popover holds, and what the number is.
fn effect_hint(kind: &EffectKind) -> &'static str {
    match kind {
        EffectKind::DropShadow(_) => {
            "Cast behind the layer — offset, blur, spread and colour. The numbers are how \
             far down it falls and its blur"
        }
        EffectKind::InnerShadow(_) => {
            "Cast inside the layer — offset, blur, spread and colour. The numbers are how \
             far down it falls and its blur"
        }
        EffectKind::LayerBlur { ramp: Some(_), .. } => {
            "Blurs the layer's own drawing, more at one end than the other. The numbers are \
             the radius at each end"
        }
        EffectKind::LayerBlur { .. } => {
            "Blurs the layer's own drawing, children included. The number is the radius"
        }
        EffectKind::Sharpen { .. } => {
            "Crisper edges, an unsharp mask over a small blur. The numbers are the amount and \
             the radius"
        }
        EffectKind::Noise(_) => {
            "Noise in one or two colours, or many, over the layer and inside its edges. The \
             number is its density"
        }
        EffectKind::Texture(_) => {
            "Roughens the layer's outline with grain. Runs before the layer's other effects. \
             The number is how far the edge moves"
        }
        EffectKind::BackgroundBlur { ramp: Some(_), .. } => {
            "Blurs what lies behind the layer, more at one end than the other. The numbers are \
             the radius at each end"
        }
        EffectKind::BackgroundBlur { .. } => {
            "Blurs what lies behind the layer, inside its outline. The number is the radius"
        }
        EffectKind::Glass(_) => {
            "Frosted glass: blurs and bends what lies behind the layer, with a lit rim. A \
             translucent fill lets it show. The number is the blur's radius"
        }
        EffectKind::Filters(_) => {
            "Brightness, contrast, saturation and hue. The number is how many are off their \
             neutral value"
        }
    }
}

/// An effect's blend mode combo, `width` wide and [`ui::CONTROL_H`] tall: a
/// shadow's and a noise's. Pass through is left out, since an effect is no
/// container. Answers the mode picked, when it differs from `current`.
fn effect_blend_combo(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    current: BlendMode,
    hint: &str,
) -> Option<BlendMode> {
    let mut picked = None;
    ui.scope(|ui| {
        ui::combo_height(ui);
        egui::ComboBox::from_id_salt(salt)
            .icon(ui::combo_chevron)
            .width(width)
            .selected_text(ui::glyph_and_text(icon::INTERSECT_THREE, current.label()))
            .show_ui(ui, |ui| {
                ui::menu_rows(ui);
                for mode in &BlendMode::ALL[1..] {
                    let on = current == *mode;
                    if ui.selectable_label(on, mode.label()).clicked() && !on {
                        picked = Some(*mode);
                    }
                    // An item-spaced list, so not `ui::menu_sep`.
                    if BlendMode::FAMILY_ENDS.contains(mode) {
                        ui::popup_rule(ui);
                    }
                }
            })
            .response
            .on_hover_text(hint);
    });
    picked
}

impl MastikApp {
    /// [`Self::paint_order`] for the Effects card, which draws its stack top-first.
    fn effect_order(&mut self, ui: &egui::Ui, anchor: NodeId, n: usize) -> Vec<usize> {
        let y = ui.ctx().input(|i| i.pointer.interact_pos()).map(|p| p.y);
        let Some(drag) = self
            .in_flight
            .effect_drag
            .as_mut()
            .filter(|d| d.anchor == anchor)
        else {
            return paint::forward_order(n, None);
        };
        if let Some(y) = y
            && !drag.slots.is_empty()
            && n > 0
        {
            let shown_at = drag.to.min(n - 1);
            drag.to = paint::forward_landing(n, shown_at, drag.slots.gap(y));
        }
        paint::forward_order(n, Some((drag.from, drag.to)))
    }
    /// [`Self::finish_paint_drag`] for the Effects card. A drag carried from another
    /// layer's card lands nothing and ends at the release, so it cannot stay in flight.
    fn finish_effect_drag(
        &mut self,
        ui: &egui::Ui,
        anchor: NodeId,
        slots: paint::Slots,
    ) -> Option<(usize, usize)> {
        self.in_flight.effect_drag.as_ref()?;
        if let Some(drag) = self
            .in_flight
            .effect_drag
            .as_mut()
            .filter(|d| d.anchor == anchor)
        {
            drag.slots = slots;
        }
        if ui.ctx().input(|i| i.pointer.primary_down()) {
            ui::carry_cursor(ui.ctx());
            return None;
        }
        let drag = self.in_flight.effect_drag.take()?;
        (drag.anchor == anchor && drag.to != drag.from).then_some((drag.from, drag.to))
    }
    // --- effects -----------------------------------------------------------
    /// The Effects panel: one row per effect, a popover behind each row, and a
    /// `+` in the header that adds one (§5.3a, §9.4).
    ///
    /// Model order, first at the top: a pipeline, not a stack in space. Over a
    /// disagreement the `+` replaces every layer's stack, in one undo step.
    pub(super) fn inspector_effects(&mut self, ui: &mut egui::Ui, subjects: &[NodeId]) {
        let Some(&anchor) = subjects.first() else {
            return;
        };
        // `None` is a disagreement; read through the preview so a scrub over
        // several layers keeps them agreeing.
        let shared = self.shared_effects(subjects);
        let mixed = shared.is_none();
        let effects = shared.unwrap_or_default();
        // Dropped, not ignored, so returning to that layer does not reopen it.
        if self.popovers.effect_menu.is_some_and(|(n, _)| n != anchor) {
            self.popovers.effect_menu = None;
        }
        // Fill and Stroke's resting state; a disagreement counts as having
        // something. Its own edge: the paint panels consumed theirs.
        let fresh = self.effects_subject_changed();
        let ghosts = match subjects {
            [one] => self.has_ghosts(Some(*one), |n| n.effects()),
            _ => false,
        };
        self.sync_paint_collapse(
            Card::Effects,
            !mixed && effects.is_empty() && !ghosts,
            fresh,
        );
        let mut out = EffectRowOut::default();
        let mut acted: Option<usize> = None;
        let mut reorder: Option<(usize, usize)> = None;
        let source = match subjects {
            [one] => self.source_list(*one, |n| n.effects()),
            _ => None,
        };
        let mut restore = None;
        let action = Some(if mixed {
            // Live, or there would be no way out of the state.
            ui::HeadAction::new(
                icon::PLUS,
                "Replace every selected layer's effects with a new one",
            )
        } else {
            ui::HeadAction::new(icon::PLUS, "Add an effect")
        });
        let add = self.style_card(
            ui,
            Card::Effects,
            StyleSlot::Effects,
            subjects,
            action,
            |app, ui| {
                if mixed {
                    ui::selection_note(ui, "These layers have different effects");
                    return;
                }
                // An instance that removed every effect still has its ghost rows.
                if effects.is_empty() && source.as_ref().is_none_or(Vec::is_empty) {
                    ui::empty_note(ui, "No effects");
                    return;
                }
                let mut head = None;
                let states = source
                    .as_ref()
                    .map(|s| mastik_core::reset::item_states(s, &effects));
                // The row's headline number as drawn (a bound radius resolved); the
                // popover seeds from the stored list.
                let drawn = app
                    .session
                    .doc
                    .resolved_effects(anchor, &effects)
                    .into_owned();
                let carrying = app
                    .in_flight
                    .effect_drag
                    .as_ref()
                    .filter(|d| d.anchor == anchor)
                    .map(|d| d.from);
                let order = app.effect_order(ui, anchor, effects.len());
                let mut slots = paint::Slots::default();
                for &index in &order {
                    let effect = &effects[index];
                    let open = app.popovers.effect_menu == Some((anchor, index));
                    let item = states.as_ref().map(|s| s[index]);
                    let shown = drawn.get(index).unwrap_or(effect);
                    let reorderable = effects.len() > 1;
                    let ((row, resp), rect) =
                        carried_unit(ui, carrying == Some(index), ("effect-row", index), |ui| {
                            Self::effect_row(ui, index, shown, open, item, reorderable)
                        });
                    slots.push(rect.top(), rect.bottom());
                    if row.grabbed {
                        app.in_flight.effect_drag = Some(paint::EffectDrag {
                            anchor,
                            from: index,
                            to: index,
                            slots: paint::Slots::default(),
                        });
                        // Its `Area` would not follow the row.
                        app.popovers.effect_menu = None;
                    }
                    if row.remove || row.toggle || row.open || row.reset {
                        out = row;
                        acted = Some(index);
                    }
                    if open {
                        head = Some(resp);
                    }
                }
                reorder = app.finish_effect_drag(ui, anchor, slots);
                for gone in source
                    .as_deref()
                    .map(|s| mastik_core::reset::removed_items(s, &effects))
                    .unwrap_or_default()
                {
                    let lead = super::super::component::GhostLead::Glyph(effect_glyph(&gone.kind));
                    match super::super::component::ghost_row(ui, lead, gone.kind.label()) {
                        Some(ui::ResetOrPush::Reset) => restore = Some(gone.id),
                        Some(ui::ResetOrPush::Push) => {
                            if let [id] = subjects {
                                let list = Operation::SetEffects {
                                    id: *id,
                                    effects: Vec::new(),
                                };
                                app.push_item_removal(*id, &list, gone.id);
                            }
                        }
                        None => {}
                    }
                }
                // After every row, so the popover cannot claim a press meant for a
                // row below its own.
                if let (Some(head), Some((_, index))) = (head, app.popovers.effect_menu)
                    && let Some(effect) = effects.get(index)
                {
                    app.effect_menu_popup(ui, &head, subjects, index, effect);
                }
            },
        );
        if add {
            self.open_paint_panel(Card::Effects);
            let [drop, ..] = EffectKind::all_defaults();
            // Over a disagreement `effects` is empty, so this append is the
            // replacement.
            let mut next = effects.clone();
            let at = next.len();
            next.push(Keyed::new(self.session.ids.mint_item(), Effect::new(drop)));
            self.write_effects(subjects, next);
            // Straight open: the popover anchors on the row's response next frame.
            self.popovers.effect_menu = Some((anchor, at));
            return;
        }
        if let Some((from, to)) = reorder {
            self.write_effects(subjects, paint::reordered(&effects, from, to));
            // The picker and hex buffer follow their effect to its new place; the
            // popover closed at the grab.
            let n = effects.len();
            let moved = |i| paint::reordered_index(n, from, to, i);
            self.remap_slots(anchor, |slot| match slot {
                PaintSlot::Effect(i, end) => moved(i).map(|i| PaintSlot::Effect(i, end)),
                untouched => Some(untouched),
            });
            return;
        }
        // Written verbatim, not through `write_effects`, so a restored effect keeps
        // the main's id; the source exists for one subject only.
        let reset = acted.filter(|_| out.reset).map(|i| effects[i].id);
        let list = match (restore, reset, source.as_deref()) {
            (Some(_), _, Some(src)) => Some(src.to_vec()),
            (None, Some(item), Some(src)) => {
                Some(mastik_core::reset::reset_item(src, &effects, item))
            }
            _ => None,
        };
        if let (Some(list), [one]) = (list, subjects) {
            self.session
                .name_step("Effects", effects_step_glyph(&effects, &list));
            let tx = Transaction(vec![Operation::SetEffects {
                id: *one,
                effects: list,
            }]);
            self.past_rewrite(|app| app.commit_edit(tx));
            return;
        }
        let Some(index) = acted else { return };
        if out.remove {
            let mut next = effects.clone();
            next.remove(index);
            self.write_effects(subjects, next);
            // The popover, picker and hex buffer are keyed by index into a list
            // that just got shorter.
            self.popovers.effect_menu = self
                .popovers
                .effect_menu
                .and_then(|(n, i)| Some((n, paint::removed_index(index, i)?)));
            self.remap_effect_slots(anchor, index);
        } else if out.toggle {
            let mut next = effects.clone();
            next[index].visible = !next[index].visible;
            self.write_effects(subjects, next);
        } else if out.open {
            // A toggle: the dismissal rule exempts a press on the head, so
            // closing on the opening row happens here.
            self.popovers.effect_menu =
                (self.popovers.effect_menu != Some((anchor, index))).then_some((anchor, index));
        }
    }
    /// Whether the Effects panel is looking at a different subject than the last
    /// frame that drew it — and record this one from now on. Its own
    /// [`MastikApp::synced_selection`] entry, since asking consumes the edge.
    fn effects_subject_changed(&mut self) -> bool {
        self.subject_changed("Effects")
    }
    /// The stack every subject agrees on, or `None` where they disagree.
    ///
    /// Through the preview, unlike `shared_exports`, so a scrub over several layers
    /// does not read as mixed. `pub(crate)` for `picker_ui`.
    pub(crate) fn shared_effects(&self, subjects: &[NodeId]) -> Option<Vec<Keyed<Effect>>> {
        let mut nodes = subjects
            .iter()
            .filter_map(|id| self.session.display_node(*id));
        let first = nodes.next()?.effects().to_vec();
        nodes
            .all(|n| mastik_core::item::same_values(n.effects(), &first))
            .then_some(first)
    }
    /// Write one stack to every subject, as a single undo step.
    ///
    /// `effects` is an edit of the first subject's list, retargeted onto each
    /// subject's own item ids (`mastik_core::item::retarget`).
    pub(super) fn write_effects(&mut self, subjects: &[NodeId], effects: Vec<Keyed<Effect>>) {
        let anchor = subjects
            .first()
            .and_then(|id| self.session.display_node(*id))
            .map(|n| n.effects().to_vec())
            .unwrap_or_default();
        let tx = self.effects_tx(subjects, &anchor, &effects, |_, _| {});
        if !tx.0.is_empty() {
            if !self.session.has_step_name() {
                self.session
                    .name_step("Effects", effects_step_glyph(&anchor, &effects));
            }
            self.commit_edit(tx);
        }
    }
    /// Move the picker and the hex buffer off a removed effect row, or drop them.
    /// Not through [`Self::remap_paint_indices`], whose [`PaintList`] names only
    /// the lists that reorder.
    fn remap_effect_slots(&mut self, anchor: NodeId, gone: usize) {
        self.remap_slots(anchor, |slot| match slot {
            PaintSlot::Effect(i, end) => {
                paint::removed_index(gone, i).map(|i| PaintSlot::Effect(i, end))
            }
            untouched => Some(untouched),
        });
    }
    /// Preview an effect's edit while a control is held and commit once when it
    /// ends — [`Self::stroke_valve`]'s twin over the effect stack.
    pub(super) fn effect_valve(
        &mut self,
        resp: &egui::Response,
        subjects: &[NodeId],
        index: usize,
        edit: impl FnOnce(&mut EffectKind),
    ) {
        // The rows only draw where every subject agrees, so the anchor's stack is
        // the shared one.
        let Some(&anchor) = subjects.first() else {
            return;
        };
        let mut effects = match self.session.display_node(anchor) {
            Some(n) => n.effects().to_vec(),
            None => return,
        };
        let anchor_list = effects.clone();
        let Some(entry) = effects.get_mut(index) else {
            return;
        };
        edit(&mut entry.kind);
        let glyph = effect_glyph(&entry.kind);
        let tx = self.effects_tx(subjects, &anchor_list, &effects, |_, _| {});
        self.named_valve("Effects", glyph, resp, tx);
    }

    /// `SetEffects` writing `edited` (an edit of `anchor`'s list) onto every subject,
    /// retargeted as [`Self::write_effects`] does, then `spare`d against that
    /// subject's own list.
    fn effects_tx(
        &mut self,
        subjects: &[NodeId],
        anchor: &[Keyed<Effect>],
        edited: &[Keyed<Effect>],
        spare: impl Fn(NodeId, &mut Vec<Keyed<Effect>>),
    ) -> Transaction {
        let session = &mut self.session;
        Transaction(
            subjects
                .iter()
                .map(|id| {
                    let own = session.doc.get(*id).map(|n| n.effects()).unwrap_or(&[]);
                    let mut effects =
                        mastik_core::item::retarget(anchor, own, edited, &mut session.ids);
                    spare(*id, &mut effects);
                    Operation::SetEffects { id: *id, effects }
                })
                .collect(),
        )
    }
    /// Effect `index` of the first subject's stack, as shown, handed to `edit`
    /// with the stack as it was, and written to every subject through
    /// [`Self::write_effects`] when `edit` answers that it changed something.
    pub(super) fn edit_effect_at(
        &mut self,
        subjects: &[NodeId],
        index: usize,
        edit: impl FnOnce(&mut Self, &[Keyed<Effect>], &mut Keyed<Effect>) -> bool,
    ) {
        let Some(&id) = subjects.first() else {
            return;
        };
        let Some(mut effects) = self.session.display_node(id).map(|n| n.effects().to_vec()) else {
            return;
        };
        let before = effects.clone();
        let Some(entry) = effects.get_mut(index) else {
            return;
        };
        if edit(self, &before, entry) {
            self.write_effects(subjects, effects);
        }
    }
    /// One of effect `index`'s numbers in the popover (`slot` an `EffectVars`
    /// place, `prefix` the field's word).
    ///
    /// A bound number on one layer is a chip; otherwise a scrub field over the
    /// anchor's resolved number, whose write clears the slot's binding on every subject.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn effect_number_field(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        index: usize,
        slot: usize,
        prefix: &'static str,
        size: egui::Vec2,
        value: f64,
        range: std::ops::RangeInclusive<f64>,
    ) -> Option<egui::Response> {
        let key = match subjects {
            [id] => self
                .session
                .doc
                .get(*id)
                .and_then(|n| n.effects().get(index))
                .map(|e| super::super::binding::FieldKey::EffectNumber {
                    id: *id,
                    item: e.id,
                    slot,
                }),
            _ => None,
        };
        if key.is_some_and(|k| self.bound_field_ui(ui, k, size.x, &None)) {
            return None;
        }
        // Seeded from what the layers draw: several layers bound alike store a
        // literal 0 and show no chip.
        let anchor = subjects.first().copied();
        let drawn = anchor
            .and_then(|a| {
                let d = self.session.display_node(a)?;
                let fx = self
                    .session
                    .doc
                    .resolved_effects(a, d.effects())
                    .into_owned();
                fx.get(index)?.numbers()[slot]
            })
            .unwrap_or(value);
        let mut v = drawn;
        // One layer's shadow numbers and blur radius key; a progressive blur's
        // ends are refused with its radius.
        let keyed = match subjects {
            [id] => self
                .session
                .doc
                .get(*id)
                .and_then(|n| n.effects().get(index))
                .and_then(|e| effect_property(&e.kind, e.id, slot))
                .map(|p| (*id, p)),
            _ => None,
        };
        let key_mark = keyed.and_then(|(id, p)| self.key_mark(id, p));
        let (resp, act) = ui::value_field_keyed(
            ui,
            size,
            Prefix::Text(prefix),
            None,
            key_mark,
            None,
            &mut v,
            Scrub::whole(0.5).range(range),
            |d| d.custom_formatter(ui::number(2)),
        );
        if let Some((id, p)) = keyed {
            self.motion_field_act(id, p, act);
        }
        // Unmoved from the committed number (not `drawn`, which on a release frame
        // is the preview) writes nothing, or every bound layer would detach. Moved,
        // a layer already drawing the number keeps its binding.
        let committed = anchor.and_then(|a| {
            let n = self.session.doc.get(a)?;
            let fx = self.session.doc.resolved_effects(a, n.effects());
            fx.get(index)?.numbers()[slot]
        });
        if let Some(a) = anchor
            && let Some(anchor_list) = self.session.display_node(a).map(|n| n.effects().to_vec())
            && anchor_list.get(index).is_some()
        {
            let tx = if Some(v) == committed {
                Transaction::default()
            } else {
                let mut edited = anchor_list.clone();
                edited[index].value.set_number(slot, v);
                edited[index].vars[slot] = None;
                let doc = &self.session.doc;
                let keep: Vec<(NodeId, mastik_core::VarId, f64)> = subjects
                    .iter()
                    .filter_map(|id| {
                        let own = doc.get(*id)?.effects().get(index)?;
                        let var = own.vars[slot]?;
                        let shown = doc
                            .resolved_effects(*id, std::slice::from_ref(own))
                            .first()
                            .and_then(|e| e.numbers()[slot]);
                        (shown == Some(v)).then_some((*id, var, own.numbers()[slot]?))
                    })
                    .collect();
                self.effects_tx(subjects, &anchor_list, &edited, |id, list| {
                    if let Some((_, var, literal)) = keep.iter().find(|k| k.0 == id)
                        && let Some(e) = list.get_mut(index)
                    {
                        e.value.set_number(slot, *literal);
                        e.vars[slot] = Some(*var);
                    }
                })
            };
            let glyph = effect_glyph(&anchor_list[index].kind);
            self.named_valve("Effects", glyph, &resp, tx);
        }
        if let Some(k) = key {
            self.field_doors(ui, k, &resp);
        }
        Some(resp)
    }
    /// One effect row: a thumbnail of the effect, its name, its short numbers while
    /// they fit, a `×`, and an eye.
    ///
    /// Returns what was pressed ([`EffectRowOut`]) and the field's response, the
    /// popover's anchor and [`super::super::dismissed_by_click`]'s head. No `self`; `item`
    /// is the instance's trailing slot.
    fn effect_row(
        ui: &mut egui::Ui,
        index: usize,
        effect: &Effect,
        open: bool,
        item: Option<mastik_core::reset::ItemState>,
        reorderable: bool,
    ) -> (EffectRowOut, egui::Response) {
        /// The `×`'s box, the paint rows' size so the cards' right edges line up.
        const CLOSE_W: f32 = ui::CLOSE_BUTTON_W;
        let mut out = EffectRowOut::default();
        let mut grip_right = f32::NEG_INFINITY;
        let head = ui
            .scope(|ui| {
                ui.multiply_opacity(if effect.visible { 1.0 } else { HIDDEN_OPACITY });
                ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    let size = egui::vec2(
                        ui.available_width() - ui::CONTROL_H - ui::CARD_COL_GAP,
                        ui::CONTROL_H,
                    );
                    let ground = egui::Rect::from_min_size(ui.cursor().min, size);
                    let hot = ui.rect_contains_pointer(ground);
                    let field = ui.scope(|ui| {
                        field_row_active(ui, size, open, |ui| {
                            // The row opens its popover, so it takes a button's hover:
                            // the fill, inside the hairline, under the row's contents.
                            if hot {
                                ui.painter().rect_filled(
                                    ground.shrink(1.0),
                                    egui::CornerRadius::same(ui::BUTTON_R - 1),
                                    color::hover(),
                                );
                            }
                            ui.spacing_mut().item_spacing.x = ui::LIST_ROW_GAP;
                            // The paint rows' grip; only the start is read, since a
                            // carried row's responses are empty.
                            let grip = ui::grip(ui, reorderable, size.y);
                            out.grabbed = grip.drag_started();
                            grip_right = grip.rect.right();
                            // The effect drawn, the way a fill row shows its colour.
                            let thumb = effect_tile::thumb(
                                ui.ctx(),
                                ui.scope_id().with(("effect-thumb", index)),
                                &effect.kind,
                            );
                            let (chip, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(effect_tile::THUMB),
                                egui::Sense::hover(),
                            );
                            let ground = match hot {
                                true => color::field().blend(color::hover()),
                                false => color::field(),
                            };
                            ui::paint_swatch(
                                ui.painter(),
                                chip,
                                ground,
                                Swatch::Picture {
                                    id: thumb.texture.id(),
                                    alpha: 1.0,
                                },
                            );
                            ui.label(
                                egui::RichText::new(effect.kind.label())
                                    .size(ui::CONTROL_PT)
                                    .color(theme::text::strong()),
                            );
                            // The short numbers after the name, left out where the
                            // row has no room for them before the `×`; the tooltip
                            // has them all. The cursor already stands a gap past
                            // the name.
                            let mut tail = CLOSE_W + ui::LIST_ROW_GAP;
                            if item.is_some() {
                                tail += super::super::component::ITEM_SLOT_W + ui::LIST_ROW_GAP;
                            }
                            let summary = egui::RichText::new(effect_summary(&effect.kind))
                                .size(ui::SMALL_PT)
                                .color(theme::text::faint());
                            let galley = egui::WidgetText::from(summary.clone()).into_galley(
                                ui,
                                Some(egui::TextWrapMode::Extend),
                                f32::INFINITY,
                                egui::TextStyle::Body,
                            );
                            if galley.size().x <= ui.available_width() - tail {
                                ui.label(summary);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if let Some(state) = item {
                                        out.reset =
                                            super::super::component::item_slot(ui, state, hot);
                                    }
                                    if icon_button(
                                        ui,
                                        icon::X,
                                        CLOSE_W,
                                        ui::CLOSE_GLYPH_PT,
                                        false,
                                        true,
                                    )
                                    .on_hover_text("Remove this effect")
                                    .clicked()
                                    {
                                        out.remove = true;
                                    }
                                },
                            );
                        });
                    });
                    // The whole row opens the popover, minus the `×`'s corner: this
                    // later claimant would otherwise win every press on the button.
                    // Nor the grip's, which is a drag of its own.
                    let mut hit = field.response.rect;
                    hit.min.x = hit.min.x.max(grip_right);
                    hit.max.x -= CLOSE_W + ui::FIELD_PAD_X;
                    if item.is_some() {
                        hit.max.x -= super::super::component::ITEM_SLOT_W + ui::LIST_ROW_GAP;
                    }
                    let resp = ui
                        .interact(
                            hit,
                            ui.scope_id().with(("effect-row", index)),
                            egui::Sense::click(),
                        )
                        .on_hover_text(format!(
                            "{}\n{}",
                            effect_hint(&effect.kind),
                            effect_tile::row_numbers(&effect.kind)
                        ));
                    if resp.clicked() {
                        out.open = true;
                    }
                    let (glyph, tip) = if effect.visible {
                        (icon::EYE, "Hide this effect")
                    } else {
                        (icon::EYE_SLASH, "Show this effect")
                    };
                    if ui::field_button(ui, glyph, ui::CONTROL_H, ui::FieldButton::Off)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        out.toggle = true;
                    }
                    resp
                })
                .inner
            })
            .inner;
        (out, head)
    }
    /// One effect's numbers, behind its row.
    ///
    /// An `Area` in the popover lane ([`MastikApp::popover_anchor`]), so opening it
    /// does not push the card down. A shadow's last row is its blend mode.
    fn effect_menu_popup(
        &mut self,
        ui: &mut egui::Ui,
        head: &egui::Response,
        subjects: &[NodeId],
        index: usize,
        effect: &Effect,
    ) {
        let Some(&id) = subjects.first() else {
            return;
        };
        const MENU_W: f32 = crate::app::POPOVER_W;
        /// The control height inside a popover.
        const CELL: f32 = ui::CONTROL_H;
        /// Between two fields on one line, as in the stroke popover.
        const COL: f32 = ui::CARD_COL_GAP;
        /// The largest a `Filters` factor goes: twice its neutral, so the
        /// centre-growing meter is the same scale on both sides.
        const MAX_FACTOR: f64 = 2.0;
        /// Half a turn either way, symmetric for [`MAX_FACTOR`]'s reason.
        const MAX_HUE: f64 = 180.0;
        let ctx = ui.ctx().clone();
        let mut close = false;
        let mut retype: Option<EffectKind> = None;
        // A shadow's or a noise's blend mode, picked from its combo.
        let mut shadow_blend: Option<BlendMode> = None;
        let mut noise_multi: Option<bool> = None;
        // A blur's Even / Progressive switch and a progressive one's ease.
        let mut progressive: Option<bool> = None;
        let mut ease: Option<mastik_core::RampEase> = None;
        // A Filters channel put back at rest by its reset.
        let mut filters_reset: Option<mastik_core::effect::Filters> = None;
        // The kind combo's list is its own `Area` above this one, so a pick there
        // misses `contains_pointer`; asked by layer order.
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let anchor = Self::popover_anchor(&ctx, head.rect, MENU_W);
        // The row's style lock, carried in: an `Area` does not inherit it.
        let locked = !ui.is_enabled();
        let menu = egui::Area::new(egui::Id::unique(("effect-menu", index)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            // A low row's popover would otherwise hang off the bottom.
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
                    let half = (inner - COL) * 0.5;

                    // --- which kind of effect ----------------------------------
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = COL;
                        ui.scope(|ui| {
                            ui::combo_height(ui);
                            egui::ComboBox::from_id_salt(("effect-kind", index))
                                .icon(ui::combo_chevron)
                                // `width` is what a combo paints, not what it reserves.
                                .width(inner - ui::CLOSE_BUTTON_W - COL)
                                .selected_text(ui::glyph_and_text(
                                    effect_glyph(&effect.kind),
                                    effect.kind.label(),
                                ))
                                .show_ui(ui, |ui| {
                                    ui::menu_rows(ui);
                                    for kind in EffectKind::all_defaults() {
                                        let on = effect.kind.same_kind(&kind);
                                        let row = ui.selectable_label(
                                            on,
                                            ui::glyph_and_text(
                                                effect_glyph(&kind),
                                                kind.label(),
                                            ),
                                        );
                                        // `!on`: re-picking the current kind would be
                                        // an empty undo step.
                                        if row.clicked() && !on {
                                            retype = Some(kind);
                                        }
                                    }
                                });
                        });
                        if ui::close_button(ui).clicked() {
                            close = true;
                        }
                    });

                    // --- the live picture and its sentence ---------------------
                    self.effect_tile(ui, subjects, index, inner);

                    // --- the numbers that kind has -----------------------------
                    let why = match effect.kind {
                        EffectKind::Sharpen { .. }
                        | EffectKind::Noise(_)
                        | EffectKind::Texture(_)
                        | EffectKind::Glass(_)
                        | EffectKind::Filters(_) => self.refusal(EFFECT_NOT_KEYABLE),
                        _ => None,
                    };
                    ui::refusing(ui, why, |ui| match &effect.kind {
                        EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                let cell = egui::vec2(half, CELL);
                                let offset = -MAX_OFFSET..=MAX_OFFSET;
                                // The layer's own space: the shadow rotates with it.
                                if let Some(r) = self.effect_number_field(
                                    ui, subjects, index, mastik_core::EFFECT_X, "X", cell,
                                    s.offset.x, offset.clone(),
                                ) {
                                    let _ = r.on_hover_text(
                                        "How far the shadow is thrown right, in the layer's own space",
                                    );
                                }
                                if let Some(r) = self.effect_number_field(
                                    ui, subjects, index, mastik_core::EFFECT_Y, "Y", cell,
                                    s.offset.y, offset.clone(),
                                ) {
                                    let _ = r.on_hover_text(
                                        "How far the shadow is thrown down, in the layer's own space",
                                    );
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                let cell = egui::vec2(half, CELL);
                                // The radius as typed, not the gaussian deviation
                                // (`effect::BLUR_DEVIATION` relates them).
                                if let Some(r) = self.effect_number_field(
                                    ui, subjects, index, mastik_core::EFFECT_BLUR, "Blur", cell,
                                    s.blur, 0.0..=MAX_BLUR,
                                ) {
                                    let _ = r.on_hover_text("How soft the shadow's edge is");
                                }
                                if let Some(r) = self.effect_number_field(
                                    ui, subjects, index, mastik_core::EFFECT_SPREAD, "Spread",
                                    cell, s.spread, -MAX_OFFSET..=MAX_OFFSET,
                                ) {
                                    let _ = r.on_hover_text(
                                        "Grow the shadow's silhouette before it is blurred — negative shrinks it",
                                    );
                                }
                            });
                            self.slot_color_row(
                                ui,
                                id,
                                PaintSlot::Effect(index, 0),
                                egui::vec2(inner, CELL),
                                s.color,
                                true,
                                "Edit this shadow's colour",
                            );
                            // --- how it mixes with what is beneath it ---------
                            if let Some(mode) = effect_blend_combo(
                                ui,
                                ("shadow-blend", index),
                                inner,
                                s.blend,
                                "Blend mode: how the shadow mixes with what is beneath it",
                            ) {
                                shadow_blend = Some(mode);
                            }
                        }
                        EffectKind::LayerBlur { radius, ramp }
                        | EffectKind::BackgroundBlur { radius, ramp } => {
                            let backdrop = matches!(effect.kind, EffectKind::BackgroundBlur { .. });
                            let on = usize::from(ramp.is_some());
                            if let Some(i) =
                                ui::segmented(ui, inner, ui::SEGMENT_CELL_H, 2, on, |p, i, r, sel| {
                                    ui::segment_label(p, r, ["Even", "Progressive"][i], sel);
                                })
                                && i != on
                            {
                                progressive = Some(i == 1);
                            }
                            match ramp {
                                None => {
                                    if let Some(r) = self.effect_number_field(
                                        ui,
                                        subjects,
                                        index,
                                        mastik_core::EFFECT_BLUR,
                                        "Radius",
                                        egui::vec2(inner, CELL),
                                        *radius,
                                        0.0..=MAX_BLUR,
                                    ) {
                                        let _ = r.on_hover_text(match backdrop {
                                            true => {
                                                "Blurs what lies behind the layer, inside its \
                                                 outline. A translucent fill lets it show"
                                            }
                                            false => {
                                                "Blurs the layer's own drawing, children included"
                                            }
                                        });
                                    }
                                }
                                Some(ramp) => {
                                    let ramp = *ramp;
                                    let cell = egui::vec2(half, CELL);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = COL;
                                        for (slot, prefix, value, tip) in [
                                            (
                                                mastik_core::EFFECT_BLUR,
                                                "Start",
                                                *radius,
                                                "The radius where the ramp starts",
                                            ),
                                            (
                                                mastik_core::EFFECT_SPREAD,
                                                "End",
                                                ramp.end,
                                                "The radius where the ramp ends",
                                            ),
                                        ] {
                                            if let Some(r) = self.effect_number_field(
                                                ui,
                                                subjects,
                                                index,
                                                slot,
                                                prefix,
                                                cell,
                                                value,
                                                0.0..=MAX_BLUR,
                                            ) {
                                                let _ = r.on_hover_text(tip);
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = COL;
                                        // The gradient's angle field: turns the ramp
                                        // about the layer's centre.
                                        let mut deg = ramp.angle();
                                        let resp = ui::value_field(
                                            ui,
                                            cell,
                                            Prefix::Icon(icon::ROTATION),
                                            &mut deg,
                                            Scrub::whole(0.5).range(0.0..=360.0),
                                            |d| d.suffix("°").max_decimals(0),
                                        )
                                        .on_hover_text(
                                            "Which way the ramp runs across the layer: 90° is \
                                             top to bottom",
                                        );
                                        self.effect_valve(&resp, subjects, index, move |k| {
                                            if let Some((_, Some(r))) = k.blur_mut() {
                                                *r = r.turned(deg % 360.0);
                                            }
                                        });
                                        ui.scope(|ui| {
                                            ui::combo_height(ui);
                                            egui::ComboBox::from_id_salt(("blur-ease", index))
                                                .icon(ui::combo_chevron)
                                                .width(half)
                                                .selected_text(ramp.ease.label())
                                                .show_ui(ui, |ui| {
                                                    ui::menu_rows(ui);
                                                    for e in mastik_core::RampEase::ALL {
                                                        let row = ui.selectable_label(
                                                            e == ramp.ease,
                                                            e.label(),
                                                        );
                                                        if row.clicked() && e != ramp.ease {
                                                            ease = Some(e);
                                                        }
                                                    }
                                                })
                                                .response
                                                .on_hover_text(
                                                    "How the radius moves between the ends",
                                                );
                                        });
                                    });
                                    ui::note_line(
                                        ui,
                                        icon::INFO,
                                        theme::text::dim(),
                                        "Drag the ends above or on the canvas to move the ramp.",
                                        None,
                                    );
                                }
                            }
                        }
                        EffectKind::Sharpen { amount, radius } => {
                            // One row of plain fields, as a shadow's Blur and Spread.
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                let cell = egui::vec2(half, CELL);
                                let top = mastik_core::effect::MAX_SHARPEN;
                                let mut shown = amount * 100.0;
                                let resp = ui::value_field(
                                    ui,
                                    cell,
                                    Prefix::Label("Amount"),
                                    &mut shown,
                                    Scrub::whole(0.25).range(0.0..=top * 100.0),
                                    |d| d.suffix("%").max_decimals(0),
                                )
                                .on_hover_text(
                                    "How hard edges are pushed apart: 0% leaves the layer \
                                     alone, 200% is the most",
                                );
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Sharpen { amount, .. } = k {
                                        *amount = (shown / 100.0).clamp(0.0, top);
                                    }
                                });
                                if let Some(r) = self.effect_number_field(
                                    ui,
                                    subjects,
                                    index,
                                    mastik_core::EFFECT_BLUR,
                                    "Radius",
                                    cell,
                                    *radius,
                                    0.0..=MAX_BLUR,
                                ) {
                                    let _ = r.on_hover_text(
                                        "How wide an edge the mask reads, in a blur's units",
                                    );
                                }
                            });
                        }
                        EffectKind::Noise(n) => {
                            let n = *n;
                            let cell = egui::vec2(half, CELL);
                            let range = mastik_core::noise::NOISE_SIZE_RANGE;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                for (axis, prefix, hint) in [
                                    (0, "W", "How wide one grain is, in the layer's units"),
                                    (1, "H", "How tall one grain is, in the layer's units"),
                                ] {
                                    let range = range.clone();
                                    let mut size = n.size[axis];
                                    let resp = ui::value_field(
                                        ui,
                                        cell,
                                        Prefix::Text(prefix),
                                        &mut size,
                                        Scrub::fine(0.05, 1).range(range.clone()),
                                        |d| d.max_decimals(1),
                                    )
                                    .on_hover_text(hint);
                                    self.effect_valve(&resp, subjects, index, move |k| {
                                        if let EffectKind::Noise(n) = k {
                                            n.size[axis] =
                                                size.clamp(*range.start(), *range.end());
                                        }
                                    });
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                // A plain field, as a sharpen's amount: meters are
                                // the photo adjustments'.
                                let mut shown = n.density * 100.0;
                                let resp = ui::value_field(
                                    ui,
                                    cell,
                                    Prefix::Label("Density"),
                                    &mut shown,
                                    Scrub::whole(0.25).range(0.0..=100.0),
                                    |d| d.suffix("%").max_decimals(0),
                                )
                                .on_hover_text("How much of the layer the noise covers");
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Noise(n) = k {
                                        n.density = (shown / 100.0).clamp(0.0, 1.0);
                                    }
                                });
                                let mut seed = f64::from(n.seed);
                                let resp = ui::value_field(
                                    ui,
                                    cell,
                                    Prefix::Label("Seed"),
                                    &mut seed,
                                    Scrub::whole(0.25)
                                        .range(f64::from(i32::MIN)..=f64::from(i32::MAX)),
                                    |d| d.max_decimals(0),
                                )
                                .on_hover_text("Which noise: another number scatters it anew");
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Noise(n) = k {
                                        n.seed = seed.round() as i32;
                                    }
                                });
                            });
                            if n.multi {
                                let mut shown = n.opacity * 100.0;
                                let resp = ui::value_field(
                                    ui,
                                    egui::vec2(inner, CELL),
                                    Prefix::Label("Opacity"),
                                    &mut shown,
                                    Scrub::whole(0.25).range(0.0..=100.0),
                                    |d| d.suffix("%").max_decimals(0),
                                )
                                .on_hover_text("How strongly the colours show");
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Noise(n) = k {
                                        n.opacity = (shown / 100.0).clamp(0.0, 1.0);
                                    }
                                });
                            } else {
                                for (end, colour, tip) in [
                                    (0, n.colors[0], "Edit the noise's first colour"),
                                    (1, n.colors[1], "Edit the noise's second colour"),
                                ] {
                                    self.slot_color_row(
                                        ui,
                                        id,
                                        PaintSlot::Effect(index, end),
                                        egui::vec2(inner, CELL),
                                        colour,
                                        true,
                                        tip,
                                    );
                                }
                            }
                            if let Some(mode) = effect_blend_combo(
                                ui,
                                ("noise-blend", index),
                                inner,
                                n.blend,
                                "Blend mode: how the noise mixes with the layer",
                            ) {
                                shadow_blend = Some(mode);
                            }
                            let toggled = ui::switch_row_h(ui, "Multicolour", n.multi, CELL)
                                .on_hover_text("Noise in colours of its own rather than two");
                            if toggled.clicked() {
                                noise_multi = Some(!n.multi);
                            }
                        }
                        EffectKind::Texture(t) => {
                            let t = *t;
                            let cell = egui::vec2(half, CELL);
                            // Noise's own grain row, so the two read as a pair.
                            let range = mastik_core::noise::NOISE_SIZE_RANGE;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                for (axis, prefix, hint) in [
                                    (0, "W", "How wide one grain is, in the layer's units"),
                                    (1, "H", "How tall one grain is, in the layer's units"),
                                ] {
                                    let range = range.clone();
                                    let mut size = t.size[axis];
                                    let resp = ui::value_field(
                                        ui,
                                        cell,
                                        Prefix::Text(prefix),
                                        &mut size,
                                        Scrub::fine(0.05, 1).range(range.clone()),
                                        |d| d.max_decimals(1),
                                    )
                                    .on_hover_text(hint);
                                    self.effect_valve(&resp, subjects, index, move |k| {
                                        if let EffectKind::Texture(t) = k {
                                            t.size[axis] =
                                                size.clamp(*range.start(), *range.end());
                                        }
                                    });
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                let range = mastik_core::noise::TEXTURE_AMOUNT_RANGE;
                                let mut amount = t.amount;
                                let resp = ui::value_field(
                                    ui,
                                    cell,
                                    Prefix::Label("Amount"),
                                    &mut amount,
                                    Scrub::fine(0.1, 1).range(range.clone()),
                                    |d| d.max_decimals(1),
                                )
                                .on_hover_text("How far the edge moves, in the layer's units");
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Texture(t) = k {
                                        t.amount = amount.clamp(*range.start(), *range.end());
                                    }
                                });
                                let mut seed = f64::from(t.seed);
                                let resp = ui::value_field(
                                    ui,
                                    cell,
                                    Prefix::Label("Seed"),
                                    &mut seed,
                                    Scrub::whole(0.25)
                                        .range(f64::from(i32::MIN)..=f64::from(i32::MAX)),
                                    |d| d.max_decimals(0),
                                )
                                .on_hover_text("Which grain: another number scatters it anew");
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Texture(t) = k {
                                        t.seed = seed.round() as i32;
                                    }
                                });
                            });
                            let range = mastik_core::noise::TEXTURE_DETAIL_RANGE;
                            let (lo, hi) = (f64::from(*range.start()), f64::from(*range.end()));
                            let mut detail = f64::from(t.detail);
                            let resp = ui::value_field(
                                ui,
                                egui::vec2(inner, CELL),
                                Prefix::Label("Detail"),
                                &mut detail,
                                Scrub::whole(0.1).range(lo..=hi),
                                |d| d.max_decimals(0),
                            )
                            .on_hover_text("Layers of finer grain, from 1 to 5");
                            self.effect_valve(&resp, subjects, index, move |k| {
                                if let EffectKind::Texture(t) = k {
                                    t.detail = detail.round().clamp(lo, hi) as u8;
                                }
                            });
                        }
                        EffectKind::Glass(g) => {
                            let g = g.clone();
                            let cell = egui::vec2(half, CELL);
                            // A fraction as a plain percent field, as a sharpen's
                            // amount: meters are the photo adjustments'.
                            let percent = |ui: &mut egui::Ui,
                                           size: egui::Vec2,
                                           word: &'static str,
                                           value: f64,
                                           hint: &'static str| {
                                let mut shown = value * 100.0;
                                let resp = ui::value_field(
                                    ui,
                                    size,
                                    Prefix::Text(word),
                                    &mut shown,
                                    Scrub::whole(0.25).range(0.0..=100.0),
                                    |d| d.suffix("%").max_decimals(0),
                                )
                                .on_hover_text(hint);
                                (resp, (shown / 100.0).clamp(0.0, 1.0))
                            };
                            // A length in the layer's units, as a shadow's offset.
                            let length = |ui: &mut egui::Ui,
                                          word: &'static str,
                                          value: f64,
                                          hint: &'static str| {
                                let mut shown = value;
                                let resp = ui::value_field(
                                    ui,
                                    cell,
                                    Prefix::Text(word),
                                    &mut shown,
                                    Scrub::whole(0.5).range(0.0..=MAX_BLUR),
                                    |d| d.custom_formatter(ui::number(2)),
                                )
                                .on_hover_text(hint);
                                (resp, shown.clamp(0.0, MAX_BLUR))
                            };
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = COL;
                                if let Some(r) = self.effect_number_field(
                                    ui,
                                    subjects,
                                    index,
                                    mastik_core::EFFECT_BLUR,
                                    "Blur",
                                    cell,
                                    g.blur,
                                    0.0..=MAX_BLUR,
                                ) {
                                    let _ = r.on_hover_text(
                                        "How far what lies behind the layer is blurred",
                                    );
                                }
                                let (resp, v) = percent(
                                    ui,
                                    cell,
                                    "Frost",
                                    g.frost,
                                    "A white veil over the blur, so a clear fill still reads \
                                     as glass",
                                );
                                self.effect_valve(&resp, subjects, index, move |k| {
                                    if let EffectKind::Glass(g) = k {
                                        g.frost = v;
                                    }
                                });
                            });
                            // Eyebrows rather than folds: every control shows at once.
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                                ui::block_eyebrow(ui, "Edge");
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = COL;
                                        let (resp, v) = percent(
                                            ui,
                                            cell,
                                            "Bend",
                                            g.bend,
                                            "How far what lies behind bends at the outline",
                                        );
                                        self.effect_valve(&resp, subjects, index, move |k| {
                                            if let EffectKind::Glass(g) = k {
                                                g.bend = v;
                                            }
                                        });
                                        let (resp, v) = length(
                                            ui,
                                            "Depth",
                                            g.depth,
                                            "How far in from the outline the bend reaches, in \
                                             the layer's units",
                                        );
                                        self.effect_valve(&resp, subjects, index, move |k| {
                                            if let EffectKind::Glass(g) = k {
                                                g.depth = v;
                                            }
                                        });
                                    });
                                    let (resp, v) = percent(
                                        ui,
                                        egui::vec2(inner, CELL),
                                        "Dispersion",
                                        g.dispersion,
                                        "Splits the bent edge into a warm and a cool fringe",
                                    );
                                    self.effect_valve(&resp, subjects, index, move |k| {
                                        if let EffectKind::Glass(g) = k {
                                            g.dispersion = v;
                                        }
                                    });
                                });
                            });
                            ui.scope(|ui| {
                                ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                                ui::block_eyebrow(ui, "Rim");
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = COL;
                                        // The gradient's angle field, glyph and range.
                                        let mut deg = g.rim.angle.rem_euclid(360.0);
                                        let resp = ui::value_field(
                                            ui,
                                            cell,
                                            Prefix::Icon(icon::ROTATION),
                                            &mut deg,
                                            Scrub::whole(0.5).range(0.0..=360.0),
                                            |d| d.suffix("°").max_decimals(0),
                                        )
                                        .on_hover_text(
                                            "Where the light comes from: 90° is above, 180° \
                                             the left",
                                        );
                                        self.effect_valve(&resp, subjects, index, move |k| {
                                            if let EffectKind::Glass(g) = k {
                                                g.rim.angle = deg % 360.0;
                                            }
                                        });
                                        let (resp, v) = length(
                                            ui,
                                            "Width",
                                            g.rim.width,
                                            "How far in from the outline the rim reaches",
                                        );
                                        self.effect_valve(&resp, subjects, index, move |k| {
                                            if let EffectKind::Glass(g) = k {
                                                g.rim.width = v;
                                            }
                                        });
                                    });
                                    self.slot_color_row(
                                        ui,
                                        id,
                                        PaintSlot::Effect(index, 0),
                                        egui::vec2(inner, CELL),
                                        g.rim.color,
                                        true,
                                        "Edit the rim's colour",
                                    );
                                });
                            });
                        }
                        EffectKind::Filters(f) => {
                            let f = *f;
                            for channel in mastik_core::FilterChannel::ALL {
                                let value = channel.of(&f);
                                let at_rest = value == channel.neutral();
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = COL;
                                    // Percent for a factor, degrees for the hue; the meter
                                    // is a signed fraction of the channel's reach.
                                    let (mut shown, scrub, suffix, meter) = if channel.degrees() {
                                        (
                                            value,
                                            Scrub::whole(0.25).range(-MAX_HUE..=MAX_HUE),
                                            "°",
                                            (value / MAX_HUE) as f32,
                                        )
                                    } else {
                                        (
                                            value * 100.0,
                                            Scrub::whole(0.25)
                                                .range(0.0..=MAX_FACTOR * 100.0),
                                            "%",
                                            (value - 1.0) as f32,
                                        )
                                    };
                                    let resp = ui::value_field_metered(
                                        ui,
                                        egui::vec2(inner - CELL - COL, CELL),
                                        Prefix::Text(channel.label()),
                                        ui::Meter::Signed(meter),
                                        &mut shown,
                                        scrub,
                                        |d| d.suffix(suffix).max_decimals(0),
                                    )
                                    .on_hover_text(channel.hint());
                                    let write = if channel.degrees() {
                                        shown
                                    } else {
                                        shown / 100.0
                                    };
                                    self.effect_valve(&resp, subjects, index, move |k| {
                                        if let EffectKind::Filters(fs) = k {
                                            channel.set(fs, write);
                                        }
                                    });
                                    // A reset per channel; re-asked after the click
                                    // because a dim `icon_button` still senses one.
                                    if icon_button(
                                        ui,
                                        icon::ARROW_COUNTER_CLOCKWISE,
                                        CELL,
                                        ui::RESET_GLYPH_PT,
                                        false,
                                        !at_rest,
                                    )
                                    .on_hover_text(match at_rest {
                                        true => format!("{} is already at rest", channel.label()),
                                        false => {
                                            format!("Reset {}", channel.label().to_lowercase())
                                        }
                                    })
                                    .clicked()
                                        && !at_rest
                                    {
                                        let mut next = f;
                                        channel.set(&mut next, channel.neutral());
                                        filters_reset = Some(next);
                                    }
                                });
                            }
                        }
                    });
                });
            })
            .response;
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        // `on_picker`: the shadow swatch's detached picker is a separate layer at
        // `Order::Middle`, so neither the overlay nor the menu term covers it. A
        // progressive blur's ramp or a shadow's offset on the canvas counts too, as
        // the picker's own gradient handles keep it open.
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let on_handle = (self.edited_ramp().is_some() || self.edited_shadow().is_some())
            && ctx
                .pointer_interact_pos()
                .is_some_and(|p| self.gradient_claims(p, rect, ppp));
        let on_picker = on_handle
            || ctx
                .pointer_interact_pos()
                .and_then(|p| ctx.layer_id_at(p))
                .is_some_and(|l| l.id == super::super::picker::layer_id());
        // Recorded every frame, never from inside the short-circuiting `&&`.
        let press_away =
            super::super::press_began_away(&ctx, menu.layer_id.id, menu.rect, head.rect);
        if close
            || super::super::dismissed_by_click(super::super::ClickAway {
                // Primary only: a right-click cancelling a scrub is not a click away.
                clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
                over_overlay,
                on_menu: menu.contains_pointer(),
                on_head: head.contains_pointer(),
                on_picker,
                in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
                press_away,
            })
        {
            self.popovers.effect_menu = None;
        } else if ui::popover_escaped(&ctx) {
            // Closed after the body: its fields read the same press as given up.
            self.popovers.effect_menu = None;
        } else {
            ui::keep_popover_escape(&ctx);
        }
        // After the `Area`, whose closure holds `&mut self`.
        if let Some(next) = filters_reset {
            self.edit_effect_at(subjects, index, |_, _, entry| {
                entry.kind = EffectKind::Filters(next);
                true
            });
        }
        if let Some(mode) = shadow_blend {
            self.edit_effect_at(subjects, index, |app, _, entry| {
                let named = match &mut entry.kind {
                    EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => {
                        s.blend = mode;
                        "Shadow blend"
                    }
                    EffectKind::Noise(n) => {
                        n.blend = mode;
                        "Noise blend"
                    }
                    _ => return false,
                };
                app.session
                    .name_step(format!("{named} · {}", mode.label()), icon::INTERSECT_THREE);
                true
            });
        }
        if let Some(on) = noise_multi {
            self.edit_effect_at(subjects, index, |app, _, entry| {
                let EffectKind::Noise(n) = &mut entry.kind else {
                    return false;
                };
                n.multi = on;
                let step = if on {
                    "Multicolour noise"
                } else {
                    "Two-colour noise"
                };
                app.session.name_step(step, icon::GRAIN);
                true
            });
        }
        if progressive.is_some() || ease.is_some() {
            self.edit_effect_at(subjects, index, |app, before, entry| {
                // What the row draws, its bound numbers read, so turning even keeps
                // the end that draws larger.
                let drawn = app
                    .session
                    .doc
                    .resolved_effects(id, before)
                    .get(index)
                    .map(|e| e.value.clone());
                if let Some(on) = progressive {
                    let drawn = drawn.unwrap_or_else(|| entry.value.clone());
                    entry.value = entry.value.with_progressive(on, &drawn);
                }
                if let Some(e) = ease
                    && let Some((_, Some(r))) = entry.kind.blur_mut()
                {
                    r.ease = e;
                }
                true
            });
        }
        if let Some(kind) = retype {
            let mut effects = match self.session.display_node(id) {
                Some(n) => n.effects().to_vec(),
                None => return,
            };
            let before = effects.clone();
            if let Some(entry) = effects.get_mut(index) {
                retype_effect(&mut entry.value, &kind);
                let glyph = effect_glyph(&entry.kind);
                let mut tx = self.effects_tx(subjects, &before, &effects, |_, _| {});
                let fills = self.see_through_ops(subjects, &kind);
                let thinned = !fills.is_empty();
                tx.0.extend(fills);
                self.session.name_step("Effects", glyph);
                if self.commit_edit(tx) && thinned {
                    self.session.info(format!(
                        "Fill set to {:.0}% so what is behind shows through",
                        paint::SEE_THROUGH_ALPHA * 100.0
                    ));
                }
            }
        }
    }

    /// The fills to write when an effect row is retyped to `kind`: on each
    /// subject whose stack held no background blur or glass yet,
    /// [`paint::see_through_fills`]. Empty for any other kind.
    fn see_through_ops(&mut self, subjects: &[NodeId], kind: &EffectKind) -> Vec<Operation> {
        let backdrop =
            |k: &EffectKind| matches!(k, EffectKind::BackgroundBlur { .. } | EffectKind::Glass(_));
        if !backdrop(kind) {
            return Vec::new();
        }
        let session = &mut self.session;
        subjects
            .iter()
            .filter_map(|id| {
                let node = session.doc.get(*id)?;
                // The stack before the retype, the retyped row included: a
                // background blur retyped to a glass is not a first backdrop.
                if node.effects().iter().any(|e| backdrop(&e.kind)) {
                    return None;
                }
                let fills = paint::see_through_fills(node, || session.ids.mint_item())?;
                Some(Operation::SetFills { id: *id, fills })
            })
            .collect()
    }
}

/// `effect` retyped to `kind` with the bindings that still mean something: a
/// slot keeps its variable only where `EffectKind::retyped` carried that slot's
/// number across, so a sharpen never draws at a bound blur's radius. The spread
/// slot is a shadow's spread but a progressive blur's end, so its binding also
/// stays only within one family.
fn retype_effect(effect: &mut mastik_core::effect::Effect, kind: &EffectKind) {
    let shadow =
        |k: &EffectKind| matches!(k, EffectKind::DropShadow(_) | EffectKind::InnerShadow(_));
    let spread_kept = shadow(&effect.kind) == shadow(kind);
    let was = effect.numbers();
    effect.kind = effect.kind.retyped(kind);
    for (slot, number) in effect.numbers().iter().enumerate() {
        if number.is_none()
            || *number != was[slot]
            || (slot == mastik_core::effect::EFFECT_SPREAD && !spread_kept)
        {
            effect.vars[slot] = None;
        }
    }
}

#[cfg(test)]
mod effect_retype_tests {
    use super::retype_effect;
    use mastik_core::effect::{EFFECT_BLUR, Effect, EffectKind, Shadow};

    /// A bound blur's variable follows a retype that carries the blur across,
    /// and is dropped by one to Sharpen, which takes its own radius.
    /// flip: `retype_effect` keeping a slot whose number changed → fails at
    /// "a sharpen's own radius".
    #[test]
    fn a_retype_keeps_only_the_bindings_it_carries() {
        let var = mastik_core::IdSource::new(0xEF).mint_var();
        let mut shadow = Effect::new(EffectKind::DropShadow(Shadow {
            blur: 0.0,
            ..Shadow::default()
        }));
        shadow.vars[EFFECT_BLUR] = Some(var);

        let mut blur = shadow.clone();
        retype_effect(&mut blur, &EffectKind::layer_blur(4.0));
        assert_eq!(
            blur.vars[EFFECT_BLUR],
            Some(var),
            "a blur keeps the blur's variable"
        );

        let mut sharpen = shadow.clone();
        let to = EffectKind::all_defaults()[3].clone();
        assert!(matches!(to, EffectKind::Sharpen { .. }), "fixture");
        retype_effect(&mut sharpen, &to);
        assert_eq!(sharpen.vars[EFFECT_BLUR], None, "a sharpen's own radius");
        assert!(matches!(sharpen.kind, EffectKind::Sharpen { radius, .. } if radius > 0.0));
    }
}

#[cfg(test)]
mod effects_step_glyph_tests {
    use super::*;
    use mastik_core::{Effect, ItemId, Keyed, Shadow};

    fn drop(i: usize) -> Keyed<Effect> {
        Keyed::new(
            ItemId::positional(i),
            Effect::new(EffectKind::DropShadow(Shadow::default())),
        )
    }
    fn inner(i: usize) -> Keyed<Effect> {
        Keyed::new(
            ItemId::positional(i),
            Effect::new(EffectKind::InnerShadow(Shadow::default())),
        )
    }
    fn blur(i: usize, radius: f64) -> Keyed<Effect> {
        Keyed::new(
            ItemId::positional(i),
            Effect::new(EffectKind::layer_blur(radius)),
        )
    }

    /// An added or changed effect names the step, ahead of one removed.
    #[test]
    fn the_added_or_changed_effect_names_the_step() {
        let added = effects_step_glyph(&[drop(0)], &[drop(0), blur(1, 4.0)]);
        assert_eq!(added, icon::LAYER_BLUR, "added");
        let changed = effects_step_glyph(&[drop(0), blur(1, 4.0)], &[drop(0), blur(1, 8.0)]);
        assert_eq!(changed, icon::LAYER_BLUR, "changed");
        let swapped = effects_step_glyph(&[inner(0)], &[blur(1, 4.0)]);
        assert_eq!(swapped, icon::LAYER_BLUR, "added beats removed");
    }
    /// A removed effect names the step, not the one left first in the stack.
    ///
    /// flip: the removed fallback dropped from `effects_step_glyph` → fails at
    /// "removed".
    #[test]
    fn a_removed_effect_names_the_step() {
        let removed = effects_step_glyph(&[drop(0), blur(1, 4.0)], &[drop(0)]);
        assert_eq!(removed, icon::LAYER_BLUR, "removed");
    }
    /// A reorder is named by the first effect that changed place, not the first in
    /// the stack.
    ///
    /// flip: the reorder fallback dropped from `effects_step_glyph` → fails at
    /// "moved".
    #[test]
    fn a_moved_effect_names_the_step() {
        let moved = effects_step_glyph(
            &[drop(0), inner(1), blur(2, 4.0)],
            &[drop(0), blur(2, 4.0), inner(1)],
        );
        assert_eq!(moved, icon::LAYER_BLUR, "moved");
    }
    /// With nothing to tell apart, the step wears the stack's first effect, or a
    /// drop shadow when the stack is empty.
    #[test]
    fn an_unchanged_stack_falls_back_to_its_first_effect() {
        let same = effects_step_glyph(&[inner(0), blur(1, 4.0)], &[inner(0), blur(1, 4.0)]);
        assert_eq!(same, icon::DROP_HALF, "unchanged");
        assert_eq!(
            effects_step_glyph(&[], &[]),
            icon::DROP_HALF_BOTTOM,
            "empty"
        );
    }
}

/// The Effects card, driven headlessly with real pointer events: what is pinned is where a
/// press lands, which the row's returned value does not show.
#[cfg(test)]
mod effects_panel_tests {
    use super::*;
    use crate::app::MastikApp;

    /// A tall, wide screen: the popover hangs left of the inspector column, and a narrow one
    /// would clamp it onto the card.
    const SCREEN: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(1200.0, 900.0),
    };
    /// The width the card is laid out into — the real inspector column's.
    const COLUMN: f32 = 280.0;

    struct Card {
        ctx: egui::Context,
        app: MastikApp,
        /// The layer the card is drawn for.
        id: NodeId,
        /// Its neighbour, which carries no effects.
        plain: NodeId,
        /// Which of the two the card is drawn for; kept apart from the selection so the harness
        /// never draws one layer while another is selected.
        subject: NodeId,
        time: f64,
    }

    impl Card {
        fn new(kinds: Vec<EffectKind>) -> Self {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let mut app = MastikApp::headless(&ctx);
            let mut ids = mastik_core::IdSource::new(1);
            let root = ids.mint();
            let mut doc = mastik_core::Document::new(root);
            let mut rect = |doc: &mut mastik_core::Document, index: usize| {
                let id = ids.mint();
                doc.apply(&Transaction(vec![Operation::CreateNode {
                    id,
                    parent: root,
                    index,
                    kind: NodeKind::Rect {
                        size: mastik_core::kurbo::Size::new(100.0, 100.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                }]))
                .expect("a rect");
                id
            };
            let id = rect(&mut doc, 0);
            let plain = rect(&mut doc, 1);
            app.session.adopt_document(doc, None);
            if !kinds.is_empty() {
                app.session
                    .try_commit(Transaction(vec![Operation::SetEffects {
                        id,
                        effects: mastik_core::item::keyed_by_position(
                            kinds.into_iter().map(Effect::new),
                        ),
                    }]))
                    .expect("effects to draw");
            }
            app.session.selection.set_one(id);
            let mut card = Self {
                ctx,
                app,
                id,
                plain,
                subject: id,
                time: 0.0,
            };
            // Settled first: ids and sizes arrive on the first pass and interaction state is last frame's.
            card.settle();
            card
        }

        /// Select a layer and draw the card for it.
        fn select(&mut self, id: NodeId) {
            self.app.session.selection.set_one(id);
            self.subject = id;
            self.settle();
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.time += 0.1;
            let (app, id) = (&mut self.app, self.subject);
            self.ctx.run_ui(
                egui::RawInput {
                    time: Some(self.time),
                    screen_rect: Some(SCREEN),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_max_width(COLUMN);
                    app.inspector_effects(ui, &[id]);
                },
            )
        }

        fn settle(&mut self) -> egui::FullOutput {
            let mut out = self.frame(Vec::new());
            for _ in 0..2 {
                out = self.frame(Vec::new());
            }
            out
        }

        /// Press and release at `at`, then let the frames after it settle.
        fn click(&mut self, at: egui::Pos2) {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
            self.frame(vec![button(at, false)]);
            self.settle();
        }

        /// The recessed grounds of the effect rows, top-first (the only 28-point rects that wide).
        fn row_fields(&mut self) -> Vec<egui::Rect> {
            let out = self.settle();
            let mut rects: Vec<egui::Rect> = out
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Rect(r) => Some(r.rect),
                    _ => None,
                })
                .filter(|r| (r.height() - 28.0).abs() < 0.5 && r.width() > 100.0)
                .collect();
            rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
            rects.dedup_by(|a, b| a.top() == b.top());
            rects
        }

        /// The stack as the document holds it, not as the panel previews it.
        fn committed(&self) -> Vec<Effect> {
            mastik_core::item::values(
                self.app
                    .session
                    .doc
                    .get(self.id)
                    .expect("the layer")
                    .effects(),
            )
        }
    }

    /// Every text run the card paints, as `(text, x0, x1)`.
    ///
    /// `TextShape::pos` is not the galley's left edge: a right-aligned galley's `rect` runs from
    /// `−width` to `0`, so the ink is `pos + galley.rect`.
    fn text_runs(out: &egui::FullOutput) -> Vec<(String, f32, f32)> {
        ink(out)
            .into_iter()
            .map(|(t, r)| (t, r.min.x, r.max.x))
            .collect()
    }

    /// Every text run and the box its ink occupies (`text_runs` with the y kept).
    fn ink(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect()
    }

    /// Where the one run reading exactly `text` is, or a panic naming what the frame did paint.
    fn word(out: &egui::FullOutput, text: &str) -> egui::Rect {
        let runs = ink(out);
        match runs.iter().find(|(t, _)| t == text) {
            Some((_, r)) => *r,
            None => panic!(
                "no run reads {text:?}; the frame painted {:?}",
                runs.iter().map(|(t, _)| t).collect::<Vec<_>>()
            ),
        }
    }

    /// The centre of a row's `×`: `ui::FIELD_PAD_X` in from the field's right edge and 18 wide.
    fn close_button(field: egui::Rect) -> egui::Pos2 {
        egui::pos2(field.right() - 18.0, field.center().y)
    }

    /// A filter row's meter grows from the middle of the field at one scale on both sides
    /// (the two lengths are in the ratio of the two offsets), and rests as a one-point tick.
    #[test]
    fn a_filter_rows_meter_grows_from_the_middle_at_one_scale() {
        // The bar is the widest translucent rect the height of a field's content; the height
        // separates it from the neutral tick, which is translucent too.
        let content = ui::CONTROL_H - ui::FIELD_BORDER_H;
        let bar = |brightness: f64| -> egui::Rect {
            let mut card = Card::new(vec![EffectKind::Filters(mastik_core::Filters {
                brightness,
                ..Default::default()
            })]);
            card.app.popovers.effect_menu = Some((card.id, 0));
            card.settle()
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Rect(r) => Some((r.rect, r.fill)),
                    _ => None,
                })
                .filter(|(rect, fill)| {
                    fill.a() > 0
                        && fill.a() < 255
                        && (content - 4.0..=content).contains(&rect.height())
                })
                .map(|(rect, _)| rect)
                .max_by(|a, b| a.width().total_cmp(&b.width()))
                .expect("the brightness row draws a meter")
        };
        let rest = bar(1.0);
        assert!(
            rest.width() <= 1.5,
            "at rest the meter is a tick at the neutral, not a bar: {rest:?}"
        );
        let middle = rest.center().x;

        let dark = bar(0.4);
        let bright = bar(1.7);
        assert!(
            (dark.max.x - middle).abs() < 1.0 && dark.min.x < middle - 1.0,
            "below neutral it fills left from the middle: {dark:?} against {middle}"
        );
        assert!(
            (bright.min.x - middle).abs() < 1.0 && bright.max.x > middle + 1.0,
            "above neutral it fills right from the middle: {bright:?} against {middle}"
        );

        let ratio = f64::from(dark.width()) / f64::from(bright.width());
        assert!(
            (ratio - 6.0 / 7.0).abs() < 0.05,
            "the two sides are one scale: {:.1} against {:.1} is a ratio of {ratio:.3},              where 0.857 is the two offsets'",
            dark.width(),
            bright.width()
        );
    }

    /// A shadow's chip opens the detached picker on its own slot and the picker writes back to it:
    /// `PaintSlot::Effect(i, end)` must reach both `slot_brush` and `slot_transaction`.
    #[test]
    fn a_shadows_chip_opens_the_picker_on_its_own_slot_and_the_picker_writes_there() {
        let mut card = Card::new(vec![EffectKind::DropShadow(Default::default())]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        let out = card.settle();
        let chip = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Rect(r) => Some(r.rect),
                _ => None,
            })
            .find(|r| (r.width() - 14.0).abs() < 0.5 && (r.height() - 14.0).abs() < 0.5)
            .expect("the colour row draws a chip");
        card.click(chip.center());
        let picker = card
            .app
            .doc_now
            .picker
            .as_ref()
            .expect("the chip opens the picker");
        assert_eq!(picker.node, card.id);
        assert_eq!(picker.slot, PaintSlot::Effect(0, 0));

        let now = card.app.slot_brush(card.id, PaintSlot::Effect(0, 0));
        assert_eq!(
            now,
            Some(Brush::Solid(mastik_core::Shadow::default().color)),
            "the picker is pointed at the shadow's own colour"
        );
        let red = mastik_core::peniko::Color::from_rgba8(255, 0, 0, 128);
        card.app
            .write_slot(card.id, PaintSlot::Effect(0, 0), Brush::Solid(red));
        let EffectKind::DropShadow(s) = &card.committed()[0].kind else {
            panic!("the kind changed");
        };
        assert_eq!(s.color, red, "and the write landed on it, alpha and all");
        assert_eq!(
            s.blur,
            mastik_core::Shadow::default().blur,
            "leaving every other number alone — the op writes the whole stack"
        );
    }

    /// A shadow's popover ends on its blend mode, Normal at first; a pick in the list writes the
    /// mode in one named step and leaves every number alone.
    /// flip: the popover dropping `shadow_blend` → fails at "the pick landed".
    #[test]
    fn a_shadows_blend_row_writes_its_mode() {
        let mut card = Card::new(vec![EffectKind::DropShadow(Default::default())]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        let out = card.settle();
        let at = |out: &egui::FullOutput, text: &str| {
            ink(out)
                .into_iter()
                .find(|(t, _)| t == text)
                .unwrap_or_else(|| panic!("no {text:?}"))
                .1
                .center()
        };
        // The face is one galley, the glyph before the mode.
        let face = ink(&out)
            .into_iter()
            .find(|(t, _)| t.starts_with(icon::INTERSECT_THREE) && t.ends_with("Normal"))
            .expect("the full-width blend combo, glyph first")
            .1;
        // The widest frame under the face is the combo's; the colour row above
        // spans the card's inner width.
        let frames = |at: egui::Pos2| -> Vec<egui::Rect> {
            out.shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Rect(r) if r.rect.contains(at) => Some(r.rect),
                    _ => None,
                })
                .collect()
        };
        let widest = |at| frames(at).iter().map(|r| r.width()).fold(0.0, f32::max);
        let colour = ink(&out)
            .into_iter()
            .find(|(t, _)| {
                t.starts_with('#') || t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit())
            })
            .map(|(_, r)| r.center())
            .expect("the colour row's hex");
        let combo = widest(face.center());
        assert!(
            (combo - widest(colour)).abs() < 2.0,
            "as wide as the colour row: {combo} against {}",
            widest(colour)
        );
        card.click(face.center());
        let out = card.settle();
        card.click(at(&out, "Multiply"));
        let EffectKind::DropShadow(s) = &card.committed()[0].kind else {
            panic!("the kind changed");
        };
        assert_eq!(s.blend, BlendMode::Multiply, "the pick landed");
        assert_eq!(s.blur, mastik_core::Shadow::default().blur);
        assert_eq!(
            card.app
                .session
                .history
                .current_note_mut()
                .map(|n| n.label.clone()),
            Some("Shadow blend · Multiply".into())
        );
    }

    /// Each kind's popover holds that kind's numbers and no others: a field a kind does not have
    /// is absent rather than dimmed. Field prefixes are checked, not the title.
    #[test]
    fn each_kinds_popover_holds_that_kinds_numbers() {
        let want: [(EffectKind, &[&str]); 9] = [
            (
                EffectKind::DropShadow(Default::default()),
                &["X", "Y", "Blur", "Spread"],
            ),
            (
                EffectKind::Texture(Default::default()),
                &["W", "H", "Amount", "Seed", "Detail"],
            ),
            (EffectKind::background_blur(6.0), &["Radius"]),
            (
                EffectKind::InnerShadow(Default::default()),
                &["X", "Y", "Blur", "Spread"],
            ),
            (EffectKind::layer_blur(6.0), &["Radius"]),
            (
                EffectKind::Sharpen {
                    amount: 0.6,
                    radius: 1.5,
                },
                &["Amount", "Radius"],
            ),
            (
                EffectKind::Noise(Default::default()),
                &["W", "H", "Density", "Seed", "Multicolour"],
            ),
            (
                EffectKind::Glass(Default::default()),
                &[
                    "Blur",
                    "Frost",
                    "EDGE",
                    "Bend",
                    "Depth",
                    "Dispersion",
                    "RIM",
                    "Width",
                    "FFFFFF",
                ],
            ),
            (
                EffectKind::Filters(Default::default()),
                &["Brightness", "Contrast", "Saturation", "Hue"],
            ),
        ];
        // Every kind is here, so a new one cannot go unpinned.
        let kinds = EffectKind::all_defaults();
        assert!(
            kinds
                .iter()
                .all(|k| want.iter().any(|(w, _)| w.same_kind(k))),
            "a kind is missing from the list"
        );
        // Every prefix any kind uses, so "absent" can be asserted.
        let all: Vec<&str> = want
            .iter()
            .flat_map(|(_, fields)| fields.iter().copied())
            .collect();
        for (kind, fields) in want {
            let mut card = Card::new(vec![kind.clone()]);
            card.app.popovers.effect_menu = Some((card.id, 0));
            let out = card.settle();
            let painted: Vec<String> = ink(&out).into_iter().map(|(t, _)| t).collect();
            for name in &all {
                let here = painted.iter().any(|t| t == name);
                assert_eq!(
                    here,
                    fields.contains(name),
                    "{}'s popover and the field {name:?}: painted {painted:?}",
                    kind.label()
                );
            }
            let hex = painted.iter().filter(|t| *t == "000000").count();
            let rows = match kind {
                EffectKind::DropShadow(_) | EffectKind::InnerShadow(_) => 1,
                EffectKind::Noise(_) => 2,
                _ => 0,
            };
            assert_eq!(hex, rows, "{}'s popover and its colour rows", kind.label());
        }
    }

    /// A background blur's popover turns it progressive and back, each one step;
    /// its angle field turns the ramp, framed on the layer, and its ease combo
    /// writes the ease.
    /// flip: the switch writing `with_progressive` of the opposite → fails at
    /// "progressive"; the angle valve dropping `turned` → fails at "turned to 0°".
    #[test]
    fn a_blurs_popover_drives_its_ramp() {
        let mut card = Card::new(vec![EffectKind::background_blur(8.0)]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        let at = |card: &mut Card, pick: &dyn Fn(&str) -> bool| {
            let out = card.settle();
            let runs = ink(&out);
            let names: Vec<&str> = runs.iter().map(|(t, _)| t.as_str()).collect();
            let found = runs.iter().find(|(t, _)| pick(t));
            found
                .unwrap_or_else(|| panic!("not painted in {names:?}"))
                .1
                .center()
        };
        let ramp = |card: &Card| card.committed()[0].kind.ramp().copied();
        let depth = card.app.session.history.undo_depth();
        let progressive = at(&mut card, &|t| t == "Progressive");
        card.click(progressive);
        let r = ramp(&card).expect("progressive");
        assert_eq!(card.app.session.history.undo_depth(), depth + 1, "one step");
        assert!((r.angle() - 90.0).abs() < 1e-6, "down at first: {r:?}");

        // Scrub the angle field far left: it stops at 0°, across the layer.
        let field = at(&mut card, &|t| t == "90");
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        card.frame(vec![egui::Event::PointerMoved(field), button(field, true)]);
        for step in 1..=6 {
            let p = field - egui::vec2(60.0 * step as f32, 0.0);
            card.frame(vec![egui::Event::PointerMoved(p)]);
        }
        let end = field - egui::vec2(360.0, 0.0);
        card.frame(vec![button(end, false)]);
        card.settle();
        let r = ramp(&card).expect("still progressive");
        assert!(r.angle().abs() < 1e-6, "turned to 0°: {r:?}");
        assert!(r.is_framed(), "framed on the layer: {r:?}");

        let combo = at(&mut card, &|t| t == "Ease in and out");
        card.click(combo);
        let linear = at(&mut card, &|t| t == "Linear");
        card.click(linear);
        let r = ramp(&card).expect("still progressive");
        assert_eq!(r.ease, mastik_core::RampEase::Linear, "the ease landed");

        let even = at(&mut card, &|t| t == "Even");
        card.click(even);
        assert!(ramp(&card).is_none(), "even again");
    }

    /// A sharpen's row reads its amount and its radius, `60% · 1.5`, and wears its
    /// own glyph rather than the layer blur's.
    #[test]
    fn a_sharpen_row_reads_its_amount_and_radius() {
        let kind = EffectKind::Sharpen {
            amount: 0.6,
            radius: 1.5,
        };
        assert_eq!(effect_summary(&kind), "60% · 1.5");
        assert_eq!(effect_glyph(&kind), icon::SHARPEN);
        assert_ne!(icon::SHARPEN, icon::LAYER_BLUR);
    }

    /// A noise's row reads its density and wears its own glyph, not background
    /// blur's dots.
    #[test]
    fn a_noise_row_reads_its_density() {
        let kind = EffectKind::Noise(mastik_core::Noise {
            density: 0.6,
            ..Default::default()
        });
        assert_eq!(effect_summary(&kind), "60%");
        assert_eq!(effect_glyph(&kind), icon::GRAIN);
        assert_ne!(icon::GRAIN, icon::SQUARE_DOTS);
    }

    /// The noise's blend combo writes its mode as one named step, as a shadow's
    /// does; its switch makes it multicolour, trading the two colour rows for an
    /// opacity field.
    ///
    /// flip: the popover's blend arm writing only a shadow's mode → fails at "the
    /// pick landed".
    #[test]
    fn a_noises_blend_and_multicolour_write_through() {
        let mut card = Card::new(vec![EffectKind::Noise(Default::default())]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        let out = card.settle();
        let at = |out: &egui::FullOutput, pick: &dyn Fn(&str) -> bool| {
            ink(out)
                .into_iter()
                .find(|(t, _)| pick(t))
                .expect("the text is painted")
                .1
                .center()
        };
        let face = at(&out, &|t| {
            t.starts_with(icon::INTERSECT_THREE) && t.ends_with("Normal")
        });
        card.click(face);
        let out = card.settle();
        card.click(at(&out, &|t| t == "Multiply"));
        let noise = |card: &mut Card| match &card.committed()[0].kind {
            EffectKind::Noise(n) => *n,
            other => panic!("the kind changed: {other:?}"),
        };
        assert_eq!(
            noise(&mut card).blend,
            BlendMode::Multiply,
            "the pick landed"
        );
        assert_eq!(
            card.app
                .session
                .history
                .current_note_mut()
                .map(|n| n.label.clone()),
            Some("Noise blend · Multiply".into())
        );
        let out = card.settle();
        card.click(at(&out, &|t| t == "Multicolour"));
        assert!(
            noise(&mut card).multi,
            "the switch made the noise multicolour"
        );
        let out = card.settle();
        let painted: Vec<String> = ink(&out).into_iter().map(|(t, _)| t).collect();
        assert!(
            painted.iter().any(|t| t == "Opacity") && !painted.iter().any(|t| t == "000000"),
            "an opacity field where the colour rows were: {painted:?}"
        );
    }

    /// A write to a noise's second colour slot changes the second colour alone,
    /// and the slot reads it back.
    ///
    /// flip: `set_effect_colour` writing `colors[0]` for every end → fails at
    /// "the second colour took the write".
    #[test]
    fn a_noises_second_colour_is_its_own_slot() {
        let card = Card::new(vec![EffectKind::Noise(Default::default())]);
        let mut app = card.app;
        let red = mastik_core::peniko::Color::from_rgba8(255, 0, 0, 255);
        app.write_slot(card.id, PaintSlot::Effect(0, 1), Brush::Solid(red));
        let Some(EffectKind::Noise(n)) = app
            .session
            .doc
            .get(card.id)
            .map(|n| n.effects()[0].kind.clone())
        else {
            panic!("the noise is gone");
        };
        assert_eq!(n.colors[1], red, "the second colour took the write");
        assert_eq!(
            n.colors[0],
            mastik_core::Noise::default().colors[0],
            "the first colour stays"
        );
        assert_eq!(
            app.slot_brush(card.id, PaintSlot::Effect(0, 1)),
            Some(Brush::Solid(red))
        );
    }

    /// The kind combo retypes a row and carries across what the two kinds share. The rule lives
    /// in `mastik_core::EffectKind::retyped`; this pins the wiring and that the popover survives
    /// the click (the `over_overlay` exemption in `dismissed_by_click`).
    #[test]
    fn the_kind_combo_retypes_a_row_and_keeps_the_shared_numbers() {
        let tuned = mastik_core::Shadow {
            offset: mastik_core::kurbo::Vec2::new(9.0, -2.0),
            blur: 21.0,
            spread: 4.0,
            color: mastik_core::peniko::Color::from_rgba8(10, 20, 30, 200),
            blend: mastik_core::BlendMode::Normal,
        };
        let mut card = Card::new(vec![EffectKind::DropShadow(tuned.clone())]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        let out = card.settle();
        let closed = format!("{}Drop shadow", icon::DROP_HALF_BOTTOM);
        card.click(word(&out, &closed).center());
        // The list is its own `Area`, drawn from the frame after the press.
        let out = card.settle();
        let row = format!("{}Inner shadow", icon::DROP_HALF);
        card.click(word(&out, &row).center());

        let now = card.committed();
        assert_eq!(now.len(), 1, "retyping is not adding");
        let EffectKind::InnerShadow(kept) = &now[0].kind else {
            panic!("the row is {:?}, not an inner shadow", now[0].kind);
        };
        assert_eq!(
            *kept, tuned,
            "the two shadows share every field, so nothing is lost"
        );
        assert!(
            card.app.popovers.effect_menu.is_some(),
            "and the popover is still open — you retype in order to look at it"
        );
    }

    /// Retyping a row to a background blur gives an unfilled layer a see-through white fill,
    /// in the same undo step; retyping a second row to a glass leaves that fill alone.
    ///
    /// flip: `see_through_ops` answering nothing → fails at "an unfilled layer gains one fill".
    #[test]
    fn the_first_backdrop_effect_makes_the_fill_see_through_in_one_step() {
        let mut card = Card::new(vec![
            EffectKind::DropShadow(Default::default()),
            EffectKind::DropShadow(Default::default()),
        ]);
        let fills = |card: &Card| {
            card.app
                .session
                .doc
                .get(card.id)
                .map(|n| n.paint().fills.clone())
                .unwrap_or_default()
        };
        assert!(fills(&card).is_empty(), "the fixture's rect is unfilled");
        let retype = |card: &mut Card, index: usize, to: String| {
            card.app.popovers.effect_menu = Some((card.id, index));
            let out = card.settle();
            let closed = format!("{}Drop shadow", icon::DROP_HALF_BOTTOM);
            card.click(word(&out, &closed).center());
            let out = card.settle();
            card.click(word(&out, &to).center());
        };
        retype(
            &mut card,
            0,
            format!("{}Background blur", icon::SQUARE_DOTS),
        );
        assert!(
            matches!(card.committed()[0].kind, EffectKind::BackgroundBlur { .. }),
            "the row is a background blur"
        );
        let white =
            Brush::Solid(mastik_core::peniko::Color::WHITE.with_alpha(paint::SEE_THROUGH_ALPHA));
        let now = fills(&card);
        assert_eq!(now.len(), 1, "an unfilled layer gains one fill");
        assert_eq!(now[0].brush.literal(), Some(&white));

        retype(&mut card, 1, format!("{}Glass", icon::GLASS));
        assert!(
            matches!(card.committed()[1].kind, EffectKind::Glass(_)),
            "the second row is a glass"
        );
        assert_eq!(
            fills(&card),
            now,
            "a second backdrop effect leaves the fill alone"
        );

        card.app.session.undo();
        card.app.session.undo();
        assert!(
            fills(&card).is_empty(),
            "one undo step took the fill and the background blur together"
        );
    }

    /// A background blur retyped to a glass is not a first backdrop: an opaque fill the user
    /// restored under it stays opaque.
    ///
    /// flip: `see_through_ops` skipping the retyped row in its search → fails at the fill.
    #[test]
    fn a_backdrop_retyped_to_another_leaves_the_fill_alone() {
        let mut card = Card::new(vec![EffectKind::background_blur(8.0)]);
        let red = Brush::Solid(mastik_core::peniko::Color::from_rgba8(255, 0, 0, 255));
        card.app
            .session
            .try_commit(Transaction(vec![Operation::SetFills {
                id: card.id,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: red.clone().into(),
                    visible: true,
                }]),
            }]))
            .expect("an opaque fill");
        card.app.popovers.effect_menu = Some((card.id, 0));
        let out = card.settle();
        let closed = format!("{}Background blur", icon::SQUARE_DOTS);
        card.click(word(&out, &closed).center());
        let out = card.settle();
        card.click(word(&out, &format!("{}Glass", icon::GLASS)).center());
        assert!(
            matches!(card.committed()[0].kind, EffectKind::Glass(_)),
            "the row is a glass"
        );
        let fill = card
            .app
            .session
            .doc
            .get(card.id)
            .and_then(|n| n.paint().fills.first().cloned())
            .expect("the fill");
        assert_eq!(fill.brush.literal(), Some(&red));
    }

    /// A scrub in the popover previews every frame and commits once: the offset accumulates
    /// (`inspector_effects` reads the stack through `display_node`, so the field is re-seeded from
    /// the preview) and one drag is one undo step.
    #[test]
    fn scrubbing_a_shadows_offset_accumulates_and_lands_as_one_undo_step() {
        let mut card = Card::new(vec![EffectKind::DropShadow(Default::default())]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        let out = card.settle();
        // The X field: the topmost, leftmost 26pt ground narrower than the popover (the combo above is 26 too).
        let mut cells: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Rect(r) => Some(r.rect),
                _ => None,
            })
            .filter(|r| (r.height() - 26.0).abs() < 0.5 && r.width() < 130.0)
            .collect();
        cells.sort_by(|a, b| {
            a.top()
                .total_cmp(&b.top())
                .then(a.left().total_cmp(&b.left()))
        });
        let x_field = *cells.first().expect("the popover draws an X field");
        assert_eq!(
            card.committed()[0].kind,
            EffectKind::DropShadow(Default::default()),
            "the fixture starts on the default shadow"
        );

        let depth = card.app.session.history.undo_depth();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let from = x_field.center();
        card.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
        for step in 1..=4 {
            let at = from + egui::vec2(20.0 * step as f32, 0.0);
            card.frame(vec![egui::Event::PointerMoved(at)]);
        }
        let held = card.committed();
        assert_eq!(
            held[0].kind,
            EffectKind::DropShadow(Default::default()),
            "nothing is committed while the pointer is down"
        );
        let at = from + egui::vec2(80.0, 0.0);
        card.frame(vec![button(at, false)]);
        card.settle();

        let EffectKind::DropShadow(now) = &card.committed()[0].kind else {
            panic!("the kind changed under a scrub");
        };
        // A threshold between the right answer (20) and the committed-reseed answer (0), so a
        // retuned `SCRUB_SCALE` does not break it.
        let moved = now.offset.x;
        assert!(
            moved > 10.0,
            "the drag moved the offset by {moved}, where the whole 80 points is 20"
        );
        assert_eq!(
            now.offset.y, 4.0,
            "and only the field that was dragged moved"
        );
        assert_eq!(
            card.app.session.history.undo_depth(),
            depth + 1,
            "one drag, one undo step"
        );
        card.app.session.undo();
        assert_eq!(
            card.committed()[0].kind,
            EffectKind::DropShadow(Default::default()),
            "and undoing it once puts the whole drag back"
        );
    }

    /// The `×` removes its own effect and does not open the popover: the row's click target is
    /// registered after the button over the same field, so it shrinks its rect by the button's corner.
    #[test]
    fn a_rows_close_button_removes_that_effect_and_leaves_the_popover_shut() {
        let mut card = Card::new(vec![
            EffectKind::DropShadow(Default::default()),
            EffectKind::layer_blur(6.0),
        ]);
        let fields = card.row_fields();
        assert_eq!(fields.len(), 2, "two effects, two rows");
        card.click(close_button(fields[0]));
        let left = card.committed();
        assert_eq!(left.len(), 1, "the pressed row went");
        assert!(
            matches!(left[0].kind, EffectKind::LayerBlur { .. }),
            "and it was the drop shadow, not its neighbour"
        );
        assert_eq!(
            card.app.popovers.effect_menu, None,
            "no popover was opened by it"
        );
    }

    /// Pressing a row shows its popover; pressing it again puts it away. The dismissal rule
    /// exempts a press on the head, so the toggle is the panel's.
    #[test]
    fn pressing_a_row_shows_its_popover_and_pressing_it_again_puts_it_away() {
        let mut card = Card::new(vec![
            EffectKind::DropShadow(Default::default()),
            EffectKind::layer_blur(6.0),
        ]);
        let fields = card.row_fields();
        let body = egui::pos2(fields[1].left() + 40.0, fields[1].center().y);
        card.click(body);
        assert_eq!(
            card.app.popovers.effect_menu,
            Some((card.id, 1)),
            "the second row's popover, not the first's"
        );
        card.click(body);
        assert_eq!(
            card.app.popovers.effect_menu, None,
            "the same press puts it away"
        );
    }

    /// A removed row does not hand the open colour picker the effect that slid into its index:
    /// `PaintSlot::Effect` is an index and `SetEffects` renumbers. The picker is tested rather
    /// than the popover because `dismissed_by_click` already closes the popover.
    #[test]
    fn removing_a_row_moves_the_picker_off_the_effect_that_went() {
        let stack = || {
            vec![
                EffectKind::DropShadow(Default::default()),
                EffectKind::InnerShadow(Default::default()),
            ]
        };
        let mut card = Card::new(stack());
        let fields = card.row_fields();
        card.app.doc_now.picker = Some(super::super::Picker::new(
            card.id,
            PaintSlot::Effect(1, 0),
            egui::pos2(400.0, 200.0),
        ));
        card.click(close_button(fields[0]));
        let picker = card
            .app
            .doc_now
            .picker
            .as_ref()
            .expect("the picker is still open");
        assert_eq!(
            picker.slot,
            PaintSlot::Effect(0, 0),
            "the second shadow is index 0 now, and the picker followed it"
        );

        let mut card = Card::new(stack());
        let fields = card.row_fields();
        card.app.doc_now.picker = Some(super::super::Picker::new(
            card.id,
            PaintSlot::Effect(1, 0),
            egui::pos2(400.0, 200.0),
        ));
        card.click(close_button(fields[1]));
        assert!(card.app.doc_now.picker.is_none(), "its own row went");
    }

    /// The card opens on a layer with effects and shuts on one without, in both directions
    /// (`sync_paint_collapse`'s transition rule only ever closes).
    #[test]
    fn the_card_follows_the_subject_open_and_shut() {
        let mut card = Card::new(vec![EffectKind::DropShadow(Default::default())]);
        assert!(
            !card
                .app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "a layer with a shadow shows it"
        );
        let plain = card.plain;
        card.select(plain);
        assert!(
            card.app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "a layer with none does not"
        );
        let id = card.id;
        card.select(id);
        assert!(
            !card
                .app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "and back again — the transition rule alone leaves this one shut"
        );
    }

    /// A popover belonging to another layer is dropped, so walking away and back does not reopen it.
    #[test]
    fn changing_the_subject_puts_an_open_popover_away() {
        let mut card = Card::new(vec![EffectKind::DropShadow(Default::default())]);
        card.app.popovers.effect_menu = Some((card.id, 0));
        card.settle();
        // Drawn for the other layer, as the inspector does the frame after the selection moves.
        let plain = card.plain;
        card.select(plain);
        assert_eq!(card.app.popovers.effect_menu, None);
    }

    /// A row's short numbers stop short of its `×`, and are left out where they would
    /// not fit. Ink is read as `text_runs` describes.
    /// flip: `effect_row` drawing the summary without measuring it → fails at "left out".
    #[test]
    fn a_rows_numbers_stop_short_of_its_close_button() {
        let mut card = Card::new(vec![EffectKind::DropShadow(Default::default())]);
        let out = card.settle();
        let runs = text_runs(&out);
        let number = runs
            .iter()
            .find(|(t, ..)| t == "4 · 12")
            .unwrap_or_else(|| panic!("the row states its drop and blur: {runs:?}"));
        let cross = runs
            .iter()
            .find(|(t, ..)| t == icon::X)
            .expect("the row offers a remove");
        assert!(
            number.2 <= cross.1,
            "the summary ({}..{}) runs into the × ({}..{})",
            number.1,
            number.2,
            cross.1,
            cross.2
        );
        let mut card = Card::new(vec![EffectKind::DropShadow(mastik_core::Shadow {
            offset: mastik_core::kurbo::Vec2::new(-1234.5, 5678.25),
            blur: 987.75,
            ..Default::default()
        })]);
        let out = card.settle();
        assert!(
            !text_runs(&out).iter().any(|(t, ..)| t.contains("5678")),
            "numbers too long for the row are left out"
        );
    }

    /// The header's `+` adds a drop shadow, opens the card, and brings up the new row's numbers.
    #[test]
    fn the_header_plus_adds_a_shadow_and_brings_up_its_numbers() {
        let mut card = Card::new(Vec::new());
        assert!(
            card.app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "an empty stack rests shut"
        );
        let x = COLUMN - ui::CARD_MARGIN_X - ui::HEAD_MORE_W - ui::HEAD_ACTION_W * 0.5;
        card.click(egui::pos2(x, 19.0));
        let now = card.committed();
        assert_eq!(now.len(), 1);
        assert!(matches!(now[0].kind, EffectKind::DropShadow(_)));
        assert!(now[0].visible);
        assert!(
            !card
                .app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects))
        );
        assert_eq!(card.app.popovers.effect_menu, Some((card.id, 0)));
    }

    /// The eye hides a row without touching its numbers, which delete-to-hide would throw away.
    #[test]
    fn the_eye_hides_an_effect_and_keeps_it() {
        let tuned = mastik_core::Shadow {
            offset: mastik_core::kurbo::Vec2::new(9.0, -2.0),
            spread: 4.0,
            ..Default::default()
        };
        let mut card = Card::new(vec![EffectKind::DropShadow(tuned.clone())]);
        let fields = card.row_fields();
        card.click(egui::pos2(
            fields[0].right() + 6.0 + 14.0,
            fields[0].center().y,
        ));
        let now = card.committed();
        assert_eq!(now.len(), 1, "hiding is not removing");
        assert!(!now[0].visible);
        let EffectKind::DropShadow(kept) = &now[0].kind else {
            panic!("the kind changed");
        };
        assert_eq!(*kept, tuned, "and every number is still there");
    }
}

/// The Effects card over a multi-selection: none has effects (adding applies to all), all share
/// one stack (edits reach all), or they disagree (the card says so and the `+` replaces every stack).
#[cfg(test)]
mod effects_multi_tests {
    use super::*;
    use crate::app::MastikApp;

    const SCREEN: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(1200.0, 900.0),
    };
    const COLUMN: f32 = 280.0;

    struct Card {
        ctx: egui::Context,
        app: MastikApp,
        ids: Vec<NodeId>,
        time: f64,
    }

    impl Card {
        /// Three rects, each given the stack `stacks[i]`, all selected.
        fn new(stacks: Vec<Vec<EffectKind>>) -> Self {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let mut app = MastikApp::headless(&ctx);
            let mut src = mastik_core::IdSource::new(1);
            let root = src.mint();
            let mut doc = mastik_core::Document::new(root);
            let mut ids = Vec::new();
            for (index, kinds) in stacks.iter().enumerate() {
                let id = src.mint();
                doc.apply(&Transaction(vec![Operation::CreateNode {
                    id,
                    parent: root,
                    index,
                    kind: NodeKind::Rect {
                        size: mastik_core::kurbo::Size::new(100.0, 100.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                }]))
                .expect("a rect");
                if !kinds.is_empty() {
                    doc.apply(&Transaction(vec![Operation::SetEffects {
                        id,
                        effects: mastik_core::item::keyed_by_position(
                            kinds.iter().cloned().map(Effect::new),
                        ),
                    }]))
                    .expect("effects");
                }
                ids.push(id);
            }
            app.session.adopt_document(doc, None);
            app.session.selection.set(ids.clone());
            app.collapsed_panels
                .remove(&FoldKey::Card(crate::panels::Card::Effects));
            let mut card = Self {
                ctx,
                app,
                ids,
                time: 0.0,
            };
            card.settle();
            card
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.time += 0.1;
            let (app, ids) = (&mut self.app, self.ids.clone());
            self.ctx.run_ui(
                egui::RawInput {
                    time: Some(self.time),
                    screen_rect: Some(SCREEN),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_max_width(COLUMN);
                    app.inspector_effects(ui, &ids);
                },
            )
        }

        fn settle(&mut self) -> egui::FullOutput {
            let mut out = self.frame(Vec::new());
            for _ in 0..2 {
                out = self.frame(Vec::new());
            }
            out
        }

        fn click(&mut self, at: egui::Pos2) {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
            self.frame(vec![button(at, false)]);
            self.settle();
        }

        /// Press the header's `+`, left of the `⋯`.
        fn add(&mut self) {
            let x = COLUMN - ui::CARD_MARGIN_X - ui::HEAD_MORE_W - ui::HEAD_ACTION_W * 0.5;
            self.click(egui::pos2(x, 19.0));
        }

        fn stack(&self, i: usize) -> Vec<Effect> {
            mastik_core::item::values(
                self.app
                    .session
                    .doc
                    .get(self.ids[i])
                    .expect("the layer")
                    .effects(),
            )
        }

        fn says(&mut self, text: &str) -> bool {
            let out = self.settle();
            out.shapes.iter().any(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => t.galley.text() == text,
                _ => false,
            })
        }
    }

    fn drop_shadow() -> EffectKind {
        EffectKind::DropShadow(Default::default())
    }

    /// None of them has effects: adding gives it to all of them, as one step, from a collapsed header.
    #[test]
    fn adding_over_an_agreeing_empty_selection_reaches_every_layer() {
        let mut card = Card::new(vec![Vec::new(), Vec::new(), Vec::new()]);
        assert!(
            card.app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "three layers agreeing on nothing rest shut"
        );
        assert!(!card.says("No effects"), "so the body is not drawn at all");
        let depth = card.app.session.history.undo_depth();
        card.add();
        for i in 0..3 {
            let s = card.stack(i);
            assert_eq!(s.len(), 1, "layer {i} got the effect");
            assert!(matches!(s[0].kind, EffectKind::DropShadow(_)));
        }
        assert_eq!(
            card.app.session.history.undo_depth(),
            depth + 1,
            "three layers, one undo step"
        );
        assert!(
            !card
                .app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "and the `+` opened the card it added into"
        );
        assert!(card.says("Drop shadow"), "so the new row is on screen");
        card.app.session.undo();
        assert!(card.stack(0).is_empty() && card.stack(2).is_empty());
    }

    /// They agree, so the card shows the stack and an edit (the eye toggle) reaches all of them.
    #[test]
    fn an_edit_over_an_agreeing_selection_reaches_every_layer() {
        let same = vec![drop_shadow()];
        let mut card = Card::new(vec![same.clone(), same.clone(), same]);
        assert!(card.says("Drop shadow"), "the shared row is shown");
        let out = card.settle();
        let field = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Rect(r) => Some(r.rect),
                _ => None,
            })
            .find(|r| (r.height() - 28.0).abs() < 0.5 && r.width() > 100.0)
            .expect("a row");
        card.click(egui::pos2(field.right() + 6.0 + 14.0, field.center().y));
        for i in 0..3 {
            let s = card.stack(i);
            assert_eq!(s.len(), 1, "hiding is not removing, on layer {i}");
            assert!(!s[0].visible, "layer {i}'s effect is hidden");
        }
    }

    /// They disagree: the card says so, draws no rows, and the `+` replaces every layer's stack
    /// (unlike the Fill panel, whose `+` is inert); the bite is `s.len() == 1` on the two-effect layer.
    #[test]
    fn a_disagreement_is_stated_and_the_plus_replaces_every_stack() {
        let mut card = Card::new(vec![
            vec![drop_shadow()],
            Vec::new(),
            vec![EffectKind::layer_blur(4.0), drop_shadow()],
        ]);
        assert!(
            card.says("These layers have different effects"),
            "the card states the disagreement"
        );
        assert!(
            !card.says("Drop shadow"),
            "and draws no rows, which would be one layer's list standing for three"
        );
        card.add();
        for i in 0..3 {
            let s = card.stack(i);
            assert_eq!(
                s.len(),
                1,
                "layer {i}'s whole stack is the one new effect, not an append"
            );
            assert!(matches!(s[0].kind, EffectKind::DropShadow(_)));
        }
        assert!(
            card.says("Drop shadow"),
            "and they agree now, so the row is drawn"
        );
    }

    /// A disagreement leaves the card open, where an agreed empty selection shuts it.
    #[test]
    fn the_card_opens_itself_over_a_disagreement() {
        let mut card = Card::new(vec![vec![drop_shadow()], Vec::new()]);
        assert!(
            !card
                .app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects))
        );
        let ids = card.ids.clone();
        card.app
            .session
            .try_commit(Transaction(vec![Operation::SetEffects {
                id: ids[0],
                effects: Vec::new(),
            }]))
            .expect("clear");
        card.app.session.selection.set(ids.clone());
        card.app.synced_selection.remove("Effects");
        card.settle();
        assert!(
            card.app
                .collapsed_panels
                .contains(&FoldKey::Card(crate::panels::Card::Effects)),
            "agreeing on nothing shuts it again"
        );
    }

    /// The detached picker does not outlive its row, and a click through it does not replace
    /// another layer's stack when the selection widens to a disagreement. Two halves:
    /// `slot_transaction`'s `Effect` arm reads each subject's own list, and `picker_ui` orphans a
    /// `PaintSlot::Effect` when `shared_effects` is `None`.
    #[test]
    fn a_widened_selection_cannot_replace_another_layers_effect_stack() {
        use mastik_core::peniko::Color;

        let shadow = |c: Color| {
            EffectKind::DropShadow(mastik_core::Shadow {
                offset: mastik_core::kurbo::Vec2::new(0.0, 4.0),
                blur: 4.0,
                spread: 0.0,
                color: c,
                blend: mastik_core::BlendMode::Normal,
            })
        };
        let red = Brush::Solid(Color::from_rgba8(255, 0, 0, 255));

        let mut card = Card::new(vec![
            vec![shadow(Color::BLACK)],
            vec![
                EffectKind::layer_blur(8.0),
                EffectKind::InnerShadow(mastik_core::Shadow::default()),
            ],
            Vec::new(),
        ]);
        let (a, b) = (card.ids[0], card.ids[1]);
        card.app.session.selection.set(vec![a, b]);

        assert!(
            card.app.shared_effects(&[a, b]).is_none(),
            "fixture: the layers must disagree, or the card would be drawing rows"
        );
        let before = card.app.session.doc.get(b).expect("b").effects().to_vec();
        assert_eq!(before.len(), 2, "fixture: B has two effects");

        card.app.doc_now.picker = Some(crate::panels::picker::Picker::new(
            a,
            PaintSlot::Effect(0, 0),
            egui::pos2(400.0, 300.0),
        ));
        for _ in 0..2 {
            let app = &mut card.app;
            let _ = card.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(SCREEN),
                    ..Default::default()
                },
                |ui| app.picker_ui(ui.ctx()),
            );
        }
        assert!(
            card.app.doc_now.picker.is_none(),
            "the picker must not outlive the row that opened it — the card is \
             drawing no rows at all over this disagreement"
        );

        card.app.write_slot(a, PaintSlot::Effect(0, 0), red.clone());

        assert_eq!(
            card.app.session.doc.get(b).expect("b").effects(),
            &before[..],
            "a click on A's shadow colour must leave B's stack alone — B has a \
             layer blur and an inner shadow and neither is A's shadow"
        );

        let mut card = Card::new(vec![
            vec![shadow(Color::BLACK)],
            vec![shadow(Color::BLACK)],
            Vec::new(),
        ]);
        let (a, b) = (card.ids[0], card.ids[1]);
        card.app.session.selection.set(vec![a, b]);
        assert!(
            card.app.shared_effects(&[a, b]).is_some(),
            "control fixture: these two agree"
        );
        card.app.write_slot(a, PaintSlot::Effect(0, 0), red);
        let painted = |app: &MastikApp, id: NodeId| match &app
            .session
            .doc
            .get(id)
            .expect("node")
            .effects()[0]
            .kind
        {
            EffectKind::DropShadow(s) => s.color,
            other => panic!("the control's entry is a drop shadow, got {other:?}"),
        };
        assert_eq!(
            painted(&card.app, b),
            Color::from_rgba8(255, 0, 0, 255),
            "control: over an agreeing selection the colour still reaches every layer"
        );
        assert_eq!(painted(&card.app, a), painted(&card.app, b));
    }
}

#[cfg(test)]
mod effect_reorder_tests {
    use super::*;

    /// An Effects row carried below the last one lands at the bottom of the stack on
    /// release, in one undo step, and a picker on its shadow colour follows it; the
    /// stack reads top-first, so the first effect becomes the last; while carried
    /// it wears the closed hand.
    /// flip: `effect_order` built with `paint::display_order` (bottom-first) → fails
    /// at the order; `finish_effect_drag` without `ui::carry_cursor` → fails at
    /// "the closed hand".
    #[test]
    fn an_effect_row_dragged_to_the_bottom_lands_last() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xEF0);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let id = ids.mint();
        let kinds = EffectKind::all_defaults();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetEffects {
                id,
                effects: mastik_core::item::keyed_by_position(
                    kinds[..3].iter().cloned().map(Effect::new),
                ),
            },
        ]))
        .expect("three effects");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        let labels = |app: &MastikApp| -> Vec<&'static str> {
            app.session
                .doc
                .get(id)
                .unwrap()
                .effects()
                .iter()
                .map(|e| e.kind.label())
                .collect()
        };
        let before = labels(&app);
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.set_max_width(296.0);
                app.inspector_ui(ui)
            })
        };
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        // As the first row's grip leaves it on the press, its shadow's picker open.
        app.doc_now.picker = Some(crate::panels::Picker::new(
            id,
            PaintSlot::Effect(0, 0),
            egui::pos2(900.0, 300.0),
        ));
        app.in_flight.effect_drag = Some(paint::EffectDrag {
            anchor: id,
            from: 0,
            to: 0,
            slots: paint::Slots::default(),
        });
        let low = egui::pos2(100.0, 2300.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: low,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut app, vec![egui::Event::PointerMoved(low), button(true)]);
        let carried = frame(&mut app, vec![]);
        assert_eq!(
            carried.platform_output.cursor_icon,
            egui::CursorIcon::Grabbing,
            "the closed hand"
        );
        let depth = app.session.history.undo_depth();
        frame(&mut app, vec![button(false)]);
        assert!(
            app.in_flight.effect_drag.is_none(),
            "the release ends the carry"
        );
        assert_eq!(
            labels(&app),
            vec![before[1], before[2], before[0]],
            "the first effect is now last"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one undo step");
        assert_eq!(
            app.doc_now.picker.as_ref().map(|p| p.slot),
            Some(PaintSlot::Effect(2, 0)),
            "the picker follows its effect"
        );
    }
}
