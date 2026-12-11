//! The Interactions card: a layer's reactions, their triggers and action rows,
//! each action's fields and popover, overlay fields, and copying and pasting
//! interactions.

use super::*;

/// Why the *Table* actions and *When a table changes* are dimmed.
pub(super) const NO_TABLES: &str = "This document has no tables";

/// A table dropdown for a row action or *When a table changes*: the
/// document's tables, without *From a file…*, since what it names must already
/// be there. Answers the table picked.
pub(super) fn row_table_combo(
    ui: &mut egui::Ui,
    doc: &Document,
    salt: impl std::hash::Hash + std::fmt::Debug,
    table: DataSetId,
    w: f32,
) -> Option<DataSetId> {
    use crate::data::lists::{TablePick, TableRows, table_combo};
    let face = doc
        .data_set(table)
        .map_or_else(|| "Missing table".to_string(), |d| d.name.clone());
    let rows = TableRows {
        no_file: true,
        ..TableRows::default()
    };
    match table_combo(ui, salt, w, doc, &face, Some(table), &rows) {
        Some(TablePick::Set(t)) => Some(t),
        _ => None,
    }
}

/// The triggers the head's menu offers, grouped: the pointer's, then the rest.
/// `Key` is offered as *Key…*, which waits for the key.
pub(super) const POINTER_TRIGGERS: [Trigger; 10] = [
    Trigger::Click,
    Trigger::DoubleClick,
    Trigger::Press,
    Trigger::PressWhile,
    Trigger::LongPress { ms: LONG_PRESS_MS },
    Trigger::HoverEnter,
    Trigger::HoverWhile,
    Trigger::HoverLeave,
    Trigger::Drag,
    Trigger::Swipe { side: Side::Left },
];

/// How long a new long press is held, in milliseconds.
pub(super) const LONG_PRESS_MS: u32 = 500;
/// The offset a new scroll trigger fires at, in units.
pub(super) const NEW_SCROLL_POINT: f64 = 100.0;

pub(super) fn same_trigger_kind(a: &Trigger, b: &Trigger) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// An overlay's positions and their names, which the place well's dots and
/// the name under it read.
pub(super) const OVERLAY_POSITIONS: [(OverlayPosition, &str); 8] = [
    (OverlayPosition::Centre, "Centre"),
    (OverlayPosition::TopLeft, "Top left"),
    (OverlayPosition::TopCentre, "Top centre"),
    (OverlayPosition::TopRight, "Top right"),
    (OverlayPosition::BottomLeft, "Bottom left"),
    (OverlayPosition::BottomCentre, "Bottom centre"),
    (OverlayPosition::BottomRight, "Bottom right"),
    (OverlayPosition::Manual { x: 0.0, y: 0.0 }, "Manual"),
];

/// The tile an action's popover heads its transition with, named from the
/// action: `None` for an action that moves nothing.
pub(super) fn action_picture(
    doc: &Document,
    holder: NodeId,
    a: &Action,
) -> Option<pic::ActionPicture> {
    let here = screen_of(doc, holder).map_or_else(|| "This screen".into(), |s| name(doc, s));
    let (to, _) = target_words(doc, holder, a);
    let (family, from) = match a {
        Action::Navigate { .. } => (pic::Family::Screen, here),
        Action::OpenOverlay { settings, .. } | Action::SwapOverlay { settings, .. } => (
            pic::Family::Overlay {
                position: settings.position,
                closing: false,
                swap: matches!(a, Action::SwapOverlay { .. }),
            },
            here,
        ),
        Action::CloseOverlay { .. } => {
            let family = pic::Family::Overlay {
                position: OverlayPosition::Centre,
                closing: true,
                swap: false,
            };
            return Some(pic::ActionPicture {
                family,
                from: "Overlay".into(),
                to: here,
            });
        }
        Action::ScrollTo { .. } => (pic::Family::Scroll, here),
        Action::ChangeState { instance, .. } => {
            let inst = mastik_core::prototype::resolve_target(doc, holder, *instance);
            let now = match doc.get(inst) {
                None => "Missing instance".into(),
                Some(_) => mastik_core::component::main_of(doc, inst)
                    .map_or_else(|| name(doc, inst), |m| name(doc, m)),
            };
            (pic::Family::State, now)
        }
        _ => return None,
    };
    Some(pic::ActionPicture { family, from, to })
}

/// *Back*'s tile and the transition it plays: the first navigation that comes
/// to `holder`'s screen, played backwards as the player plays a Back, from the
/// screen it left; with none, the page's own transition backwards.
pub(super) fn back_picture(doc: &Document, holder: NodeId) -> (pic::ActionPicture, Transition) {
    let here = screen_of(doc, holder);
    let came = here.and_then(|here| {
        screens(doc).into_iter().find_map(|(page, _)| {
            links_on(doc, page).into_iter().find_map(|l| {
                let node = doc.get(l.at.node)?;
                let r = node.reactions().iter().find(|r| r.id == l.at.reaction)?;
                match &find(&r.actions, l.at.action)?.value {
                    Action::Navigate { transition, .. } if l.to == here => {
                        Some((screen_of(doc, l.from)?, *transition))
                    }
                    _ => None,
                }
            })
        })
    });
    let (to, t) = match came {
        Some((from, t)) => (name(doc, from), t),
        None => (
            "The screen before".into(),
            page_transition(doc, here.and_then(|h| doc.page_of(h))),
        ),
    };
    let picture = pic::ActionPicture {
        family: pic::Family::Screen,
        from: here.map_or_else(|| "This screen".into(), |s| name(doc, s)),
        to,
    };
    (picture, mastik_play::reversed(t))
}

/// Branch `i` of `branches` told apart from the others without its place: its
/// stored condition and its first action's id. Branches alike in both (empty
/// ones with one condition, as *Add else if* makes them) add which of them it
/// is and how many there are, so removing one changes the mark and its draft
/// is dropped rather than handed to a twin.
pub(super) fn branch_mark(branches: &[Branch], i: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let first = |b: &Branch| b.actions.first().map(|a| a.id);
    let alike = |b: &&Branch| b.when == branches[i].when && first(b) == first(&branches[i]);
    let nth = branches[..i].iter().filter(alike).count();
    let twins = branches.iter().filter(alike).count();
    let mut h = rustc_hash::FxHasher::default();
    branches[i].when.0.hash(&mut h);
    first(&branches[i]).hash(&mut h);
    (nth, twins).hash(&mut h);
    h.finish()
}

/// Whether `actions` run a script anywhere, a conditional's branches included,
/// as `prototype::check` looks for one a trigger no person starts refuses.
pub(super) fn runs_a_script<'a>(mut actions: impl Iterator<Item = &'a Keyed<Action>>) -> bool {
    actions.any(|a| matches!(a.value, Action::RunScript { .. }) || runs_a_script(a.value.nested()))
}

/// An action's tile over its transition's rows, then its readout: played on
/// the clock of the ease graph keyed `graph`, hovered or not, and said with the
/// timing the graph last showed, a scrubbed one included. With no graph (a
/// Back, which has no timing rows) it rests.
pub(super) fn action_tile(
    ui: &mut egui::Ui,
    graph: Option<egui::Id>,
    picture: &pic::ActionPicture,
    t: Transition,
    w: f32,
) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, pic::PICTURE_H), egui::Sense::hover());
    let ctx = ui.ctx().clone();
    if let Some(g) = graph.filter(|_| resp.hovered()) {
        ui::ease_graph_play(&ctx, g);
    }
    let at = graph
        .and_then(|g| ui::ease_graph_progress(&ctx, g))
        .map(|v| v as f32);
    pic::paint_action_tile(&ui.painter_at(rect), rect, picture, t.kind, t.direction, at);
    let timing = graph
        .and_then(|g| ctx.data(|d| d.get_temp::<Timing>(g.with("shown"))))
        .unwrap_or(t.timing);
    let words = pic::timing_words(timing, spring_feel(timing));
    let sentence = pic::tile_sentence(picture, t.kind, t.direction, &words);
    ui::readout_line(ui, w, ui::READOUT_H, &sentence);
}

/// How far under the layer that opens it a *Manual* overlay starts, in units.
pub(super) const MANUAL_OVERLAY_GAP: f64 = 8.0;
impl MastikApp {
    /// Write a layer's reactions as one step.
    pub(crate) fn write_reactions(
        &mut self,
        id: NodeId,
        reactions: Vec<Keyed<Reaction>>,
        label: &'static str,
        glyph: &'static str,
    ) {
        let script_in = self.proto.script_in.take();
        if let Err(why) = mastik_core::prototype::check(&reactions) {
            self.session.info(format!("Not changed: {why}"));
            return;
        }
        let mut ops: Vec<Operation> = script_in.into_iter().collect();
        match ops.is_empty() {
            true => self.session.name_step(label, glyph),
            false => self
                .session
                .name_step("Copy script into document", icon::FILE_CODE),
        }
        ops.push(Operation::SetReactions { id, reactions });
        self.commit_edit(Transaction(ops));
    }

    /// The layer *Copy interactions* lifts from: the key layer, or the lone one,
    /// when it has any interactions.
    pub(crate) fn interactions_source(&self) -> Option<NodeId> {
        let sel = &self.session.selection;
        let id = sel.key().or_else(|| sel.single())?;
        let has = self
            .session
            .doc
            .get(id)
            .is_some_and(|n| !n.reactions().is_empty());
        has.then_some(id)
    }

    /// Whether *Paste interactions* has something to paste in the tab in front.
    pub(crate) fn interactions_copied(&self) -> bool {
        self.proto
            .copied
            .as_ref()
            .is_some_and(|(tab, ..)| *tab == self.tabs.active)
    }

    /// *Copy interactions*: keep the source layer's interactions, apart from the
    /// clipboard, for *Paste interactions* in this tab.
    pub(crate) fn copy_interactions(&mut self) {
        let Some(id) = self.interactions_source() else {
            return;
        };
        let list: Vec<Reaction> = self.session.doc.get(id).map_or_else(Vec::new, |n| {
            n.reactions().iter().map(|k| k.value.clone()).collect()
        });
        self.session.info(match list.len() {
            1 => "Copied 1 interaction".to_string(),
            n => format!("Copied {n} interactions"),
        });
        let from = mastik_core::prototype::CopiedFrom::of(&self.session.doc, id);
        self.proto.copied = Some((self.tabs.active, from, list));
    }

