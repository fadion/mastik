//! The live preview: reads through a gesture's overrides, installing and
//! clearing them, the charts a preview regenerates, and the Motion playhead's pose.

use super::*;

/// The document as the playhead draws it, settled, with the revision, the text
/// shaping (a font landing moves it alone) and the pose it was made at
/// (`EditorSession::as_drawn`).
pub(super) struct Drawn {
    revision: u64,
    shaped: u64,
    pose: Transaction,
    doc: Document,
    res: Resolved,
}

/// The committed local transform `c` changed as `t` changes the drawn one `d`
/// (`t · d⁻¹ · c`). Drawn flattened, as a layer keyed to scale 0 is, `d` has no
/// inverse and only the move is carried.
fn carried(t: Affine, d: Affine, c: Affine) -> Affine {
    match mastik_core::limits::affine_is_invertible(d) {
        true => t * d.inverse() * c,
        false => Affine::translate(t.translation() - d.translation()) * c,
    }
}

/// One chart a preview generated: its id, description and size, and the parts,
/// `None` where the chart is past its limits.
pub(super) type ChartGenerated = (
    NodeId,
    mastik_core::chart::Chart,
    Size,
    Option<mastik_core::chart::Generated>,
);

/// Chart `id` as `chart` generates at `size`, kept in `kept` for the next
/// preview: taken from `last` when the last preview generated the same,
/// generated otherwise. `None` past the chart's limits.
fn generated_once<'a>(
    kept: &'a mut Vec<ChartGenerated>,
    last: &mut Vec<ChartGenerated>,
    id: NodeId,
    chart: &mastik_core::chart::Chart,
    size: Size,
) -> Option<&'a mastik_core::chart::Generated> {
    let same = |e: &ChartGenerated| e.0 == id && e.2 == size && e.1 == *chart;
    let entry = match last.iter().position(same) {
        Some(i) => last.swap_remove(i),
        None => {
            let family = mastik_core::typography::TextStyle::default().font_family;
            let got = mastik_core::chart::generate(chart, size, &family).ok();
            (id, chart.clone(), size, got)
        }
    };
    kept.push(entry);
    kept.last().and_then(|e| e.3.as_ref())
}

impl EditorSession {
    /// The shaped text layout including any live edit.
    pub fn preview_text_layout(&self, id: NodeId) -> Option<&TextLayout> {
        self.overrides
            .get(id)
            .and_then(|o| o.text.as_ref())
            .or_else(|| self.resolved.text_layout(id))
    }

    /// World bounds including any live gesture.
    ///
    /// Falls back to the resolved value whenever nothing is overridden — the
    /// common case; otherwise it recomputes so outlines and handles track a drag.
    pub fn preview_world_bounds(&self, id: NodeId) -> Option<Rect> {
        if self.overrides.is_empty() {
            return self.resolved.world_bounds(id);
        }
        let node = self.doc.get(id)?;
        let display = self.display_node(id)?;
        let world = self.preview_world_transform(id)?;
        // A group with a layout is the box its layout made, not its children's union.
        if let Some(frame) = self.preview_frame(id) {
            return Some(geometry::transform_rect(
                world,
                Rect::from_origin_size(Point::ZERO, frame),
            ));
        }

        // The paint as drawn, a bound stroke width its number.
        let own = geometry::world_bounds_of_parts(
            display.kind(),
            &self.doc.resolved_paint(id, display.paint()),
            world,
            self.preview_text_layout(id),
        );
        // Containers union their children; leaves have only their own box.
        node.children()
            .iter()
            .filter_map(|c| self.preview_world_bounds(*c))
            .chain(own)
            .reduce(|a, b| a.union(b))
    }

