//! The page's Flows card and play settings card: flows, their starting screen,
//! modes and values, and the page's scaling and transition.

use super::*;

/// The collections a flow's starting-mode row may pick, the row's own `col`
/// among them: a collection another of the flow's `modes` names is not offered
/// twice, so a flow starts one mode per collection.
pub(super) fn free_collections<'a>(
    t: &mastik_core::variable::Variables,
    cols: &[Switchable<'a>],
    modes: &[ModeId],
    col: Option<&Switchable<'a>>,
) -> Vec<Switchable<'a>> {
    cols.iter()
        .filter(|c| {
            col.is_some_and(|x| x.owner == c.owner)
                || !modes.iter().any(|m| t.owner_of(*m) == Some(c.owner))
        })
        .cloned()
        .collect()
}

/// The scalings in menu order, each with the caption that tells them apart:
/// the scaled ones first, the one laid out again last.
pub(super) const SCALINGS: [(Scaling, &str, &str); 4] = [
    (Scaling::Fit, "Fit", "the screen scaled to the room"),
    (
        Scaling::FillWidth,
        "Fill width",
        "scaled to the room's width",
    ),
    (Scaling::ActualSize, "Actual size", "one unit a pixel"),
    (
        Scaling::Responsive,
        "Responsive",
        "laid out at the room's size",
    ),
];

/// A scaling's name.
pub(crate) fn scaling_label(s: Scaling) -> &'static str {
    SCALINGS
        .iter()
        .find(|(x, ..)| *x == s)
        .map_or("Fit", |(_, l, _)| l)
}

/// A scaling dropdown, each row's caption in the accelerator's place. With
/// `page`, a first row *Page's own · ‹its scaling›* stands for `None` (the
/// export card's). Answers a pick that differs from `current`.
pub(crate) fn scaling_combo(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    w: f32,
    page: Option<Scaling>,
    current: Option<Scaling>,
) -> Option<Option<Scaling>> {
    let own = page.map(|p| format!("Page's own · {}", scaling_label(p)));
    let shown = match (current, &own) {
        (Some(s), _) => scaling_label(s).to_owned(),
        (None, Some(o)) => o.clone(),
        (None, None) => "Fit".to_owned(),
    };
    let mut pick = None;
    ui::fitted_combo(ui, salt, w, ui::combo_text(&shown), &shown, |ui| {
        ui::menu_rows(ui);
        if let Some(o) = &own {
            let on = current.is_none();
            if ui::menu_row(ui, ui::MenuRow::new("", o).selected(on), ui::MENU_ROW_H).clicked()
                && !on
            {
                pick = Some(None);
            }
        }
        for (s, label, caption) in SCALINGS {
            let on = current == Some(s);
            let row = ui::MenuRow::new("", label).note(caption).selected(on);
            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && !on {
                pick = Some(Some(s));
            }
        }
    })
    .response
    .on_hover_text("How the screen fits the player");
    pick
}

/// *Flow n*, n the list's length on, the first number no flow is named by.
pub(super) fn free_flow_name(flows: &[Keyed<Flow>]) -> String {
    let mut n = flows.len() + 1;
    while flows.iter().any(|f| f.name == format!("Flow {n}")) {
        n += 1;
    }
    format!("Flow {n}")
}

/// What a flow's row asked this frame.
#[derive(Default)]
pub(super) struct FlowRowOut {
    open: bool,
    play: bool,
    remove: bool,
    /// Its grip began a drag.
    grabbed: bool,
    /// A new name typed over it in place.
    renamed: Option<String>,
}

/// `flows` with the flow `id` changed by `edit`.
pub(super) fn with_flow(
    flows: &[Keyed<Flow>],
    id: ItemId,
    edit: impl FnOnce(&mut Flow),
) -> Vec<Keyed<Flow>> {
    let mut list = flows.to_vec();
    if let Some(f) = list.iter_mut().find(|f| f.id == id) {
        edit(&mut f.value);
    }
    list
}

/// What a flow starts with, as its row notes it: its modes by name, then its
/// values by count, a middle dot between; empty with neither.
pub(super) fn flow_note(doc: &Document, f: &Flow) -> String {
    let cols = switchable_collections(doc);
    let mut parts: Vec<String> = f
        .modes
        .iter()
        .filter_map(|m| {
            cols.iter()
                .find_map(|c| c.modes.iter().find(|x| x.0 == *m))
                .map(|x| x.1.to_string())
        })
        .collect();
    match f.values.len() {
        0 => {}
        1 => parts.push("1 value".into()),
        n => parts.push(format!("{n} values")),
    }
    parts.join(" · ")
}

