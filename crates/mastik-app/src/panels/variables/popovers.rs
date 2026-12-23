//! The popovers that take the variable menu's place — *Scope…*, *Bind other
//! uses…* and *Generate scale…* — and the offer line under an extracted variable.

use super::*;

/// The width of the popovers that take the variable menu's place: *Scope…*,
/// *Bind other uses…* and *Generate scale…*.
pub(super) const POPOVER_W: f32 = 300.0;

/// Those popovers' inset on both sides, a menu row's: their titles, labels,
/// fields, boxes, counts and foot lines all keep it, while list rows run edge to
/// edge as a menu's do.
pub(super) const POPOVER_INSET: f32 = ui::MENU_ROW_INSET;

/// `add` drawn at [`POPOVER_INSET`] from both sides of a variable popover.
fn popover_inset<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inset = ui
        .available_rect_before_wrap()
        .shrink2(egui::vec2(POPOVER_INSET, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inset), add)
        .inner
}

/// A line of words in a variable popover, wrapping at its inset.
fn popover_line(ui: &mut egui::Ui, text: egui::RichText) {
    popover_inset(ui, |ui| ui.add(egui::Label::new(text).wrap()));
}

/// A variable popover's title: what it does, to which variable.
fn popover_title(ui: &mut egui::Ui, title: &str) {
    popover_line(
        ui,
        egui::RichText::new(title)
            .size(ui::CONTROL_PT)
            .color(theme::text::strong()),
    );
}

/// A [`ui::switch_row`] at a variable popover's inset: the row sets its label
/// flush with its rect. Every switch list's height, so two stack at the pitch
/// Settings and the Appearance card keep.
fn popover_switch(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    popover_inset(ui, |ui| ui::switch_row(ui, label, on))
}

/// The scope popover's height in menu rows for `v`'s kind — fixed per kind,
/// so it never resizes while boxes are ticked.
pub(super) fn scope_rows(v: Option<&Variable>) -> f32 {
    let Some(v) = v else { return 2.0 };
    let fields = Field::of_kind(v.kind).count() as f32;
    let groups = match v.kind {
        VarKind::Number => 5.0,
        _ => 0.0,
    };
    // Head, *Every … field*, the rows and their headings, the two footer lines.
    2.5 + fields + groups * 0.9 + 2.0
}

/// *Bind other uses*'s list at its tallest, in menu rows: past it the fields
/// scroll inside the popover rather than growing it.
pub(super) const BIND_LIST_ROWS: f32 = 10.0;