    /// The node's own box in its **local** space, including any live gesture.
    ///
    /// The selection outline and handles are drawn from this, so they follow the
    /// shape's own rectangle under rotation (`mastik_core::query::local_box`).
    pub fn preview_local_box(&self, id: NodeId) -> Option<Rect> {
        if self.overrides.is_empty() {
            return mastik_core::query::local_box(&self.doc, &self.resolved, id);
        }
        let display = self.display_node(id)?;
        if let Some(b) = geometry::local_bounds(display.kind(), self.preview_text_layout(id)) {
            return Some(b);
        }
        if let Some(frame) = self.preview_frame(id) {
            return Some(Rect::from_origin_size(Point::ZERO, frame));
        }
        // A boolean's box is its *result's*, as the preview re-derived it.
        if let Some(path) = self
            .overrides
            .boolean_path(id)
            .or_else(|| self.resolved.boolean_path(id))
            && !path.is_empty()
        {
            return Some(mastik_core::kurbo::Shape::bounding_box(path));
        }
        // A container: union its children through their own (possibly
        // previewed) transforms, so dragging a child resizes the group's box.
        let node = self.doc.get(id)?;
        let parent_world = self.preview_world_transform(id)?.inverse();
        node.children()
            .iter()
            .filter_map(|c| {
                let b = self.preview_local_box(*c)?;
                let to_here = parent_world * self.preview_world_transform(*c)?;
                Some(geometry::transform_rect(to_here, b))
            })
            .reduce(|a, b| a.union(b))
    }

    /// Where the node's transforms pivot, in its own local space, resolved
    /// against the box a live gesture is showing.
    ///
    /// The pivot is carried in `pivot_preview` but the **box** it may be a fraction
    /// of goes through the overrides, so this is not simply
    /// `mastik_core::query::pivot_world`. Both halves are previewed, for different
    /// gestures: a resize moves the box, the inspector's origin fields move the
    /// pivot. The canvas marker drag paints from the live pointer (`draw_pivot`).
    pub fn preview_pivot(&self, id: NodeId) -> Option<Point> {
        self.preview_pivot_in(id, self.preview_local_box(id)?)
    }

    /// [`Self::preview_pivot`] against a box the caller already has.
    ///
    /// Exists so `selection_handles`, which already holds the box, does not walk
    /// the subtree a second time (§15 D764); `preview_pivot` is written in terms of
    /// this so the two cannot disagree.
    pub fn preview_pivot_in(&self, id: NodeId, box_: Rect) -> Option<Point> {
        Some(geometry::pivot_point(self.previewed_pivot(id)?, box_))
    }

    /// The node's stored pivot, or the one a live edit is showing in its place —
    /// **`None` for "not moved"**, which [`Self::preview_pivot`] resolves to the
    /// box's centre and cannot report back; the marker's badge names a *placement*
    /// and must not show over a layer reset to the middle. The outer `Option` is
    /// "is there such a node".
    pub fn previewed_pivot(&self, id: NodeId) -> Option<Option<Pivot>> {
        let node = self.doc.get(id)?;
        Some(match self.pivot_preview {
            Some((previewed, pivot)) if previewed == id => pivot,
            _ => node.pivot(),
        })
    }

    // --- mutation ---------------------------------------------------------

