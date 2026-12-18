//! A transaction absorbed into a preview: each operation patched onto the node
//! it names, a ghost for added artwork, and the booleans the patches reshape.

use super::*;

impl RenderOverrides {
    /// Re-derive the outline of every boolean above something this preview moves.
    ///
    /// `Resolved`'s cache refreshes only on commit, so without this a boolean lags
    /// its own operands until release. Runs once per preview build, deepest first,
    /// so a nested boolean is evaluated before the parent that reads it.
    ///
    /// Three kinds of seed: a node this preview gives a new place, shape or
    /// visibility reshapes every boolean above it; a ghost reshapes the boolean
    /// it is parented *to* (its seed is its parent itself); and a reordered
    /// parent, since a `Subtract` reads its base off the first operand. Seeded
    /// from the overrides themselves, not from what they move: the layers under a
    /// moved one keep their outlines relative to it, so a boolean inside a
    /// dragged group is not evaluated again, and a visibility no move reports
    /// still reaches the boolean it hides an operand of.
    pub(super) fn reevaluate_booleans(&mut self, doc: &Document, res: &Resolved) {
        let mut affected: Vec<(usize, NodeId)> = Vec::new();
        let seeds = self
            .nodes
            .iter()
            .filter(|(_, o)| {
                o.transform.is_some()
                    || o.kind.is_some()
                    || o.visible.is_some()
                    || o.insets.is_some()
                    || o.item.is_some()
                    || o.frame.is_some()
                    || o.stretch.is_some()
            })
            .filter_map(|(id, _)| doc.get(*id).and_then(|n| n.parent()))
            .chain(self.ghosts.iter().map(|g| g.parent))
            .chain(self.order.keys().copied());
        // Depth from the root, taken per node, not the distance walked from a seed:
        // the latter is not comparable between seeds. Evaluated outermost-first, the
        // `nested:` closure would silently fall through to `Resolved`'s committed
        // cache, a plausible path from before the gesture.
        fn depth_from_root(doc: &Document, id: NodeId) -> usize {
            doc.ancestors(id).count()
        }
        for seed in seeds {
            for c in doc.self_and_ancestors(seed) {
                if matches!(doc.get(c).map(|n| n.kind()), Some(NodeKind::Boolean { .. }))
                    && !affected.iter().any(|(_, id)| *id == c)
                {
                    affected.push((depth_from_root(doc, c), c));
                }
            }
        }
        if affected.is_empty() {
            return;
        }
        // Deepest first: a nested boolean's result is an operand of its parent's.
        affected.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
        for (_, id) in affected {
            let Some(op) = doc.get(id).and_then(|n| match n.kind() {
                NodeKind::Boolean { op } => Some(*op),
                _ => None,
            }) else {
                continue;
            };
            let path = mastik_core::boolean::evaluate_node(
                id,
                op,
                &mastik_core::boolean::Operands {
                    local_of: &|c| self.transform_of(doc, res, c),
                    // The overridden kind, not the committed one: a resize is partly
                    // new geometry.
                    kind_of: &|c| self.drawn_kind(doc, res, c),
                    // This preview's order plus its ghosts: it cannot reparent or
                    // delete, but it can reorder and add. See [`Self::operand_children`].
                    children_of: &|c| self.operand_children(doc, c),
                    visible_of: &|c| self.operand_visible(doc, c),
                    // The pending result, then a ghost's own, else the committed cache.
                    nested: &|c| {
                        self.boolean
                            .get(&c)
                            .cloned()
                            .or_else(|| self.ghost(c).and_then(|g| g.path.clone()))
                            .or_else(|| res.boolean_path(c).cloned())
                    },
                },
            );
            match path {
                Some(path) => {
                    self.boolean.insert(id, path);
                }
                // An operation whose result has become empty mid-drag: recorded as
                // such, so the walk draws nothing rather than the last good shape.
                None => {
                    self.boolean.insert(id, kurbo::BezPath::new());
                }
            }
        }
    }

    /// The outline to draw a `Boolean` with during this preview, if the gesture
    /// changed it.
    pub fn boolean_path(&self, id: NodeId) -> Option<&kurbo::BezPath> {
        self.boolean.get(&id)
    }

