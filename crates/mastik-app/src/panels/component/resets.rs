//! An instance's overrides as the inspector reads and resets them: the drift and
//! property caches, the per-card and per-field override gathering, the sub-field
//! marks, and `commit_reset`, which every reset goes through.

use super::*;

impl MastikApp {
    /// [`reset::drift`](mastik_core::reset::drift) at `scope`, from the cache while
    /// the document is unchanged.
    pub(crate) fn drift_of(&mut self, scope: NodeId) -> Drift {
        let rev = self.session.revision();
        if self.caches.drift.0 != rev {
            self.caches.drift = (rev, Default::default());
        }
        let doc = &self.session.doc;
        *self
            .caches
            .drift
            .1
            .entry(scope)
            .or_insert_with(|| mastik_core::reset::drift(doc, scope))
    }

    /// [`prop_drift`] at instance `root`, from [`PropCache`] while the document
    /// is unchanged.
    pub(crate) fn prop_drift_of(&mut self, root: NodeId) -> PropDrift {
        let rev = self.session.revision();
        let doc = &self.session.doc;
        *self
            .caches
            .prop
            .at(rev)
            .drift
            .entry(root)
            .or_insert_with(|| prop_drift(doc, root))
    }

    /// Gather [`MastikApp::card_overrides`] for this frame: every selected linked
    /// layer's overrides (`reset::overrides`), grouped by the card that shows them.
    /// Over several instances a card counts and resets every one of them.
    pub(crate) fn gather_card_overrides(&mut self) {
        let doc = &self.session.doc;
        let mut cards: Vec<(Card, usize, Vec<Operation>)> = Vec::new();
        let mut fields = Vec::new();
        for id in self.session.selection.ids() {
            let overrides = mastik_core::reset::overrides(doc, *id);
            fields.push((*id, overrides.iter().map(|o| o.reset.clone()).collect()));
            for o in overrides {
                // A photo credit goes with the fill that shows its picture, whether
                // the copy holds it or the reset brings the main's back: reset
                // apart, it would list a photo the layer no longer draws, or draw
                // a photo with no credit.
                let is_photo = |c: &mastik_core::Credit| c.kind == mastik_core::CreditKind::Photo;
                let photo_credit = match &o.reset {
                    Operation::SetCredit { id, credit } => {
                        doc.get(*id).and_then(|n| n.credit()).is_some_and(is_photo)
                            || credit.as_deref().is_some_and(is_photo)
                    }
                    _ => false,
                };
                let card = match photo_credit {
                    true => Some(Card::Fill),
                    false => card_of(&o.reset),
                };
                let Some(card) = card else {
                    continue;
                };
                match cards.iter_mut().find(|(c, ..)| *c == card) {
                    Some((_, n, ops)) => {
                        *n += o.units;
                        ops.push(o.reset);
                    }
                    None => cards.push((card, o.units, vec![o.reset])),
                }
            }
        }
        // **Reset transform carries the main's insets**, as a field's reset does
        // (`MastikApp::transform_marks`), or `keep_insets` re-pins the write where it
        // lands. ⚠️ **Not an instance root's**: its insets are its own placement
        // (`propagate::is_placement`), written back unchanged. And only a node whose
        // ops **place** it: a pivot alone moves nothing. The append is
        // `placement_stated`'s.
        if let Some((_, _, ops)) = cards.iter_mut().find(|(c, ..)| *c == Card::Transform) {
            *ops = mastik_core::reset::placement_stated(doc, Transaction(std::mem::take(ops))).0;
        }
        self.card_overrides = cards;
        self.field_overrides = fields;
    }

    /// An overridden field put back: `mark`'s reset, committed when its
    /// ↺ was clicked (`hit`), through [`MastikApp::commit_reset`].
    pub(in crate::panels) fn reset_marked(&mut self, hit: bool, mark: &Option<OverrideMark>) {
        if let (true, Some(m)) = (hit, mark) {
            self.commit_reset(m.tx.clone());
        }
    }

