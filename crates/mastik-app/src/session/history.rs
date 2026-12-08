//! Moving through the history: undo, redo, a revert or a jump, an agent's
//! take-back and rewind, and following a step to the page it happened on.

use super::*;

/// A step just undone or redone: its subjects, and the pages they were on before it
/// (`EditorSession::follow_step`'s two arguments).
type Followed = (Vec<NodeId>, Vec<NodeId>);

/// Where a document stood ([`EditorSession::mark`]): its revision, the history
/// step it was at, whether it had unsaved edits, and which step was on disk.
pub struct Mark {
    revision: u64,
    step: Option<u64>,
    depth: usize,
    dirty: bool,
    saved_step: Option<Option<u64>>,
}

impl EditorSession {
    /// After an undo or redo of `subjects` (read off the step before it ran,
    /// with `before` the pages they were on then): when none of them is on the
    /// current page, go to the page the first of them is on now — else was on —
    /// and select the ones there, so a step is never undone out of sight.
    /// Answers the page's name when it switched.
    fn follow_step(&mut self, subjects: &[NodeId], before: &[NodeId]) -> Option<String> {
        // Where the subjects are now — a move undone is back on the page it left —
        // else, when the step took them all away, where they were.
        let now: Vec<NodeId> = subjects
            .iter()
            .filter_map(|s| self.doc.page_of(*s))
            .collect();
        let pages: Vec<NodeId> = match now.is_empty() {
            false => now,
            true => before
                .iter()
                .copied()
                .filter(|p| self.doc.is_page(*p))
                .collect(),
        };
        let page = *pages.first()?;
        if pages.contains(&self.page) {
            return None;
        }
        self.switch_page(page);
        let layers: Vec<NodeId> = subjects
            .iter()
            .copied()
            .filter(|s| *s != page && self.doc.page_of(*s) == Some(page))
            .collect();
        if !layers.is_empty() {
            self.selection.set(layers);
        }
        // For the toast, so as drawn.
        self.doc
            .get(page)
            .map(|_| crate::private::page(&self.doc, page).into_owned())
    }

    /// Take the last transaction back. **Answers whether the document actually
    /// moved** — `false` for the end of the history and for a failure.
    ///
    /// The `bool` is for the caller: state that *indexes into* the document
    /// (`MastikApp::points`, `DocTransient::pen`) lives on `MastikApp` and is dropped in
    /// [`crate::app::MastikApp::undo`] when the ground shifts. **Not "an undo
    /// happened"**: `Ctrl+Z` at the bottom of the stack must not deselect anything.
    pub fn undo(&mut self) -> bool {
        if self.compare.is_some() {
            self.fail(crate::versions::compare::READ_ONLY);
            return false;
        }
        if self.held_by_script() {
            return false;
        }
        match self.step_quietly(true) {
            Ok(Some((subjects, before))) => {
                match self.follow_step(&subjects, &before) {
                    // Quoted, as every user-named thing in a toast is: `input::keys`
                    // leaves quoted text as typed.
                    Some(page) => self.info(format!("Undo · on “{page}”")),
                    None => self.info("Undo"),
                }
                true
            }
            Ok(None) => {
                self.info("Nothing to undo");
                false
            }
            Err(e) => {
                self.fail(format!("Undo failed: {e}"));
                false
            }
        }
    }

    /// Put back what [`Self::undo`] took, and answer the same question it does.
    pub fn redo(&mut self) -> bool {
        if self.compare.is_some() {
            self.fail(crate::versions::compare::READ_ONLY);
            return false;
        }
        if self.held_by_script() {
            return false;
        }
        match self.step_quietly(false) {
            Ok(Some((subjects, before))) => {
                match self.follow_step(&subjects, &before) {
                    Some(page) => self.info(format!("Redo · on “{page}”")),
                    None => self.info("Redo"),
                }
                true
            }
            Ok(None) => {
                self.info("Nothing to redo");
                false
            }
            Err(e) => {
                self.fail(format!("Redo failed: {e}"));
                false
            }
        }
    }