    /// Show `tx` applied, without touching history (invariant 5).
    ///
    /// A transaction that cannot be represented as overrides, or would not apply,
    /// clears the preview. **The pivot is picked out of the transaction here**
    /// because the overrides cannot hold it.
    ///
    /// **A live text session's preview is composed with, not replaced**: building
    /// from `tx` alone would take the typed text off the canvas for good, since
    /// `preview_session` runs on change. The session's operations go first
    /// (`RenderOverrides::absorb` is last-one-wins per field). Only the inspector
    /// valves compose; `Mode::TextInsert` owns the pointer during a session.
    pub fn set_preview(&mut self, tx: &Transaction) {
        // **A resized flex item holds its size in the preview as the commit will
        // make it**: the growth, `align-self` and size keyword `keep_flex_sizes`
        // adds, or the preview's re-layout stretches the item back every frame.
        // A resize of a layer holding a ratio draws it held, as the commit will —
        // first, as there, so the holds judge the sides it really changes.
        let tx = &mastik_core::build::keep_ratios(&self.doc, Some(&self.resolved), tx.clone());
        let holds = mastik_core::build::flex_holds(&self.doc, &self.resolved, tx);
        let mut ops = match &self.session_preview {
            Some(session) => session.0.clone(),
            None => Vec::new(),
        };
        ops.extend(tx.0.iter().cloned());
        ops.extend(holds);
        // A resize drag draws its gradients carried, as the commit will write them.
        let composed = mastik_core::paint_box::keep_gradients(&self.doc, Transaction(ops));
        let tx = &composed;
        // In Motion mode the copies follow what the commit will write: the
        // rewrite's keys, not the raw move it turns into them.
        let follows = match crate::motion::Ctx::of(self) {
            Some(cx) => {
                let mut scratch = mastik_core::IdSource::new(u64::MAX);
                let rw =
                    crate::motion::rewrite(&self.doc, &self.resolved, &mut scratch, tx.clone(), cx);
                self.preview_follows(&rw.tx)
            }
            None => self.preview_follows(tx),
        };
        self.overrides = RenderOverrides::from_transaction_posed(
            &self.doc,
            &self.resolved,
            &self.under_playhead(tx, true),
            &follows,
            None,
            &self.playhead_posed(),
        )
        .unwrap_or_default();
        // A chart's description changes what its parts are, which no patch can
        // say: the parts it would generate are drawn in their place.
        self.chart_preview = None;
        let mut last = std::mem::take(&mut self.chart_generated);
        let mut kept: Vec<ChartGenerated> = Vec::new();
        let mut described: Vec<(NodeId, &mastik_core::chart::Chart)> = Vec::new();
        for op in &tx.0 {
            if let Operation::SetChart {
                id,
                chart: Some(chart),
            } = op
            {
                described.push((*id, chart));
                let Some(NodeKind::Artboard { size, .. }) =
                    self.resolved.used_kind(&self.doc, *id).cloned()
                else {
                    continue;
                };
                if let Some(parts) = generated_once(&mut kept, &mut last, *id, chart, size) {
                    self.overrides.replace_chart(*id, parts);
                    // The first is the card's own chart; the rest follow it.
                    if self.chart_preview.is_none() {
                        self.chart_preview = Some((*id, chart.clone()));
                    }
                }
            }
        }
        // A chart's own background previewed is a new ground: its parts are drawn
        // for it, so *Auto*'s theme turns during the drag, as the commit's settle will.
        for op in &tx.0 {
            let Operation::SetFills { id, fills } = op else {
                continue;
            };
            if described.iter().any(|(d, _)| d == id) {
                continue;
            }
            let Some(chart) = self.doc.get(*id).and_then(|n| n.chart()) else {
                continue;
            };
            let ground = mastik_core::chart::ground_with(&self.doc, *id, fills);
            if chart.grounded == Some(ground) {
                continue;
            }
            let Some(NodeKind::Artboard { size, .. }) =
                self.resolved.used_kind(&self.doc, *id).cloned()
            else {
                continue;
            };
            let on = chart.on(ground);
            if let Some(parts) = generated_once(&mut kept, &mut last, *id, &on, size) {
                self.overrides.replace_chart(*id, parts);
            }
        }
        // A pie keeps round by sitting centred at its own size, so no inset
        // reflows it as its chart resizes: a pie the preview resizes is
        // generated again at the size drawn, as the commit's settle will.
        let mut pies: Vec<(NodeId, Size)> = self
            .overrides
            .patched()
            .filter_map(|id| {
                let c = self.doc.get(id)?.chart()?;
                let Some(NodeKind::Artboard { size, .. }) = &self.overrides.get(id)?.kind else {
                    return None;
                };
                let fresh = c.generated == Some([size.width, size.height]);
                (c.kind == mastik_core::chart::ChartKind::Pie && !fresh).then_some((id, *size))
            })
            .collect();
        pies.sort_by_key(|(id, _)| *id);
        pies.dedup_by_key(|(id, _)| *id);
        for (id, size) in pies {
            let Some(chart) = described
                .iter()
                .find(|(d, _)| *d == id)
                .map(|(_, c)| *c)
                .or_else(|| self.doc.get(id)?.chart())
            else {
                continue;
            };
            if let Some(parts) = generated_once(&mut kept, &mut last, id, chart, size) {
                self.overrides.replace_chart(id, parts);
            }
        }
        self.chart_generated = kept;
        self.drawn = next_revision();
        self.preview_holds_gesture = true;
        // From the gesture's own operations, never the follows: a `SetPivot` on a
        // main's layer follows onto its copies, and the last of those would name a
        // copy, leaving the main's origin fields scrubbing against another node.
        self.pivot_preview = tx.0.iter().rev().find_map(|op| match op {
            Operation::SetPivot { id, pivot } => Some((*id, *pivot)),
            _ => None,
        });
    }