/// A variable's cell as typed into a starting value's field: a number, the
/// text, `true` or `false`, a hex colour, `{name}` or `not {name}`.
pub(super) fn cell_shown(doc: &Document, cell: &Cell) -> String {
    // A name another variable shares shows as the id, which reads back.
    let var_name = |v: &VarId| {
        doc.variables()
            .expr_name(*v)
            .unwrap_or_else(|| v.0.to_wire())
    };
    match cell {
        Cell::Number(n) => format!("{n}"),
        Cell::String(s) => s.clone(),
        Cell::Boolean(b) => b.to_string(),
        Cell::Color(c) => {
            let [r, g, b, a] = c.to_rgba8().to_u8_array();
            match a {
                255 => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
            }
        }
        Cell::Alias(v) => format!("{{{}}}", var_name(v)),
        Cell::Not(v) => format!("not {{{}}}", var_name(v)),
    }
}

/// What a flow's `+` adds.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum StartPick {
    /// A collection, at the mode the start frame does not read now.
    Mode(ModeId),
    /// A variable, at its value in its collection's first mode.
    Value(VarId, Cell),
}

/// One row of a flow's `+` menu: what it adds, its name and note, and whether
/// another row of the flow already sets it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StartChoice {
    pub(super) pick: StartPick,
    pub(super) label: String,
    pub(super) note: String,
    pub(super) taken: bool,
}

/// A flow's `+` menu: the collections, then the variables.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct StartChoices {
    pub(super) modes: Vec<StartChoice>,
    pub(super) values: Vec<StartChoice>,
}

impl StartChoices {
    /// Nothing left to add.
    pub(super) fn is_empty(&self) -> bool {
        self.modes.iter().chain(&self.values).all(|c| c.taken)
    }

    /// The `+`'s tip, and the note under *As the flow starts* when the flow
    /// sets nothing (`unset`): the `+` offers what it does, or says why not,
    /// and the note points at it only when it does something.
    pub(super) fn words(&self, unset: bool) -> (&'static str, Option<&'static str>) {
        let none = self.modes.is_empty() && self.values.is_empty();
        let tip = match (self.is_empty(), none) {
            (false, _) => "Set a mode or a value as the flow starts",
            (true, true) => "This document has no variables or modes to start with",
            (true, false) => "Every collection and variable is set as the flow starts",
        };
        let note = unset.then(|| match self.is_empty() {
            false => "Starts with every mode and value as the frame reads them; add one with +",
            true => "Starts with every mode and value as the frame reads them",
        });
        (tip, note)
    }
}

/// What a flow's `+` offers: each switchable collection at the mode the start
/// frame does not read now (one with no other mode left out), each variable at
/// its first mode's value; one the flow already sets is offered dimmed.
pub(super) fn flow_start_choices(doc: &Document, f: &Flow) -> StartChoices {
    let t = doc.variables();
    let modes = switchable_collections(doc)
        .iter()
        .filter_map(|c| {
            let m = mode_not_read(doc, f.start, c)?;
            let note = c.modes.iter().find(|x| x.0 == m)?.1.to_string();
            Some(StartChoice {
                pick: StartPick::Mode(m),
                label: c.name.clone(),
                note,
                taken: f.modes.iter().any(|x| t.owner_of(*x) == Some(c.owner)),
            })
        })
        .collect();
    let values = t
        .iter()
        .filter_map(|v| {
            let cell = starting_cell(t, v)?;
            Some(StartChoice {
                label: v.name.clone(),
                note: cell_shown(doc, &cell),
                taken: f.values.iter().any(|(x, _)| *x == v.id),
                pick: StartPick::Value(v.id, cell),
            })
        })
        .collect();
    StartChoices { modes, values }
}

/// A flow's `+` menu under `button`: *Start in a mode*, then *Start with a
/// value*, each row noting what it would start at; one already set dimmed with
/// why. Answers a pick.
pub(super) fn flow_start_menu(
    button: &egui::Response,
    choices: &StartChoices,
) -> Option<StartPick> {
    let mut picked = None;
    egui::Popup::menu(button)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(ui::MENU_GAP)
        .show(|ui| {
            ui::popup_rows(ui);
            let all = choices.modes.iter().chain(&choices.values);
            let rows = all.map(|c| (c.label.as_str(), c.note.as_str()));
            ui.set_width(ui::menu_noted_width(ui.ctx(), rows, true));
            let groups = [
                ("Start in a mode", icon::MODE, &choices.modes),
                ("Start with a value", icon::BRACKETS_CURLY, &choices.values),
            ];
            let mut first = true;
            for (head, glyph, rows) in groups {
                if rows.is_empty() {
                    continue;
                }
                if !first {
                    ui::menu_sep(ui);
                }
                first = false;
                ui::menu_eyebrow(ui, head);
                for c in rows {
                    let row = ui::MenuRow::new(glyph, &c.label)
                        .note(&c.note)
                        .enabled(!c.taken);
                    let resp = ui::menu_row(ui, row, ui::MENU_ROW_H);
                    match c.taken {
                        true => {
                            resp.on_disabled_hover_text(TAKEN_AT_START);
                        }
                        false if resp.clicked() => picked = Some(c.pick.clone()),
                        false => {}
                    }
                }
            }
        });
    picked
}

