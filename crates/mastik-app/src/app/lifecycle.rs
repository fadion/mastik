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
            // The filed path is recorded at once, so a failure of the write below
            // retries at this file rather than filing a second copy of the id. A
            // stamp held from another file is no stamp of this one.
            None => match self.file_untitled() {
                Some(p) => {
                    self.session.path = Some(p.clone());
                    self.session.disk = None;
                    p
                }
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
    /// id to pin to, for a copy carrying another file's id, and after reporting a
    /// failed pin.
    pub(crate) fn pin_saved_version(&mut self) -> Option<std::path::PathBuf> {
        let path = self.session.path.clone()?;
        // The document may have just been filed; the entry carries the version's id.
        self.library.refresh();
        let entry = self.library.entry_at(&path).cloned()?;
        // A copy carrying another file's id pins nothing into that file's folder.
        if self.no_versions_why().is_some() {
            return None;
        }
        // A pin adds a version, so the card lists again.
        self.versions.list = None;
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
        self.no_versions_why().is_none()
            && self.library.entry_at(path).is_some_and(|entry| {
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
                // The document's id, so the snapshot matches back to its file in
                // the library. Minted instead for a never-filed document, and for
                // a copy that shares the id with another (one outside the library,
                // or one whose id a tab behind already files under): keyed by the
                // id, the two would overwrite and delete each other's snapshot,
                // and recovery would put one's work into the other's file. So also
                // for a library file that is not the id's owner, the file
                // `recovery::pending` matches the id to.
                let path = self.session.path.as_deref();
                let filed = path.is_some_and(|p| p.starts_with(&self.library.root));
                let owns = |id: &str| {
                    let owner = self.library.id_owner(id).map(|e| e.path.as_path());
                    owner.is_none() || owner == path
                };
                let key = (self.session.doc.meta().id.clone())
                    .filter(|id| filed && owns(id) && !self.snapshot_key_held(id))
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
    /// ([`Self::save_file`]), where the library folder is about to move, or where
    /// the session leaves the fields (a tab parked or discarded), since a result
    /// landing after the swap would be applied to the incoming session.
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
        // A tab behind holding unsaved changes to the same file (an agent's) is
        // newer work than the snapshot: it is not replaced, and the snapshot
        // waits for the next launch.
        let behind_unsaved = (pending.target.as_deref())
            .and_then(|p| self.tab_of_path(p))
            .and_then(|id| self.tabs.get(id))
            .is_some_and(
                |t| matches!(&t.body, crate::tabs::Body::Parked(p) if p.session.is_dirty()),
            );
        if behind_unsaved {
            return self.session.fail(
                "Not recovered: its tab holds newer unsaved changes; save or close them first",
            );
        }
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

    /// Leave the editor for the library, autosaving on the way out rather than asking;
    /// a never-filed document keeps its unsaved state in memory.
    ///
    /// The text session is committed first ([`Self::finish_text_first`], as every exit
    /// does): a save before it would miss what was typed and `drop_recovery` would take
    /// the last copy.
    pub(crate) fn go_to_dashboard(&mut self) {
        self.finish_text_first();
        self.end_trial_outline();
        if self.session.is_dirty() && self.session.path.is_some() {
            self.save_file(false);
        }
        // A never-filed document was not saved above and its snapshot is all it has.
        // No tick runs while the library is in front, so it is brought up to date now.
        if self.session.is_dirty() {
            let ctx = self.egui_ctx.clone();
            self.recovery.last = None;
            self.recovery_tick(&ctx);
        } else {
            self.drop_recovery();
        }
        self.view = View::Dashboard;
        self.library.refresh();
        self.library.reload_projects();
        // Once per visit, not per refresh: the sweep is a `read_dir` over the cover cache.
        self.covers.sweep(&self.library.entries);
        self.index.sweep(&self.library.entries);
        // Editor chrome that would otherwise float over the dashboard. An armed
        // eyedropper first: its input gate runs on every screen, and the library
        // has no canvas and no Escape to disarm it from.
        self.disarm_dropper();
        self.doc_now.picker = None;
        self.context_menu = None;
        self.open_menu = TopMenu::None;
        self.rename_entry = None;
        // The close card too (reachable via `Ctrl+O`), or it returns over a clean document.
        self.modals.confirming_close = false;
    }

    /// Open a document into the editor on this frame, in a new tab at the end of the
    /// strip; a document already open has its tab brought forward instead. Reports
    /// failure and stays where it is, so the dashboard row can be tried again.
    pub(crate) fn open_path(&mut self, path: &std::path::Path) {
        if let Some(id) = self.tab_of_file(path) {
            match self.tabs.get(id).map(|t| &t.body) {
                Some(crate::tabs::Body::Unloaded { .. }) => {
                    if self.load_now(id) {
                        self.leave_library_for_editor();
                    }
                }
                _ => self.activate_tab(id),
            }
            return;
        }
        match read_opened(path, &self.library.root, self.prefs.history_size > 0) {
            Ok(opened) => self.adopt_opened_with(path, opened),
            Err(why) => self.session.fail(why),
        }
    }

    /// Open `path` with the read and the load on a worker: its tab comes to the front
    /// at once, pulsing until [`Self::poll_open`] adopts the document. A document
    /// already open has its tab brought forward instead.
    pub(crate) fn begin_open(&mut self, path: &std::path::Path) {
        let found = self.tab_of_file(path);
        if let Some(id) = found
            && !matches!(
                self.tabs.get(id).map(|t| &t.body),
                Some(crate::tabs::Body::Unloaded { .. })
            )
        {
            self.activate_tab(id);
            return;
        }
        // Asked for again while its read is in flight: its tab is shown, so the
        // read lands in front rather than being dropped behind the library.
        if let Some(o) = self.opening.as_ref().filter(|o| o.path == path) {
            self.tabs.shown = Some(o.tab);
            self.leave_library_for_editor();
            return;
        }
        let id = found.unwrap_or_else(|| {
            self.tabs.add(crate::tabs::Body::Unloaded {
                path: path.to_path_buf(),
                failed: None,
            })
        });
        self.read_into_tab(id, path, found.is_none());
        self.tabs.shown = Some(id);
        self.leave_library_for_editor();
    }

    /// Start the worker reading `path` for tab `id`; with no thread to be had, read
    /// it on this one.
    pub(crate) fn read_into_tab(
        &mut self,
        id: crate::tabs::TabId,
        path: &std::path::Path,
        fresh: bool,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let at = path.to_path_buf();
        let root = self.library.root.clone();
        let keep = self.prefs.history_size > 0;
        let spawned = std::thread::Builder::new()
            .name("mastik-open".into())
            .spawn(move || {
                let _ = tx.send(read_opened(&at, &root, keep));
            });
        match spawned {
            Ok(_) => {
                self.opening = Some(Opening {
                    path: path.to_path_buf(),
                    tab: id,
                    fresh,
                    from_editor: self.view == View::Editor,
                    rx,
                    at: std::time::Instant::now(),
                });
            }
            Err(_) => {
                self.load_now(id);
            }
        }
    }

    /// The editor in front, from wherever the window was.
    fn leave_library_for_editor(&mut self) {
        if self.view == View::Dashboard {
            self.leave_library();
        }
        self.view = View::Editor;
    }

    /// Adopt a document [`Self::begin_open`] finished loading, or report why it could not;
    /// keeps frames coming meanwhile, for the pulse.
    pub(crate) fn poll_open(&mut self, ctx: &egui::Context) {
        let Some(o) = &self.opening else {
            return;
        };
        match o.rx.try_recv() {
            Ok(loaded) => {
                let o = self.opening.take().expect("polled above");
                self.land_open(o, loaded);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let o = self.opening.take().expect("polled above");
                self.land_open(o, Err("Load error: the reader stopped".into()));
            }
        }
    }

    /// What a finished read does. A tab no longer in front stays only a path, read
    /// again when it is shown, so a slow file never pulls the window away from what
    /// the user went to. A failed read closes a tab made for it, back to where the
    /// open began (the library, or the tab in front), and leaves any other tab
    /// saying why.
    fn land_open(&mut self, o: Opening, loaded: Result<Opened, String>) {
        let in_front = self.front_tab() == Some(o.tab);
        // An agent may have opened the file into the tab while it read: that
        // session is newer than these bytes, and is shown instead.
        let unloaded = matches!(
            self.tabs.get(o.tab).map(|t| &t.body),
            Some(crate::tabs::Body::Unloaded { .. })
        );
        match loaded {
            Ok(opened) if in_front && unloaded => self.adopt_opened_with(&o.path, opened),
            Ok(_) if in_front => self.activate_tab(o.tab),
            Ok(_) => {}
            Err(why) if o.fresh => {
                if in_front {
                    match self.tabs.active.filter(|_| o.from_editor) {
                        Some(back) => self.tabs.shown = Some(back),
                        None => self.view = View::Dashboard,
                    }
                }
                self.discard_tab(o.tab);
                // Never open, so nothing for `Ctrl+Shift+T` to bring back.
                self.tabs.closed.pop();
                self.session.fail(why);
            }
            Err(why) => self.tab_failed(o.tab, why),
        }
    }

    /// Wait for `Self::begin_open`'s worker and adopt what it read (tests only).
    #[cfg(test)]
    pub(crate) fn settle_open(&mut self) {
        let Some(o) = self.opening.take() else {
            return;
        };
        let loaded =
            o.rx.recv_timeout(std::time::Duration::from_secs(20))
                .unwrap_or_else(|_| Err("Load error: the reader stopped".into()));
        self.land_open(o, loaded);
    }

    /// [`Self::adopt_opened`], then take up the undo history kept for the file read
    /// and the file's stamp.
    pub(crate) fn adopt_opened_with(
        &mut self,
        path: &std::path::Path,
        (doc, history, stamp): Opened,
    ) {
        self.adopt_opened(path, doc);
        self.session.disk = stamp;
        if let Some(history) = history {
            self.session.resume_history(history);
        }
    }

    /// The half of an open after the bytes are a document: the library's bookkeeping, the
    /// tab, the session, and the editor.
    pub(crate) fn adopt_opened(&mut self, path: &std::path::Path, doc: mastik_core::Document) {
        if let Some(id) = doc.meta().id.clone() {
            self.library.local.mark_opened(&id);
            self.library.local.save();
        }
        self.tab_for_adopting(Some(path));
        if self.view == View::Dashboard {
            self.leave_library();
        }
        // Before the adopt: past it the old snapshot's key cannot be named. Only a
        // reload of the same file reaches one; any other document was parked with its
        // own.
        self.drop_recovery();
        self.session.adopt_document(doc, Some(path.to_path_buf()));
        self.reset_transient_state();
        self.reopen_last_page();
        self.reopen_last_view();
        self.reopen_prototype_mode();
        // After the reset, which empties `collapsed`.
        if self.prefs.collapse_groups_on_open {
            self.collapse_all();
        }
        self.ensure_document_fonts();
        self.last_autosave = std::time::Instant::now();
        self.view = View::Editor;
        self.prefs.last_document = Some(path.to_path_buf());
        self.prefs.save();
    }

    /// Close every canvas card that keeps a standing preview of the document in
    /// front (the lane cards, Clean up, Distort, the warp envelope): a tab parked
    /// or a document left would otherwise keep it drawn with no card.
    pub(crate) fn close_transient_cards(&mut self) {
        self.close_repeat();
        self.close_blend();
        self.close_brush();
        self.close_cleanup();
        self.close_distort();
        self.close_warp();
    }

    pub(crate) fn reset_transient_state(&mut self) {
        // A document opens with the contrast check and the simulation off.
        self.doc_now = DocTransient::default();
        // Skips and picked targets name the old document's colours.
        self.colour_review.forget_document();
        self.close_transient_cards();
        // The fields below live in their panes' own state and are cleared by hand; one
        // this list misses dangles rather than collides (`NodeId` carries a random
        // per-session actor).
        self.layers.collapsed.clear();
        self.layers.filter = None;
        self.layers.drag = None;
        self.kits.picker = None;
        // A photo asked for in the document left behind is not placed in this one.
        self.assets.drop_fetch();
        self.kits.placing = None;
        self.vars.browser = None;
        self.vars.complete = None;
        self.vars.retype = None;
        self.vars.field_menu = None;
        self.vars.mode_menu = None;
        self.vars.style_menu = None;
        self.vars.style_picker = None;
        self.vars.style_naming = None;
        self.modals.making_local = None;
        self.modals.kits_used = false;
        self.modals.versions = false;
        self.versions.compare = false;
        self.versions.pick = None;
        self.versions.opened = None;
        self.versions.diffs.stop();
        // Kept, as every way out of the name field but Escape keeps it.
        if let Some(n) = self.versions.naming.take() {
            self.commit_version_name(n);
        }
        self.modals.making_all_local = None;
        self.modals.unsharing_kit = None;
    }

    /// The update chip's click, from either screen's bar: ask the window to close and
    /// apply the update once it has, or say why not.
    pub(crate) fn restart_to_update(&mut self) {
        // The count is of processes, headless `mastik export` included.
        if let crate::platform::update::Restart::OthersOpen(n) = self.updater.restart() {
            let (count, them) = if n == 1 {
                ("Another Mastik is", "it")
            } else {
                ("Other copies of Mastik are", "them")
            };
            self.session.info(format!(
                "{count} running: close {them} first, since installing the update stops every Mastik"
            ));
        }
    }

    /// Intercept the window close so unsaved work is never lost silently.
    ///
    /// Re-armed on every close request: the title bar's ✕ is not covered by the card, and
    /// an uncancelled second click would close the window.
    pub(crate) fn handle_close_request(&mut self, ctx: &egui::Context) {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if !requested {
            return;
        }
        self.commit_text_before_closing();
        // Retouching is in no document yet, so the card's *Save* could not keep
        // it: the close waits until it is applied or discarded, and landed.
        if self.retouch_unsaved() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Or the next close for any reason would apply the update.
            self.updater.restart_called_off();
            if self.retouch.is_some() {
                return self
                    .session
                    .info(crate::cards::retouch::FINISH_RETOUCH_FIRST);
            }
            if let Some(tab) = self.retouch_held_tab() {
                self.activate_tab(tab);
            }
            return self.session.info(crate::pictures::STILL_REWRITING);
        }
        // A tab's own question gives way to the window's, which covers it.
        if self.any_unsaved() {
            self.modals.closing_tabs.clear();
            self.modals.confirming_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    /// Commit a live, changed text session before a close puts its question: its
    /// buffer is not in the document, so *Save* would miss it and the tab would not
    /// be listed. An unchanged session stays open.
    pub(crate) fn commit_text_before_closing(&mut self) {
        if self.doc_now.text.as_ref().is_some_and(TextSession::changed) {
            self.finish_text_edit();
        }
    }

    /// *Changed on disk*: a save of the open document found its file written by
    /// someone else since this session read or wrote it ([`Self::disk_changed`]).
    /// *Reload* takes the file's version, *Overwrite* saves this one over it, and
    /// *Later* (also ✕, Escape and the backdrop) holds autosave until the next save
    /// asks again.
    pub(super) fn disk_clash_card(&mut self, ctx: &egui::Context) {
        use crate::session::Clash;
        if self.session.clash != Clash::Ask {
            return;
        }
        let name = self.shown_title();
        let dirty = self.session.is_dirty();
        let mut decision: Option<usize> = None;
        let modal = crate::ui::modal_card("disk-clash", ctx, |ui| {
            ui.set_width(crate::ui::menu_inner_w(
                crate::ui::CARD_W,
                crate::ui::CANVAS_CARD_PAD,
            ));
            if crate::ui::modal_title(ui, "Changed on disk") {
                decision = Some(0);
            }
            crate::ui::title_gap(ui);
            let what = if dirty {
                "Reload it to take that version and lose the changes made here, or overwrite it with this one."
            } else {
                "Reload it to take that version, or overwrite it with this one."
            };
            ui.label(
                egui::RichText::new(format!(
                    "“{name}” was changed outside Mastik since it was last saved here. {what}"
                ))
                .size(crate::ui::CONTROL_PT)
                .color(theme::text::muted()),
            );
            let reload = if dirty {
                crate::ui::FieldButton::Danger
            } else {
                crate::ui::FieldButton::Off
            };
            let buttons = [
                ("Later", crate::ui::FieldButton::Off),
                ("Reload", reload),
                ("Overwrite", crate::ui::FieldButton::Primary),
            ];
            if let Some(i) = crate::ui::footer_buttons(ui, &buttons) {
                decision = Some(i);
            }
        });
        if modal.should_close() {
            decision.get_or_insert(0);
        }
        match decision {
            Some(0) => {
                self.session.clash = Clash::Held;
                self.session.info(format!(
                    "“{name}” is not autosaved until it is reloaded or overwritten"
                ));
            }
            Some(1) => self.reload_from_disk(),
            Some(_) => self.overwrite_disk(),
            None => {}
        }
    }

    /// Save the open document over a file someone else changed: *Changed on
    /// disk*'s *Overwrite*.
    pub(super) fn overwrite_disk(&mut self) {
        // Stamped with the version being written over, not left unchecked: the
        // save passes for exactly that file, and if it fails, a later outside
        // change is still asked about rather than autosaved over.
        if let Some(path) = self.session.path.clone() {
            self.session.disk = crate::library::disk::Stamp::read(&path);
        }
        self.session.clash = crate::session::Clash::Clear;
        if self.save_file(false) {
            let name = self.shown_title();
            self.session.info(format!("Saved over “{name}”"));
        }
    }

    /// *Changed on disk*'s *Reload*: [`Self::read_again`], and a failure holds
    /// autosave, saying why.
    pub(super) fn reload_from_disk(&mut self) {
        match self.read_again() {
            Ok(()) => self.session.info("Reloaded from disk"),
            Err(why) => {
                self.session.clash = crate::session::Clash::Held;
                self.session.fail(why);
            }
        }
    }

    /// Read the open document's file again in place of the session, its unsaved
    /// changes and undo steps dropped.
    fn read_again(&mut self) -> Result<(), String> {
        let Some(path) = self.session.path.clone() else {
            return Ok(());
        };
        let opened = read_opened(&path, &self.library.root, self.prefs.history_size > 0)?;
        // The same file's tab is in front, so the adopt replaces it in place.
        self.adopt_opened_with(&path, opened);
        Ok(())
    }

    /// Look at the open document's file while it is open: every
    /// `disk::WATCH_EVERY` seconds and when the window gets the focus back, as the
    /// kits it uses are. A clean document whose file changed is read again
    /// ([`Self::follow_disk`]); one with unsaved changes asks now (*Changed on
    /// disk*), before more edits land on the old version.
    pub(crate) fn watch_disk(&mut self, ctx: &egui::Context) {
        let (now, focused) = ctx.input(|i| (i.time, i.viewport().focused.unwrap_or(true)));
        if let Some(wait) = self.watch_disk_at(now, focused) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// [`Self::watch_disk`] at the input clock's `now`, answering how long until
    /// the next look — `None` when there is nothing to watch.
    pub(crate) fn watch_disk_at(&mut self, now: f64, focused: bool) -> Option<f64> {
        use crate::library::disk::WATCH_EVERY;
        // Unstamped, or a question already out.
        if self.session.disk.is_none() || self.session.clash != crate::session::Clash::Clear {
            let _ = self.disk_watch.due(now, focused);
            return None;
        }
        // Before `due`, which would spend a look owed (the focus coming back) on
        // a frame that cannot take it; the first frame free of these takes it.
        if self.holds_off_the_watch() {
            return Some(WATCH_EVERY);
        }
        if let Err(wait) = self.disk_watch.due(now, focused) {
            return Some(wait);
        }
        let session = &mut self.session;
        let changed = match (session.path.as_deref(), session.disk.as_mut()) {
            (Some(path), Some(stamp)) => stamp.check(path),
            _ => false,
        };
        if !changed {
            return Some(WATCH_EVERY);
        }
        if self.session.is_dirty() {
            self.session.clash = crate::session::Clash::Ask;
        } else if self.follow_disk().is_ok() {
            let name = self.shown_title();
            self.session
                .info(format!("Reloaded “{name}”: it changed on disk"));
        }
        // A failed read (a file still being written) is looked at again next time.
        Some(WATCH_EVERY)
    }

    /// Whether something live would make the watch's silent reload lose work or
    /// pull ids from under it: a write of the app's own in flight, which would
    /// read as a change; a modal; a text edit, a drag, a pen path or a pencil
    /// stroke; an open colour picker; or a name, description, link, annotation, hex
    /// or style name being typed. The hex and style-name buffers count only while a field
    /// holds the keyboard, since a row that stops drawing mid-edit leaves its
    /// buffer behind and would hold the watch off for good.
    pub(super) fn holds_off_the_watch(&self) -> bool {
        let typing = || self.egui_ctx.memory(|m| m.focused().is_some());
        self.session.is_saving()
            || self.modal_is_up()
            || self.doc_now.text.is_some()
            || !matches!(self.doc_now.drag, Drag::None)
            || self.doc_now.pen.is_some()
            || self.doc_now.pencil.is_some()
            || self.doc_now.picker.is_some()
            || self.doc_now.name_edit.is_some()
            || self.doc_now.desc_edit.is_some()
            || self.doc_now.link_edit.is_some()
            || self.doc_now.href_edit.is_some()
            || self.doc_now.annotation_edit.is_some()
            || self.layers.renaming_layer.is_some()
            || self.retouch.is_some()
            || self.warp.is_some()
            || ((self.doc_now.paint_hex.is_some() || self.vars.style_naming.is_some()) && typing())
    }

    /// The watch's reload of a clean document whose file changed: [`Self::read_again`],
    /// keeping where the user was — the page, the camera, the folds, the layers
    /// still in the file selected and the kit's way back to its document.
    pub(super) fn follow_disk(&mut self) -> Result<(), String> {
        // Left first, so the selection a compare took aside is the one kept.
        self.leave_compare();
        self.remember_view();
        let selected = self.session.selection.ids().to_vec();
        let collapsed = self.layers.collapsed.clone();
        let kit_return = self.doc_now.kit_return.clone();
        self.read_again()?;
        self.doc_now.kit_return = kit_return;
        let doc = &self.session.doc;
        let page = self.session.page;
        let kept: Vec<NodeId> = selected
            .into_iter()
            .filter(|id| doc.page_of(*id) == Some(page))
            .collect();
        self.session.selection.set(kept);
        self.layers.collapsed = collapsed;
        Ok(())
    }

    /// The in-app confirmation shown after a cancelled close of the window, listing
    /// every tab with unsaved changes, or of the tabs being closed
    /// ([`Modals::closing_tabs`](super::Modals::closing_tabs)).
    pub(super) fn close_confirmation(&mut self, ctx: &egui::Context) {
        if !self.modals.confirming_close && self.modals.closing_tabs.is_empty() {
            return;
        }
        let window = self.modals.confirming_close;
        let asked: Vec<crate::tabs::TabInfo> = self
            .tab_infos()
            .into_iter()
            .filter(|t| t.dirty && (window || self.modals.closing_tabs.contains(&t.id)))
            .collect();
        // A scratch session no tab holds has only its own name to give.
        let scratch = (window && self.tabs.active.is_none() && self.session.is_dirty())
            .then(|| self.shown_title());
        let mut decision: Option<CloseChoice> = None;
        // The title's ✕ is *Cancel*: a reflex must not land in the destructive arm.
        let modal = crate::ui::modal_card("confirm-close", ctx, |ui| {
            ui.set_width(crate::ui::menu_inner_w(
                crate::ui::CARD_W,
                crate::ui::CANVAS_CARD_PAD,
            ));
            if crate::ui::modal_title(ui, "Unsaved changes") {
                decision = Some(CloseChoice::Cancel);
            }
            crate::ui::title_gap(ui);
            let count = asked.len() + usize::from(scratch.is_some());
            let sentence = match (asked.first(), &scratch) {
                (Some(one), None) if count == 1 => {
                    format!("“{}” has changes that have not been saved.", one.name)
                }
                (None, Some(name)) => format!("“{name}” has changes that have not been saved."),
                _ => format!("{count} documents have changes that have not been saved."),
            };
            ui.label(
                egui::RichText::new(sentence)
                    .size(crate::ui::CONTROL_PT)
                    .color(theme::text::muted()),
            );
            if count > 1 {
                ui.add_space(8.0);
                unsaved_list(ui, &asked);
            }
            let buttons = [
                ("Cancel", crate::ui::FieldButton::Off),
                ("Discard", crate::ui::FieldButton::Danger),
                ("Save and close", crate::ui::FieldButton::Primary),
            ];
            match crate::ui::footer_buttons(ui, &buttons) {
                Some(0) => decision = Some(CloseChoice::Cancel),
                Some(1) => decision = Some(CloseChoice::Discard),
                Some(_) => decision = Some(CloseChoice::Save),
                None => {}
            }
        });
        // Escape and the backdrop mean *Cancel*; unread, Escape would fall through to the
        // editor's ladder beneath the card.
        if modal.should_close() {
            decision = Some(CloseChoice::Cancel);
        }

        let ids: Vec<crate::tabs::TabId> = asked.iter().map(|t| t.id).collect();
        match decision {
            Some(CloseChoice::Save) if !window => {
                self.modals.closing_tabs.clear();
                // Each in turn in front, since saving a never-filed one files it; one
                // whose save fails stays open.
                for id in ids {
                    self.activate_tab(id);
                    if self.save_file(false) {
                        self.discard_tab(id);
                    }
                }
                self.front_a_held_save();
            }
            Some(CloseChoice::Save) => {
                self.modals.confirming_close = false;
                // The tab in front saves without parking, so its untouched trial
                // outline is taken back here; the others' went as they parked.
                self.end_trial_outline();
                // Each in turn in front, since saving a never-filed one files it.
                for id in ids {
                    self.activate_tab(id);
                    self.save_file(false);
                }
                if self.tabs.active.is_none() && self.session.is_dirty() {
                    self.save_file(false);
                }
                // Close only if every save went through; otherwise a chip-asked
                // restart is called off as *Cancel* does.
                if self.any_unsaved() {
                    self.updater.restart_called_off();
                    self.front_a_held_save();
                } else {
                    // Not in `recovery_tick`: there is no next frame.
                    self.drop_recovery();
                    self.disk_settle();
                    self.close_window(ctx);
                }
            }
            Some(CloseChoice::Discard) if !window => {
                self.modals.closing_tabs.clear();
                for id in ids {
                    self.discard_tab(id);
                }
            }
            Some(CloseChoice::Discard) => {
                self.modals.confirming_close = false;
                let held = self.held_opens();
                if held.is_empty() {
                    for id in ids {
                        self.forget_tab_work(id);
                    }
                    self.drop_recovery();
                    self.disk_settle();
                    self.session.mark_clean();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    // The window stays for the held files, so the discarded work
                    // must go: marked clean, it would stay on screen and the next
                    // edit would autosave it.
                    for id in ids {
                        self.discard_tab(id);
                    }
                    if self.session.is_dirty() {
                        self.discard_scratch();
                    }
                    self.open_held(held);
                }
            }
            Some(CloseChoice::Cancel) => {
                self.modals.confirming_close = false;
                self.modals.closing_tabs.clear();
                // Or the next close for any reason would apply the update.
                self.updater.restart_called_off();
            }
            None => {}
        }
    }

    /// Close the window once its close question is answered, unless the OS asked
    /// to open a file while it was up (macOS hands a Finder open to the running
    /// app): then the close is called off and the file opened, never dropped.
    pub(crate) fn close_window(&mut self, ctx: &egui::Context) {
        let held = self.held_opens();
        if held.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.open_held(held);
        }
    }

    /// The files the OS asked to open while the close question was up, taken off
    /// the queue.
    fn held_opens(&mut self) -> Vec<std::path::PathBuf> {
        if self.os_opens {
            crate::platform::opens::take()
        } else {
            Vec::new()
        }
    }

    /// Call the close off and open `held` ([`Self::held_opens`]).
    fn open_held(&mut self, held: Vec<std::path::PathBuf>) {
        self.updater.restart_called_off();
        for path in held {
            self.open_path(&path);
        }
    }

    /// Bring forward a tab whose save is waiting on *Changed on disk*, unless the
    /// tab in front is one: a *Save and close* that stays open for it then shows
    /// its card rather than nothing.
    fn front_a_held_save(&mut self) {
        use crate::session::Clash;
        if self.session.clash == Clash::Ask {
            return;
        }
        let held = self.tabs.list.iter().find_map(|t| match &t.body {
            crate::tabs::Body::Parked(p) if p.session.clash == Clash::Ask => Some(t.id),
            _ => None,
        });
        if let Some(id) = held {
            self.activate_tab(id);
        }
    }
}

enum CloseChoice {
    Save,
    Discard,
    Cancel,
}

/// The *Unsaved changes* card's list of documents: a dot, the name, and the project
/// it is filed in, or *Not in the library*.
fn unsaved_list(ui: &mut egui::Ui, tabs: &[crate::tabs::TabInfo]) {
    egui::Frame::NONE
        .fill(color::text_a(13))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            for tab in tabs {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let side = crate::ui::UNSAVED_DOT_R * 2.0;
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(side, 14.0), egui::Sense::hover());
                    crate::ui::unsaved_dot(ui.painter(), dot.center());
                    ui.label(
                        egui::RichText::new(&tab.name)
                            .size(crate::ui::CONTROL_PT)
                            .color(color::text()),
                    );
                    let place = match (&tab.project, &tab.path) {
                        (Some(project), _) => project.clone(),
                        (None, Some(_)) => "Unfiled".to_string(),
                        (None, None) => "Not in the library".to_string(),
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(place)
                                .size(crate::ui::SMALL_PT)
                                .color(theme::text::dim()),
                        );
                    });
                });
            }
        });
}

