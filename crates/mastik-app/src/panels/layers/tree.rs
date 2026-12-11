//! The layers tree flattened into rows: the folds, the name filter, the cached walk,
//! laying out the rows in view, and following a selection made elsewhere.

use super::*;

/// Every layer on `page` whose name contains `needle`, case folded, top to bottom
/// as the layers panel lists them (children reversed, parents before their
/// children).
///
/// The one name-match rule: the panel's filter keeps these plus their ancestors,
/// and the command palette lists them. The page's root can match; callers that
/// list layers drop it. A chart's parts never match.
pub(crate) fn name_hits(doc: &mastik_core::Document, page: NodeId, needle: &str) -> Vec<NodeId> {
    let needle = needle.to_lowercase();
    let mut out = Vec::new();
    let mut stack = vec![page];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get(id) else {
            continue;
        };
        if node.name().to_lowercase().contains(&needle) {
            out.push(id);
        }
        // Pushed in child order so the last child, the panel's top row, pops first.
        // A chart's parts are not layers the panel lists.
        if node.chart().is_none() {
            stack.extend(node.children().iter().copied());
        }
    }
    out
}

static NEXT_FOLD_STAMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The layer-tree rows the user has folded, stamped afresh on every change so
/// [`FlatTree`] can tell when to rebuild. The stamps are drawn from one counter, so
/// a set swapped in from a parked tab never repeats one the cache holds.
#[derive(Clone, Debug)]
pub(crate) struct Folds {
    set: HashSet<NodeId>,
    stamp: u64,
}

