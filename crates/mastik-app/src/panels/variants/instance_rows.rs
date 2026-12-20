//! A variant's and an instance's rows inside the Component card: the variant
//! dropdowns, each component property's row with its override mark, the nested
//! instances' groups it shows, and the *Chosen by* note and *Show properties* switch.

use super::*;

/// An instance's rows' writes in one frame, each with the undo step it is
/// named, as the same act is named elsewhere.
#[derive(Default)]
struct Writes(Vec<(Transaction, &'static str, &'static str)>);

impl Writes {
    /// A property's value set.
    fn push(&mut self, tx: Transaction) {
        self.named(tx, "Property", icon::SLIDERS_HORIZONTAL);
    }

    /// A row's ↺, when it has one.
    fn extend(&mut self, reset: Option<Transaction>) {
        if let Some(tx) = reset {
            self.named(tx, "Reset", icon::ARROW_COUNTER_CLOCKWISE);
        }
    }

    fn named(&mut self, tx: Transaction, label: &'static str, glyph: &'static str) {
        self.0.push((tx, label, glyph));
    }
}

impl MastikApp {
    /// A variant's rows inside the Component card: one dropdown per
    /// property — choosing a value moves this main to that combination, a taken
    /// one showing the clash rather than being refused — and the clash note.
    pub(in crate::panels) fn variant_rows(&mut self, ui: &mut egui::Ui, main: NodeId) {
        let doc = &self.session.doc;
        let (Some(set), Some(m)) = (variant::set_of(doc, main), doc.get(main)) else {
            return;
        };
        let Some(vs) = doc.get(set).and_then(|s| s.set()).cloned() else {
            return;
        };
        let values = m.variant().to_vec();
        let mut out = None;
        let mut select = None;
        for (pi, p) in vs.props.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                row_label(ui, &p.name, None);
                let choices: Vec<Choice> = p
                    .values
                    .iter()
                    .map(|v| Choice {
                        label: v.clone(),
                        refused: None,
                    })
                    .collect();
                let current = p.values.iter().position(|v| Some(v) == values.get(pi));
                let w = ui.available_width();
                let shown = values.get(pi).map(String::as_str).unwrap_or("");
                if let Some(i) = dropdown(
                    ui,
                    ("variant-of", main, pi),
                    w,
                    shown,
                    &choices,
                    current,
                    None,
                ) {
                    let mut next = values.clone();
                    next[pi] = p.values[i].clone();
                    out = variant::set_values(doc, main, next);
                }
            });
        }
        let other = variant::clashes(doc, set)
            .into_iter()
            .find(|c| *c != main && doc.get(*c).is_some_and(|n| n.variant() == values));
        if let Some(o) = other {
            ui.horizontal(|ui| {
                // **Two words, the sentence in the tooltip** (§15 D1000, the
                // maintainer's look): *Another variant is also Large, Primary*
                // ran under *Select it* and was cut. A scope's own response is
                // never hovered, so the note's rect is sensed by hand.
                let row = note(ui, icon::WARNING, "Variant clash");
                ui.interact(
                    row.rect,
                    ui.scope_id().with("clash-tip"),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!(
                    "Another variant in this set is also {} — give each variant \
                         a combination of its own",
                    variant::derived_name(&values)
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = "Select it";
                    let w = ui::action_button_w(ui.ctx(), label);
                    if ui::action_button(
                        ui,
                        icon::SELECTION_ALL,
                        label,
                        FieldButton::Off,
                        egui::vec2(w, ui::CONTROL_H),
                    )
                    .clicked()
                    {
                        select = Some(o);
                    }
                });
            });
        }
        if let Some(tx) = out {
            self.session.name_step("Variant", icon::VARIANT_SET);
            self.commit_edit(tx);
        }
        if let Some(o) = select {
            self.session.selection.set_one(o);
        }
    }

    /// The rows an instance — or several sharing one owner — gets between the
    /// card's heading and *Reset all*: a dropdown per variant property,
    /// switching the instances (a missing combination greyed, with the reason),
    /// then each component property, with its override mark — and then **the
    /// nested instances it shows**, each under a sub-heading of its own with the
    /// same rows over its copies (§15 D988, 4M–4S).
    pub(in crate::panels) fn instance_rows(&mut self, ui: &mut egui::Ui, roots: &[NodeId]) {
        self.own_rows(ui, roots, false);
        self.shown_groups(ui, roots);
    }

    /// The groups of [`Self::instance_rows`] (4M–4S): one per nested instance the
    /// roots' owner shows, flattened across levels and named by the › path of
    /// the shown layers and the main the copy shows now (4P, 4Q). Over several
    /// roots a group matches by slot — its layers' name path — and a slot that
    /// shows different mains in them says so rather than guess which properties
    /// apply (4S). A group the instance hides dims, its rows read-only (4R — the
    /// line naming what hides it gone since §15 D1000); its dot still shows, and
    /// *Reset all* and ⋯ still reach it.
    ///
    /// **No Swap row inside a group**: the copy's swap is an outer swap
    /// property's row where one drives it, and otherwise is made from the copy's
    /// own card — the group holds the copy's own properties alone, a
    /// *Badge · Count* group drawn with *Count* and *Dot only* and nothing else. The
    /// main is named as its set where it is a variant — *Icon · Arrow right*, not
    /// the variant's derived *Regular* (4M).
    fn shown_groups(&mut self, ui: &mut egui::Ui, roots: &[NodeId]) {
        struct Group {
            path: Vec<String>,
            main: Option<String>,
            copies: Vec<NodeId>,
            hidden: Option<String>,
        }
        if roots.is_empty() {
            return;
        }
        let groups: Vec<Group> = {
            let doc = &self.session.doc;
            let per_root: Vec<Vec<variant::ShownNested>> = roots
                .iter()
                .map(|r| variant::shown_nested(doc, *r))
                .collect();
            let name_of = |id: NodeId| crate::private::layer(doc, id).into_owned();
            per_root[0]
                .iter()
                .filter_map(|g| {
                    let matched: Vec<&variant::ShownNested> = per_root
                        .iter()
                        .map(|gs| gs.iter().find(|h| h.key == g.key))
                        .collect::<Option<_>>()?;
                    let copies: Vec<NodeId> = matched.iter().map(|h| h.copy).collect();
                    let mains: Vec<Option<NodeId>> =
                        copies.iter().map(|c| component::main_of(doc, *c)).collect();
                    let same = mains.iter().all(|m| *m == mains[0]);
                    let hidden = roots
                        .iter()
                        .zip(&matched)
                        .find_map(|(r, h)| variant::hidden_by(doc, *r, h));
                    // A variant reads as its set.
                    let shown_as = |m: NodeId| name_of(variant::set_of(doc, m).unwrap_or(m));
                    Some(Group {
                        path: g.path.iter().map(|c| name_of(*c)).collect(),
                        main: same.then(|| mains[0].map(shown_as)).flatten(),
                        copies,
                        hidden,
                    })
                })
                .collect()
        };
        for g in groups {
            ui.add_space(4.0);
            // 4M's sub-heading: the instance's hexagon, then the path in the row
            // labels' type and the main a step fainter.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    egui::RichText::new(icon::HEXAGON)
                        .font(theme::icon_font(14.0))
                        .color(theme::text::muted()),
                );
                let path: Vec<&str> = g.path.iter().map(String::as_str).collect();
                ui::crumb(
                    ui,
                    &path,
                    g.main.as_deref(),
                    ui::CONTROL_PT,
                    theme::text::muted(),
                );
            });
            if g.main.is_none() {
                note(ui, icon::STACK, "Different mains");
                ui.label(
                    egui::RichText::new("Select one to edit its properties")
                        .size(ui::SMALL_PT)
                        .color(theme::text::dim()),
                );
                continue;
            }
            match &g.hidden {
                None => self.own_rows(ui, &g.copies, true),
                // **Dimmed and disabled, with no line saying so** (§15 D1000, the
                // maintainer's look: the faded rows are affordance enough). 4R's
                // *Hidden by …* caption went.
                Some(_) => {
                    ui.scope(|ui| {
                        ui.disable();
                        self.own_rows(ui, &g.copies, true);
                    });
                }
            }
        }
    }

    /// *Chosen by Icon*: a nested instance whose main a swap property
    /// sets says which, the main's own property inside a main, and *on Sign up*
    /// after it for a copy inside an outer instance. Nothing for an instance no
    /// swap property drives.
    pub(in crate::panels) fn chosen_by_note(&mut self, ui: &mut egui::Ui, root: NodeId) {
        let doc = &self.session.doc;
        let by_prop = |owner: NodeId, of: NodeId| {
            variant::bound_to(doc, owner, of, PropKind::Swap).map(|p| p.name.clone())
        };
        let found = match variant::owner_above(doc, root) {
            Some(owner) => by_prop(owner, root).map(|p| (p, None)),
            None => doc
                .get(root)
                .and_then(|n| n.parent())
                .and_then(|p| component::instance_root(doc, p))
                .and_then(|outer| {
                    variant::instance_properties(doc, outer)
                        .into_iter()
                        .find(|p| {
                            p.kind == PropKind::Swap
                                && variant::counterparts(doc, outer, p).contains(&root)
                        })
                        .map(|p| {
                            let on = doc
                                .get(outer)
                                .map(|_| crate::private::layer(doc, outer).into_owned());
                            (p.name.clone(), on)
                        })
                }),
        };
        let Some((prop, on)) = found else { return };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (text, ink) in [
                ("Chosen by".to_string(), theme::text::dim()),
                (prop, theme::text::strong()),
            ]
            .into_iter()
            .chain(on.map(|o| (format!("on {o}"), theme::text::dim())))
            {
                ui.label(egui::RichText::new(text).size(ui::SMALL_PT).color(ink));
            }
        });
    }

    /// *Show properties on instances*: on a nested instance inside a main,
    /// the switch that shows its own properties on every instance of the main —
    /// every variant's, in a set ([`variant::set_shown`]) — with a caption naming
    /// them. Nothing for an instance that is not a slot inside a main.
    pub(in crate::panels) fn show_switch(&mut self, ui: &mut egui::Ui, root: NodeId) {
        let doc = &self.session.doc;
        let Some(owner) = variant::owner_above(doc, root) else {
            return;
        };
        if !doc
            .get(root)
            .and_then(|n| n.link())
            .and_then(|l| doc.get(l))
            .is_some_and(|l| l.component())
        {
            return;
        }
        let on = variant::slot_is_shown(doc, root);
        let names = shown_names(doc, root);
        let owner_name = crate::private::layer(doc, owner).into_owned();
        let caption = match names.len() {
            0 => "Nothing to show yet: its main has no properties".to_string(),
            1 => format!("{} appears on every {owner_name}", names[0]),
            _ => format!("{} appear on every {owner_name}", names.join(", ")),
        };
        let resp = ui::switch_row(ui, "Show properties on instances", on).on_hover_text(
            "Show this instance's own properties on the card of every instance of its main",
        );
        ui.label(
            egui::RichText::new(caption)
                .size(ui::SMALL_PT)
                .color(theme::text::dim()),
        );
        if resp.clicked()
            && let Some(tx) = variant::set_shown(doc, &mut self.session.ids, root, !on)
        {
            self.session
                .name_step("Show properties on instances", icon::EYE);
            self.commit_edit(tx);
        }
    }

    /// The rows of [`Self::instance_rows`] for `roots` themselves. `group` when
    /// they are a shown group's copies, which draw no Swap row (4O, see
    /// [`Self::shown_groups`]).
    fn own_rows(&mut self, ui: &mut egui::Ui, roots: &[NodeId], group: bool) {
        let rev = self.session.revision();
        let doc = &self.session.doc;
        let Some(&first) = roots.first() else { return };
        let Some(main) = component::main_of(doc, first) else {
            return;
        };
        let Some(owner) = variant::owner_of_main(doc, main) else {
            return;
        };
        // **Every row's write, not the last one** (§15 D1008, the maintainer's
        // report): a text field commits on the frame it loses focus, which is the
        // frame a click on the switch below it lands, and one `Option` here kept
        // the switch's write and dropped the text typed into the field. Each is
        // committed in turn, its own undo step — the two touch different fields,
        // but for a text row's ↺ and its own field, where the ↺ wins (below).
        let mut out = Writes::default();
        let name_of = |id: NodeId| crate::private::layer(doc, id).into_owned();
        // The library's kits, for the swap pickers' headings: which kit a
        // vendored main is from, and whether the library can still find it.
        let kits = crate::kits::index::kits_in(&self.library, doc.meta().id.as_deref());
        // And their published states, for the mains a swap could vendor (§15
        // D1019) — only those read at the kit file's current time, as an accept
        // reads them, so a pick vendors what the version it records published.
        let shelves: Vec<Shelved> = kits
            .iter()
            .filter_map(|k| self.kit_shelf.current(k).map(|p| (k.clone(), p)))
            .collect();
        let swap_list = |copy: NodeId, filter: &str, preferred: &[NodeId], search: &str| {
            swap_list(doc, &kits, &shelves, copy, filter, preferred, search)
        };
        let mut kit_swap: Option<KitSwap> = None;
        // An image property's *Replace…*: the copy and the fill to give a file.
        let mut replace_picture: Option<(NodeId, usize)> = None;
        let mut swap_open = false;
        // **Swap**, on a nested copy inside an outer instance (§15 D983) — every
        // main of its kind, the session's: a swap property narrows this list for
        // an instance's users, and this row is the nested copy's own, with no
        // property to filter it. A swap is an override, marked and reset as one.
        // Not inside a shown group (4O).
        if !group && roots.iter().all(|r| swap::can_swap(doc, *r)) {
            let shows: Vec<Option<NodeId>> =
                roots.iter().map(|r| component::main_of(doc, *r)).collect();
            let mixed = shows.iter().any(|m| *m != shows[0]);
            let shown = match (mixed, shows[0]) {
                (true, _) => ui::MIXED_WORD.to_string(),
                (false, Some(m)) => name_of(m),
                (false, None) => String::new(),
            };
            let resets: Vec<mastik_core::Operation> = roots
                .iter()
                .filter(|r| doc.get(**r).is_some_and(|n| n.swap().is_some()))
                .map(|r| mastik_core::Operation::SetSwap { id: *r, swap: None })
                .collect();
            let slot = swap::slot_main(doc, first).map(name_of).unwrap_or_default();
            let mark = (!resets.is_empty()).then(|| super::overrides::OverrideMark {
                tip: format!("Reset to main · {slot}"),
                tx: Transaction(resets),
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if row_label(ui, "Swap", mark.as_ref()) {
                    out.extend(mark.as_ref().map(|m| m.tx.clone()));
                }
                let w = ui.available_width();
                let current = (!mixed).then_some(shows[0]).flatten();
                let options = |search: &str| swap_list(first, "", &[], search);
                let (pick, open) = swap_picker(
                    ui,
                    ("swap-pick", first),
                    w,
                    &shown,
                    current,
                    doc,
                    options,
                    None,
                );
                swap_open |= open;
                match pick {
                    Some(SwapTarget::Here(m)) => {
                        // A shown copy carries its variant values by name (4Q).
                        let ops: Vec<mastik_core::Operation> = roots
                            .iter()
                            .filter_map(|r| variant::swap_carrying(doc, *r, m))
                            .flat_map(|tx| tx.0)
                            .collect();
                        out.named(Transaction(ops), "Swap", icon::SWAP);
                    }
                    Some(SwapTarget::Kit {
                        kit,
                        published,
                        main,
                    }) => {
                        kit_swap = Some(KitSwap {
                            kit,
                            published,
                            main,
                            roots: roots.to_vec(),
                            prop: None,
                        });
                    }
                    None => {}
                }
            });
        }
        // **Main**, on an instance linked straight to a main: the same picker, but the
        // pick relinks (`variant::switch`), carrying overrides by name path. Not an
        // override, so no mark; not inside a shown group.
        if !group && roots.iter().all(|r| swap::can_relink(doc, *r)) {
            let shows: Vec<Option<NodeId>> =
                roots.iter().map(|r| component::main_of(doc, *r)).collect();
            let mixed = shows.iter().any(|m| *m != shows[0]);
            let shown = match (mixed, shows[0]) {
                (true, _) => ui::MIXED_WORD.to_string(),
                (false, Some(m)) => name_of(m),
                (false, None) => String::new(),
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                row_label(ui, "Main", None);
                let w = ui.available_width();
                let current = (!mixed).then_some(shows[0]).flatten();
                let options = |search: &str| swap_list(first, "", &[], search);
                let (pick, open) = swap_picker(
                    ui,
                    ("main-pick", first),
                    w,
                    &shown,
                    current,
                    doc,
                    options,
                    None,
                );
                swap_open |= open;
                if let Some(SwapTarget::Here(m)) = pick {
                    let ops: Vec<mastik_core::Operation> = roots
                        .iter()
                        .filter(|r| swap::can_relink_to(doc, **r, m))
                        .filter_map(|r| variant::switch(doc, *r, m, &mut self.session.ids))
                        .flat_map(|tx| tx.0)
                        .collect();
                    // The main it already shows relinks nothing.
                    if !ops.is_empty() {
                        out.named(Transaction(ops), "Swap", icon::SWAP);
                    }
                }
            });
        }
        let switchable = roots.iter().all(|r| variant::can_switch(doc, *r));
        if let Some(set) = variant::set_of(doc, main)
            && let Some(vs) = doc.get(set).and_then(|s| s.set()).cloned()
        {
            let mains: Vec<NodeId> = roots
                .iter()
                .filter_map(|r| component::main_of(doc, *r))
                .collect();
            for (pi, p) in vs.props.iter().enumerate() {
                let shown_of = |m: &NodeId| doc.get(*m).and_then(|n| n.variant().get(pi).cloned());
                let first_value = shown_of(&mains[0]);
                let mixed = mains.iter().any(|m| shown_of(m) != first_value);
                let shown = if mixed {
                    ui::MIXED_WORD.to_string()
                } else {
                    first_value.clone().unwrap_or_default()
                };
                // A value is offered where every instance has somewhere to go.
                let choices: Vec<Choice> = p
                    .values
                    .iter()
                    .map(|v| {
                        let missing = mains
                            .iter()
                            .find(|m| variant::switch_target(doc, **m, pi, v).is_none());
                        Choice {
                            label: v.clone(),
                            refused: missing.map(|m| {
                                let mut want = doc
                                    .get(*m)
                                    .map(|n| n.variant().to_vec())
                                    .unwrap_or_default();
                                if let Some(slot) = want.get_mut(pi) {
                                    *slot = v.clone();
                                }
                                format!(
                                    "No {} variant in {}",
                                    variant::derived_name(&want),
                                    crate::private::layer(doc, set)
                                )
                            }),
                        }
                    })
                    .collect();
                let current = (!mixed)
                    .then(|| {
                        p.values
                            .iter()
                            .position(|v| Some(v) == first_value.as_ref())
                    })
                    .flatten();
                // **A nested copy's choice is a swap, so an override, and its
                // dropdown draws the dot** (§15 D988, reversing D983's build,
                // which drew none): against the slot's own main's value for
                // the property of that name, reset within the set the copy shows
                // now. A root linked straight to a main has none — *"a variant
                // choice is never an override"* there (§15 D982).
                let states: Vec<(String, bool)> = roots
                    .iter()
                    .filter_map(|r| variant::nested_variant_state(doc, *r, pi))
                    .collect();
                let mark = states.iter().any(|(_, d)| *d).then(|| {
                    let source = states
                        .iter()
                        .find(|(_, d)| *d)
                        .map(|(s, _)| s.clone())
                        .unwrap_or_default();
                    super::overrides::OverrideMark {
                        tip: format!("Reset to main · {source}"),
                        tx: Transaction(
                            roots
                                .iter()
                                .filter_map(|r| variant::nested_variant_reset(doc, *r, pi))
                                .flat_map(|t| t.0)
                                .collect(),
                        ),
                    }
                });
                // A list's template takes the variant its row names, so it has
                // nothing to pick and no override to reset.
                let filled = filled_column(
                    doc,
                    roots,
                    &mastik_core::list::Target::Variant(p.name.clone()),
                )
                .map(|(col, set)| filled_tip(&col, &set));
                let mark = mark.filter(|_| filled.is_none());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let label = egui::Rect::from_min_size(
                        ui.cursor().min,
                        egui::vec2(LABEL_W, ui::CONTROL_H),
                    );
                    if row_label(ui, &p.name, mark.as_ref()) {
                        out.extend(mark.as_ref().map(|m| m.tx.clone()));
                    }
                    // The interaction state's label says what a pick does in code.
                    if p.is_interaction() {
                        let rest = variant::rest_value(doc, set, pi).unwrap_or_default();
                        ui.interact(
                            label,
                            ui.scope_id().with(("state-tip", pi)),
                            egui::Sense::hover(),
                        )
                        .on_hover_text(format!(
                            "In code the browser sets {}. Pick one here to draw it, and \
                                 to force it in the export; {rest} leaves it to the browser",
                            p.name
                        ));
                    }
                    let w = ui.available_width();
                    let refuse = filled
                        .as_deref()
                        .or((!switchable).then_some("Only an instance or a nested copy switches"));
                    if let Some(i) = dropdown(
                        ui,
                        ("variant-pick", first, pi),
                        w,
                        &shown,
                        &choices,
                        current,
                        refuse,
                    ) {
                        let value = p.values[i].clone();
                        let mut ops = Vec::new();
                        for (r, m) in roots.iter().zip(&mains) {
                            let Some(to) = variant::switch_target(doc, *m, pi, &value) else {
                                continue;
                            };
                            if to == *m {
                                continue;
                            }
                            if let Some(tx) = variant::switch(doc, *r, to, &mut self.session.ids) {
                                ops.extend(tx.0);
                            }
                        }
                        out.named(Transaction(ops), "Variant", icon::VARIANT_SET);
                    }
                });
            }
        }
        // Component properties, from the owner — not its showing, which is the
        // groups after these rows (`shown_groups`).
        let props: Vec<Keyed<Property>> = doc
            .get(owner)
            .map(|o| o.props().to_vec())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.kind != PropKind::Nested)
            .collect();
        // Each row's readings from `PropCache` while the document is unchanged,
        // and its reset built only for a row that is overridden — the mark and
        // its ↺ are the reset's only readers. Uncached and unconditional, the two
        // weighed on every frame with hundreds of instances selected.
        let cache = self.caches.prop.at(rev);
        for p in &props {
            let states: Vec<(PropValue, bool)> = roots
                .iter()
                .filter_map(|r| {
                    cache
                        .states
                        .entry((*r, p.id))
                        .or_insert_with(|| {
                            #[cfg(test)]
                            crate::panels::component::count(|c| c.state += 1);
                            variant::property_state(doc, *r, p)
                        })
                        .clone()
                })
                .collect();
            let Some((value, _)) = states.first().cloned() else {
                continue;
            };
            let mixed = states.iter().any(|(v, _)| *v != value);
            let overridden = states.iter().any(|(_, o)| *o);
            let mark = overridden.then(|| {
                let (tip, reset) = cache
                    .marks
                    .entry((roots.to_vec(), p.id))
                    .or_insert_with(|| {
                        #[cfg(test)]
                        crate::panels::component::count(|c| c.reset += 1);
                        let default = main_default(doc, main, p);
                        (
                            format!("Reset to main · {}", say(doc, &default)),
                            variant::reset_property(doc, roots, p),
                        )
                    })
                    .clone();
                super::overrides::OverrideMark {
                    tip,
                    tx: Transaction(reset),
                }
            });
            let reset = || mark.as_ref().map(|m| m.tx.clone());
            // On a list's template a filled property shows its column, read-only.
            let target = mastik_core::list::Target::Prop(p.id);
            if let Some((col, set)) = filled_column(doc, roots, &target) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    row_label(ui, &p.name, None);
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), ui::CONTROL_H),
                        egui::Sense::hover(),
                    );
                    let id = ui.scope_id().with(("prop-filled", first, p.id));
                    super::binding::chip(ui, rect, id, &col, &filled_tip(&col, &set), false);
                });
                continue;
            }
            match p.kind {
                // Filtered out above: a showing has no value to draw.
                PropKind::Nested => {}
                PropKind::Boolean => {
                    let on = matches!(value, PropValue::Boolean(true));
                    // **Every layer the property views bound, the switch sits in
                    // the capsule** (§15 D1060), the *Mixed* rule as the fields
                    // keep it (§15 D1045): one variable, the chip's tooltip —
                    // *name · value · Mode*, or *name · Mixed* where modes give
                    // the layers different values; several, the capsule over the
                    // switch or *Mixed* with their names listed. A binding on
                    // some and not others draws none, D130's plain row.
                    let chip = cache
                        .chips
                        .entry((roots.to_vec(), p.id))
                        .or_insert_with(|| bound_chip(doc, roots, p, mixed, |n| n.visible_var()))
                        .clone()
                        .map(|(_, tip)| tip);
                    let (resp, reset_hit) = toggle_row(
                        ui,
                        &p.name,
                        (!mixed).then_some(on),
                        mark.as_ref(),
                        chip.is_some(),
                    );
                    if reset_hit {
                        out.extend(reset());
                    }
                    // **What the click does, said truly**: over a *Mixed* row it
                    // shows every layer, and only those it changes — the hidden
                    // ones — detach; the shown keep their binding
                    // (`variant::set_property` writes against what shows).
                    let verb = if mixed {
                        "Click to show all; the hidden ones detach"
                    } else {
                        "Click to toggle and detach"
                    };
                    let tip = match (&chip, &mark) {
                        (Some(c), Some(m)) => Some(format!("{c}\n{verb}\n{}", m.tip)),
                        (Some(c), None) => Some(format!("{c}\n{verb}")),
                        (None, Some(m)) => Some(m.tip.clone()),
                        (None, None) => None,
                    };
                    let resp = match tip {
                        Some(t) => resp.on_hover_text(t),
                        None => resp,
                    };
                    if resp.clicked() {
                        let next = if mixed { true } else { !on };
                        // Each bound layer the click changes detached in the edit
                        // itself, the detach the tooltip promises — asked for, so
                        // the floating status says nothing (§15 D1071).
                        out.push(Transaction(variant::set_property_detaching(
                            doc,
                            roots,
                            p,
                            &PropValue::Boolean(next),
                        )));
                    }
                }
                PropKind::Text => {
                    let text_chip = cache
                        .chips
                        .entry((roots.to_vec(), p.id))
                        .or_insert_with(|| bound_chip(doc, roots, p, mixed, |n| n.text_vars()[0]))
                        .clone();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // 🚨 **The ↺ is the user's last act, and wins**:
                        // clicking it with text typed into this row's own field
                        // commits that field on the same frame, after the
                        // reset, and put the typing back over it — two undo
                        // steps whose sum was the reset lost. The two are one field, the
                        // case D1008's "different fields" left out.
                        let reset_clicked = row_label(ui, &p.name, mark.as_ref());
                        if reset_clicked {
                            out.extend(reset());
                        }
                        let text = match &value {
                            PropValue::Text(t) => t.clone(),
                            _ => String::new(),
                        };
                        let w = ui.available_width();
                        let id = ui.scope_id().with(("prop-text", first, p.name.as_str()));
                        // **Every layer it views bound, the row is the chip**
                        // (D1038 (d), §15 D1070's amendment) — the property a view
                        // over the field (D982), so it shows what the Type card's
                        // Content row shows: `Backspace` or the × detaches each
                        // to the string it draws, and a key typed starts the
                        // text that replaces it, held under `retype` until the
                        // field commits it (which detaches, `keep_text_bindings`)
                        // or `Escape` gives the chip back.
                        let retype_id = id.with("retype");
                        let retype = ui.data(|d| d.get_temp::<String>(retype_id));
                        if let (Some((label, tip)), None) = (&text_chip, &retype) {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(w, ui::CONTROL_H),
                                egui::Sense::hover(),
                            );
                            let tip = match &mark {
                                Some(m) => format!("{tip}\n{}", m.tip),
                                None => tip.clone(),
                            };
                            let got =
                                super::binding::chip(ui, rect, id.with("chip"), label, &tip, true);
                            if reset_clicked {
                                return;
                            }
                            if got.detach {
                                let ops: Vec<_> = roots
                                    .iter()
                                    .flat_map(|r| variant::counterparts(doc, *r, p))
                                    .flat_map(|c| {
                                        mastik_core::build::detach_text_ops(doc, c, CONTENT_ONLY)
                                    })
                                    .collect();
                                out.push(Transaction(ops));
                            } else if let Some(t) = got.typed {
                                ui.data_mut(|d| d.insert_temp(retype_id, t));
                            }
                            return;
                        }
                        // Content, not a name: as typed, empty allowed (§15
                        // D1003 (10)); over a mixed selection *Mixed* is the
                        // hint and the field starts empty.
                        let rules = Rules {
                            hint: "",
                            name: false,
                            mixed: mixed && retype.is_none(),
                        };
                        // A retype starts at its first key and commits against the
                        // text the chip stood for, so a buffer holding only that key
                        // still commits.
                        let seed = retype.clone().unwrap_or_else(|| text.clone());
                        let (resp, committed) = committed_field_from(
                            ui,
                            id,
                            &seed,
                            &text,
                            egui::vec2(w, ui::CONTROL_H),
                            rules,
                        );
                        if retype.is_some() {
                            let focused = ui.memory(|m| m.has_focus(resp.id));
                            if !focused && !resp.lost_focus() {
                                resp.request_focus();
                                super::binding::caret_to_end(ui.ctx(), resp.id, &seed);
                            } else if resp.lost_focus() {
                                ui.data_mut(|d| d.remove::<String>(retype_id));
                            }
                        }
                        if let Some(t) = committed
                            && !reset_clicked
                        {
                            // **Detached first, as the Content chip's retype is**
                            // (§15 D1071's amendment): a bound copy this text
                            // changes is detached in the edit itself, so the
                            // detach is the one asked for and the floating status
                            // says nothing — left to `keep_text_bindings`, the
                            // same key said *Detached copy/cta* here and nothing
                            // on the Type card.
                            out.push(Transaction(variant::set_property_detaching(
                                doc,
                                roots,
                                p,
                                &PropValue::Text(t),
                            )));
                        }
                    });
                }
                // An instance swap (§15 D983): the mains the property's filter
                // offers, searched; a pick swaps each instance's copy.
                PropKind::Swap => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if row_label(ui, &p.name, mark.as_ref()) {
                            out.extend(reset());
                        }
                        let shown = match (&value, mixed) {
                            (_, true) => ui::MIXED_WORD.to_string(),
                            (PropValue::Swap(m), false) => name_of(*m),
                            _ => String::new(),
                        };
                        let current = match (&value, mixed) {
                            (PropValue::Swap(m), false) => Some(*m),
                            _ => None,
                        };
                        let copy = variant::counterparts(doc, first, p).first().copied();
                        let w = ui.available_width();
                        let options = |search: &str| {
                            copy.map(|c| swap_list(c, &p.filter, &p.preferred, search))
                                .unwrap_or_default()
                        };
                        let salt = ("prop-swap", first, p.id);
                        let (pick, open) =
                            swap_picker(ui, salt, w, &shown, current, doc, options, None);
                        swap_open |= open;
                        match pick {
                            Some(SwapTarget::Here(m)) => {
                                out.push(Transaction(variant::set_property(
                                    doc,
                                    roots,
                                    p,
                                    &PropValue::Swap(m),
                                )));
                            }
                            Some(SwapTarget::Kit {
                                kit,
                                published,
                                main,
                            }) => {
                                kit_swap = Some(KitSwap {
                                    kit,
                                    published,
                                    main,
                                    roots: roots.to_vec(),
                                    prop: Some(p.clone()),
                                });
                            }
                            None => {}
                        }
                    });
                }
                // A picture: the document's pictures to pick from, or *Replace…*
                // with a file, which the first copy's fill takes. The face leads
                // with the picture itself, as a fill row's chip does.
                PropKind::Image => {
                    let shows = match (&value, mixed) {
                        (PropValue::Image(_), false) => variant::counterparts(doc, first, p)
                            .first()
                            .and_then(|c| doc.get(*c))
                            .and_then(variant::image_of)
                            .map(|(_, r)| r.clone()),
                        _ => None,
                    };
                    let thumb = shows.and_then(|r| {
                        let images = self.canvas.images();
                        self.thumbs.texture(ui.ctx(), images, &r, ui::FACE_SWATCH)
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if row_label(ui, &p.name, mark.as_ref()) {
                            out.extend(reset());
                        }
                        let current = match (&value, mixed) {
                            (PropValue::Image(id), false) => Some(id.clone()),
                            _ => None,
                        };
                        let shown = match &current {
                            Some(id) => crate::panels::picture_words(doc, id),
                            None => ui::MIXED_WORD.to_string(),
                        };
                        let mut pictures: Vec<mastik_core::ImageId> =
                            doc.images().map(|(id, _)| id.clone()).collect();
                        pictures.sort_by(|a, b| a.0.cmp(&b.0));
                        let w = ui.available_width();
                        let mut pick = None;
                        let mut replace = false;
                        let target = image_replace_target(doc, roots, p);
                        let one_layer = target.is_some();
                        let face = match thumb {
                            Some(_) => ui::swatch_face_text(&shown),
                            None => ui::glyph_and_text(icon::IMAGE, &shown),
                        };
                        let salt = ("prop-image", first, p.id);
                        let combo = ui::fitted_combo(ui, salt, w, face, &shown, |ui| {
                            ui::menu_rows(ui);
                            for id in &pictures {
                                let on = current.as_ref() == Some(id);
                                let words = crate::panels::picture_words(doc, id);
                                if ui.selectable_label(on, words).clicked() && !on {
                                    pick = Some(id.clone());
                                }
                            }
                            ui::menu_sep(ui);
                            // The file lands on one layer, so it waits for one.
                            if ui::menu_action(ui, one_layer, icon::SWAP, "Replace…", &|on| {
                                if on {
                                    "Pick a file to show here, keeping the framing".into()
                                } else {
                                    "Replacing works on one layer at a time".into()
                                }
                            }) {
                                replace = true;
                            }
                        });
                        if let Some(id) = thumb {
                            let paint = ui::Swatch::Picture { id, alpha: 1.0 };
                            let ground = theme::color::field();
                            ui::face_swatch(ui, combo.response.rect, ground, paint);
                        }
                        if let Some(id) = pick {
                            out.push(Transaction(variant::set_property(
                                doc,
                                roots,
                                p,
                                &PropValue::Image(id),
                            )));
                        }
                        if replace {
                            replace_picture = target;
                        }
                    });
                }
            }
        }
        // A label's *Push ‹property› to main* reaches here as that row's reset.
        let push = crate::ui::take_push(&self.egui_ctx);
        for (tx, label, glyph) in out.0.into_iter().filter(|(t, ..)| !t.0.is_empty()) {
            if push {
                self.push_from_reset(tx, true);
                continue;
            }
            self.session.name_step(label, glyph);
            self.commit_edit(tx);
        }
        // While a swap list is open, the library's kits are read, so their mains
        // not used here join it once loaded (§15 D1019); free when held.
        if swap_open {
            for k in &kits {
                self.kit_shelf.ask(k);
            }
        }
        if let Some(s) = kit_swap {
            self.swap_to_kit(s);
        }
        if let Some((copy, fill)) = replace_picture {
            self.replace_image_action(copy, crate::panels::PaintSlot::Fill(fill), true);
        }
    }
}
