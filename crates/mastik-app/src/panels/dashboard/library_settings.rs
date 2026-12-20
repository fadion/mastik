//! The library's Settings card and its rows, shared with the editor's *Library*
//! tab, and the base-folder change and migration they apply.

use super::*;

impl MastikApp {
    // The `dashboard_*` preferences are written only by `apply_library_settings`.

    /// The library's own Settings — storage, and how the dashboard opens.
    ///
    /// A draft that applies on Save: a base folder plus *Move my files there* is an
    /// operation on every document, which must not start while the path is half
    /// typed. Built from the editor's Settings kit ([`ui::card_modal`],
    /// [`ui::section`], [`ui::modal_footer`]).
    pub(super) fn library_settings_modal(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.library_settings.clone() else {
            return;
        };
        let saved = LibrarySettings::from_prefs(&self.prefs, &self.library.root);
        let mut decision: Option<ui::Decision> = None;
        let mut retry = false;
        // The editor's right-click cancel does not run behind the library, so the card
        // answers its own: a scrubbed number goes back to where the scrub began, and
        // the drag ends so the held button scrubs no further.
        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
            && let Some(n) = self.in_flight.library_scrub.take()
        {
            d.restore(n);
            ctx.stop_dragging();
        }
        let before = d.numbers();

        let modal = ui::movable_card("library-settings", ctx, |ui| {
            // The editor's Settings width, so the rows' value column is the same one.
            ui.set_width(ui::menu_inner_w(settings::SETTINGS_W, ui::CANVAS_CARD_PAD));
            // Zero, so every vertical gap is written out (`ui::SECTION_AIR`).
            ui.spacing_mut().item_spacing.y = 0.0;

            if ui::modal_title(ui, "Settings") {
                decision = Some(ui::Decision::Cancel);
            }

            settings::theme_section(ui, &mut d.theme);
            let rows = self.library_rows(ui, &mut d);
            retry = rows.retry;
            if rows.scrubbing && self.in_flight.library_scrub.is_none() {
                self.in_flight.library_scrub = Some(before);
            }

            if let Some(x) = ui::modal_footer(ui, "Save changes", d != saved) {
                decision = Some(x);
            }
        });
        // A release ends the scrub, and a cancel's hold on the press; nothing runs
        // `end_released_gestures` here.
        if ctx.input(|i| !i.pointer.any_down()) {
            self.in_flight.library_scrub = None;
            self.gesture_cancelled = false;
        }

        // The backdrop and Escape both cancel; read after the body, which they consume.
        if modal.should_close() {
            decision = Some(ui::Decision::Cancel);
        }

        match decision {
            Some(ui::Decision::Cancel) => {
                self.library_settings = None;
                self.in_flight.library_scrub = None;
            }
            Some(ui::Decision::Save) => {
                self.library_settings = Some(d);
                self.in_flight.library_scrub = None;
                self.apply_library_settings();
            }
            // Still open: keep whatever was typed into it this frame.
            None => self.library_settings = Some(d),
        }
        // After the match, so a retry cannot race a Save that re-points the library.
        // Cancel leaves the report standing.
        if retry {
            self.retry_migration();
        }
    }

