//! The library's cards: *New project*, *Edit project*, *Delete project*, *Move to
//! project*, the delete confirmation and the missing-file notice.

use super::*;

/// *New project*'s and *Edit project*'s row of colours to pick from, the
/// picked one (`chosen`, an index into `PROJECT_COLORS`) ringed as any chip
/// picked among several is (`ui::paint_chip_ring`), a hovered one lifted by a
/// faint ring. The index clicked, if any.
fn project_colours(ui: &mut egui::Ui, chosen: Option<usize>) -> Option<usize> {
    const SIDE: f32 = 20.0;
    const SWATCH_R: f32 = 8.0;
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (i, hex) in project::PROJECT_COLORS.iter().enumerate() {
            let (rect, resp) =
                ui.allocate_exact_size(egui::Vec2::splat(SIDE), egui::Sense::click());
            let p = ui.painter();
            let chip =
                egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(SWATCH_R * 2.0));
            p.circle_filled(chip.center(), SWATCH_R, swatch(hex));
            if chosen == Some(i) {
                ui::paint_chip_ring(p, chip, SWATCH_R);
            } else if resp.hovered() {
                p.circle_stroke(
                    chip.center(),
                    SWATCH_R + 0.75,
                    egui::Stroke::new(1.5, color::hover()),
                );
            }
            if resp.on_hover_text(hex.to_uppercase()).clicked() {
                out = Some(i);
            }
        }
    });
    out
}

