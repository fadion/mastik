//! The slot door: the app's one route that reads a [`PaintSlot`]'s brush, turns a
//! new brush into its transaction, and writes, steps, previews or valves it, then
//! follows the picker onto whatever the edit turned the slot into.

use crate::app::MastikApp;
use crate::panels::inspector::{PaintScope, effect_glyph, key_color, shared_guide_colour};
use crate::panels::paint::{self, PaintSlot};
use crate::theme::icon;
use crate::ui;
use eframe::egui;
use mastik_core::{Brush, NodeId, NodeKind, Operation, PaintTarget, Transaction};

impl MastikApp {
    /// The layer a selection's shared paint row is read at: its first paint
    /// target, through any group, so a binding resolves in the mode in force where
    /// the paints sit. A selected group holds no paint of its own.
    pub(crate) fn selection_paint_anchor(&self) -> Option<NodeId> {
        mastik_core::build::paint_targets(&self.session.doc, self.session.selection.ids())
            .first()
            .copied()
    }

    // --- paint slot plumbing ----------------------------------------------
    /// The brush currently in a slot, read through the preview so the picker
    /// tracks a live drag (§9.3). `None` when the slot no longer exists.
    pub(crate) fn slot_brush(&self, id: NodeId, slot: PaintSlot) -> Option<Brush> {
        // Character-scoped slots first, through the write verbs' predicate; `None`
        // tells the picker its slot is gone.
        if let Some(cs) = slot.char_scoped() {
            return self.char_slot_color(id, cs).map(Brush::Solid);
        }
        if let Some(p) = slot.pref_scoped() {
            return self.pref_colour(p).map(Brush::Solid);
        }
        match slot {
            PaintSlot::Canvas => {
                return Some(Brush::Solid(self.session.preview_ground()));
            }
            PaintSlot::VarCell(var, mode) => {
                if let Some((v, m, c)) = self.doc_now.var_cell_preview
                    && (v, m) == (var, mode)
                {
                    return Some(Brush::Solid(c));
                }
                return match self.session.doc.variables().resolve(var, mode)? {
                    mastik_core::Value::Color(c) => Some(Brush::Solid(c)),
                    mastik_core::Value::Number(_)
                    | mastik_core::Value::Boolean(_)
                    | mastik_core::Value::String(_) => None,
                };
            }
            PaintSlot::Guide => {
                let guides = self.selected_guides();
                let default = self.prefs.canvas.guide_colour;
                let colour = shared_guide_colour(&guides, default)
                    .or_else(|| guides.first().map(|g| g.color_or(default)))?;
                return Some(Brush::Solid(colour));
            }
            PaintSlot::Selection(target, i) => {
                // As drawn, at the first paint target — the list is shared, and a
                // binding resolves in the mode in force where it sits. The row's
                // existence is the committed shared list's; its brush the anchor's
                // through the preview, so the picker tracks a live drag.
                let at = self.selection_paint_anchor()?;
                let shared = match target {
                    PaintTarget::Fill => self.fills_in_scope(PaintScope::Selection).len(),
                    PaintTarget::Stroke => self.strokes_in_scope(PaintScope::Selection).len(),
                };
                if i >= shared {
                    return None;
                }
                let node = self.session.display_node(at)?;
                let paint = node.paint();
                let b = match target {
                    PaintTarget::Fill => &paint.fills.get(i)?.brush,
                    PaintTarget::Stroke => &paint.strokes.get(i)?.brush,
                };
                return Some(self.session.doc.resolve_brush(at, b).into_owned());
            }
            // Gone once the panel stops being mixed; `retarget_mixed_paint` has
            // usually moved the picker to the real row first.
            PaintSlot::SelectionAll(target) => {
                let mixed = match target {
                    PaintTarget::Fill => self.fills_shown(PaintScope::Selection).is_mixed(),
                    PaintTarget::Stroke => self.strokes_shown(PaintScope::Selection).is_mixed(),
                };
                return mixed.then(|| self.mixed_row(target).0);
            }
            PaintSlot::GroupColor(key) => return self.group_color_shown(key),
            // Through the drag's buffer first: `SetReactions` draws no preview.
            PaintSlot::Backdrop(action) => {
                let held = self
                    .in_flight
                    .backdrop_paint
                    .filter(|(n, a, _)| (*n, *a) == (id, action))
                    .map(|(.., c)| c);
                return held
                    .or_else(|| {
                        crate::panels::prototype::backdrop_of(&self.session.doc, id, action)
                    })
                    .map(Brush::Solid);
            }
            PaintSlot::Chart(colour) => {
                let chart = self.session.chart_drawn(id)?;
                return crate::panels::chart::colour_of(&self.session.doc, id, chart, colour)
                    .map(Brush::Solid);
            }
            // Read off the image fill as drawn, so the picker tracks a live drag.
            PaintSlot::Duotone(i, end) => {
                let img = self.slot_brush(id, PaintSlot::Fill(i))?;
                return paint::image_of(&img).map(|r| Brush::Solid(end.of(&r.adjust)));
            }
            // A location key: the place stays the place when its paint changes.
            PaintSlot::GroupGradient(at) => {
                return self.shown_paint_at(at);
            }
            _ => {}
        }
        let node = self.session.display_node(id)?;
        let drawn =
            |b: &mastik_core::BrushSource| self.session.doc.resolve_brush(id, b).into_owned();
        // A layer's gradients as drawn on the box layout gives it, which is the box
        // `local_box` reports and the picker and the canvas handles edit against.
        let on_box = |b: Brush| match self.paint_box_map(id) {
            Some(m) => mastik_core::paint_box::carry_brush(&b, m),
            None => b,
        };
        match slot {
            PaintSlot::Fill(i) => node.paint().fills.get(i).map(|f| on_box(drawn(&f.brush))),
            PaintSlot::Stroke(i) => node.paint().strokes.get(i).map(|s| on_box(drawn(&s.brush))),
            // `None` for a colourless kind closes a picker whose row was retyped.
            PaintSlot::Effect(i, end) => node
                .effects()
                .get(i)
                .and_then(|e| paint::effect_colour(&e.kind, end))
                .map(Brush::Solid),
            // Through `grid_paint` first: `DisplayNode` has no grids, so the buffer
            // is the preview; the committed list says whether the row exists.
            PaintSlot::Grid(i) => self.session.doc.get(id)?.grids().get(i).map(|g| {
                let held = match &self.in_flight.grid_paint {
                    Some((nodes, at, color)) if nodes.contains(&id) && *at == i => Some(*color),
                    _ => None,
                };
                Brush::Solid(held.unwrap_or(g.color))
            }),
            PaintSlot::Canvas
            | PaintSlot::Guide
            | PaintSlot::Selection(..)
            | PaintSlot::SelectionAll(_)
            | PaintSlot::GroupColor(_)
            | PaintSlot::GroupGradient(_)
            | PaintSlot::TextDecoration(_)
            | PaintSlot::TextColor
            | PaintSlot::Duotone(..)
            | PaintSlot::VarCell(..)
            | PaintSlot::Pref(_)
            | PaintSlot::Chart(_)
            | PaintSlot::Backdrop(_) => unreachable!("answered above"),
        }
    }
    /// The brush at a location, read through the preview so the picker tracks a live
    /// drag (§9.3) — `build::paint_at`'s twin over the display tree.
    pub(in crate::panels) fn shown_paint_at(&self, at: mastik_core::PaintAt) -> Option<Brush> {
        let node = self.session.display_node(at.node)?;
        let drawn =
            |b: &mastik_core::BrushSource| self.session.doc.resolve_brush(at.node, b).into_owned();
        match at.target {
            PaintTarget::Fill => node.paint().fills.get(at.index).map(|f| drawn(&f.brush)),
            PaintTarget::Stroke => node.paint().strokes.get(at.index).map(|s| drawn(&s.brush)),
        }
    }
    /// Whether `brush` is exactly the solid colour `key` of its own — the census
    /// lists no bound paint (`build::census`).
    fn is_key(brush: &mastik_core::BrushSource, key: [u8; 4]) -> bool {
        matches!(brush.literal(), Some(Brush::Solid(c)) if c.to_rgba8().to_u8_array() == key)
    }
    /// The layers the Group Colors census is taken over: the contents of a single
    /// selected container, or the selection itself.
    ///
    /// The listing, `recolor`, `repaint` and [`Self::group_color_shown`] must all
    /// take this scope, or a row could count one layer and recolour two.
    pub(in crate::panels) fn group_color_scope(&self) -> Vec<NodeId> {
        let ids = self.session.selection.ids();
        if let [only] = ids
            && let Some(node) = self.session.doc.get(*only)
            && matches!(node.kind(), NodeKind::Group | NodeKind::Artboard { .. })
        {
            return node.children().to_vec();
        }
        ids.to_vec()
    }
    /// What a Group Colors row currently looks like, following a live edit.
    ///
    /// Keyed by the committed colour, but the swatch shows the one being dragged:
    /// the committed document finds the colour's first place, the preview is read there.
    pub(in crate::panels) fn group_color_shown(&self, key: [u8; 4]) -> Option<Brush> {
        // The census's scope, or this could find the colour on a layer the row
        // does not stand for.
        for id in mastik_core::build::subtree_nodes(&self.session.doc, &self.group_color_scope()) {
            let Some(committed) = self.session.doc.get(id) else {
                continue;
            };
            let Some(shown) = self.session.display_node(id) else {
                continue;
            };
            if let Some(i) = committed
                .paint()
                .fills
                .iter()
                .position(|f| Self::is_key(&f.brush, key))
            {
                return shown
                    .paint()
                    .fills
                    .get(i)
                    .map(|f| self.session.doc.resolve_brush(id, &f.brush).into_owned())
                    .or(Some(Brush::Solid(key_color(key))));
            }
            if let Some(i) = committed
                .paint()
                .strokes
                .iter()
                .position(|s| Self::is_key(&s.brush, key))
            {
                return shown
                    .paint()
                    .strokes
                    .get(i)
                    .map(|s| self.session.doc.resolve_brush(id, &s.brush).into_owned())
                    .or(Some(Brush::Solid(key_color(key))));
            }
        }
        None
    }
    /// The transaction that puts `brush` in a slot, preserving everything else
    /// about the paint list (a stroke's width, the other fills).
    pub(crate) fn slot_transaction(
        &self,
        id: NodeId,
        slot: PaintSlot,
        brush: Brush,
    ) -> Transaction {
        // Every verb diverts a Settings colour before asking for a transaction.
        if slot.pref_scoped().is_some() {
            return Transaction(Vec::new());
        }
        // The colour controls write one picked mesh point; every picked one takes it.
        let brush = self.spread_mesh_colour(id, slot, brush);
        let Some(node) = self.session.display_node(id) else {
            return Transaction(Vec::new());
        };
        // `brush` is what the slot is to draw; `edited_brush` keeps a binding when
        // only its `%` moved and detaches it otherwise.
        let doc = &self.session.doc;
        match slot {
            // The reactions with the one shade replaced, alpha and all.
            PaintSlot::Backdrop(action) => paint::stops_of(&brush)
                .first()
                .and_then(|(_, c)| crate::panels::prototype::backdrop_tx(doc, id, action, *c))
                .unwrap_or_default(),
            // The whole description with the one colour replaced, solid.
            PaintSlot::Chart(colour) => match paint::stops_of(&brush).first() {
                Some((_, c)) => Transaction(
                    self.chart_slot_targets(id, colour)
                        .into_iter()
                        .filter_map(|at| {
                            let chart = self.session.chart_drawn(at)?;
                            Some(Operation::SetChart {
                                id: at,
                                chart: Some(Box::new(crate::panels::chart::with_colour(
                                    chart, colour, *c,
                                ))),
                            })
                        })
                        .collect(),
                ),
                None => Transaction(Vec::new()),
            },
            // The image fill's own write, with one end of its duotone replaced.
            PaintSlot::Duotone(i, end) => {
                let Some((_, colour)) = paint::stops_of(&brush).first().copied() else {
                    return Transaction(Vec::new());
                };
                let Some(img) = self
                    .slot_brush(id, PaintSlot::Fill(i))
                    .filter(|b| paint::image_of(b).is_some())
                else {
                    return Transaction(Vec::new());
                };
                let next = paint::map_image(&img, |r| {
                    end.set(&mut r.adjust, colour.with_alpha(1.0));
                });
                self.slot_transaction(id, PaintSlot::Fill(i), next)
            }
            // `brush` is on the drawn box (`slot_brush`), stored back on the stored one.
            PaintSlot::Fill(i) => {
                let mut fills = node.paint().fills.clone();
                match fills.get_mut(i) {
                    Some(f) => {
                        let brush = self.stored_on_box(id, &f.brush, brush);
                        f.brush =
                            mastik_core::build::edited_brush(doc, id, &f.brush, |_| brush.clone())
                    }
                    None => return Transaction(Vec::new()),
                }
                Transaction(vec![Operation::SetFills { id, fills }])
            }
            PaintSlot::Stroke(i) => {
                let mut strokes = node.paint().strokes.clone();
                match strokes.get_mut(i) {
                    Some(s) => {
                        let brush = self.stored_on_box(id, &s.brush, brush);
                        s.brush =
                            mastik_core::build::edited_brush(doc, id, &s.brush, |_| brush.clone())
                    }
                    None => return Transaction(Vec::new()),
                }
                Transaction(vec![Operation::SetStrokes { id, strokes }])
            }
            // Opaque: there is nothing behind the canvas to show through.
            PaintSlot::Canvas => match paint::stops_of(&brush).first() {
                Some((_, colour)) => Transaction(vec![Operation::SetPageGround {
                    id: self.session.page,
                    ground: Some(colour.with_alpha(1.0)),
                }]),
                None => Transaction(Vec::new()),
            },
            // A variable's cell takes the colour, alpha and all, ending an alias it
            // held; a gradient is refused.
            PaintSlot::Pref(_) => unreachable!("diverted above"),
            PaintSlot::VarCell(var, mode) => match brush {
                Brush::Solid(c) => Transaction(vec![Operation::SetVariableCell {
                    id: var,
                    mode,
                    cell: mastik_core::Cell::Color(c),
                }]),
                _ => Transaction(Vec::new()),
            },
            PaintSlot::Selection(target, i) => {
                // Row `i` on each target in place, so each keeps its item ids. A
                // `%`-only change keeps each target's own drawn colour, which may
                // differ from the anchor's in another mode.
                let ids = self.session.selection.ids();
                let doc = &self.session.doc;
                // The paint target the picker read (`slot_brush`), not a group.
                let committed = self.selection_paint_anchor().and_then(|at| {
                    let paint = doc.get(at)?.paint();
                    let b = match target {
                        PaintTarget::Fill => &paint.fills.get(i)?.brush,
                        PaintTarget::Stroke => &paint.strokes.get(i)?.brush,
                    };
                    Some(doc.resolve_brush(at, b).into_owned())
                });
                let rgb = |c: &mastik_core::peniko::Color| {
                    let [r, g, b, _] = c.to_rgba8().to_u8_array();
                    [r, g, b]
                };
                let alpha_only = match (&committed, &brush) {
                    (Some(Brush::Solid(was)), Brush::Solid(now)) => rgb(was) == rgb(now),
                    _ => false,
                };
                mastik_core::build::edit_brush_at_all(doc, ids, target, i, |drawn| match drawn {
                    Brush::Solid(c) if alpha_only => {
                        let Brush::Solid(now) = &brush else {
                            unreachable!()
                        };
                        Brush::Solid(c.with_alpha(now.components[3]))
                    }
                    _ => brush.clone(),
                })
            }
            PaintSlot::SelectionAll(target) => self.edit_paints_all(target, |_| brush.clone()),
            // Recolour by colour: every use of the key. A non-solid brush is
            // dropped, not flattened.
            PaintSlot::GroupColor(key) => match &brush {
                Brush::Solid(to) => mastik_core::build::recolor(
                    &self.session.doc,
                    &self.group_color_scope(),
                    key_color(key),
                    *to,
                ),
                _ => Transaction(Vec::new()),
            },
            // The same edit by value: `from` is read from the committed place, since
            // mid-drag the preview already holds the new brush.
            PaintSlot::GroupGradient(at) => {
                match mastik_core::build::paint_at(&self.session.doc, at)
                    .as_ref()
                    .and_then(mastik_core::BrushSource::literal)
                {
                    Some(from) => mastik_core::build::repaint(
                        &self.session.doc,
                        &self.group_color_scope(),
                        from,
                        &brush,
                    ),
                    None => Transaction(Vec::new()),
                }
            }
            // Diverted to `write_char_slot` by every slot verb before this; empty
            // rather than `unreachable!`, so being wrong is not a panic.
            PaintSlot::TextDecoration(_) | PaintSlot::TextColor => Transaction(Vec::new()),
            // Opaque (`PaintSlot::takes_alpha`), on every selected guide.
            PaintSlot::Guide => match paint::stops_of(&brush).first() {
                Some((_, colour)) => Transaction(
                    self.session
                        .selection
                        .guides()
                        .iter()
                        .map(|id| Operation::SetGuideColor {
                            id: *id,
                            color: Some(colour.with_alpha(1.0)),
                        })
                        .collect(),
                ),
                None => Transaction(Vec::new()),
            },
            // A shadow's colour or one of a noise's, alpha included, on every selected
            // layer's own list. A subject whose entry `i` has no such colour is skipped:
            // the detached picker can outlive the card's agreement and must change one
            // colour, not copy the stack.
            PaintSlot::Effect(i, end) => match paint::stops_of(&brush).first() {
                Some((_, colour)) => {
                    // The anchor through `display_node`, so a live preview is what
                    // the picker edits; other subjects committed.
                    let anchor_ok = self
                        .session
                        .display_node(id)
                        .and_then(|n| n.effects().get(i).map(|e| e.kind.clone()))
                        .is_some_and(|k| paint::effect_colour(&k, end).is_some());
                    // Retyped or removed under the picker, which `slot_brush`
                    // closes next frame; write nothing meanwhile.
                    if !anchor_ok {
                        return Transaction(Vec::new());
                    }
                    let subjects = self.session.selection.ids().to_vec();
                    Transaction(
                        subjects
                            .iter()
                            .filter_map(|s| {
                                let mut effects = if *s == id {
                                    self.session.display_node(*s)?.effects().to_vec()
                                } else {
                                    self.session.doc.get(*s)?.effects().to_vec()
                                };
                                let kind = &mut effects.get_mut(i)?.kind;
                                if !paint::set_effect_colour(kind, end, *colour) {
                                    return None;
                                }
                                Some(Operation::SetEffects { id: *s, effects })
                            })
                            .collect(),
                    )
                }
                None => Transaction(Vec::new()),
            },
            // A grid's colour (alpha is the wash's strength) on row `i` of every selected
            // frame, from the committed document: the override tree cannot carry a grid.
            PaintSlot::Grid(i) => match paint::stops_of(&brush).first() {
                Some((_, colour)) => {
                    let subjects = self.frame_subjects();
                    let ops: Vec<Operation> = subjects
                        .iter()
                        .filter_map(|s| {
                            let mut grids = self.session.doc.get(*s)?.grids().to_vec();
                            grids.get_mut(i)?.color = *colour;
                            Some(Operation::SetLayoutGrids { id: *s, grids })
                        })
                        .collect();
                    Transaction(ops)
                }
                None => Transaction(Vec::new()),
            },
        }
    }
    /// The box a slot's gradient geometry is read and framed on: the layer's own,
    /// the selection's anchor for its shared rows, the first place a Group Colors
    /// gradient is used; 100×100 where no layer gives one.
    pub(crate) fn slot_box(&self, id: NodeId, slot: PaintSlot) -> mastik_core::kurbo::Size {
        let at = match slot {
            PaintSlot::Selection(..) | PaintSlot::SelectionAll(_) => self.selection_paint_anchor(),
            PaintSlot::GroupGradient(at) => Some(at.node),
            _ => Some(id),
        };
        at.and_then(|at| self.local_box(at))
            .unwrap_or(mastik_core::kurbo::Size::new(100.0, 100.0))
    }
    /// Turn a slot's paint into kind `to`, as one undo step. `converted` is the
    /// picker's conversion on its own box; a selection's slots and a Group Colors
    /// gradient instead convert each paint on its layer's own box, as a gradient's
    /// geometry is framed on the box it fills.
    pub(crate) fn convert_slot(
        &mut self,
        id: NodeId,
        slot: PaintSlot,
        to: paint::PaintKind,
        converted: Brush,
    ) {
        let doc = &self.session.doc;
        let targets = || mastik_core::build::paint_targets(doc, self.session.selection.ids());
        // The layers reached, and which list, index and (by value) brush is turned.
        let (nodes, target, index, from) = match slot {
            PaintSlot::Selection(target, i) => (targets(), Some(target), Some(i), None),
            PaintSlot::SelectionAll(target) => (targets(), Some(target), None, None),
            // Every use of the gradient, as `build::repaint` finds them.
            PaintSlot::GroupGradient(at) => {
                let Some(from) =
                    mastik_core::build::paint_at(doc, at).and_then(|b| b.literal().cloned())
                else {
                    return;
                };
                let scope = self.group_color_scope();
                (
                    mastik_core::build::writable_nodes(doc, &scope),
                    None,
                    None,
                    Some(from),
                )
            }
            _ => return self.write_slot(id, slot, converted),
        };
        let wanted = |t: PaintTarget, k: usize, b: &mastik_core::BrushSource| {
            target.is_none_or(|w| w == t)
                && index.is_none_or(|i| i == k)
                && from.as_ref().is_none_or(|f| b.literal() == Some(f))
        };
        let mut ops = Vec::new();
        for at in nodes {
            let Some(node) = doc.get(at) else { continue };
            let size = self
                .local_box(at)
                .unwrap_or(mastik_core::kurbo::Size::new(100.0, 100.0));
            let each = |b: &mastik_core::BrushSource| {
                let drawn = doc.resolve_brush(at, b).into_owned();
                let next = self.stored_on_box(at, b, paint::convert(&drawn, to, size));
                mastik_core::build::edited_brush(doc, at, b, |_| next.clone())
            };
            let mut fills = node.paint().fills.clone();
            for (k, f) in fills.iter_mut().enumerate() {
                if wanted(PaintTarget::Fill, k, &f.brush) {
                    f.brush = each(&f.brush);
                }
            }
            if fills != node.paint().fills {
                ops.push(Operation::SetFills { id: at, fills });
            }
            let mut strokes = node.paint().strokes.clone();
            for (k, s) in strokes.iter_mut().enumerate() {
                if wanted(PaintTarget::Stroke, k, &s.brush) {
                    s.brush = each(&s.brush);
                }
            }
            if strokes != node.paint().strokes {
                ops.push(Operation::SetStrokes { id: at, strokes });
            }
        }
        self.name_slot_step(id, slot);
        self.commit_edit(Transaction(ops));
        self.retarget_after(slot, &converted);
    }
    /// Commit a slot edit as one undo step. For discrete choices (a kind tab, a
    /// swatch); drags go through [`Self::valve_slot`].
    pub(crate) fn write_slot(&mut self, id: NodeId, slot: PaintSlot, brush: Brush) {
        if let Some(cs) = slot.char_scoped() {
            self.write_char_slot(id, cs, &brush, paint::CharWrite::Commit);
            return;
        }
        if let Some(p) = slot.pref_scoped() {
            self.write_pref_colour(p, &brush);
            return;
        }
        // Cloned: the retarget below reads the brush after the commit.
        let tx = self.slot_transaction(id, slot, brush.clone());
        self.name_slot_step(id, slot);
        self.commit_edit(tx);
        // The grid preview buffer ends with the commit, as `edit_valve` drops it
        // for a drag.
        self.in_flight.grid_paint = None;
        self.in_flight.backdrop_paint = None;
        self.retarget_after(slot, &brush);
    }
    /// [`Self::write_slot`] for one key step: consecutive steps of `verb` fold into
    /// one undo step, as a nudge's do, a per-character slot's included.
    pub(crate) fn write_slot_step(
        &mut self,
        id: NodeId,
        slot: PaintSlot,
        brush: Brush,
        verb: &'static str,
    ) {
        if let Some(cs) = slot.char_scoped() {
            self.write_char_slot(id, cs, &brush, paint::CharWrite::Step(verb));
            return;
        }
        if let Some(p) = slot.pref_scoped() {
            self.write_pref_colour(p, &brush);
            return;
        }
        let tx = self.slot_transaction(id, slot, brush.clone());
        self.name_slot_step(id, slot);
        self.note_edit(None, &tx);
        self.session.commit_run(tx, verb);
        self.in_flight.grid_paint = None;
        self.in_flight.backdrop_paint = None;
        self.retarget_after(slot, &brush);
    }
    /// Show a slot edit without committing it — the third slot verb, for the frames a
    /// pointer is **down** on a colour control but has not yet travelled far enough
    /// for egui to call it a drag. Returns whether it had anything to preview.
    pub(crate) fn preview_slot(&mut self, id: NodeId, slot: PaintSlot, brush: Brush) -> bool {
        if let Some(cs) = slot.char_scoped() {
            return self.write_char_slot(id, cs, &brush, paint::CharWrite::Preview);
        }
        // The draft is a preview already: nothing is saved until *Save changes*.
        if let Some(p) = slot.pref_scoped() {
            self.arm_pref_colour_scrub(p);
            return self.write_pref_colour(p, &brush);
        }
        let tx = self.slot_transaction(id, slot, brush);
        self.session.set_preview(&tx);
        // Guides, variable cells, grids and overlay shades have no render
        // override, so each has its own preview fork, as in `edit_valve`.
        self.preview_guide(&tx);
        self.preview_var_cell(&tx);
        self.preview_grid(&tx);
        self.preview_backdrop(&tx);
        // The answer, not `true`: `picker::pointer_slot` falls through to the
        // valve on a refused write, rather than arming the chrome retreat.
        !tx.0.is_empty()
    }
    /// Snapshot Settings colour `p` as the pointer gesture writing it begins, once:
    /// what a right-click cancel puts back (`InFlight::pref_colour_scrub`). The
    /// release clears it (`MastikApp::end_released_gestures`).
    fn arm_pref_colour_scrub(&mut self, p: paint::PrefColour) {
        if self.in_flight.pref_colour_scrub.is_none()
            && let Some(colour) = self.pref_colour(p)
        {
            self.in_flight.pref_colour_scrub = Some((p, colour));
        }
    }
    /// Preview a slot edit while a control is dragged, commit once on release.
    /// Whether it committed this frame; for a character slot, whether the gesture
    /// ended, its session deciding the commit.
    pub(crate) fn valve_slot(
        &mut self,
        resp: &egui::Response,
        id: NodeId,
        slot: PaintSlot,
        brush: Brush,
    ) -> bool {
        self.valve_slot_by(resp, id, slot, brush, ui::valve)
    }