    /// What a previewed edit owes the copies of whatever mains it touches: the
    /// commit door's field pass (`propagate::propagate`) run **as the door rewrites
    /// the edit** (`keep_insets`, `keep_flex_sizes`), for
    /// `RenderOverrides::from_transaction_following` to lay out. Field pass only —
    /// the structural pass would blank the preview (§6.2). Empty for an edit that
    /// touches no main (`propagate::touches_copied`).
    ///
    /// **A pinned copy the follows give a transform and no insets has its own insets
    /// restated**: `RenderOverrides::relayout` re-places only a layer with an insets
    /// or kind override
    /// (`a_copy_pinned_by_its_own_inset_previews_unmoved_by_its_mains_move`).
    fn preview_follows(&self, tx: &Transaction) -> Transaction {
        if !mastik_core::propagate::touches_copied(&self.doc, tx) {
            return Transaction::default();
        }
        let (doc, res) = (&self.doc, &self.resolved);
        let door = mastik_core::build::keep_flex_sizes(
            doc,
            res,
            mastik_core::build::keep_insets(doc, res, tx.clone()),
        );
        // A copy holding a ratio of its own takes a followed size held to it,
        // as `propagate::owed`'s own ratio pass does at the commit.
        let mut follows = mastik_core::build::keep_ratios(
            doc,
            None,
            Transaction(mastik_core::propagate::propagate(doc, &door)),
        )
        .0;
        let restated: Vec<Operation> = follows
            .iter()
            .filter_map(|op| match op {
                Operation::SetTransform { id, .. }
                    if !follows
                        .iter()
                        .any(|o| matches!(o, Operation::SetInsets { id: i, .. } if i == id)) =>
                {
                    doc.get(*id).filter(|n| n.insets().is_authored()).map(|n| {
                        Operation::SetInsets {
                            id: *id,
                            insets: *n.insets(),
                        }
                    })
                }
                _ => None,
            })
            .collect();
        follows.extend(restated);
        Transaction(follows)
    }

    /// Preview the uncommitted state of a **live text-editing session**.
    ///
    /// The same override, marked as the session's, which exempts it from the clear
    /// [`Self::try_commit`] does: a session's stands for content not committed
    /// until it ends (§9.3). `shaped` is the session's already-shaped layout for
    /// the node (see [`RenderOverrides::from_transaction_shaped`]); `None` is
    /// correct and merely slower.
    pub fn set_session_preview(&mut self, tx: &Transaction, shaped: Option<(NodeId, TextLayout)>) {
        // The session's own transaction is what is kept below, so a rebuild
        // (`clear_gesture_preview`) runs the follows pass afresh.
        let follows = self.preview_follows(tx);
        self.overrides = RenderOverrides::from_transaction_posed(
            &self.doc,
            &self.resolved,
            &self.under_playhead(tx, false),
            &follows,
            shaped,
            &self.playhead_posed(),
        )
        .unwrap_or_default();
        self.drawn = next_revision();
        self.pivot_preview = tx.0.iter().rev().find_map(|op| match op {
            Operation::SetPivot { id, pivot } => Some((*id, *pivot)),
            _ => None,
        });
        self.session_preview = Some(tx.clone());
        // A gesture patch composed over the previous session preview is gone with
        // it; the valve re-installs its own next frame, and `true` here would leave
        // a phantom gesture for `cancel_gesture` to unwind.
        self.preview_holds_gesture = false;
    }