    /// `tx`, a reset, with the item of every layer it resizes stated beside the
    /// size ([`MastikApp::commit_reset`]'s first point; `reset::items_stated`).
    pub(crate) fn items_stated(&self, tx: Transaction) -> Transaction {
        mastik_core::reset::items_stated(&self.session.doc, tx)
    }

    /// `tx`, a reset, with every placed copy's insets stated beside it
    /// (`reset::placement_stated`, which says why), as the Transform header's
    /// reset takes it.
    pub(crate) fn placement_stated(&self, tx: Transaction) -> Transaction {
        mastik_core::reset::placement_stated(&self.session.doc, tx)
    }

    /// Commit an instance's reset from the inspector (a field's ↺, a card header's
    /// chip, the Component card's resets) through `commit_edit`, plus two things:
    /// - **A reset is not a resize.** `build::flex_holds` holds a size written with
    ///   no item beside it, so the item is stated in the same transaction
    ///   ([`MastikApp::items_stated`]).
    /// - **A live text session on a layer the reset restyles adopts it**
    ///   (`text_session_restyled_after`), **but not on a content reset**
    ///   (`SetText`): the editor holds content a commit ahead of the document's.
    ///
    /// A reset whose menu asked for the push beside it (`ui::take_push`) is
    /// committed as that push instead ([`MastikApp::push_from_reset`]).
    pub(crate) fn commit_reset(&mut self, tx: Transaction) {
        if crate::ui::take_push(&self.egui_ctx) {
            self.push_from_reset(tx, false);
            return;
        }
        let tx = self.items_stated(tx);
        let editing = self.doc_now.text.as_ref().map(|s| s.id);
        let restyles = editing.is_some_and(|e| {
            tx.0.iter().any(|op| {
                op.overwrites() == Some(e)
                    && matches!(
                        op,
                        Operation::SetTextStyle { .. }
                            | Operation::SetParagraphStyle { .. }
                            | Operation::SetBlockStyle { .. }
                            | Operation::SetGeometry { .. }
                    )
            })
        });
        // A caller that knows the field has named the step already.
        if !self.session.has_step_name() {
            self.session
                .name_step("Reset", icon::ARROW_COUNTER_CLOCKWISE);
        }
        self.past_rewrite(|app| app.commit_edit(tx.clone()));
        if restyles {
            self.text_session_restyled_after(&tx);
        }
    }

    /// Layer `id`'s field resets — the `reset` operations of its
    /// `reset::overrides`, which a mark reads its source's value out of: this
    /// frame's cache ([`MastikApp::field_overrides`]) for a selected layer, else
    /// computed — a card's subject outside the selection, the Mask card's masks
    /// inside a selected group.
    pub(crate) fn resets_of(&self, id: NodeId) -> std::borrow::Cow<'_, [Operation]> {
        match self.field_overrides.iter().find(|(n, _)| *n == id) {
            Some((_, r)) => std::borrow::Cow::Borrowed(r.as_slice()),
            None => std::borrow::Cow::Owned(
                mastik_core::reset::overrides(&self.session.doc, id)
                    .into_iter()
                    .map(|o| o.reset)
                    .collect(),
            ),
        }
    }

    /// A **sub-field's** override mark over `subjects`: one number or choice inside
    /// a struct payload, which `reset::overrides` compares only as a whole value.
    /// `theirs` reads the source's whole value out of this frame's field resets
    /// ([`MastikApp::field_overrides`]), so a field the comparison skips is never
    /// marked. Over several subjects the mark shows if any differs and its reset
    /// writes each that does; the tooltip names the first one's main value.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::panels) fn sub_mark<T: Clone + PartialEq, V: PartialEq + Clone>(
        &self,
        subjects: &[NodeId],
        theirs: impl Fn(&Operation) -> Option<T>,
        mine: impl Fn(&mastik_core::Node) -> Option<T>,
        get: impl Fn(&T) -> V,
        put: impl Fn(&mut T, V),
        write: impl Fn(NodeId, T) -> Operation,
        say: impl Fn(&V) -> String,
    ) -> Option<OverrideMark> {
        let mut ops = Vec::new();
        let mut tip = None;
        for id in subjects {
            let resets = self.resets_of(*id);
            let (Some(src), Some(mut cur)) = (
                resets.iter().find_map(&theirs),
                self.session.doc.get(*id).and_then(&mine),
            ) else {
                continue;
            };
            let want = get(&src);
            if get(&cur) == want {
                continue;
            }
            // A reset that would write nothing marks nothing: a sub-field the
            // source has no place for (a flex field where the main is a grid)
            // differs, and `put` has nowhere to take it from.
            let before = cur.clone();
            let shown = say(&want);
            put(&mut cur, want);
            if cur == before {
                continue;
            }
            tip.get_or_insert_with(|| format!("Reset to main · {shown}"));
            ops.push(write(*id, cur));
        }
        Some(OverrideMark {
            tip: tip?,
            tx: Transaction(ops),
        })
    }

    /// The overrides `card`'s header shows, if it has any.
    pub(crate) fn card_override(&self, card: Card) -> Option<(usize, &[Operation])> {
        self.card_overrides
            .iter()
            .find(|(c, ..)| *c == card)
            .map(|(_, n, ops)| (*n, ops.as_slice()))
    }
}

