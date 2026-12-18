//! Layout under a preview: the flex and pinned-child passes re-run over what the
//! transaction leaves, written back as ordinary overrides.

use super::*;

impl RenderOverrides {
    /// Re-lay, under this preview, every flex container a node it touches belongs
    /// to — the whole chain up to the layout root (a flex item's size moves its
    /// siblings), and every layout root on the way up, which a plain group hides
    /// from the outer pass.
    ///
    /// `absorb` patches fields and cannot re-run layout, so this runs
    /// `mastik_core::container::lay_out` over a [`PreviewView`] and writes what it
    /// places as ordinary transform, kind and frame overrides. Runs before
    /// [`Self::relayout`] so a pinned child is placed against its container's new box.
    ///
    /// A layer the transaction drags with `SetTransform` is skipped: that is where
    /// the drag wants it. A *resized* item (even with a `SetTransform` from a left
    /// or top handle) and a *turned* one (linear part changed, applied about the box
    /// centre) are re-laid, but never a `posed` one, whose transform already is
    /// its pose over its laid-out place. Items of a layout this preview removes
    /// are put back by their transforms, since no pass roots at a container with
    /// no layout.
    ///
    /// It hands back each dragged item's placement rather than composing its
    /// landing: `relayout` may yet move the container.
    pub(super) fn flex_relayout(
        &mut self,
        doc: &Document,
        res: &Resolved,
        tx: &Transaction,
        posed: &FxHashSet<NodeId>,
    ) -> Vec<(NodeId, mastik_core::container::Placed)> {
        // The commit keeps a resized item's stored translation
        // (`build::keep_flex_sizes`), so the layout places it, handle `SetTransform` or not.
        let resized: FxHashSet<NodeId> =
            tx.0.iter()
                .filter_map(|op| match op {
                    Operation::SetGeometry { id, geometry } if geometry.resizes() => Some(*id),
                    _ => None,
                })
                .collect();
        // A turn is not a drag: a `SetTransform` that changes the linear part is
        // re-laid like a resize, and `item_placed` turns the item about its box
        // centre in its slot, as the commit draws. A move keeps the linear part.
        let linear = |a: Affine| {
            let [a, b, c, d, _, _] = a.as_coeffs();
            [a, b, c, d]
        };
        let turned = |id: &NodeId, to: &Affine| {
            doc.get(*id).is_some_and(|n| {
                linear(n.transform())
                    .iter()
                    .zip(linear(*to))
                    .any(|(x, y)| (x - y).abs() > 1e-9)
            })
        };
        let dragged: FxHashSet<NodeId> = tx
            .0
            .iter()
            .filter_map(|op| match op {
                Operation::SetTransform { id, transform }
                    if posed.contains(id) || (!resized.contains(id) && !turned(id, transform)) =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        let results = {
            let view = PreviewView { doc, ov: self, res };
            // Every layout root from a touched node up to its chain root, not the chain
            // root alone: the chain climbs through a plain group, where the outer
            // container's pass stops, so a layout nested inside would go un-laid.
            let mut roots: Vec<NodeId> = Vec::new();
            for id in self.nodes.keys() {
                let top = mastik_core::container::chain_root(&view, *id);
                let mut at = Some(*id);
                while let Some(n) = at {
                    if mastik_core::container::is_layout_root(&view, n) && !roots.contains(&n) {
                        roots.push(n);
                    }
                    if n == top {
                        break;
                    }
                    at = mastik_core::container::LayoutView::parent(&view, n);
                }
            }
            let mut results = Vec::new();
            for root in roots {
                for l in mastik_core::container::lay_out(&view, root) {
                    let placed = if l.id == root {
                        let (kind, frame) = mastik_core::container::root_sized(&view, root, l.size);
                        mastik_core::container::Placed {
                            local: None,
                            kind,
                            frame,
                        }
                    } else {
                        mastik_core::container::item_placed(&view, l.id, l.slot, l.size).unwrap_or(
                            mastik_core::container::Placed {
                                local: None,
                                kind: None,
                                frame: None,
                            },
                        )
                    };
                    results.push((l.id, l.id == root, placed));
                }
            }
            results
        };
        // A layout taken away puts its items back: a container whose layout this
        // preview removes roots no pass, so the committed flex placement would show
        // through while the commit draws them by their transforms.
        let laid: FxHashSet<NodeId> = results.iter().map(|(id, _, _)| *id).collect();
        let released: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, o)| matches!(o.display, Some(None)))
            .filter_map(|(id, _)| doc.get(*id))
            .flat_map(|n| n.children().to_vec())
            .filter(|c| !laid.contains(c) && !dragged.contains(c))
            .collect();
        for id in released {
            let Some(node) = doc.get(id) else { continue };
            // Its specified kind, a bound size and bound corners resolved.
            let Some(own) = specified_kind(doc, id) else {
                continue;
            };
            let moved = res.used_local(doc, id) != Some(node.transform());
            let resized = res.used_kind(doc, id) != Some(&own);
            if moved || resized || res.used_frame(id).is_some() {
                self.entry(id).transform = Some(node.transform());
                if resized {
                    self.set_kind(doc, res, id, own);
                }
                self.entry(id).frame = None;
                self.mark_moved(doc, id);
            }
        }
        let mut landings = Vec::new();
        for (id, root, placed) in results {
            if dragged.contains(&id) {
                // Where it will land, for the insertion indicator; handed back rather
                // than composed, as its container may yet be moved.
                if !root {
                    landings.push((id, placed));
                }
                continue;
            }
            self.apply_laid(doc, res, id, root, placed);
        }
        landings
    }