impl Default for Folds {
    fn default() -> Self {
        Self {
            set: HashSet::new(),
            stamp: NEXT_FOLD_STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

impl Folds {
    fn touch(&mut self) {
        self.stamp = NEXT_FOLD_STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn contains(&self, id: &NodeId) -> bool {
        self.set.contains(id)
    }

    // Each write restamps only when the set changed: a selection change unfolds
    // every ancestor, and a stamp moved for nothing rebuilds the flattened tree.
    pub(crate) fn insert(&mut self, id: NodeId) -> bool {
        let changed = self.set.insert(id);
        if changed {
            self.touch();
        }
        changed
    }

    pub(crate) fn remove(&mut self, id: &NodeId) -> bool {
        let changed = self.set.remove(id);
        if changed {
            self.touch();
        }
        changed
    }

    pub(crate) fn extend(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        let before = self.set.len();
        self.set.extend(ids);
        if self.set.len() != before {
            self.touch();
        }
    }

    pub(crate) fn clear(&mut self) {
        if !self.set.is_empty() {
            self.touch();
        }
        self.set.clear();
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &NodeId> {
        self.set.iter()
    }
}

/// One row of the flattened tree: what the drawing needs of it before any widget
/// exists.
#[derive(Clone, Copy, Debug)]
pub(super) struct FlatRow {
    pub(super) id: NodeId,
    /// 1 for a top-level row; the page is not a row.
    pub(super) depth: usize,
    pub(super) has_children: bool,
    /// A `Group`, `Artboard` or `Boolean` (see [`TreeRow::container`]).
    container: bool,
    pub(super) expanded: bool,
}

/// What the cached rows were flattened from: the document revision (unique across
/// sessions), the page, the folds' stamp and the search.
type FlatKey = (u64, NodeId, u64, Option<String>);

/// The layers tree flattened into rows, top to bottom, rebuilt only when its key
/// changes: the walk is linear in the document, and a frame draws only the rows in
/// view.
#[derive(Default)]
pub(crate) struct FlatTree {
    key: Option<FlatKey>,
    pub(super) rows: std::rc::Rc<[FlatRow]>,
    /// Each row's index in `rows`.
    pub(super) index: HashMap<NodeId, usize>,
    /// Whether every container is folded, keyed without the search, which does
    /// not change the answer.
    all_folded: Option<((u64, NodeId, u64), bool)>,
}

impl MastikApp {
    /// The rows the tree is showing, top to bottom, flattened once per change of
    /// [`FlatKey`] and shared by the drawing and a Shift-click's range, so a range
    /// cannot take a row the user cannot see.
    pub(super) fn flat_rows(&mut self, needle: Option<String>) -> std::rc::Rc<[FlatRow]> {
        let key = (
            self.session.revision(),
            self.session.page,
            self.layers.collapsed.stamp,
            needle,
        );
        if self.layers.flat.key.as_ref() != Some(&key) {
            let shown = key.3.as_deref().map(|n| self.matching_rows(n));
            let mut rows = Vec::new();
            self.flatten(self.session.page, 0, shown.as_ref(), &mut rows);
            self.layers.flat.index = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
            self.layers.flat.rows = rows.into();
            self.layers.flat.key = Some(key);
        }
        self.layers.flat.rows.clone()
    }

    fn flatten(
        &self,
        id: NodeId,
        depth: usize,
        shown: Option<&HashSet<NodeId>>,
        out: &mut Vec<FlatRow>,
    ) {
        if let Some(rows) = shown
            && !rows.contains(&id)
        {
            return;
        }
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        // A chart is one row: its parts are derived and never listed. A list
        // lists its template and not its copies, which are made from it.
        let copies: &[NodeId] = node.list().map_or(&[], |l| l.copies.as_slice());
        let children: Vec<NodeId> = match shown {
            _ if node.chart().is_some() => Vec::new(),
            _ if !copies.is_empty() => node
                .children()
                .iter()
                .copied()
                .filter(|c| !copies.contains(c) && shown.is_none_or(|rows| rows.contains(c)))
                .collect(),
            Some(rows) => node
                .children()
                .iter()
                .copied()
                .filter(|c| rows.contains(c))
                .collect(),
            None => node.children().to_vec(),
        };
        if depth > 0 {
            let has_children = !children.is_empty();
            // A filter forces every branch open.
            let expanded =
                has_children && (shown.is_some() || !self.layers.collapsed.contains(&id));
            out.push(FlatRow {
                id,
                depth,
                has_children,
                // A boolean takes a drop like a group does: its children are its
                // operands. A chart takes none: only its regeneration writes inside.
                container: node.chart().is_none()
                    && matches!(
                        node.kind(),
                        NodeKind::Group | NodeKind::Artboard { .. } | NodeKind::Boolean { .. }
                    ),
                expanded,
            });
            if !expanded {
                return;
            }
        }
        // Reversed: `children` is z-order with the last entry nearest the viewer
        // (§5.3). Every index this file computes stays a model index; only the
        // walk is flipped, so the drop-target maths mirrors it.
        for child in children.into_iter().rev() {
            self.flatten(child, depth + 1, shown, out);
        }
    }

    /// Lay the tree out: one allocation for the whole column, a [`TreeRow`] for
    /// every row by arithmetic, and widgets and ink only for the rows in view.
    ///
    /// Each row's widget id is its layer's ([`row_id`]), not the layout's next auto
    /// id, which would shift with the first row in view and so drop a held drag.
    /// The rows something holds take theirs outside the view too: the one being
    /// renamed, painted so its field keeps focus; the keyboard-focused one, so a
    /// scroll keeps its focus; a dragged one, so the drag survives scrolling it
    /// away; and the `↑`/`↓` focus step's target.
    pub(super) fn tree_rows(&mut self, ui: &mut egui::Ui, flat: &[FlatRow]) -> Vec<TreeRow> {
        if flat.is_empty() {
            return Vec::new();
        }
        let gap = ui.spacing().item_spacing.y;
        let pitch = ROW_H + gap;
        let ppp = ui.ctx().pixels_per_point();
        let width = ui.available_width();
        let (_, column) = ui.allocate_space(egui::vec2(width, flat.len() as f32 * pitch - gap));
        let mut rows: Vec<TreeRow> = flat
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(column.left(), column.top() + i as f32 * pitch),
                    egui::vec2(width, ROW_H),
                );
                TreeRow {
                    id: f.id,
                    rect,
                    depth: f.depth,
                    lead: row_lead(rect.left(), f.depth, f.has_children),
                    elbow: elbow_y(rect, ppp),
                    selected: false,
                    hovered: false,
                    container: f.container,
                    closed: f.container && f.has_children && !f.expanded,
                }
            })
            .collect();
        let mut topmost = None::<usize>;
        for id in self.session.selection.ids() {
            if let Some(&i) = self.layers.flat.index.get(id) {
                rows[i].selected = true;
                topmost = Some(topmost.map_or(i, |t| t.min(i)));
            }
        }
        if let Some(i) = topmost {
            self.scroll_to_selected_row(ui, rows[i].rect);
        }

        let index = &self.layers.flat.index;
        let clip = ui.clip_rect();
        let first = rows.partition_point(|r| r.rect.bottom() < clip.top());
        let end = rows
            .partition_point(|r| r.rect.top() <= clip.bottom())
            .max(first);
        let mut paint: Vec<usize> = (first..end).collect();
        if let Some((n, _)) = &self.layers.renaming_layer
            && let Some(&i) = index.get(n)
            && !paint.contains(&i)
        {
            paint.push(i);
        }
        // The row the keyboard is on, too, so scrolling it away keeps its focus;
        // after a delete, scrolled to now that the rows it took are gone.
        let focused = ui.ctx().memory(|m| m.focused());
        let (on, scroll) = self.layers.focused_row.take().unzip();
        if let Some(n) = on.filter(|n| focused == Some(row_id(*n)))
            && let Some(&i) = index.get(&n)
        {
            if !paint.contains(&i) {
                paint.push(i);
            }
            if scroll == Some(true) {
                ui.scroll_to_rect(rows[i].rect, None);
            }
        }
        if let Some(drag) = &self.layers.drag {
            for id in &drag.ids {
                if let Some(&i) = index.get(id)
                    && !paint.contains(&i)
                {
                    ui.interact(rows[i].rect, row_id(*id), egui::Sense::click_and_drag());
                }
            }
        }
        let stamp = self.layers.collapsed.stamp;
        for i in paint {
            self.layers_row(ui, flat[i], &mut rows[i]);
        }
        // A focused row's `↑`/`↓`: the next row may be out of view and undrawn, so
        // it is registered here, focused and scrolled to. Registered first: AccessKit
        // panics on a focus that names no widget of this frame.
        if let Some((from, step)) = self.layers.focus_step.take()
            && let Some(i) = flat.iter().position(|r| r.id == from)
        {
            // The nearest row that way whose layer is still there, else the other way
            // after a delete: one also takes an open group's own rows.
            let doc = &self.session.doc;
            let alive = |j: usize| doc.get(flat[j].id).is_some();
            let nearest = |step: isize| {
                let mut j = i;
                loop {
                    let k = j.saturating_add_signed(step).min(flat.len() - 1);
                    if k == j {
                        return None;
                    }
                    j = k;
                    if alive(j) {
                        return Some(j);
                    }
                }
            };
            let step = isize::from(step);
            let to = nearest(step).or_else(|| (!alive(i)).then(|| nearest(-step)).flatten());
            if let Some(j) = to {
                let to = row_id(flat[j].id);
                ui.interact(rows[j].rect, to, egui::Sense::click_and_drag());
                ui.memory_mut(|m| m.request_focus(to));
                // After a delete this frame's rows still hold the deleted ones, so
                // the scroll waits for the next frame's (above).
                let deleted = !alive(i);
                if !deleted {
                    ui.scroll_to_rect(rows[j].rect, None);
                }
                self.layers.focused_row = Some((flat[j].id, deleted));
            }
        }
        // A caret clicked this frame folds rows the walk has already placed.
        if self.layers.collapsed.stamp != stamp {
            ui.ctx().request_repaint();
        }
        rows
    }

    /// Follow a selection made somewhere else — almost always the canvas: on the
    /// frame it changed, open what it is buried in and ask to scroll to it. Only a
    /// change of selection re-opens anything; a frame the user collapsed with the
    /// selection inside stays closed.
    pub(super) fn sync_tree_to_selection(&mut self) {
        let current = self.session.selection.ids().to_vec();
        if current == self.layers.synced_selection {
            return;
        }
        self.layers.synced_selection = current.clone();
        for id in &current {
            // The whole chain, no early exit: an open frame can sit inside a closed one.
            for p in self.session.doc.ancestors(*id) {
                self.layers.collapsed.remove(&p);
            }
        }
        self.layers.scroll_layers_to_selection = !current.is_empty();
    }

    // The drag-to-edge autoscroll lives in `app::layers_panel`, not here (§15 D576).

    /// Fold every container, or unfold them all when nothing is folded.
    pub(crate) fn toggle_collapse_all(&mut self) {
        let containers = self.tree_containers();
        let anything_open = containers
            .iter()
            .any(|id| !self.layers.collapsed.contains(id));
        if anything_open {
            self.layers.collapsed.extend(containers);
        } else {
            self.layers.collapsed.clear();
        }
    }

    /// Fold every container, whatever state the tree is in. Unlike
    /// [`Self::toggle_collapse_all`] it is unconditional, which
    /// `prefs::Prefs::collapse_groups_on_open` needs right after
    /// `reset_transient_state` empties `collapsed`.
    pub(crate) fn collapse_all(&mut self) {
        let containers = self.tree_containers();
        self.layers.collapsed.extend(containers);
    }

    /// Every row in the tree that has rows under it, root excluded — the things a
    /// caret can fold. Walked as `flatten` lists rows: a chart's parts and a
    /// list's copies have none, so neither is a container.
    fn tree_containers(&self) -> Vec<NodeId> {
        let root = self.session.page;
        let doc = &self.session.doc;
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(node) = doc.get(id) else { continue };
            if node.chart().is_some() {
                continue;
            }
            let copies: &[NodeId] = node.list().map_or(&[], |l| l.copies.as_slice());
            let rows: Vec<NodeId> = node
                .children()
                .iter()
                .copied()
                .filter(|c| !copies.contains(c))
                .collect();
            if id != root && !rows.is_empty() {
                out.push(id);
            }
            stack.extend(rows);
        }
        out
    }

    /// Whether every container in the tree is folded — what the collapse-all
    /// button reads to decide which way it points. Goes through
    /// [`Self::tree_containers`] so the glyph and [`Self::toggle_collapse_all`]'s
    /// action cannot disagree about what counts as a container (§15 D674); it is the
    /// exact negation of `anything_open`.
    ///
    /// Asked every frame by the header, so the answer is kept until the document,
    /// the page or the folds change.
    pub(crate) fn tree_is_all_collapsed(&mut self) -> bool {
        let key = (
            self.session.revision(),
            self.session.page,
            self.layers.collapsed.stamp,
        );
        if let Some((k, folded)) = self.layers.flat.all_folded
            && k == key
        {
            return folded;
        }
        let folded = self
            .tree_containers()
            .iter()
            .all(|id| self.layers.collapsed.contains(id));
        self.layers.flat.all_folded = Some((key, folded));
        folded
    }

    /// Rows to show for a name filter: every node whose name matches, plus the
    /// ancestors needed to reach it. Non-matching descendants are dropped.
    fn matching_rows(&self, needle: &str) -> HashSet<NodeId> {
        let doc = &self.session.doc;
        let mut keep = HashSet::new();
        for id in name_hits(doc, self.session.page, needle) {
            keep.insert(id);
            // Stop at the first ancestor already recorded: whenever one was
            // added, its own ancestors were added with it.
            for p in doc.ancestors(id) {
                if !keep.insert(p) {
                    break;
                }
            }
        }
        keep
    }

    /// Scroll to the selection once, on the frame it changed; the topmost selected
    /// row wins. Only when the row is not wholly in view, and a jump, not a glide
    /// (§15 D1026). Up and down only: the row is as wide as the widest name, so
    /// asked of its whole box the scroll would also jump sideways every time.
    fn scroll_to_selected_row(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.layers.scroll_layers_to_selection {
            return;
        }
        self.layers.scroll_layers_to_selection = false;
        let clip = ui.clip_rect();
        if rect.top() < clip.top() || rect.bottom() > clip.bottom() {
            ui.scroll_to_rect_animation(
                egui::Rect::from_x_y_ranges(clip.x_range(), rect.y_range()),
                Some(egui::Align::Center),
                egui::style::ScrollAnimation::none(),
            );
        }
    }

    /// Whether the row `id` is drawn collapsed — it has children, the user folded
    /// it, and no search is open. Scopes the row's tooltip and *Restore children*
    /// (§15 D1004 (2)) from either door, canvas menu included.
    pub(crate) fn row_folded(&self, id: NodeId) -> bool {
        let searching = self
            .layers
            .filter
            .as_ref()
            .is_some_and(|f| !f.trim().is_empty());
        !searching
            && self.layers.collapsed.contains(&id)
            && self
                .session
                .doc
                .get(id)
                .is_some_and(|n| !n.children().is_empty())
    }
}

#[cfg(test)]
mod autoscroll_ownership_tests {
    //! The tree has one drag-to-edge autoscroller, in `app::layers_panel`, not in
    //! `layers_tree` (§15 D576): two would add, since
    //! `scroll_with_delta_animation` accumulates.

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    pub(super) const VIEW: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(300.0, 120.0),
    };

