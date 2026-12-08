//! [`InkLog`]: what the last few document changes did to the drawing, so the
//! canvas redraws only that.

use super::*;

/// What the last few document changes did to the drawing, so the canvas can redraw
/// only that after a commit, an undo or a redo (`CanvasRenderer::render`).
#[derive(Default)]
pub struct InkLog(std::collections::VecDeque<Inked>);

/// One change in an [`InkLog`].
struct Inked {
    /// The revisions on either side of it.
    from: u64,
    to: u64,
    /// Every top-level layer — a child of a page or of the vault — holding a node
    /// the change dirtied, as the document stands after it.
    tops: Vec<NodeId>,
    /// The world ink, before the change, of those layers and of every node it
    /// dirtied or deleted, on whichever page; `None` when some of that has no box.
    was: Option<Vec<Rect>>,
}

/// What the changes between two revisions did ([`InkLog::between`]).
pub struct EditInk {
    /// The top-level layers they touched, on any page.
    pub tops: Vec<NodeId>,
    /// The world ink those layers and the deleted nodes had before.
    pub was: Vec<Rect>,
}

impl InkLog {
    /// How many changes are kept; a canvas further behind draws whole.
    pub(crate) const KEPT: usize = 8;
    /// How many separate boxes a change's old ink may come to before it counts as
    /// unbounded: past that it is no patch, and sorting them out costs.
    const BOXES: usize = 64;

    /// Record a change from revision `from` to `to` that dirtied `dirty`: `doc` is
    /// the document after it, `old` the derived state from before.
    pub(super) fn record(
        &mut self,
        (from, to): (u64, u64),
        doc: &Document,
        old: &Resolved,
        dirty: &DirtySet,
    ) {
        let mut seen = std::collections::HashSet::new();
        let mut tops: Vec<NodeId> = Vec::new();
        let mut deleted: Vec<NodeId> = Vec::new();
        // Every dirty node still here: its top is the one it has *now*, so a node
        // wrapped into a new group would leave its old ink out of `tops`' boxes.
        let mut kept: Vec<NodeId> = Vec::new();
        for &id in &dirty.0 {
            if !doc.contains(id) {
                deleted.push(id);
                continue;
            }
            // A root (a page, the vault) is no layer and has no ink.
            if doc.get(id).and_then(|n| n.parent()).is_some() {
                kept.push(id);
            }
            let at = doc
                .ancestors(id)
                .take_while(|parent| !doc.get(*parent).is_some_and(|p| p.parent().is_none()))
                .last()
                .unwrap_or(id);
            // A root itself (a page, the vault) is no layer.
            if doc.get(at).and_then(|n| n.parent()).is_some() && seen.insert(at) {
                tops.push(at);
            }
        }
        let mut was: Option<Vec<Rect>> = Some(Vec::new());
        for &id in tops.iter().chain(&deleted).chain(&kept) {
            // A node the old state never placed — new, or in the vault — drew nothing.
            if old.world_transform(id).is_none() {
                continue;
            }
            match old.ink_bounds(id) {
                Some(r) => was.get_or_insert_with(Vec::new).push(r),
                None => {
                    was = None;
                    break;
                }
            }
        }
        // A deleted subtree names every node in it; its root's box holds the rest.
        let was = was.and_then(|mut boxes| {
            boxes.sort_by(|a, b| b.area().total_cmp(&a.area()));
            let mut kept: Vec<Rect> = Vec::new();
            for r in boxes {
                if kept.iter().any(|k| k.union(r) == *k) {
                    continue;
                }
                if kept.len() == Self::BOXES {
                    return None;
                }
                kept.push(r);
            }
            Some(kept)
        });
        // Derived state settled after an edit (a chart's regeneration) records
        // under the edit's revisions, and joins its record: `between` reads one
        // record per step.
        if let Some(last) = self.0.back_mut().filter(|l| (l.from, l.to) == (from, to)) {
            for top in tops {
                if !last.tops.contains(&top) {
                    last.tops.push(top);
                }
            }
            last.was = match (last.was.take(), was) {
                (Some(mut a), Some(b)) if a.len() + b.len() <= Self::BOXES => {
                    a.extend(b);
                    Some(a)
                }
                _ => None,
            };
            return;
        }
        if self.0.len() == Self::KEPT {
            self.0.pop_front();
        }
        self.0.push_back(Inked {
            from,
            to,
            tops,
            was,
        });
    }

    /// Drop the changes recorded from revision `rev` on, which
    /// [`EditorSession::rewind`] took back before any canvas drew them.
    pub(super) fn forget_since(&mut self, rev: u64) {
        while self.0.back().is_some_and(|s| s.from >= rev) {
            self.0.pop_back();
        }
    }

    /// What the changes from revision `from` to `to` did, when every one of them is
    /// recorded here with its old ink measured; `None` otherwise.
    pub fn between(&self, from: u64, to: u64) -> Option<EditInk> {
        let mut out = EditInk {
            tops: Vec::new(),
            was: Vec::new(),
        };
        let mut at = from;
        for step in self.0.iter().skip_while(|s| s.from != from) {
            if at == to {
                break;
            }
            if step.from != at {
                return None;
            }
            out.tops.extend(&step.tops);
            out.was.extend(step.was.as_ref()?);
            at = step.to;
        }
        (at == to).then_some(out)
    }
}