    /// Patch one field of a text node's kind as a render override, re-measuring
    /// it. `None` — so the whole preview is declined — when the target is not a
    /// text node, because there is nothing honest to show for it.
    fn patch_text(
        &mut self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
        patch: impl FnOnce(&mut NodeKind),
    ) -> Option<()> {
        let mut kind = self.current_kind(doc, id)?;
        if !matches!(kind, NodeKind::Text { .. }) {
            return None;
        }
        patch(&mut kind);
        // A bound family or type number written its literal draws its variable, as
        // the commit leaves it (`build::keep_text_bindings`). Not the content: an
        // empty one written is a text emptied, and detaches.
        if let Some(n) = doc.get(id)
            && let (
                NodeKind::Text {
                    style, paragraph, ..
                },
                NodeKind::Text {
                    style: literal,
                    paragraph: literal_para,
                    ..
                },
            ) = (&kind, n.kind())
        {
            let mut kept = n.text_vars();
            kept[mastik_core::variable::TEXT_CONTENT] = None;
            for (k, v) in kept.iter_mut().enumerate() {
                let written = (&**style, paragraph);
                if !mastik_core::variable::text_slot_eq(k, written, (&**literal, literal_para)) {
                    *v = None;
                }
            }
            if kept.iter().any(Option::is_some) {
                kind = doc.text_drawn_in(doc.variables(), id, &kind, kept);
            }
        }
        self.set_kind(doc, res, id, kind);
        self.moved.insert(id);
        Some(())
    }