    /// A headless app holding `n` rects at the root, enough to overflow the 120pt
    /// viewport.
    pub(super) fn app_with_rows(ctx: &egui::Context, n: usize) -> MastikApp {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(31);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let mut ops = Vec::new();
        let mut made = Vec::new();
        for i in 0..n {
            let id = ids.mint();
            made.push(id);
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("the rows");
        app.session.adopt_document(doc, None);
        // A live drag, the precondition for an autoscroller.
        app.layers.drag = Some(LayerDrag {
            ids: vec![made[0]],
            target: None,
            grab: (20.0, 0),
            level: 0,
            lit: None,
            spring: None,
            refused: None,
        });
        app
    }

    /// One frame of `layers_tree` inside a scroll area, with the pointer parked at
    /// `at`; returns the scroll offset after the frame.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) -> f32 {
        let mut offset = 0.0;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                events: vec![egui::Event::PointerMoved(at)],
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("autoscroll-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                offset = out.state.clamped_offset().y;
            },
        );
        offset
    }

    /// `layers_tree` scrolls nothing however hard the pointer is pushed into the
    /// edge; the fixture asserts the rows overflow, or it would be vacuous. Eight
    /// frames, since the offset lags by one.
    /// flip: restore `autoscroll_while_dragging` and its call → fails at "the tree
    /// scrolls itself on pass 1".
    #[test]
    fn the_tree_does_not_scroll_itself_when_a_drag_reaches_its_edge() {
        let ctx = crate::theme::test_context();
        let mut app = app_with_rows(&ctx, 40);

        let mut content = 0.0;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("autoscroll-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                content = out.content_size.y;
            },
        );
        assert!(
            content > VIEW.height() * 2.0,
            "the fixture: 40 rows must overflow a 120pt viewport, got {content}"
        );

        // The bottom edge: at the top the area starts at offset 0, so egui clamps
        // the delta to nothing and the fixture could not reach the state.
        let at = egui::pos2(150.0, VIEW.bottom() + 4.0);
        for pass in 0..8 {
            let offset = frame(&ctx, &mut app, at);
            assert_eq!(
                offset, 0.0,
                "the tree scrolls itself on pass {pass}: offset {offset}"
            );
        }
    }
}