    /// [`Self::valve_slot`] for a control whose press is already a value (a plane,
    /// a strip): held down on it counts as moved ([`ui::valve_pressed`]).
    pub(crate) fn valve_slot_pressed(
        &mut self,
        resp: &egui::Response,
        id: NodeId,
        slot: PaintSlot,
        brush: Brush,
    ) -> bool {
        self.valve_slot_by(resp, id, slot, brush, ui::valve_pressed)
    }

    /// [`Self::valve_slot`], reading the valve's latch with `read`.
    fn valve_slot_by(
        &mut self,
        resp: &egui::Response,
        id: NodeId,
        slot: PaintSlot,
        brush: Brush,
        read: fn(&egui::Response) -> ui::Valve,
    ) -> bool {
        // A character attribute has its own valve: a live editing session is the
        // preview and commits at its end (§9.3).
        if let Some(cs) = slot.char_scoped() {
            self.write_char_slot(id, cs, &brush, paint::CharWrite::Valve(resp));
            return resp.drag_stopped() || ui::defocus_commits(resp);
        }
        // Only while the control is engaged or has just changed, as `edit_valve` previews:
        // the picker calls the valve every frame, and an idle control's brush is the
        // colour from before this frame's pick on another control.
        if let Some(p) = slot.pref_scoped() {
            if resp.dragged() {
                self.arm_pref_colour_scrub(p);
            }
            if ui::engaged(resp) || resp.changed() {
                self.write_pref_colour(p, &brush);
            }
            return resp.drag_stopped() || ui::defocus_commits(resp);
        }
        let tx = self.slot_transaction(id, slot, brush.clone());
        self.name_slot_step(id, slot);
        // Asked of the valve, not predicted from the response: a prediction would
        // retarget on every keystroke of a typed colour.
        let committing = self.edit_valve_as(resp, read(resp), tx);
        // An idle frame's name must not wait for some other commit to take it.
        self.session.forget_step_name();
        // A Group Colors row is keyed by the colour it replaces; once that commits,
        // the row and its picker move onto the new colour or the picker would close.
        if committing {
            self.retarget_after(slot, &brush);
        }
        committing
    }

