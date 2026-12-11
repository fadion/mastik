//! Variable and mode resolution: the modes in force at a layer, the picks by
//! width and by query, and every bound field read as it is drawn.

use super::{Document, LaidWidths};
use crate::id::NodeId;
use crate::node::{Node, NodeKind, Paint};
use crate::op::DirtySet;
use kurbo::RoundedRectRadii;
use peniko::Color;
use rustc_hash::FxHashMap;

/// The query widths one mode walk has measured, by table and frame. A walk
/// reads one document and borrows its tables throughout, so an address names a
/// table for the walk's whole life; the memo never outlives the call that made
/// it, so a preview table's widths never answer for the committed one.
#[derive(Default)]
struct WidthMemo(FxHashMap<(usize, NodeId), Option<f64>>);

impl WidthMemo {
    fn key(t: &crate::variable::Variables, id: NodeId) -> (usize, NodeId) {
        (std::ptr::from_ref(t) as usize, id)
    }
}

impl Document {
    /// The mode of collection `c` in force at `id` (§5.3f): the one the nearest
    /// frame at or above it sets, else its page's, else the collection's
    /// default. `None` only for a collection with no modes. The page needs no
    /// case of its own: its root is the last ancestor the walk meets.
    ///
    /// **The node itself counts**: a frame's own fill reads in the mode it sets.
    pub fn mode_at(
        &self,
        id: NodeId,
        c: crate::variable::CollectionId,
    ) -> Option<crate::variable::ModeId> {
        let col = self.variables.collection(c)?;
        self.modes_at(id)
            .into_iter()
            .find(|m| col.has(*m))
            .or_else(|| col.default_mode())
    }

    /// [`Self::mode_at`] for any owner of modes: a kit's collection reads the
    /// mode it maps to under the modes in force at `id`.
    pub fn mode_of_at(
        &self,
        id: NodeId,
        owner: crate::variable::ModeOwner<'_>,
    ) -> Option<crate::variable::ModeId> {
        match owner {
            crate::variable::ModeOwner::Collection(c) => self.mode_at(id, c),
            crate::variable::ModeOwner::Kit(kit, c) => {
                self.variables.kit_mode_at(kit, c, &self.modes_at(id))
            }
        }
    }

    /// The modes set at or above `id`, nearest first, one per collection — of
    /// the document's or a kit's (§15 D1064), the nearer frame's winning. What
    /// [`crate::variable::Variables::resolve_at`] reads with; a collection with
    /// none here reads its default.
    ///
    /// **A top-level frame that sets no mode of the collection picked by width
    /// picks one from its width** ([`Self::width_pick`]), unless its page sets
    /// one: a pin on the frame beats the width, and so does one on the page.
    pub fn modes_at(&self, id: NodeId) -> Vec<crate::variable::ModeId> {
        self.modes_at_in(&self.variables, id)
    }

