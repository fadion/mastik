//! The session's save state: whether the document matches its file, a queued
//! write's progress, and the document's title.

use super::*;

impl EditorSession {
    /// Whether there are edits not yet written to disk.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Record that this document is known **not** to match its file, without an
    /// edit having been made.
    ///
    /// **Deliberately one-way**: it cannot clear the flag, since
    /// [`Self::mark_saved`] (or [`Self::mark_clean`] for work thrown away) is the
    /// only road back to clean. `saved_at` goes too, or
    /// the save dot would go green over a document that differs from its file (see
    /// [`Self::saved_ago`]).
    ///
    /// Callers: a document restored from a crash snapshot (`library::recovery`) is
    /// unsaved by construction, and the autosave tests reach "a dirty document"
    /// without a fixture edit.
    pub fn mark_unsaved(&mut self) {
        self.dirty = true;
        self.saved_at = None;
        self.saved_step = None;
    }

    /// Record that the current document state is what is on disk.
    pub fn mark_saved(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.dirty = false;
        self.saved_at = Some(Instant::now());
        self.saved_step = Some(self.history.current());
        // `save_file` settles before it writes, so there is nothing to clear in
        // practice; clearing anyway stops the tooltip sticking on *Saving…* if that
        // order changes.
        self.saving = None;
    }

    /// Count the document clean without saying where it is: its work was thrown
    /// away (*Discard*), and a never-filed one keeps no path, which the tab list
    /// would otherwise remember.
    pub fn mark_clean(&mut self) {
        match self.path.clone() {
            Some(path) => self.mark_saved(path),
            None => {
                self.dirty = false;
                self.saved_step = Some(self.history.current());
            }
        }
    }

    /// A write of `at` has been queued: the save dot's tooltip says *Saving…* until
    /// it lands (`library::writer`).
    pub fn begin_save(&mut self, at: u64) {
        self.saving = Some(at);
    }

    /// Whether a queued write is still in flight — the save dot tooltip's third state.
    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// A queued write is over and did not land.
    ///
    /// **Only `saving` clears, and it must.** The session stays dirty, so the next
    /// interval tries again; without the clear the tooltip sticks on *Saving…* and
    /// `MastikApp::autosave_tick`'s `is_saving` gate never opens again, silently
    /// turning autosave off.
    pub fn save_failed(&mut self) {
        self.saving = None;
    }

    /// A queued write of revision `at` has reached `path`.
    ///
    /// **Three guards, each answering a different way of being stale.**
    /// `saving == Some(at)` says this result is about the write being waited on. The
    /// revision says the session has not moved on since the clone was taken, or
    /// calling it clean would put *Saved · just now* over work that is on disk
    /// nowhere. The path says this is still the same document (`open_path` and
    /// `recover` settle before they adopt, so a mismatch should be unreachable).
    ///
    /// Either way `saving` clears; a superseded write leaves the session dirty for
    /// the next interval. Returns whether the session went clean, which
    /// `export_on_save` keys on.
    pub fn finish_save(&mut self, path: &std::path::Path, at: u64) -> bool {
        // **Cleared only for the write it is about**: a `take()` here would let an
        // older result end the *Saving…* of a newer write still in flight.
        if self.saving != Some(at) {
            return false;
        }
        self.saving = None;
        if self.revision == at && self.path.as_deref() == Some(path) {
            self.dirty = false;
            self.saved_at = Some(Instant::now());
            // The revision has not moved since the write was queued, so the step on
            // top now is the one it wrote.
            self.saved_step = Some(self.history.current());
            return true;
        }
        false
    }

    /// How long ago the document last matched its file, or `None` when it never
    /// has (never saved) or no longer does (unsaved edits). The top bar's save dot
    /// renders exactly this distinction: `None` is red.
    pub fn saved_ago(&self) -> Option<std::time::Duration> {
        if self.dirty {
            return None;
        }
        self.saved_at.map(|t| t.elapsed())
    }

    /// What to call the open document — the name the user typed, not the file.
    ///
    /// **The stem is a slug, so it cannot be the answer on its own** (`landing-v4`
    /// for "Landing v4"). `library::scan::display_name` is the rule shared with the
    /// library so the two cannot disagree.
    pub fn document_title(&self) -> String {
        let stem = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match crate::library::scan::display_name(self.doc.meta(), &stem) {
            // Never saved and never named: the starter document.
            name if name.trim().is_empty() => "Untitled".to_string(),
            name => name,
        }
    }
}
