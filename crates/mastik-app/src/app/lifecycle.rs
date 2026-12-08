//! The open document's life on disk: save and autosave, the background writer, crash
//! snapshots and their recovery, and opening, reloading, leaving and closing.

use super::*;

impl MastikApp {
    /// Write the open document to its place in the library (filing it first if new),
    /// pinning a version when `pin`. Answers whether the document was written.
    ///
    /// Synchronous on purpose: a pin reads the bytes back off disk, and the close,
    /// dashboard and open transitions need them down. The `disk_settle` first is
    /// load-bearing: an older in-flight autosave could otherwise land after this.
    pub(crate) fn save_file(&mut self, pin: bool) -> bool {
        self.disk_settle();
        let path = match self.session.path.clone() {
            Some(p) => p,
            None => match self.file_untitled() {
                Some(p) => p,
                None => return false,
            },
        };
        if self.disk_changed() {
            return false;
        }
        match crate::library::store::write_document_digest(&path, &self.session.doc) {
            Ok(file) => {
                if let Some(history) = self.kept_history() {
                    history.write(&file);
                }
                self.session.disk = crate::library::disk::Stamp::of(&path, file);
                // A save that passed the check ends a put-off question: the file
                // went back, or went away.
                self.session.clash = crate::session::Clash::Clear;
            }
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Save failed: {e}"));
                return false;
            }
        }
        self.session.mark_saved(path.clone());
        self.last_autosave = std::time::Instant::now();

        // A save that changed nothing since the newest version pins none: a row
        // that changes nothing only crowds the history.
        if pin && self.prefs.version_history {
            if self.saved_is_newest_version() {
                self.session
                    .info("Saved · nothing new since the last version");
            } else if self.pin_saved_version().is_some() {
                self.session.info("Version saved");
            }
        }