impl MastikApp {
    /// *Bind other uses…*'s popover, in the variable menu's place: what was
    /// searched, the fields grouped by family — the scope's own first and
    /// ticked, any other unticked under a heading saying it widens the scope —
    /// and *Cancel* / *Bind N*. A row's hover outlines its layer on the canvas
    /// and a double-click goes to it. Answers whether it closes.
    pub(super) fn bind_popover(
        &self,
        ui: &mut egui::Ui,
        b: &mut Browser,
        acts: &mut Vec<Act>,
    ) -> bool {
        let doc = &self.session.doc;
        let table = doc.variables();
        let Some(list) = b.bind.as_mut() else {
            return true;
        };
        let Some(v) = table.get(list.var) else {
            return true;
        };
        popover_title(ui, &format!("Bind {} to its other users", v.name));
        let value = table
            .collection_of(v.id)
            .and_then(|c| c.default_mode())
            .and_then(|m| table.resolve(v.id, m));
        let what = value.clone().map(value_text).unwrap_or_default();
        let opacity = match value {
            Some(Value::Color(_)) => " at any opacity",
            _ => "",
        };
        popover_line(
            ui,
            egui::RichText::new(format!(
                "Fields drawing {what}{opacity}, on every page, in the modes in force there"
            ))
            .size(ui::SMALL_PT)
            .color(theme::text::dim()),
        );
        ui::menu_sep(ui);
        // The scope's own families first, each in the scope popover's order.
        let own = |f: Field| v.scope.is_none_or(|s| s.contains(f));
        let mut families: Vec<Field> = Vec::new();
        for u in &list.uses {
            if !families.contains(&u.field) {
                families.push(u.field);
            }
        }
        let order = |f: &Field| Field::ALL.iter().position(|x| x == f).unwrap_or(0);
        families.sort_by_key(|f| (!own(*f), order(f)));
        let mut hover = None;
        // Placed by `menu_place` from its painted size, so the cap alone bounds it.
        ui::fit_scroll(ui, "bind-others", BIND_LIST_ROWS * MENU_ROW_H, |ui| {
            list.pace.track_in(ui, 0.0);
            let points = list.pace.points(ui.ctx());
            let w = ui.available_width();
            for f in &families {
                let n = list.uses.iter().filter(|u| u.field == *f).count();
                let (head, _) = ui.allocate_exact_size(
                    egui::vec2(w, super::binding::FACE_HEAD_H),
                    egui::Sense::hover(),
                );
                let p = ui.painter();
                let y = head.bottom() - 7.0;
                ui::paint_eyebrow(
                    p,
                    egui::pos2(head.left() + POPOVER_INSET, y),
                    egui::Align2::LEFT_CENTER,
                    &format!("{} · {n}", field_label(*f)),
                );
                if !own(*f) {
                    p.text(
                        egui::pos2(head.right() - POPOVER_INSET, y),
                        egui::Align2::RIGHT_CENTER,
                        "widens its scope",
                        egui::FontId::proportional(ui::CAPTION_PT),
                        theme::text::muted(),
                    );
                }
                for (i, u) in list.uses.iter().enumerate() {
                    if u.field != *f {
                        continue;
                    }
                    let id = u.key.at();
                    let Some(node) = doc.get(id) else { continue };
                    let tick = match u.why_not {
                        Some(_) => ui::Tick::Dead,
                        None => ui::Tick::Open(list.on[i]),
                    };
                    let glyph = crate::ui::node_glyph(node).0;
                    let resp = ui::tick_row(
                        ui,
                        w,
                        tick,
                        ui::RowMark::Glyph(glyph),
                        &crate::private::layer(doc, id),
                        ui::RowTail::Text(u.tail.clone()),
                        u.why_not.as_deref(),
                    );
                    // Outlined only where the canvas shows it, and not for a row
                    // passing under a still pointer.
                    if resp.hovered() && points && doc.page_of(id) == Some(self.session.page) {
                        hover = Some(id);
                    }
                    if u.why_not.is_some() {
                        continue;
                    }
                    if ui::double_clicked(ui, &resp) {
                        // The double-click's first press flipped the
                        // tick; a reveal leaves it as it was. Flipped
                        // back alone, any row that press ticked or
                        // unticked with it keeps the ticks whole.
                        list.on[i] = !list.on[i];
                        acts.push(Act::Reveal(id));
                    } else if resp.clicked() {
                        super::bind_others::toggle(&list.uses, &mut list.on, i);
                    }
                }
            }
        });
        ui::menu_sep(ui);
        let keys = super::bind_others::to_bind(&list.uses, &list.on);
        let bind = format!("Bind {}", keys.len());
        let state = match keys.is_empty() {
            true => ui::FieldButton::Disabled,
            false => ui::FieldButton::Primary,
        };
        let why = keys.is_empty().then_some("Tick a field to bind it");
        let var = list.var;
        b.bind_hover = hover;
        let buttons = [("Cancel", ui::FieldButton::Off), (bind.as_str(), state)];
        match crate::ui::footer_row_noted(ui, &buttons, why) {
            Some(0) => true,
            Some(_) => {
                acts.push(Act::BindUses(var, keys));
                true
            }
            None => false,
        }
    }