    /// *Paste interactions*: add the copied interactions after each selected
    /// layer's own, with fresh item ids, as one step.
    pub(crate) fn paste_interactions(&mut self) {
        if !self.interactions_copied() {
            return;
        }
        let Some((_, source, copied)) = self.proto.copied.clone() else {
            return;
        };
        let ids = self.session.selection.ids().to_vec();
        let mut ops = Vec::new();
        for id in ids {
            if self.session.doc.get(id).is_none() {
                continue;
            }
            let session = &mut self.session;
            let mut mint = || session.ids.mint_item();
            match mastik_core::prototype::pasted(&session.doc, &source, id, &copied, &mut mint) {
                Ok(list) => ops.push(Operation::SetReactions {
                    id,
                    reactions: list,
                }),
                Err(why) => {
                    // The layer named as everywhere, masked in private mode.
                    let name = crate::private::layer(&self.session.doc, id).into_owned();
                    self.session
                        .info(format!("Not pasted: {}", why.worded(&name)));
                    return;
                }
            }
        }
        if ops.is_empty() {
            return;
        }
        self.session
            .name_step("Paste interactions", icon::INTERACTION);
        self.commit_edit(Transaction(ops));
    }

    /// The *Interactions* card: one block per reaction, its trigger at its head
    /// and its actions in order under it.
    pub(super) fn interactions_card(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let reactions = self
            .session
            .doc
            .get(id)
            .map(|n| n.reactions().to_vec())
            .unwrap_or_default();
        let source = self.source_list(id, |n| n.reactions());
        let mut next: Option<(Vec<Keyed<Reaction>>, &'static str, &'static str)> = None;
        let mut restore: Option<Vec<Keyed<Reaction>>> = None;
        let mut reset_one: Option<ItemId> = None;
        let add = self.panel(
            ui,
            Card::Interactions,
            Some(ui::HeadAction::new(icon::PLUS, "Add an interaction")),
            |app, ui| {
                let ghosts = source
                    .as_deref()
                    .map(|s| mastik_core::reset::removed_items(s, &reactions))
                    .unwrap_or_default();
                if reactions.is_empty() && ghosts.is_empty() {
                    ui::empty_note(
                        ui,
                        "Drag a dot on the layer's edge onto a frame, or add an interaction with +",
                    );
                }
                if reactions.iter().any(|r| !r.actions.is_empty()) {
                    app.interactions_head(ui, id, &reactions);
                }
                let states = source
                    .as_ref()
                    .map(|s| mastik_core::reset::item_states(s, &reactions));
                for (i, r) in reactions.iter().enumerate() {
                    // A second gap between one interaction's actions and the next
                    // one's trigger, as between two strokes.
                    if i > 0 {
                        ui.add_space(ui::CARD_ROW_GAP);
                    }
                    let state = states.as_ref().map(|s| s[i]);
                    let top = ui.cursor().top();
                    let out = app.reaction_block(ui, id, &reactions, r, state);
                    let block = egui::Rect::from_x_y_ranges(
                        ui.max_rect().x_range(),
                        top..=ui.min_rect().bottom(),
                    );
                    // Marked only among several: with one there is nothing to
                    // tell it from.
                    if reactions.len() > 1 && app.picked_block(id) == Some(r.id) {
                        ui::paint_quiet_ring(
                            ui.painter(),
                            block.expand(BLOCK_RING_GAP),
                            ui::BUTTON_R,
                        );
                    }
                    if let Some(o) = out.write {
                        next = Some(o);
                    }
                    if out.reset {
                        reset_one = Some(r.id);
                    }
                }
                for gone in ghosts {
                    let label = trigger_label(&app.session.doc, id, &gone.trigger);
                    let lead = super::component::GhostLead::Glyph(icon::INTERACTION);
                    match super::component::ghost_row(ui, lead, &label) {
                        Some(ui::ResetOrPush::Reset) => {
                            restore = source.clone();
                        }
                        Some(ui::ResetOrPush::Push) => {
                            let list = Operation::SetReactions {
                                id,
                                reactions: Vec::new(),
                            };
                            app.push_item_removal(id, &list, gone.id);
                        }
                        None => {}
                    }
                }
            },
        );
        // A drag whose list this card no longer draws lands nothing and ends at
        // the release, so it cannot stay in flight.
        if self.in_flight.action_drag.is_some() && !ui.input(|i| i.pointer.primary_down()) {
            self.in_flight.action_drag = None;
        }
        if add {
            let mut list = reactions.clone();
            list.push(Keyed::new(
                self.session.ids.mint_item(),
                Reaction {
                    trigger: Trigger::Click,
                    actions: Vec::new(),
                },
            ));
            self.write_reactions(id, list, "Add interaction", icon::INTERACTION);
            return;
        }
        if let (Some(item), Some(src)) = (reset_one, source.as_deref()) {
            let list = mastik_core::reset::reset_item(src, &reactions, item);
            self.session.name_step("Interactions", icon::INTERACTION);
            self.commit_reset(Transaction(vec![Operation::SetReactions {
                id,
                reactions: list,
            }]));
            return;
        }
        if let Some(list) = restore {
            self.session.name_step("Interactions", icon::INTERACTION);
            self.commit_edit(Transaction(vec![Operation::SetReactions {
                id,
                reactions: list,
            }]));
            return;
        }
        match next {
            Some((list, label, glyph)) => self.write_reactions(id, list, label, glyph),
            // A copy prepared this frame with no edit to carry it is dropped.
            None => self.proto.script_in = None,
        }
    }