        // Only after a successful save, so exports never describe something unsaved.
        if self.prefs.export_on_save {
            self.export_all(crate::panels::ExportAll::Quietly);
        }
        true
    }

    /// Whether the open document's file changed under it since this session last
    /// read or wrote it (`library::disk`). A change holds the save and puts the
    /// question ([`Self::disk_clash_card`]); every caller of a refused save already
    /// treats it as failed (the tab stays dirty, the close stays open).
    pub(super) fn disk_changed(&mut self) -> bool {
        let session = &mut self.session;
        let (Some(path), Some(stamp)) = (session.path.as_deref(), session.disk.as_mut()) else {
            return false;
        };
        if !stamp.check(path) {
            return false;
        }
        session.clash = crate::session::Clash::Ask;
        true
    }

    /// Pin the file the open document was just saved to as a version, answering
    /// the copy's path. `None` for a file the library does not list, which has no
    /// id to pin to, and after reporting a failed pin.
    pub(crate) fn pin_saved_version(&mut self) -> Option<std::path::PathBuf> {
        let path = self.session.path.clone()?;
        // The document may have just been filed; the entry carries the version's id.
        self.library.refresh();
        let entry = self.library.entry_at(&path).cloned()?;
        // A pin adds a version and may prune the oldest.
        self.version_list = None;
        match crate::library::store::pin_version(&self.library.root, &entry) {
            Ok(pinned) => pinned,
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Version failed: {e}"));
                None
            }
        }
    }

    /// Whether the file the open document was just saved to is its newest version
    /// byte for byte. No refresh: a document the library does not list yet was
    /// just filed, so it has no versions.
    fn saved_is_newest_version(&self) -> bool {
        let Some(path) = self.session.path.as_deref() else {
            return false;
        };
        self.library.entry_at(path).is_some_and(|entry| {
            crate::library::store::same_as_newest_version(&self.library.root, entry)
        })
    }

    /// File a document that has never been saved, under whatever name it carries.
    /// Returns the path, or `None` after reporting the failure.
    fn file_untitled(&mut self) -> Option<std::path::PathBuf> {
        let name = self
            .session
            .doc
            .meta()
            .name
            .clone()
            .unwrap_or_else(|| "Untitled".to_string());
        let project = self
            .session
            .doc
            .meta()
            .project
            .clone()
            .and_then(|id| self.library.projects.get(&id).cloned());
        let root = self.library.root.clone();
        match crate::library::store::file_document(
            &root,
            project.as_ref(),
            &name,
            &mut self.session.doc,
        ) {
            Ok(path) => {
                self.library.refresh();
                Some(path)
            }
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Could not create the file: {e}"));
                None
            }
        }
    }

    /// Queue an autosave (never a pin) if the interval has elapsed and the session is
    /// dirty — an idle session writes nothing, which sync clients would upload.
    ///
    /// `mark_saved` and the export happen on the result ([`Self::apply_disk`]), so the
    /// session stays dirty until the bytes land. `is_saving` is not redundant with the
    /// clock: a short interval could put two writes of one path in flight.
    pub(super) fn autosave_tick(&mut self, ctx: &egui::Context) {
        let interval = self.prefs.autosave_secs;
        if interval == 0 || !self.session.is_dirty() || self.session.is_saving() {
            return;
        }
        // Held until the user answers whether to reload or overwrite.
        if self.session.clash != crate::session::Clash::Clear {
            return;
        }
        if self.last_autosave.elapsed().as_secs() < interval {
            return;
        }
        // A never-filed document is not autosaved into existence.
        let Some(path) = self.session.path.clone() else {
            return;
        };
        // Stamped at queue time: a back-off on failure.
        self.last_autosave = std::time::Instant::now();
        // Checked here rather than on the writer: the answer is a question on screen.
        if self.disk_changed() {
            return;
        }
        let at = self.session.revision();
        let doc = self.session.doc.clone();
        let history = self.kept_history();
        self.session.begin_save(at);
        self.writer(ctx).document(&path, doc, at, history);
    }

    /// The undo history to keep beside the document's next write, cut to the *Undo
    /// history* setting: `None` for a document with no id or outside the library — a
    /// copy elsewhere carrying a library document's id would write over that
    /// document's history — and an empty one, which forgets any kept before, for a
    /// size of zero.
    pub(super) fn kept_history(&self) -> Option<crate::library::writer::KeptHistory> {
        let path = self.session.path.as_deref()?;
        if !path.starts_with(&self.library.root) {
            return None;
        }
        Some(crate::library::writer::KeptHistory {
            root: self.library.root.clone(),
            id: self.session.doc.meta().id.clone()?,
            history: self
                .session
                .history
                .saved(usize::try_from(self.prefs.history_size).unwrap_or(usize::MAX)),
        })
    }

    /// Take a crash snapshot if the interval has elapsed and something has been
    /// committed since the last one, queued onto [`writer::Writer`].
    ///
    /// Three gates: dirty, at most once every [`SNAPSHOT_SECS`], and a new revision. Unlike
    /// autosave there is no path gate: a snapshot goes to `.recovery/`, so a never-saved
    /// document is covered too.
    ///
    /// [`SNAPSHOT_SECS`]: crate::library::recovery::SNAPSHOT_SECS
    /// [`writer::Writer`]: crate::library::writer::Writer
    pub(crate) fn recovery_tick(&mut self, ctx: &egui::Context) {
        use crate::library::recovery;
        // The frame drains results ([`MastikApp::disk_results`]) first; a test driving this
        // directly has to drain them itself.
        if !self.session.is_dirty() {
            // Clean: the file on disk is the document, so the snapshot is stale.
            self.drop_recovery();
            return;
        }
        let due = self
            .recovery
            .last
            .is_none_or(|t| t.elapsed().as_secs() >= recovery::SNAPSHOT_SECS);
        if !due || self.recovery.at == Some(self.session.revision()) {
            return;
        }
        let key = match self.recovery.key.clone() {
            Some(key) => key,
            None => {
                // The document's id (minted for a never-filed one), so the snapshot
                // matches back to its file.
                let key = self
                    .session
                    .doc
                    .meta()
                    .id
                    .clone()
                    .unwrap_or_else(recovery::mint_key);
                self.recovery.key = Some(key.clone());
                key
            }
        };
        let root = self.library.root.clone();
        // Stamped whichever way it goes, so a failing folder backs off.
        self.recovery.last = Some(std::time::Instant::now());
        // `recovery.at` means "this revision is on disk", so only the worker's answer sets it.
        let at = self.session.revision();
        let doc = self.session.doc.clone();
        self.writer(ctx).snapshot(&root, &key, doc, at);
    }

    /// The background writer, started on the first job; the `Context` is cloned into the
    /// worker so a result can `request_repaint`.
    fn writer(&mut self, ctx: &egui::Context) -> &mut crate::library::writer::Writer {
        self.writer
            .get_or_insert_with(|| crate::library::writer::Writer::spawn(ctx))
    }

    /// Apply whatever the writer has finished, without waiting. Called at the top of the
    /// frame, ahead of both ticks, which gate on state a result changes.
    pub(super) fn disk_results(&mut self) {
        let Some(writer) = self.writer.as_mut() else {
            return;
        };
        let done = writer.drain();
        self.apply_disk(done);
    }

    /// Block until the writer's queue is empty, then apply it. Only where there is no
    /// next frame (a close), where this frame writes the same file itself
    /// ([`Self::save_file`]), or where the library folder is about to move.
    pub(crate) fn disk_settle(&mut self) {
        let Some(writer) = self.writer.as_mut() else {
            return;
        };
        let done = writer.settle();
        self.apply_disk(done);
    }

    /// The one reader of [`writer::Done`].
    ///
    /// [`writer::Done`]: crate::library::writer::Done
    pub(super) fn apply_disk(&mut self, done: Vec<crate::library::writer::Done>) {
        use crate::library::writer::Done;
        for msg in done {
            match msg {
                // Dropped with no key (finished after `drop_recovery`): a stale `at`
                // could silence the replacing document's first snapshot.
                Done::Snapshotted(at) => {
                    if self.recovery.key.is_some() {
                        self.recovery.at = Some(at);
                    }
                }
                Done::SnapshotFailed(e) => {
                    if !self.recovery.warned {
                        self.recovery.warned = true;
                        self.session
                            .fail(format!("Crash recovery is not running: {e}"));
                    }
                }
                Done::Forgot => {}
                // The export follows a landed save; a superseded write is not one.
                Done::Saved { path, at, stamp } => {
                    // Whether or not the session goes clean: the file is this
                    // write now, superseded or not.
                    if self.session.path.as_deref() == Some(path.as_path()) {
                        self.session.disk = stamp;
                    }
                    if self.session.finish_save(&path, at) && self.prefs.export_on_save {
                        self.export_all(crate::panels::ExportAll::Quietly);
                    }
                }
                // No latch, unlike the snapshot's: each failed save is reported.
                Done::SaveFailed(e) => {
                    self.session.save_failed();
                    let e = crate::private::io_error(&e);
                    self.session.fail(format!("Save failed: {e}"));
                }
            }
        }
    }

    /// *Recover unsaved work?* — drawn before the `View::Dashboard` return in
    /// [`eframe::App::ui`] so it appears over either screen.
    ///
    /// Recovering never writes the user's file: the snapshot loads with the original's
    /// path, marked unsaved ([`EditorSession::mark_unsaved`]), and is kept, adopted by
    /// [`Self::recovery_tick`]. [`Self::recover`] opens it in a tab of its own, so the
    /// document in front keeps its work and its snapshot.
    pub(super) fn recovery_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.recovery.pending.last().cloned() else {
            return;
        };
        let waiting = self.recovery.pending.len();
        let mut decision: Option<RecoverChoice> = None;
        let modal = crate::ui::modal_card("recover-unsaved", ctx, |ui| {
            ui.set_width(crate::ui::menu_inner_w(
                crate::ui::CARD_W,
                crate::ui::CANVAS_CARD_PAD,
            ));
            // The ✕ dismisses this launch's asking, never the snapshot ([`RecoverChoice::Later`]).
            if crate::ui::modal_title(ui, "Recover unsaved work?") {
                decision = Some(RecoverChoice::Later);
            }
            crate::ui::title_gap(ui);
            let name = crate::private::document(&pending.name, 0);
            // No time clause for an unreadable stamp: `0` or `now` would both mislead.
            ui.label(
                egui::RichText::new(match pending.written {
                    Some(written) => format!(
                        "“{}” has changes from {} that were never saved — Mastik \
                         closed before they reached the file.",
                        name,
                        crate::library::clock::relative_label(crate::library::clock::since(
                            written
                        ))
                        .to_lowercase()
                    ),
                    None => format!(
                        "“{}” has changes that were never saved — Mastik closed \
                         before they reached the file.",
                        name
                    ),
                })
                .size(crate::ui::CONTROL_PT)
                .color(theme::text::muted()),
            );
            if pending.target.is_none() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "This document was never saved, so it comes back untitled.",
                    )
                    .size(crate::ui::CONTROL_PT)
                    .color(theme::text::faint()),
                );
            }
            if waiting > 1 {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("{} more after this one.", waiting - 1))
                        .size(crate::ui::CONTROL_PT)
                        .color(theme::text::faint()),
                );
            }
            let buttons = [
                ("Discard", crate::ui::FieldButton::Danger),
                ("Recover", crate::ui::FieldButton::Primary),
            ];
            match crate::ui::footer_buttons(ui, &buttons) {
                Some(0) => decision = Some(RecoverChoice::Discard),
                Some(_) => decision = Some(RecoverChoice::Recover),
                None => {}
            }
        });
        // Escape and the backdrop are *Later*, never *Discard*.
        if modal.should_close() {
            decision = Some(RecoverChoice::Later);
        }

        match decision {
            Some(RecoverChoice::Recover) => {
                self.recovery.pending.pop();
                self.recover(&pending);
            }
            Some(RecoverChoice::Discard) => {
                self.recovery.pending.pop();
                self.forget_snapshot(&pending.key);
            }
            // Popped without deleting: the next launch offers it again.
            Some(RecoverChoice::Later) => {
                self.recovery.pending.pop();
            }
            None => {}
        }
    }

    /// Load a snapshot unsaved, in the tab already holding its file or a new one. Not
    /// an `open_path`: a recovery does not touch *Recent*, `prefs.last_document` or
    /// `collapse_groups_on_open`.
    pub(super) fn recover(&mut self, pending: &crate::library::recovery::Pending) {
        let bytes = match std::fs::read(&pending.path) {
            Ok(b) => b,
            Err(e) => return self.session.fail(format!("Recovery failed: {e}")),
        };
        let doc = match mastik_core::io::load(&bytes) {
            Ok(d) => d,
            Err(e) => return self.session.fail(format!("Recovery failed: {e}")),
        };
        self.tab_for_adopting(pending.target.as_deref());
        // The snapshot of the state being replaced, dropped before the adopt
        // overwrites `recovery.key`, or it is offered at every launch forever. Only
        // the same file's: `tab_for_adopting` parked any other document with its own.
        self.drop_recovery();
        self.session.adopt_document(doc, pending.target.clone());
        // After `adopt_document`, which sets it clean.
        self.session.mark_unsaved();
        self.reset_transient_state();
        self.ensure_document_fonts();
        // Adopted rather than re-minted, so the next tick keeps the same file current.
        self.recovery.key = Some(pending.key.clone());
        self.recovery.at = None;
        self.recovery.last = None;
        self.view = View::Editor;
        self.session.info("Unsaved changes recovered");
    }

    /// Forget this session's crash snapshot: the work it held is on disk, or the user has
    /// said to throw it away. The tick only runs on an editor frame, so whatever ends the
    /// session or replaces its document calls this itself ([`Self::close_confirmation`],
    /// [`Self::go_to_dashboard`], [`Self::adopt_opened`], [`Self::recover`]).
    pub(crate) fn drop_recovery(&mut self) {
        // `library.root` is read now, not remembered with the key: a moved library carried
        // the snapshot along.
        if let Some(key) = self.recovery.key.take() {
            self.forget_snapshot(&key);
        }
        self.recovery.at = None;
        self.recovery.last = None;
    }

    /// Delete the snapshot filed under `key` down the writer's queue, so an in-flight
    /// write cannot put it back. With no writer, the removal goes straight to disk.
    pub(crate) fn forget_snapshot(&mut self, key: &str) {
        let root = self.library.root.clone();
        match self.writer.as_mut() {
            Some(writer) => writer.forget(&root, key),
            None => crate::library::recovery::remove(&root, key),
        }
    }
}