    /// Name the next step after the card `slot` belongs to, unless the door that got
    /// here already named it. `id` is the slot's node: a chart's named mark is
    /// called what that chart calls it (a node, a slice, a group).
    pub(crate) fn name_slot_step(&mut self, id: NodeId, slot: PaintSlot) {
        if self.session.has_step_name() {
            return;
        }
        let (label, glyph) = match slot {
            // A duotone end is the image fill's own edit, as its sliders are.
            PaintSlot::Fill(_)
            | PaintSlot::Duotone(..)
            | PaintSlot::Selection(PaintTarget::Fill, _)
            | PaintSlot::SelectionAll(PaintTarget::Fill) => ("Fill", icon::PAINT_BUCKET),
            PaintSlot::Stroke(_)
            | PaintSlot::Selection(PaintTarget::Stroke, _)
            | PaintSlot::SelectionAll(PaintTarget::Stroke) => ("Stroke", icon::STROKE),
            PaintSlot::Canvas => ("Canvas colour", icon::PAINT_BUCKET),
            PaintSlot::Guide => ("Guide colour", icon::RULER),
            // Never committed: a Settings colour is staged in the form's draft.
            PaintSlot::Pref(_) => return,
            PaintSlot::TextDecoration(paint::DecorationSide::Underline) => {
                ("Underline colour", icon::TEXT_UNDERLINE)
            }
            PaintSlot::TextDecoration(paint::DecorationSide::Strikethrough) => {
                ("Strikethrough colour", icon::TEXT_STRIKETHROUGH)
            }
            PaintSlot::TextColor => ("Text colour", icon::TEXT_T),
            PaintSlot::GroupColor(_) | PaintSlot::GroupGradient(_) => {
                ("Group colors", icon::PALETTE)
            }
            PaintSlot::Effect(i, _) => {
                let glyph = (self.session.selection.ids().first())
                    .and_then(|id| self.session.display_node(*id))
                    .and_then(|n| n.effects().get(i).map(|e| effect_glyph(&e.kind)));
                ("Effects", glyph.unwrap_or(icon::DROP_HALF_BOTTOM))
            }
            PaintSlot::Grid(_) => ("Layout grid", icon::COLUMNS),
            PaintSlot::VarCell(..) => ("Variable", icon::BRACKETS_CURLY),
            PaintSlot::Chart(paint::ChartColour::Series(_)) => ("Series colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Node(_)) => {
                let label = (self.session.chart_drawn(id))
                    .and_then(crate::panels::chart::named_mark_noun)
                    .map_or("Node colour", |(_, step)| step);
                (label, icon::CHART)
            }
            PaintSlot::Chart(paint::ChartColour::Ink) => ("Chart text colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Axis(_)) => ("Chart axis colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Grid(_)) => ("Chart gridline colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Neutral) => ("Neutral flow colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Track) => ("Track colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Plot) => ("Plot background", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Stroke) => ("Mark stroke colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Muted) => ("Muted colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Stem) => ("Stem colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Step(step)) => (
                match step {
                    mastik_core::chart::Step::Increase => "Increase colour",
                    mastik_core::chart::Step::Decrease => "Decrease colour",
                    mastik_core::chart::Step::Total => "Total colour",
                },
                icon::CHART,
            ),
            PaintSlot::Chart(paint::ChartColour::BelowZero) => ("Below-zero colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Reference(_)) => ("Reference colour", icon::CHART),
            PaintSlot::Chart(paint::ChartColour::Role(r)) => {
                (crate::panels::chart::ROLE_STEPS[r as usize].1, icon::CHART)
            }
            PaintSlot::Backdrop(_) => ("Overlay", icon::OVERLAY_OPEN),
        };
        self.session.name_step(label, glyph);
    }
    /// Follow the picker onto whatever the edit just turned its slot into, so the
    /// click (`write_slot`) and the drag (`valve_slot`) cannot disagree.
    ///
    /// A `GroupColor` key is the colour, so changing it renames the row; a
    /// `SelectionAll` slot stands for disagreement, so agreement deletes it.
    fn retarget_after(&mut self, slot: PaintSlot, brush: &Brush) {
        if let (PaintSlot::GroupColor(key), Brush::Solid(c)) = (slot, brush) {
            let next = c.to_rgba8().to_u8_array();
            if next != key {
                self.retarget_group_color(key, next);
            }
        }
        if let PaintSlot::SelectionAll(target) = slot {
            self.retarget_mixed_paint(target);
        }
    }
    /// Follow the picker off the mixed row and onto row 0 of the list that
    /// replaced it.
    pub(in crate::panels) fn retarget_mixed_paint(&mut self, target: PaintTarget) {
        let shown = match target {
            PaintTarget::Fill => self.fills_shown(PaintScope::Selection).is_mixed(),
            PaintTarget::Stroke => self.strokes_shown(PaintScope::Selection).is_mixed(),
        };
        let rows = match target {
            PaintTarget::Fill => self.fills_in_scope(PaintScope::Selection).len(),
            PaintTarget::Stroke => self.strokes_in_scope(PaintScope::Selection).len(),
        };
        // Still mixed: the slot is right. No rows: `slot_brush` closes it.
        if shown || rows == 0 {
            return;
        }
        let from = PaintSlot::SelectionAll(target);
        let to = PaintSlot::Selection(target, 0);
        if let Some(p) = &mut self.doc_now.picker
            && p.slot == from
        {
            p.slot = to;
        }
        if let Some((_, slot, _)) = &mut self.doc_now.paint_hex
            && *slot == from
        {
            *slot = to;
        }
    }
    /// Follow a Group Colors row from the colour it was to the colour it is.
    fn retarget_group_color(&mut self, from: [u8; 4], to: [u8; 4]) {
        if let Some(p) = &mut self.doc_now.picker
            && p.slot == PaintSlot::GroupColor(from)
        {
            p.slot = PaintSlot::GroupColor(to);
        }
        if let Some((_, slot, _)) = &mut self.doc_now.paint_hex
            && *slot == PaintSlot::GroupColor(from)
        {
            *slot = PaintSlot::GroupColor(to);
        }
    }
}
