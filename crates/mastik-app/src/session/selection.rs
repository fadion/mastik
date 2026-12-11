//! What is selected: [`Selection`], the layers or guides an edit acts on, with a
//! multi-selection's frame orientation and placed origin.

use super::*;

/// What is selected: some nodes, or some guides.
///
/// A newtype so multi-select rules (dedupe, prune on delete, "the single
/// selection") live in one place, and so the exclusivity between the two kinds of
/// subject is structural: a guide and a layer are never selected together, since
/// nothing acts on both. Every mutator therefore clears the other half.
///
/// **Both halves are lists**, but [`Self::is_empty`], [`Self::len`] and
/// [`Self::single`] answer about **layers** and read a guide selection as empty
/// however many guides it holds; otherwise node code would start treating guides
/// as layers.
#[derive(Default, Clone, Debug)]
pub struct Selection {
    ids: Vec<NodeId>,
    /// The **key layer**: the one member a multi-selection is measured *against*
    /// rather than merely included in. Align moves everything to its edge, and
    /// `build::boolean` makes it the base operand.
    ///
    /// **Explicit, not "the last one clicked"**: deriving it from `ids` order would
    /// stop align aligning to the selection's union. `None` means "no key".
    key: Option<NodeId>,
    guides: Vec<GuideId>,
    /// The orientation a **multi-selection's** frame has been left in by a turn or
    /// a lean, with the ids it was measured for (§15 D326). A set has no stored
    /// frame in the document, so the box would otherwise snap upright on release.
    ///
    /// **Guarded twice, because neither guard covers both losses**: every method
    /// that changes `ids` calls [`Selection::forget_frame`] (reselecting the same
    /// layers is a new selection the ids cannot see), and the orientation carries
    /// its ids so a mutator that forgets the call cannot leave it on another set.
    frame: Option<(Vec<NodeId>, Affine)>,
    /// A **multi-selection's** placed transform origin, as a fraction of its
    /// oriented box (the handles' box), with the ids it was placed for. Held as
    /// [`Self::frame`] is and dropped with it: a set has no stored origin in the
    /// document, and a selection is not saved.
    pivot: Option<(Vec<NodeId>, Vec2)>,
    /// The frame and placed origin each turn or mirror of this set left, before
    /// and after, under the history step that made it: undo and redo do not move
    /// [`Self::frame`] or [`Self::pivot`], and a mirror re-stores the origin as the
    /// opposite fraction, so without these an undo names another corner.
    turns: Vec<(u64, [TurnState; 2])>,
}

/// A set's frame orientation and placed origin, as [`Selection::note_turn`] files them.
pub type TurnState = (Affine, Option<Vec2>);

impl Selection {
    pub fn ids(&self) -> &[NodeId] {
        &self.ids
    }
    /// Every selected guide, in the order they were picked.
    pub fn guides(&self) -> &[GuideId] {
        &self.guides
    }
    /// Whether `id` is one of the selected guides. **There is deliberately no
    /// `guide() -> Option<GuideId>`**: it would invite a caller that means this.
    pub fn has_guide(&self, id: GuideId) -> bool {
        self.guides.contains(&id)
    }
    /// Select one guide, dropping whatever was selected before — layers and
    /// other guides both.
    pub fn set_guide(&mut self, id: GuideId) {
        self.ids.clear();
        self.key = None;
        self.guides.clear();
        self.guides.push(id);
    }
    /// Drop the guide half and leave the layers alone (*View ▸ Lock guides*).
    pub fn clear_guides(&mut self) {
        self.guides.clear();
    }
    /// Shift+click semantics for guides: [`Self::toggle`]'s counterpart.
    pub fn toggle_guide(&mut self, id: GuideId) {
        self.ids.clear();
        self.key = None;
        match self.guides.iter().position(|g| *g == id) {
            Some(i) => {
                self.guides.remove(i);
            }
            None => self.guides.push(id),
        }
    }
    /// Whether any **layers** are selected.
    ///
    /// A selected guide reads as empty here, and so do [`Self::len`] and
    /// [`Self::single`]; for "nothing is selected", ask [`Self::nothing`].
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    /// Whether nothing at all is selected — no layers **and** no guides.
    pub fn nothing(&self) -> bool {
        self.ids.is_empty() && self.guides.is_empty()
    }
    /// How many **layers** are selected. See [`Self::is_empty`].
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn contains(&self, id: NodeId) -> bool {
        self.ids.contains(&id)
    }
    /// The node when exactly one is selected — the inspector's subject.
    pub fn single(&self) -> Option<NodeId> {
        match self.ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    }
    /// The key layer — see [`Self::key`] the field.
    ///
    /// **`None` below two layers, whatever is stored**; the stored value survives
    /// shrinking the selection to one and growing it back.
    pub fn key(&self) -> Option<NodeId> {
        self.key.filter(|_| self.ids.len() >= 2)
    }
    /// Designate `id` the key layer, or clear the designation if it already is one.
    /// Ignores an `id` that is not selected.
    pub fn set_key(&mut self, id: NodeId) {
        if !self.contains(id) {
            return;
        }
        self.key = (self.key != Some(id)).then_some(id);
    }
    pub fn clear(&mut self) {
        self.ids.clear();
        self.key = None;
        self.guides.clear();
        self.forget_frame();
    }
    pub fn set_one(&mut self, id: NodeId) {
        self.ids.clear();
        self.key = None;
        self.guides.clear();
        self.forget_frame();
        self.ids.push(id);
    }
    pub fn set(&mut self, ids: Vec<NodeId>) {
        self.ids = ids;
        self.key = None;
        self.guides.clear();
        self.forget_frame();
        self.dedupe();
    }
    /// Shift-click semantics: add if absent, remove if already selected.
    pub fn toggle(&mut self, id: NodeId) {
        self.guides.clear();
        self.forget_frame();
        match self.ids.iter().position(|c| *c == id) {
            Some(i) => {
                self.ids.remove(i);
                // A key outside the selection is one `set_key` refuses to create.
                self.key.take_if(|k| *k == id);
            }
            None => self.ids.push(id),
        }
    }
    pub fn add(&mut self, id: NodeId) {
        self.guides.clear();
        self.forget_frame();
        if !self.contains(id) {
            self.ids.push(id);
        }
    }
    /// [`Self::add`], but an `id` already selected moves to the end, so it is the
    /// selection's last; the key layer stays the key.
    pub fn add_last(&mut self, id: NodeId) {
        self.guides.clear();
        self.forget_frame();
        self.ids.retain(|i| *i != id);
        self.ids.push(id);
    }
    /// What this selection's frame is turned by — `IDENTITY` unless a turn or a
    /// lean has left one on *exactly* these ids. The id comparison is the
    /// invalidation.
    pub fn frame(&self) -> Affine {
        match &self.frame {
            Some((ids, f)) if *ids == self.ids => *f,
            _ => Affine::IDENTITY,
        }
    }