    pub(super) fn absorb(&mut self, doc: &Document, res: &Resolved, op: &Operation) -> Option<()> {
        match op {
            // Ghosts first, here and in every other setter: `insert_subtrees` follows
            // its `InsertSubtree` with a `SetTransform` about a node the document has
            // never seen, which `entry` would key to an absent node and the walk drop.
            Operation::SetTransform { id, transform } => match self.ghost_mut(*id) {
                Some(g) => g.transform = *transform,
                None => {
                    self.entry(*id).transform = Some(*transform);
                    self.mark_moved(doc, *id);
                }
            },
            Operation::SetGeometry { id, geometry } => {
                let base = self.current_kind(doc, *id)?;
                let mut patched = geometry.applied_to(&base)?;
                // Any geometry write on a layer with bound corners draws the ones
                // the commit keeps at their variables (`build::kept_corner_vars`).
                if let Some(corner_radii) = patched.corner_radii()
                    && doc
                        .get(*id)
                        .is_some_and(|n| n.corner_vars().iter().any(Option::is_some))
                {
                    let w = [
                        corner_radii.top_left,
                        corner_radii.top_right,
                        corner_radii.bottom_right,
                        corner_radii.bottom_left,
                    ];
                    let kept = mastik_core::build::kept_corner_vars(doc, *id, w);
                    patched.set_corner_radii(doc.corners_drawn_in(
                        doc.variables(),
                        *id,
                        corner_radii,
                        kept,
                    ));
                }
                // A bound width or height is drawn where the commit puts it
                // (`build::kept_size_vars`): an axis written what it draws keeps its
                // variable's number, one written past it the written size.
                if let Some(written) = patched.box_size()
                    && doc
                        .get(*id)
                        .is_some_and(|n| n.size_vars().iter().any(Option::is_some))
                {
                    let kept = mastik_core::build::kept_size_vars(doc, Some(res), *id, written);
                    patched = doc.size_drawn_in(doc.variables(), *id, &patched, kept);
                }
                let width = patched.box_size().map(|s| s.width);
                self.set_kind(doc, res, *id, patched);
                // A top-level frame dragged across a breakpoint draws what it holds
                // in the mode its new width picks — itself too, all but its size,
                // which the arm above has drawn already.
                if let (Some(w), Some(now)) = (width, doc.width_pick(*id)) {
                    let t = doc.variables().with_width(*id, w);
                    if doc.width_pick_in(&t, *id) != Some(now) {
                        let mut reading = Vec::new();
                        let mut stack = vec![*id];
                        while let Some(at) = stack.pop() {
                            let Some(n) = doc.get(at) else { continue };
                            if n.reads_variables() {
                                reading.push(at);
                            }
                            stack.extend(n.children().iter().copied());
                        }
                        self.redraw_reading(doc, res, &t, reading, Some(*id));
                    }
                }
                // So does a frame with width queries — a main resized previews the
                // mode its contents land in; its own fields read the mode around
                // it, so only what is inside redraws.
                if let Some(w) = width
                    && let Some(n) = doc.get(*id).filter(|n| !n.queries().is_empty())
                {
                    let t = doc.variables().with_width(*id, w);
                    let moved = n
                        .queries()
                        .iter()
                        .any(|q| doc.query_pick_in(&t, *id, q) != doc.query_pick(*id, q));
                    if moved {
                        let mut reading = Vec::new();
                        let mut stack: Vec<NodeId> = n.children().to_vec();
                        while let Some(at) = stack.pop() {
                            let Some(c) = doc.get(at) else { continue };
                            if c.reads_variables() {
                                reading.push(at);
                            }
                            stack.extend(c.children().iter().copied());
                        }
                        self.redraw_reading(doc, res, &t, reading, None);
                    }
                }
                // Only the node's own painted area moves, not its children's frame.
                self.moved.insert(*id);
            }
            // Recorded, not drawn: `relayout` turns the insets into a transform and a
            // kind once every op is in. A ghost carries none (`build::keep_insets`).
            Operation::SetInsets { id, insets } => {
                if self.ghost(*id).is_none() {
                    self.entry(*id).insets = Some(*insets);
                    self.mark_moved(doc, *id);
                }
            }
            // Recorded, not drawn, `SetInsets`' way: the flex relayout turns it into
            // placements. The commit's own validity checks run here too (`SetOpacity`'s
            // rule), asked against the document's value as `op_set_display` asks it.
            Operation::SetDisplay { id, display } => {
                let was = doc.get(*id).and_then(|n| n.display());
                if display
                    .as_ref()
                    .is_some_and(|d| !d.is_finite() || !d.is_valid_over(was))
                {
                    return None;
                }
                // Stored resolved, as `PreviewView` answers an override's layout as it
                // is. Resolved with the bindings the commit will keep
                // (`build::kept_spacing_vars`), unless an earlier `SetSpacingVars` in
                // the preview set them, which `keep_spacing_bindings` leaves alone.
                if self.ghost(*id).is_none() {
                    let pending = self.get(*id).and_then(|o| o.spacing_vars);
                    let drawn = display.as_ref().map(|d| {
                        // Its direction and wrap where `keep_flow_bindings` puts them.
                        let d = &mastik_core::build::kept_flow(doc, *id, d);
                        let vars = pending
                            .unwrap_or_else(|| mastik_core::build::kept_spacing_vars(doc, *id, d));
                        doc.spacing_drawn_in(doc.variables(), *id, d, vars)
                    });
                    self.entry(*id).display = Some(drawn);
                    self.mark_moved(doc, *id);
                }
            }
            // A gap's or padding's binding previews as the numbers it will lay out at,
            // over the layout earlier ops left (else the document's); a slot `vars`
            // leaves unbound keeps what that holds.
            Operation::SetSpacingVars { id, vars } => {
                let pending = self.get(*id).and_then(|o| o.display.clone()).flatten();
                let base = pending
                    .or_else(|| doc.resolved_display(*id).map(std::borrow::Cow::into_owned))?;
                if self.ghost(*id).is_none() {
                    let drawn = doc.spacing_drawn_in(doc.variables(), *id, &base, *vars);
                    self.entry(*id).display = Some(Some(drawn));
                    self.entry(*id).spacing_vars = Some(*vars);
                    self.mark_moved(doc, *id);
                }
            }
            Operation::SetLayoutItem { id, item } => {
                if let Some(was) = doc.get(*id).map(|n| *n.item())
                    && (!item.is_finite() || !item.is_valid_over(&was))
                {
                    return None;
                }
                if self.ghost(*id).is_none() {
                    // Its bound limits where the commit will leave them.
                    self.entry(*id).item = Some(mastik_core::build::kept_limits(doc, *id, *item));
                    self.mark_moved(doc, *id);
                }
            }
            // The text ops patch a field of the node's `Text` kind and re-measure, so
            // they share `patch_text`; rebuilding the kind by hand is how a new field
            // ends up preserved by some and reset by others.
            Operation::SetText {
                id,
                content,
                spans,
                para_spans,
            } => self.patch_text(doc, res, *id, |k| {
                if let NodeKind::Text {
                    content: c,
                    spans: sp,
                    para_spans: psp,
                    ..
                } = k
                {
                    *c = content.clone();
                    *sp = spans.clone();
                    *psp = para_spans.clone();
                }
            })?,
            // Both halves of `Document::op_set_text_style`: the given list where the op
            // carries one, the re-statement where it does not (§15 D163). Not for the
            // pixels but for the model, which the Type panel reads back through
            // `display_node`.
            Operation::SetTextStyle { id, style, spans } => {
                self.patch_text(doc, res, *id, |k| {
                    if let NodeKind::Text {
                        style: s,
                        spans: sp,
                        ..
                    } = k
                    {
                        **s = style.clone();
                        *sp = match spans {
                            Some(given) => given.clone(),
                            None => sp.restated(s),
                        };
                    }
                })?
            }
            Operation::SetTextSpans { id, spans } => self.patch_text(doc, res, *id, |k| {
                if let NodeKind::Text { spans: sp, .. } = k {
                    *sp = spans.clone();
                }
            })?,
            Operation::SetParagraphStyle {
                id,
                paragraph,
                spans,
            } => self.patch_text(doc, res, *id, |k| {
                if let NodeKind::Text {
                    paragraph: p,
                    para_spans: sp,
                    ..
                } = k
                {
                    *p = paragraph.clone();
                    *sp = match spans {
                        Some(given) => given.clone(),
                        None => sp.restated(p),
                    };
                }
            })?,
            Operation::SetParagraphSpans { id, spans } => self.patch_text(doc, res, *id, |k| {
                if let NodeKind::Text { para_spans: sp, .. } = k {
                    *sp = spans.clone();
                }
            })?,
            Operation::SetBlockStyle { id, block } => self.patch_text(doc, res, *id, |k| {
                if let NodeKind::Text { block: b, .. } = k {
                    *b = *block;
                }
            })?,
            Operation::SetOpacity { id, opacity } => {
                // Checked here too, so a preview never shows an edit the commit rejects.
                if !build::valid_opacity(*opacity) {
                    return None;
                }
                match self.ghost_mut(*id) {
                    Some(g) => g.opacity = *opacity,
                    None => self.entry(*id).opacity = Some(*opacity),
                }
            }
            Operation::SetBlend { id, blend } => match self.ghost_mut(*id) {
                Some(g) if blend.allowed_on(&g.kind) => g.blend = *blend,
                Some(_) => return None,
                None => {
                    if !blend.allowed_on(doc.get(*id)?.kind()) {
                        return None;
                    }
                    self.entry(*id).blend = Some(*blend);
                }
            },
            Operation::SetVisible { id, visible } => match self.ghost_mut(*id) {
                Some(g) => g.visible = *visible,
                None => self.entry(*id).visible = Some(*visible),
            },
            // A visibility's binding previews as the bound variable's value in the
            // mode in force; unbound, the literal earlier ops left, else the document's.
            Operation::SetVisibleVar { id, var } => {
                if self.ghost(*id).is_none() {
                    let shown = match var {
                        Some(v) => match doc.resolve_var(*id, *v) {
                            Some(mastik_core::Value::Boolean(b)) => b,
                            _ => return None,
                        },
                        None => self
                            .get(*id)
                            .and_then(|o| o.visible)
                            .or_else(|| doc.get(*id).map(|n| n.visible()))?,
                    };
                    self.entry(*id).visible = Some(shown);
                }
            }
            // An opacity's binding previews as it will draw: `SetVisibleVar`'s rule.
            Operation::SetOpacityVar { id, var } => {
                let literal = match self.ghost(*id) {
                    Some(g) => g.opacity,
                    None => self
                        .get(*id)
                        .and_then(|o| o.opacity)
                        .or_else(|| doc.get(*id).map(|n| n.opacity()))?,
                };
                let drawn = doc.opacity_drawn_in(doc.variables(), *id, literal, *var);
                match self.ghost_mut(*id) {
                    Some(g) => g.opacity = drawn,
                    None => self.entry(*id).opacity = Some(drawn),
                }
            }
            Operation::SetFills { id, fills } => {
                let mut paint = self.current_paint(doc, *id)?;
                paint.fills = fills.clone();
                self.set_paint(*id, paint);
            }
            Operation::SetStrokes { id, strokes } => {
                let mut paint = self.current_paint(doc, *id)?;
                // As the commit will keep it (`build::kept_stroke_widths`): a bound
                // width the write leaves bound stays bound, any other detached.
                paint.strokes = build::kept_stroke_widths(doc, *id, strokes.clone());
                self.set_paint(*id, paint);
                // A stroke's reach is part of the ink the cull tests (`SetEffects`' reason).
                self.mark_moved(doc, *id);
            }
            // Every number in an effect popover is scrubbable, so it needs a live
            // preview; a shadow reaches outside its node, so the node is marked moved
            // (its cached bounds no longer cover its ink). Kept as the commit keeps it
            // (`build::kept_effect_vars`): a bound number the write leaves bound stays
            // bound, any other is detached.
            Operation::SetEffects { id, effects } => match self.ghost_mut(*id) {
                Some(g) => g.effects = effects.clone(),
                None => {
                    self.entry(*id).effects =
                        Some(build::kept_effect_vars(doc, *id, effects.clone()));
                    self.mark_moved(doc, *id);
                }
            },
            // A shape tool dragging out a brand-new leaf: a childless ghost is exact.
            Operation::CreateNode {
                id,
                parent,
                index,
                kind,
                transform,
                ..
            } => {
                let parent_kind = doc.get(*parent)?.kind();
                if doc.contains(*id) || !build::can_parent(parent_kind, kind) {
                    return None;
                }
                // The ancestor half of the rule: a frame's ghost under a mask is a
                // create `apply` will refuse.
                if matches!(kind, NodeKind::Artboard { .. }) && !doc.frame_may_sit_under(*parent)
                {
                    return None;
                }
                self.ghosts.push(Ghost {
                    parent: *parent,
                    index: *index,
                    node: GhostNode::leaf(
                        *id,
                        transform.unwrap_or(Affine::IDENTITY),
                        kind.clone(),
                        shaped(kind),
                    ),
                });
            }
            // A whole subtree being added: the copy an Alt-drag carries. The same
            // checks as `CreateNode`. `index` must be honoured: the copy lands just
            // above its original, and the walk inserts ghosts among the real
            // children by it ([`Self::merged_children`]).
            Operation::InsertSubtree {
                nodes,
                parent,
                index,
            } => {
                let parent_kind = doc.get(*parent)?.kind().clone();
                if nodes.iter().any(|n| doc.contains(n.id())) {
                    return None;
                }
                let node = ghost_subtree(doc, res, nodes)?;
                if !build::can_parent(&parent_kind, &node.kind) {
                    return None;
                }
                // And the ancestor half, above the paste and inside it.
                if frame_barred(nodes, doc.frame_may_sit_under(*parent)) {
                    return None;
                }
                self.ghosts.push(Ghost {
                    parent: *parent,
                    index: *index,
                    node,
                });
            }
            Operation::SetPageGround { id, ground } => {
                self.ground = Some((*id, *ground));
            }
            // A draft flag and the page order are chrome.
            Operation::SetPageDraft { .. }
            | Operation::SetFlows { .. }
            | Operation::SetPagePlay { .. }
            | Operation::MovePage { .. } => {}
            // A page coming or going is structural, as the vault is.
            Operation::AddPage { .. } | Operation::RemovePage { .. } => return None,
            // A link the walk draws once `rebrush` has built its ink.
            Operation::SetBrush { id, brush } => {
                self.links.insert(*id, *brush);
            }
            // Nothing the renderer draws, absorbed as a no-op rather than refused so
            // the rest of the transaction still previews. Guides and layout grids are
            // egui chrome the app previews from its own gesture state, and so is the
            // pivot (it is baked by the gesture that reads it). The app owes that
            // other half: a preview that drops part of its transaction leaves a field
            // unscrubbable (§15 D245).
            Operation::SetName { .. }
            | Operation::SetLocked { .. }
            | Operation::SetProportionsLocked { .. }
            | Operation::SetPivot { .. }
            | Operation::SetExports { .. }
            | Operation::SetReactions { .. }
            | Operation::SetPlay { .. }
            // The design shows the timeline at its design time; the playhead
            // draws through its own layer.
            | Operation::SetTracks { .. }
            | Operation::SetTimeline { .. }
            | Operation::SetClock { .. }
            | Operation::SetFillHiddenInExport { .. }
            | Operation::SetLayoutGrids { .. }
            // Being a main or linked draws nothing (`changes_ink` agrees), nor does a
            // swap (the children its commit rewrites do) or a set's, variant's or
            // component's properties.
            | Operation::SetComponent { .. }
            | Operation::SetLink { .. }
            | Operation::SetSwap { .. }
            | Operation::SetVariantSet { .. }
            | Operation::SetVariant { .. }
            | Operation::SetLineage { .. }
            | Operation::SetProperties { .. }
            | Operation::SetDescription { .. }
            | Operation::SetDocLink { .. }
            | Operation::SetNote { .. }
            | Operation::SetCredit { .. }
            | Operation::SetElement { .. }
            | Operation::SetDetachedFrom { .. }
            | Operation::SetChart { .. }
            | Operation::SetChartParts { .. }
            | Operation::SetList { .. }
            | Operation::SetDataSet { .. }
            | Operation::InsertDataSet { .. }
            | Operation::SetHref { .. }
            | Operation::AddGuide { .. }
            | Operation::RemoveGuide { .. }
            | Operation::SetGuidePosition { .. }
            | Operation::SetGuideColor { .. }
            | Operation::SetGuideScope { .. } => {}
            // The one no-op that does change ink: `RenderOverrides` has no image table
            // to patch, and refusing would also blank the `CreateNode` beside it. A
            // previewed picture is framed by the pixels the painter already holds
            // (`ScenePainter::held_size`). So `changes_ink`'s `false`
            // arm is a subset of `absorb`'s no-ops, pinned by `overrides.rs ·
            // every_no_op_of_absorb_is_a_no_op_and_two_of_them_still_change_ink`.
            Operation::AddImage { .. } | Operation::RemoveImage { .. } => {}
            // A cell's new value previews on everything that reads it. The table has
            // no override, so each reading node is patched with what it draws against
            // the table with this one cell changed (`Variables::with_cell`, the
            // document's `_in` doors), built on its pending paint and kind. One cell
            // per transaction: the paint written is resolved, so a second cell finds
            // literals and moves nothing. A cell or mode not in the table refuses.
            Operation::SetVariableCell { id: var, mode, cell } => {
                let t = doc.variables().with_cell(*var, *mode, cell.clone())?;
                let bound: Vec<NodeId> = doc.bound_nodes().collect();
                self.redraw_reading(doc, res, &t, bound, None);
            }
            // The rest of the table has no override: the walk reads it off the
            // document, so these draw as committed. None is dragged, and absorbing
            // rather than refusing keeps the rest of the transaction previewing.
            Operation::AddVariable { .. }
            | Operation::RemoveVariable { .. }
            | Operation::SetVariableName { .. }
            | Operation::AddMode { .. }
            | Operation::RemoveMode { .. }
            | Operation::SetModeName { .. }
            | Operation::AddCollection { .. }
            | Operation::RemoveCollection { .. }
            | Operation::SetCollectionName { .. }
            | Operation::SetVariable { .. }
            | Operation::SetKitModes { .. } => {}
            // A style draws through the lists it is copied into; the table and a
            // layer's binding draw nothing of themselves. The app's style previews
            // write those lists directly, so these pass through.
            Operation::AddStyle { .. }
            | Operation::RemoveStyle { .. }
            | Operation::SetStyleName { .. }
            | Operation::SetStyleOrigin { .. }
            | Operation::SetStyleValue { .. }
            | Operation::SetFillStyle { .. }
            | Operation::SetStrokeStyle { .. }
            | Operation::SetEffectsStyle { .. }
            | Operation::SetTypeStyle { .. }
            | Operation::SetLayoutStyle { .. }
            | Operation::SetChartStyle { .. } => {}
            // A stored script is never run by the document, so it draws nothing.
            Operation::AddScript { .. }
            | Operation::RemoveScript { .. }
            | Operation::SetScriptName { .. }
            | Operation::SetScriptSource { .. }
            | Operation::SetPlayExport { .. } => {}
            // A corner's binding previews as the radii it will draw: the bound corners
            // are resolved through the document (the mode in force is not previewed)
            // over the literal kind earlier ops left, `vars` being the whole binding.
            Operation::SetCornerVars { id, vars } => {
                let mut kind = self.current_kind(doc, *id)?;
                let mut corner_radii = kind.corner_radii()?;
                let slots = [
                    &mut corner_radii.top_left,
                    &mut corner_radii.top_right,
                    &mut corner_radii.bottom_right,
                    &mut corner_radii.bottom_left,
                ];
                for (slot, var) in slots.into_iter().zip(vars) {
                    if let Some(var) = var {
                        let Some(mastik_core::Value::Number(n)) = doc.resolve_var(*id, *var) else {
                            return None;
                        };
                        *slot = n;
                    }
                }
                kind.set_corner_radii(corner_radii);
                self.set_kind(doc, res, *id, kind);
                self.moved.insert(*id);
            }
            // A width's or height's binding previews as the size it will draw, over
            // the kind earlier ops left; an axis `vars` leaves unbound keeps that.
            Operation::SetSizeVars { id, vars } => {
                let base = self.current_kind(doc, *id)?;
                base.box_size()?;
                let drawn = doc.size_drawn_in(doc.variables(), *id, &base, *vars);
                self.set_kind(doc, res, *id, drawn);
                self.moved.insert(*id);
            }
            // A content's or family's binding previews as the string it will draw, as
            // `SetSizeVars`; the bind verb's `SetText` and `SetTextStyle` come first
            // and leave the fields empty.
            Operation::SetTextVars { id, vars } => {
                let base = self.current_kind(doc, *id)?;
                if !matches!(base, NodeKind::Text { .. }) {
                    return None;
                }
                let drawn = doc.text_drawn_in(doc.variables(), *id, &base, *vars);
                self.set_kind(doc, res, *id, drawn);
                self.moved.insert(*id);
            }
            // A frame's modes change what a whole subtree resolves to, read through
            // the document and `Resolved`, which no override patches; so do the
            // widths that pick them.
            Operation::SetModes { .. }
            | Operation::SetBreakpoints { .. }
            | Operation::SetQueries { .. } => return None,
            // A ghost carries its own: a warp's stand-in for a mask stays a mask,
            // and the walk reads it off the ghost.
            Operation::SetMask { id, mask } if self.ghost(*id).is_some() => {
                self.ghost_mut(*id)?.mask = *mask;
            }
            Operation::SetMaskMode { id, mode } if self.ghost(*id).is_some() => {
                self.ghost_mut(*id)?.mask_mode = *mode;
            }
            Operation::SetMaskInverted { id, inverted } if self.ghost(*id).is_some() => {
                self.ghost_mut(*id)?.mask_inverted = *inverted;
            }
            // A mask changes which *other* nodes the walk clips, and an override
            // patches one node. Nothing sets these on a document node mid-gesture.
            Operation::SetClip { .. }
            | Operation::SetMask { .. }
            | Operation::SetMaskMode { .. }
            | Operation::SetMaskInverted { .. }
            // A fill rule is not structural, but `NodeOverride` has no field for it
            // and nothing scrubs it; if something does, add a field.
            | Operation::SetFillRule { .. } => return None,
            // A reorder is a patch on the parent, read through `children_of`. The
            // index is `Document::apply`'s — into the list with the node taken out —
            // and one it would refuse is refused here.
            Operation::Reorder { id, index } => {
                let parent = doc.get(*id)?.parent()?;
                let mut order = self
                    .order
                    .get(&parent)
                    .cloned()
                    .unwrap_or_else(|| doc.get(parent).map(|p| p.children().to_vec()).unwrap_or_default());
                order.retain(|c| c != id);
                if *index > order.len() {
                    return None;
                }
                order.insert(*index, *id);
                self.order.insert(parent, order);
                // Touched, so `flex_relayout` finds the chain to re-lay.
                self.entry(*id);
            }
            // Structural: no patch can say "somewhere else" or "not there".
            Operation::DeleteNode { .. } | Operation::Reparent { .. } => return None,
            // A vault draws nothing but is a root no gesture builds. Refused rather
            // than filed with the no-ops, whose count is pinned against `changes_ink`'s.
            Operation::OpenVault { .. }
            | Operation::CloseVault { .. }
            | Operation::SetOrigin { .. } => return None,
        }
        Some(())
    }