#[cfg(test)]
mod virtual_tree_tests {
    //! The tree lays out only the rows in view (`MastikApp::tree_rows`).

    use super::autoscroll_ownership_tests::{VIEW, app_with_rows};
    use super::*;

    /// Only the rows in view take a widget, while the column still spans every row
    /// and a dragged row scrolled out of view keeps its own.
    /// flip: register a widget for every row in `tree_rows` → fails at "a row far
    /// below the view".
    #[test]
    fn only_the_rows_in_view_take_a_widget() {
        let ctx = crate::theme::test_context();
        let n = 400;
        let mut app = app_with_rows(&ctx, n);
        // Read first: with no button held, the frame ends the drag (`drop_hint`).
        let dragged = app.layers.drag.as_ref().expect("the fixture's drag").ids[0];
        let mut content = 0.0;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("virtual-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                content = out.content_size.y;
            },
        );
        let rows = app.layers.flat.rows.clone();
        assert_eq!(rows.len(), n, "the fixture: every layer is a row");
        assert!(
            content >= n as f32 * ROW_H,
            "the column spans every row: {content}"
        );
        let has_widget = |id: NodeId| crate::ui::widget_rect(&ctx, row_id(id)).is_some();
        assert!(has_widget(rows[0].id), "the top row, in view");
        assert!(!has_widget(rows[n / 2].id), "a row far below the view");
        assert_eq!(rows[n - 1].id, dragged, "the fixture drags the bottom row");
        assert!(has_widget(dragged), "the dragged row, out of view");
    }
}