    /// Take back the done step `serial` alone, under later steps that changed
    /// other things, as a new step named *Undo* and the step's name, with its
    /// glyph (`History::revert`). The new step is whoever takes it back: the
    /// agent of the MCP call being answered, else the person. It counts as a
    /// commit. Nothing is said; the error is why nothing moved.
    pub fn revert(&mut self, serial: u64) -> Result<(), String> {
        if self.compare.is_some() {
            return Err(crate::versions::compare::READ_ONLY.to_owned());
        }
        if let Some(run) = &self.script_run {
            return Err(crate::command::running::held(&run.name));
        }
        let Some(step) = self.history.done().find(|s| s.serial == serial) else {
            return Err("That step is no longer in the history".into());
        };
        let mut note = step.note.clone();
        note.label = format!("Undo {}", step.note.label);
        note.agent = self.mcp_agent.clone();
        if note.agent.is_none() {
            note.origin = mastik_core::Origin::User;
        }
        self.end_edit_run();
        let dirty = self
            .history
            .revert(&mut self.doc, serial, note)
            .map_err(|e| format!("Not undone: {e}"))?;
        let revision = next_revision();
        self.ink
            .record((self.revision, revision), &self.doc, &self.resolved, &dirty);
        self.resolved.update(&self.doc, &dirty);
        self.settle_derived((self.revision, revision));
        self.keep_page();
        self.save.dirty = true;
        self.revision = revision;
        self.commits = self.commits.wrapping_add(1);
        Ok(())
    }

    /// Undo the step on top with nothing said and no page followed, and leave no
    /// redo behind: for an agent's batch taking back the steps it made before
    /// one failed. Answers whether a step was taken back.
    pub fn take_back(&mut self) -> bool {
        let taken = matches!(self.step_quietly(true), Ok(Some(_)));
        if taken {
            self.history.clear_redo();
        }
        taken
    }

    /// [`Self::take_back`] each step above undo depth `depth`, stopping early
    /// when one cannot be: an agent's refused call taking back what it made.
    pub fn take_back_to(&mut self, depth: usize) {
        while self.history.undo_depth() > depth && self.take_back() {}
    }

    /// Where the document stands now, for [`Self::rewind`].
    pub fn mark(&self) -> Mark {
        Mark {
            revision: self.revision,
            step: self.history.current(),
            depth: self.history.undo_depth(),
            dirty: self.save.dirty,
            saved_step: self.save.saved_step,
        }
    }

    /// Put the revision and the unsaved mark back to `mark`'s when the history
    /// stands on the same step again: a refused agent call took back every step
    /// it made, so the document is the one `mark` saw, and a reader keyed on the
    /// revision must not see it move. The ink of the steps taken back is dropped,
    /// since no canvas drew them. A save since the mark wrote a step taken back,
    /// so the document then stays unsaved. Answers whether it rewound.
    pub fn rewind(&mut self, mark: &Mark) -> bool {
        let here = (self.history.current(), self.history.undo_depth());
        if self.revision == mark.revision || here != (mark.step, mark.depth) {
            return false;
        }
        self.ink.forget_since(mark.revision);
        self.revision = mark.revision;
        self.save.dirty =
            mark.dirty || self.save.saved_step != mark.saved_step || self.save.saving.is_some();
        true
    }

