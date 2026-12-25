//! Live update: the editor's commits applied to the played copy as they land.

use crate::player::{Fallback, Notice, Player};
use mastik_core::{NodeId, OpError, Resolved, Transaction, variant};

impl Player {
    /// Apply a transaction the editor committed to its document.
    ///
    /// Ids are minted by their callers and operations are deterministic, so the
    /// copy takes the same transaction and stays the document plus what play did
    /// to it, play state untouched, and what the edit wrote over *Set mode*'s
    /// modes or the screen's play size put back. When the copy refuses it, because play
    /// changed something the edit also touches, the copy is cloned again from
    /// the document and play state carried across by id: the screen, history,
    /// overlays, play values, scroll offsets and each instance's state. Either
    /// way, each row play opened is opened again (`reopen_rows`). What the
    /// edit removed falls back, with one notice each.
    ///
    /// `Err` only when the transaction does not apply to the document the player
    /// started from either: the shell passed a commit of another document, or
    /// missed one. The player is unchanged then.
    pub fn apply_edit(&mut self, tx: &Transaction) -> Result<(), OpError> {
        self.follow(tx, false)
    }

    /// [`Self::apply_edit`] for an undo, a redo or a revert, which the editor
    /// applied with `Document::apply_restoring`: it puts back values the
    /// document held, which plain `apply` may refuse.
    pub fn apply_restoring(&mut self, tx: &Transaction) -> Result<(), OpError> {
        self.follow(tx, true)
    }

    /// Follow one of the editor's transactions as [`Self::apply_edit`] says,
    /// applied as a history step when `restoring`.
    fn follow(&mut self, tx: &Transaction, restoring: bool) -> Result<(), OpError> {
        let played = self.played_tables();
        let began = self.start_frame();
        let apply = |doc: &mut mastik_core::Document| match restoring {
            true => doc.apply_restoring(tx),
            false => doc.apply(tx),
        };
        let based = apply(&mut self.base)?;
        self.end_take();
        // The editor's commit carries what its instances owe as the document
        // links them; an instance play switched follows another main, so an
        // edit reaching it, or either main, is taken by switching it again.
        let switched = self.switched_reached(&based.dirty);
        match (!switched).then(|| apply(&mut self.doc)) {
            Some(Ok(out)) => {
                self.res.update(&self.doc, &out.dirty);
                let settled = self.res.settle(&mut self.doc);
                self.outbox.dirty.extend(out.dirty.0);
                self.outbox.dirty.extend(settled.0);
                self.put_play_back();
            }
            _ => self.reclone(),
        }
        self.carry_tables(played);
        self.prepare();
        self.reopen_rows();
        self.fall_back(began);
        Ok(())
    }

    /// Play `doc` in place of the document the player started from, keeping
    /// the run's place as a refused live edit does: the copy is cloned again
    /// and play state carried across by id, what `doc` lacks falling back.
    /// For a shell that is sent the document whole rather than each commit (a
    /// phone mirroring the app, whose trimmed copy cannot take the editor's
    /// transactions).
    pub fn rebase(&mut self, doc: &mastik_core::Document) {
        let played = self.played_tables();
        let began = self.start_frame();
        self.base = doc.clone();
        self.end_take();
        self.reclone();
        self.carry_tables(played);
        self.prepare();
        self.reopen_rows();
        self.fall_back(began);
    }

    /// The frame play starts at in the document, `None` when the start no
    /// longer resolves.
    fn start_frame(&self) -> Option<NodeId> {
        crate::player::resolve_start(&self.base, self.start)
            .ok()
            .map(|(_, frame, _, _)| frame)
    }

    /// Whether `dirty`, what an edit changed in the base, reaches an instance
    /// play switched to another main than the base links it to: inside the
    /// instance, its main in the base, or the main play switched it to.
    fn switched_reached(&self, dirty: &mastik_core::DirtySet) -> bool {
        self.states.iter().any(|(&instance, &main)| {
            let Some(was) = self.base.get(instance).and_then(|n| n.link()) else {
                return false;
            };
            was != main
                && mastik_core::build::subtree_nodes(&self.base, &[instance, was, main])
                    .iter()
                    .any(|id| dirty.0.contains(id))
        })
    }

    /// A take under way ends unkept, with a notice: replayed on the document
    /// as it is at export, its inputs would not reach what the run reached
    /// across the edit.
    fn end_take(&mut self) {
        if self.recording.take().is_some() {
            self.outbox.notices.push(Notice::TakeEnded);
        }
    }

    /// The copy's first screen, in page order; an icon's frame is none.
    fn first_frame(&self) -> Option<NodeId> {
        self.doc.page_ids().find_map(|p| {
            self.doc
                .get(p)?
                .children()
                .iter()
                .copied()
                .find(|c| mastik_core::query::is_page_frame(&self.doc, *c))
        })
    }

