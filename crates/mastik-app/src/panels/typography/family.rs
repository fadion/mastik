//! The family picker: the family dropdown, its searchable list with each row
//! set in its own face, and the loading dot a row wears while that face arrives.

use super::*;

/// Whether a click on a family row is an edit — `None` for a re-pick of the family
/// the subject is already in.
///
/// Picking a family clears every variable-axis setting and OpenType feature, which
/// is destructive for a re-pick, and `apply_char_attrs`' equality guard cannot
/// catch it. `mixed` is an argument because over a disagreeing selection,
/// re-picking the shown family makes the selection agree.
pub(super) fn family_actually_changed(
    chosen: Option<String>,
    current: &str,
    mixed: bool,
) -> Option<String> {
    chosen.filter(|f| mixed || f != current)
}

/// Whether `ui` was not drawn on the previous pass: the first frame of a popup
/// that has just opened. Keyed by `ui.scope_id()`, so each dropdown keeps its own count.
fn just_opened(ui: &egui::Ui) -> bool {
    // Read first: nesting it inside `data_mut` deadlocks.
    let pass = ui.ctx().cumulative_pass_nr();
    let id = ui.scope_id().with("drawn-on-pass");
    let last = ui.ctx().data_mut(|d| {
        let last = d.get_temp::<u64>(id);
        d.insert_temp(id, pass);
        last
    });
    last.is_none_or(|last| last + 1 != pass)
}

/// The family list's scroll offset that puts row `index` in the middle of the
/// list, or as near as the top allows. The bottom is clamped by the scroll area.
pub(super) fn centred_row_offset(index: usize, pitch: f32) -> f32 {
    (index as f32 * pitch - (FAMILY_LIST_H - FAMILY_ROW_H) / 2.0).max(0.0)
}

impl MastikApp {
    /// A family dropdown `size`: `current`'s name closed, as [`family_face`]
    /// draws it, and [`Self::family_list`] open on it. A family that can never
    /// be had says so on hover, then `fallback` (what is drawn instead). Returns
    /// the family picked. The Type card's own row adds its reset and binding
    /// doors around the same pieces.
    pub(crate) fn family_dropdown(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        size: egui::Vec2,
        current: &str,
        fallback: &str,
    ) -> Option<String> {
        let missing = self.fonts.family_status(current) == crate::fonts::FamilyStatus::Missing;
        let head = family_face(current, missing);
        let (chosen, resp) = self.family_dropdown_faced(ui, salt, size, head, current);
        if missing {
            resp.on_hover_text(missing_font_tip(fallback));
        }
        chosen
    }

    /// [`Self::family_dropdown`] closed on `head` rather than the family's name
    /// (the missing-fonts list's *Replace with…*). Returns the family picked and
    /// the combo's response, for its tooltip.
    pub(crate) fn family_dropdown_faced(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        size: egui::Vec2,
        head: impl Into<egui::WidgetText>,
        current: &str,
    ) -> (Option<String>, egui::Response) {
        let mut chosen = None;
        // A combo paints exactly `interact_size.y`; the `scope` keeps that off the rows below.
        let resp = ui
            .scope(|ui| {
                ui.spacing_mut().interact_size.y = size.y;
                ui.spacing_mut().button_padding.y = 0.0;
                egui::ComboBox::from_id_salt(salt)
                    .icon(ui::combo_chevron)
                    .width(size.x)
                    // The popup holds a search field, so a click inside must not dismiss it.
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .height(FAMILY_POPUP_H)
                    .selected_text(head)
                    .show_ui(ui, |ui| {
                        ui::menu_rows(ui);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        chosen = self.family_list(ui, current);
                    })
                    .response
            })
            .inner;
        (chosen, resp)
    }