/// What the user did with a crash snapshot (`MastikApp::recovery_modal`). `Later` is what
/// the ✕, `Escape` and the backdrop mean, and must never collapse into `Discard`.
enum RecoverChoice {
    /// Load the snapshot into the session. The file on disk is not written.
    Recover,
    /// Delete the snapshot. The only thing that does.
    Discard,
    /// Stop asking this launch; the snapshot is offered again next time.
    Later,
}

#[cfg(test)]
mod close_confirmation_tests {
    //! The close confirmation is built from the app's own modal vocabulary:
    //! `ui::modal_card` holds `Tab`, and Discard is a `FieldButton::Danger`.

    use super::MastikApp;
    use crate::theme::color;
    use eframe::egui;

    /// Every `RectShape` the last frame painted, flattened: an `egui::Frame` paints
    /// its background and shadow as a `Shape::Vec`.
    fn rects(
        app: &mut MastikApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::RectShape> {
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 800.0));
        let with = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let idle = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        // Read the last frame: a modal's `Area` fades in, scaling every colour.
        // The frame's keyboard focus, as `MastikApp::ui` makes it: it paints the ring.
        let frame = |app: &mut MastikApp, input: egui::RawInput| {
            ctx.run_ui(input, |ui| {
                let _focus = crate::ui::KeyboardFocus::begin(ui.ctx(), false);
                app.close_confirmation(ui.ctx());
            })
        };
        let mut out = frame(app, with);
        for _ in 0..30 {
            out = frame(app, idle.clone());
        }
        fn walk(shape: &egui::Shape, into: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Rect(r) => into.push(r.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, into)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for cs in &out.shapes {
            walk(&cs.shape, &mut found);
        }
        found
    }