/// A flow's starting value for `var` read from `typed` as the variable's kind
/// reads: a finite number, the text as typed, exactly `true` or `false`, a
/// colour (its typed alpha kept), or `{name}` (or `{id}`, for a name another
/// shares) for another variable of the same kind (`not {name}` a boolean's
/// opposite). `None` when it does not read.
pub(super) fn flow_value_read(doc: &Document, var: VarId, typed: &str) -> Option<Cell> {
    let vars = doc.variables();
    let kind = vars.get(var)?.kind;
    let t = typed.trim();
    let (not, named) = match t.strip_prefix("not ") {
        Some(rest) if kind == VarKind::Boolean => (true, rest.trim()),
        _ => (false, t),
    };
    let alias = named
        .strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .and_then(|n| match vars.ids_named(n)[..] {
            [one] => vars.get(one),
            _ => mastik_core::NodeId::from_wire(n).and_then(|id| vars.get(VarId(id))),
        })
        .filter(|v| v.kind == kind && v.id != var)
        .map(|v| match not {
            true => Cell::Not(v.id),
            false => Cell::Alias(v.id),
        });
    alias.or(match kind {
        VarKind::Number => t
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(Cell::Number),
        VarKind::String => Some(Cell::String(typed.to_string())),
        VarKind::Boolean => match t {
            "true" => Some(Cell::Boolean(true)),
            "false" => Some(Cell::Boolean(false)),
            _ => None,
        },
        VarKind::Color => crate::colour_text::parse(t).map(|c| Cell::Color(c.color(1.0))),
    })
}

/// The page card's turn button: disabled without a known device, since a
/// screen with no device has no orientation; lit while turned. Its state and
/// tooltip.
pub(super) fn turn_button(play: &PagePlay) -> (FieldButton, &'static str) {
    match (play.can_turn(), play.landscape) {
        (false, _) => (FieldButton::Disabled, "Pick a device to turn"),
        (true, true) => (FieldButton::On, "Turn to portrait"),
        (true, false) => (FieldButton::Off, "Turn to landscape"),
    }
}

/// Whether play lays the screen out other than as drawn: a device lays it out
/// at its size under every scaling, and *Responsive* at the player's.
pub(super) fn lays_out_screen(play: &PagePlay) -> bool {
    play.can_turn() || play.scaling == Scaling::Responsive
}

/// The mode of collection `c` a flow starting on `start` picks when it takes
/// the collection: the first the frame does not read now, so the pick changes
/// something.
pub(super) fn mode_not_read(doc: &Document, start: NodeId, c: &Switchable<'_>) -> Option<ModeId> {
    let now = doc.mode_of_at(start, c.owner);
    c.modes.iter().find(|m| Some(m.0) != now).map(|m| m.0)
}

/// *Set variable*'s first value: the variable itself, which reads and changes
/// nothing until it is typed over. An empty one would refuse the export.
pub(super) fn keeps(var: VarId) -> Expr {
    Expr(format!("{{{}}}", var.0.to_wire()))
}

/// What a flow's new starting value for `v` holds: its value at its collection's
/// first mode (a kit's, at its kit collection's first). `cells` is ordered by mode
/// id, which a reorder of the modes leaves behind.
pub(super) fn starting_cell(vars: &mastik_core::variable::Variables, v: &Variable) -> Option<Cell> {
    let first = vars
        .collection_of(v.id)
        .and_then(|c| c.default_mode())
        .or_else(|| {
            vars.kits()
                .values()
                .flat_map(|k| &k.modes)
                .map(|m| m.id)
                .find(|m| v.cells.contains_key(m))
        });
    first
        .and_then(|m| v.cells.get(&m))
        .or_else(|| v.cells.values().next())
        .cloned()
}

/// *Set variable*'s change once `old` (of `kind`) is swapped for `new`: one that
/// cannot apply to the new kind becomes its nearest, and a value still the old
/// variable's [`keeps`] is re-seeded, or the action would copy `old` into `new`.
pub(super) fn repicked_change(
    old: VarId,
    kind: Option<VarKind>,
    new: VarId,
    new_kind: Option<VarKind>,
    change: &VarChange,
) -> VarChange {
    match (new_kind, change) {
        (Some(VarKind::Boolean), VarChange::Increment { .. }) => VarChange::Toggle,
        (Some(VarKind::Number), VarChange::Toggle) => VarChange::Increment { by: 1.0 },
        (
            Some(VarKind::String | VarKind::Color),
            VarChange::Toggle | VarChange::Increment { .. },
        ) => VarChange::Set { to: keeps(new) },
        // A value written for another kind would not read.
        (Some(_), VarChange::Set { .. }) if new_kind != kind => VarChange::Set { to: keeps(new) },
        (_, VarChange::Set { to }) if *to == keeps(old) => VarChange::Set { to: keeps(new) },
        (_, c) => c.clone(),
    }
}