    /// `tx` laid over the playhead's layer. In Motion mode a gesture's edit is
    /// drawn as its commit will key it (`motion::preview_ops`); a text session's
    /// is drawn as it stands.
    fn under_playhead(&self, tx: &Transaction, gesture: bool) -> Transaction {
        let mut ops = self
            .playhead
            .as_ref()
            .map(|p| p.0.clone())
            .unwrap_or_default();
        match crate::motion::Ctx::of(self).filter(|_| gesture) {
            Some(cx) => ops.extend(crate::motion::preview_ops(&self.doc, &self.resolved, tx, cx).0),
            None => ops.extend(tx.0.iter().cloned()),
        }
        Transaction(ops)
    }

    /// `id`'s world transform as the playhead's layer draws it, any gesture's
    /// preview left out: each ancestor's posed local transform, or its own.
    fn playhead_world(&self, id: NodeId) -> Option<Affine> {
        let mut world = Affine::IDENTITY;
        for n in self
            .doc
            .self_and_ancestors(id)
            .filter_map(|a| self.doc.get(a))
        {
            world = self.playhead_local(n) * world;
        }
        Some(world)
    }

    /// `n`'s local transform as the playhead's layer draws it. A layer the
    /// playhead leaves alone stands where layout placed it, not at its stored
    /// transform.
    fn playhead_local(&self, n: &mastik_core::Node) -> Affine {
        self.playhead
            .as_ref()
            .and_then(|tx| {
                tx.0.iter().find_map(|op| match op {
                    Operation::SetTransform { id, transform } if *id == n.id() => Some(*transform),
                    _ => None,
                })
            })
            .unwrap_or_else(|| self.resolved.used_local_of(n))
    }

    /// The space `id`'s position is measured in (`mastik_core::edit::reference_of`)
    /// as its transform into the world, a live gesture included: a layer's numbers
    /// hold still while the frame it sits in is dragged. The world's own while a
    /// gesture draws that frame flattened.
    pub(crate) fn preview_reference(&self, id: NodeId) -> Affine {
        mastik_core::edit::reference_of(&self.doc, &self.resolved, id)
            .and_then(|r| self.preview_world_transform(r))
            .filter(|space| mastik_core::limits::affine_is_invertible(*space))
            .unwrap_or(Affine::IDENTITY)
    }

    /// `world`, `id`'s transform as drawn, read in [`Self::preview_reference`].
    pub(crate) fn placed_in_reference(&self, id: NodeId, world: Affine) -> Affine {
        self.preview_reference(id).inverse() * world
    }

    /// The committed world transform a placement the inspector asks for `id`
    /// means. `placed` is read where [`Self::placed_in_reference`] reads the
    /// layer; under a playhead that moves the layer it is the drawn layer's, so
    /// the change it makes there is laid on the committed one, which the commit
    /// door's rewrite reads every transform edit against.
    ///
    /// Worked out in the layer's parent, since a group between it and the frame
    /// may be posed too. Under a parent drawn flattened there is no such space,
    /// and the layer moves as far as it was asked to.
    pub(crate) fn world_of_placed(&self, id: NodeId, placed: Affine) -> Affine {
        use mastik_core::limits::affine_is_invertible;
        let reference = mastik_core::edit::reference_of(&self.doc, &self.resolved, id);
        let space = mastik_core::edit::reference_world(&self.resolved, reference);
        let (Some((drawn, committed)), Some(n)) = (self.posed_and_committed(id), self.doc.get(id))
        else {
            return space * placed;
        };
        // The world's own for a flattened frame, as `preview_reference` reads it.
        let posed_space = reference
            .and_then(|r| self.playhead_world(r))
            .filter(|s| affine_is_invertible(*s));
        let asked = posed_space.unwrap_or(Affine::IDENTITY) * placed;
        let world_of = |x: Option<Affine>| x.unwrap_or(Affine::IDENTITY);
        let above = world_of(n.parent().and_then(|p| self.playhead_world(p)));
        if affine_is_invertible(above) {
            let local = carried(
                above.inverse() * asked,
                self.playhead_local(n),
                self.resolved.used_local_of(n),
            );
            return world_of(n.parent().and_then(|p| self.resolved.world_transform(p))) * local;
        }
        let by = match posed_space {
            Some(s) => {
                let was = s.inverse() * drawn;
                space * placed.translation().to_point() - space * was.translation().to_point()
            }
            None => asked.translation() - drawn.translation(),
        };
        Affine::translate(by) * committed
    }

