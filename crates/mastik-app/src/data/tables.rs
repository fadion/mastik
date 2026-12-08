//! *Data tables*: the data window with nothing behind it, over the document's
//! tables one at a time.

use super::window::{
    Act, ChartData, GAP, Heads, Lock, PAD, Slot, card_w, grid_h, rename_button, stand_in,
    window_body, window_grid,
};
use crate::app::MastikApp;
use crate::theme::icon;
use crate::ui;
use eframe::egui;

/// What *Data tables*' own controls ask of the app after its pass.
enum TablesAct {
    Pick(mastik_core::list::DataSetId),
    New,
    File,
    Delete(mastik_core::list::DataSetId),
}

/// The table dropdown's width in *Data tables*' toolbar, kept whatever the
/// tables are called.
const TABLES_PICK_W: f32 = 180.0;

impl MastikApp {
    /// *Data tables*, the window with nothing behind it: the picked table under
    /// a dropdown of the document's tables, the head counting who reads it, the
    /// headers plain, and *Rename table* and *Delete table* at the toolbar's end. It does not
    /// follow the selection. With no table, the two ways to make one.
    pub(super) fn tables_ui(&mut self, ctx: &egui::Context, canvas: egui::Rect) {
        let Some(mut state) = self.charts.data.take() else {
            return;
        };
        let doc = &self.session.doc;
        // A picked table gone (deleted, undone away) moves the window to the first.
        if state.data.is_none_or(|d| doc.data_set(d).is_none()) {
            let first = doc.data_sets().first().map(|d| d.id);
            state = ChartData::over(None, (0, 0));
            state.data = first;
        }
        if state.data.is_some() {
            self.charts.tables_last = state.data;
        }
        let data = state.data.and_then(|d| doc.data_set(d)).cloned();
        let readers = data
            .as_ref()
            .map(|d| self.readers_words(d.id))
            .unwrap_or_default();
        let w = card_w(canvas);
        let mut act: Vec<Act> = Vec::new();
        let mut asked: Option<TablesAct> = None;
        let mut renamed = None;
        let mut rename = false;
        state.grid_h = grid_h(canvas);
        let naming = state.naming.is_some();
        let hold = crate::ui::CardHold::Open;
        crate::ui::movable_canvas_card(ctx, "chart-data", canvas, w, hold, |ui| {
            let Some(data) = &data else {
                if crate::ui::card_head_noted(ui, w, "Data tables", None) {
                    act.push(Act::Close);
                }
                let inner = w - 2.0 * PAD;
                // As tall as the window over a table, so the first one made does
                // not resize it.
                let body = egui::vec2(inner, ui::CONTROL_H + GAP + state.grid_h);
                window_body(ui, |ui| {
                    let layout = egui::Layout::top_down(egui::Align::Center);
                    ui.allocate_ui_with_layout(body, layout, |ui| {
                        ui.set_min_size(body);
                        ui.add_space(state.grid_h / 4.0);
                        ui::empty_state(
                            ui,
                            Some(icon::TABLE),
                            "This document has no tables",
                            "Make one, or read one from a CSV, TSV or JSON file",
                            |ui| {
                                use crate::ui::{label_button_fit, label_button_fit_w};
                                // Word buttons, as every other empty state's.
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    let both = label_button_fit_w(ui.ctx(), "New table")
                                        + label_button_fit_w(ui.ctx(), "From a file…")
                                        + ui::CARD_COL_GAP;
                                    ui.add_space((ui.available_width() - both) / 2.0);
                                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                                    let off = ui::FieldButton::Off;
                                    if label_button_fit(ui, "New table", off).clicked() {
                                        asked = Some(TablesAct::New);
                                    }
                                    if label_button_fit(ui, "From a file…", off).clicked() {
                                        asked = Some(TablesAct::File);
                                    }
                                });
                            },
                        );
                    });
                });
                return;
            };
            let rest = if readers.is_empty() {
                " \u{b7} not used".to_string()
            } else {
                format!(" \u{b7} {readers}")
            };
            let (closed, kept) = crate::ui::card_head_renamable(
                ui,
                w,
                "Data tables",
                &data.name,
                &rest,
                &mut state.naming,
            );
            if closed {
                act.push(Act::Close);
            }
            renamed = kept;
            let chart = stand_in(&data.table, data.source.clone());
            let lock = Lock::of(&chart);
            let mut bar = |ui: &mut egui::Ui, slot: Slot| match slot {
                Slot::Lead => {
                    use crate::data::lists::{TablePick, TableRows, table_combo};
                    let rows = TableRows {
                        own: None,
                        new: true,
                        save: false,
                        no_file: false,
                    };
                    let pick = table_combo(
                        ui,
                        "data-tables-pick",
                        TABLES_PICK_W,
                        doc,
                        &data.name,
                        Some(data.id),
                        &rows,
                    );
                    asked = match pick {
                        Some(TablePick::Set(d)) => Some(TablesAct::Pick(d)),
                        Some(TablePick::New) => Some(TablesAct::New),
                        Some(TablePick::File) => Some(TablesAct::File),
                        Some(TablePick::Own | TablePick::Save) | None => asked.take(),
                    };
                }
                // Right to left: *Delete table* last, *Rename table* before it.
                Slot::Trail => {
                    let free = readers.is_empty();
                    let tip = if free {
                        "Delete table".to_string()
                    } else {
                        format!(
                            "Delete table: used by {}. Point them at another table first.",
                            readers.replace(", ", " and ")
                        )
                    };
                    let face = ui::FieldButton::enabled_if(free);
                    let resp =
                        ui::field_button(ui, icon::TRASH, ui::CONTROL_H, face).on_hover_text(tip);
                    if free && resp.clicked() {
                        asked = Some(TablesAct::Delete(data.id));
                    }
                    rename |= rename_button(ui, naming);
                }
            };
            let heads = Heads::Plain;
            window_grid(ui, &chart, heads, &mut state, lock, &mut bar, &mut act);
        });
        if rename && let Some(d) = &data {
            state.naming = Some(d.name.clone());
        }
        self.charts.data = Some(state);
        let set = data.map(|d| d.id);
        if let (Some(name), Some(set)) = (renamed, set) {
            self.rename_data_set(set, &name);
        }
        for a in act {
            match (a, set) {
                (Act::Close, _) => self.close_chart_data(),
                (Act::Import, Some(s)) => self.relink_data_set(s),
                (Act::Table(t), Some(s)) => self.commit_data_table(s, t),
                (Act::Chart(c), Some(s)) => self.commit_data_table(s, c.table),
                (Act::Copy(text), _) => ctx.copy_text(text),
                (Act::Note(text), _) => self.session.info(text),
                (Act::Gutter(_), _) | (_, None) => {}
            }
        }
        match asked {
            Some(TablesAct::Pick(d)) => self.show_table(d),
            Some(TablesAct::New) => self.new_table(),
            Some(TablesAct::File) => self.table_file_dialog(),
            Some(TablesAct::Delete(d)) => self.delete_table(d),
            None => {}
        }
    }

    /// *Data tables* moved onto table `set`, its first cell selected; nothing
    /// while the window is closed or opened from a reader.
    pub(crate) fn show_table(&mut self, set: mastik_core::list::DataSetId) {
        if self.charts.data.as_ref().is_some_and(|d| d.chart.is_none()) {
            let mut next = ChartData::over(None, (0, 0));
            next.data = Some(set);
            self.charts.data = Some(next);
            self.charts.tables_last = Some(set);
        }
    }
}