    /// The library's rows, below the theme: storage, how the dashboard opens, and
    /// what launch reopens. Shared by the dashboard's card and the editor Settings'
    /// *Library* tab, both `settings::SETTINGS_W` wide, and built from the editor
    /// Settings' rows ([`ui::labelled_row`], [`ui::whole_row`],
    /// [`ui::choice_row`]) so every control sits in its value column.
    pub(crate) fn library_rows(&self, ui: &mut egui::Ui, d: &mut LibrarySettings) -> LibraryRows {
        // The hint is what an empty field means: the default folder.
        let default_root = self.library_target("").1.display().to_string();
        let stranded = &self.stranded;
        let mut retry = false;
        let mut scrubbing = false;
        let col = ui::PREF_CONTROL_W;
        {
            ui::section(ui, "Storage");
            // The open button against the margin and the path beside it, inside the
            // value column, as a colour row's reset and swatch are. Disabled while the
            // typed path is no folder.
            let open_dir = PathBuf::from(d.base_folder.trim());
            let can_open = !d.base_folder.trim().is_empty() && open_dir.is_dir();
            ui::labelled_row(ui, "Base folder", |ui| {
                if ui::field_button(
                    ui,
                    icon::FOLDER_OPEN,
                    ui::CONTROL_H,
                    FieldButton::enabled_if(can_open),
                )
                .on_hover_text(match can_open {
                    true => "Open the library folder",
                    false => "No folder at this path",
                })
                .clicked()
                    && can_open
                {
                    crate::panels::show_in_file_browser(&open_dir);
                }
                let w = col - ui::CONTROL_H - ui::CARD_COL_GAP;
                ui::text_field(
                    ui,
                    egui::vec2(w, ui::CONTROL_H),
                    &mut d.base_folder,
                    &default_root,
                )
                .on_hover_text("Where the library keeps its documents");
            });
            // The migrate switch exists only once *Save* would change the folder (an
            // empty field is the default folder); its caption changes with it so
            // *off* is stated.
            if self.library_moves_to(&self.library_target(&d.base_folder).1) {
                ui.add_space(ui::CARD_ROW_GAP);
                if ui::switch_row(ui, "Move my existing files there", d.migrate).clicked() {
                    d.migrate = !d.migrate;
                }
                ui::caption(
                    ui,
                    if d.migrate {
                        "Documents, version history, the trash and the project list \
                         all move. Nothing is overwritten."
                    } else {
                        "Your files stay where they are; the new folder starts empty."
                    },
                );
            }

            // What the last migration left behind: named files and the folder, which a
            // status line cannot hold. Below the switch, which is about the next move.
            if let Some(report) = stranded {
                ui.add_space(ui::CARD_ROW_GAP);
                ui::warn_caption(
                    ui,
                    &match report.failed.len() {
                        1 => "1 file could not be moved and is still in:".to_string(),
                        n => format!("{n} files could not be moved and are still in:"),
                    },
                );
                ui::caption(ui, &report.from.display().to_string());
                // Capped ([`STRANDED_ROWS`]) and the remainder counted, not scrolled.
                for (i, path) in report.failed.iter().take(STRANDED_ROWS).enumerate() {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let name = crate::private::document(&name, i);
                    ui::caption(ui, &format!("• {name}"));
                }
                if let Some(rest) = report.failed.len().checked_sub(STRANDED_ROWS)
                    && rest > 0
                {
                    ui::caption(ui, &format!("and {rest} more"));
                }
                ui.add_space(ui::CARD_ROW_GAP);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        retry = ui::label_button_fit(ui, "Try again", FieldButton::Off)
                            .on_hover_text("Move what is left of the old library across")
                            .clicked();
                    });
                });
            }

            ui.add_space(ui::CARD_ROW_GAP);
            scrubbing |= whole_count(
                ui,
                "Autosave",
                "sec",
                "How often an open document saves itself; 0 turns autosave off",
                &mut d.autosave_secs,
                3600,
            );
            // Zero is a real setting in all three fields and means something alarming,
            // so it is said out loud, under its own field.
            if d.autosave_secs == 0 {
                ui::warn_caption(ui, "Autosave is off.");
            }
            ui.add_space(ui::CARD_ROW_GAP);
            scrubbing |= whole_count(
                ui,
                "Trash",
                "days",
                "How long a deleted file stays in the trash; 0 deletes it straight away",
                &mut d.trash_keep_days,
                365,
            );
            if d.trash_keep_days == 0 {
                ui::warn_caption(ui, "Deleted files are removed straight away.");
            }

            ui.add_space(ui::CARD_ROW_GAP);
            if ui::switch_row(ui, "Keep version history", d.version_history)
                .on_hover_text(crate::input::keys(
                    "Ctrl+S pins a version you can go back to",
                ))
                .clicked()
            {
                d.version_history = !d.version_history;
            }
            ui.add_space(ui::CARD_ROW_GAP);
            scrubbing |= whole_count(
                ui,
                "Undo history",
                "steps",
                "How many undo steps a closed document keeps",
                &mut d.history_size,
                1000,
            );
            if d.history_size == 0 {
                ui::warn_caption(ui, "Undo history is cleared when a document is closed.");
            }

            ui::section(ui, "Library");
            ui::choice_row(
                ui,
                "Default page on open",
                "default-page",
                col,
                d.default_page.label(),
                |ui| {
                    // Only the three that always exist: not *Trash*, a project (it can be
                    // deleted between launches, `Nav::from_id`) or *Kits*.
                    for nav in [Nav::Recent, Nav::All, Nav::Starred] {
                        let label = nav.label();
                        ui.selectable_value(&mut d.default_page, nav, label);
                    }
                },
            );
            ui.add_space(ui::CARD_ROW_GAP);
            ui::choice_row(
                ui,
                "Default view on open",
                "default-view",
                col,
                if d.default_list_view { "List" } else { "Grid" },
                |ui| {
                    ui.selectable_value(&mut d.default_list_view, false, "Grid");
                    ui.selectable_value(&mut d.default_list_view, true, "List");
                },
            );
            ui.add_space(ui::CARD_ROW_GAP);
            ui::choice_row(
                ui,
                "Default sort",
                "default-sort",
                col,
                d.default_sort.label(),
                |ui| {
                    for s in Sort::ALL {
                        ui.selectable_value(&mut d.default_sort, s, s.label());
                    }
                },
            );

            // Not *General*: in the editor this sits on the *Library* tab, beside a
            // *General* tab.
            ui::section(ui, "Launch");
            if ui::switch_row(ui, "Reopen the last file on launch", d.reopen_last).clicked() {
                d.reopen_last = !d.reopen_last;
            }
        }
        LibraryRows { retry, scrubbing }
    }

    /// Re-point the open document, and *reopen last*, at where a migration put them.
    ///
    /// Without this `session.path` still names the abandoned folder and the next
    /// save forks the document under one `meta.id`. The path is looked up in the
    /// map, not re-joined under the new root, as `relocate` renames into a
    /// collision. `prefs.last_document` travels with it. Shared by the retry.
    pub(super) fn follow_moved_documents(&mut self, moved: &crate::library::relocate::Moved) {
        let mut followed: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut follow = |path: &mut PathBuf| {
            if let Some(now) = moved.destination_of(path) {
                let now = now.to_path_buf();
                followed.push((std::mem::replace(path, now.clone()), now));
            }
        };
        for session in self.open_sessions() {
            if let Some(path) = session.path.as_mut() {
                follow(path);
            }
        }
        for path in self.unloaded_paths() {
            follow(path);
        }
        if let Some(path) = self.prefs.last_document.as_mut() {
            follow(path);
        }
        // An agent using a moved file goes on using it where it went.
        if let Some(host) = &mut self.mcp {
            for (was, now) in &followed {
                host.document_moved(was, now);
            }
        }
    }

    /// Run the stranded half of the last migration again.
    ///
    /// Not idempotent and need not be: a successful move deletes its source, so the
    /// walk meets only what was left behind. It owes `follow_moved_documents`, a
    /// `refresh` and the same `disk_settle` as the first run.
    ///
    /// Three refusals, each keeping the report: the report is answerable only against
    /// the library it was made for; an unreachable old folder is not an empty one
    /// (`relocate` says "Nothing to move" for a missing source); and an unreachable
    /// library folder would make `relocate` record the root itself as the one
    /// failure and resurrect an offline library (`Library::may_write`).
    pub(crate) fn retry_migration(&mut self) {
        let Some(stranded) = self.stranded.clone() else {
            return;
        };
        if stranded.to != self.library.root {
            self.session.fail(format!(
                "That list is from a move into {}, which is not the library folder any more — \
                 nothing was moved.",
                stranded.to.display()
            ));
            return;
        }
        if !crate::library::scan::readable(&stranded.from) {
            self.session.fail(format!(
                "Could not reach {} — nothing was moved, and the list is kept.",
                stranded.from.display()
            ));
            return;
        }
        if !crate::library::scan::readable(&self.library.root) {
            self.session.fail(format!(
                "Could not reach the library folder {} — nothing was moved, and the list is kept.",
                self.library.root.display()
            ));
            return;
        }
        self.disk_settle();
        let moved = crate::library::relocate::relocate(&stranded.from, &stranded.to);
        self.follow_moved_documents(&moved);
        self.session.info(moved.summary());
        self.stranded = (!moved.failed.is_empty()).then(|| Stranded {
            failed: moved.failed.clone(),
            ..stranded
        });
        self.library.refresh();
        self.prefs.save();
    }

    /// What *Save* makes of the typed *Base folder*: the preference it stores
    /// (`None` for an empty field, the default) and the folder that resolves to.
    pub(crate) fn library_target(&self, typed: &str) -> (Option<PathBuf>, PathBuf) {
        let typed = typed.trim();
        let requested = (!typed.is_empty()).then(|| PathBuf::from(typed));
        let root =
            crate::library::root(requested.as_deref()).unwrap_or_else(|| self.library.root.clone());
        (requested, root)
    }

    /// Whether `target` is another folder than the library's: the same folder
    /// spelled another way (case, a link, a short name) is no move.
    pub(crate) fn library_moves_to(&self, target: &std::path::Path) -> bool {
        target != self.library.root
            && !crate::library::relocate::same_dir(target, &self.library.root)
    }

    /// Write the settings draft into preferences, moving the library if asked.
    pub(crate) fn apply_library_settings(&mut self) {
        let Some(d) = self.library_settings.take() else {
            return;
        };
        self.prefs.theme = d.theme;
        self.prefs.autosave_secs = d.autosave_secs;
        self.prefs.trash_keep_days = d.trash_keep_days;
        self.prefs.version_history = d.version_history;
        self.prefs.history_size = d.history_size;
        self.prefs.dashboard_page = d.default_page.id().to_string();
        self.prefs.dashboard_list_view = d.default_list_view;
        self.prefs.dashboard_sort = d.default_sort.id().to_string();
        self.prefs.reopen_last = d.reopen_last;

        let (requested, new_root) = self.library_target(&d.base_folder);
        // The folder is made first and its failure refuses the change: a path naming an
        // existing file must be adopted neither by the migration nor by `prefs.base_folder`.
        let creatable = new_root == self.library.root || std::fs::create_dir_all(&new_root).is_ok();
        if !creatable {
            // Only the base folder is refused; the other settings were applied above.
            self.session.fail(format!(
                "Could not use {} as the library folder — it is a file, or could not be created. \
                 The library folder is unchanged.",
                new_root.display()
            ));
        } else if self.library_moves_to(&new_root) {
            let old_root = self.library.root.clone();
            self.prefs.base_folder = requested;
            // `clear` ends the cover renderer, a second worker aimed at the old root, so
            // it runs before the migration and cancels rather than waits: a job queued
            // before the move would cache `Unreadable` for a healthy moved document.
            self.covers.clear();
            self.index.clear();
            if d.migrate {
                // Drain the snapshot writer first: `relocate` carries `.recovery/` across,
                // and a write in flight to the old root would be copied then deleted.
                self.disk_settle();
                let moved = crate::library::relocate::relocate(&old_root, &new_root);
                self.follow_moved_documents(&moved);
                self.session.info(moved.summary());
                // Kept as a list, which the status line cannot hold; assigned both ways
                // so a clean migration clears a previous report.
                self.stranded = (!moved.failed.is_empty()).then(|| Stranded {
                    from: old_root.clone(),
                    to: new_root.clone(),
                    failed: moved.failed.clone(),
                });
            } else {
                // A change that does not migrate clears the report too, or *Try again*
                // would relocate into a folder that is no longer the library.
                self.stranded = None;
            }
            // The folder is created because `Library::root_unavailable` is "could not be
            // listed and this machine has documents recorded", so a new root that does
            // not exist yet would be a library the app refuses to write into.
            //
            // Re-opened rather than refreshed: `Library` caches its root. The per-machine
            // index is handed across, bar the exceptions `Library::open_with_index` names.
            let local = std::mem::take(&mut self.library.local);
            self.library = crate::library::state::Library::open_with_index(new_root, local);
            // A nav naming a project of the old library names nothing in the new one.
            self.dash.go_to(Nav::from_id(&self.prefs.dashboard_page));
        }
        self.prefs.save();
        // The retention window may have just shrunk; sweeping applies it now.
        crate::library::store::purge_trash(&self.library.root, self.prefs.trash_keep_days);
        self.library.refresh_trash();
    }
}