    pub(super) fn entry(&mut self, id: NodeId) -> &mut NodeOverride {
        self.nodes.entry(id).or_default()
    }

    /// The ghost with `id`, at any depth in any of the forests.
    pub(crate) fn ghost(&self, id: NodeId) -> Option<&GhostNode> {
        self.ghosts.iter().find_map(|g| g.node.find(id))
    }

    fn ghost_mut(&mut self, id: NodeId) -> Option<&mut GhostNode> {
        self.ghosts.iter_mut().find_map(|g| g.node.find_mut(id))
    }

    /// Patch each of `nodes` that reads a variable with what it draws against
    /// table `t` — a previewed cell's, or a previewed width's — built on its
    /// pending paint and kind. `sized` keeps the size its caller has drawn: a
    /// frame dragged across a breakpoint, whose bound size the drag writes.
    fn redraw_reading(
        &mut self,
        doc: &Document,
        res: &Resolved,
        t: &mastik_core::variable::Variables,
        nodes: Vec<NodeId>,
        sized: Option<NodeId>,
    ) {
        for n in nodes {
            if self.ghost(n).is_some() {
                continue;
            }
            let Some(paint) = self.current_paint(doc, n) else {
                continue;
            };
            // A bound stroke width too, which moves the ink, so the cull hears it.
            let widths = paint.strokes.iter().any(|s| s.width_var.is_some());
            let reads = paint.fills.iter().any(|f| f.brush.is_bound())
                || paint.strokes.iter().any(|s| s.brush.is_bound())
                || widths;
            if widths {
                self.mark_moved(doc, n);
            }
            if reads {
                let drawn = doc.resolved_paint_in(t, n, &paint).into_owned();
                self.set_paint(n, drawn);
            }
            if let Some(mut kind) = self.current_kind(doc, n)
                && let Some(corner_radii) = kind.corner_radii()
                && let Some(radii) = doc.resolve_corners_in(t, n, corner_radii)
            {
                kind.set_corner_radii(radii);
                self.set_kind(doc, res, n, kind);
                self.moved.insert(n);
            }
            // A bound width or height the same way, after the corners above,
            // whose kind it starts from; the layout pass lays the chain again.
            if let Some(node) = doc.get(n)
                && sized != Some(n)
                && node.size_vars().iter().any(Option::is_some)
                && let Some(base) = self.current_kind(doc, n)
            {
                let drawn = doc.size_drawn_in(t, n, &base, node.size_vars());
                self.set_kind(doc, res, n, drawn);
                self.mark_moved(doc, n);
            }
            // A bound content or family the same way.
            if let Some(node) = doc.get(n)
                && node.text_vars().iter().any(Option::is_some)
                && let Some(base) = self.current_kind(doc, n)
            {
                let drawn = doc.text_drawn_in(t, n, &base, node.text_vars());
                self.set_kind(doc, res, n, drawn);
                self.mark_moved(doc, n);
            }
            // Bound size limits the same way, stored resolved and unbound: the
            // layout view resolves an override's item again in the committed
            // table, which would undo the preview's numbers.
            if let Some(node) = doc.get(n) {
                let base = self.get(n).and_then(|o| o.item).unwrap_or(*node.item());
                if base.limit_vars.iter().any(Option::is_some) {
                    let mut drawn = doc.limits_drawn_in(t, n, base);
                    drawn.limit_vars = Default::default();
                    self.entry(n).item = Some(drawn);
                    self.mark_moved(doc, n);
                }
            }
            // A bound visibility the same way.
            if doc.get(n).is_some_and(|node| node.visible_var().is_some()) {
                self.entry(n).visible = Some(doc.shown_in(t, n));
            }
            // And an effect's bound numbers; the ink moves, so the cull hears it.
            if let Some(node) = doc.get(n)
                && node
                    .effects()
                    .iter()
                    .any(|e| e.vars.iter().any(Option::is_some))
            {
                let pending = self.get(n).and_then(|o| o.effects.clone());
                let base = pending.unwrap_or_else(|| node.effects().to_vec());
                let drawn = doc.resolved_effects_in(t, n, &base).into_owned();
                self.entry(n).effects = Some(drawn);
                self.mark_moved(doc, n);
            }
            // And a bound opacity.
            if let Some(node) = doc.get(n)
                && node.opacity_var().is_some()
            {
                let drawn = doc.opacity_drawn_in(t, n, node.opacity(), node.opacity_var());
                self.entry(n).opacity = Some(drawn);
            }
            // A bound gap or padding, direction or wrap the same way; the layout
            // pass lays the chain again. The pending layout keeps its flow
            // bindings (`spacing_drawn_in` draws them and leaves them).
            if let Some(node) = doc.get(n)
                && (node.spacing_vars().iter().any(Option::is_some)
                    || node.flow_vars().iter().any(Option::is_some))
            {
                let pending = self.get(n).and_then(|o| o.display.clone()).flatten();
                if let Some(base) = pending.or_else(|| node.display().cloned()) {
                    let drawn = doc.spacing_drawn_in(t, n, &base, node.spacing_vars());
                    self.entry(n).display = Some(Some(drawn));
                    self.mark_moved(doc, n);
                }
            }
        }
    }