    /// A world point over `id` as the playhead draws it, carried to the same
    /// place on the committed layer: where a gesture reading committed geometry
    /// (a resize handle) must take the pointer. The point itself outside Motion
    /// mode, or for a layer the playhead leaves alone or draws flattened.
    pub(crate) fn unposed_point(&self, id: NodeId, p: Point) -> Point {
        match self.unposing(id) {
            Some(back) => back * p,
            None => p,
        }
    }

    /// `door`'s edit worked out on the document as the playhead draws it, each
    /// move carried back onto the committed layer as the same change
    /// ([`carried`]), which the commit door's rewrite then lays on the pose again:
    /// so Align, Flip and Distribute act on the boxes the person sees. `door` on
    /// the document itself outside Motion mode or with nothing posed.
    pub(crate) fn as_drawn(
        &self,
        door: impl FnOnce(&Document, &Resolved) -> Transaction,
    ) -> Transaction {
        self.on_drawn(|drawn, res| {
            let mut tx = door(drawn, res);
            for op in &mut tx.0 {
                if let Operation::SetTransform { id, transform } = op
                    && let (Some(d), Some(c)) = (drawn.get(*id), self.doc.get(*id))
                {
                    *transform = carried(*transform, d.transform(), c.transform());
                }
            }
            tx
        })
    }

    /// `read` over the document as the playhead draws it, any gesture's preview
    /// left out: the document itself outside Motion mode or with nothing posed.
    /// `read` must not come back here or to [`Self::as_drawn`], which would wait
    /// on the lock this holds.
    pub(crate) fn on_drawn<R>(&self, door: impl FnOnce(&Document, &Resolved) -> R) -> R {
        let Some(pose) = self.playhead.as_ref().filter(|p| !p.0.is_empty()) else {
            return door(&self.doc, &self.resolved);
        };
        let mut kept = self
            .as_drawn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let fresh = kept.as_ref().is_some_and(|d| {
            d.revision == self.revision && d.shaped == self.shaped && d.pose == *pose
        });
        if !fresh {
            let mut doc = self.doc.clone();
            if doc.apply(pose).is_err() {
                *kept = None;
                return door(&self.doc, &self.resolved);
            }
            let res = Resolved::settled(&mut doc);
            *kept = Some(Drawn {
                revision: self.revision,
                shaped: self.shaped,
                pose: pose.clone(),
                doc,
                res,
            });
        }
        let Some(Drawn {
            doc: drawn, res, ..
        }) = kept.as_ref()
        else {
            return door(&self.doc, &self.resolved);
        };
        door(drawn, res)
    }

    /// `id`'s world transform as the playhead draws it, any gesture's preview
    /// left out: the committed one outside Motion mode or for a layer the
    /// playhead leaves alone.
    pub(crate) fn drawn_world(&self, id: NodeId) -> Option<Affine> {
        match self.posed_and_committed(id) {
            Some((drawn, _)) => Some(drawn),
            None => self.resolved.world_transform(id),
        }
    }

