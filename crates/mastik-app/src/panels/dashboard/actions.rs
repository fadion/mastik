//! What the library does to disk: a frame's deferred [`Act`], and the trash, the
//! new document, the rename, a dropped file and the project writes it runs.

use super::*;

impl MastikApp {
    /// Apply what the frame decided. See [`Act`] for why this is deferred.
    pub(super) fn dashboard_act(&mut self, act: Act) {
        let root = self.library.root.clone();
        // Any other act gives up a file still loading, or a trash, rename or move
        // would see it adopted at its old path.
        if !matches!(act, Act::Open(_)) {
            self.opening = None;
        }
        match act {
            // The card is kept from the last scan, which a file deleted outside
            // Mastik since has not reached.
            Act::Open(path) if !path.exists() && self.tab_of_path(&path).is_none() => {
                self.dash.missing = Some(path)
            }
            Act::Open(path) => self.begin_open(&path),
            Act::NewFile => {
                let project = self.nav_project();
                self.new_library_document(project);
            }
            Act::Duplicate(path) => {
                if let Some(entry) = self.library.entry_at(&path).cloned() {
                    let project = self.library.project_of(&entry).cloned();
                    match store::duplicate(&root, &entry, project.as_ref()) {
                        Ok(copy) => {
                            self.library.refresh();
                            // Stamped as touched: *Recent* lists documents this machine
                            // has opened, so the copy would be invisible there.
                            if let Some(id) =
                                self.library.entry_at(&copy).and_then(|e| e.meta.id.clone())
                            {
                                self.library.local.mark_opened(&id);
                                self.library.local.save();
                            }
                        }
                        Err(e) => {
                            let e = crate::private::io_error(&e);
                            self.session.fail(format!("Duplicate failed: {e}"))
                        }
                    }
                }
            }
            Act::MoveTo(path, project_id) => {
                if let Some(entry) = self.library.entry_at(&path).cloned() {
                    let project = project_id.and_then(|id| self.library.projects.get(&id).cloned());
                    match store::move_to_project(&root, &entry, project.as_ref()) {
                        Ok(moved) => {
                            // The open document follows its file and its
                            // `meta.project`, or the next autosave recreates it.
                            let id = project.as_ref().map(|p| p.id.clone());
                            self.open_document_follows(&path, moved, |m| m.project = id);
                            self.library.refresh();
                        }
                        Err(e) => {
                            let e = crate::private::io_error(&e);
                            self.session.fail(format!("Move failed: {e}"))
                        }
                    }
                }
                self.dash.moving = None;
            }
            Act::Trash(path) => self.trash_or_purge(&path),
            Act::Restore(path) => {
                if let Some(entry) = store::trashed(&root).into_iter().find(|e| e.path == path) {
                    let project = self.library.project_of(&entry).cloned();
                    match store::move_to_project(&root, &entry, project.as_ref()) {
                        // Unreachable today, since `trash_or_purge` clears `session.path`;
                        // written so this arm cannot become the rename bug if that stops.
                        Ok(moved) => {
                            let id = project.as_ref().map(|p| p.id.clone());
                            self.open_document_follows(&path, moved, |m| m.project = id);
                            self.library.refresh();
                        }
                        Err(e) => {
                            let e = crate::private::io_error(&e);
                            self.session.fail(format!("Restore failed: {e}"))
                        }
                    }
                }
            }
            // The field opens on the real name.
            Act::StartRename(..) if crate::private::on() => {
                self.session.info(crate::private::DECLINE_RENAME);
            }
            Act::StartRename(path, name) => self.rename_entry = Some((path, name, false)),
            Act::CommitRename => self.commit_rename(),
            Act::CreateProject => self.create_project(),
            Act::SaveProject => self.save_project(),
            Act::SetArchived(id, archived) => self.set_archived(&id, archived),
            Act::ToggleStar(id) => {
                if !id.is_empty() {
                    self.library.local.toggle_star(&id);
                    self.library.local.save();
                }
            }
            Act::SetKit(path, sharing) => self.set_kit_at(&path, sharing),
            Act::SetIconPack(path, on) => self.set_icon_pack_at(&path, on),
            Act::Import => self.open_import_card(),
            Act::DeleteProject {
                id,
                transfer_to,
                keep_files,
            } => self.delete_project(&id, transfer_to.as_deref(), keep_files),
        }
    }