    /// *Generate scale…*, in the variable menu's place: the scale's name and how
    /// many steps, the step the source lands on, the ramp it would make, whether
    /// the source is kept exact, and what generating would make and update.
    /// Whether it closed.
    pub(super) fn scale_popover(
        &self,
        ui: &mut egui::Ui,
        b: &mut Browser,
        acts: &mut Vec<Act>,
    ) -> bool {
        let table = self.session.doc.variables();
        let Some(d) = b.scale.as_mut() else {
            return true;
        };
        let Some((c, _, base)) = var::scale_source(table, d.var) else {
            return true;
        };
        let source = table.get(d.var).map_or("", |v| v.name.as_str());
        popover_title(ui, &format!("Generate a scale from {source}"));
        ui::menu_sep(ui);
        // The body at a popover's section pitch, not the menu rows' 1pt.
        let body = ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ui::POPOVER_SECTION_GAP;
            self.scale_body(ui, d, base, c, acts)
        });
        let drop = body.inner;
        if d.pinned(source).is_some() {
            b.scale_steps = None;
        } else if drop.clicked() {
            b.scale_steps = match b.scale_steps {
                Some(_) => None,
                None => Some(drop.rect),
            };
        } else if b.scale_steps.is_some() {
            b.scale_steps = Some(drop.rect);
        }
        ui::menu_sep(ui);
        // What generating would do, or why it cannot.
        let keep = oklch::scale_subset(d.steps);
        let steps: Vec<u16> = keep.iter().map(|i| oklch::SCALE_STEPS[*i]).collect();
        let names = var::scale_names(table, c, &d.name, &steps);
        let refusal = names
            .iter()
            .find_map(|(n, held)| match held {
                Some(id) if table.kind_of(*id) != Some(VarKind::Color) => {
                    Some(format!("{n} is not a colour variable."))
                }
                _ => var::name_refusal(table, c, n, *held),
            })
            .or_else(|| {
                d.name
                    .trim()
                    .is_empty()
                    .then(|| "A scale needs a name.".into())
            });
        // The source is never rewritten, so it is no update.
        let taken: Vec<&str> = names
            .iter()
            .filter(|(_, held)| held.is_some_and(|h| h != d.var))
            .map(|(n, _)| n.as_str())
            .collect();
        let into = table.collection(c).map_or("", |c| c.name.as_str());
        let n = names
            .iter()
            .filter(|(_, held)| *held != Some(d.var))
            .count();
        let (says, ink, tip) = match (&refusal, taken.len()) {
            (Some(why), _) => (why.clone(), color::warn(), why.clone()),
            (None, 0) => (
                format!("{n} variables"),
                theme::text::faint(),
                format!("Makes {n} colour variables in {into}"),
            ),
            (None, k) => (
                format!("{n} variables · {k} updated"),
                theme::text::faint(),
                format!(
                    "Makes {} colour variables in {into}; updates {}",
                    n - k,
                    taken.join(", ")
                ),
            ),
        };
        let go = match refusal {
            Some(_) => ui::FieldButton::Disabled,
            None => ui::FieldButton::Primary,
        };
        let buttons = [("Cancel", ui::FieldButton::Off), ("Generate", go)];
        match popover_footer(ui, &buttons, refusal.as_deref(), &says, ink, &tip) {
            Some(0) => true,
            Some(_) => {
                let (anchor, exact) = d.lands(source);
                acts.push(Act::Scale(ScaleAsk {
                    var: d.var,
                    name: d.name.trim().to_owned(),
                    steps: d.steps,
                    anchor,
                    exact,
                    this_mode: d.this_mode,
                }));
                true
            }
            None => false,
        }
    }

    /// *Generate scale…*'s body, between its title and its footer: the name and
    /// *Steps*, *Source lands on*, the ramp and the switches. Answers the
    /// *Source lands on* value's response, for its list to hang from.
    fn scale_body(
        &self,
        ui: &mut egui::Ui,
        d: &mut ScaleDraft,
        base: Color,
        c: CollectionId,
        acts: &mut Vec<Act>,
    ) -> egui::Response {
        let (first, last) = scale_span(&oklch::scale_subset(d.steps));
        popover_inset(ui, |ui| {
            ui::labelled(ui, &format!("Name · /{first} – /{last}"), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    // The count takes a third: its prefix and two digits.
                    let steps_w = (ui.available_width() - ui::CARD_COL_GAP) / 3.0;
                    let name_w = ui.available_width() - ui::CARD_COL_GAP - steps_w;
                    let size = |w: f32| egui::vec2(w, ui::CONTROL_H);
                    ui::text_field(ui, size(name_w), &mut d.name, "Name");
                    let all = oklch::SCALE_STEPS.len();
                    let lo = oklch::SCALE_MIN_STEPS;
                    // Before the field: `value_field` applies this frame's drag
                    // inside the call that reports it.
                    let before = d.steps;
                    let mut n = d.steps as f64;
                    let resp = ui::value_field(
                        ui,
                        size(steps_w),
                        ui::Prefix::Label("Steps"),
                        &mut n,
                        ui::Scrub::whole(0.1).range(lo as f64..=all as f64),
                        |v| v.custom_formatter(ui::number(0)),
                    );
                    if resp.dragged() {
                        acts.push(Act::ScaleScrub(before));
                    }
                    resp.on_hover_text(
                        "How many steps: 10 drop 950, 9 and fewer spread over 100–900",
                    );
                    d.steps = (n.round() as usize).clamp(lo, all);
                });
            })
        });
        // Fewer steps may drop the one asked; the source lands on the nearest
        // kept, and the ask stays for a count that keeps it again. A source
        // named for a kept step lands there exact, whatever was asked.
        let keep = oklch::scale_subset(d.steps);
        let source = self.session.doc.variables().get(d.var);
        let source_name = source.map_or("", |v| v.name.as_str());
        let (landed, exact) = d.lands(source_name);
        let pinned = d.pinned(source_name).map(|at| {
            format!(
                "{source_name} is this scale's {}, so it keeps its colour there",
                oklch::SCALE_STEPS[at]
            )
        });
        let ramp = oklch::scale_kept(base, landed, exact, &keep);
        // The step the source lands on, chosen from a list under its value.
        let named = source
            .and_then(|v| var::named_step(&v.name, &d.name))
            .map(|i| oklch::nearest_kept(&keep, i));
        let nearest = oklch::nearest_kept(&keep, oklch::nearest_step(base));
        let step = oklch::SCALE_STEPS[landed];
        let (shown, chosen) = match (named == Some(landed), landed == nearest) {
            (true, _) => (format!("{step} · by its name"), false),
            (false, true) => (format!("{step} · by its lightness"), false),
            (false, false) => (step.to_string(), true),
        };
        let drop = popover_inset(ui, |ui| {
            // The switch rows' height and label, as the two under it.
            let (row, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), ui::SWITCH_ROW_H),
                egui::Sense::hover(),
            );
            ui::paint_switch_row_label(ui.painter(), row, "Source lands on", true);
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(layout), |ui| {
                ui.add_enabled_ui(pinned.is_none(), |ui| {
                    ui::head_drop(
                        ui,
                        ui::HeadDrop {
                            text: &shown,
                            strong: chosen,
                            tooltip: "The step the source colour becomes",
                        },
                    )
                })
                .inner
                .on_disabled_hover_text(pinned.as_deref().unwrap_or_default())
            })
            .inner
        });
        let lit = keep.iter().position(|i| *i == landed);
        popover_inset(ui, |ui| scale_ramp(ui, &ramp, lit));
        let exact_row = popover_inset(ui, |ui| {
            ui.add_enabled_ui(pinned.is_none(), |ui| {
                ui::switch_row(ui, "Keep the source exact", exact)
            })
            .inner
        });
        if exact_row.clicked() {
            d.exact = !d.exact;
        }
        if let Some(why) = &pinned {
            exact_row.on_disabled_hover_text(why);
        }
        let modes = self.session.doc.variables().collection(c);
        if modes.is_some_and(|c| c.modes.len() > 1)
            && popover_switch(ui, "This mode only", d.this_mode).clicked()
        {
            d.this_mode = !d.this_mode;
        }
        drop
    }
}

