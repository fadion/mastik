//! The Chart card's control kit: the commit every edit goes through, carried
//! to each chart the card writes, and the number fields, segments, switches
//! and dropdowns built on it.

use super::*;

impl MastikApp {
    /// Write `next` over chart `id`'s description as one undo step named `label`,
    /// unless it is what the chart already holds.
    pub(super) fn chart_commit(&mut self, id: NodeId, label: &'static str, next: Chart) {
        if self.session.doc.get(id).and_then(|n| n.chart()) == Some(&next) {
            return;
        }
        self.session.name_step(label, icon::CHART);
        let tx = self.chart_tx(id, next);
        self.commit_edit(tx);
    }

    /// `next` written over chart `id`, and the change carried to every other
    /// chart the card writes ([`MastikApp::chart_others`]): the kind, and each
    /// option that changed, each chart keeping its own data and the rest.
    pub(super) fn chart_tx(&self, id: NodeId, next: Chart) -> Transaction {
        let doc = &self.session.doc;
        let mut ops = Vec::new();
        if let Some(before) = doc.get(id).and_then(|n| n.chart()) {
            for other in &self.chart_others {
                let Some(own) = doc.get(*other).and_then(|n| n.chart()) else {
                    continue;
                };
                let mut carried = own.clone();
                if next.kind != before.kind {
                    carried = own.with_kind(next.kind);
                }
                carried.options =
                    chart::Options::carried(&before.options, &next.options, &own.options);
                if carried != *own {
                    ops.push(Operation::SetChart {
                        id: *other,
                        chart: Some(Box::new(carried)),
                    });
                }
            }
        }
        ops.insert(
            0,
            Operation::SetChart {
                id,
                chart: Some(Box::new(next)),
            },
        );
        Transaction(ops)
    }

    /// `set` applied to chart `id` (`chart` as the card shows it) and to each
    /// other chart the card writes ([`MastikApp::chart_others`]), each on its own
    /// description: a value read off the data (*Auto range*'s extent), a preset
    /// and one end of a range land as each chart's own, and a value the first
    /// chart already holds still reaches the others. The first chart's write
    /// leads, whether or not it changed; the others' only where they change.
    pub(super) fn chart_each_tx(
        &self,
        id: NodeId,
        chart: &Chart,
        set: impl Fn(&mut Chart),
    ) -> Transaction {
        self.chart_each_by_id_tx(id, chart, |_, c| set(c))
    }

    /// [`Self::chart_each_tx`] for a `set` that reads which chart it writes.
    pub(super) fn chart_each_by_id_tx(
        &self,
        id: NodeId,
        chart: &Chart,
        set: impl Fn(NodeId, &mut Chart),
    ) -> Transaction {
        let doc = &self.session.doc;
        let mut next = chart.clone();
        set(id, &mut next);
        let mut ops = vec![Operation::SetChart {
            id,
            chart: Some(Box::new(next)),
        }];
        for other in &self.chart_others {
            let Some(own) = doc.get(*other).and_then(|n| n.chart()) else {
                continue;
            };
            let mut next = own.clone();
            set(*other, &mut next);
            if next != *own {
                ops.push(Operation::SetChart {
                    id: *other,
                    chart: Some(Box::new(next)),
                });
            }
        }
        Transaction(ops)
    }

    /// [`Self::chart_each_tx`] committed as one undo step named `label`, unless
    /// it changes no chart.
    pub(super) fn chart_each(
        &mut self,
        id: NodeId,
        chart: &Chart,
        label: &'static str,
        set: impl Fn(&mut Chart),
    ) {
        let tx = self.chart_each_tx(id, chart, set);
        self.commit_chart_each(id, label, tx);
    }

    /// Commit `tx`, a [`Self::chart_each_tx`] led by chart `id`, as one undo
    /// step named `label`, unless it changes no chart.
    pub(super) fn commit_chart_each(&mut self, id: NodeId, label: &'static str, tx: Transaction) {
        let first_same = match tx.0.first() {
            Some(Operation::SetChart { chart: Some(c), .. }) => {
                self.session.doc.get(id).and_then(|n| n.chart()) == Some(&**c)
            }
            _ => true,
        };
        if first_same && tx.0.len() == 1 {
            return;
        }
        self.session.name_step(label, icon::CHART);
        self.commit_edit(tx);
    }

