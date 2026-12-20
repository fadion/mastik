//! The commit door: every edit enters the history here, named, folded into a
//! run or the step on top, settled by core and recorded for the canvas.

use super::*;

/// How long a run of same-verb edits stays open between two of them
/// ([`EditorSession::commit_run`]).
const RUN_WINDOW: Duration = Duration::from_millis(600);

/// How a commit joins the history ([`EditorSession::commit_inner`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fold {
    /// A step of its own.
    None,
    /// Into the open run, when its shape matches (`History::commit_into_run`).
    Run,
    /// Into the step on top, unconditionally (`History::fold_into_last`).
    Last,
}

impl EditorSession {
    /// Commit a transaction, reporting failure through the status line instead
    /// of discarding it. Returns whether it applied.
    pub fn commit(&mut self, tx: Transaction) -> bool {
        let applied = self.try_commit(tx);
        self.say_failure(applied)
    }

    /// `true` for a commit that applied; otherwise says why, unless the refusal
    /// already did, and `false`.
    fn say_failure(&mut self, applied: Result<(), CommitError>) -> bool {
        match applied {
            Ok(()) => true,
            Err(CommitError::ReadOnly | CommitError::Held | CommitError::InListCopy) => false,
            Err(CommitError::Op(e)) => {
                self.fail(format!("Edit failed: {e}"));
                false
            }
        }
    }

    /// Commit `tx` as one of a **run** of `verb` edits: consecutive ones fold into
    /// a single undo step (`History::commit_into_run`).
    ///
    /// **The policy lives here and the mechanism in core**: only the app knows when
    /// two edits are one decision — the same verb, nothing committed between, no
    /// pointer press between ([`Self::end_edit_run`]), and close in time. The window
    /// is feel, not correctness.
    pub fn commit_run(&mut self, tx: Transaction, verb: &'static str) -> bool {
        if tx.0.is_empty() {
            return true;
        }
        let now = Instant::now();
        let open = self
            .run
            .is_some_and(|(v, at)| v == verb && now.duration_since(at) <= RUN_WINDOW);
        if !open {
            self.history.end_run();
        }
        let applied = self.commit_inner(tx, Fold::Run);
        let applied = self.say_failure(applied);
        self.run = applied.then_some((verb, now));
        applied
    }

    /// End the current run, so the next [`Self::commit_run`] starts an undo step of
    /// its own. Called on any pointer press.
    pub fn end_edit_run(&mut self) {
        self.run = None;
        self.history.end_run();
    }

    /// Name the undo step the next commit makes, as the menus name the command,
    /// with the glyph they draw beside it. A step committed unnamed reads *Edit*.
    pub fn name_step(&mut self, label: impl Into<String>, glyph: &'static str) {
        self.naming = Some((label.into(), glyph, mastik_core::Origin::User));
    }

    /// [`Self::name_step`] for an edit an assistant makes over MCP: the step is
    /// named by the tool it called, and remembers the client.
    pub fn name_mcp_step(
        &mut self,
        client: impl Into<String>,
        tool: impl Into<String>,
        glyph: &'static str,
    ) {
        let tool = tool.into();
        self.naming = Some((
            tool.clone(),
            glyph,
            mastik_core::Origin::Mcp {
                client: client.into(),
                tool,
            },
        ));
    }

    /// [`Self::name_mcp_step`] with the step called `name`, as the app's own door
    /// for the same act calls it, rather than by the tool.
    pub fn name_mcp_step_as(
        &mut self,
        client: impl Into<String>,
        tool: impl Into<String>,
        name: &str,
        glyph: &'static str,
    ) {
        self.naming = Some((
            name.to_owned(),
            glyph,
            mastik_core::Origin::Mcp {
                client: client.into(),
                tool: tool.into(),
            },
        ));
    }

    /// Whether a step name is waiting for the next commit, so a door that forwards
    /// to another keeps the more particular name the first gave.
    pub fn has_step_name(&self) -> bool {
        self.naming.is_some()
    }

    /// Drop a step name no commit took this frame; the app calls it once a frame.
    pub fn forget_step_name(&mut self) {
        self.naming = None;
    }

    /// Whether the commits made until it is turned off again put back stated
    /// values (a reset, a push) that Motion mode's rewrite must not key at the
    /// playhead. The door turns it off once its commit is made.
    pub(crate) fn set_past_rewrite(&mut self, on: bool) {
        self.past_rewrite = on;
    }

    /// [`Self::commit`] under its own name, leaving a name already waiting for the
    /// commit after it — for an edit a door makes on the way to its own, such as the
    /// live text session a page or kit verb finishes first.
    pub fn commit_aside(&mut self, tx: Transaction, label: &str, glyph: &'static str) -> bool {
        let waiting = self.naming.take();
        self.name_step(label, glyph);
        let applied = self.commit(tx);
        self.naming = waiting;
        applied
    }