/// A variable popover's footer: `note` at the inset on the left, cut short of
/// the buttons with `tip` its hover, and the buttons against the right as
/// [`crate::ui::footer_row_noted`] lays them.
fn popover_footer(
    ui: &mut egui::Ui,
    buttons: &[(&str, ui::FieldButton)],
    why_not: Option<&str>,
    note: &str,
    ink: egui::Color32,
    tip: &str,
) -> Option<usize> {
    let row = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), ui::CONTROL_H),
    );
    let pressed = crate::ui::footer_row_noted(ui, buttons, why_not);
    let left = row.left() + POPOVER_INSET;
    let right = row.right() - crate::ui::footer_row_w(ui, buttons) - POPOVER_INSET;
    let mut job = egui::text::LayoutJob::simple_singleline(
        note.to_owned(),
        egui::FontId::proportional(ui::CAPTION_PT),
        ink,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(0.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    let at = egui::pos2(left, row.center().y - g.size().y / 2.0);
    let hit = egui::Rect::from_min_size(at, g.size());
    ui.painter().galley(at, g, ink);
    ui.interact(
        hit,
        ui.scope_id().with("popover-foot-note"),
        egui::Sense::hover(),
    )
    .on_hover_text(tip);
    pressed
}

/// *Generate scale…*'s first choices for the colour variable `var`: its name
/// less a numeric step, all eleven steps, landing on the step its name stands
/// at or else the step nearest its lightness (`variable::scale_anchor`), exact.
pub(super) fn scale_draft(table: &var::Variables, var: VarId) -> Option<ScaleDraft> {
    let (_, _, base) = var::scale_source(table, var)?;
    let name = &table.get(var)?.name;
    let stem = var::scale_stem(name);
    Some(ScaleDraft {
        var,
        name: stem.to_owned(),
        steps: oklch::SCALE_STEPS.len(),
        anchor: var::scale_anchor(name, stem, base),
        exact: true,
        this_mode: false,
    })
}

/// The first and last step names of the scale keeping `keep`
/// (`oklch::scale_subset`).
pub(super) fn scale_span(keep: &[usize]) -> (u16, u16) {
    let step = |i: Option<&usize>| i.map_or(0, |i| oklch::SCALE_STEPS[*i]);
    (step(keep.first()), step(keep.last()))
}

/// A scale's colours as swatches over their step names, the source's step
/// (`lit`) ringed; each swatch's hover gives its hex and its contrast on white
/// and on black.
fn scale_ramp(ui: &mut egui::Ui, ramp: &[(u16, Color)], lit: Option<usize>) {
    const CHIP_H: f32 = 34.0;
    // Room for the ring's 1.5pt outside the lit chip.
    const GAP: f32 = 4.0;
    let w = ui.available_width();
    let label_h = ui::CAPTION_PT + 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, CHIP_H + label_h), egui::Sense::hover());
    let n = ramp.len() as f32;
    let chip_w = (w - GAP * (n - 1.0)) / n;
    for (i, (step, colour)) in ramp.iter().enumerate() {
        let x = rect.left() + i as f32 * (chip_w + GAP);
        let chip = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(chip_w, CHIP_H));
        let p = ui.painter();
        // A colour chip's look, and the source ringed as the picker rings the
        // swatch in use.
        ui::paint_colour_chip(p, chip, ui::color_to_egui(*colour));
        if lit == Some(i) {
            ui::paint_chip_ring(p, chip, ui::colour_chip_radius(chip));
        }
        let ink = match lit == Some(i) {
            true => theme::color::text(),
            false => theme::text::dim(),
        };
        p.text(
            egui::pos2(chip.center().x, chip.bottom() + 2.0),
            egui::Align2::CENTER_TOP,
            step.to_string(),
            egui::FontId::proportional(ui::CAPTION_PT),
            ink,
        );
        let level = mastik_core::contrast::Level::Aa;
        let (white, black) = step_contrast(*colour);
        let tip = format!(
            "{} · {} on white · {} on black",
            ui::hex_of(*colour),
            level.format(white),
            level.format(black),
        );
        ui.interact(
            chip,
            ui.scope_id().with(("scale-step", i)),
            egui::Sense::hover(),
        )
        .on_hover_text(tip);
    }
}