    fn modes_at_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
    ) -> Vec<crate::variable::ModeId> {
        self.sourced_modes_in(t, id, false)
            .into_iter()
            .map(|(m, _)| m)
            .collect()
    }

    /// The mode of collection `c` frame `id` inherits when it sets none of its
    /// own, and the frame or page that supplies it — `None` for the
    /// collection's default. The same walk as [`Self::mode_at`], begun at the
    /// parent, so the mode row's *from …* names the frame whose mode resolves.
    pub fn inherited_mode(
        &self,
        id: NodeId,
        c: crate::variable::CollectionId,
    ) -> Option<(crate::variable::ModeId, Option<NodeId>)> {
        let col = self.variables.collection(c)?;
        match self
            .sourced_modes_in(&self.variables, id, true)
            .into_iter()
            .find(|(m, _)| col.has(*m))
        {
            Some((m, from)) => Some((m, Some(from))),
            None => Some((col.default_mode()?, None)),
        }
    }

    /// [`Self::modes_at`]'s walk, each mode with the frame that set or picked
    /// it; `skip_self` begins at `id`'s parent, `id` still the frame whose own
    /// width queries do not answer for it.
    fn sourced_modes_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        skip_self: bool,
    ) -> Vec<(crate::variable::ModeId, NodeId)> {
        self.sourced_modes_with(t, id, skip_self, &mut WidthMemo::default())
    }

    /// [`Self::sourced_modes_in`] sharing `memo` with every query width it asks
    /// for. Before the first settle a query width reads the frame's bound
    /// padding through this same walk, so without the memo the cost grows by a
    /// factor of the bound slots with each nested querying frame.
    fn sourced_modes_with(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        skip_self: bool,
        memo: &mut WidthMemo,
    ) -> Vec<(crate::variable::ModeId, NodeId)> {
        let mut out: Vec<(crate::variable::ModeId, NodeId)> = Vec::new();
        let mut push = |m: crate::variable::ModeId, from: NodeId| {
            if !out
                .iter()
                .any(|(x, _)| crate::variable::same_collection(t, *x, m))
            {
                out.push((m, from));
            }
        };
        let mut at = self.nodes.get(&id);
        if skip_self {
            at = at.and_then(|n| n.parent).and_then(|p| self.nodes.get(&p));
        }
        while let Some(n) = at {
            // One frame's kit modes before its document modes, so a kit main's
            // own mode answers for its kit before the mapping does, whatever
            // the ids' order.
            let (kits, ours): (Vec<_>, Vec<_>) = n
                .modes
                .iter()
                .copied()
                .partition(|m| t.kit_mode_of(*m).is_some());
            for m in kits.into_iter().chain(ours) {
                push(m, n.id);
            }
            // A frame's width queries answer for what is inside it, after its own
            // pins and before anything around it; never for the frame itself.
            // Kit queries first, as kit pins are: a kit's own pick beats the
            // mapping from a document query on the same frame.
            if n.id != id {
                let (kits, ours): (Vec<_>, Vec<_>) = n
                    .queries
                    .iter()
                    .partition(|q| q.keys().any(|m| t.kit_mode_of(*m).is_some()));
                for q in kits.into_iter().chain(ours) {
                    let pick = self
                        .query_width_with(t, n.id, memo)
                        .and_then(|w| crate::variable::query_mode(t, q, w));
                    if let Some(m) = pick {
                        push(m, n.id);
                    }
                }
            }
            if let Some(m) = self.width_pick_in(t, n.id) {
                push(m, n.id);
            }
            at = n.parent.and_then(|p| self.nodes.get(&p));
        }
        out
    }

    /// Whether `id` is a frame that may pick a mode by its width: a top-level
    /// frame — the one CSS calls the viewport — that is no component main, set or
    /// instance, none of which is a viewport.
    pub fn picks_by_width(&self, id: NodeId) -> bool {
        self.nodes.get(&id).is_some_and(|n| {
            matches!(n.kind, NodeKind::Artboard { .. })
                && n.parent.is_some_and(|p| self.is_page(p))
                && !n.component
                && n.set.is_none()
                && n.link.is_none()
        })
    }

    /// The mode of the collection picked by width that `id`'s width reaches,
    /// whether or not a pin overrides it; `None` for a frame that does not pick
    /// by width ([`Self::picks_by_width`]) or a document with no such collection.
    pub fn width_mode(&self, id: NodeId) -> Option<crate::variable::ModeId> {
        self.width_mode_in(&self.variables, id)
    }

    fn width_mode_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
    ) -> Option<crate::variable::ModeId> {
        let c = t.by_width()?;
        if !self.picks_by_width(id) {
            return None;
        }
        let width = match t.previewed_width {
            Some((frame, w)) if frame == id => w,
            _ => self.frame_width(t, id)?,
        };
        c.mode_for_width(width)
    }

    /// A top-level frame's width, a bound one read in the modes the frame and its
    /// page set, nearest first — not through `modes_at`, which would read it in
    /// the mode the width picks.
    fn frame_width(&self, t: &crate::variable::Variables, id: NodeId) -> Option<f64> {
        let n = self.nodes.get(&id)?;
        let NodeKind::Artboard { size, .. } = &n.kind else {
            return None;
        };
        let page = n.parent.and_then(|p| self.nodes.get(&p));
        match n.size_vars[0] {
            Some(v) => {
                let mut set: Vec<crate::variable::ModeId> = Vec::new();
                for m in n
                    .modes
                    .iter()
                    .chain(page.into_iter().flat_map(|p| &p.modes))
                {
                    if !set
                        .iter()
                        .any(|x| crate::variable::same_collection(t, *x, *m))
                    {
                        set.push(*m);
                    }
                }
                match t.resolve_at(v, &set) {
                    Some(crate::variable::Value::Number(w)) => Some(w),
                    _ => Some(size.width),
                }
            }
            None => Some(size.width),
        }
    }

    /// The mode query `q` on frame `id` picks for its contents: the one whose
    /// minimum is the largest the frame's width ([`Self::query_width_in`])
    /// reaches. `None` for a query naming no mode `t` holds.
    pub fn query_pick_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        q: &crate::variable::Breakpoints,
    ) -> Option<crate::variable::ModeId> {
        let width = self.query_width_in(t, id)?;
        crate::variable::query_mode(t, q, width)
    }

    /// [`Self::query_pick_in`] against the document's own table.
    pub fn query_pick(
        &self,
        id: NodeId,
        q: &crate::variable::Breakpoints,
    ) -> Option<crate::variable::ModeId> {
        self.query_pick_in(&self.variables, id, q)
    }

    /// Each of frame `id`'s queries' picks, in its queries' order.
    pub(super) fn query_picks(&self, id: NodeId) -> Vec<Option<crate::variable::ModeId>> {
        self.nodes
            .get(&id)
            .map(|n| n.queries.iter().map(|q| self.query_pick(id, q)).collect())
            .unwrap_or_default()
    }

    /// The width frame `id`'s queries pick by, measured as CSS measures a
    /// container — its **content box**, the frame's width less its side
    /// padding, which `@container (min-width)` compares in the export: of a
    /// resize preview's width ([`crate::variable::Variables::with_width`]), else
    /// its laid-out width ([`Self::settle_widths`]), else its own — its padding
    /// alone where its width comes from its content
    /// ([`crate::container::LayoutItem::width_from_content`], which layout holds
    /// there, `limits_drawn_in`), else its width, a bound one read in the
    /// modes it and its surroundings set.
    ///
    /// The settled width is stored as its content box already: subtracting the
    /// padding on every read would resolve bound padding through `modes_at`
    /// inside `modes_at`, exponential in nested querying frames.
    pub fn query_width_in(&self, t: &crate::variable::Variables, id: NodeId) -> Option<f64> {
        self.query_width_with(t, id, &mut WidthMemo::default())
    }

    /// [`Self::query_width_in`], each frame's answer kept in `memo` for the
    /// rest of one walk.
    fn query_width_with(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        memo: &mut WidthMemo,
    ) -> Option<f64> {
        let key = WidthMemo::key(t, id);
        if let Some(w) = memo.0.get(&key) {
            return *w;
        }
        let w = (|| {
            let outer = match t.previewed_width {
                Some((frame, w)) if frame == id => w,
                _ => match self.laid_widths.0.get(&id) {
                    Some(content) => return Some(*content),
                    None => self.own_query_width(t, id, memo)?,
                },
            };
            Some((outer - self.side_padding_with(id, memo)).max(0.0))
        })();
        memo.0.insert(key, w);
        w
    }

    /// Frame `id`'s left and right padding, as laid out.
    fn side_padding(&self, id: NodeId) -> f64 {
        self.side_padding_with(id, &mut WidthMemo::default())
    }

    /// [`Self::side_padding`], its bound slots read in the modes at `id` walked
    /// once with `memo`, not once per slot.
    fn side_padding_with(&self, id: NodeId, memo: &mut WidthMemo) -> f64 {
        let Some(n) = self.nodes.get(&id) else {
            return 0.0;
        };
        let Some(d) = n.display.as_ref() else {
            return 0.0;
        };
        let mut padding = d.padding();
        if n.spacing_vars[2..].iter().any(Option::is_some) {
            let t = &self.variables;
            let modes: Vec<_> = self
                .sourced_modes_with(t, id, false, memo)
                .into_iter()
                .map(|(m, _)| m)
                .collect();
            for (k, var) in n.spacing_vars[2..].iter().enumerate() {
                if let Some(v) = var {
                    padding[k] = match t.resolve_at(*v, &modes) {
                        Some(crate::variable::Value::Number(x)) => {
                            x.clamp(0.0, crate::limits::GEOMETRY_LIMIT)
                        }
                        _ => 0.0,
                    };
                }
            }
        }
        let [_, right, _, left] = padding;
        right.max(0.0) + left.max(0.0)
    }

    /// The border width [`Self::query_width_in`] measures, with no layout to ask.
    fn own_query_width(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        memo: &mut WidthMemo,
    ) -> Option<f64> {
        let n = self.nodes.get(&id)?;
        let NodeKind::Artboard { size, .. } = &n.kind else {
            return None;
        };
        if n.item.width_from_content() {
            return Some(self.side_padding_with(id, memo));
        }
        match n.size_vars[0] {
            Some(v) => {
                let around: Vec<_> = n
                    .parent
                    .map(|p| self.sourced_modes_with(t, p, false, memo))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(m, _)| m)
                    .collect();
                let set: Vec<_> = n.modes.iter().copied().chain(around).collect();
                match t.resolve_at(v, &set) {
                    Some(crate::variable::Value::Number(w)) => Some(w),
                    _ => Some(size.width),
                }
            }
            None => Some(size.width),
        }
    }

    /// Take the laid-out widths of every frame with a width query from `res`,
    /// and answer the layers to lay out again: every variable-reading layer
    /// under a frame whose pick moved. A frame's width never depends on its own
    /// pick (its own fields read the mode around it, a width from its content is held
    /// at its padding), but a nested querying frame's can follow an outer one's
    /// pick, so a caller lays out again and settles until nothing moves
    /// ([`crate::resolve::Resolved::settle`]).
    pub fn settle_widths(&mut self, res: &crate::resolve::Resolved) -> DirtySet {
        let queried: Vec<NodeId> = self
            .nodes
            .values()
            .filter(|n| !n.queries.is_empty())
            .map(|n| n.id)
            .collect();
        let mut dirty = DirtySet::default();
        if queried.is_empty() && self.laid_widths.0.is_empty() {
            return dirty;
        }
        let mut widths: FxHashMap<NodeId, f64> = FxHashMap::default();
        for id in &queried {
            if self.in_vault(*id) {
                continue;
            }
            if let Some(NodeKind::Artboard { size, .. }) = res.used_kind(self, *id) {
                widths.insert(*id, (size.width - self.side_padding(*id)).max(0.0));
            }
        }
        let before: Vec<Vec<Option<crate::variable::ModeId>>> =
            queried.iter().map(|id| self.query_picks(*id)).collect();
        self.laid_widths = LaidWidths(std::sync::Arc::new(widths));
        for (id, was) in queried.iter().zip(before) {
            if self.query_picks(*id) != was {
                self.dirty_readers_under(*id, &mut dirty);
            }
        }
        dirty
    }

    /// Every variable-reading layer at or under `id` into `dirty`, a list whose
    /// filter reads one included ([`crate::list::by_width`] picks those out).
    pub(super) fn dirty_readers_under(&self, id: NodeId, dirty: &mut DirtySet) {
        let mut stack = vec![id];
        while let Some(at) = stack.pop() {
            let Some(n) = self.nodes.get(&at) else {
                continue;
            };
            let filters_by_variable = n
                .list()
                .is_some_and(|x| !x.rows.is_one_row() && !x.filter_vars().is_empty());
            if n.reads_variables() || filters_by_variable {
                dirty.0.insert(at);
            }
            stack.extend(n.children().iter().copied());
        }
    }

    /// The mode `id` picks by its width now: [`Self::width_mode`] where neither
    /// the frame nor its page sets a mode of that collection.
    pub fn width_pick(&self, id: NodeId) -> Option<crate::variable::ModeId> {
        self.width_pick_in(&self.variables, id)
    }

    /// [`Self::width_pick`] against table `t` — a resize preview's
    /// ([`crate::variable::Variables::with_width`]).
    pub fn width_pick_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
    ) -> Option<crate::variable::ModeId> {
        let c = t.by_width()?;
        let n = self.nodes.get(&id)?;
        let page = self.nodes.get(&n.parent?)?;
        if n.modes.iter().chain(&page.modes).any(|m| c.has(*m)) {
            return None;
        }
        self.width_mode_in(t, id)
    }

    /// `var`'s value as `id` reads it — in the mode in force there.
    pub fn resolve_var(
        &self,
        id: NodeId,
        var: crate::variable::VarId,
    ) -> Option<crate::variable::Value> {
        self.resolve_var_in(&self.variables, id, var)
    }

    /// [`Self::resolve_var`] against table `t` rather than the document's own —
    /// a previewed cell's (`Variables::with_cell`, §15 D1056). The `_in` doors
    /// below are the same rule with the table named, so the preview and the
    /// committed drawing cannot read a binding two ways.
    pub fn resolve_var_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        var: crate::variable::VarId,
    ) -> Option<crate::variable::Value> {
        // A kit's variable through the mapping (§15 D1064, D1038 (b)), each
        // step of an alias reading its own collection's mode in force.
        t.resolve_at(var, &self.modes_at_in(t, id))
    }

    /// The brush `brush` draws at `id`: itself when literal, a solid of its
    /// variable's colour in the mode in force at `id` when bound (§5.3f).
    ///
    /// **The one door a bound paint is drawn through** — the scene walk, the SVG
    /// writer, the snapshot and the inspector. A binding that cannot resolve is
    /// refused at the commit (`crate::variable::check`), so the transparent
    /// fallback is for a document that broke the rules anyway. Borrowed when
    /// literal.
    pub fn resolve_brush<'a>(
        &self,
        id: NodeId,
        brush: &'a crate::variable::BrushSource,
    ) -> std::borrow::Cow<'a, crate::Brush> {
        self.resolve_brush_in(&self.variables, id, brush)
    }

    /// [`Self::resolve_brush`] against table `t`.
    pub fn resolve_brush_in<'a>(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        brush: &'a crate::variable::BrushSource,
    ) -> std::borrow::Cow<'a, crate::Brush> {
        use crate::variable::{BrushSource, Value};
        use std::borrow::Cow;
        match brush {
            BrushSource::Literal(b) => Cow::Borrowed(b),
            BrushSource::Bound { var, alpha } => {
                Cow::Owned(match self.resolve_var_in(t, id, *var) {
                    Some(Value::Color(c)) => crate::Brush::Solid(c.multiply_alpha(*alpha)),
                    _ => crate::Brush::Solid(Color::TRANSPARENT),
                })
            }
        }
    }

    /// `paint` as it draws at `id`: every bound brush replaced by
    /// [`Self::resolve_brush`]'s literal — borrowed untouched when nothing in it
    /// is bound, which is nearly always.
    ///
    /// **The scene walk's and the SVG writer's one call**: taken where a node's
    /// paint is read, so the code below it handles literal brushes only
    /// ([`crate::BrushSource::drawn`]). `id` is the node whose mode the paint
    /// reads in; a ghost not yet in the document has none, so it reads in the
    /// **default** mode (`scene::paint_ghost`).
    pub fn resolved_paint<'a>(&self, id: NodeId, paint: &'a Paint) -> std::borrow::Cow<'a, Paint> {
        self.resolved_paint_in(&self.variables, id, paint)
    }

    /// [`Self::resolved_paint`] against table `t`.
    pub fn resolved_paint_in<'a>(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        paint: &'a Paint,
    ) -> std::borrow::Cow<'a, Paint> {
        use std::borrow::Cow;
        let bound = paint.fills.iter().any(|f| f.brush.is_bound())
            || paint
                .strokes
                .iter()
                .any(|s| s.brush.is_bound() || s.width_var.is_some());
        if !bound {
            return Cow::Borrowed(paint);
        }
        let mut out = paint.clone();
        for f in out.fills.iter_mut() {
            if f.brush.is_bound() {
                f.brush = self.resolve_brush_in(t, id, &f.brush).into_owned().into();
            }
        }
        for s in out.strokes.iter_mut() {
            if s.brush.is_bound() {
                s.brush = self.resolve_brush_in(t, id, &s.brush).into_owned().into();
            }
            // A bound width resolves to its number (floored at 0; missing or
            // non-number is 0) and comes out **unbound**: the cell preview hands
            // this output to the scene as an override, which resolves again against
            // the committed table, so a surviving binding would draw the committed
            // number over the previewed one.
            if let Some(v) = s.width_var.take() {
                s.width = self.stroke_width_drawn_in(t, id, v);
            }
        }
        Cow::Owned(out)
    }

    /// `effects` as they draw at `id`: every bound number its variable's number in
    /// the mode in force (§15 D1074; a blur floored at 0, a missing or non-number
    /// value 0), **unbound in what comes out** as in `resolved_paint`. Borrowed
    /// when nothing is bound.
    ///
    /// **What every reader that draws, measures or exports asks** — never
    /// `Node::effects`, whose bound numbers are their literal 0.
    pub fn resolved_effects<'a>(
        &self,
        id: NodeId,
        effects: &'a [crate::Keyed<crate::Effect>],
    ) -> std::borrow::Cow<'a, [crate::Keyed<crate::Effect>]> {
        self.resolved_effects_in(&self.variables, id, effects)
    }

    /// [`Self::resolved_effects`] against table `t`.
    pub fn resolved_effects_in<'a>(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        effects: &'a [crate::Keyed<crate::Effect>],
    ) -> std::borrow::Cow<'a, [crate::Keyed<crate::Effect>]> {
        use std::borrow::Cow;
        if effects.iter().all(|e| e.vars.iter().all(Option::is_none)) {
            return Cow::Borrowed(effects);
        }
        let mut out = effects.to_vec();
        for e in out.iter_mut() {
            for slot in 0..4 {
                if let Some(v) = e.vars[slot].take() {
                    e.value
                        .set_number(slot, self.effect_number_drawn_in(t, id, v, slot));
                }
            }
        }
        Cow::Owned(out)
    }

    /// The number effect slot `slot` bound to `var` is drawn at, at `id` in table
    /// `t` (§15 D1074): the variable's number in the mode in force, read through
    /// `Effect::number_read` (a blur within its range); a missing or non-number
    /// value 0.
    pub fn effect_number_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        var: crate::variable::VarId,
        slot: usize,
    ) -> f64 {
        match self.resolve_var_in(t, id, var) {
            Some(crate::variable::Value::Number(x)) => crate::Effect::number_read(slot, x),
            _ => 0.0,
        }
    }

    /// The width a stroke whose width is bound to `var` is drawn at, at `id` in
    /// table `t` (§15 D1073): the variable's number in the mode in force, within
    /// `0..=`[`crate::node::MAX_STROKE_WIDTH`]; a missing or non-number value 0.
    pub fn stroke_width_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        var: crate::variable::VarId,
    ) -> f64 {
        match self.resolve_var_in(t, id, var) {
            Some(crate::variable::Value::Number(x)) => x.clamp(0.0, crate::node::MAX_STROKE_WIDTH),
            _ => 0.0,
        }
    }

    /// `id`'s corner radii as drawn: each bound corner its variable's number in
    /// the mode in force, each other corner its literal. `None` when `id` binds no
    /// corner — the stored radii are the drawn ones.
    pub fn resolve_corners(&self, id: NodeId, radii: RoundedRectRadii) -> Option<RoundedRectRadii> {
        self.resolve_corners_in(&self.variables, id, radii)
    }

    /// [`Self::resolve_corners`] against table `t`.
    pub fn resolve_corners_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        radii: RoundedRectRadii,
    ) -> Option<RoundedRectRadii> {
        let n = self.nodes.get(&id)?;
        if n.corner_vars.iter().all(Option::is_none) {
            return None;
        }
        Some(self.corners_drawn_in(t, id, radii, n.corner_vars))
    }

    /// `radii` with the corners `vars` binds read from table `t` in the mode in
    /// force at `id` — [`Self::resolve_corners_in`] with the bindings named, so a
    /// preview can resolve the ones a write keeps (§15 D1058's sibling, the
    /// corners' *Fix*).
    pub fn corners_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        radii: RoundedRectRadii,
        vars: crate::variable::CornerVars,
    ) -> RoundedRectRadii {
        let read = |var: Option<crate::variable::VarId>, lit: f64| match var {
            Some(v) => match self.resolve_var_in(t, id, v) {
                Some(crate::variable::Value::Number(x)) => x.max(0.0),
                _ => 0.0,
            },
            None => lit,
        };
        let [tl, tr, br, bl] = vars;
        RoundedRectRadii {
            top_left: read(tl, radii.top_left),
            top_right: read(tr, radii.top_right),
            bottom_right: read(br, radii.bottom_right),
            bottom_left: read(bl, radii.bottom_left),
        }
    }

    /// `display` with the slots `vars` binds read from table `t`, in the mode in
    /// force at `id` — each a variable's number, never below 0 (the layout
    /// engine's floor on a literal) nor past [`crate::limits::GEOMETRY_LIMIT`], the
    /// other slots as they are — and a flex
    /// layout's bound direction and wrap read too. `vars` is named so a preview
    /// can resolve a binding it has not committed.
    ///
    /// **The direction's and wrap's bindings stay in what is drawn**: the layout
    /// reads only the literals, and a door writing the drawn layout back keeps
    /// them by the two-half rule (`build::kept_flow`), where a binding cleared
    /// here would read as a detach. A bound string naming none draws the literal.
    pub fn spacing_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        display: &crate::container::Display,
        vars: crate::variable::SpacingVars,
    ) -> crate::container::Display {
        use crate::container::{Display, FlexDirection, FlexWrap};
        let mut out = display.clone();
        if let Display::Flex(f) = &mut out {
            let word = |v: Option<crate::variable::VarId>| match v
                .and_then(|v| self.resolve_var_in(t, id, v))
            {
                Some(crate::variable::Value::String(s)) => Some(s),
                _ => None,
            };
            if let Some(d) = word(f.direction_var).and_then(|s| FlexDirection::from_word(&s)) {
                f.direction = d;
            }
            if let Some(w) = word(f.wrap_var).and_then(|s| FlexWrap::from_word(&s)) {
                f.wrap = w;
            }
        }
        if vars.iter().all(Option::is_none) {
            return out;
        }
        let mut s = display.spacing();
        for (k, var) in vars.iter().enumerate() {
            if let Some(v) = var {
                s[k] = match self.resolve_var_in(t, id, *v) {
                    Some(crate::variable::Value::Number(x)) => {
                        x.clamp(0.0, crate::limits::GEOMETRY_LIMIT)
                    }
                    _ => 0.0,
                };
            }
        }
        out.set_spacing(s);
        out
    }

    /// `id`'s layout as it is laid out: its bound gaps and padding resolved
    /// ([`Self::spacing_drawn_in`] against this document's table), borrowed when
    /// nothing is bound. **What every layout view answers `display` with**, so a
    /// bound gap is laid at its variable's number and never at the 0 its literal
    /// holds (§15 D1058).
    pub fn resolved_display(
        &self,
        id: NodeId,
    ) -> Option<std::borrow::Cow<'_, crate::container::Display>> {
        let n = self.nodes.get(&id)?;
        let d = n.display.as_ref()?;
        if n.spacing_vars.iter().all(Option::is_none) && n.flow_vars().iter().all(Option::is_none) {
            return Some(std::borrow::Cow::Borrowed(d));
        }
        Some(std::borrow::Cow::Owned(self.spacing_drawn_in(
            &self.variables,
            id,
            d,
            n.spacing_vars,
        )))
    }

    /// `item` with the limits its `limit_vars` binds read from table `t`, in the
    /// mode in force at `id` — each its variable's number in px, never below 0 nor
    /// past [`crate::limits::GEOMETRY_LIMIT`]. The item is passed so a preview can
    /// resolve one it has not committed.
    pub fn limits_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        item: crate::container::LayoutItem,
    ) -> crate::container::LayoutItem {
        let mut item = self.limits_bound_in(t, id, item);
        // **Inline-size containment** for a frame with width queries, as CSS lays
        // a query container: a width that would come from its content is its
        // padding alone, so what the queries pick can never move the width they
        // pick by. A ratio that derived that width derives the height from it
        // instead, as Chrome lays `aspect-ratio` under `container-type`.
        if item.width_from_content() && self.nodes.get(&id).is_some_and(|n| !n.queries.is_empty()) {
            item.width = crate::container::Dimension::Px(self.side_padding(id));
            if let Some(r) = item.aspect_ratio.as_mut() {
                r.side = crate::container::RatioSide::Height;
            }
        }
        item
    }

    /// `item` with only the limits its `limit_vars` binds read from table `t`
    /// ([`Self::limits_drawn_in`] without the width layout derives).
    fn limits_bound_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        mut item: crate::container::LayoutItem,
    ) -> crate::container::LayoutItem {
        for (k, var) in item.limit_vars.into_iter().enumerate() {
            let Some(v) = var else { continue };
            let x = match self.resolve_var_in(t, id, v) {
                Some(crate::variable::Value::Number(x)) => {
                    x.clamp(0.0, crate::limits::GEOMETRY_LIMIT)
                }
                _ => 0.0,
            };
            *item.limit_mut(k) = crate::container::Dimension::Px(x);
        }
        item
    }

    /// `id`'s layout item as authored, its bound limits at their variables'
    /// values: what a script reads and writes back. Never the width a query
    /// frame is laid at ([`Self::resolved_item`]), which no edit should store.
    pub fn bound_item(&self, id: NodeId) -> crate::container::LayoutItem {
        match self.nodes.get(&id) {
            Some(n) => self.limits_bound_in(&self.variables, id, n.item),
            None => Default::default(),
        }
    }

    /// `id`'s layout item as it is laid out: its bound limits resolved
    /// ([`Self::limits_drawn_in`]). **What every layout view answers `item`
    /// with**, so a bound limit never lays out at the 0 its literal holds.
    /// The default item for a node not in the document.
    pub fn resolved_item(&self, id: NodeId) -> crate::container::LayoutItem {
        match self.nodes.get(&id) {
            Some(n) if n.item.limit_vars.iter().any(Option::is_some) || !n.queries.is_empty() => {
                self.limits_drawn_in(&self.variables, id, n.item)
            }
            Some(n) => n.item,
            None => Default::default(),
        }
    }

    /// Whether `id` is shown — its own visibility, **its boolean variable's
    /// value in the mode in force there where it is bound**, else its literal. Not
    /// whether an ancestor hides it: this is the layer's own eye. False for a node
    /// not in the document.
    ///
    /// **What every reader that draws, picks, lays out or exports asks**, never
    /// `Node::visible`.
    pub fn shown(&self, id: NodeId) -> bool {
        self.shown_in(&self.variables, id)
    }

    /// [`Self::shown`] for a node already in hand, which must be this document's
    /// own: the scene walk holds each node and would otherwise look it up again.
    pub fn shown_node(&self, n: &Node) -> bool {
        self.shown_node_in(&self.variables, n)
    }

    /// Whether `id` and every ancestor up to its page are [`Self::shown`]: whether
    /// the layer can be seen at all.
    pub fn shown_through(&self, id: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(n) = at.and_then(|i| self.nodes.get(&i)) {
            if !self.shown(n.id()) {
                return false;
            }
            at = n.parent();
        }
        true
    }

    /// [`Self::shown`] against table `t`.
    pub fn shown_in(&self, t: &crate::variable::Variables, id: NodeId) -> bool {
        self.nodes
            .get(&id)
            .is_some_and(|n| self.shown_node_in(t, n))
    }

    /// [`Self::shown_in`] for a node already in hand.
    fn shown_node_in(&self, t: &crate::variable::Variables, n: &Node) -> bool {
        match n.visible_var {
            Some(v) => match self.resolve_var_in(t, n.id(), v) {
                Some(crate::variable::Value::Boolean(b)) => b,
                _ => n.visible,
            },
            None => n.visible,
        }
    }

    /// The opacity `id` is drawn at: **its bound variable's number in the mode in
    /// force there, read as a percentage** (a variable of 40 draws 0.4), clamped
    /// to 0–100, a missing or non-number value 0; unbound, its literal. 1 for a
    /// node not in the document.
    ///
    /// **What every reader that draws or exports asks**, never `Node::opacity`,
    /// which is 0 while bound, so a reader that skips this draws the layer
    /// invisible — chosen to be seen.
    pub fn drawn_opacity(&self, id: NodeId) -> f32 {
        self.nodes
            .get(&id)
            .map_or(1.0, |n| self.drawn_opacity_of(n))
    }

    /// [`Self::drawn_opacity`] for a node already in hand, under
    /// [`Self::shown_node`]'s condition.
    pub fn drawn_opacity_of(&self, n: &Node) -> f32 {
        self.opacity_drawn_in(&self.variables, n.id(), n.opacity, n.opacity_var)
    }

    /// `literal` with the binding `var` read from table `t`, in the mode in force
    /// at `id` — [`Self::drawn_opacity`] with the binding named, so a preview can
    /// resolve one it has not committed, as [`Self::size_drawn_in`]'s is.
    pub fn opacity_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        literal: f32,
        var: Option<crate::variable::VarId>,
    ) -> f32 {
        let Some(v) = var else { return literal };
        match self.resolve_var_in(t, id, v) {
            Some(crate::variable::Value::Number(x)) => (x.clamp(0.0, 100.0) / 100.0) as f32,
            _ => 0.0,
        }
    }

    /// `kind` with the axes `vars` binds read from table `t`, in the mode in
    /// force at `id` — each its variable's number, never below 0 nor past
    /// [`crate::limits::GEOMETRY_LIMIT`], the other axis
    /// as it is; `kind` unchanged when nothing is bound or it has no stored size.
    /// `vars` is named so a preview can resolve a binding it has not committed.
    pub fn size_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        kind: &NodeKind,
        vars: crate::variable::SizeVars,
    ) -> NodeKind {
        let mut out = kind.clone();
        if vars.iter().all(Option::is_none) {
            return out;
        }
        let Some(size) = out.box_size_mut() else {
            return out;
        };
        for (k, var) in vars.iter().enumerate() {
            if let Some(v) = var {
                let x = match self.resolve_var_in(t, id, *v) {
                    Some(crate::variable::Value::Number(x)) => {
                        x.clamp(0.0, crate::limits::GEOMETRY_LIMIT)
                    }
                    _ => 0.0,
                };
                if k == 0 {
                    size.width = x;
                } else {
                    size.height = x;
                }
            }
        }
        out
    }

    /// `id`'s kind at the size it is drawn at: its bound width and height
    /// resolved ([`Self::size_drawn_in`] against this document's table),
    /// borrowed when neither is bound. **What every layout view answers `kind`
    /// with, and what `Resolved`'s used kind starts from**, so a bound size is
    /// never read as the 0 its literal holds. A bound text's content and family
    /// resolve too ([`Self::text_drawn_in`]).
    pub fn resolved_kind(&self, id: NodeId) -> Option<std::borrow::Cow<'_, NodeKind>> {
        let n = self.nodes.get(&id)?;
        let sized = n.size_vars.iter().any(Option::is_some);
        let texted = n.text_vars.iter().any(Option::is_some);
        if !sized && !texted {
            return Some(std::borrow::Cow::Borrowed(&n.kind));
        }
        let mut kind = match sized {
            true => self.size_drawn_in(&self.variables, id, &n.kind, n.size_vars),
            false => n.kind.clone(),
        };
        if texted {
            kind = self.text_drawn_in(&self.variables, id, &kind, n.text_vars);
        }
        Some(std::borrow::Cow::Owned(kind))
    }

    /// `kind` with the slots `vars` binds read from table `t`, in the mode in
    /// force at `id` — each its variable's string or number
    /// (`variable::set_text_slot_number`), the others as they are; `kind`
    /// unchanged when nothing is bound or it is no `Text`. `vars` is named so a
    /// preview can resolve a binding it has not committed.
    ///
    /// A bound content draws with no spans: a byte range cannot index a string
    /// whose length is the mode's, and one inside a character panics the shaper.
    /// The binding verb and the commit's passes keep spans off a bound content;
    /// this is the second defence, for a door they miss.
    pub fn text_drawn_in(
        &self,
        t: &crate::variable::Variables,
        id: NodeId,
        kind: &NodeKind,
        vars: crate::variable::TextVars,
    ) -> NodeKind {
        let mut out = kind.clone();
        if vars.iter().all(Option::is_none) {
            return out;
        }
        let NodeKind::Text {
            content,
            style,
            spans,
            para_spans,
            paragraph,
            ..
        } = &mut out
        else {
            return out;
        };
        let read = |v: Option<crate::variable::VarId>| {
            v.and_then(|v| match self.resolve_var_in(t, id, v) {
                Some(crate::variable::Value::String(s)) => Some(s),
                _ => None,
            })
        };
        if let Some(s) = read(vars[crate::variable::TEXT_CONTENT]) {
            *content = s;
            *spans = Default::default();
            *para_spans = Default::default();
        }
        if let Some(s) = read(vars[crate::variable::TEXT_FAMILY]) {
            style.font_family = s;
        }
        // A number slot whose variable reads no number draws 0, as a corner's does.
        for (k, var) in vars.iter().enumerate().skip(crate::variable::TEXT_SIZE) {
            let Some(v) = var else { continue };
            let x = match self.resolve_var_in(t, id, *v) {
                Some(crate::variable::Value::Number(x)) => x,
                _ => 0.0,
            };
            crate::variable::set_text_slot_number(k, style, paragraph, x);
        }
        out
    }
}