    /// The note for a step committing `tx`, named by [`Self::name_step`] and read
    /// before `tx` applies: a step that deletes its subject still names it.
    fn note_for(&mut self, tx: &Transaction) -> mastik_core::StepNote {
        let (label, glyph, origin) = self
            .naming
            .take()
            .unwrap_or_else(|| ("Edit".into(), "", mastik_core::Origin::User));
        let subjects = tx.subjects();
        let first = subjects.first().copied();
        mastik_core::StepNote {
            label,
            glyph: glyph.into(),
            origin,
            subject: first
                .and_then(|id| self.doc.get(id))
                .map(|n| n.name().to_string()),
            page: first.and_then(|id| self.doc.page_of(id)),
            subjects,
            reverts: None,
            agent: self.mcp_agent.clone(),
        }
    }

    /// Read the subject again after the commit, when it made a step of its own:
    /// a created subject exists only after it, and a renamed one reads by its new
    /// name. A subject the commit took away keeps what [`Self::note_for`] read.
    fn finish_note(&mut self, before: Option<u64>) {
        if self.history.current() == before {
            return;
        }
        let Some(note) = self.history.current_note_mut() else {
            return;
        };
        let Some(first) = note.subjects.first().copied() else {
            return;
        };
        if let Some(n) = self.doc.get(first) {
            note.subject = Some(n.name().to_string());
        }
        if let Some(page) = self.doc.page_of(first) {
            note.page = Some(page);
        }
    }

    /// Commit and report the error to the caller. Empty transactions are a
    /// no-op success — tools legitimately produce them (a click that turned out
    /// not to be a drag) and they must not create an undo step.
    pub fn try_commit(&mut self, tx: Transaction) -> Result<(), CommitError> {
        self.commit_inner(tx, Fold::None)
    }

    /// Whether a script running on a worker holds the document, saying so on
    /// the status line when it does.
    pub(super) fn held_by_script(&mut self) -> bool {
        let Some(run) = &self.script_run else {
            return false;
        };
        let why = crate::command::running::held(&run.name);
        self.fail(why);
        true
    }

    /// Commit the one step a script made on a worker, against a copy of this
    /// very document (`command::running`): `tx` is the step as that copy's
    /// commit door settled it, its passes run, so it applies as it stands, as a
    /// redo does. The copy minted the step's layers from this session's id
    /// source up to `next_seq`, which it moves past. Answers the step's serial.
    pub(crate) fn commit_settled(
        &mut self,
        tx: Transaction,
        note: mastik_core::StepNote,
        next_seq: u64,
    ) -> Result<Option<u64>, CommitError> {
        if self.compare.is_some() {
            self.fail(crate::versions::compare::READ_ONLY);
            return Err(CommitError::ReadOnly);
        }
        self.end_edit_run();
        self.last_detached = Default::default();
        let before = self.history.current();
        let failures = mastik_core::boolean::failures();
        let dirty = self.history.commit_noted(&mut self.doc, tx, note)?;
        self.ids.skip_to(next_seq);
        self.history.end_run();
        let revision = next_revision();
        self.ink
            .record((self.revision, revision), &self.doc, &self.resolved, &dirty);
        self.resolved.update(&self.doc, &dirty);
        self.settle_derived((self.revision, revision));
        if mastik_core::boolean::failures() != failures {
            self.fail("A boolean could not be computed and draws nothing — undo to bring its operands back");
        }
        self.keep_page();
        self.save.dirty = true;
        self.revision = revision;
        self.commits = self.commits.wrapping_add(1);
        self.flex_receipt = None;
        self.clear_gesture_preview();
        Ok(self.history.current().filter(|s| Some(*s) != before))
    }

    /// Commit `tx` into the undo step on top of the history, which must still be
    /// the one at `depth` with no commit since `commits` — else a plain commit.
    /// For an edit that step's undo already takes away whole: naming the page the
    /// step added (`History::fold_into_last`).
    pub fn commit_into_last(&mut self, tx: Transaction, at: (usize, u64)) -> bool {
        let fold = match at == (self.history.undo_depth(), self.commits) {
            true => Fold::Last,
            false => Fold::None,
        };
        let applied = self.commit_inner(tx, fold);
        self.say_failure(applied)
    }