    /// `mastik_core::query::clip_box` with each clipping frame where the playhead
    /// draws it: the world box the frames clipping `id` leave it.
    pub(crate) fn playhead_clip_box(&self, id: NodeId) -> Option<Rect> {
        let mut out: Option<Rect> = None;
        for a in self.doc.ancestors(id) {
            let node = self.doc.get(a)?;
            if node.clip()
                && node.kind().clips_children()
                && let (Some(w), Some(b)) = (
                    self.drawn_world(a),
                    mastik_core::query::local_box(&self.doc, &self.resolved, a),
                )
            {
                let own = w.transform_rect_bbox(b);
                out = Some(out.map_or(own, |o| o.intersect(own)));
            }
        }
        out
    }

    /// The map carrying a world point over `id` from where the playhead draws
    /// it to the same place on the committed layer (`committed · drawn⁻¹`), while
    /// the playhead moves it or an ancestor: [`Self::unposed_point`] worked out
    /// once for many points. `None` too for a layer drawn flattened, where no
    /// such map exists.
    pub(crate) fn unposing(&self, id: NodeId) -> Option<Affine> {
        self.posed_and_committed(id)
            .filter(|(drawn, _)| mastik_core::limits::affine_is_invertible(*drawn))
            .map(|(drawn, committed)| committed * drawn.inverse())
    }

    /// `id`'s drawn and committed world transforms, while the playhead moves it
    /// or an ancestor.
    fn posed_and_committed(&self, id: NodeId) -> Option<(Affine, Affine)> {
        let chain: Vec<NodeId> = self.doc.self_and_ancestors(id).collect();
        let posed = self.playhead.as_ref().is_some_and(|tx| {
            tx.0.iter()
                .any(|op| matches!(op, Operation::SetTransform { id: p, .. } if chain.contains(p)))
        });
        if !posed {
            return None;
        }
        Some((self.playhead_world(id)?, self.resolved.world_transform(id)?))
    }