#[cfg(test)]
mod drag_start_sync_tests {
    //! All three doors that change the selection from inside the row walk tell the
    //! panel (`layers.synced_selection`), or the recentre moves the tree under a
    //! held pointer; and the drag ends on the primary button (§15 D581).

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    const VIEW: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(300.0, 120.0),
    };

    /// A headless app holding `n` rects at the root, and their ids in model
    /// order — bottom of the stack first, which the panel draws last.
    fn app_with_rows(ctx: &egui::Context, n: usize) -> (MastikApp, Vec<NodeId>) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(37);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let mut ops = Vec::new();
        let mut made = Vec::new();
        for i in 0..n {
            let id = ids.mint();
            made.push(id);
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("the rows");
        app.session.adopt_document(doc, None);
        // `made` is in model order; the panel draws reversed, so `ids[0]` is the
        // last row.
        (app, made)
    }

    /// One frame of `layers_tree` inside a scroll area. Returns the offset the
    /// area reports after the frame and the shapes it produced.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> (f32, Vec<egui::epaint::ClippedShape>) {
        let mut offset = 0.0;
        let full = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(VIEW),
                events,
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("drag-sync-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                offset = out.state.clamped_offset().y;
            },
        );
        (offset, full.shapes)
    }

    /// A primary press or release at `p`.
    fn press(p: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// The row boxes of a fixture whose every row is selected, top to bottom
    /// (`row_rects`' technique); resets `layers.synced_selection` afterwards.
    /// Measured through a viewport tall enough for every row, since a row out of
    /// view paints no ground; the offset is 0 either way, so the boxes are `VIEW`'s.
    fn lit_rows(ctx: &egui::Context, app: &mut MastikApp, ids: &[NodeId]) -> Vec<egui::Rect> {
        app.session.selection.set(ids.to_vec());
        app.layers.synced_selection = ids.to_vec();
        let full = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    VIEW.min,
                    egui::vec2(VIEW.width(), 2000.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("drag-sync-probe")
                    .show(ui, |ui| app.layers_tree(ui));
            },
        );
        app.session.selection.clear();
        app.layers.synced_selection = Vec::new();
        let mut rects: Vec<egui::Rect> = full
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.fill == color::SELECT_ROW => Some(r.rect),
                _ => None,
            })
            .collect();
        rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
        rects
    }

    /// The root's child list, which is what a drop rearranges.
    fn children_of(app: &MastikApp) -> Vec<NodeId> {
        app.session
            .doc
            .get(app.session.doc.first_page())
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
    }

    /// Only the rows in view are painted, though every row keeps its place, and a
    /// selection made out of view is still scrolled to.
    /// flip: `tree_rows` painting every row → fails at "painted out of view";
    /// `tree_rows` without its scroll → fails at "scrolled to the last row".
    #[test]
    fn only_the_rows_in_view_are_painted() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 40);
        app.session.selection.set(ids.clone());
        app.layers.synced_selection = ids.clone();
        let (_, shapes) = frame(&ctx, &mut app, Vec::new());
        let grounds: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.fill == color::SELECT_ROW => Some(r.rect),
                _ => None,
            })
            .collect();
        assert!(!grounds.is_empty(), "the fixture: rows in view are lit");
        assert!(
            grounds.len() < 10 && grounds.iter().all(|r| r.intersects(VIEW)),
            "painted out of view: {} grounds",
            grounds.len()
        );

        // `ids[0]` is the bottom row, far below the viewport.
        app.session.selection.set_one(ids[0]);
        let mut offset = 0.0;
        for _ in 0..3 {
            (offset, _) = frame(&ctx, &mut app, Vec::new());
        }
        assert!(offset > VIEW.height(), "scrolled to the last row: {offset}");
    }

    /// Scrolled sideways past a long name, no row draws text in the gutter left of
    /// the rows' tint.
    /// flip: `layers_row` painting through `ui.painter()` unclipped → fails at the
    /// gutter assertion.
    #[test]
    fn a_row_scrolled_sideways_keeps_out_of_the_gutter() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 3);
        let long = "A layer whose name runs well past the panel's right edge".to_string();
        assert!(app.session.commit(Transaction(vec![Operation::SetName {
            id: ids[1],
            name: long,
        }])));
        app.layers.view_x = Some(egui::Rangef::new(0.0, 300.0));
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(VIEW),
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("sideways")
                        .scroll_offset(egui::vec2(40.0, 0.0))
                        .show(ui, |ui| app.layers_tree(ui));
                },
            );
            shapes = out.shapes;
        }
        let gutter = f32::from(TREE_PAD_X);
        let texts: Vec<&egui::epaint::ClippedShape> = shapes
            .iter()
            .filter(|c| matches!(c.shape, egui::Shape::Text(_)))
            .collect();
        assert!(!texts.is_empty(), "the fixture: rows drew");
        assert!(
            texts.iter().all(|c| c.clip_rect.min.x >= gutter - 0.01),
            "text clipped into the gutter: {:?}",
            texts.iter().map(|c| c.clip_rect.min.x).collect::<Vec<_>>()
        );
    }

    /// A selection made outside the panel with nothing folded leaves the fold
    /// stamp alone, so the flattened tree is not rebuilt.
    /// flip: `Folds::remove` restamping unconditionally → fails at "unmoved".
    #[test]
    fn a_selection_change_with_nothing_folded_keeps_the_tree() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 40);
        frame(&ctx, &mut app, Vec::new());
        let stamp = app.layers.collapsed.stamp;
        app.session.selection.set_one(ids[5]);
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(app.layers.collapsed.stamp, stamp, "unmoved");
        app.layers.collapsed.insert(ids[0]);
        assert_ne!(app.layers.collapsed.stamp, stamp, "a real fold moves it");
    }

    /// A row being renamed keeps its field while it is out of view.
    /// flip: `layers_row`'s off-view test without the `renaming_layer` exception →
    /// fails at "the field is laid out".
    #[test]
    fn a_row_being_renamed_keeps_its_field_out_of_view() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 40);
        // `ids[0]` is the bottom row, far below the viewport.
        app.layers.renaming_layer = Some((ids[0], "Renamed".into()));
        let (offset, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(offset, 0.0, "the fixture: the row stays out of view");
        assert!(
            crate::ui::widget_rect(&ctx, rename_field_id(ids[0])).is_some(),
            "the field is laid out"
        );
    }

    /// A point inside the visible half of the row straddling the viewport's bottom
    /// edge; the recentre is gated on the row not being wholly inside the clip rect.
    fn clipped_row(rects: &[egui::Rect]) -> egui::Pos2 {
        let r = rects
            .iter()
            .find(|r| r.top() < VIEW.bottom() && r.bottom() > VIEW.bottom())
            .expect("the fixture: some row must straddle the bottom edge");
        egui::pos2(150.0, (r.top() + VIEW.bottom()) * 0.5)
    }

    /// Picking up a partly-clipped row does not move the tree, and a click on the
    /// identical row is the control. `clipped_row`'s `expect` is the fixture
    /// assertion: a row wholly inside the viewport is never recentred.
    /// flip: remove the `layers.synced_selection` line in the `drag_started` arm →
    /// fails on the fourth offset while the click control stays 0.0.
    #[test]
    fn picking_up_a_partly_clipped_row_does_not_scroll_the_tree() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        assert_eq!(rects.len(), ids.len(), "the fixture: one ground per row");
        let at = clipped_row(&rects);

        // The press, then a move past egui's drag threshold.
        let (o0, _) = frame(&ctx, &mut app, vec![press(at, true)]);
        let (o1, _) = frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(at + egui::vec2(0.0, -20.0))],
        );
        assert!(
            app.layers.drag.is_some(),
            "the fixture: the press and move must actually start a drag"
        );
        let picked_up = app.session.selection.ids().to_vec();
        assert_eq!(
            picked_up.len(),
            1,
            "the fixture: the drag arm selected the row it picked up"
        );
        // Two more frames: the sync and the scroll offset land on later passes.
        let (o2, _) = frame(&ctx, &mut app, Vec::new());
        let (o3, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            (o0, o1, o2, o3),
            (0.0, 0.0, 0.0, 0.0),
            "the drag scrolled the tree"
        );

        // The control: the identical row, clicked rather than dragged.
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        let at = clipped_row(&rects);
        let (c0, _) = frame(&ctx, &mut app, vec![press(at, true)]);
        let (c1, _) = frame(&ctx, &mut app, vec![press(at, false)]);
        assert_eq!(
            app.session.selection.ids(),
            picked_up.as_slice(),
            "the control: the click must end with the identical selection, or the \
             selection is the difference between the two arms rather than the \
             bookkeeping"
        );
        let (c2, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            (c0, c1, c2),
            (0.0, 0.0, 0.0),
            "the control moved, so the fixture is what is being measured"
        );
    }

    /// A selection made off the panel scrolls its row into view in one step (§15
    /// D1026), with no glide.
    /// flip: put back `ui.scroll_to_rect` → fails at "no glide".
    #[test]
    fn a_canvas_selection_jumps_the_tree_to_its_row() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 30);
        let (start, _) = frame(&ctx, &mut app, Vec::new());
        assert_eq!(start, 0.0, "the fixture: the tree starts at its top");
        // Picked on the canvas, behind the panel's back; `ids[0]` is drawn last.
        app.session.selection.set_one(ids[0]);
        let offsets: Vec<f32> = (0..8)
            .map(|_| frame(&ctx, &mut app, Vec::new()).0)
            .collect();
        let first = offsets.iter().position(|o| *o > 0.0).unwrap_or_else(|| {
            panic!("the fixture: the row is off screen, so the tree scrolls: {offsets:?}")
        });
        assert!(
            offsets[first..].iter().all(|o| *o == offsets[first]),
            "no glide: {offsets:?}"
        );
    }

    /// Releasing the primary over the tree lands the drop (§15 D582): a press, a
    /// move and a release end to end. egui clears `down[Primary]` on the release
    /// frame, which `drop_hint` must still resolve.
    /// flip: narrow `!down && !released` back to `!down` → fails at "the release
    /// landed nothing" (undo_depth 0), and takes the middle-button test's control
    /// with it; `a_drag_with_no_button_behind_it_paints_nothing` stays green.
    #[test]
    fn releasing_the_primary_over_the_tree_lands_the_drop() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        let before = children_of(&app);
        let (from, to) = (rects[2].center(), rects[0].center());

        let _ = frame(&ctx, &mut app, vec![press(from, true)]);
        for _ in 0..5 {
            let _ = frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        }
        // The fixture: a drag in flight with somewhere to go.
        assert!(
            app.layers.drag.as_ref().is_some_and(|d| d.target.is_some()),
            "the fixture: the drag must be in flight with a target"
        );

        let _ = frame(&ctx, &mut app, vec![press(to, false)]);
        assert!(app.layers.drag.is_none(), "the release ended the drag");
        assert_eq!(
            app.session.history.undo_depth(),
            1,
            "the release landed nothing"
        );
        assert_ne!(
            children_of(&app),
            before,
            "the release landed nothing: the child list is unchanged"
        );
        assert_eq!(app.session.status().text, "Reordered");
    }

    /// A middle-button release does not land a layer drag; the resolved target is
    /// the fixture assertion, and the primary release is the control.
    /// flip: `primary_released()` back to `any_released()` → fails at "the middle
    /// button landed the drag".
    #[test]
    fn a_middle_button_release_does_not_land_a_layer_drag() {
        let ctx = crate::theme::test_context();
        let (mut app, ids) = app_with_rows(&ctx, 6);
        let rects = lit_rows(&ctx, &mut app, &ids);
        // The third row up to the first: a real move, not a drop where it started.
        let from = rects[2].center();
        let to = rects[0].center();

        let _ = frame(&ctx, &mut app, vec![press(from, true)]);
        // Five passes, as `drop_indent_tests::pump`.
        for _ in 0..5 {
            let _ = frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        }
        assert!(
            app.layers.drag.as_ref().is_some_and(|d| d.target.is_some()),
            "the fixture: the drag must have resolved a target, or the release \
             predicate is not what decides anything"
        );
        let depth = app.session.history.undo_depth();
        let _ = frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Middle,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        assert!(
            app.layers.drag.is_some(),
            "the middle button landed the drag"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "the middle button committed a move"
        );

        // The control: the primary release ends it.
        let _ = frame(&ctx, &mut app, vec![press(to, false)]);
        assert!(
            app.layers.drag.is_none(),
            "the control: the primary release must still land the drag"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth + 1,
            "the control: the primary release must still commit the move"
        );
    }
}