/// A scale step's contrast on white and on black, a translucent step drawn over
/// each first, as text in it would be.
pub(super) fn step_contrast(colour: Color) -> (f64, f64) {
    use mastik_core::contrast::{drawn, ratio};
    let on = |ground: [f64; 3]| ratio(drawn(colour, 1.0, ground, ground), ground);
    (on([1.0; 3]), on([0.0; 3]))
}

/// *Scope…*: which fields `v` may bind. *Every … field* on is no scope — every
/// field of its kind but the families that must be named (flex direction and
/// wrap), which stay boxes of their own; off, a box per family, each counting the
/// layers bound there (the count selects them). Unticking a family with users,
/// or turning the switch on over a named one, warns first in the footer while
/// hovered and detaches on the click itself (`variable::scope_ops`); a number's
/// footer names the DTCG type the scope makes.
pub(super) fn scope_popover(
    ui: &mut egui::Ui,
    doc: &Document,
    v: &Variable,
    users: &BTreeMap<VarId, Vec<NodeId>>,
    acts: &mut Vec<Act>,
) {
    let t = doc.variables();
    let by_field = var::users_by_field(doc, v.id);
    let count = |f: Field| -> Vec<NodeId> {
        let mut who = by_field
            .iter()
            .find(|(x, _)| *x == f)
            .map(|(_, ids)| ids.clone())
            .unwrap_or_default();
        who.retain(|u| users.get(&v.id).is_some_and(|all| all.contains(u)));
        who
    };
    // Head: its kind's glyph, its name, its collection.
    ui.horizontal(|ui| {
        ui.add_space(POPOVER_INSET);
        ui.label(theme::icon_text(
            kind_glyph(v.kind),
            15.0,
            theme::text::dim(),
        ));
        ui.label(
            egui::RichText::new(&v.name)
                .size(ui::CONTROL_PT)
                .strong()
                .color(color::text()),
        );
        if let Some(c) = t.collection_of(v.id) {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(POPOVER_INSET);
                ui.label(
                    egui::RichText::new(&c.name)
                        .size(ui::SMALL_PT)
                        .color(theme::text::faint()),
                );
            });
        }
    });
    ui::menu_sep(ui);
    let every = v.scope.is_none();
    let every_label = format!("Every {} field", v.kind.word());
    let scope = v.scope.unwrap_or_else(|| every_field(v.kind));
    let mut warn: Option<String> = None;
    let switch = popover_switch(ui, &every_label, every);
    // On is no scope, which leaves out the families that must be named
    // (`Field::needs_scope`): turning it on detaches their bindings.
    if !every && switch.hovered() {
        let dropped: usize = Field::of_kind(v.kind)
            .filter(|f| f.needs_scope() && scope.contains(*f))
            .map(|f| count(f).len())
            .sum();
        warn = match dropped {
            0 => None,
            1 => Some(format!("{every_label} detaches 1 layer.")),
            n => Some(format!("{every_label} detaches {n} layers.")),
        };
    }
    if switch.clicked() {
        // Off leaves every box it bound ticked to start from.
        let next = match every {
            true => Some(every_field(v.kind)),
            false => None,
        };
        acts.push(Act::Scope(v.id, next));
    }
    ui::menu_sep(ui);
    let mut group: Option<&str> = None;
    for f in Field::of_kind(v.kind) {
        if let Some(g) = field_group(f)
            && group != Some(g)
        {
            group = Some(g);
            ui.add_space(2.0);
            popover_inset(ui, |ui| ui.label(ui::eyebrow(g)));
        }
        let on = scope.contains(f);
        let who = count(f);
        // A ticked row as *Bind other uses* draws them; while every field is in
        // scope the boxes are settled, not choices, but for the families no scope
        // leaves out, which stay a choice that names them.
        let settled = every && !f.needs_scope();
        let tick = match settled {
            true => ui::Tick::Fixed,
            false => ui::Tick::Open(on),
        };
        let tail = match who.is_empty() {
            true => ui::RowTail::None,
            false => ui::RowTail::Text(who.len().to_string()),
        };
        let w = ui.available_width();
        let resp = ui::tick_row(ui, w, tick, ui::RowMark::None, field_label(f), tail, None);
        let rect = resp.rect;
        // The count selects the layers bound there.
        let picked = if who.is_empty() {
            false
        } else {
            let r = egui::Rect::from_min_max(
                egui::pos2(rect.right() - 36.0, rect.top()),
                rect.right_bottom(),
            );
            let hit = ui.interact(r, resp.id.with("count"), egui::Sense::click());
            let hit = hit.on_hover_text(layers_label(who.len()));
            if hit.clicked() {
                acts.push(Act::Select(who.clone()));
            }
            hit.clicked()
        };
        if settled {
            continue;
        }
        if on && !who.is_empty() && resp.hovered() {
            warn = Some(match who.len() {
                1 => format!("Unticking {} detaches 1 layer.", field_label(f)),
                n => format!("Unticking {} detaches {n} layers.", field_label(f)),
            });
        }
        if resp.clicked() && !picked {
            acts.push(Act::Scope(v.id, Some(scope.with(f, !on))));
        }
    }
    ui::menu_sep(ui);
    let foot = |ui: &mut egui::Ui, text: String, ink: egui::Color32| {
        ui.horizontal(|ui| {
            ui.add_space(POPOVER_INSET);
            ui.label(egui::RichText::new(text).size(ui::SMALL_PT).color(ink));
        });
    };
    // Always the line's room, so the popover keeps its height.
    match warn {
        Some(w) => foot(ui, w, color::warn()),
        None => foot(ui, String::new(), theme::text::faint()),
    }
    if v.kind == VarKind::Number {
        let ty = match v.scope {
            Some(s) => mastik_export::dtcg::scope_type(Some(s)),
            None => "read from its bindings",
        };
        let line = match ty {
            "dimension" => "Exports as dimension · px".to_string(),
            "read from its bindings" => "Exports typed by what it binds".to_string(),
            other => format!("Exports as {other}"),
        };
        foot(ui, line, theme::text::dim());
    }
}