    /// The family dropdown's body: a search field over every family, each row in
    /// its own face. Returns the row clicked, having closed the popup.
    ///
    /// It opens scrolled to `current`, however that family was set. The scroll
    /// area's remembered offset would only find a family picked from this list.
    pub(crate) fn family_list(&mut self, ui: &mut egui::Ui, current: &str) -> Option<String> {
        let mut chosen = None;
        let width = ui.available_width();
        // Asked once a pass: it counts the passes it is asked in.
        let opened = just_opened(ui);
        let search = ui::search_box(
            ui,
            egui::vec2(width, ui::CONTROL_H),
            &mut self.font_filter,
            "Search fonts",
            ui.make_persistent_id("family-search"),
        );
        // Opened ready to type. Asked after the field is drawn: the click that
        // opened the list is a click outside it, which takes focus away.
        if opened {
            search.request_focus();
        }
        let total = self.fonts.match_count(&self.font_filter);
        let none = total == 0 && !self.font_filter.trim().is_empty();
        // One height whatever the search matches: egui's popup can shrink but
        // never grows back, so a list that once matched little would stay short.
        let mut area = egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(FAMILY_LIST_H)
            .min_scrolled_height(FAMILY_LIST_H);
        if opened && let Some(i) = self.fonts.match_position(&self.font_filter, current) {
            let pitch = FAMILY_ROW_H + ui.spacing().item_spacing.y;
            area = area.vertical_scroll_offset(centred_row_offset(i, pitch));
        }
        area.show_rows(ui, FAMILY_ROW_H, total, |ui, rows| {
            // Inside the list's room, so saying so keeps the list one height.
            if none {
                ui::empty_note(ui, "No fonts match");
            }
            let names = self.fonts.matched_names(&self.font_filter, rows);
            for name in names {
                if self.family_row(ui, &name, current) {
                    chosen = Some(name);
                    ui.close();
                }
            }
        });
        chosen
    }

    /// One row of the family list: the name, set in the family it names, falling
    /// back to the UI font when there is no truthful preview (bytes not arrived, or
    /// a symbol font). Returns whether it was clicked; [`family_actually_changed`]
    /// decides whether that is an edit.
    fn family_row(&mut self, ui: &mut egui::Ui, family: &str, current: &str) -> bool {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), FAMILY_ROW_H),
            egui::Sense::click(),
        );
        let selected = family == current;
        // A dropdown's list: the chosen row lit as every dropdown lights its value.
        let ink = if selected {
            ui::menu_selected_ground(ui, ui.painter(), rect);
            ui::menu_selected_ink(ui)
        } else {
            ui::list_row_ground(ui.painter(), rect, false, resp.hovered());
            theme::text::strong()
        };
        let text = rect
            .shrink2(egui::vec2(ui::MENU_ROW_INSET, 0.0))
            .with_max_x(rect.right() - LOADING_DOT_SLOT);
        // Also the LRU touch that keeps an on-screen family from being evicted.
        self.fonts.touch(family);
        if !self.previews.paint(ui, text, family, ink) {
            self.fonts.ensure_preview(family);
            ui.painter().text(
                egui::pos2(text.left(), rect.center().y),
                egui::Align2::LEFT_CENTER,
                family,
                egui::FontId::proportional(ui::CONTROL_PT),
                ink,
            );
        }
        // Asked after `ensure_preview`, which is what puts the face in flight.
        if self.fonts.is_loading(family) {
            paint_loading_dot(
                ui,
                egui::pos2(rect.right() - LOADING_DOT_SLOT * 0.5, rect.center().y),
            );
        }
        resp.clicked()
    }
}

/// How lit the loading dot is at `t` seconds, on 0.0–1.0.
///
/// A raised cosine rather than `sin`, so the breath starts at the trough.
pub(super) fn loading_dot_phase(t: f64) -> f32 {
    let turns = t / LOADING_DOT_PERIOD * std::f64::consts::TAU;
    ((1.0 - turns.cos()) * 0.5) as f32
}

/// The pulsing dot that says a family's face is still on its way.
///
/// Never fully dark: a dot that blinks out would strobe across a scrolling list.
fn paint_loading_dot(ui: &egui::Ui, centre: egui::Pos2) {
    let phase = loading_dot_phase(ui.input(|i| i.time));
    let alpha = (90.0 + 150.0 * phase) as u8;
    ui.painter().circle_filled(
        centre,
        LOADING_DOT_R,
        theme::color::accent().gamma_multiply(alpha as f32 / 255.0),
    );
    // The app repaints reactively; without this the dot freezes at its last phase.
    ui.ctx().request_repaint();
}