/// Why a flow's starting mode or value is not offered: another row has it.
pub(super) const TAKEN_AT_START: &str = "Another row sets it as the flow starts";
impl MastikApp {
    /// The page's *Flows*: one row per flow, as an action row is (`flow_row`);
    /// a click opens its popover (`flow_popover`), the grip moves it, the first
    /// being the one Play opens. `+` adds one starting at the page's first frame.
    pub(super) fn flows_card(&mut self, ui: &mut egui::Ui) {
        let page = self.session.page;
        let doc = &self.session.doc;
        let flows = doc.page(page).map(|p| p.flows.clone()).unwrap_or_default();
        let frames = flow_starts(doc, page);
        let action = match frames.first() {
            Some(_) => ui::HeadAction::new(icon::PLUS, "Add a flow"),
            None => ui::HeadAction::inert(icon::PLUS, "Add a frame to start a flow from"),
        };
        // A flow undone or removed takes its popover and its rename with it.
        let here = |f: Option<ItemId>| f.filter(|id| flows.iter().any(|x| x.id == *id));
        self.proto.flow_open = here(self.proto.flow_open);
        self.proto.flow_rename = here(self.proto.flow_rename);
        let mut next: Option<(Vec<Keyed<Flow>>, &'static str)> = None;
        let mut play = None;
        let mut head = None;
        let add = self.panel(ui, Card::Flows, Some(action), |app, ui| {
            if flows.is_empty() {
                ui::empty_note(
                    ui,
                    "A flow is where the exported prototype starts; add one with +",
                );
            }
            let n = flows.len();
            let held =
                |d: &FlowDrag| d.page == page && flows.get(d.from).is_some_and(|f| f.id == d.flow);
            // Advanced against last frame's slots, before the rows are laid out.
            let y = ui.ctx().input(|i| i.pointer.interact_pos()).map(|p| p.y);
            let moved = app
                .in_flight
                .flow_drag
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
                let f = &flows[index];
                let open = app.proto.flow_open == Some(f.id);
                let carried = carrying == Some(index);
                let (_, rect) = carried_unit(ui, carried, ("flow", f.id), |ui| {
                    let (row, resp) = app.flow_row(ui, f, index, open, n > 1);
                    if row.grabbed {
                        app.in_flight.flow_drag = Some(FlowDrag {
                            page,
                            flow: f.id,
                            from: index,
                            to: index,
                            slots: paint::Slots::default(),
                        });
                        // Its popover's `Area` would not follow the row.
                        app.proto.flow_open = None;
                    }
                    if row.open {
                        app.proto.flow_open = (!open).then_some(f.id);
                    }
                    if row.play {
                        play = Some(mastik_core::prototype::FlowRef { page, flow: f.id });
                    }
                    if row.remove {
                        next = Some((
                            flows.iter().filter(|x| x.id != f.id).cloned().collect(),
                            "Remove flow",
                        ));
                    }
                    if let Some(name) = row.renamed {
                        next = Some((with_flow(&flows, f.id, |v| v.name = name), "Rename flow"));
                    }
                    if open && !carried {
                        head = Some(resp);
                    }
                });
                slots.push(rect.top(), rect.bottom());
            }
            // The carried row's slots stay for next frame; its release is read
            // from the pointer, a carried row's responses being empty.
            let Some(d) = app.in_flight.flow_drag.as_mut().filter(|d| held(d)) else {
                return;
            };
            d.slots = slots;
            if ui.ctx().input(|i| i.pointer.primary_down()) {
                ui::carry_cursor(ui.ctx());
                return;
            }
            if let Some(d) = app.in_flight.flow_drag.take()
                && d.to != d.from
            {
                let mut list = flows.clone();
                let f = list.remove(d.from);
                list.insert(d.to.min(list.len()), f);
                next = Some((list, "Move flow"));
            }
        });
        if let (Some(head), Some(open)) = (head, self.proto.flow_open)
            && let Some(f) = flows.iter().find(|f| f.id == open)
            && let Some(edit) = self.flow_popover(ui, &head, &flows, f, &frames)
        {
            next = Some(edit);
        }
        if add && let Some(start) = frames.first().copied() {
            let mut list = flows.clone();
            list.push(Keyed::new(
                self.session.ids.mint_item(),
                Flow {
                    name: free_flow_name(&list),
                    start,
                    modes: Vec::new(),
                    values: Vec::new(),
                },
            ));
            next = Some((list, "Add flow"));
        }
        if let Some((flows, label)) = next {
            self.session.name_step(label, icon::INTERACTION);
            self.commit_edit(Transaction(vec![Operation::SetFlows { id: page, flows }]));
        }
        // As the flow's chip on the canvas plays it: over the canvas.
        if let Some(flow) = play {
            let ctx = ui.ctx().clone();
            self.play_at(
                &ctx,
                mastik_play::Start::Flow(flow),
                crate::modes::player::Place::Over,
                false,
            );
        }
    }