    /// The Interactions card's drawing and its readout: the layer on its
    /// screen, a link to each place it leads, the picked block's lit, and the
    /// actions with no place to go counted.
    pub(super) fn interactions_head(
        &self,
        ui: &mut egui::Ui,
        id: NodeId,
        reactions: &[Keyed<Reaction>],
    ) {
        let doc = &self.session.doc;
        let leads = leads_of(doc, id, reactions, self.picked_block(id));
        if leads.is_empty() {
            return;
        }
        let screen = screen_of(doc, id);
        let source = screen.map_or_else(|| "This screen".into(), |s| name(doc, s));
        // The layer's box in its screen, 0 to 1 each way; a screen's own
        // interactions draw it as a bar along its foot.
        let unit = egui::Rect::from_min_max(egui::pos2(0.15, 0.78), egui::pos2(0.85, 0.88));
        let layer = screen
            .filter(|s| *s != id)
            .and_then(|s| self.world_bounds(s).zip(self.world_bounds(id)))
            .map_or(unit, |(s, l)| {
                let u =
                    |x: f64, lo: f64, span: f64| ((x - lo) / span.max(1.0)).clamp(0.0, 1.0) as f32;
                egui::Rect::from_min_max(
                    egui::pos2(u(l.x0, s.x0, s.width()), u(l.y0, s.y0, s.height())),
                    egui::pos2(u(l.x1, s.x0, s.width()), u(l.y1, s.y0, s.height())),
                )
            });
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, pic::PICTURE_H), egui::Sense::hover());
        pic::paint_interactions(&ui.painter_at(rect), rect, &source, layer, &leads);
        let sentence = pic::interactions_sentence(&name(doc, id), &leads);
        ui::readout_line(ui, w, ui::READOUT_H, &sentence);
    }

    /// One reaction's block: its trigger's row, then its actions.
    pub(super) fn reaction_block(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        all: &[Keyed<Reaction>],
        r: &Keyed<Reaction>,
        state: Option<mastik_core::reset::ItemState>,
    ) -> BlockOut {
        let mut out = BlockOut::default();
        let with = |f: &dyn Fn(&mut Reaction)| -> Vec<Keyed<Reaction>> {
            all.iter()
                .map(|k| match k.id == r.id {
                    true => k.map(|v| {
                        let mut v = v.clone();
                        f(&mut v);
                        v
                    }),
                    false => k.clone(),
                })
                .collect()
        };
        let h = ui::CONTROL_H;
        let capturing = self.proto.capture == Some((id, r.id));
        let mut add_place: Option<(Place, ActionKind)> = None;
        // --- the head: trigger, `+`, `⋯` ------------------------------------
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL;
            let slot = match state {
                Some(_) => super::component::ITEM_SLOT_W + COL,
                None => 0.0,
            };
            let w = ui.available_width() - 2.0 * (h + COL) - slot;
            if capturing {
                if let Some(t) = self.key_capture(ui, w) {
                    out.write = Some((
                        with(&|v: &mut Reaction| v.trigger = t.clone()),
                        "Change trigger",
                        icon::INTERACTION,
                    ));
                }
            } else if let Some(t) = self.trigger_combo(ui, id, r, w) {
                match t {
                    TriggerPick::Set(t) => {
                        // A script refused under the new trigger goes with it.
                        let keeps = t.is_a_persons_act() || !runs_a_script(r.actions.iter());
                        if keeps {
                            out.write = Some((
                                with(&|v: &mut Reaction| v.trigger = t.clone()),
                                "Change trigger",
                                icon::INTERACTION,
                            ));
                        } else {
                            self.session.info(
                                "A script runs only when someone acts: remove Run script first",
                            );
                        }
                    }
                    TriggerPick::Key => self.proto.capture = Some((id, r.id)),
                }
            }
            let plus = ui::field_button(ui, icon::PLUS, h, FieldButton::Off)
                .on_hover_text("Add an action");
            if let Some(k) = self.add_action_menu(&plus, id, &r.trigger) {
                add_place = Some((Place::Top, k));
            }
            let more =
                ui::field_button(ui, icon::DOTS_THREE, h, FieldButton::Off).on_hover_text("More");
            let mut dup = false;
            let mut delete = false;
            egui::Popup::menu(&more)
                .align(egui::RectAlign::BOTTOM_END)
                .gap(ui::MENU_GAP)
                .show(|ui| {
                    ui::popup_rows(ui);
                    let w = ui::menu_width(ui.ctx(), ["Duplicate", "Remove"], true);
                    ui.set_width(w);
                    // The glyph the app's own Duplicate wears.
                    dup =
                        ui::menu_item(ui, icon::COPY_SIMPLE, "Duplicate", ui::MENU_ROW_H).clicked();
                    ui::menu_sep(ui);
                    delete = ui::menu_row(
                        ui,
                        ui::MenuRow::new(icon::TRASH, "Remove").danger(true),
                        ui::MENU_ROW_H,
                    )
                    .clicked();
                });
            if dup {
                let mut mint = || self.session.ids.mint_item();
                let copy = Reaction {
                    trigger: r.trigger.clone(),
                    actions: fresh_ids(&r.actions, &mut mint),
                };
                let at = all
                    .iter()
                    .position(|k| k.id == r.id)
                    .map_or(all.len(), |i| i + 1);
                let mut list = all.to_vec();
                list.insert(at, Keyed::new(mint(), copy));
                out.write = Some((list, "Duplicate interaction", icon::INTERACTION));
            }
            if delete {
                let list = all.iter().filter(|k| k.id != r.id).cloned().collect();
                out.write = Some((list, "Remove interaction", icon::INTERACTION));
            }
            if let Some(state) = state {
                let hot = ui.rect_contains_pointer(ui.min_rect());
                match super::component::item_slot_menu(ui, state, hot) {
                    Some(ui::ResetOrPush::Reset | ui::ResetOrPush::Push) => out.reset = true,
                    None => {}
                }
            }
        });
        // --- what the trigger needs: a delay, a variable ----------------------
        match &r.trigger {
            Trigger::After { ms } => {
                let mut v = f64::from(*ms);
                let resp_id = ui.scope_id().with(("after", r.id));
                let held = self
                    .proto
                    .scrub
                    .filter(|(i, _)| *i == resp_id)
                    .map(|(_, v)| v);
                if let Some(x) = held {
                    v = x;
                }
                let resp = ui::value_field_suffixed(
                    ui,
                    egui::vec2(ui.available_width(), h),
                    Prefix::Label("Delay"),
                    Some(ui::Suffix {
                        text: "ms",
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut v,
                    Scrub::whole(10.0).range(0.0..=600_000.0),
                    |d| d.custom_formatter(ui::number(0)),
                )
                .0
                .on_hover_text("How long after the frame opens the actions run");
                let ms_new = v.round().clamp(0.0, 600_000.0) as u32;
                let tx = match ms_new != *ms {
                    true => Transaction(vec![Operation::SetReactions {
                        id,
                        reactions: with(&|x: &mut Reaction| {
                            x.trigger = Trigger::After { ms: ms_new }
                        }),
                    }]),
                    false => Transaction::default(),
                };
                self.proto_valve(resp_id, v, &resp, "Change trigger", icon::INTERACTION, tx);
            }
            Trigger::LongPress { ms } => {
                let mut v = f64::from(*ms);
                let resp_id = ui.scope_id().with(("hold", r.id));
                if let Some(x) = self.proto.scrub.filter(|(i, _)| *i == resp_id) {
                    v = x.1;
                }
                let resp = ui::value_field_suffixed(
                    ui,
                    egui::vec2(ui.available_width(), h),
                    Prefix::Label("Hold"),
                    Some(ui::Suffix {
                        text: "ms",
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut v,
                    Scrub::whole(10.0).range(100.0..=10_000.0),
                    |d| d.custom_formatter(ui::number(0)),
                )
                .0
                .on_hover_text("How long the pointer is held down before the actions run");
                let ms_new = v.round().clamp(100.0, 10_000.0) as u32;
                let tx = match ms_new != *ms {
                    true => Transaction(vec![Operation::SetReactions {
                        id,
                        reactions: with(&|x: &mut Reaction| {
                            x.trigger = Trigger::LongPress { ms: ms_new }
                        }),
                    }]),
                    false => Transaction::default(),
                };
                self.proto_valve(resp_id, v, &resp, "Change trigger", icon::INTERACTION, tx);
            }
            Trigger::Drop { at } => {
                let at = *at;
                let follow = self
                    .session
                    .doc
                    .get(id)
                    .and_then(|n| n.play().follow.clone());
                // Only a layer that snaps rests at a point it can be told by.
                let snaps = follow.as_ref().is_some_and(|f| f.release == Release::Snaps);
                let mut options = vec![(DropAt::Anywhere, "Anywhere".to_string())];
                if snaps {
                    options.push((DropAt::Drawn, drawn_point(&self.session.doc, id)));
                    for p in follow.iter().flat_map(|f| &f.points) {
                        options.push((DropAt::Point(p.id), p.value.name.clone()));
                    }
                }
                // Named as the head names it, offered or not.
                let shown = match at {
                    DropAt::Anywhere => "Anywhere".to_string(),
                    DropAt::Drawn => drawn_point(&self.session.doc, id),
                    DropAt::Point(p) => drag_point(&self.session.doc, id, p)
                        .unwrap_or_else(|| "Missing snap point".into()),
                };
                let mut pick = None;
                // Bare, as a trigger's other choices are: the glyph says a point.
                let w = ui.available_width();
                let face = ui::glyph_and_text(icon::CROSSHAIR_SIMPLE, &shown);
                ui::fitted_combo(ui, ("drop-at", r.id), w, face, &shown, |ui| {
                    ui::menu_rows(ui);
                    for (o, n) in &options {
                        let row = ui::MenuRow::new("", n).selected(*o == at);
                        if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && *o != at {
                            pick = Some(*o);
                        }
                    }
                })
                .response
                .on_hover_text("Where it is let go for the actions to run");
                if let Some(at) = pick {
                    out.write = Some((
                        with(&|x: &mut Reaction| x.trigger = Trigger::Drop { at }),
                        "Change trigger",
                        icon::INTERACTION,
                    ));
                }
            }
            Trigger::Swipe { side } => {
                let cur = SIDES.iter().position(|(s, _)| s == side).unwrap_or(0);
                let pick = ui::segmented_tipped(
                    ui,
                    ui.available_width(),
                    ui::SEGMENT_CELL_H,
                    SIDES.len(),
                    cur,
                    |_| true,
                    |_| "The side the swipe goes toward",
                    |p, i, r, on| ui::segment_label(p, r, SIDES[i].1, on),
                );
                if let Some(i) = pick.filter(|i| *i != cur) {
                    let side = SIDES[i].0;
                    out.write = Some((
                        with(&|x: &mut Reaction| x.trigger = Trigger::Swipe { side }),
                        "Change trigger",
                        icon::INTERACTION,
                    ));
                }
            }
            Trigger::ScrollPast { frame, at, going } => {
                let (frame, at, going) = (*frame, *at, *going);
                let w = ui.available_width();
                let options = scrolling_frames(&self.session.doc, id);
                let shown = mastik_core::prototype::resolve_target(&self.session.doc, id, frame);
                let doc = &self.session.doc;
                if let Some(f) = layer_combo(
                    ui,
                    doc,
                    ("past-frame", r.id),
                    Some(icon::FRAME),
                    shown,
                    &options,
                    w,
                ) {
                    out.write = Some((
                        with(&|x: &mut Reaction| {
                            x.trigger = Trigger::ScrollPast {
                                frame: f,
                                at,
                                going,
                            }
                        }),
                        "Change trigger",
                        icon::INTERACTION,
                    ));
                }
                let mut v = at;
                let resp_id = ui.scope_id().with(("past", r.id));
                if let Some(x) = self.proto.scrub.filter(|(i, _)| *i == resp_id) {
                    v = x.1;
                }
                let resp = ui::value_field_suffixed(
                    ui,
                    egui::vec2(w, h),
                    Prefix::Label("Past"),
                    Some(ui::Suffix {
                        text: "px",
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut v,
                    Scrub::whole(1.0).range(0.0..=100_000.0),
                    |d| d.custom_formatter(ui::number(0)),
                )
                .0
                .on_hover_text("How far the frame has scrolled into its content");
                let at_new = v.round().clamp(0.0, 100_000.0);
                let tx = match at_new != at {
                    true => Transaction(vec![Operation::SetReactions {
                        id,
                        reactions: with(&|x: &mut Reaction| {
                            x.trigger = Trigger::ScrollPast {
                                frame,
                                at: at_new,
                                going,
                            }
                        }),
                    }]),
                    false => Transaction::default(),
                };
                self.proto_valve(resp_id, v, &resp, "Change trigger", icon::INTERACTION, tx);
                let words = match sideways(&self.session.doc, shown) {
                    true => ["Right", "Left", "Either"],
                    false => ["Down", "Up", "Either"],
                };
                let goings = [Going::Forward, Going::Back, Going::Either];
                let cur = goings.iter().position(|g| *g == going).unwrap_or(0);
                let pick = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    3,
                    cur,
                    |_| true,
                    |i| match i {
                        0 => "When it scrolls into the content past the point",
                        1 => "When it scrolls back past the point",
                        _ => "Each time it crosses the point",
                    },
                    |p, i, r, on| ui::segment_label(p, r, words[i], on),
                );
                if let Some(i) = pick.filter(|i| *i != cur) {
                    let going = goings[i];
                    out.write = Some((
                        with(&|x: &mut Reaction| {
                            x.trigger = Trigger::ScrollPast { frame, at, going }
                        }),
                        "Change trigger",
                        icon::INTERACTION,
                    ));
                }
            }
            Trigger::VariableChanges { var } => {
                if let Some(v) = self.variable_combo(ui, ("when-var", r.id), Some(*var), None, None)
                {
                    out.write = Some((
                        with(&|x: &mut Reaction| x.trigger = Trigger::VariableChanges { var: v }),
                        "Change trigger",
                        icon::BRACKETS_CURLY,
                    ));
                }
            }
            Trigger::TableChanges { table } => {
                let w = ui.available_width();
                let doc = &self.session.doc;
                if let Some(t) = row_table_combo(ui, doc, ("when-table", r.id), *table, w) {
                    out.write = Some((
                        with(&|x: &mut Reaction| x.trigger = Trigger::TableChanges { table: t }),
                        "Change trigger",
                        icon::TABLE,
                    ));
                }
            }
            _ => {}
        }
        // --- the actions, one step in under their trigger ---------------------
        let mut list_out = ListOut::default();
        self.action_rows(ui, id, r, &r.actions, NEST, &mut list_out);
        if let Some(place) = list_out.add {
            add_place = Some(place);
        }
        if let Some((place, kind)) = add_place {
            // A document with no script yet names one still to be picked from
            // the library in the popover that opens.
            let made = new_action(&self.session.doc, id, kind).or_else(|| {
                (kind == ActionKind::RunScript).then(|| Action::RunScript {
                    script: self.session.ids.mint_script(),
                })
            });
            match made {
                Some(a) => {
                    let item = self.session.ids.mint_item();
                    let mut v = r.value.clone();
                    if let Some(list) = list_at(&mut v.actions, place) {
                        list.push(Keyed::new(item, a));
                        out.write = Some((
                            with(&|x: &mut Reaction| *x = v.clone()),
                            "Add action",
                            kind.glyph(),
                        ));
                        // *Back* has nothing to set, so none opens as it is added;
                        // a click on its row opens one.
                        if kind != ActionKind::Back {
                            self.popovers.action = Some(ActionAt {
                                node: id,
                                reaction: r.id,
                                action: item,
                            });
                        }
                    }
                }
                None => self
                    .session
                    .info("Nothing in the document for that action to name"),
            }
        }
        if let Some((moved, to)) = list_out.reorder {
            let mut v = r.value.clone();
            if move_to(&mut v.actions, moved, to) {
                out.write = Some((
                    with(&|x: &mut Reaction| *x = v.clone()),
                    "Move action",
                    icon::INTERACTION,
                ));
            }
        }
        if let Some(gone) = list_out.remove {
            let mut v = r.value.clone();
            remove(&mut v.actions, gone);
            out.write = Some((
                with(&|x: &mut Reaction| *x = v.clone()),
                "Remove action",
                icon::INTERACTION,
            ));
            if self.popovers.action.is_some_and(|o| o.action == gone) {
                self.popovers.action = None;
            }
        }
        if let (Some(head), Some(open)) = (list_out.head, self.popovers.action)
            && open.node == id
            && open.reaction == r.id
            && let Some(edit) = self.action_popover(ui, &head, id, r, open.action)
        {
            out.write = Some((
                with(&|x: &mut Reaction| *x = edit.0.clone()),
                edit.1,
                edit.2,
            ));
        }
        out
    }

    /// The trigger's dropdown, the pointer's triggers first. *When the frame
    /// opens* is offered on a top-level frame only.
    pub(super) fn trigger_combo(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        r: &Keyed<Reaction>,
        w: f32,
    ) -> Option<TriggerPick> {
        let doc = &self.session.doc;
        let label = trigger_label(doc, id, &r.trigger);
        let a_screen = screen_of(doc, id) == Some(id);
        let first_var = doc.variables().iter().next().map(|v| v.id);
        let first_table = doc.data_sets().first().map(|d| d.id);
        let first_scroller = scrolling_frames(doc, id).first().copied();
        let mut pick = None;
        let current = r.trigger.clone();
        let face = ui::glyph_and_text(icon::INTERACTION, &label);
        // A row of the list wearing its gesture, dimmed with its reason where it
        // cannot apply.
        let row = |ui: &mut egui::Ui, g: Gesture, label: &str, on: bool, why: Option<&str>| {
            let mark = move |p: &egui::Painter, r: egui::Rect, ink: egui::Color32| {
                pic::paint_gesture(p, r, g, ink);
            };
            let r = ui::menu_row(
                ui,
                ui::MenuRow::new("", label)
                    .mark(&mark)
                    .selected(on)
                    .enabled(why.is_none()),
                ui::MENU_ROW_H,
            );
            match why {
                Some(w) => r.on_disabled_hover_text(w),
                None => r,
            }
        };
        ui::fitted_combo(ui, ("trigger", r.id), w, face, &label, |ui| {
            ui::menu_rows(ui);
            ui::menu_eyebrow(ui, "Pointer");
            for t in POINTER_TRIGGERS {
                let on = same_trigger_kind(&t, &current);
                // The menu names the gesture; its side is picked under the head.
                let label = match t {
                    Trigger::Swipe { .. } => "On swipe".into(),
                    _ => trigger_label(doc, id, &t),
                };
                if row(ui, Gesture::of(&t), &label, on, None).clicked() && !on {
                    pick = Some(TriggerPick::Set(t));
                }
            }
            let follows = doc.get(id).is_some_and(|n| n.play().follow.is_some());
            let on = matches!(current, Trigger::Drop { .. });
            let why = (!follows).then_some("Only a layer that follows the drag drops");
            if row(ui, Gesture::Drop, "On drop", on, why).clicked() && !on {
                pick = Some(TriggerPick::Set(Trigger::Drop {
                    at: DropAt::Anywhere,
                }));
            }
            ui::menu_sep(ui);
            ui::menu_eyebrow(ui, "Other");
            let on = matches!(current, Trigger::Key { .. });
            if row(ui, Gesture::Key, "Key…", on, None).clicked() {
                pick = Some(TriggerPick::Key);
            }
            let on = matches!(current, Trigger::After { .. });
            if row(ui, Gesture::After, "After delay", on, None).clicked() && !on {
                pick = Some(TriggerPick::Set(Trigger::After { ms: 1000 }));
            }
            let on = matches!(current, Trigger::VariableChanges { .. });
            let why = first_var
                .is_none()
                .then_some("This document has no variables");
            if row(ui, Gesture::Variable, "When a variable changes", on, why).clicked()
                && !on
                && let Some(var) = first_var
            {
                pick = Some(TriggerPick::Set(Trigger::VariableChanges { var }));
            }
            let on = matches!(current, Trigger::TableChanges { .. });
            let why = first_table.is_none().then_some(NO_TABLES);
            if row(ui, Gesture::Table, "When a table changes", on, why).clicked()
                && !on
                && let Some(table) = first_table
            {
                pick = Some(TriggerPick::Set(Trigger::TableChanges { table }));
            }
            let on = matches!(current, Trigger::ScrollPast { .. });
            let why = first_scroller.is_none().then_some("No frame here scrolls");
            if row(ui, Gesture::ScrollPast, "When scrolled past", on, why).clicked()
                && !on
                && let Some(frame) = first_scroller
            {
                pick = Some(TriggerPick::Set(Trigger::ScrollPast {
                    frame,
                    at: NEW_SCROLL_POINT,
                    going: Going::Forward,
                }));
            }
            let on = matches!(current, Trigger::FrameOpens);
            let why = (!a_screen).then_some("Only a frame opens");
            if row(ui, Gesture::FrameOpens, "When the frame opens", on, why).clicked() && !on {
                pick = Some(TriggerPick::Set(Trigger::FrameOpens));
            }
        });
        pick
    }

    /// The *Key…* field: the next plain or Shift-ed key pressed is the trigger.
    /// `Escape` gives up; a chord with Ctrl or Alt is refused, those staying the
    /// editor's while playing.
    pub(super) fn key_capture(&mut self, ui: &mut egui::Ui, w: f32) -> Option<Trigger> {
        let mut empty = String::new();
        let resp = ui::text_field(ui, egui::vec2(w, ui::CONTROL_H), &mut empty, "Press a key");
        if !resp.has_focus() && !resp.lost_focus() {
            resp.request_focus();
        }
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        // The field's own Enter ends its focus in the frame the key comes in,
        // so the key is read first: Enter is a trigger, a click away gives up.
        if resp.lost_focus() && !matches!(pressed, Some((egui::Key::Enter, _))) {
            self.proto.capture = None;
            return None;
        }
        let (key, mods) = pressed?;
        if key == egui::Key::Escape {
            self.proto.capture = None;
            return None;
        }
        if mods.ctrl || mods.alt || mods.command || mods.mac_cmd {
            self.session.info(
                "A key trigger takes a plain or Shift-ed key: Ctrl and Alt stay the editor's",
            );
            return None;
        }
        self.proto.capture = None;
        ui.memory_mut(|m| m.surrender_focus(resp.id));
        Some(Trigger::Key {
            key: key.name().to_string(),
            shift: mods.shift,
        })
    }

    /// The add-action menu under `button`: the kinds in their groups, each one the
    /// layer cannot take dimmed with its reason.
    pub(super) fn add_action_menu(
        &mut self,
        button: &egui::Response,
        id: NodeId,
        trigger: &Trigger,
    ) -> Option<ActionKind> {
        let doc = &self.session.doc;
        let mut picked = None;
        egui::Popup::menu(button)
            .align(egui::RectAlign::BOTTOM_END)
            .gap(ui::MENU_GAP)
            .show(|ui| {
                ui::popup_rows(ui);
                let labels = ActionKind::GROUPS
                    .iter()
                    .flat_map(|(_, kinds)| kinds.iter().map(|k| k.label()));
                ui.set_width(ui::menu_width(ui.ctx(), labels, true));
                // With no script of its own, the document can still copy one in
                // from the library in the action's popover.
                let library = doc.scripts().is_empty() && !self.library_script_names().is_empty();
                for (i, (group, kinds)) in ActionKind::GROUPS.iter().enumerate() {
                    if i > 0 {
                        ui::menu_sep(ui);
                    }
                    ui::menu_eyebrow(ui, group);
                    for kind in kinds.iter() {
                        let why = match action_refusal(doc, id, trigger, *kind) {
                            Some(_)
                                if library
                                    && *kind == ActionKind::RunScript
                                    && trigger.is_a_persons_act() =>
                            {
                                None
                            }
                            why => why,
                        };
                        let row = ui::menu_row(
                            ui,
                            ui::MenuRow::new(kind.glyph(), kind.label()).enabled(why.is_none()),
                            ui::MENU_ROW_H,
                        );
                        match why {
                            Some(why) => {
                                row.on_disabled_hover_text(why);
                            }
                            None if row.clicked() => picked = Some(*kind),
                            None => {}
                        }
                    }
                }
            });
        picked
    }

    /// A list of actions, each a row, a conditional's branches nested under it.
    /// A row dragged by its grip is carried under the pointer with its branches
    /// while the others make room where it would land, as an Effects row is; the
    /// release moves it, and a right-click or `Escape` (`cancel_gesture`) puts
    /// it back.
    pub(super) fn action_rows(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        r: &Keyed<Reaction>,
        list: &[Keyed<Action>],
        indent: f32,
        out: &mut ListOut,
    ) {
        let at = |action: ItemId| ActionAt {
            node: id,
            reaction: r.id,
            action,
        };
        let held = |d: &ActionDrag| {
            d.at.node == id
                && d.at.reaction == r.id
                && list.get(d.from).is_some_and(|k| k.id == d.at.action)
        };
        let n = list.len();
        // Advanced against last frame's slots, before the rows are laid out.
        let y = ui.ctx().input(|i| i.pointer.interact_pos()).map(|p| p.y);
        let moved = self
            .in_flight
            .action_drag
            .as_mut()
            .filter(|d| held(d))
            .map(|d| {
                if let Some(y) = y
                    && !d.slots.is_empty()
                {
                    d.to = paint::forward_landing(n, d.to.min(n - 1), d.slots.gap(y));
                }
                (d.from, d.to)
            });
        let carrying = moved.map(|(from, _)| from);
        let mut slots = paint::Slots::default();
        for index in paint::forward_order(n, moved) {
            let k = &list[index];
            let open = self.popovers.action == Some(at(k.id));
            let carried = carrying == Some(index);
            let (_, rect) = carried_unit(ui, carried, ("action", k.id), |ui| {
                let (row, resp) = self.action_row(ui, id, k, indent, open, n > 1);
                if row.grabbed {
                    self.in_flight.action_drag = Some(ActionDrag {
                        at: at(k.id),
                        from: index,
                        to: index,
                        slots: paint::Slots::default(),
                    });
                    // Its popover's `Area` would not follow the row.
                    self.popovers.action = None;
                }
                // A *Back* row opens its popover too: its note and the tile of
                // the way back, though it has nothing to set.
                if row.open {
                    self.popovers.action = (!open).then(|| at(k.id));
                }
                if row.remove {
                    out.remove = Some(k.id);
                }
                if open && !carried {
                    out.head = Some(resp);
                }
                if let Action::Conditional {
                    branches,
                    otherwise,
                } = &k.value
                {
                    for (i, b) in branches.iter().enumerate() {
                        let word = if i == 0 { "if" } else { "else if" };
                        let text = format!("{word} {}", expr_shown(&self.session.doc, &b.when));
                        if let Some(kind) =
                            self.branch_head(ui, id, &r.trigger, (k.id, i), &text, indent + NEST)
                        {
                            out.add = Some((Place::Branch(k.id, i), kind));
                        }
                        self.action_rows(ui, id, r, &b.actions, indent + NEST, out);
                    }
                    if let Some(kind) = self.branch_head(
                        ui,
                        id,
                        &r.trigger,
                        (k.id, usize::MAX),
                        "else",
                        indent + NEST,
                    ) {
                        out.add = Some((Place::Otherwise(k.id), kind));
                    }
                    self.action_rows(ui, id, r, otherwise, indent + NEST, out);
                }
            });
            slots.push(rect.top(), rect.bottom());
        }
        // The carried row's list keeps its slots for next frame, and its release
        // is read from the pointer: a carried row's responses are empty.
        let Some(d) = self.in_flight.action_drag.as_mut().filter(|d| held(d)) else {
            return;
        };
        d.slots = slots;
        if ui.ctx().input(|i| i.pointer.primary_down()) {
            ui::carry_cursor(ui.ctx());
            return;
        }
        if let Some(d) = self.in_flight.action_drag.take()
            && d.to != d.from
        {
            out.reorder = Some((d.at.action, d.to));
        }
    }

    /// A branch's head under its conditional: its words, and a `+` adding an
    /// action to that branch.
    pub(super) fn branch_head(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        trigger: &Trigger,
        salt: (ItemId, usize),
        text: &str,
        indent: f32,
    ) -> Option<ActionKind> {
        let mut picked = None;
        // A head is a caption over the rows it heads, not a row of its own: one
        // line tall, the rows' gap tucked in on both sides, its `+` reaching
        // past the line to the close button's box.
        let h = BRANCH_HEAD_H;
        let reach = ((ui::CLOSE_BUTTON_W - h) / 2.0) as i8;
        ui.add_space(-BRANCH_TUCK);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL;
            ui.add_space(indent);
            let w = ui.available_width() - h - COL;
            ui.allocate_ui_with_layout(
                egui::vec2(w, h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .family(egui::FontFamily::Monospace)
                                .size(ui::CAPTION_PT)
                                .color(color::accent_300()),
                        )
                        .truncate(),
                    );
                },
            );
            let plus = ui
                .push_id(salt, |ui| {
                    ui::icon_button_padded(
                        ui,
                        icon::PLUS,
                        egui::Vec2::splat(h),
                        ui::CLOSE_GLYPH_PT,
                        false,
                        true,
                        egui::Margin::same(reach),
                    )
                })
                .inner
                .on_hover_text("Add an action to this branch");
            picked = self.add_action_menu(&plus, id, trigger);
        });
        ui.add_space(-BRANCH_TUCK);
        picked
    }

    /// One action's row: its glyph, its verb, its target in accent ink (red and
    /// marked when it is gone), its timing as a chip, and `×`. A click opens its
    /// popover.
    pub(super) fn action_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        k: &Keyed<Action>,
        indent: f32,
        open: bool,
        reorderable: bool,
    ) -> (RowOut, egui::Response) {
        let doc = &self.session.doc;
        let kind = ActionKind::of(&k.value);
        let (target, missing) = target_words(doc, id, &k.value);
        let chip = transition_of(&k.value).map(|t| transition_chip(&t));
        let verb = match &k.value {
            Action::SetVariable { .. } | Action::SetMode { .. } => "Set",
            Action::Conditional { .. } => "If",
            _ => kind.label(),
        };
        // A variable set wears its name as a capsule, as a bound field does,
        // and nothing after it: a value rarely fits, and the popover shows it.
        let (capsule, target) = match &k.value {
            Action::SetVariable { var, .. } if missing.is_none() => {
                match doc.variables().get(*var) {
                    Some(v) => (Some(v.name.clone()), String::new()),
                    None => (None, target),
                }
            }
            _ => (None, target),
        };
        let mut out = RowOut::default();
        let resp = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL;
                ui.add_space(indent);
                let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
                // The grip and × sit over the row's press and keep their own.
                // Laid out as an Effects row is: its gap, glyph and label sizes.
                let (_, resp) = ui::field_row_pressable(ui, size, open, true, |ui, _| {
                    ui.spacing_mut().item_spacing.x = ui::LIST_ROW_GAP;
                    let g = ui::grip(ui, reorderable, size.y);
                    out.grabbed = g.drag_started();
                    let ink = match missing {
                        Some(_) => color::error(),
                        None => theme::text::muted(),
                    };
                    let glyph = if missing.is_some() {
                        icon::WARNING
                    } else {
                        kind.glyph()
                    };
                    ui.label(theme::icon_text(glyph, ui::CONTROL_GLYPH_PT, ink));
                    let verb =
                        egui::RichText::new(verb)
                            .size(ui::CONTROL_PT)
                            .color(match missing {
                                Some(_) => color::error(),
                                None => theme::text::strong(),
                            });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::icon_button(
                            ui,
                            icon::X,
                            ui::CLOSE_BUTTON_W,
                            ui::CLOSE_GLYPH_PT,
                            false,
                            true,
                        )
                        .on_hover_text("Remove this action")
                        .clicked()
                        {
                            out.remove = true;
                        }
                        // The timing as a faint note, as a menu row's accelerator.
                        // On the target's baseline, as the verb is.
                        if let Some(chip) = chip {
                            let chip = egui::RichText::new(chip)
                                .size(ui::CAPTION_PT)
                                .color(theme::text::faint());
                            ui::baseline_label(ui, chip, ui::SMALL_PT, false);
                        }
                        let ink = match missing {
                            Some(_) => color::error(),
                            None => color::accent_200(),
                        };
                        // The verb and the target share what the timing and ×
                        // leave, the verb first; each is cut rather than run
                        // under the timing.
                        let room = ui.available_width();
                        let layout = egui::Layout::left_to_right(egui::Align::Center);
                        ui.with_layout(layout, |ui| {
                            let verb_w = laid_width(ui, verb.clone());
                            let h = ui.available_height();
                            ui.allocate_ui_with_layout(
                                egui::vec2(verb_w.min(room), h),
                                layout,
                                |ui| ui::baseline_label(ui, verb, ui::SMALL_PT, true),
                            );
                            if let Some(name) = &capsule {
                                let max = (ui.available_width() * 0.6).max(24.0);
                                let w = super::binding::capsule_width(ui, name, max);
                                let (r, _) = ui.allocate_exact_size(
                                    egui::vec2(w, ui.available_height()),
                                    egui::Sense::hover(),
                                );
                                super::binding::capsule(ui, r.left_center(), name, max);
                            }
                            row_target(ui, &target, ink);
                        });
                    });
                });
                let tip = match missing {
                    Some(gone) => format!(
                        "{gone}: skipped while playing. Pick another target, or undo the delete"
                    ),
                    None if kind == ActionKind::Back => BACK_NOTE.to_string(),
                    None => format!("Edit {}", kind.label().to_lowercase()),
                };
                let resp = resp.on_hover_text(tip);
                if resp.clicked() {
                    out.open = true;
                }
                resp
            })
            .inner;
        (out, resp)
    }

    /// An action's popover, beside its row in the popover lane: what it names,
    /// then its transition. Answers the reaction rewritten, with the step's name.
    pub(super) fn action_popover(
        &mut self,
        ui: &mut egui::Ui,
        head: &egui::Response,
        id: NodeId,
        r: &Keyed<Reaction>,
        action: ItemId,
    ) -> Option<(Reaction, &'static str, &'static str)> {
        let k = find(&r.actions, action)?.clone();
        let ctx = ui.ctx().clone();
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let anchor = Self::popover_anchor(&ctx, head.rect, POP_W);
        let mut close = false;
        let mut edit: Option<(Action, &'static str, &'static str)> = None;
        let kind = ActionKind::of(&k.value);
        let menu = egui::Area::new(egui::Id::unique(("proto-action", action)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    let inner = ui::menu_inner_w(POP_W, ui::POPOVER_PAD);
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = ui::POPOVER_SECTION_GAP;
                    // --- head: the verb, moves, close ---------------------------
                    if ui::popover_head_glyph(ui, Some(kind.glyph()), kind.label()) {
                        close = true;
                    }
                    if let Some(e) = self.action_fields(ui, id, &r.trigger, &k, inner) {
                        edit = Some(e);
                    }
                    // Back has no transition of its own: it plays the way here
                    // backwards, drawn still.
                    if matches!(k.value, Action::Back) {
                        let (picture, t) = back_picture(&self.session.doc, id);
                        if t.kind != TransitionKind::Instant {
                            ui::card_rule(ui);
                            action_tile(ui, None, &picture, t, inner);
                        }
                    }
                    if let Some(t) = transition_of(&k.value) {
                        ui::card_rule(ui);
                        let picture = action_picture(&self.session.doc, id, &k.value);
                        let fields =
                            self.transition_fields(ui, ("tr", action), t, inner, picture.as_ref());
                        if let Some(t2) = fields {
                            edit = Some((
                                with_transition(&k.value, t2),
                                "Set transition",
                                icon::INTERACTION,
                            ));
                        }
                    }
                });
            })
            .response;
        // Its rows come and go (*Darken behind it*, *Manual*, a kind's timing).
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        let press_away = super::press_began_away(&ctx, menu.layer_id.id, menu.rect, head.rect);
        let opening_click = std::mem::take(&mut self.proto.opened_on_canvas);
        if close
            || (!opening_click
                && super::dismissed_by_click(super::ClickAway {
                    clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
                    over_overlay,
                    on_menu: menu.contains_pointer(),
                    on_head: head.contains_pointer(),
                    // The overlay's ghost on the canvas is this popover's to move.
                    on_picker: ctx.pointer_latest_pos().is_some_and(|p| self.ghost_at(p)),
                    in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
                    press_away,
                }))
        {
            self.popovers.action = None;
        } else if ui::popover_escaped(&ctx) {
            // Closed after the body: its fields read the same press as given up.
            self.popovers.action = None;
        } else {
            ui::keep_popover_escape(&ctx);
        }
        let mut v = r.value.clone();
        let (a, label, glyph) = edit?;
        find_mut(&mut v.actions, action)?.value = a;
        Some((v, label, glyph))
    }

    /// The fields of the action `k`, its transition aside. Answers the action
    /// rewritten and the step's name.
    pub(super) fn action_fields(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        trigger: &Trigger,
        k: &Keyed<Action>,
        w: f32,
    ) -> Option<(Action, &'static str, &'static str)> {
        let doc = &self.session.doc;
        let h = ui::CONTROL_H;
        let mut out = None;
        match &k.value {
            Action::Navigate {
                to,
                transition,
                keep_scroll,
            } => {
                if let Some(t) = frame_combo(ui, doc, ("to", k.id), *to, id, w) {
                    out = Some((
                        Action::Navigate {
                            to: t,
                            transition: *transition,
                            keep_scroll: *keep_scroll,
                        },
                        "Change action",
                        icon::ARROW_RIGHT,
                    ));
                }
                if ui::switch_row(ui, "Keep scroll position", *keep_scroll)
                    .on_hover_text("Open the frame scrolled where it was last left, not at its top")
                    .clicked()
                {
                    out = Some((
                        Action::Navigate {
                            to: *to,
                            transition: *transition,
                            keep_scroll: !*keep_scroll,
                        },
                        "Change action",
                        icon::ARROW_RIGHT,
                    ));
                }
            }
            Action::OpenOverlay {
                overlay,
                settings,
                transition,
            }
            | Action::SwapOverlay {
                overlay,
                settings,
                transition,
            } => {
                let swap = matches!(k.value, Action::SwapOverlay { .. });
                let make = |overlay: NodeId, settings: OverlaySettings| match swap {
                    true => Action::SwapOverlay {
                        overlay,
                        settings,
                        transition: *transition,
                    },
                    false => Action::OpenOverlay {
                        overlay,
                        settings,
                        transition: *transition,
                    },
                };
                let glyph = ActionKind::of(&k.value).glyph();
                if let Some(t) = frame_combo(ui, doc, ("to", k.id), *overlay, id, w) {
                    out = Some((make(t, *settings), "Change action", glyph));
                }
                if let Some(s) = self.overlay_fields(ui, id, k.id, *settings, w) {
                    out = Some((make(*overlay, s), "Overlay", glyph));
                }
            }
            Action::ScrollTo { layer, transition } => {
                let options: Vec<NodeId> = screen_of(doc, id)
                    .map(|s| pickable_under(doc, s))
                    .unwrap_or_default();
                // On a copy the stored target is the source's layer: tick the
                // copy's, as the row's words name it.
                let current = mastik_core::prototype::resolve_target(doc, id, *layer);
                if let Some(t) = layer_combo(ui, doc, ("scroll", k.id), None, current, &options, w)
                {
                    out = Some((
                        Action::ScrollTo {
                            layer: t,
                            transition: *transition,
                        },
                        "Change action",
                        icon::ARROW_LINE_DOWN,
                    ));
                }
            }
            Action::ChangeState {
                instance,
                to,
                transition,
            } => {
                let inst = mastik_core::prototype::resolve_target(doc, id, *instance);
                let options = states_of(doc, inst);
                // The instance switched, at the face's right end where it fits.
                let whose = doc.get(inst).map(|_| name(doc, inst));
                let (pick, noted) = layer_combo_noted(
                    ui,
                    doc,
                    ("state", k.id),
                    Some(icon::CHANGE_STATE),
                    *to,
                    &options,
                    w,
                    whose.as_deref(),
                );
                if let Some(t) = pick {
                    out = Some((
                        Action::ChangeState {
                            instance: *instance,
                            to: t,
                            transition: *transition,
                        },
                        "Change action",
                        icon::CHANGE_STATE,
                    ));
                }
                if let Some(n) = whose.filter(|_| !noted) {
                    ui::selection_note(ui, &format!("Switches “{n}”"));
                }
            }
            Action::SetMode { mode, scope } => {
                let (mode, scope) = (*mode, *scope);
                let cols = switchable_collections(doc);
                let col = cols.iter().find(|c| c.modes.iter().any(|m| m.0 == mode));
                let mut pick = None;
                ui::labelled(ui, "Collection", |ui| {
                    if let Some(c) = collection_combo(ui, doc, ("mode-col", k.id), w, &cols, col) {
                        // A new collection starts at the mode it does not read
                        // now, as a new action does.
                        let now = screen_of(doc, id).and_then(|s| doc.mode_of_at(s, c.owner));
                        pick = c.modes.iter().find(|m| Some(m.0) != now).map(|m| m.0);
                    }
                });
                let mode_name = col
                    .and_then(|c| c.modes.iter().find(|m| m.0 == mode))
                    .map_or("Missing mode".to_string(), |m| m.1.to_owned());
                ui::labelled(ui, "Mode", |ui| {
                    ui::fitted_combo(ui, ("mode-mode", k.id), w, &mode_name, &mode_name, |ui| {
                        ui::menu_rows(ui);
                        for (m, n) in col.map_or(&[][..], |c| &c.modes[..]) {
                            let on = *m == mode;
                            if ui.selectable_label(on, *n).clicked() && !on {
                                pick = Some(*m);
                            }
                        }
                    });
                });
                let mut scope_new = scope;
                ui::labelled(ui, "Where", |ui| {
                    let cur = usize::from(scope == ModeScope::Screen);
                    let got = ui::segmented_tipped(
                        ui,
                        w,
                        ui::SEGMENT_CELL_H,
                        2,
                        cur,
                        |_| true,
                        |i| match i {
                            0 => "On every page; a frame that sets its own mode keeps it",
                            _ => "On the screen shown, over the page's",
                        },
                        |p, i, r, on| ui::segment_label(p, r, ["Everywhere", "This screen"][i], on),
                    );
                    if let Some(i) = got.filter(|i| *i != cur) {
                        scope_new = [ModeScope::Everywhere, ModeScope::Screen][i];
                    }
                });
                if let Some(c) = col {
                    let by_width = match c.owner {
                        ModeOwner::Collection(id) => doc
                            .variables()
                            .collection(id)
                            .is_some_and(|x| x.breakpoints.is_some()),
                        ModeOwner::Kit(..) => false,
                    };
                    let note = match (by_width, scope_new) {
                        (true, _) => format!(
                            "{} picks its mode by width; setting it holds {mode_name} at any width",
                            c.name
                        ),
                        (false, ModeScope::Everywhere) => {
                            format!("Frames that set their own {} mode keep it", c.name)
                        }
                        (false, ModeScope::Screen) => String::new(),
                    };
                    if !note.is_empty() {
                        ui::selection_note(ui, &note);
                    }
                }
                if pick.is_some() || scope_new != scope {
                    out = Some((
                        Action::SetMode {
                            mode: pick.unwrap_or(mode),
                            scope: scope_new,
                        },
                        "Change action",
                        icon::MODE,
                    ));
                }
            }
            Action::SetVariable { var, change } => {
                let kind = doc.variables().get(*var).map(|v| v.kind);
                if let Some(v) = self.variable_combo(ui, ("set-var", k.id), Some(*var), None, None)
                {
                    let new_kind = self.session.doc.variables().get(v).map(|x| x.kind);
                    let change = repicked_change(*var, kind, v, new_kind, change);
                    // Answered, with the rows below still drawn this frame.
                    out = Some((
                        Action::SetVariable { var: v, change },
                        "Change action",
                        icon::BRACKETS_CURLY,
                    ));
                }
                let cur = match change {
                    VarChange::Set { .. } => 0,
                    VarChange::Increment { .. } => 1,
                    VarChange::Toggle => 2,
                };
                let enabled = |i: usize| match i {
                    1 => kind == Some(VarKind::Number),
                    2 => kind == Some(VarKind::Boolean),
                    _ => true,
                };
                let pick = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    3,
                    cur,
                    enabled,
                    |i| match i {
                        1 => "Add to a number variable",
                        2 => "Flip a boolean variable",
                        _ => "Set it to what an expression comes to",
                    },
                    |p, i, r, on| ui::segment_label(p, r, ["Set", "Increment", "Toggle"][i], on),
                );
                if let Some(i) = pick.filter(|i| *i != cur) {
                    let change = match i {
                        1 => VarChange::Increment { by: 1.0 },
                        2 => VarChange::Toggle,
                        _ => VarChange::Set { to: keeps(*var) },
                    };
                    out = Some((
                        Action::SetVariable { var: *var, change },
                        "Change action",
                        icon::BRACKETS_CURLY,
                    ));
                }
                match change {
                    VarChange::Set { to } => {
                        if let Some(e) = self.expr_field(
                            ui,
                            DraftKey::Expr(id, k.id, 0),
                            to,
                            w,
                            ExprWant::Kind(kind),
                            Reads::Tables(None),
                        ) {
                            out = Some((
                                Action::SetVariable {
                                    var: *var,
                                    change: VarChange::Set { to: e },
                                },
                                "Change action",
                                icon::BRACKETS_CURLY,
                            ));
                        }
                    }
                    VarChange::Increment { by } => {
                        let resp_id = ui.scope_id().with(("by", k.id));
                        let mut v = self
                            .proto
                            .scrub
                            .filter(|(i, _)| *i == resp_id)
                            .map_or(*by, |(_, v)| v);
                        let resp = ui::value_field(
                            ui,
                            egui::vec2(w, h),
                            Prefix::Label("By"),
                            &mut v,
                            Scrub::fine(0.5, 2),
                            |d| d.custom_formatter(ui::number(2)),
                        )
                        .on_hover_text("How much is added; a negative number takes away");
                        // The reaction is rewritten by the caller; here the valve holds the number.
                        let changed = (v - by).abs() > f64::EPSILON;
                        self.proto_hold(resp_id, v, &resp);
                        if changed
                            && !resp.dragged()
                            && !resp.has_focus()
                            && !escaped(&resp)
                            && !self.gesture_cancelled
                        {
                            out = Some((
                                Action::SetVariable {
                                    var: *var,
                                    change: VarChange::Increment { by: v },
                                },
                                "Change action",
                                icon::BRACKETS_CURLY,
                            ));
                        }
                    }
                    VarChange::Toggle => {}
                }
            }
            Action::Conditional {
                branches,
                otherwise,
            } => {
                let mut next_branches = branches.clone();
                let mut changed = false;
                let mut drop = None;
                for (i, b) in branches.iter().enumerate() {
                    let word = if i == 0 { "If" } else { "Else if" };
                    ui::labelled(ui, word, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = COL;
                            let fw = if branches.len() > 1 {
                                w - ui::CONTROL_H - COL
                            } else {
                                w
                            };
                            if let Some(e) = self.expr_field(
                                ui,
                                DraftKey::Branch(id, k.id, branch_mark(branches, i)),
                                &b.when,
                                fw,
                                ExprWant::Kind(Some(VarKind::Boolean)),
                                Reads::Tables(None),
                            ) {
                                next_branches[i].when = e;
                                changed = true;
                            }
                            if branches.len() > 1
                                && ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                                    .on_hover_text("Remove this branch")
                                    .clicked()
                            {
                                drop = Some(i);
                            }
                        })
                    });
                }
                if let Some(i) = drop {
                    next_branches.remove(i);
                    changed = true;
                }
                if crate::ui::label_button_fit(ui, "Add else if", FieldButton::Off)
                    .on_hover_text("Add a branch tried when the ones above are not")
                    .clicked()
                {
                    next_branches.push(Branch {
                        when: first_condition(&self.session.doc),
                        actions: Vec::new(),
                    });
                    changed = true;
                }
                if changed {
                    out = Some((
                        Action::Conditional {
                            branches: next_branches,
                            otherwise: otherwise.clone(),
                        },
                        "Change action",
                        icon::CONDITIONAL,
                    ));
                }
                ui::selection_note(
                    ui,
                    "Numbers take + - * /; text joins with +; and, or, not and comparisons test; type { for a variable",
                );
            }
            Action::OpenUrl { url } => {
                if let Some(u) = self.url_field(ui, id, k.id, url, w) {
                    out = Some((
                        Action::OpenUrl { url: u },
                        "Change action",
                        icon::ARROW_SQUARE_OUT,
                    ));
                }
            }
            Action::RunScript { script } => {
                let scripts: Vec<(mastik_core::script::ScriptId, String)> = doc
                    .scripts()
                    .iter()
                    .map(|s| (s.id, s.name.clone()))
                    .collect();
                let current = scripts
                    .iter()
                    .find(|(s, _)| s == script)
                    .map_or("Missing script".to_string(), |(_, n)| n.clone());
                let mut pick = None;
                let mut copy: Option<String> = None;
                let face = ui::glyph_and_text(icon::FILE_CODE, &current);
                let fly_at = ui.scope_id().with(("script-library", k.id));
                let shown = ui::fitted_combo(ui, ("script", k.id), w, face, &current, |ui| {
                    ui::menu_rows(ui);
                    let mut elsewhere = false;
                    for (s, n) in &scripts {
                        let row = ui.selectable_label(s == script, n);
                        elsewhere |= row.hovered();
                        if row.clicked() && s != script {
                            pick = Some(*s);
                        }
                    }
                    // Then a library script, copied in first so the export
                    // carries it.
                    if !scripts.is_empty() {
                        ui::menu_sep(ui);
                    }
                    let names = self.library_script_names();
                    let mut open = ui.ctx().data(|d| d.get_temp::<egui::Rect>(fly_at));
                    let row = ui::submenu_row(
                        ui,
                        ui::MenuRow::new(icon::FOLDER_SIMPLE, "Copy from library")
                            .enabled(!names.is_empty()),
                        open.is_some(),
                    );
                    match names.is_empty() {
                        true => {
                            row.on_disabled_hover_text("The script library is empty");
                            open = None;
                        }
                        false if row.hovered() || row.clicked() => open = Some(row.rect),
                        false => {}
                    }
                    if elsewhere {
                        open = None;
                    }
                    if let Some(at) = open {
                        let ctx = ui.ctx().clone();
                        // As wide as its longest name, not the menu it hangs from.
                        let inner = ui::menu_width(&ctx, names.iter().map(String::as_str), false);
                        let fw = inner + 2.0 * (ui::FLYOUT_PAD + ui::MENU_BORDER);
                        ui::flyout(fly_at.with("area"), at, fw).show(
                            &ctx,
                            (names.len(), 0),
                            |ui| {
                                ui::menu_rows(ui);
                                for n in &names {
                                    let row = ui::MenuRow::new("", n);
                                    if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                                        copy = Some(n.clone());
                                    }
                                }
                            },
                        );
                        if copy.is_some() {
                            open = None;
                            ui.close();
                        }
                    }
                    ui.ctx().data_mut(|d| match open {
                        Some(at) => {
                            d.insert_temp(fly_at, at);
                        }
                        None => d.remove::<egui::Rect>(fly_at),
                    });
                });
                if shown.inner.is_none() {
                    ui.ctx().data_mut(|d| d.remove::<egui::Rect>(fly_at));
                }
                if let Some(name) = copy
                    && let Some((s, add)) = self.copy_library_script(&name)
                    && s != *script
                {
                    self.proto.script_in = add;
                    pick = Some(s);
                }
                if let Some(s) = pick {
                    out = Some((
                        Action::RunScript { script: s },
                        "Change action",
                        icon::FILE_CODE,
                    ));
                }
                if !trigger.is_a_persons_act() {
                    ui::selection_note(ui, "A script runs only when someone acts");
                }
            }
            Action::Back => {
                ui::selection_note(ui, BACK_NOTE);
            }
            Action::CloseOverlay { .. } => {
                ui::selection_note(ui, "Closes the overlay on top");
            }
            Action::AddRow { .. } | Action::EditRow { .. } | Action::DeleteRow { .. } => {
                let glyph = ActionKind::of(&k.value).glyph();
                out = self
                    .row_action_fields(ui, id, k, w)
                    .map(|a| (a, "Change action", glyph));
            }
        }
        out
    }

    /// A row action's fields: its table; *Add row*'s place and one field per
    /// column, an empty one writing an empty cell; *Edit row*'s and *Delete
    /// row*'s row, and *Edit row*'s cells, only the columns it writes. Answers
    /// the action rewritten.
    pub(super) fn row_action_fields(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        k: &Keyed<Action>,
        w: f32,
    ) -> Option<Action> {
        let doc = &self.session.doc;
        let (table, at, row, cells) = match &k.value {
            Action::AddRow { table, at, cells } => (*table, Some(*at), None, Some(cells.clone())),
            Action::EditRow { table, row, cells } => {
                (*table, None, Some(row.clone()), Some(cells.clone()))
            }
            Action::DeleteRow { table, row } => (*table, None, Some(row.clone()), None),
            _ => return None,
        };
        let make = |table: DataSetId, row: Option<WhichRow>, cells: Vec<CellWrite>| match (at, row)
        {
            (Some(at), _) => Action::AddRow { table, at, cells },
            (None, Some(row)) if matches!(k.value, Action::EditRow { .. }) => {
                Action::EditRow { table, row, cells }
            }
            (None, row) => Action::DeleteRow {
                table,
                row: row.unwrap_or(WhichRow::Opened),
            },
        };
        let columns: Vec<(mastik_core::chart::ColumnId, String)> = doc
            .data_set(table)
            .map(|d| {
                d.table
                    .columns
                    .iter()
                    .map(|c| (c.id, c.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let table_name = doc
            .data_set(table)
            .map_or_else(|| "Missing table".to_string(), |d| d.name.clone());
        let in_list = in_list_over(doc, id, table);
        let mut next = None;
        ui::labelled(ui, "Table", |ui| {
            if let Some(t) = row_table_combo(ui, doc, ("row-table", k.id), table, w) {
                // Another table's columns are not these, and its list may not
                // hold this layer.
                let row = row.clone().map(|r| match r {
                    WhichRow::This if !in_list_over(doc, id, t) => WhichRow::Opened,
                    WhichRow::FirstWhere { .. } => WhichRow::Opened,
                    r => r,
                });
                next = Some(make(t, row, Vec::new()));
            }
        });
        if let Some(at) = at {
            ui::labelled(ui, "At", |ui| {
                let cur = usize::from(at == RowEnd::Start);
                let got = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    2,
                    cur,
                    |_| true,
                    |i| match i {
                        0 => "After the last row",
                        _ => "Before the first row",
                    },
                    |p, i, r, on| ui::segment_label(p, r, ["End", "Start"][i], on),
                );
                if let Some(i) = got.filter(|i| *i != cur) {
                    next = Some(Action::AddRow {
                        table,
                        at: [RowEnd::End, RowEnd::Start][i],
                        cells: cells.clone().unwrap_or_default(),
                    });
                }
            });
        }
        if let Some(row) = &row {
            let this_why =
                format!("This row: the interaction is not inside a list over {table_name}");
            ui::labelled(ui, "Row", |ui| {
                let face = row_short(row);
                ui::fitted_combo(ui, ("row-which", k.id), w, face, face, |ui| {
                    ui::menu_rows(ui);
                    let options = [
                        ("This row", "the list row tapped", WhichRow::This),
                        ("Opened row", "", WhichRow::Opened),
                        (
                            "First row where…",
                            "",
                            WhichRow::FirstWhere {
                                when: first_row_test(&columns),
                            },
                        ),
                    ];
                    for (label, note, pick) in options {
                        let on = std::mem::discriminant(row) == std::mem::discriminant(&pick);
                        let ok = pick != WhichRow::This || in_list;
                        let mut r = ui::MenuRow::new("", label).selected(on).enabled(ok);
                        if !note.is_empty() {
                            r = r.note(note);
                        }
                        let resp = ui::menu_row(ui, r, ui::MENU_ROW_H);
                        if !ok {
                            resp.on_disabled_hover_text(&this_why);
                        } else if resp.clicked() && !on {
                            next = Some(make(table, Some(pick), cells.clone().unwrap_or_default()));
                        }
                    }
                });
            });
            if *row == WhichRow::This && !in_list {
                ui::selection_note(ui, &this_why);
            }
            if let WhichRow::FirstWhere { when } = row {
                ui::labelled(ui, "Where", |ui| {
                    if let Some(e) = self.expr_field(
                        ui,
                        DraftKey::Expr(id, k.id, usize::MAX),
                        when,
                        w,
                        ExprWant::Kind(Some(VarKind::Boolean)),
                        Reads::Tables(Some(table)),
                    ) {
                        let row = WhichRow::FirstWhere { when: e };
                        next = Some(make(table, Some(row), cells.clone().unwrap_or_default()));
                    }
                });
                ui::selection_note(ui, "No row matches: the action is skipped");
            }
        }
        let Some(cells) = cells else {
            return next;
        };
        ui::card_rule(ui);
        let order = |c: &mut Vec<CellWrite>| {
            c.sort_by_key(|x| columns.iter().position(|(id, _)| *id == x.column));
        };
        if at.is_some() {
            // *Add row*: every column, an empty field an empty cell.
            for (col, name) in &columns {
                let now = cells
                    .iter()
                    .find(|c| c.column == *col)
                    .map_or_else(Expr::default, |c| c.to.clone());
                ui::labelled(ui, name, |ui| {
                    let key = DraftKey::Cell(id, k.id, *col);
                    let reads = Reads::Tables(None);
                    if let Some(e) = self.expr_field(ui, key, &now, w, ExprWant::OrEmpty, reads) {
                        let mut c: Vec<CellWrite> =
                            cells.iter().filter(|c| c.column != *col).cloned().collect();
                        if !e.0.trim().is_empty() {
                            c.push(CellWrite {
                                column: *col,
                                to: e,
                            });
                        }
                        order(&mut c);
                        next = Some(make(table, None, c));
                    }
                });
            }
            if columns.is_empty() {
                let said = match self.session.doc.data_set(table) {
                    None => "The table is missing",
                    Some(_) => "The table has no columns",
                };
                ui::selection_note(ui, said);
            }
            return next;
        }
        // *Edit row*: the columns it writes, each removable, then *Add column*.
        let row = row.unwrap_or(WhichRow::Opened);
        let fw = w - ui::CONTROL_H - COL;
        for (i, c) in cells.iter().enumerate() {
            let name = columns
                .iter()
                .find(|(id, _)| *id == c.column)
                .map_or("Missing column", |(_, n)| n.as_str());
            ui::labelled(ui, name, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL;
                    let key = DraftKey::Cell(id, k.id, c.column);
                    let want = ExprWant::Kind(None);
                    let reads = Reads::Tables(Some(table));
                    if let Some(e) = self.expr_field(ui, key, &c.to, fw, want, reads) {
                        let mut all = cells.clone();
                        all[i].to = e;
                        next = Some(make(table, Some(row.clone()), all));
                    }
                    if ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                        .on_hover_text("Leave this column as it is")
                        .clicked()
                    {
                        let mut all = cells.clone();
                        all.remove(i);
                        next = Some(make(table, Some(row.clone()), all));
                    }
                });
            });
        }
        let free = columns
            .iter()
            .find(|(id, _)| !cells.iter().any(|c| c.column == *id));
        let size = egui::vec2(w, ui::CONTROL_H);
        let resp = ui::disable_unless(ui, free.is_some(), |ui| {
            ui::action_button(ui, icon::PLUS, "Add column", FieldButton::Off, size)
        })
        .inner;
        let resp = match free {
            Some(_) => resp.on_hover_text("Write another of the row's cells"),
            None => resp.on_disabled_hover_text("The edit writes every column"),
        };
        if resp.clicked()
            && let Some((col, _)) = free
        {
            // It reads its own cell, so it changes nothing until typed over.
            let mut all = cells.clone();
            all.push(CellWrite {
                column: *col,
                to: Expr(format!("{{{}}}", Ref::Row(*col).wire())),
            });
            order(&mut all);
            next = Some(make(table, Some(row.clone()), all));
        }
        if cells.len() > 1 {
            ui::selection_note(
                ui,
                "Every cell is worked out from the row as it was before the edit",
            );
        }
        next
    }

    /// An overlay action's rows: where it shows, *Close on a click outside*,
    /// *Darken behind it* and, while darkened, the shade's colour and strength.
    /// *Manual* adds X and Y, measured from the layer that opens it; the frame is
    /// placed by dragging its ghost on the canvas, the fields being for the last
    /// point. Answers as [`Self::transition_fields`] does, but for the shade,
    /// which `node`'s colour slot commits itself.
    pub(super) fn overlay_fields(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        action: ItemId,
        o: OverlaySettings,
        w: f32,
    ) -> Option<OverlaySettings> {
        let mut out = None;
        let mut numbers: Vec<(egui::Response, egui::Id, f64, OverlaySettings)> = Vec::new();
        ui::labelled(ui, "Position", |ui| {
            let same = |a: &OverlayPosition, b: &OverlayPosition| {
                std::mem::discriminant(a) == std::mem::discriminant(b)
            };
            let label_of = |p: &OverlayPosition| {
                OVERLAY_POSITIONS
                    .iter()
                    .find(|(x, _)| same(x, p))
                    .map_or("Centre", |(_, l)| *l)
            };
            let manual = matches!(o.position, OverlayPosition::Manual { .. });
            let mut pick = None;
            // The place is picked from dots on a stand-in screen; *Manual* is a
            // choice of its own, placed on the canvas, since the tile is not to scale.
            let size = egui::vec2(w, pic::PICTURE_H);
            let dots = pic::PLACE_DOTS.map(|d| match d {
                None => ui::WellDot::Hidden,
                Some(p) if same(&p, &o.position) => ui::WellDot::Lit,
                Some(_) => ui::WellDot::Off,
            });
            let tips = pic::PLACE_DOTS.map(|d| d.map_or_else(String::new, |p| label_of(&p).into()));
            let placed = [pic::place_box(size, o.position)];
            let well = ui::flow_well(
                ui,
                ui::FlowWell {
                    size,
                    kids: if manual { &[] } else { &placed },
                    ghosts: if manual { &placed } else { &[] },
                    faded: false,
                    dots,
                    dot_tips: &tips,
                    dot_inset: 0.0,
                    screen: Some(pic::place_screen(size)),
                    bands: &[],
                    mark: None,
                    tip: "Where the frame shows over the screen",
                },
            );
            // The arrows step from the lit dot (the centre's, under Manual),
            // over the sides the middle row has none of.
            let arrows = ui::arrow_keys(ui, &well.resp, true, true);
            let stepped = arrows.any().then(|| {
                let from = dots
                    .iter()
                    .position(|d| *d == ui::WellDot::Lit)
                    .unwrap_or(4);
                pic::place_step(from, arrows.x, arrows.y)
            });
            if let Some(p) = well.picked.or(stepped).and_then(|i| pic::PLACE_DOTS[i])
                && !same(&p, &o.position)
            {
                pick = Some(p);
            }
            // *Manual* in the well's lower right: a child of the well's rect,
            // so it takes no room of its own, and added after the well, so it
            // takes the pointer over it.
            let size = egui::vec2(
                ui::label_button_noted_w(ui.ctx(), "Manual", ""),
                ui::MENU_ROW_H,
            );
            let at = egui::Align2::RIGHT_BOTTOM
                .align_size_within_rect(size, well.resp.rect.shrink(ui::TILE_INSET));
            let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(at));
            let tip = match manual {
                true => "Placed by hand; pick a dot to place it by the screen",
                false => "Place it by hand, from the top-left of the layer that opens it",
            };
            let b = ui::label_button(&mut corner, "Manual", size, FieldButton::on_if(manual));
            if b.on_hover_text(tip).clicked() {
                pick = Some(match manual {
                    true => OverlayPosition::Centre,
                    false => OverlayPosition::Manual { x: 0.0, y: 0.0 },
                });
            }
            if let Some(p) = pick {
                // *Manual* starts just under the layer that opens it, not over it.
                let p = match p {
                    OverlayPosition::Manual { x, .. } => OverlayPosition::Manual {
                        x,
                        y: self
                            .world_bounds(node)
                            .map_or(0.0, |b| (b.height() + MANUAL_OVERLAY_GAP).round()),
                    },
                    other => other,
                };
                out = Some(OverlaySettings { position: p, ..o });
            }
            if let OverlayPosition::Manual { x, y } = o.position {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL;
                    let half = (w - COL) / 2.0;
                    let mut held = None;
                    for (i, (label, v0)) in [("X", x), ("Y", y)].into_iter().enumerate() {
                        let rid = ui.scope_id().with(("overlay-xy", action, i));
                        let mut v = self
                            .proto
                            .scrub
                            .filter(|(r, _)| *r == rid)
                            .map_or(v0, |(_, v)| v);
                        let resp = ui::value_field(
                            ui,
                            egui::vec2(half, ui::CONTROL_H),
                            Prefix::Text(label),
                            &mut v,
                            Scrub::whole(0.5),
                            |d| d.custom_formatter(ui::number(1)),
                        )
                        .on_hover_text("From the top-left of the layer that opens it");
                        let at = match i {
                            0 => mastik_core::kurbo::Vec2::new(v, y),
                            _ => mastik_core::kurbo::Vec2::new(x, v),
                        };
                        if crate::ui::engaged(&resp) {
                            held = Some((action, at));
                        }
                        let position = OverlayPosition::Manual { x: at.x, y: at.y };
                        numbers.push((resp, rid, v, OverlaySettings { position, ..o }));
                    }
                    self.proto.held_at = held;
                });
                ui::selection_note(ui, "Drag the frame on the canvas to place it");
            }
        });
        if ui::switch_row(ui, "Close on a click outside", o.close_outside).clicked() {
            out = Some(OverlaySettings {
                close_outside: !o.close_outside,
                ..o
            });
        }
        if ui::switch_row(ui, "Darken behind it", o.backdrop.is_some())
            .on_hover_text("Draw a shade over the screen beneath the overlay")
            .clicked()
        {
            out = Some(OverlaySettings {
                backdrop: match o.backdrop {
                    Some(_) => None,
                    None => Some(mastik_core::peniko::Color::from_rgba8(0, 0, 0, 102)),
                },
                ..o
            });
        }
        if let Some(c) = o.backdrop {
            // The shade as a shadow's colour is: chip (the picker), hex, and its
            // strength as the opacity; it commits through its own slot.
            let slot = PaintSlot::Backdrop(action);
            let shown = match self.slot_brush(node, slot) {
                Some(mastik_core::Brush::Solid(live)) => live,
                _ => c,
            };
            self.slot_color_row(
                ui,
                node,
                slot,
                egui::vec2(w, ui::CONTROL_H),
                shown,
                true,
                "Edit the shade behind the overlay",
            );
        }
        for (resp, rid, v, next) in numbers {
            self.proto_hold(rid, v, &resp);
            let engaged = crate::ui::engaged(&resp);
            if next != o
                && !engaged
                && interacting(&resp)
                && !escaped(&resp)
                && !self.gesture_cancelled
            {
                out = Some(next);
            }
        }
        out
    }

    /// *Open link*'s address on `holder`'s action `item`, refused unless it is
    /// `http` or `https`.
    pub(super) fn url_field(
        &mut self,
        ui: &mut egui::Ui,
        holder: NodeId,
        item: ItemId,
        url: &str,
        w: f32,
    ) -> Option<String> {
        let key = DraftKey::Url(holder, item);
        let ctx = ui.ctx().clone();
        let live = ui::Draft::live(&mut self.proto.draft, &ctx, key);
        let refused = live.as_ref().and_then(|d| d.refused.clone());
        let mut text = live.map_or(url.to_string(), |d| d.text.clone());
        let resp = ui::refusable_field(
            ui,
            egui::vec2(w, ui::CONTROL_H),
            &mut text,
            "https://",
            refused.as_deref(),
        );
        let typed = ui::Draft::follow(&mut self.proto.draft, &resp, key, &text)?;
        let typed = typed.trim().to_string();
        if typed == url {
            return None;
        }
        if !is_link(&typed) {
            self.proto.draft = Some(
                ui::Draft::new(&ctx, key, typed).refuse("Not an address a link can take".into()),
            );
            return None;
        }
        Some(typed)
    }
}

pub(super) enum TriggerPick {
    Set(Trigger),
    Key,
}

#[derive(Default)]
pub(super) struct BlockOut {
    write: Option<(Vec<Keyed<Reaction>>, &'static str, &'static str)>,
    reset: bool,
}

#[derive(Default)]
pub(super) struct ListOut {
    add: Option<(Place, ActionKind)>,
    remove: Option<ItemId>,
    head: Option<egui::Response>,
    /// An action dropped at a new place in its own list.
    reorder: Option<(ItemId, usize)>,
}

#[derive(Default)]
pub(super) struct RowOut {
    open: bool,
    remove: bool,
    /// Its grip began a drag.
    grabbed: bool,
}