    /// The kind as the transaction has left it so far — later ops in the same
    /// transaction build on earlier ones, as they would when applied.
    ///
    /// The document's kind under the overrides, not the used one: this is what an
    /// op is *applied to*, and building on a laid-out size would write it back as
    /// typed. Drawing asks [`Self::drawn_kind`].
    pub(super) fn current_kind(&self, doc: &Document, id: NodeId) -> Option<NodeKind> {
        if let Some(g) = self.ghost(id) {
            return Some(g.kind.clone());
        }
        // At its drawn size where a width or height is bound: the stored literal
        // there is 0. Unbound, this is the stored kind.
        self.get(id)
            .and_then(|o| o.kind.clone())
            .or_else(|| specified_kind(doc, id))
    }

    /// The kind to **measure and draw** `id` with: a ghost's, then the override's,
    /// then the used kind — [`Self::current_kind`]'s twin for the reading side;
    /// they differ only in that last fallback.
    fn drawn_kind(&self, doc: &Document, res: &Resolved, id: NodeId) -> Option<NodeKind> {
        if let Some(g) = self.ghost(id) {
            return Some(g.kind.clone());
        }
        self.get(id)
            .and_then(|o| o.kind.clone())
            .or_else(|| res.used_kind(doc, id).cloned())
    }