    /// A flow's starting modes: each a collection and the mode it reads as the
    /// flow starts, and `×`. Answers the new list and its undo name.
    pub(super) fn flow_modes(
        &mut self,
        ui: &mut egui::Ui,
        f: &Keyed<Flow>,
    ) -> Option<(Vec<ModeId>, &'static str)> {
        let doc = &self.session.doc;
        let t = doc.variables();
        let cols = switchable_collections(doc);
        let mut out = None;
        for (i, mode) in f.modes.iter().enumerate() {
            let col = cols.iter().find(|c| c.modes.iter().any(|m| m.0 == *mode));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL;
                let w = ui.available_width() - ui::CONTROL_H - COL;
                let half = (w - COL) / 2.0;
                ui.allocate_ui(egui::vec2(half, ui::CONTROL_H), |ui| {
                    let free = free_collections(t, &cols, &f.modes, col);
                    if let Some(c) =
                        collection_combo(ui, doc, ("flow-col", f.id, i), half, &free, col)
                        && let Some(m) = mode_not_read(doc, f.start, c)
                    {
                        let mut modes = f.modes.clone();
                        modes[i] = m;
                        out = Some((modes, "Change starting mode"));
                    }
                });
                let shown = col
                    .and_then(|c| c.modes.iter().find(|m| m.0 == *mode))
                    .map_or("Missing mode".to_string(), |m| m.1.to_owned());
                ui::fitted_combo(ui, ("flow-mode", f.id, i), half, &shown, &shown, |ui| {
                    ui::menu_rows(ui);
                    for (m, n) in col.map_or(&[][..], |c| &c.modes[..]) {
                        let on = m == mode;
                        if ui.selectable_label(on, *n).clicked() && !on {
                            let mut modes = f.modes.clone();
                            modes[i] = *m;
                            out = Some((modes, "Change starting mode"));
                        }
                    }
                });
                if ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                    .on_hover_text("Remove this starting mode")
                    .clicked()
                {
                    let mut modes = f.modes.clone();
                    modes.remove(i);
                    out = Some((modes, "Remove starting mode"));
                }
            });
        }
        out
    }

    /// A flow's starting values: each a variable and what it holds when the
    /// flow starts, typed as the variable's kind takes it, and `×`. Answers the
    /// new list and its undo name.
    pub(super) fn flow_values(
        &mut self,
        ui: &mut egui::Ui,
        f: &Keyed<Flow>,
    ) -> Option<(Vec<(VarId, Cell)>, &'static str)> {
        let mut out = None;
        let set: Vec<VarId> = f.values.iter().map(|(v, _)| *v).collect();
        for (i, (var, cell)) in f.values.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL;
                let w = ui.available_width() - ui::CONTROL_H - COL;
                let half = (w - COL) / 2.0;
                let picked = ui
                    .allocate_ui(egui::vec2(half, ui::CONTROL_H), |ui| {
                        self.variable_combo(
                            ui,
                            ("flow-value", f.id, i),
                            Some(*var),
                            None,
                            Some((&set, TAKEN_AT_START)),
                        )
                    })
                    .inner;
                if let Some(v) = picked {
                    let vars = self.session.doc.variables();
                    if let Some(c) = vars.get(v).and_then(|x| starting_cell(vars, x)) {
                        let mut values = f.values.clone();
                        values[i] = (v, c);
                        out = Some((values, "Change starting value"));
                    }
                }
                if let Some(c) = self.flow_value_field(ui, f.id, *var, cell, half) {
                    let mut values = f.values.clone();
                    values[i].1 = c;
                    out = Some((values, "Change starting value"));
                }
                if ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                    .on_hover_text("Remove this starting value")
                    .clicked()
                {
                    let mut values = f.values.clone();
                    values.remove(i);
                    out = Some((values, "Remove starting value"));
                }
            });
        }
        out
    }

    /// One flow's row in the Flows card, an action row's anatomy: its grip,
    /// its play glyph (in the accent on the flow Play opens), its name, its
    /// start frame in accent ink (red and marked when gone), a faint note of
    /// what it starts with, and `×`. A click opens its popover; a double-click
    /// on its name types over it in place.
    pub(super) fn flow_row(
        &mut self,
        ui: &mut egui::Ui,
        f: &Keyed<Flow>,
        index: usize,
        open: bool,
        reorderable: bool,
    ) -> (FlowRowOut, egui::Response) {
        let doc = &self.session.doc;
        let shown = crate::private::flow(&f.name, index).into_owned();
        let missing = doc.get(f.start).is_none();
        let target = match missing {
            true => "Missing frame".to_string(),
            false => name(doc, f.start),
        };
        let note = flow_note(doc, &f.value);
        let renaming = self.proto.flow_rename == Some(f.id);
        let ctx = ui.ctx().clone();
        let key = DraftKey::FlowName(f.id);
        let mut text = ui::Draft::live(&mut self.proto.draft, &ctx, key)
            .map_or(f.name.clone(), |d| d.text.clone());
        let mut out = FlowRowOut::default();
        let mut name_rect = egui::Rect::NOTHING;
        let mut edit: Option<egui::Response> = None;
        let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
        let (_, resp) = ui::field_row_pressable(ui, size, open, true, |ui, _| {
            ui.spacing_mut().item_spacing.x = ui::LIST_ROW_GAP;
            let g = ui::grip(ui, reorderable, size.y);
            out.grabbed = g.drag_started();
            // The flow Play opens wears the accent, as its chip on the canvas
            // wears the badge blue.
            let glyph = egui::Vec2::splat(ui::CLOSE_BUTTON_W);
            let play = match index {
                0 => ui::icon_button_lit(ui, icon::PLAY, glyph, ui::CLOSE_GLYPH_PT, true)
                    .on_hover_text("Play this flow; Play opens it when no frame is selected"),
                _ => ui::icon_button_sized(ui, icon::PLAY, glyph, ui::CLOSE_GLYPH_PT, false, true)
                    .on_hover_text("Play this flow"),
            };
            out.play = play.clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui::icon_button(
                    ui,
                    icon::X,
                    ui::CLOSE_BUTTON_W,
                    ui::CLOSE_GLYPH_PT,
                    false,
                    true,
                )
                .on_hover_text("Remove this flow")
                .clicked()
                {
                    out.remove = true;
                }
                // What it starts with as a faint note, on the name's baseline;
                // left out while the name is typed over, for the target's room.
                if !note.is_empty() && !renaming {
                    let note = egui::RichText::new(&note)
                        .size(ui::CAPTION_PT)
                        .color(theme::text::faint());
                    ui::baseline_label(ui, note, ui::SMALL_PT, false);
                }
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.with_layout(layout, |ui| {
                    let room = ui.available_width();
                    let h = ui.available_height();
                    let label = egui::RichText::new(&shown)
                        .size(ui::CONTROL_PT)
                        .color(theme::text::strong());
                    let name_w = laid_width(ui, label.clone());
                    let arrow = egui::RichText::new("→")
                        .size(ui::SMALL_PT)
                        .color(theme::text::faint());
                    // Typed over, the name takes the room the target leaves it,
                    // never more than the row has beside its arrow.
                    let beside = laid_width(ui, arrow.clone()) + 2.0 * ui.spacing().item_spacing.x;
                    let w = match renaming {
                        true => (room * 0.6).max(name_w).min(room - beside).max(0.0),
                        false => name_w.min(room * 0.6),
                    };
                    let r = ui.allocate_ui_with_layout(egui::vec2(w, h), layout, |ui| {
                        if renaming {
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
                            let id = ui.scope_id().with(key);
                            edit = Some(ui::inline_edit(ui, rect, &mut text, id));
                        } else {
                            ui::baseline_label(ui, label, ui::SMALL_PT, true);
                        }
                    });
                    name_rect = r.response.rect;
                    let ink = match missing {
                        true => color::error(),
                        false => color::accent_200(),
                    };
                    ui::baseline_label(ui, arrow, ui::SMALL_PT, false);
                    if missing {
                        ui.label(theme::icon_text(icon::WARNING, ui::SMALL_PT, ink));
                    }
                    row_target(ui, &target, ink);
                });
            });
        });
        let resp = resp.on_hover_text(match missing {
            true => "Its start frame is gone: pick another, or undo the delete",
            false => "Edit flow",
        });
        if let Some(e) = edit {
            if !e.has_focus()
                && !e.lost_focus()
                && ui::Draft::live(&mut self.proto.draft, &ctx, key).is_none()
            {
                e.request_focus();
            }
            if let Some(typed) = ui::Draft::follow(&mut self.proto.draft, &e, key, &text) {
                out.renamed = new_name(&typed, &f.name);
            }
            if e.lost_focus() {
                self.proto.flow_rename = None;
            }
        } else if ui::double_clicked(ui, &resp)
            && ctx
                .pointer_latest_pos()
                .is_some_and(|p| name_rect.contains(p))
        {
            // The double-click's first click opened the popover; renaming puts it away.
            match crate::private::on() {
                true => self.session.info(crate::private::DECLINE_RENAME),
                false => {
                    self.proto.flow_rename = Some(f.id);
                    self.proto.flow_open = None;
                }
            }
        } else if resp.clicked() {
            out.open = true;
        }
        (out, resp)
    }

    /// A flow's popover, beside its row in the popover lane: its name and start
    /// frame, then *As the flow starts*, its starting modes and values, with
    /// one `+` adding either. Answers the flows rewritten and the step's name.
    pub(super) fn flow_popover(
        &mut self,
        ui: &mut egui::Ui,
        head: &egui::Response,
        flows: &[Keyed<Flow>],
        f: &Keyed<Flow>,
        frames: &[NodeId],
    ) -> Option<(Vec<Keyed<Flow>>, &'static str)> {
        let ctx = ui.ctx().clone();
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let anchor = Self::popover_anchor(&ctx, head.rect, POP_W);
        let index = flows.iter().position(|x| x.id == f.id).unwrap_or(0);
        let title = crate::private::flow(&f.name, index).into_owned();
        let mut close = false;
        let mut edit: Option<(Vec<Keyed<Flow>>, &'static str)> = None;
        let menu = egui::Area::new(egui::Id::unique(("flow-popover", f.id)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    let inner = ui::menu_inner_w(POP_W, ui::POPOVER_PAD);
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = ui::POPOVER_SECTION_GAP;
                    if ui::popover_head_glyph(ui, Some(icon::PLAY), &title) {
                        close = true;
                    }
                    ui::labelled(ui, "Name", |ui| {
                        // Private mode shows the name masked, in a field that
                        // does not rename, as the page header does.
                        if crate::private::on() {
                            let mut masked = title.clone();
                            let field = ui
                                .add_enabled_ui(false, |ui| {
                                    ui::text_field(
                                        ui,
                                        egui::vec2(inner, ui::CONTROL_H),
                                        &mut masked,
                                        "Flow name",
                                    )
                                })
                                .inner;
                            let id = egui::Id::unique(("masked-flow-name", f.id));
                            if ui.interact(field.rect, id, egui::Sense::click()).clicked() {
                                self.session.info(crate::private::DECLINE_RENAME);
                            }
                        } else if let Some(n) = self.name_draft_field(
                            ui,
                            DraftKey::FlowName(f.id),
                            &f.name,
                            inner,
                            "Flow name",
                            None,
                        ) {
                            edit = Some((with_flow(flows, f.id, |v| v.name = n), "Rename flow"));
                        }
                    });
                    ui::labelled(ui, "Start frame", |ui| {
                        let doc = &self.session.doc;
                        let salt = ("flow-start", f.id);
                        let glyph = Some(icon::FRAME);
                        if let Some(s) = layer_combo(ui, doc, salt, glyph, f.start, frames, inner) {
                            edit = Some((with_flow(flows, f.id, |v| v.start = s), "Change flow"));
                        }
                    });
                    ui::card_rule(ui);
                    let choices = flow_start_choices(&self.session.doc, &f.value);
                    let live = !choices.is_empty();
                    let (tip, note) = choices.words(f.modes.is_empty() && f.values.is_empty());
                    let (plus, _) = ui::labelled_glyph_act(
                        ui,
                        "As the flow starts",
                        icon::PLUS,
                        live,
                        tip,
                        |ui| {
                            if let Some(note) = note {
                                ui::empty_note(ui, note);
                            }
                            if let Some((modes, label)) = self.flow_modes(ui, f) {
                                edit = Some((with_flow(flows, f.id, |v| v.modes = modes), label));
                            }
                            if let Some((values, label)) = self.flow_values(ui, f) {
                                edit = Some((with_flow(flows, f.id, |v| v.values = values), label));
                            }
                        },
                    );
                    if live && let Some(pick) = flow_start_menu(&plus, &choices) {
                        edit = Some(match pick {
                            StartPick::Mode(m) => (
                                with_flow(flows, f.id, |v| v.modes.push(m)),
                                "Add starting mode",
                            ),
                            StartPick::Value(var, cell) => (
                                with_flow(flows, f.id, |v| v.values.push((var, cell))),
                                "Add starting value",
                            ),
                        });
                    }
                });
            })
            .response;
        // Its rows come and go with what the flow starts with.
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        let press_away = super::press_began_away(&ctx, menu.layer_id.id, menu.rect, head.rect);
        if close
            || super::dismissed_by_click(super::ClickAway {
                clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
                over_overlay,
                on_menu: menu.contains_pointer(),
                on_head: head.contains_pointer(),
                on_picker: false,
                in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
                press_away,
            })
            // Asked after the body: its fields read the same press as given up.
            || ui::popover_escaped(&ctx)
        {
            self.proto.flow_open = None;
        } else {
            ui::keep_popover_escape(&ctx);
        }
        edit
    }

    /// A flow's starting value for `var`, typed as its kind reads: a number, a
    /// text, `true` or `false`, a colour, or `{name}` for another variable of the
    /// same kind. Refused, kept and ringed, when it does not read.
    pub(super) fn flow_value_field(
        &mut self,
        ui: &mut egui::Ui,
        flow: ItemId,
        var: VarId,
        cell: &Cell,
        w: f32,
    ) -> Option<Cell> {
        let doc = &self.session.doc;
        let kind = doc.variables().get(var).map(|v| v.kind)?;
        let shown = cell_shown(doc, cell);
        let key = DraftKey::FlowValue(flow, var);
        let ctx = ui.ctx().clone();
        let live = ui::Draft::live(&mut self.proto.draft, &ctx, key);
        let refused = live.as_ref().and_then(|d| d.refused.clone());
        let mut text = live.map_or(shown.clone(), |d| d.text.clone());
        let resp = ui::refusable_field(
            ui,
            egui::vec2(w, ui::CONTROL_H),
            &mut text,
            "Value",
            refused.as_deref(),
        );
        let typed = ui::Draft::follow(&mut self.proto.draft, &resp, key, &text)?;
        if typed == shown {
            return None;
        }
        let read = flow_value_read(doc, var, &typed);
        if read.is_none() {
            let why = format!("Not a {}", kind.word());
            self.proto.draft = Some(ui::Draft::new(&ctx, key, typed).refuse(why));
        }
        read
    }

    /// The page's *Prototype* card: the device drawn round the screen, how the
    /// screen fits the player, and the transition a new link takes.
    pub(super) fn page_play_card(&mut self, ui: &mut egui::Ui) {
        let page = self.session.page;
        let play = self
            .session
            .doc
            .page(page)
            .map(|p| p.play.clone())
            .unwrap_or_default();
        let mut next: Option<(PagePlay, &'static str)> = None;
        self.panel(ui, Card::Prototype, None, |app, ui| {
            let w = ui.available_width();
            ui::labelled(ui, "Device", |ui| {
                let shown = play.device.clone().unwrap_or_else(|| "None".into());
                let mut pick: Option<Option<String>> = None;
                let face = ui::glyph_and_text(icon::PHONE, &shown);
                let combo_w = w - ui::CONTROL_H - COL;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL;
                    ui::fitted_combo(ui, ("device", page), combo_w, face, &shown, |ui| {
                        ui::menu_rows(ui);
                        let none = ui::MenuRow::new("", "None").selected(play.device.is_none());
                        if ui::menu_row(ui, none, ui::MENU_ROW_H).clicked() && play.device.is_some()
                        {
                            pick = Some(None);
                        }
                        for (group, entries) in FRAME_PRESETS
                            .iter()
                            .filter(|(g, _)| mastik_core::presets::DEVICE_GROUPS.contains(g))
                        {
                            ui::menu_sep(ui);
                            ui::menu_eyebrow(ui, group);
                            for (n, pw, ph) in entries.iter() {
                                let on = play.device.as_deref() == Some(*n);
                                // The size is the row's note, as Scaling's meanings are.
                                let size = format!("{pw} × {ph}");
                                let row = ui::MenuRow::new("", n).note(&size).selected(on);
                                let row = ui::menu_row(ui, row, ui::MENU_ROW_H);
                                if row.clicked() && !on {
                                    pick = Some(Some((*n).to_string()));
                                }
                            }
                        }
                    })
                    .response
                    .on_hover_text("The device drawn round the screen while playing");
                    // Beside the device, lit while turned.
                    let can = play.can_turn();
                    let (state, tip) = turn_button(&play);
                    let turn = ui::field_button(ui, icon::TURN_DEVICE, ui::CONTROL_H, state)
                        .on_hover_text(tip);
                    if can && turn.clicked() {
                        next = Some((
                            PagePlay {
                                landscape: !play.landscape,
                                ..play.clone()
                            },
                            "Turn device",
                        ));
                    }
                });
                if let Some(d) = pick {
                    next = Some((
                        PagePlay {
                            device: d,
                            ..play.clone()
                        },
                        "Device",
                    ));
                }
            });
            ui::labelled(ui, "Scaling", |ui| {
                if let Some(s) = scaling_combo(ui, ("scaling", page), w, None, Some(play.scaling)) {
                    next = Some((
                        PagePlay {
                            scaling: s.unwrap_or_default(),
                            ..play.clone()
                        },
                        "Scaling",
                    ));
                }
            });
            // What is laid out other than as drawn, and a start frame that has
            // no layout to do it with; quiet when nothing differs.
            let doc = &app.session.doc;
            let device = play
                .device
                .as_deref()
                .and_then(mastik_core::presets::device_size);
            if let (Some(d), Some(name)) = (device, play.device.as_deref()) {
                let note = match play.landscape {
                    true => format!("{name}, turned: {} × {}", d.height, d.width),
                    false => format!("{name}: {} × {}", d.width, d.height),
                };
                ui::selection_note(ui, &note);
            }
            if lays_out_screen(&play) {
                let flows = doc.page(page).map(|p| p.flows.clone()).unwrap_or_default();
                let flat = flows.iter().position(|f| {
                    doc.get(f.value.start)
                        .is_some_and(|n| n.display().is_none())
                });
                if let Some(i) = flat {
                    ui::selection_note(
                        ui,
                        &format!(
                            "{}'s start frame has no layout; it keeps its children where drawn",
                            crate::private::flow(&flows[i].value.name, i)
                        ),
                    );
                }
            }
            ui::labelled(ui, "Default transition", |ui| {
                let fields = app.transition_fields(ui, ("page-tr", page), play.transition, w, None);
                if let Some(t) = fields {
                    next = Some((
                        PagePlay {
                            transition: t,
                            ..play.clone()
                        },
                        "Default transition",
                    ));
                }
            });
        });
        if let Some((p, label)) = next {
            self.session.name_step(label, icon::INTERACTION);
            self.commit_edit(Transaction(vec![Operation::SetPagePlay {
                id: page,
                play: p,
            }]));
        }
    }
}