    /// After an edit the copy took, what the edit wrote over play's own choices
    /// put back: the modes *Set mode* gave each node, in their collections
    /// alone, and the screen's play size. Edits are absolute, so a `SetModes`
    /// or a resize of the screen lands on the copy whole.
    fn put_play_back(&mut self) {
        let owed = self.modes_owed();
        self.put_modes(owed);
        self.fit_screen(self.screen);
    }

    /// The copy cloned again from the document, with each instance play
    /// switched put back in its state and the play values set.
    fn reclone(&mut self) {
        self.doc = self.base.clone();
        self.res = Resolved::settled(&mut self.doc);
        self.outbox.dirty.extend(self.doc.node_ids());
        // Instances first, then values: the values' inputs may switch them again.
        let mut states: Vec<_> = self.states.iter().map(|(i, m)| (*i, *m)).collect();
        states.sort();
        self.states.clear();
        for (instance, main) in states {
            let there = self.doc.get(instance).is_some() && self.doc.get(main).is_some();
            if there && self.doc.get(instance).and_then(|n| n.link()) != Some(main) {
                if let Some(tx) = variant::switch(&self.doc, instance, main, &mut self.ids) {
                    // A state that no longer switches stays as the document has it.
                    let _ = self.commit(tx);
                }
                self.states.insert(instance, main);
            }
        }
        self.modes.retain(|id, _| self.doc.get(*id).is_some());
        let owed = self.modes_owed();
        self.put_modes(owed);
        self.fit_screen(self.screen);
        // A settle the re-clone cuts short ends where it was going, and drops.
        for a in std::mem::take(&mut self.anims.moves) {
            self.moved.insert(a.layer, a.to);
            self.drops.push((a.layer, a.at));
        }
        self.anims = Default::default();
        // A timeline waiting for a move the re-clone cut starts now.
        let now = self.now;
        for clock in self.timelines.clocks.values_mut() {
            use crate::timeline::Clock;
            if let Clock::Running { start } | Clock::Waiting { from: start, .. } = clock
                && *start > now
            {
                *start = now;
            }
        }
    }

    /// What an edit took away, fallen back from: the start to the frame it began
    /// at (`began`, before the edit) or the first frame, the screen to the start,
    /// an overlay closed, a variable's play value dropped.
    fn fall_back(&mut self, began: Option<NodeId>) {
        let vars = self.doc.variables();
        let before = self.values.len();
        self.values.retain(|v, _| vars.get(*v).is_some());
        if self.values.len() != before {
            self.outbox
                .notices
                .push(Notice::Fallback(Fallback::Variable));
        }
        self.apply_values();
        let open = self.overlays.len();
        let gone: Vec<_> = self
            .overlays
            .iter()
            .filter(|o| !self.is_frame(o.frame))
            .map(|o| o.frame)
            .collect();
        self.overlays.retain(|o| !gone.contains(&o.frame));
        for frame in gone {
            self.on_close(frame);
        }
        if self.overlays.len() != open {
            self.outbox
                .notices
                .push(Notice::Fallback(Fallback::Overlay));
        }
        self.history.retain(|v| self.doc.get(v.frame).is_some());
        self.scroll.retain(|f, _| self.doc.get(*f).is_some());
        self.scroll_seen.retain(|f, _| self.doc.get(*f).is_some());
        let follows = |doc: &mastik_core::Document, l: &NodeId| {
            doc.get(*l).is_some_and(|n| n.play().follow.is_some())
        };
        self.moved.retain(|l, _| follows(&self.doc, l));
        self.anims.moves.retain(|a| follows(&self.doc, &a.layer));
        self.drops.retain(|(l, _)| follows(&self.doc, l));
        self.states.retain(|i, _| self.doc.get(*i).is_some());
        self.auto.retain(|i, _| self.doc.get(*i).is_some());
        self.hand.retain_live(&self.doc);
        if self.hand.focus.is_some_and(|f| self.doc.get(f).is_none()) {
            self.set_focus(None);
        }
        // A start the edit took away moves, so Restart and Record start from
        // where the run now begins: a deleted flow to the frame it began at.
        if self.start_frame().is_none()
            && let Some(to) = began
                .filter(|f| self.is_frame(*f))
                .or_else(|| self.first_frame())
        {
            self.start = crate::Start::Frame(to);
        }
        if !self.is_frame(self.screen) {
            let start = self.start_frame().filter(|f| self.is_frame(*f));
            if let Some(to) = start.or_else(|| self.first_frame()) {
                // Overlays were opened over the screen that is gone; close
                // them as a navigation would, before their timers go.
                while let Some(o) = self.overlays.pop() {
                    self.on_close(o.frame);
                }
                self.timers.clear();
                self.anims = Default::default();
                self.history.clear();
                self.screen = to;
                if let Some(page) = self.doc.page_of(to) {
                    self.page = page;
                }
                self.fit_screen(to);
                self.on_open(to);
            }
            self.outbox.notices.push(Notice::Fallback(Fallback::Screen));
        }
        self.timers.retain(|t| self.doc.get(t.holder).is_some());
        self.rehover();
    }
}