/// The inspector card that shows the field `op` writes, or `None` for a
/// field no card header owns (the identity card's name, visibility and annotation, a path's
/// or boolean's shape, the text's content and rail, the mask flag, the fill rule).
/// Wildcard-free on the operation, so a new field operation is placed here by
/// whoever adds it.
fn card_of(op: &Operation) -> Option<Card> {
    use Operation as O;
    use mastik_core::GeometryPatch as G;
    match op {
        // A width's or a height's binding is the W or H field's.
        O::SetTransform { .. } | O::SetPivot { .. } | O::SetSizeVars { .. } => Some(Card::Transform),
        // A content's or a family's binding is the Type card's Content or family
        // row.
        O::SetTextVars { .. } => Some(Card::Type),
        O::SetGeometry { geometry, .. } => match geometry {
            G::Size(_) | G::LineEnd(_) => Some(Card::Transform),
            G::CornerRadius(_)
            | G::CornerRadii(_)
            | G::CornerSmoothing(_)
            | G::Sides(_)
            | G::InnerRatio(_)
            | G::Turns(_)
            | G::Sweep(_)
            | G::Arc(_) => Some(Card::Appearance),
            G::TextSizing(_) => Some(Card::Type),
            G::Path { .. }
            | G::TextPath(_)
            | G::TextPathFlip(_)
            | G::TextPathOffset(_)
            | G::BoolOp(_) => None,
        },
        // A corner's binding is the radius field's, an opacity's the opacity field's.
        O::SetOpacity { .. }
        | O::SetOpacityVar { .. }
        | O::SetBlend { .. }
        | O::SetClip { .. }
        | O::SetFillHiddenInExport { .. }
        | O::SetCornerVars { .. } => Some(Card::Appearance),
        O::SetMaskMode { .. } | O::SetMaskInverted { .. } => Some(Card::Mask),
        // A card's style is that card's: *Reset fill* restores the main's style
        // with the main's list.
        O::SetFills { .. } | O::SetFillStyle { .. } => Some(Card::Fill),
        // The brush row heads the Stroke section.
        O::SetStrokes { .. } | O::SetStrokeStyle { .. } | O::SetBrush { .. } => Some(Card::Stroke),
        O::SetEffects { .. } | O::SetEffectsStyle { .. } => Some(Card::Effects),
        O::SetExports { .. } => Some(Card::Export),
        O::SetLayoutGrids { .. } => Some(Card::LayoutGrid),
        O::SetInsets { .. } => Some(Card::Position),
        O::SetLayoutItem { .. } => Some(Card::Item),
        // A gap's or a padding's binding, and the style, are the Container card's.
        O::SetDisplay { .. } | O::SetSpacingVars { .. } | O::SetLayoutStyle { .. } => {
            Some(Card::Container)
        }
        O::SetTextStyle { .. }
        | O::SetParagraphStyle { .. }
        | O::SetBlockStyle { .. }
        | O::SetTypeStyle { .. } => Some(Card::Type),
        // The annotation is the identity card's last row.
        O::SetName { .. }
        | O::SetNote { .. }
        | O::SetVisible { .. }
        | O::SetVisibleVar { .. }
        | O::SetMask { .. }
        | O::SetFillRule { .. }
        | O::SetText { .. }
        | O::SetTextSpans { .. }
        | O::SetParagraphSpans { .. }
        | O::SetLocked { .. }
        | O::SetProportionsLocked { .. }
        | O::SetComponent { .. }
        | O::SetLink { .. }
        | O::SetSwap { .. }
        | O::SetVariantSet { .. }
        | O::SetVariant { .. }
        | O::SetLineage { .. }
        | O::SetProperties { .. }
        | O::CreateNode { .. }
        | O::DeleteNode { .. }
        | O::InsertSubtree { .. }
        | O::Reparent { .. }
        | O::Reorder { .. }
        | O::SetPageGround { .. }
        | O::SetPageDraft { .. }
        | O::SetFlows { .. }
        | O::SetPagePlay { .. }
        | O::AddPage { .. }
        | O::RemovePage { .. }
        | O::MovePage { .. }
        | O::AddGuide { .. }
        | O::RemoveGuide { .. }
        | O::SetGuidePosition { .. }
        | O::SetGuideColor { .. }
        | O::SetGuideScope { .. }
        | O::AddImage { .. }
        | O::RemoveImage { .. }
        | O::OpenVault { .. }
        | O::CloseVault { .. }
        | O::SetOrigin { .. }
        // A frame's modes are rows of the identity card, under its name.
        | O::SetModes { .. }
        | O::SetQueries { .. }
        | O::AddCollection { .. }
        | O::RemoveCollection { .. }
        | O::SetCollectionName { .. }
        | O::SetBreakpoints { .. }
        | O::AddVariable { .. }
        | O::RemoveVariable { .. }
        | O::SetVariableName { .. }
        | O::SetVariableCell { .. }
        | O::SetVariable { .. }
        | O::SetKitModes { .. }
        | O::AddMode { .. }
        | O::RemoveMode { .. }
        | O::SetModeName { .. }
        | O::AddStyle { .. }
        | O::RemoveStyle { .. }
        | O::SetStyleName { .. }
        | O::SetStyleOrigin { .. }
        | O::SetStyleValue { .. }
        // A main's description and link are the main's, never an instance's
        // override.
        | O::SetDescription { .. }
        | O::SetDocLink { .. }
        | O::SetCredit { .. }
        // What a layer is in code is its main's; an instance never differs.
        | O::SetElement { .. }
        | O::SetDetachedFrom { .. }
        | O::SetHref { .. }
        // A chart never sits in a main or a copy.
        | O::SetChart { .. }
        | O::SetChartParts { .. }
        | O::SetChartStyle { .. }
        // Nor does a list, and a data set is the document's.
        | O::SetList { .. }
        | O::SetDataSet { .. }
        | O::InsertDataSet { .. }
        // A script is the document's, never a layer's.
        | O::AddScript { .. }
        | O::RemoveScript { .. }
        | O::SetScriptName { .. }
        | O::SetScriptSource { .. }
        | O::SetPlayExport { .. } => None,
        // Prototype mode's cards.
        O::SetReactions { .. } => Some(Card::Interactions),
        O::SetPlay { .. } => Some(Card::Prototype),
        // Motion mode's card; a timeline is the main's own, never a copy's field.
        O::SetTracks { .. } | O::SetClock { .. } => Some(Card::Motion),
        O::SetTimeline { .. } => None,
    }
}