    fn current_paint(&self, doc: &Document, id: NodeId) -> Option<Paint> {
        if let Some(g) = self.ghost(id) {
            return Some(g.paint.clone());
        }
        self.get(id)
            .and_then(|o| o.paint.clone())
            .or_else(|| doc.get(id).map(|n| n.paint().clone()))
    }

    pub(super) fn set_kind(&mut self, doc: &Document, res: &Resolved, id: NodeId, kind: NodeKind) {
        // Re-shape only when the text changed, so a resize drag does not re-run
        // parley. The guard cannot fire for a live session, which commits once at
        // `finish_text_edit` (§9.3); that caller hands its layout over in `prepared_text`.
        let text = match &kind {
            NodeKind::Text { .. } => match self.prepared_text.as_ref() {
                Some((for_id, laid)) if *for_id == id => Some(laid.clone()),
                // A copy following the edited text to the very same kind takes
                // its layout, rather than shaping it once per copy.
                Some((for_id, laid))
                    if self.get(*for_id).and_then(|o| o.kind.as_ref()) == Some(&kind) =>
                {
                    Some(laid.clone())
                }
                _ => match doc.get(id).map(|n| n.kind()) {
                    Some(existing) if *existing == kind => res.text_layout(id).cloned(),
                    _ => self.shape_once(&kind),
                },
            },
            _ => None,
        };
        if let Some(g) = self.ghost_mut(id) {
            g.kind = kind;
            g.text = text;
            return;
        }
        let entry = self.entry(id);
        entry.kind = Some(kind);
        entry.text = text;
    }

    pub(super) fn set_paint(&mut self, id: NodeId, paint: Paint) {
        if let Some(g) = self.ghost_mut(id) {
            g.paint = paint;
            return;
        }
        self.entry(id).paint = Some(paint);
    }

    /// Mark `id` and everything under it as possibly moved.
    pub(super) fn mark_moved(&mut self, doc: &Document, id: NodeId) {
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if !self.moved.insert(current) {
                continue;
            }
            if let Some(node) = doc.get(current) {
                stack.extend(node.children().iter().copied());
            }
        }
    }
}