    /// Remove a project and settle its files.
    ///
    /// The files go first and the project row last, and only when every member moved:
    /// a partial failure leaves the project standing with what could not be moved,
    /// and pressing *Delete project* again retries exactly those.
    pub(crate) fn delete_project(&mut self, id: &str, transfer_to: Option<&str>, keep_files: bool) {
        // Before a single file moves: a later check would protect the bytes, not the files.
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not deleting anything");
            self.dash.deleting_project = None;
            return;
        }
        let root = self.library.root.clone();
        let members: Vec<Entry> = self
            .library
            .entries
            .iter()
            .filter(|e| e.meta.project.as_deref() == Some(id))
            .cloned()
            .collect();
        let target = transfer_to.and_then(|t| self.library.projects.get(t).cloned());
        let mut failed = 0usize;
        for entry in &members {
            // The open document follows its file, as a single move does; a transfer
            // must also re-point the session's path and project id.
            if keep_files {
                match store::move_to_project(&root, entry, target.as_ref()) {
                    Ok(moved) => {
                        let to = target.as_ref().map(|p| p.id.clone());
                        self.open_document_follows(&entry.path, moved, |m| m.project = to);
                    }
                    Err(_) => failed += 1,
                }
            } else {
                match store::trash(&root, entry) {
                    // Its file is in the trash now, so there is nowhere to save
                    // to — the same answer `trash_or_purge` gives.
                    Ok(_) => self.open_file_trashed(&entry.path),
                    Err(_) => failed += 1,
                }
            }
        }
        // Only when every member moved. `save_projects` runs either way, so an
        // unwritable `projects.json` is reported before the retry.
        if failed == 0 {
            self.library.projects.projects.retain(|p| p.id != id);
        }
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
        self.library.refresh();
        // Gated on the removal: a reset on failure would take the user off the heading
        // that holds the files to retry.
        if failed == 0 && self.dash.nav == Nav::Project(id.to_string()) {
            self.dash.go_to(Nav::All);
        }
        self.dash.deleting_project = None;
        if failed > 0 {
            self.session.fail(format!(
                "{} could not be moved — the project has been kept",
                ui::count(failed, "file")
            ));
        }
    }

    /// Files dropped on the library window open the *Import files* card with them
    /// in its field, or refill the open card. Only files with a `path` count: the
    /// card reads from disk, so a bytes-only drop (from a browser) is refused.
    pub(super) fn take_dropped_documents(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        // After the emptiness check, or the refusal fires every frame while the folder is missing.
        if !self.library_writable() {
            return;
        }
        let paths: Vec<PathBuf> = dropped
            .iter()
            .map(|f| f.path())
            .filter(|p| p.is_absolute())
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            self.session
                .fail("Drop files from a folder to import them — these came without one");
            return;
        }
        self.fill_import(ctx, paths);
    }

    /// Whether a document is starred here. Per-machine, in the cache: a star in the
    /// document's metadata would rewrite the whole `.mastik` file and trigger a sync
    /// upload.
    pub(super) fn is_starred(&self, entry: &Entry) -> bool {
        entry
            .meta
            .id
            .as_deref()
            .is_some_and(|id| self.library.local.is_starred(id))
    }

    /// The state chip `entry` wears, if any: *Open* while a tab holds it, else
    /// *New* while it was imported here and not opened since.
    pub(super) fn state_chip(&self, entry: &Entry) -> Option<StateChip> {
        if self.tab_of_path(&entry.path).is_some() {
            Some(StateChip::Open)
        } else if entry
            .meta
            .id
            .as_deref()
            .is_some_and(|id| self.library.local.is_new(id))
        {
            Some(StateChip::New)
        } else {
            None
        }
    }

    /// Trash a document, or delete it for good if it is already in the trash.
    ///
    /// The purge is decided by where the file lies, not by the page: a path
    /// outside `.trash` is only ever moved there, whatever door sent it.
    pub(crate) fn trash_or_purge(&mut self, path: &std::path::Path) {
        let root = self.library.root.clone();
        let in_trash_dir = path.parent() == Some(&root.join(crate::library::scan::TRASH_DIR));
        if self.in_trash() && in_trash_dir {
            // Read before the file goes: its id names the kept undo history.
            let id = crate::library::scan::read_meta(path).and_then(|(meta, _)| meta.id);
            match std::fs::remove_file(path) {
                Ok(()) => {
                    if let Some(id) = id {
                        crate::library::history::forget_purged(&root, &id);
                    }
                }
                Err(e) => self.session.fail(format!("Delete failed: {e}")),
            }
            // The permanent delete bypasses `store` and the trash listing is cached, so it
            // must announce itself. Unconditional, and not a full `refresh`: nothing
            // outside `.trash` moved.
            self.library.refresh_trash();
            self.dash.deleting = None;
            return;
        }
        let Some(entry) = self.library.entry_at(path).cloned() else {
            return;
        };
        match store::trash(&root, &entry) {
            Ok(_) => {
                // The next autosave would otherwise write the open document back out
                // of the trash.
                self.open_file_trashed(path);
                self.library.refresh();
            }
            Err(e) => self.session.fail(format!("Delete failed: {e}")),
        }
        self.dash.deleting = None;
    }

    /// Create a document, filed immediately, and open it.
    ///
    /// The destination is an argument so one function answers four doors: the sidebar
    /// button, the dashed card, `Ctrl+N` here and in the editor
    /// ([`crate::input::Action::NewDocument`]); see [`MastikApp::nav_project`] and
    /// [`MastikApp::open_document_project`].
    pub(crate) fn new_library_document(&mut self, project: Option<project::Project>) {
        if !self.library_writable() {
            return;
        }
        let root = self.library.root.clone();
        let mut doc = mastik_core::Document::new(self.session.ids.mint());
        match store::file_document(&root, project.as_ref(), "Untitled", &mut doc) {
            Ok(path) => {
                self.library.refresh();
                self.open_path(&path);
            }
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Could not create the file: {e}"))
            }
        }
    }

    /// Refuse, out loud, to create anything while the base folder is missing.
    ///
    /// *New file*, *New project* and an import ask, as each ends in a `create_dir_all`
    /// that would put an empty folder where the offline library belongs
    /// (`library::state::Library::may_write`). A message, not a disabled button.
    pub(crate) fn library_writable(&mut self) -> bool {
        if self.library.may_write() {
            return true;
        }
        self.session
            .fail("The library's folder is not available. Check the base folder in Settings.");
        false
    }

    /// The project in front of you, as the dashboard spells it: the nav being
    /// viewed. `None` (unfiled) for *Recent*, *All files*, *Starred*, the trash
    /// and a results page, which shows no project.
    ///
    /// `destination`, not `get`: the same gate as [`Self::new_file_into`], or the card
    /// and the act it fires disagree; an archived project answers *no project*.
    pub(crate) fn nav_project(&self) -> Option<project::Project> {
        if self.dash.search_page.is_some() {
            return None;
        }
        match &self.dash.nav {
            Nav::Project(id) => self.library.projects.destination(id).cloned(),
            _ => None,
        }
    }

    /// The same rule as [`MastikApp::nav_project`], as the editor spells it: the open
    /// document's own project. Reading [`Nav`] from the editor would file into
    /// whichever nav the dashboard was left on. Neither reads `MastikApp::view`, which
    /// starts as [`crate::app::View::Editor`] under `MastikApp::headless`. `None` for
    /// a document not in the library — the never-filed starter the app opens on.
    pub(crate) fn open_document_project(&self) -> Option<project::Project> {
        self.session
            .path
            .as_deref()
            .and_then(|p| self.library.entry_at(p))
            .and_then(|e| self.library.project_of(e))
            .cloned()
    }

    /// An open document follows a library file that has just moved — its path and
    /// the metadata the move wrote to disk, together: re-pointing the path alone
    /// would let the next save write the old `meta.name` or `meta.project` back. A
    /// tab that only names the file follows by its path. A no-op when no tab holds it.
    fn open_document_follows(
        &mut self,
        was: &Path,
        now: PathBuf,
        patch: impl FnOnce(&mut mastik_core::meta::DocumentMeta),
    ) {
        for path in self.unloaded_paths() {
            if path == was {
                *path = now.clone();
            }
        }
        // An agent using the file goes on using it under its new name.
        if let Some(host) = &mut self.mcp {
            host.document_moved(was, &now);
        }
        let Some(session) = self
            .open_sessions()
            .into_iter()
            .find(|s| s.path.as_deref() == Some(was))
        else {
            return;
        };
        session.path = Some(now);
        let mut meta = session.doc.meta().clone();
        patch(&mut meta);
        session.doc.set_meta(meta);
    }

    pub(crate) fn commit_rename(&mut self) {
        let Some((path, name, _)) = self.rename_entry.take() else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let Some(entry) = self.library.entry_at(&path).cloned() else {
            return;
        };
        match store::rename(&self.library.root, &entry, name) {
            Ok(moved) => {
                self.open_document_follows(&path, moved, |m| m.name = Some(name.to_string()));
                self.library.refresh();
            }
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Rename failed: {e}"))
            }
        }
    }

    pub(super) fn create_project(&mut self) {
        let Some(np) = self.dash.new_project.take() else {
            return;
        };
        let name = np.name.trim();
        if name.is_empty() {
            return;
        }
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not overwriting it");
            return;
        }
        // After the `take` above, so a refusal closes the card.
        if !self.library_writable() {
            return;
        }
        let folder = np.folder.then(|| {
            let root = self.library.root.clone();
            naming::unique_stem(name, &|stem| root.join(stem).exists())
        });
        self.library.projects.projects.push(project::Project {
            id: ids::mint(),
            name: name.to_string(),
            color: project::PROJECT_COLORS[np.color.min(project::PROJECT_COLORS.len() - 1)].into(),
            folder,
            created: clock::now(),
            archived: false,
            description: None,
        });
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
    }

    /// Write the *Edit project* card back: the name, the colour, the archived
    /// flag, and the folder that follows the name.
    ///
    /// The folder moves before `projects.json` is written, and the stem recorded is
    /// the one the move produced (the slug may step around a collision). A failed
    /// rename is reported and the project keeps its folder; the name change stands.
    pub(super) fn save_project(&mut self) {
        let Some(ep) = self.dash.edit_project.take() else {
            return;
        };
        let name = ep.name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not overwriting it");
            return;
        }
        let Some(before) = self.library.projects.get(&ep.id).cloned() else {
            return;
        };
        // Nothing edited, nothing written: a write rewrites `projects.json` and rescans.
        // The footer dims the button with the same `differs_from`; this also refuses
        // when Enter dismissed the card.
        if !ep.differs_from(&before) {
            return;
        }
        let root = self.library.root.clone();
        let folder = if before.name == name {
            before.folder.clone()
        } else {
            match project::rename_folder(&root, &before, &name) {
                Ok(f) => f,
                Err(e) => {
                    self.session
                        .fail(format!("The project's folder could not be renamed: {e}"));
                    before.folder.clone()
                }
            }
        };
        if let (Some(old), Some(new)) = (before.folder.as_deref(), folder.as_deref())
            && old != new
        {
            let (from, to) = (root.join(old), root.join(new));
            let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
            let mut rebase = |path: &mut PathBuf| {
                if let Ok(rest) = path.strip_prefix(&from) {
                    let now = to.join(rest);
                    moved.push((std::mem::replace(path, now.clone()), now));
                }
            };
            for session in self.open_sessions() {
                if let Some(path) = session.path.as_mut() {
                    rebase(path);
                }
            }
            for path in self.unloaded_paths() {
                rebase(path);
            }
            // An agent using a file in the folder goes on using it there.
            if let Some(host) = &mut self.mcp {
                for (was, now) in &moved {
                    host.document_moved(was, now);
                }
            }
        }
        if let Some(p) = self
            .library
            .projects
            .projects
            .iter_mut()
            .find(|p| p.id == ep.id)
        {
            p.name = name;
            p.description = ep.description();
            p.color = ep.color;
            p.archived = ep.archived;
            p.folder = folder;
        }
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
        // A folder rename leaves every entry holding a stale path.
        self.library.refresh();
        self.forget_archived_filter(&ep.id, ep.archived);
    }

    /// Archive or unarchive a project without a card in the way.
    pub(super) fn set_archived(&mut self, id: &str, archived: bool) {
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not overwriting it");
            return;
        }
        let Some(p) = self
            .library
            .projects
            .projects
            .iter_mut()
            .find(|p| p.id == id)
        else {
            return;
        };
        if p.archived == archived {
            return;
        }
        p.archived = archived;
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
        self.forget_archived_filter(id, archived);
    }

    /// Drop the header's project filter when the project it names has just been
    /// archived: the dropdown lists only active projects and
    /// [`MastikApp::filter_applies`] may hide the control, so it could not be unset.
    fn forget_archived_filter(&mut self, id: &str, archived: bool) {
        if archived && self.dash.filter.as_deref() == Some(id) {
            self.dash.filter = None;
        }
    }
}