/// The line under a variable *Extract into variable…* just made, at its name's
/// inset: *Bind N other fields*, which binds what the list would start with
/// ticked in one click (it changes nothing on screen, and undoes), then
/// *Choose…*, which opens the list. With none ready (all locked, or of a family
/// the scope leaves out) it says how many draw the value instead. A line rather
/// than a dialog, so a run of extracts goes on uninterrupted.
pub(super) fn offer_line(
    ui: &mut egui::Ui,
    doc: &Document,
    v: &Variable,
    o: super::bind_others::Offer,
    w: f32,
    acts: &mut Vec<Act>,
) {
    let table = doc.variables();
    let what = table
        .collection_of(v.id)
        .and_then(|c| c.default_mode())
        .and_then(|m| table.resolve(v.id, m))
        .map(value_text)
        .unwrap_or_default();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, OFFER_H), egui::Sense::hover());
    let line =
        egui::Rect::from_x_y_ranges(rect.left() + name_indent(v)..=rect.right(), rect.y_range());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(line)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 10.0;
    if o.ready > 0 {
        let bind = format!("Bind {}", ui::count(o.ready, "other field"));
        let resp = ui::word_link(&mut child, &bind, false).on_hover_text(format!(
            "Bind the fields drawing {what} to this variable — nothing on screen changes"
        ));
        if resp.clicked() {
            acts.push(Act::BindReady(v.id));
        }
    } else {
        let words = match o.total {
            1 => format!("1 other field draws {what}"),
            n => format!("{n} other fields draw {what}"),
        };
        child.label(
            egui::RichText::new(words)
                .size(ui::SMALL_PT)
                .color(theme::text::dim()),
        );
    }
    let choose = ui::word_link(&mut child, "Choose…", true).on_hover_text(format!(
        "Pick which of the {} drawing {what} to bind",
        ui::count(o.total, "field")
    ));
    if choose.clicked() {
        acts.push(Act::OpenMenu(Menu::Bind(v.id), choose.rect.left_bottom()));
    }
}

/// The offer line's height: a line of words under its variable's row.
const OFFER_H: f32 = 22.0;