    /// [`Self::try_commit`], with `fold` saying whether this edit may be folded into
    /// the step before it.
    fn commit_inner(&mut self, tx: Transaction, fold: Fold) -> Result<(), CommitError> {
        // Cleared first, so a commit that empties, changes nothing or fails
        // never hands the caller the one before it's detaches.
        self.last_detached = Default::default();
        // **In Motion mode an edit at the playhead is a key edit** where its
        // property is keyed — first, so every pass below reads the design it
        // really changes, and the step is named for the keys. An agent's edit
        // over MCP never is, `run_script`'s commits included: it names its keys
        // itself (`set_track`), and the person's playhead is not its. Nor is a
        // reset or push, which puts back stated values.
        let by_agent = matches!(self.naming, Some((_, _, mastik_core::Origin::Mcp { .. })))
            || self.mcp_agent.is_some();
        let plain = by_agent || self.past_rewrite;
        let tx = match crate::motion::Ctx::of(self).filter(|_| !plain) {
            Some(cx) => {
                let rw = crate::motion::rewrite(&self.doc, &self.resolved, &mut self.ids, tx, cx);
                if let Some(name) = crate::motion::step_name(&self.doc, &rw.keyed) {
                    let origin = self
                        .naming
                        .take()
                        .map_or(mastik_core::Origin::User, |(_, _, o)| o);
                    self.naming = Some((name, crate::theme::icon::KEYFRAME, origin));
                }
                rw.tx
            }
            None => tx,
        };
        // From the edit as the door asked it, before the passes below add what it
        // owes: the step names what the user touched, not every copy that followed.
        let note = self.note_for(&tx);
        if tx.0.is_empty() {
            return Ok(());
        }
        let watch = crate::again::Watch::of(&note, &self.doc, &self.resolved);
        if self.compare.is_some() {
            self.fail(crate::versions::compare::READ_ONLY);
            return Err(CommitError::ReadOnly);
        }
        if self.held_by_script() {
            return Err(CommitError::Held);
        }
        // **A list's copy is edited only by its regeneration**, which applies
        // past this door: an edit landing in one would be lost at the next.
        // Asked of the edit as the door asked it, before the passes below
        // carry a template's or a main's edit to its copies.
        if mastik_core::list::copy_touched(&self.doc, &tx).is_some() {
            self.naming = None;
            self.info(mastik_core::list::COPY_WORDS);
            return Err(CommitError::InListCopy);
        }
        // **While the browser's *Edit* is open, an edit of the style's users is an
        // edit of the style** — first, so every pass below reads the style's edit and
        // `style::settle` writes it back onto every user.
        let mut tx = match self.style_edit {
            Some(s) => mastik_core::style::edit_through(&self.doc, tx, s),
            None => tx,
        };
        // A deleted brush's layers are baked in this same step, before the
        // deletes run, so the document never holds a link to nothing.
        let baked = mastik_core::live_brush::baked_for_deletes(
            &self.doc,
            &self.resolved,
            &tx,
            &mut self.ids,
        );
        if !baked.is_empty() {
            tx.0.splice(0..0, baked);
        }
        // What the edit owes — insets, ratios, flex holds, the binding detaches,
        // gradients, the components — and what that cut, in core's one order.
        let mastik_core::build::Settled {
            tx,
            asked_items: asked,
            cut_vars: vars_cut,
            cut_styles: styles_cut,
        } = mastik_core::build::settle_edit(&self.doc, &self.resolved, &mut self.ids, tx);
        let cut = (styles_cut.clone(), vars_cut.clone());
        let detached = said_detached(styles_cut, vars_cut);
        let held = self.growth_held(&tx, &asked);
        // Either pass can empty a transaction outright (`keep_insets` on a pinned
        // layer written back where it is, `keep_flex_sizes` on a translation alone
        // on an in-flow item), which `changes_nothing` below does not catch.
        if tx.0.is_empty() {
            self.clear_gesture_preview();
            return Ok(());
        }
        // **A completed interaction that changed nothing is not an undo step**
        // (§15 D428): a click into a field and back out, or a handle released
        // without moving, writes back what is there and would dirty the document
        // and add a step that undoes to the same picture. Checked here rather than
        // at the doors. **The preview is still dropped**: a no-op commit ends the
        // gesture, and the clear below takes the ghost off the canvas.
        if tx.changes_nothing(&self.doc) {
            self.clear_gesture_preview();
            return Ok(());
        }
        if fold != Fold::Run {
            // A plain commit is a new decision, so it closes any run.
            self.run = None;
        }
        let before = self.history.current();
        // A list's or chart's description and a data set, read before the edit
        // moves into the history: with the layers it changed, they say which
        // lists to make again and which charts to bring onto their data.
        let list_ops = mastik_core::list::follow_ops(&tx);
        let mut dirty = match fold {
            Fold::Run => self
                .history
                .commit_into_run_noted(&mut self.doc, tx, note)?,
            Fold::Last => self.history.fold_into_last_noted(&mut self.doc, tx, note)?,
            Fold::None => self.history.commit_noted(&mut self.doc, tx, note)?,
        };
        // The lists the edit left out of date, made again inside its undo step.
        if let Err(e) = mastik_core::list::regenerate_in_history(
            &mut self.history,
            &mut self.doc,
            &mut self.ids,
            &list_ops,
            &mut dirty,
        ) {
            self.fail(format!("A list could not be filled: {e}"));
        }
        self.finish_note(before);
        // An edit folded into the saved step changes the document under the same
        // serial, so that step no longer names what is on disk.
        if self.history.current() == before && self.save.saved_step == Some(before) {
            self.save.saved_step = None;
        }
        // **The one place a caught boolean panic becomes something the user sees.**
        // `evaluate` answers `None` for a panic and for a correct empty result alike,
        // so only `boolean::failures` moving across this update tells them apart.
        // This is the transient half: a caller reporting on its own edit afterwards
        // wins the status slot; the durable half is the layers row's warning colour
        // (`Resolved::boolean_failed`).
        let failures = mastik_core::boolean::failures();
        let revision = next_revision();
        self.ink
            .record((self.revision, revision), &self.doc, &self.resolved, &dirty);
        self.resolved.update(&self.doc, &dirty);
        let (widths, _) = self.settle_derived((self.revision, revision));
        // A list whose filter reads a variable, under a frame the edit resized
        // across a breakpoint, draws the other mode's rows until made again: the
        // pick moves only in the settle, after the lists above were regenerated.
        // Those a landed font carried across one since the last edit join them.
        let mut lists = mastik_core::list::by_width(&self.doc, &widths);
        for l in std::mem::take(&mut self.width_lists) {
            let is_list = self.doc.get(l).is_some_and(|n| n.list().is_some());
            if is_list && !lists.contains(&l) {
                lists.push(l);
            }
        }
        if !lists.is_empty() {
            let mut more = DirtySet::default();
            if let Err(e) = mastik_core::list::regenerate_by_width_in_history(
                &mut self.history,
                &mut self.doc,
                &mut self.ids,
                &lists,
                &mut more,
            ) {
                self.fail(format!("A list could not be filled: {e}"));
            }
            self.ink
                .record((self.revision, revision), &self.doc, &self.resolved, &more);
            self.resolved.update(&self.doc, &more);
            self.settle_derived((self.revision, revision));
        }
        if let Some(again) = watch.and_then(|w| w.finish(&self.doc, &self.resolved)) {
            self.last_transform = Some(again);
        }
        if mastik_core::boolean::failures() != failures {
            self.fail("A boolean could not be computed and draws nothing — undo to bring its operands back");
        }
        self.keep_page();
        self.save.dirty = true;
        // **A counter, not a hash of the document**: anything caching a *rendering*
        // needs only "something was committed since". Undo and redo do not come
        // through this door and bump it themselves; every reader keyed on it
        // (`FrameIndex`, the Export preview, the recovery gate, `finish_save`)
        // depends on that.
        self.revision = revision;
        self.commits = self.commits.wrapping_add(1);
        // Recorded after the bump, so the receipt names this commit; a run's
        // merged commit has no single step to undo and leaves none.
        self.flex_receipt = (!held.is_empty() && fold == Fold::None).then(|| FlexReceipt {
            held,
            commit: self.commits,
            depth: self.history.undo_depth(),
        });
        // **A commit makes any preview stale by definition**: a leftover one is read
        // back by `display_node` as a **stale snapshot every later write is built
        // from**, and a widget that vanishes mid-drag never delivers the
        // `drag_stopped()` that clears it. A text session's preview is the exception
        // (§9.3), spelled once in [`Self::clear_gesture_preview`].
        self.clear_gesture_preview();
        // **A door that detached a style or a variable says so** — the canvas,
        // *Paste properties*, MCP — before any caller's own report, which
        // overwrites it.
        if let Some(said) = detached {
            self.info(said);
        }
        self.last_detached = cut;
        Ok(())
    }

    /// The items whose growth `tx` stops that the edit did not set itself —
    /// [`FlexReceipt::held`], read off the transaction `keep_flex_sizes` handed
    /// back, before it is applied. Only `flex-grow`, `flex-shrink`, `flex-basis`,
    /// `align-self` and a grid item's `justify-self` count: a size keyword going
    /// back to `auto` is the resize itself, shown in the Transform card's W and H.
    /// `justify-self` matters for a grid item resized across alone.
    fn growth_held(
        &self,
        tx: &Transaction,
        asked: &[NodeId],
    ) -> Vec<(
        NodeId,
        mastik_core::container::LayoutItem,
        mastik_core::container::LayoutItem,
    )> {
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetLayoutItem { id, item } if !asked.contains(id) => {
                    let was = *self.doc.get(*id)?.item();
                    (was.grow != item.grow
                        || was.shrink != item.shrink
                        || was.basis != item.basis
                        || was.align_self != item.align_self
                        || was.justify_self != item.justify_self)
                        .then_some((*id, was, *item))
                }
                _ => None,
            })
            .collect()
    }
}