    /// A number field over one option: scrubbed, it previews; released or
    /// typed, it commits as `label`, each chart the card writes taking the
    /// number ([`Self::chart_each_tx`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_number(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        width: f32,
        prefix: &'static str,
        label: &'static str,
        scrub: Scrub,
        decimals: usize,
        get: impl Fn(&Chart) -> f64,
        set: impl Fn(&mut Chart, f64),
    ) -> egui::Response {
        let mut v = get(chart);
        let resp = ui::value_field(
            ui,
            egui::vec2(width, ui::CONTROL_H),
            Prefix::Label(prefix),
            &mut v,
            scrub,
            |d| d.custom_formatter(ui::number(decimals)),
        )
        .on_hover_text(label);
        let tx = self.chart_each_tx(id, chart, |c| set(c, v));
        self.named_valve(label, icon::CHART, &resp, tx);
        resp
    }

    /// [`Self::chart_number`] shown disabled with `why` unless `live`: an option
    /// this chart does not draw.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_number_if(
        &mut self,
        ui: &mut egui::Ui,
        live: Result<(), &'static str>,
        id: NodeId,
        chart: &Chart,
        width: f32,
        prefix: &'static str,
        label: &'static str,
        scrub: Scrub,
        decimals: usize,
        get: impl Fn(&Chart) -> f64,
        set: impl Fn(&mut Chart, f64),
    ) {
        let resp = ui::disable_unless(ui, live.is_ok(), |ui| {
            self.chart_number(
                ui, id, chart, width, prefix, label, scrub, decimals, get, set,
            )
        })
        .inner;
        if let Err(why) = live {
            resp.on_disabled_hover_text(why);
        }
    }

    /// Two [`Self::chart_number`]s on one line.
    pub(super) fn chart_pair(
        &mut self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut Self, &mut egui::Ui, f32),
    ) {
        let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            add(self, ui, half);
        });
    }

    /// A choice of a few, as segments: picking one commits `set` as `label`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_segments(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        label: &'static str,
        names: &[&str],
        at: usize,
        set: impl Fn(&mut Chart, usize),
    ) {
        let pick = ui::segmented_tipped(
            ui,
            ui.available_width(),
            ui::SEGMENT_CELL_H,
            names.len(),
            at,
            |_| true,
            |_| label,
            |p, i, r, on| ui::segment_label(p, r, names[i], on),
        );
        if let Some(i) = pick {
            self.chart_pick(id, chart, label, i, set);
        }
    }

    /// [`Self::chart_segments`] over `options`, each value with its name, the
    /// one `now` lit; a value missing from the table lights none, so any pick
    /// writes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_segments_of<T: Copy + PartialEq>(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        label: &'static str,
        options: &[(T, &str)],
        now: T,
        set: impl Fn(&mut Chart, T),
    ) {
        let names: Vec<&str> = options.iter().map(|(_, n)| *n).collect();
        let at = lit(options, now);
        self.chart_segments(ui, id, chart, label, &names, at, |c, i| {
            set(c, options[i].0);
        });
    }

    /// A choice of shapes, each cell a picture ([`Glyph`]) named in its
    /// tooltip, `width` wide; picking one commits `set` as `label`. `off(i)` is
    /// why cell `i` cannot be picked, greying it. A value missing from
    /// `options` lights none.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_drawn_of<T: Copy + PartialEq>(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        width: f32,
        label: &'static str,
        options: &[(T, Glyph, &'static str)],
        now: T,
        off: impl Fn(usize) -> Option<&'static str>,
        set: impl Fn(&mut Chart, T),
    ) {
        let at = options
            .iter()
            .position(|(v, ..)| *v == now)
            .unwrap_or(usize::MAX);
        let pick = ui::segmented_tipped(
            ui,
            width,
            ui::SEGMENT_CELL_H,
            options.len(),
            at,
            |i| off(i).is_none(),
            |i| off(i).unwrap_or(options[i].2),
            |p, i, r, on| {
                let ink = ui::segment_ink_live(on, off(i).is_none());
                chart_glyph::paint(p, r, options[i].1, ink);
            },
        );
        if let Some(i) = pick {
            self.chart_pick(id, chart, label, i, |c, i| set(c, options[i].0));
        }
    }

    /// [`Self::chart_menu`] over `options`, as [`Self::chart_segments_of`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_menu_of<T: Copy + PartialEq>(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        salt: &'static str,
        label: &'static str,
        options: &[(T, &str)],
        now: T,
        set: impl Fn(&mut Chart, T),
    ) {
        let names: Vec<&str> = options.iter().map(|(_, n)| *n).collect();
        let at = lit(options, now);
        self.chart_menu(ui, id, chart, salt, label, &names, at, |c, i| {
            set(c, options[i].0);
        });
    }

    /// A switch over one option, committing `set` as `label` on each chart.
    pub(super) fn chart_switch(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        label: &'static str,
        on: bool,
        set: impl Fn(&mut Chart, bool),
    ) {
        if ui::switch_row(ui, label, on).clicked() {
            self.chart_each(id, chart, label, |c| set(c, !on));
        }
    }

    /// [`Self::chart_switch`] shown disabled with `why` unless `live`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_switch_if(
        &mut self,
        ui: &mut egui::Ui,
        live: Result<(), &'static str>,
        id: NodeId,
        chart: &Chart,
        label: &'static str,
        on: bool,
        set: impl Fn(&mut Chart, bool),
    ) {
        let resp = ui::disable_unless(ui, live.is_ok(), |ui| ui::switch_row(ui, label, on)).inner;
        match live {
            Err(why) => {
                resp.on_disabled_hover_text(why);
            }
            Ok(()) if resp.clicked() => self.chart_each(id, chart, label, |c| set(c, !on)),
            Ok(()) => {}
        }
    }

    /// A dropdown over one option: its rows `names`, `at` lit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_menu(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        salt: &'static str,
        label: &'static str,
        names: &[&str],
        at: usize,
        set: impl Fn(&mut Chart, usize),
    ) {
        let mut pick = None;
        ui::labelled(ui, label, |ui| {
            ui::combo_height(ui);
            egui::ComboBox::from_id_salt(salt)
                .icon(ui::combo_chevron)
                .width(ui.available_width())
                .selected_text(ui::combo_text(names.get(at).copied().unwrap_or("")))
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    for (i, name) in names.iter().enumerate() {
                        if ui.selectable_label(i == at, *name).clicked() {
                            pick = Some(i);
                        }
                    }
                });
        });
        if let Some(i) = pick {
            self.chart_pick(id, chart, label, i, set);
        }
    }

    /// Commit row `i` of a segmented control or dropdown on each chart. The lit
    /// row changes nothing on the first chart, so over several charts it
    /// writes the others, which the card does not show and which may differ.
    pub(super) fn chart_pick(
        &mut self,
        id: NodeId,
        chart: &Chart,
        label: &'static str,
        i: usize,
        set: impl Fn(&mut Chart, usize),
    ) {
        self.chart_each(id, chart, label, |c| set(c, i));
    }
}