#[cfg(test)]
mod collapse_all_tests {
    //! The collapse-all button's glyph and its action ask one question (§15 D674).

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    /// A headless app over an `Artboard` holding a rect, a `Boolean` holding two,
    /// and a childless `Group`.
    fn app_with_containers(ctx: &egui::Context) -> (MastikApp, Vec<NodeId>) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(41);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let rect = |w: f64| NodeKind::Rect {
            size: Size::new(w, w),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let (board, inside, boolean, a, b, empty) = (
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
        );
        let mut ops = vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: inside,
                parent: board,
                index: 0,
                kind: rect(10.0),
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: boolean,
                parent: board,
                index: 1,
                kind: NodeKind::Boolean {
                    op: mastik_core::node::BoolOp::Union,
                },
                transform: None,
                name: None,
            },
        ];
        for (i, id) in [a, b].into_iter().enumerate() {
            ops.push(Operation::CreateNode {
                id,
                parent: boolean,
                index: i,
                kind: rect(20.0),
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::CreateNode {
            id: empty,
            parent: root,
            index: 1,
            kind: NodeKind::Group,
            transform: None,
            name: None,
        });
        doc.apply(&Transaction(ops)).expect("the tree");
        app.session.adopt_document(doc, None);
        (app, vec![board, boolean, empty])
    }

    /// The arrow and the press agree in every state of the tree: drives the button
    /// and asserts the glyph says the opposite each time. The childless `Group` is
    /// the fixture's point (a fix that folded it is caught only here).
    /// flip: an inlined walk without the `id != root` clause → fails at the second
    /// assertion, the root being a container nothing can collapse.
    #[test]
    fn the_glyph_and_the_press_read_one_definition_of_container() {
        let ctx = crate::theme::test_context();
        let (mut app, containers) = app_with_containers(&ctx);

        assert!(
            !app.tree_is_all_collapsed(),
            "a fresh tree is open, so the button must offer to fold"
        );
        app.toggle_collapse_all();
        assert!(
            app.tree_is_all_collapsed(),
            "after folding, the button must offer to unfold: collapsed = {:?}",
            app.layers.collapsed
        );
        // The set the press wrote is exactly the containers with children.
        let mut folded: Vec<NodeId> = app.layers.collapsed.iter().copied().collect();
        folded.sort_by_key(|id| format!("{id:?}"));
        let mut want: Vec<NodeId> = containers[..2].to_vec();
        want.sort_by_key(|id| format!("{id:?}"));
        assert_eq!(folded, want, "the childless Group is not a container");

        app.toggle_collapse_all();
        assert!(
            !app.tree_is_all_collapsed(),
            "and back, on the same definition"
        );
    }

    /// A list's copies have no rows, so fresh copies (a regenerated list's new
    /// ids) leave a folded tree reading folded. flip: `tree_containers` walking
    /// every node with children → fails at "still folded".
    #[test]
    fn a_lists_copies_are_no_containers() {
        let ctx = crate::theme::test_context();
        let (mut app, _, list, _) = crate::panels::list::tests::a_list(&ctx);
        app.collapse_all();
        assert!(app.tree_is_all_collapsed(), "fixture: folded");
        let copies = app
            .session
            .doc
            .get(list)
            .unwrap()
            .list()
            .unwrap()
            .copies
            .clone();
        assert!(
            copies
                .iter()
                .any(|c| { !app.session.doc.get(*c).unwrap().children().is_empty() }),
            "fixture: a copy holds layers"
        );
        for c in &copies {
            app.layers.collapsed.remove(c);
        }
        assert!(app.tree_is_all_collapsed(), "still folded");
    }
}