    /// Every rect stroked in the accent outside its edge: the card's focus-visible
    /// ring. The edge separates it from the Primary confirm's own accent hairline.
    fn accent_rings(app: &mut MastikApp, ctx: &egui::Context, events: Vec<egui::Event>) -> usize {
        rects(app, ctx, events)
            .iter()
            .filter(|r| {
                r.stroke.color == color::accent()
                    && r.stroke.width > 0.0
                    && r.stroke_kind == egui::StrokeKind::Outside
            })
            .count()
    }

    /// One `Tab` puts the focus ring on screen; the no-key frame is the control,
    /// since the ring paints only after a `Tab`.
    ///
    /// flip: `KeyboardFocus`'s drop skips `focus_ring` → fails at the ring assertion with 0
    #[test]
    fn tabbing_the_unsaved_changes_card_shows_which_button_enter_will_press() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.modals.confirming_close = true;

        assert_eq!(
            accent_rings(&mut app, &ctx, Vec::new()),
            0,
            "the control: the ring is focus-*visible*, so a card nobody has tabbed \
             into wears none"
        );

        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        assert_eq!(
            accent_rings(&mut app, &ctx, vec![tab]),
            1,
            "one Tab must say which control on the card Enter presses"
        );
    }

    /// The card is on the app's card, not egui's: asserts the backdrop weight and the
    /// hairline, since `color::card()` is also egui's window fill and discriminates nothing.
    ///
    /// flip: routing back through `egui::Modal::new` → fails at the backdrop with alpha 100
    #[test]
    fn the_unsaved_changes_card_is_drawn_on_the_apps_own_card() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.modals.confirming_close = true;

        let painted = rects(&mut app, &ctx, Vec::new());
        let fills: Vec<egui::Color32> = painted.iter().map(|r| r.fill).collect();
        assert!(
            fills.contains(&egui::Color32::from_black_alpha(128)),
            "the backdrop is not the app's weight: {fills:?}"
        );
        assert!(
            painted.iter().any(|r| r.fill == color::card()
                && r.stroke.color == color::card().blend(color::divider())
                && r.corner_radius == egui::CornerRadius::same(10)),
            "the card's own frame is missing — ground, hairline and corner: {:?}",
            painted
                .iter()
                .map(|r| (r.fill, r.stroke.color, r.corner_radius))
                .collect::<Vec<_>>()
        );
    }

    /// The `.mastik` files straight in `dir`: the library's documents, not the
    /// recovery snapshots in its `.recovery` folder.
    fn documents_under(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "mastik"))
            .count()
    }

    /// A headless app over a library at a fresh `root`, with tabs `a`, `b` and
    /// `c` opened from files there and the starter tab closed; `a` and `b` carry
    /// an edit and no path, `c` is clean and in front. The tabs, then the root.
    fn three_tabs(
        ctx: &egui::Context,
        tag: &str,
    ) -> (MastikApp, [crate::tabs::TabId; 3], std::path::PathBuf) {
        use mastik_core::{NodeKind, Operation, Transaction};
        let root = std::env::temp_dir().join(format!("mastik-close-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut app = MastikApp::headless(ctx);
        app.prefs.base_folder = Some(root.clone());
        app.library = crate::library::state::Library::open(root.clone());
        let starter = app.tabs.active.unwrap();
        app.discard_tab(starter);
        let tabs = ["a", "b", "c"].map(|name| {
            let mut ids = mastik_core::IdSource::new(7);
            let path = root.join(format!("{name}.mastik"));
            crate::library::store::write_document(&path, &mastik_core::Document::new(ids.mint()))
                .unwrap();
            app.open_path(&path);
            app.tab_of_path(&path).unwrap()
        });
        for tab in &tabs[..2] {
            app.activate_tab(*tab);
            let s = &mut app.session;
            let (id, parent) = (s.ids.mint(), s.page);
            assert!(s.commit(Transaction(vec![Operation::CreateNode {
                id,
                parent,
                index: 0,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            }])));
            s.path = None;
        }
        app.activate_tab(tabs[2]);
        (app, tabs, root)
    }

    /// Answer the card by the button labelled `label`: frames to fade it in, then
    /// move there, press and release.
    fn answer(app: &mut MastikApp, ctx: &egui::Context, label: &str) {
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 800.0));
        let run = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.close_confirmation(ui.ctx()))
                .shapes
        };
        for _ in 0..30 {
            run(app, vec![]);
        }
        let at = run(app, vec![])
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label:?} is drawn"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(app, vec![egui::Event::PointerMoved(at)]);
        run(app, vec![button(true)]);
        run(app, vec![button(false)]);
    }

    /// The window's *Save and close* takes the front tab's untouched trial
    /// outline back before it saves, so the file keeps the shape.
    ///
    /// flip: the window's `CloseChoice::Save` arm without `end_trial_outline` →
    /// fails at "the rect on disk".
    #[test]
    fn closing_the_window_takes_a_trial_outline_back_before_saving() {
        use mastik_core::{NodeKind, Operation, Transaction};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, [a, b, c], root) = three_tabs(&ctx, "window-trial");
        app.discard_tab(a);
        app.discard_tab(b);
        assert_eq!(app.tabs.active, Some(c), "fixture: c alone, in front");
        let s = &mut app.session;
        let (rect, parent) = (s.ids.mint(), s.page);
        assert!(s.commit(Transaction(vec![Operation::CreateNode {
            id: rect,
            parent,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        assert!(app.save_file(false), "fixture: the rect saved");
        app.double_click_pick(Some(rect), mastik_core::kurbo::Point::new(5.0, 5.0));
        assert!(app.trial_outline.is_some(), "fixture: on trial");
        assert!(app.any_unsaved(), "fixture: the outline unsaved");
        app.modals.confirming_close = true;
        answer(&mut app, &ctx, "Save and close");
        let on_disk =
            mastik_core::io::load(&std::fs::read(root.join("c.mastik")).unwrap()).unwrap();
        assert!(
            matches!(
                on_disk.get(rect).map(|n| n.kind()),
                Some(NodeKind::Rect { .. })
            ),
            "the rect on disk"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// *Save and close* over several tabs files each never-filed one and closes
    /// it, leaving the tab not asked about open.
    ///
    /// flip: the tab arm saving only the first asked tab → fails at "both closed".
    #[test]
    fn save_and_close_files_and_closes_every_tab_asked_about() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, [a, b, c], root) = three_tabs(&ctx, "save");
        let before = documents_under(&root);
        app.modals.closing_tabs = vec![a, b];
        answer(&mut app, &ctx, "Save and close");
        assert!(
            app.tabs.get(a).is_none() && app.tabs.get(b).is_none(),
            "both closed"
        );
        assert_eq!(documents_under(&root), before + 2, "both filed");
        assert!(app.tabs.get(c).is_some(), "the tab not asked about stays");
        assert!(app.modals.closing_tabs.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A tab whose save fails stays open with its work; the other still closes.
    ///
    /// flip: the tab arm discarding without reading `save_file`'s answer → fails
    /// at "the failed tab stays".
    #[test]
    fn a_tab_whose_save_fails_stays_open() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, [a, b, c], root) = three_tabs(&ctx, "save-fails");
        // `b` saves under a file standing where its folder should be.
        std::fs::write(root.join("blocker"), b"").unwrap();
        app.activate_tab(b);
        app.session.path = Some(root.join("blocker").join("b.mastik"));
        app.activate_tab(c);
        app.modals.closing_tabs = vec![a, b];
        answer(&mut app, &ctx, "Save and close");
        assert!(app.tabs.get(a).is_none(), "the one that saved closes");
        assert!(app.tabs.get(b).is_some(), "the failed tab stays");
        assert!(app.dirty_tabs().contains(&b), "with its work");
        assert!(app.modals.closing_tabs.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A window's *Save and close* held by a tab whose file changed outside,
    /// saved before another, stays open with that tab in front and its
    /// *Changed on disk* card up.
    ///
    /// flip: `close_confirmation` not calling `front_a_held_save` → fails at
    /// "the held tab comes forward".
    #[test]
    fn save_and_close_held_by_an_outside_change_shows_its_card() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, [a, _, _], root) = three_tabs(&ctx, "save-held");
        app.activate_tab(a);
        let path = root.join("a.mastik");
        app.session.path = Some(path.clone());
        app.session.disk = crate::library::disk::Stamp::read(&path);
        let mut theirs = mastik_core::Document::new(mastik_core::IdSource::new(0x7e2).mint());
        let mut meta = theirs.meta().clone();
        meta.name = Some("Theirs".into());
        theirs.set_meta(meta);
        crate::library::store::write_document(&path, &theirs).unwrap();
        app.modals.confirming_close = true;
        answer(&mut app, &ctx, "Save and close");
        assert!(app.any_unsaved(), "the fixture: the close stays open");
        assert_eq!(
            (app.tabs.active, app.session.clash),
            (Some(a), crate::session::Clash::Ask),
            "the held tab comes forward"
        );
        assert!(app.modal_is_up(), "with its card");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// *Discard* over several tabs closes each asked tab without writing it.
    ///
    /// flip: the tab arm discarding only the first asked tab → fails at "both
    /// closed".
    #[test]
    fn discard_closes_every_tab_asked_about_unwritten() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, [a, b, c], root) = three_tabs(&ctx, "discard");
        let before = documents_under(&root);
        app.modals.closing_tabs = vec![a, b];
        answer(&mut app, &ctx, "Discard");
        assert!(
            app.tabs.get(a).is_none() && app.tabs.get(b).is_none(),
            "both closed"
        );
        assert_eq!(documents_under(&root), before, "nothing written");
        assert!(app.tabs.get(c).is_some(), "the tab not asked about stays");
        assert!(app.modals.closing_tabs.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The window's *Discard* with a file the OS asked to open keeps the window
    /// for that file, and the discarded tabs go rather than stay marked saved.
    ///
    /// flip: the window's `CloseChoice::Discard` arm marking clean whatever is
    /// queued → fails at "the discarded tabs are gone".
    #[test]
    fn discarding_the_window_for_a_queued_open_drops_the_discarded_work() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _queue = crate::platform::opens::test_queue();
        let (mut app, [a, b, c], root) = three_tabs(&ctx, "discard-held");
        let later = root.join("later.mastik");
        let mut ids = mastik_core::IdSource::new(9);
        crate::library::store::write_document(&later, &mastik_core::Document::new(ids.mint()))
            .unwrap();
        app.os_opens = true;
        app.modals.confirming_close = true;
        crate::platform::opens::push([later.clone()]);
        answer(&mut app, &ctx, "Discard");
        let queued = crate::platform::opens::take();
        let gone = app.tabs.get(a).is_none() && app.tabs.get(b).is_none();
        let _ = std::fs::remove_dir_all(&root);
        assert!(queued.is_empty(), "the open was taken");
        assert!(gone, "the discarded tabs are gone");
        assert!(app.tabs.get(c).is_some(), "the clean tab stays");
        assert!(!app.any_unsaved(), "no discarded work left");
        assert_eq!(app.session.path.as_deref(), Some(later.as_path()), "opened");
    }
}

#[cfg(test)]
mod recover_snapshot_tests {
    //! Recovering does not strand the snapshot it is replacing.

    use super::*;

    /// `recover` opens the snapshot in a tab of its own: the document in front is
    /// parked with its unsaved work and its snapshot, and the recovered one adopts
    /// the key it was filed under.
    /// flip: `recover` calling `drop_recovery` before `tab_for_adopting` parks the
    /// document → fails at "kept with its tab".
    #[test]
    fn recovering_parks_the_document_in_front_with_its_snapshot() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);

        let root = std::env::temp_dir().join(format!(
            "mastik-recover-test-{}",
            crate::library::ids::mint()
        ));
        std::fs::create_dir_all(&root).expect("a scratch root");
        app.library.root = root.clone();

        let doc = mastik_core::Document::new(mastik_core::IdSource::new(3).mint());
        let outgoing = crate::library::ids::mint();
        let offered = crate::library::ids::mint();
        let outgoing_path =
            crate::library::recovery::write(&root, &outgoing, &doc).expect("snapshot B");
        let offered_path =
            crate::library::recovery::write(&root, &offered, &doc).expect("the pending snapshot");
        let starter = app.tabs.active.expect("the starter's tab");
        app.session.mark_unsaved();
        app.recovery.key = Some(outgoing.clone());

        app.recover(&crate::library::recovery::Pending {
            key: offered.clone(),
            path: offered_path.clone(),
            name: "Untitled".into(),
            target: None,
            written: Some(0),
        });

        assert_ne!(app.tabs.active, Some(starter), "a tab of its own");
        assert!(
            outgoing_path.exists(),
            "the parked document's snapshot is kept with its tab: it is all an \
             unfiled document has"
        );
        assert!(
            app.dirty_tabs().contains(&starter),
            "its work is still there"
        );
        assert!(
            offered_path.exists(),
            "and the one recovered from is untouched"
        );
        assert_eq!(
            app.recovery.key.as_deref(),
            Some(offered.as_str()),
            "the recovered snapshot's key is adopted rather than re-minted"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    /// A second Recover press opens a second tab and spends nothing of the first:
    /// both recovered documents stay, dirty, each with its snapshot.
    #[test]
    fn a_second_recover_keeps_the_first() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let root = std::env::temp_dir().join(format!(
            "mastik-recover-queue-{}",
            crate::library::ids::mint()
        ));
        std::fs::create_dir_all(&root).expect("a scratch root");
        app.library.root = root.clone();

        let doc = mastik_core::Document::new(mastik_core::IdSource::new(3).mint());
        let first = crate::library::ids::mint();
        let second = crate::library::ids::mint();
        let first_path = crate::library::recovery::write(&root, &first, &doc).expect("snapshot 1");
        let second_path =
            crate::library::recovery::write(&root, &second, &doc).expect("snapshot 2");

        for (key, path) in [(&first, &first_path), (&second, &second_path)] {
            app.recovery
                .pending
                .push(crate::library::recovery::Pending {
                    key: key.clone(),
                    path: path.clone(),
                    name: "Untitled".into(),
                    target: None,
                    written: Some(0),
                });
        }
        assert_eq!(app.recovery.pending.len(), 2, "the fixture is a queue");

        let pending = app.recovery.pending.pop().expect("one waiting");
        app.recover(&pending);
        let first_tab = app.tabs.active.expect("recovered into a tab");
        assert!(
            app.session.is_dirty() && app.session.path.is_none(),
            "fixture: unsaved by construction and unfiled, so its snapshot is all \
             it has"
        );
        let pending = app.recovery.pending.pop().expect("the second");
        app.recover(&pending);

        assert_ne!(
            app.tabs.active,
            Some(first_tab),
            "the second has its own tab"
        );
        assert!(
            app.dirty_tabs().contains(&first_tab),
            "the first keeps its work"
        );
        assert!(
            first_path.exists() && second_path.exists(),
            "and both snapshots stay"
        );

        std::fs::remove_dir_all(&root).ok();
    }
}