    /// One result of a layout pass written into this preview: an item's slot and
    /// size, a root's size — [`Self::flex_relayout`]'s, and [`Self::relayout`]'s
    /// for a pinned root it re-lays.
    fn apply_laid(
        &mut self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
        root: bool,
        placed: mastik_core::container::Placed,
    ) {
        let Some(node) = doc.get(id) else { return };
        // A root keeps where its parent puts it; an item goes where its container
        // laid it, stated outright so a committed placement does not show through.
        // "Stored" is what the pass read — this preview's transform where it has one
        // (`PreviewView::local`), not the document's — since `item_placed` answers
        // `local: None` when the slot is exactly that.
        if !root {
            let specified = self
                .get(id)
                .and_then(|o| o.transform)
                .unwrap_or_else(|| node.transform());
            self.entry(id).transform = Some(placed.local.unwrap_or(specified));
        }
        // At its specified size — a bound width or height resolved, never the 0 its
        // literal holds: an item the pass does not resize answers no kind.
        let Some(base) = self.current_kind(doc, id) else {
            return;
        };
        let kind = placed.kind.unwrap_or(base);
        let now = self
            .get(id)
            .and_then(|o| o.kind.clone())
            .or_else(|| res.used_kind(doc, id).cloned());
        if now.as_ref() != Some(&kind) {
            self.set_kind(doc, res, id, kind);
        }
        self.entry(id).frame = placed.frame;
        self.mark_moved(doc, id);
    }

    /// A dragged flex item's landing — its world transform and own box where its
    /// container lays it — for [`Self::landings`]. `None` for a kind with no box.
    pub(super) fn landing_of(
        &self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
        placed: &mastik_core::container::Placed,
    ) -> Option<(NodeId, Affine, kurbo::Rect)> {
        let node = doc.get(id)?;
        // `local: None` means the slot *is* the transform the pass read — the drag's
        // own, not the document's.
        let local = placed.local.unwrap_or_else(|| {
            self.get(id)
                .and_then(|o| o.transform)
                .unwrap_or_else(|| node.transform())
        });
        let bx = match placed.frame {
            Some(size) => kurbo::Rect::from_origin_size(kurbo::Point::ZERO, size),
            None => {
                let kind = placed.kind.clone().or_else(|| self.current_kind(doc, id))?;
                mastik_core::geometry::local_bounds(&kind, None)
                    .or_else(|| mastik_core::query::local_box(doc, res, id))?
            }
        };
        // The container where this preview draws it: a reorder that resizes a hugging
        // container moves it under an outer centring layout.
        let parent_world = self.world_transform(doc, res, node.parent()?)?;
        Some((id, parent_world * local, bx))
    }