impl MastikApp {
    pub(super) fn new_project_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        if self.dash.new_project.is_none() {
            return;
        }
        let mut cancel = false;
        let mut create = false;
        let modal = ui::modal_card("new-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(ui::CARD_W, ui::CANVAS_CARD_PAD));
            // Zero, so every gap is written out (`ui::SECTION_AIR`).
            ui.spacing_mut().item_spacing.y = 0.0;
            if ui::modal_title(ui, "New project") {
                cancel = true;
            }
            let Some(np) = self.dash.new_project.as_mut() else {
                return;
            };

            ui.add_space(ui::TITLE_GAP);
            field_label(ui, "Project name");
            let field = ui::text_field(
                ui,
                egui::vec2(ui.available_width(), ui::CONTROL_H),
                &mut np.name,
                "Your awesome project",
            );
            // Once, when the modal opens: a per-frame `request_focus` would keep the caret
            // from ever leaving. Not guarded on `Memory::focused()` being empty, as
            // something behind the backdrop may still hold the caret on the opening frame.
            if !np.name_focused {
                field.request_focus();
                np.name_focused = true;
            }

            ui.add_space(ui::CARD_ROW_GAP);
            field_label(ui, "Colour");
            if let Some(i) = project_colours(ui, Some(np.color)) {
                np.color = i;
            }

            ui.add_space(ui::CARD_ROW_GAP);
            if ui::switch_row(ui, "Add a matching folder on disk", np.folder).clicked() {
                np.folder = !np.folder;
            }
            ui::caption(
                ui,
                "Files stay in the project either way — the folder is only for looking at.",
            );

            match ui::modal_footer(ui, "Create project", !np.name.trim().is_empty()) {
                Some(ui::Decision::Save) => create = true,
                Some(ui::Decision::Cancel) => cancel = true,
                None => {}
            }
        });
        // Escape and a backdrop click both cancel; `should_close` makes Escape answer
        // only the topmost modal. Read after the body, because it consumes the press.
        if modal.should_close() {
            cancel = true;
        }
        // Enter needs a name, as the disabled button does, or it would close the
        // card and silently drop the colour and folder chosen.
        if ui::card_enter(ctx)
            && self
                .dash
                .new_project
                .as_ref()
                .is_some_and(|np| !np.name.trim().is_empty())
        {
            create = true;
        }
        if cancel {
            self.dash.new_project = None;
        } else if create {
            *act = Some(Act::CreateProject);
        }
    }

    /// *Edit project* — the New project card with two rows swapped.
    ///
    /// Spelled out again rather than sharing [`MastikApp::new_project_modal`], which
    /// would branch on a flag three times. There is no *Create folder* row: the
    /// folder is decided at creation, and a rename takes it along
    /// (`library::project::rename_folder`).
    pub(super) fn edit_project_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        if self.dash.edit_project.is_none() {
            return;
        }
        let mut cancel = false;
        let mut save = false;
        // The project as stored, cloned before the closure, which borrows `self` mutably.
        let stored = self
            .dash
            .edit_project
            .as_ref()
            .and_then(|ep| self.library.projects.get(&ep.id).cloned());
        let modal = ui::modal_card("edit-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(ui::CARD_W, ui::CANVAS_CARD_PAD));
            ui.spacing_mut().item_spacing.y = 0.0;
            if ui::modal_title(ui, "Edit project") {
                cancel = true;
            }
            let Some(ep) = self.dash.edit_project.as_mut() else {
                return;
            };

            ui.add_space(ui::TITLE_GAP);
            field_label(ui, "Project name");
            let field = ui::text_field(
                ui,
                egui::vec2(ui.available_width(), ui::CONTROL_H),
                &mut ep.name,
                "Your awesome project",
            );
            // The latch, for `NewProject::name_focused`'s reason.
            if !ep.name_focused {
                field.request_focus();
                ep.name_focused = true;
            }

            // One line, in *Edit project* only: *New project* keeps its three rows.
            ui.add_space(ui::CARD_ROW_GAP);
            field_label(ui, "Description");
            ui::text_field(
                ui,
                egui::vec2(ui.available_width(), ui::CONTROL_H),
                &mut ep.description,
                "Optional",
            );
            if ep.description.chars().count() > project::DESCRIPTION_MAX {
                ep.description = ep
                    .description
                    .chars()
                    .take(project::DESCRIPTION_MAX)
                    .collect();
            }

            ui.add_space(ui::CARD_ROW_GAP);
            field_label(ui, "Colour");
            // Matched on the value, not an index (see [`EditProject::color`]).
            let at = project::PROJECT_COLORS
                .iter()
                .position(|hex| ep.color.eq_ignore_ascii_case(hex));
            if let Some(i) = project_colours(ui, at) {
                ep.color = project::PROJECT_COLORS[i].to_string();
            }

            ui.add_space(ui::CARD_ROW_GAP);
            if ui::switch_row(ui, "Archive project", ep.archived).clicked() {
                ep.archived = !ep.archived;
            }
            ui::caption(
                ui,
                "Hidden from the sidebar and from every project list. Its files stay where they are.",
            );

            // Lit only when there is something to save; a vanished project dims it.
            let enabled = !ep.name.trim().is_empty()
                && stored
                    .as_ref()
                    .is_some_and(|before| ep.differs_from(before));
            match ui::modal_footer(ui, "Save changes", enabled) {
                Some(ui::Decision::Save) => save = true,
                Some(ui::Decision::Cancel) => cancel = true,
                None => {}
            }
        });
        if modal.should_close() {
            cancel = true;
        }
        // Enter needs a name, or it would close the card and silently drop the edits.
        if ui::card_enter(ctx)
            && self
                .dash
                .edit_project
                .as_ref()
                .is_some_and(|ep| !ep.name.trim().is_empty())
        {
            save = true;
        }
        if cancel {
            self.dash.edit_project = None;
        } else if save {
            *act = Some(Act::SaveProject);
        }
    }

    /// Where *Delete project…* may move the files of project `id` it keeps, as
    /// `(id, shown name, colour)`: every active project but `id` itself, for
    /// `move_modal`'s reason, an archived project being no destination.
    pub(super) fn transfer_destinations(&self, id: &str) -> Vec<(String, String, String)> {
        self.library
            .projects
            .active()
            .filter(|p| p.id != id)
            .map(|p| (p.id.clone(), self.library.shown_project(p), p.color.clone()))
            .collect()
    }

    /// *Delete project* — and, more importantly, what happens to its files.
    ///
    /// A project has no trash: deleting one removes a row from `projects.json`, so
    /// this modal is the whole confirmation.
    pub(super) fn delete_project_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        let Some(dp) = self.dash.deleting_project.as_ref() else {
            return;
        };
        let id = dp.id.clone();
        let Some(project) = self.library.projects.get(&id).cloned() else {
            // Vanished under us (another window or a synced `projects.json`).
            self.dash.deleting_project = None;
            return;
        };
        let count = self.library.file_count(&id);
        let shown = self.library.shown_project(&project);
        let others = self.transfer_destinations(&id);
        let mut cancel = false;
        let mut confirm = false;

        let modal = ui::modal_card("delete-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(ui::CARD_W, ui::CANVAS_CARD_PAD));
            if ui::modal_title(ui, "Delete project?") {
                cancel = true;
            }
            ui::title_gap(ui);
            ui.label(
                egui::RichText::new(format!("“{shown}” cannot be brought back."))
                    .size(ui::CONTROL_PT)
                    .color(theme::text::muted()),
            );
            let Some(dp) = self.dash.deleting_project.as_mut() else {
                return;
            };

            if count > 0 {
                ui.add_space(12.0);
                // The inverse of `keep_files` (see [`DeleteProject`]). The row does not say
                // the files go to the trash, which would soften the loudest control.
                if ui::switch_row(
                    ui,
                    &format!("Delete its {} too", ui::count(count, "file")),
                    !dp.keep_files,
                )
                .clicked()
                {
                    dp.keep_files = !dp.keep_files;
                }
                if dp.keep_files {
                    ui.add_space(8.0);
                    ui::choice_row(
                        ui,
                        "Otherwise move them to",
                        "transfer-to",
                        PICKER_W,
                        &dp.transfer_to
                            .as_ref()
                            .and_then(|t| others.iter().find(|(oid, ..)| oid == t))
                            .map(|(_, name, _)| name.clone())
                            .unwrap_or_else(|| "No project".into()),
                        |ui| {
                            ui.selectable_value(&mut dp.transfer_to, None, "No project");
                            for (oid, name, _) in &others {
                                ui.selectable_value(&mut dp.transfer_to, Some(oid.clone()), name);
                            }
                        },
                    );
                }
            } else {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("It has no files in it.")
                        .size(ui::SMALL_PT)
                        .color(theme::text::faint()),
                );
            }

            // The folder is kept and the card does not say so: a confirmation spends
            // its words on what it destroys (see `library::project`).

            match ui::danger_footer(ui, "Delete project") {
                Some(ui::Decision::Save) => confirm = true,
                Some(ui::Decision::Cancel) => cancel = true,
                None => {}
            }
        });

        // Escape and the backdrop, both Cancel — see `new_project_modal`.
        if modal.should_close() {
            cancel = true;
        }
        if cancel {
            self.dash.deleting_project = None;
        } else if confirm {
            let dp = self
                .dash
                .deleting_project
                .as_ref()
                .expect("checked at the top");
            *act = Some(Act::DeleteProject {
                id: dp.id.clone(),
                transfer_to: dp.transfer_to.clone(),
                keep_files: dp.keep_files,
            });
        }
    }

    /// *Move to project* — the projects plus *No project*, a modal rather than a submenu.
    pub(super) fn move_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        let Some(path) = self.dash.moving.clone() else {
            return;
        };
        let current = self
            .library
            .entry_at(&path)
            .and_then(|e| e.meta.project.clone());
        let name = self
            .library
            .entry_at(&path)
            .map(|e| self.library.shown_entry(e))
            .unwrap_or_default();
        // Archived projects are not destinations, except the one this document is
        // already in, or the sheet would show it as unfiled.
        let mut projects: Vec<project::Project> = self.library.projects.active().cloned().collect();
        if let Some(home) = current
            .as_deref()
            .and_then(|id| self.library.projects.get(id))
            && home.archived
        {
            projects.push(home.clone());
        }
        // Copies, read only for their rows: named as drawn.
        for p in &mut projects {
            p.name = self.library.shown_project(p);
        }
        let mut chosen: Option<Option<String>> = None;
        let mut cancel = false;
        let modal = ui::modal_card("move-to-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(ui::CARD_W, ui::CANVAS_CARD_PAD));
            if ui::modal_title_noted(ui, "Move to project", Some(&format!("“{name}”"))) {
                cancel = true;
            }
            ui::title_gap(ui);
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    let row =
                        |ui: &mut egui::Ui, label: &str, dot: Option<&str>, id: Option<String>| {
                            let selected = current == id;
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), NAV_H),
                                egui::Sense::click(),
                            );
                            let p = ui.painter();
                            ui::list_row_ground(p, rect, selected, resp.hovered());
                            if let Some(hex) = dot {
                                let at = egui::pos2(rect.left() + 14.0, rect.center().y);
                                project_dot(p, at, swatch(hex));
                            }
                            let check = egui::pos2(rect.right() - 12.0, rect.center().y);
                            let check_w = ui::CONTROL_GLYPH_PT;
                            if selected {
                                p.text(
                                    check,
                                    egui::Align2::RIGHT_CENTER,
                                    icon::CHECK,
                                    theme::icon_font(ui::CONTROL_GLYPH_PT),
                                    color::accent(),
                                );
                            }
                            // Short of the check, so a long name never runs under it.
                            let x = rect.left() + 28.0;
                            let font = egui::FontId::proportional(ui::CONTROL_PT);
                            let ink = theme::text::strong();
                            let room = check.x - check_w - 8.0 - x;
                            let (name, cut) = ui::cut_line(p, label, font, ink, room);
                            let at = egui::pos2(x, rect.center().y - name.size().y / 2.0);
                            p.galley(at, name, ink);
                            ui::say_whole_if_cut(resp, cut, label).clicked()
                        };
                    if row(ui, "No project", None, None) {
                        chosen = Some(None);
                    }
                    for p in &projects {
                        if row(ui, &p.name, Some(&p.color), Some(p.id.clone())) {
                            chosen = Some(Some(p.id.clone()));
                        }
                    }
                });
            if ui::cancel_footer(ui) {
                cancel = true;
            }
        });
        // Escape and the backdrop, both Cancel — see `new_project_modal`.
        if modal.should_close() {
            cancel = true;
        }
        if cancel {
            self.dash.moving = None;
        } else if let Some(target) = chosen {
            // Clicking the project it is already in still moves it, a no-op in
            // `store::move_to_project`.
            *act = Some(Act::MoveTo(path, target));
        }
    }

    pub(super) fn delete_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        let Some(path) = self.dash.deleting.clone() else {
            return;
        };
        // Named as its card is: the library's entry, or in the trash the cached
        // listing's (no scan inside a layout).
        let name = self
            .library
            .entry_at(&path)
            .or_else(|| self.library.trashed().iter().find(|e| e.path == path))
            .map(|e| self.library.shown_entry(e))
            .or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|stem| crate::library::scan::display_name(&Default::default(), stem))
                    .map(|name| crate::private::document(&name, 0).into_owned())
            })
            .unwrap_or_else(|| "this file".into());
        let mut decision: Option<bool> = None;
        // In the trash `Act::Trash` deletes outright, so the copy must not say "moves to Trash".
        let purge = self.in_trash();
        let modal = ui::modal_card("delete-file", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(ui::CARD_W, ui::CANVAS_CARD_PAD));
            if ui::modal_title(
                ui,
                if purge {
                    "Delete permanently"
                } else {
                    "Delete file"
                },
            ) {
                decision = Some(false);
            }
            ui::title_gap(ui);
            ui.label(
                egui::RichText::new(if purge {
                    format!("“{name}” is deleted for good. This cannot be undone.")
                } else {
                    format!("“{name}” moves to Trash.")
                })
                .size(ui::CONTROL_PT)
                .color(theme::text::muted()),
            );
            match ui::danger_footer(ui, "Delete") {
                Some(ui::Decision::Save) => decision = Some(true),
                Some(ui::Decision::Cancel) => decision = Some(false),
                None => {}
            }
        });
        // Escape and the backdrop, both Cancel — see `new_project_modal`.
        if modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => *act = Some(Act::Trash(path)),
            Some(false) => self.dash.deleting = None,
            None => {}
        }
    }

    /// The card for a document whose file is gone: it says so, and however it is
    /// closed the library is read again, which drops the document's card.
    pub(super) fn missing_modal(&mut self, ctx: &egui::Context) {
        let Some(path) = self.dash.missing.as_ref() else {
            return;
        };
        let name = self
            .library
            .entry_at(path)
            .map(|e| self.library.shown_entry(e))
            .unwrap_or_else(|| "This document".into());
        let mut done = false;
        let modal = ui::modal_card("missing-file", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(ui::CARD_W, ui::CANVAS_CARD_PAD));
            done |= ui::modal_title(ui, "File not found");
            ui::title_gap(ui);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "“{name}” is no longer on disk, so it is removed from the library."
                    ))
                    .size(ui::CONTROL_PT)
                    .color(theme::text::muted()),
                )
                .wrap(),
            );
            done |= ui::footer_buttons(ui, &[("Close", FieldButton::Primary)]).is_some();
        });
        if done || modal.should_close() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.dash.missing = None;
            self.library.refresh();
        }
    }
}