#[cfg(test)]
mod keyboard_row_tests {
    //! A focused layer row answers the keys for its own controls, and `↑`/`↓`
    //! walk the tree past the rows in view.

    use super::autoscroll_ownership_tests::{VIEW, app_with_rows};
    use super::*;
    use crate::app::MastikApp;

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// One frame of the tree in a scroll area; the offset after it. The input's
    /// modifiers are the first key's, as a held chord's are.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) -> f32 {
        let mut offset = 0.0;
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let _ = ctx.run_ui(
            crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(VIEW),
                    events,
                    ..Default::default()
                },
                modifiers,
            ),
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("keyboard-probe")
                    .show(ui, |ui| app.layers_tree(ui));
                offset = out.state.clamped_offset().y;
            },
        );
        offset
    }

    /// A tree of `n` rows with the top one focused; the rows top to bottom.
    fn focused_tree(ctx: &egui::Context, n: usize) -> (MastikApp, Vec<NodeId>) {
        let mut app = app_with_rows(ctx, n);
        app.layers.drag = None;
        frame(ctx, &mut app, Vec::new());
        let rows: Vec<NodeId> = app.layers.flat.rows.iter().map(|r| r.id).collect();
        ctx.memory_mut(|m| m.request_focus(row_id(rows[0])));
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new());
        }
        (app, rows)
    }

    /// `↓` walks the focus row by row past the last row in view, scrolling it in.
    /// flip: `tree_rows` stops drawing the focused row out of view → fails at "past
    /// the view". Registering the next row before focusing it is not covered: egui
    /// forgives one undrawn frame, and the AccessKit tree it keeps whole is off here.
    #[test]
    fn down_walks_the_focus_past_the_rows_in_view() {
        let ctx = crate::theme::test_context();
        let (mut app, rows) = focused_tree(&ctx, 40);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[0])),
            "the fixture focuses the top row"
        );
        let mut offset = 0.0;
        for _ in 0..12 {
            frame(
                &ctx,
                &mut app,
                vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            );
            offset = frame(&ctx, &mut app, Vec::new());
        }
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[12])),
            "past the view"
        );
        assert!(offset > 0.0, "the tree scrolled to the focused row");
        frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::ArrowUp, egui::Modifiers::NONE)],
        );
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[11])),
            "and ↑ back"
        );
    }

    /// The hide and lock chords act on the focused row, and `F2` renames it.
    #[test]
    fn the_focused_row_hides_locks_and_renames_from_the_keys() {
        let ctx = crate::theme::test_context();
        let (mut app, rows) = focused_tree(&ctx, 3);
        let chord = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        frame(&ctx, &mut app, vec![key(egui::Key::H, chord)]);
        assert!(!app.session.doc.shown(rows[0]), "Ctrl+Shift+H hid the row");
        frame(&ctx, &mut app, vec![key(egui::Key::L, chord)]);
        let locked = app.session.doc.get(rows[0]).is_some_and(|n| n.locked());
        assert!(locked, "Ctrl+Shift+L locked it");
        frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::F2, egui::Modifiers::NONE)],
        );
        assert_eq!(
            app.layers.renaming_layer.as_ref().map(|r| r.0),
            Some(rows[0]),
            "F2 renames it"
        );
    }

    /// `Delete` on a focused row deletes it (or the selection it is in) and hands the focus on.
    /// flip: `tree_rows` stops falling back the other way → fails at "the one above".
    #[test]
    fn delete_on_the_focused_row_deletes_and_keeps_the_focus_in_the_tree() {
        let ctx = crate::theme::test_context();
        let (mut app, rows) = focused_tree(&ctx, 4);
        app.session.selection.set_one(rows[3]);
        let delete = || vec![key(egui::Key::Delete, egui::Modifiers::NONE)];
        frame(&ctx, &mut app, delete());
        frame(&ctx, &mut app, Vec::new());
        assert!(
            app.session.doc.get(rows[0]).is_none(),
            "the focused row went"
        );
        assert!(
            app.session.doc.get(rows[3]).is_some(),
            "not the selection it was not in"
        );
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[1])),
            "the row below"
        );

        ctx.memory_mut(|m| m.request_focus(row_id(rows[3])));
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, delete());
        frame(&ctx, &mut app, Vec::new());
        assert!(app.session.doc.get(rows[3]).is_none(), "the last row went");
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(row_id(rows[2])),
            "the one above"
        );

        app.session.selection.set(vec![rows[1], rows[2]]);
        frame(&ctx, &mut app, delete());
        assert!(
            app.session.doc.get(rows[1]).is_none() && app.session.doc.get(rows[2]).is_none(),
            "a selected row's Delete takes the selection"
        );
    }
}