    /// Re-place, under this preview, every pinned child whose placement it changes
    /// — the children of a frame it resizes, and any layer whose insets it sets.
    ///
    /// `absorb` cannot re-run layout, so this runs `mastik_core::container::place`
    /// against the preview's frame size and insets and writes ordinary transform
    /// and kind overrides, parents first (a stretched frame hands its children the
    /// stretched size).
    ///
    /// A layer the transaction places itself (`SetTransform` or `SetGeometry`) is
    /// skipped, or the drag would be drawn away from the pointer. Flex has its own
    /// pass, [`Self::flex_relayout`], run first. A pinned **layout root** is laid
    /// out again at the size its insets give it, and its items placed from that. A
    /// child with no insets is left where the commit drew it, unless this preview
    /// unpinned it.
    pub(super) fn relayout(&mut self, doc: &Document, res: &Resolved, tx: &Transaction) {
        // Placed by the transaction: a transform, or a patch that changes the box. A
        // corner radius or side count reshapes a kind still at its *stored* size, so
        // a pinned layer given one is re-placed below.
        let placed: FxHashSet<NodeId> =
            tx.0.iter()
                .filter_map(|op| match op {
                    Operation::SetTransform { id, .. } => Some(*id),
                    Operation::SetGeometry { id, geometry } if geometry.resizes() => Some(*id),
                    _ => None,
                })
                .collect();
        let mut queue: std::collections::VecDeque<NodeId> = std::collections::VecDeque::new();
        for (id, over) in &self.nodes {
            // Its insets changed, or its kind did without its box (the case above).
            if over.insets.is_some() || over.kind.is_some() {
                queue.push_back(*id);
            }
            // A frame re-sized, or a group with a layout given a new box by the
            // flex pass that ran first: its pinned children are re-placed.
            if (matches!(over.kind, Some(NodeKind::Artboard { .. })) || over.frame.is_some())
                && let Some(n) = doc.get(*id)
            {
                queue.extend(n.children().iter().copied());
            }
        }
        let mut seen: FxHashSet<NodeId> = FxHashSet::default();
        // Shallowest first, each child queued deeper than its parent: a layer is
        // placed after every queued container above it, so never against a box
        // that container is about to change.
        let mut ready = std::collections::BinaryHeap::new();
        loop {
            ready.extend(
                queue
                    .drain(..)
                    .map(|id| std::cmp::Reverse((doc.ancestors(id).count(), id))),
            );
            let Some(std::cmp::Reverse((_, id))) = ready.pop() else {
                break;
            };
            if placed.contains(&id) || !seen.insert(id) {
                continue;
            }
            let Some(node) = doc.get(id) else { continue };
            let Some(parent) = node.parent() else {
                continue;
            };
            // Inside a group this preview stretched, a layer keeps its share of
            // the group's box, as `Resolved` places it.
            if let Some(s) = self.get(parent).and_then(|o| o.stretch) {
                self.place_stretched(doc, res, id, &s, &mut queue);
                continue;
            }
            let frame = match self.get(parent).and_then(|o| o.kind.as_ref()) {
                Some(k) => k.clone(),
                None => match res.used_kind(doc, parent) {
                    Some(k) => k.clone(),
                    None => continue,
                },
            };
            // A frame's box is its size; a group with a layout's is the box the
            // flex relayout just gave it, or the committed one.
            let size = match frame {
                NodeKind::Artboard { size, .. } => size,
                NodeKind::Group => match self
                    .get(parent)
                    .and_then(|o| o.frame)
                    .or_else(|| res.used_frame(parent))
                {
                    Some(s) => s,
                    None => continue,
                },
                _ => continue,
            };
            let insets = self
                .get(id)
                .and_then(|o| o.insets)
                .unwrap_or(*node.insets());
            // Placed from this preview's transform where it has one, as the
            // commit places from the transform it writes: a copy's followed turn,
            // or its move on an axis no inset pins.
            let stored = self
                .get(id)
                .and_then(|o| o.transform)
                .unwrap_or_else(|| node.transform());
            // A pinned plain group or boolean is placed by its contents' box and
            // stretches them (`container::place_group`).
            if mastik_core::container::placed_by_contents(node.kind(), node.display()) {
                let view = PreviewView { doc, ov: self, res };
                if let Some(c) = mastik_core::container::atomic_box(&view, id, node.kind())
                    && let Some((local, s)) =
                        mastik_core::container::place_group(&insets, size, stored, c)
                {
                    let e = self.entry(id);
                    e.transform = Some(local);
                    e.stretch = Some(s);
                    self.mark_moved(doc, id);
                    queue.extend(node.children().iter().copied());
                }
                continue;
            }
            // The kind this preview has given it, else the document's; either way at
            // its specified size, which `place` stretches from.
            let Some(mut base) = self.current_kind(doc, id) else {
                continue;
            };
            // A layer with no insets is not this pass's business unless this preview
            // unpinned it: untouched, it is drawn where the commit drew it, not
            // re-placed at its stored transform and kind (`place` answers `None`).
            if !insets.is_authored() && self.get(id).is_none_or(|o| o.insets.is_none()) {
                continue;
            }
            // A pinned layout root is laid out again, `Resolved`'s order (a root is
            // laid before it is placed). Its own size is the base `place` stretches
            // from, as `resolve::root_used`'s is.
            let laid: Vec<(NodeId, bool, mastik_core::container::Placed)> = {
                let view = PreviewView { doc, ov: self, res };
                if insets.is_authored() && mastik_core::container::is_layout_root(&view, id) {
                    mastik_core::container::lay_out(&view, id)
                        .into_iter()
                        .map(|l| {
                            let placed = if l.id == id {
                                let (kind, frame) =
                                    mastik_core::container::root_sized(&view, id, l.size);
                                mastik_core::container::Placed {
                                    local: None,
                                    kind,
                                    frame,
                                }
                            } else {
                                mastik_core::container::item_placed(&view, l.id, l.slot, l.size)
                                    .unwrap_or(mastik_core::container::Placed {
                                        local: None,
                                        kind: None,
                                        frame: None,
                                    })
                            };
                            (l.id, l.id == id, placed)
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            };
            if let Some((_, _, own)) = laid.iter().find(|(l, root, _)| *root && *l == id)
                && let Some(kind) = &own.kind
            {
                base = kind.clone();
            }
            for (l, root, placed) in laid {
                if !root {
                    self.apply_laid(doc, res, l, false, placed);
                }
            }
            let ratio = self
                .get(id)
                .and_then(|o| o.item)
                .unwrap_or(*node.item())
                .aspect_ratio;
            let (local, kind) =
                match mastik_core::container::place(&insets, size, stored, &base, ratio) {
                    Some((local, kind)) => (local, kind.unwrap_or_else(|| base.clone())),
                    // Unpinned by this preview: where the transform it writes puts it.
                    None => (stored, base.clone()),
                };
            // Against what would be drawn now, so an absorbed kind at the stored size
            // is always replaced by the placed one.
            let now = self
                .get(id)
                .and_then(|o| o.kind.clone())
                .or_else(|| res.used_kind(doc, id).cloned());
            let resized = now.as_ref() != Some(&kind);
            self.entry(id).transform = Some(local);
            if resized {
                self.set_kind(doc, res, id, kind.clone());
            }
            self.mark_moved(doc, id);
            // A frame this re-sized re-places its own pinned children.
            if resized && matches!(kind, NodeKind::Artboard { .. }) {
                queue.extend(node.children().iter().copied());
            }
        }
    }

    /// Place `id` inside a group this preview stretched by `s`, at its share of
    /// the group's box (`container::place_in_stretch`); a plain group inside
    /// hands its own stretch on to its children, queued.
    fn place_stretched(
        &mut self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
        s: &mastik_core::container::Stretch,
        queue: &mut std::collections::VecDeque<NodeId>,
    ) {
        let Some(node) = doc.get(id) else { return };
        let Some(base) = self.current_kind(doc, id) else {
            return;
        };
        if self.place_stretched_root(doc, res, id, s, &base, queue) {
            return;
        }
        let contents = mastik_core::container::placed_by_contents(node.kind(), node.display())
            .then(|| {
                let view = PreviewView { doc, ov: self, res };
                mastik_core::container::atomic_box(&view, id, node.kind())
            })
            .flatten();
        // This preview's transform where it has one, as `relayout` places from.
        let stored = self
            .get(id)
            .and_then(|o| o.transform)
            .unwrap_or_else(|| node.transform());
        let Some((local, kind, inner)) =
            mastik_core::container::place_in_stretch(s, stored, &base, contents)
        else {
            return;
        };
        self.entry(id).transform = Some(local);
        let kind = kind.unwrap_or(base);
        let now = self
            .get(id)
            .and_then(|o| o.kind.clone())
            .or_else(|| res.used_kind(doc, id).cloned());
        let resized = now.as_ref() != Some(&kind);
        // A frame this re-sized re-places its own pinned children, as `relayout`'s
        // main path does.
        if resized && matches!(kind, NodeKind::Artboard { .. }) {
            queue.extend(node.children().iter().copied());
        }
        if resized {
            self.set_kind(doc, res, id, kind);
        }
        self.mark_moved(doc, id);
        if let Some(inner) = inner {
            self.entry(id).stretch = Some(inner);
            queue.extend(node.children().iter().copied());
        }
    }

    /// [`Self::place_stretched`] for a layout root, as `Resolved` places one: at
    /// its share as its own pass sized it (`container::root_in_stretch`), its
    /// items laid again at that share (`container::relaid_at_share`), and its
    /// pinned children queued against the new box. `false` for any other layer.
    fn place_stretched_root(
        &mut self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
        s: &mastik_core::container::Stretch,
        base: &NodeKind,
        queue: &mut std::collections::VecDeque<NodeId>,
    ) -> bool {
        let Some(node) = doc.get(id) else {
            return false;
        };
        let laid = {
            let view = PreviewView { doc, ov: self, res };
            if !mastik_core::container::is_layout_root(&view, id) {
                return false;
            }
            let first = mastik_core::container::lay_out(&view, id);
            let Some(own) = first.iter().find(|l| l.id == id).map(|l| l.size) else {
                return false;
            };
            let Some(placed) =
                mastik_core::container::root_in_stretch(&view, id, s, node.transform(), own)
            else {
                return false;
            };
            let relaid = mastik_core::container::relaid_at_share(&view, id, own, &placed);
            // At its own size, its items are the first pass's.
            let items = match relaid.is_empty() {
                true => first.into_iter().filter(|l| l.id != id).collect(),
                false => relaid,
            };
            let items: Vec<(NodeId, mastik_core::container::Placed)> = items
                .into_iter()
                .map(|l| {
                    let p = mastik_core::container::item_placed(&view, l.id, l.slot, l.size)
                        .unwrap_or(mastik_core::container::Placed {
                            local: None,
                            kind: None,
                            frame: None,
                        });
                    (l.id, p)
                })
                .collect();
            (placed, items)
        };
        let (placed, items) = laid;
        if let Some(local) = placed.local {
            self.entry(id).transform = Some(local);
        }
        let kind = placed.kind.unwrap_or_else(|| base.clone());
        let now = self
            .get(id)
            .and_then(|o| o.kind.clone())
            .or_else(|| res.used_kind(doc, id).cloned());
        if now.as_ref() != Some(&kind) {
            self.set_kind(doc, res, id, kind);
        }
        self.entry(id).frame = placed.frame;
        self.mark_moved(doc, id);
        for (item, p) in items {
            self.apply_laid(doc, res, item, false, p);
        }
        queue.extend(node.children().iter().copied());
        true
    }
}

/// A preview as the flex engine sees it (`mastik_core::container::LayoutView`):
/// the **specified** value the transaction leaves (kind, layout, item, insets,
/// visibility) over the document's tree, bindings resolved. `Resolved`'s
/// `UsedView` is the committed twin; one engine runs over both.
///
/// Ghosts are not in the tree it describes: a copy Alt-dragged into a flex
/// container is laid out on release, and until then its siblings make no room.
///
/// Its one used answer is the box a pinned root is stretched against
/// ([`LayoutView::parent_box`](mastik_core::container::LayoutView::parent_box)):
/// the parent's size as this preview draws it, else as `res` says it is drawn.
pub(super) struct PreviewView<'a> {
    pub(super) doc: &'a Document,
    pub(super) ov: &'a RenderOverrides,
    pub(super) res: &'a Resolved,
}

impl mastik_core::container::LayoutView for PreviewView<'_> {
    fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.doc.get(id).and_then(|n| n.parent())
    }
    fn children(&self, id: NodeId) -> Vec<NodeId> {
        if let Some(order) = self.ov.children_of(id) {
            return order.to_vec();
        }
        self.doc
            .get(id)
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
    }
    fn kind(&self, id: NodeId) -> Option<NodeKind> {
        self.ov.current_kind(self.doc, id)
    }
    /// An override's layout is stored **resolved** — its bound gaps and padding
    /// already the numbers they draw (`SetDisplay`'s and `SetSpacingVars`' absorb) —
    /// so it is answered as it is; the document's is resolved here.
    fn display(&self, id: NodeId) -> Option<std::borrow::Cow<'_, mastik_core::container::Display>> {
        match self.ov.get(id).and_then(|o| o.display.as_ref()) {
            Some(d) => d.as_ref().map(std::borrow::Cow::Borrowed),
            None => self.doc.resolved_display(id),
        }
    }
    /// Bound limits resolved, as `Document::resolved_item` answers them.
    fn item(&self, id: NodeId) -> mastik_core::container::LayoutItem {
        let item = match self.ov.get(id).and_then(|o| o.item) {
            Some(item) => item,
            None => match self.doc.get(id) {
                Some(n) => *n.item(),
                None => return Default::default(),
            },
        };
        self.doc.limits_drawn_in(self.doc.variables(), id, item)
    }
    fn insets(&self, id: NodeId) -> mastik_core::Insets {
        self.ov
            .get(id)
            .and_then(|o| o.insets)
            .or_else(|| self.doc.get(id).map(|n| *n.insets()))
            .unwrap_or_default()
    }
    fn visible(&self, id: NodeId) -> bool {
        self.ov.operand_visible(self.doc, id)
    }
    fn mask(&self, id: NodeId) -> bool {
        self.doc.get(id).is_some_and(|n| n.mask())
    }
    fn local(&self, id: NodeId) -> Affine {
        self.ov
            .get(id)
            .and_then(|o| o.transform)
            .or_else(|| self.doc.get(id).map(|n| n.transform()))
            .unwrap_or_default()
    }
    fn contained(&self, id: NodeId) -> bool {
        self.doc.get(id).is_some_and(|n| !n.queries().is_empty())
    }
    fn parent_box(&self, id: NodeId) -> Option<kurbo::Size> {
        let parent = self.doc.get(id)?.parent()?;
        let over = self.ov.get(parent);
        match over.and_then(|o| o.kind.as_ref()) {
            Some(NodeKind::Artboard { size, .. }) => Some(*size),
            _ => match self.res.used_kind(self.doc, parent)? {
                NodeKind::Artboard { size, .. } => Some(*size),
                NodeKind::Group => over.and_then(|o| o.frame).or(self.res.used_frame(parent)),
                _ => None,
            },
        }
    }
    /// The root's size as this preview draws it, else as `res` does, under a
    /// parent this preview or `res` stretches.
    fn share_size(&self, id: NodeId) -> Option<kurbo::Size> {
        let parent = self.doc.get(id)?.parent()?;
        self.ov
            .get(parent)
            .and_then(|o| o.stretch)
            .or_else(|| self.res.used_stretch(parent))?;
        let over = self.ov.get(id);
        match over
            .and_then(|o| o.kind.as_ref())
            .or_else(|| self.res.used_kind(self.doc, id))?
        {
            NodeKind::Artboard { size, .. } => Some(*size),
            _ => over.and_then(|o| o.frame).or(self.res.used_frame(id)),
        }
    }
    /// The committed pass's measurement where this preview leaves the node's kind
    /// alone, so a per-frame re-lay does not re-shape every text item. A node this
    /// preview gives a kind of its own is measured from the layout the preview
    /// shaped for exactly that kind, else afresh.
    fn measured(&self, id: NodeId, kind: &NodeKind) -> Option<kurbo::Rect> {
        if self.ov.get(id).and_then(|o| o.kind.as_ref()).is_none()
            && let Some(b) = self.res.remembered_text_box(id, kind)
        {
            return b;
        }
        match self.shaped_for(id, kind) {
            Some(laid) => mastik_core::geometry::local_bounds(kind, Some(laid)),
            None => {
                let laid = self.ov.shape_once(kind);
                mastik_core::geometry::local_bounds(kind, laid.as_ref())
            }
        }
    }
    fn content_widths(&self, id: NodeId, kind: &NodeKind) -> Option<(f64, f64)> {
        if self.ov.get(id).and_then(|o| o.kind.as_ref()).is_none()
            && let Some(w) = self.res.remembered_text_widths(id)
        {
            return w;
        }
        mastik_core::node::TextRef::of(kind).map(mastik_core::text::content_widths)
    }
    fn first_baseline(&self, id: NodeId, kind: &NodeKind) -> Option<f64> {
        if self.ov.get(id).and_then(|o| o.kind.as_ref()).is_none()
            && let Some(b) = self.res.remembered_text_baseline(id, kind)
        {
            return b;
        }
        if let Some(layout) = self.shaped_for(id, kind) {
            return layout.baselines.first().map(|b| b - layout.origin.y);
        }
        let layout = self.ov.shape_once(kind)?;
        layout.baselines.first().map(|b| b - layout.origin.y)
    }
}

impl PreviewView<'_> {
    /// The layout this preview shaped for `id`, when it was shaped for `kind`
    /// whole, sizing included: a wrapped measure must not read an unwrapped one.
    fn shaped_for(&self, id: NodeId, kind: &NodeKind) -> Option<&TextLayout> {
        let o = self.ov.get(id)?;
        (o.kind.as_ref() == Some(kind))
            .then_some(o.text.as_ref())
            .flatten()
    }
}