    /// Leave `f` as this selection's frame orientation; callers compose
    /// (`set_frame(turn * selection.frame())`) so a lean after a turn keeps both.
    pub fn set_frame(&mut self, f: Affine) {
        self.frame = Some((self.ids.clone(), f));
    }

    /// This multi-selection's placed origin as a fraction of its oriented box, or
    /// `None` for its centre, for one layer, or once the ids have changed.
    pub fn pivot(&self) -> Option<Vec2> {
        match &self.pivot {
            Some((ids, f)) if *ids == self.ids && self.ids.len() >= 2 => Some(*f),
            _ => None,
        }
    }

    /// Place this multi-selection's origin at `f`, a fraction of its oriented box;
    /// `None` puts it back on the centre.
    pub fn set_pivot(&mut self, f: Option<Vec2>) {
        self.pivot = f.map(|f| (self.ids.clone(), f));
    }

    /// Give up any stored frame orientation and placed origin. A new mutator of
    /// `ids` owes a call.
    fn forget_frame(&mut self) {
        self.frame = None;
        self.pivot = None;
        self.turns.clear();
    }

    /// Record that history step `serial` took this set's frame and placed origin
    /// from `before` to what they are now.
    pub fn note_turn(&mut self, serial: u64, before: (Affine, Option<Vec2>)) {
        let after = (self.frame(), self.pivot());
        self.turns.retain(|(s, _)| *s != serial);
        self.turns.push((serial, [before, after]));
    }

    /// Put back the frame and origin step `serial` found (`undone`) or left: what
    /// an undo or a redo of a turn or a mirror owes the set. Any other step leaves
    /// them alone.
    pub fn rewind_turn(&mut self, serial: u64, undone: bool) {
        let Some((_, sides)) = self.turns.iter().find(|(s, _)| *s == serial) else {
            return;
        };
        let (frame, pivot) = sides[usize::from(!undone)];
        self.frame = Some((self.ids.clone(), frame));
        self.pivot = pivot.map(|f| (self.ids.clone(), f));
    }

    /// Drop ids that are no longer on `page` (after a delete, an undo or a move
    /// to another page) — the vault's among them, never selectable (§15 D1012).
    pub fn retain_existing(&mut self, doc: &Document, page: NodeId) {
        let before = self.ids.len();
        // A layer moved to another page leaves the selection too: a selection
        // never spans pages. The page's own root is never a layer.
        let gone = |id: NodeId| id == page || doc.page_of(id) != Some(page);
        self.ids.retain(|id| !gone(*id));
        self.key.take_if(|id| gone(*id));
        self.guides.retain(|id| {
            doc.guide(*id)
                .is_some_and(|g| doc.page_of(g.owner) == Some(page))
        });
        // Only when it dropped something: this runs after every commit, including
        // the one that just set the orientation.
        if self.ids.len() != before {
            self.forget_frame();
        }
    }
    fn dedupe(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.ids.retain(|id| seen.insert(*id));
    }
}