    /// The layers the playhead's layer moves, in paint order.
    pub(crate) fn posed(&self) -> Vec<NodeId> {
        self.playhead
            .as_ref()
            .map(|tx| {
                tx.0.iter()
                    .filter_map(|op| match op {
                        Operation::SetTransform { id, .. } => Some(*id),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether `id` itself is shown as the playhead's layer draws it: its
    /// visibility track's value there, else the document's.
    pub(crate) fn shown_at_playhead(&self, id: NodeId) -> bool {
        self.playhead
            .as_ref()
            .and_then(|tx| {
                tx.0.iter().rev().find_map(|op| match op {
                    Operation::SetVisible { id: v, visible } if *v == id => Some(*visible),
                    _ => None,
                })
            })
            .unwrap_or_else(|| self.doc.shown(id))
    }

    /// `id`'s world bounds as the playhead's layer draws it, any gesture's preview
    /// left out: its committed bounds carried by its nearest posed ancestor's move.
    /// Snapping reads this, as hits read the pose.
    pub(crate) fn playhead_bounds(&self, id: NodeId) -> Option<Rect> {
        let committed = self.resolved.world_bounds(id)?;
        if self.playhead.is_none() {
            return Some(committed);
        }
        let (Some(drawn), Some(world)) =
            (self.playhead_world(id), self.resolved.world_transform(id))
        else {
            return Some(committed);
        };
        Some(geometry::transform_rect(drawn * world.inverse(), committed))
    }

    /// The overrides the playhead's layer draws on its own.
    fn playhead_overrides(&self) -> RenderOverrides {
        match &self.playhead {
            Some(tx) => RenderOverrides::from_transaction_posed(
                &self.doc,
                &self.resolved,
                tx,
                &Transaction::default(),
                None,
                &self.playhead_posed(),
            )
            .unwrap_or_default(),
            None => RenderOverrides::default(),
        }
    }

    /// The layers the playhead's layer poses with a transform: drawn where the
    /// player draws them, never re-laid by the preview's layout pass.
    fn playhead_posed(&self) -> rustc_hash::FxHashSet<NodeId> {
        self.playhead
            .iter()
            .flat_map(|tx| &tx.0)
            .filter_map(|op| match op {
                Operation::SetTransform { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    /// Pose the scope's layers at the playhead again, after the playhead, the
    /// scope or the document moved. A live gesture keeps its preview until its
    /// next frame lays it over the new layer.
    pub(crate) fn refresh_playhead(&mut self) {
        let ops = self.playhead_now();
        if ops == self.playhead {
            return;
        }
        self.playhead = ops;
        if self.preview_holds_gesture {
            return;
        }
        match self.session_preview.clone() {
            Some(session) => self.set_session_preview(&session, None),
            None => {
                self.overrides = self.playhead_overrides();
                self.drawn = next_revision();
            }
        }
    }

    /// Draw the design for present mode: the playhead's pose and the onion
    /// skin's copies are Motion mode's view state, never shown to an audience.
    /// Called every presented frame; the next motion tick after presenting
    /// poses the canvas again.
    pub(crate) fn unpose(&mut self) {
        self.set_onion(0, std::sync::Arc::from([]));
        if self.playhead.take().is_some() {
            self.overrides = RenderOverrides::default();
            self.drawn = next_revision();
        }
    }

    /// The playhead's layer as the document stands now: the scope posed at the
    /// playhead, `None` outside Motion mode or with nothing to pose.
    fn playhead_now(&self) -> Option<Transaction> {
        self.motion_at()
            .map(|(owner, _)| {
                crate::motion::playhead_ops(&self.doc, &self.resolved, owner, self.motion.playhead)
            })
            .filter(|tx| !tx.0.is_empty())
    }

    /// [`Self::clear_preview`] for a **cancelled gesture**, which must spare a live
    /// text session's uncommitted *text*. Because [`Self::set_preview`] composes a
    /// gesture over the session, this rebuilds from the session's own transaction.
    pub fn clear_gesture_preview(&mut self) {
        match self.session_preview.take() {
            // Rebuilt without the session's already-shaped layout, which this does
            // not keep: correct, merely slower, once per gesture.
            Some(session) => self.set_session_preview(&session, None),
            None => self.clear_preview(),
        }
    }

    /// Preview `tx`, drawing `leaving` outside their parent's clip
    /// (`RenderOverrides::escape_clip`). The caller picks them by the rule the
    /// *release* uses, so a shape drawing in full promises what dropping it does.
    pub fn set_preview_escaping(&mut self, tx: &Transaction, leaving: &[NodeId]) {
        self.set_preview(tx);
        for id in leaving {
            self.overrides.escape_clip(*id);
        }
    }

    /// Preview `tx` with its ghosts drawn outside their parent's clip — the
    /// Alt-drag copy, which leaves a frame exactly as a moved layer does.
    pub fn set_preview_escaping_ghosts(&mut self, tx: &Transaction, leaving: bool) {
        self.set_preview(tx);
        if leaving {
            self.overrides.escape_clip_ghosts();
        }
    }

    /// Drop **every** preview, a live session's included — `finish_text_edit`,
    /// `adopt_document`, `fonts_changed` and the end of a canvas drag.
    /// [`Self::clear_gesture_preview`] is the one that spares the session.
    pub fn clear_preview(&mut self) {
        // Posed again first: after a commit the old layer draws the new design
        // under the old tracks, which flashes for a frame until the next tick.
        self.playhead = self.playhead_now();
        self.overrides = self.playhead_overrides();
        self.drawn = next_revision();
        self.session_preview = None;
        self.preview_holds_gesture = false;
        self.pivot_preview = None;
        self.chart_preview = None;
    }

    /// Chart `id`'s description as drawn: the live edit's while one previews it,
    /// else the document's.
    pub fn chart_drawn(&self, id: NodeId) -> Option<&mastik_core::chart::Chart> {
        match &self.chart_preview {
            Some((at, chart)) if *at == id => Some(chart),
            _ => self.doc.get(id)?.chart(),
        }
    }
}