    /// One undo (`back`) or redo with nothing said and no page followed. Answers
    /// the step's subjects and the pages they were on before it, for
    /// [`Self::follow_step`]; `Ok(None)` at the end of the history.
    fn step_quietly(&mut self, back: bool) -> Result<Option<Followed>, OpError> {
        // An undo or redo is never part of a run; `History` says so too.
        self.run = None;
        let next = match back {
            true => self.history.next_undo(),
            false => self.history.next_redo(),
        };
        let subjects = next.map(Transaction::subjects).unwrap_or_default();
        let before: Vec<NodeId> = subjects
            .iter()
            .filter_map(|s| self.doc.page_of(*s))
            .collect();
        let moved = match back {
            true => self.history.undo(&mut self.doc)?,
            false => self.history.redo(&mut self.doc)?,
        };
        let Some(dirty) = moved else {
            return Ok(None);
        };
        let revision = next_revision();
        self.ink
            .record((self.revision, revision), &self.doc, &self.resolved, &dirty);
        self.resolved.update(&self.doc, &dirty);
        self.settle_derived((self.revision, revision));
        self.keep_page();
        self.save.dirty = true;
        // `finish_save` above all must see it, or it marks the session clean over a
        // save queued before the undo. `commits` stays put, so a redo brings the
        // step's receipt back.
        self.revision = revision;
        Ok(Some((subjects, before)))
    }

    /// Undo or redo as many steps as it takes to stand just after the `depth`th
    /// done step (0: the document as opened), in one go — a click on a History
    /// row. Follows only the last step to its page, as `Ctrl+Z` would. A step that
    /// fails stops the jump on the last one that applied, and the status says so.
    /// Answers whether the document moved.
    pub fn jump_to(&mut self, depth: usize) -> bool {
        if self.compare.is_some() {
            self.fail(crate::versions::compare::READ_ONLY);
            return false;
        }
        if self.held_by_script() {
            return false;
        }
        let here = self.history.undo_depth();
        let depth = depth.min(here + self.history.redo_depth());
        let back = depth < here;
        let want = here.abs_diff(depth);
        let (mut moved, mut last, mut error) = (0, None, None);
        while moved < want {
            match self.step_quietly(back) {
                Ok(Some(step)) => {
                    last = Some(step);
                    moved += 1;
                }
                Ok(None) => break,
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        let followed = last.and_then(|(subjects, before)| self.follow_step(&subjects, &before));
        let verb = if back { "Undid" } else { "Redid" };
        let steps = |n: usize| match n {
            1 => "1 step".to_string(),
            n => format!("{n} steps"),
        };
        if let Some(e) = error {
            self.fail(format!(
                "{verb} {moved} of {} — the next one failed: {e}",
                steps(want)
            ));
        } else if moved > 0 {
            let mut said = format!("{verb} {}", steps(moved));
            if let Some(page) = followed {
                said.push_str(&format!(" · on “{page}”"));
            }
            if back {
                said.push_str(" · Ctrl+Y to redo");
            }
            self.info(said);
        }
        moved > 0
    }

    /// Which step's state is on disk — see the field.
    pub fn saved_step(&self) -> Option<Option<u64>> {
        self.save.saved_step
    }

    /// `History::join_agent_run`, keeping the saved mark true: the joined step
    /// takes its oldest step's serial, so a save at the top of the run moves to
    /// it, and a save inside the run no longer names any step's state.
    pub fn join_agent_run(&mut self, after: u64, agent: &str) -> (usize, usize) {
        let top = self.history.current();
        let (joined, separate) = self.history.join_agent_run(after, agent);
        let now = self.history.current();
        if joined > 1
            && let (Some(Some(saved)), Some(now), Some(top)) = (self.save.saved_step, now, top)
            && (now..=top).contains(&saved)
        {
            self.save.saved_step = (saved == top).then_some(Some(now));
        }
        (joined, separate)
    }

    /// Whether the document was read from a file — see the field.
    pub fn opened_from_file(&self) -> bool {
        self.opened
    }

    /// Take up a history kept from an earlier session, just after
    /// [`Self::adopt_document`] read the file it was saved with: the step on top is
    /// the state on disk.
    pub fn resume_history(&mut self, saved: mastik_core::SavedHistory) {
        self.history = History::restore_after(saved, &self.history);
        self.save.saved_step = Some(self.history.current());
        self.command_log.seen_up_to(self.history.current());
        self.resumed = true;
    }

    /// Whether the history was resumed — see the field.
    pub fn resumed_history(&self) -> bool {
        self.resumed
    }
}
