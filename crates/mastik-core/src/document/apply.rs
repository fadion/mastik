//! The one mutation path: `apply` and its variants, the post-conditions a
//! transaction is checked against, the dispatch to the handlers in `ops`, and
//! the in-place rollback.

use super::nodes::NodeTable;
use super::{Document, LaidWidths};
use crate::guide::Guide;
use crate::id::NodeId;
use crate::image::{ImageEntry, ImageId};
use crate::meta::DocumentMeta;
use crate::naming::Numbering;
use crate::op::{ApplyOutcome, Described, DirtySet, OpError, Operation, Transaction};
use rustc_hash::FxHashMap;

impl Document {
    /// [`Self::apply`] for a **history step** — an undo or a redo putting back
    /// values this document held before — with the layout operations' CSS
    /// validity check and the blur cap stood down.
    ///
    /// A file may carry a layout value CSS refuses, which the loader keeps as
    /// written. An edit replaces it, and that edit's inverse writes the refused
    /// value back, which `SetDisplay` and `SetLayoutItem` would refuse with
    /// `BadLayout`, so the undo would fail and the file's value could never be
    /// returned to. Every value a history step writes was in this document
    /// already, so it is not the operations' to refuse. Every other check stands.
    pub fn apply_restoring(&mut self, tx: &Transaction) -> Result<ApplyOutcome, OpError> {
        self.restoring = true;
        let outcome = self.apply(tx);
        self.restoring = false;
        outcome
    }

    /// The one mutation path (§5.7, invariant 2).
    ///
    /// Atomic: if any op or post-condition refuses, the document is put back
    /// exactly as it was and the error is returned. On success returns the
    /// inverse transaction (apply it to undo) and the set of nodes whose world
    /// bounds/appearance changed.
    ///
    /// Applied in place, not to a copy: the nodes table journals each node's
    /// value before its first write, and [`InPlace`] restores those and the other
    /// tables on refusal. The rollback writes the recorded values back rather than
    /// applying the inverses, because an op can write before it refuses
    /// (`op_add_mode` fills cells, then meets a missing variable) and an inverse
    /// can carry a value the loader admits and the ops refuse.
    pub fn apply(&mut self, tx: &Transaction) -> Result<ApplyOutcome, OpError> {
        let txn = InPlace::open(self, tx);
        let outcome = txn.doc.apply_journaled(tx)?;
        txn.commit();
        Ok(outcome)
    }

    /// [`Self::apply`]'s body, run inside an [`InPlace`] that undoes it on `Err`.
    fn apply_journaled(&mut self, tx: &Transaction) -> Result<ApplyOutcome, OpError> {
        let mut inverse_ops: Vec<Operation> = Vec::with_capacity(tx.0.len());
        let mut dirty = DirtySet::default();
        let mut numbering = Numbering::default();
        // The charts this transaction regenerates, the only ones whose parts it
        // may write (`chart::guard`), judged per op against the tree it meets.
        let regenerated = crate::chart::regenerated(&tx.0);

        for op in &tx.0 {
            crate::chart::guard(self, op, &regenerated)?;
            let inverse = self.apply_one(op, &mut dirty, &mut numbering)?;
            inverse_ops.push(inverse);
        }

        // Every guide's owner, once, after the whole transaction (§15 D491).
        // `check_guide_owner` guards the operations that name an owner, but
        // deleting the owning frame breaks the same rule and would leave a file
        // `io::load` refuses forever. It is a post-condition rather than an arm in
        // `op_delete` so the next op that breaks it is caught too; `build::guides_of`
        // is still how the Delete verb carries its guides and orders the inverse.
        //
        // It runs after the loop and before the commit, so a transaction is still
        // all-or-nothing. A per-op check would refuse the legal order
        // frame-then-guides, which passes through an orphan on its way to a valid
        // document (`undoing_a_frame_delete_restores_its_guides` commits it).
        for guide in &self.guides {
            self.check_guide_owner(guide.owner)?;
        }

        // Item ids unique within each of a node's keyed lists, over the
        // nodes this transaction wrote: a duplicate would match two of an
        // instance's items to one of its main's. After the last op, for the guide
        // owners' reason; `dirty` covers every node an op wrote.
        for id in &dirty.0 {
            if let Some(n) = self.nodes.get(id) {
                n.check_item_ids()?;
            }
        }

        // The components', charts' and vault's rules, which the loader holds a
        // file to as well.
        tree_rules(&self.nodes, self.vault, self.guides.iter().map(|g| g.owner)).map_err(|b| {
            match b {
                TreeBreak::Link(id, rule) => OpError::BadLink(id, rule),
                TreeBreak::Chart(id, rule) => OpError::ChartPlacement(id, rule),
                TreeBreak::Vault(id, rule) => OpError::Vault(id, rule),
            }
        })?;
        // Where a list may stand, over the whole document the same way.
        if let Some(id) = crate::list::misplaced(&self.nodes, self.vault).first() {
            return Err(OpError::ListPlacement(*id));
        }
        if let Some(id) = crate::list::bad_templates(&self.nodes).first() {
            return Err(OpError::ListTemplate(*id));
        }
        // A data set stays until deleted, and is deleted only once nothing reads it.
        for op in &tx.0 {
            if let Operation::SetDataSet { id, set: None } = op
                && self.data_set(*id).is_none()
                && crate::list::is_read(self, *id)
            {
                return Err(OpError::DataSetRead(*id));
            }
        }

        // The variables rules (§5.3f): every binding resolves to a variable of its
        // kind, every variable has a cell in every mode, no alias loops, a mode set
        // only on a frame. Over the whole document, for `component::check`'s reason.
        crate::variable::check(&self.variables, self.nodes.values(), |id| self.in_vault(id))
            .map_err(OpError::Variables)?;

        // The style rules (§15 D1062): every binding names a style of its slot,
        // names unique within a slot, a style's paints bound to colour variables,
        // and no vault node bound to one of the document's own — the same
        // whole-document reach.
        crate::style::check(&self.styles, &self.variables, self.nodes.values(), |id| {
            self.in_vault(id)
        })
        .map_err(OpError::Styles)?;

        // To undo [a, b, c] applied in order, apply [c⁻¹, b⁻¹, a⁻¹].
        inverse_ops.reverse();
        Ok(ApplyOutcome {
            inverse: Transaction(inverse_ops),
            dirty,
        })
    }

    /// Apply `tx` to `self` **without** the post-conditions — for a scratch copy
    /// a commit-time pass inspects to see the tree a transaction would leave
    /// (`component::settle_links`). Never the path an edit takes: [`Self::apply`]
    /// is, and it is what refuses a transaction this lets through.
    pub(crate) fn apply_unchecked(&mut self, tx: &Transaction) -> Result<(), OpError> {
        let mut dirty = DirtySet::default();
        let mut numbering = Numbering::default();
        for op in &tx.0 {
            self.apply_one(op, &mut dirty, &mut numbering)?;
        }
        Ok(())
    }

    /// What `op` would replace — its inverse — with `self` untouched. `None` when
    /// `op` would be refused, or names no node ([`Operation::overwrites`]). The
    /// propagation pass's reader (`crate::propagate`): an operation's inverse
    /// carries the old value of exactly the field it writes, so this reads any
    /// field any operation can write without a reader per field.
    ///
    /// **Applied to a scratch document holding the one node `op` names**, because
    /// every operation `overwrites` writes that node alone. The scratch carries
    /// the pages, `schema_version` and `restoring` across — the last read by the
    /// history exemption of `op_set_display` and `op_set_layout_item`.
    /// **`op_set_mask` reads past its node** (`holds_a_frame`, §15 D876), so its
    /// scratch holds the subtree; with the node alone a peek would answer `Some`
    /// and `apply` would refuse the whole edit.
    ///
    /// - **Nothing is restored**, so nothing can fail to be: re-applying the
    ///   inverse would panic on an old value the loader admits and an op refuses
    ///   (a gradient's opacity of 5, §15 D767).
    /// - **The pass clones one node per read, not the document**; the live
    ///   preview calls it every frame.
    pub(crate) fn peek(&self, op: &Operation) -> Option<Operation> {
        let id = op.overwrites()?;
        let mut nodes = FxHashMap::default();
        nodes.insert(id, self.nodes.get(&id)?.clone());
        if matches!(op, Operation::SetMask { .. }) {
            for d in self.subtree_ids(id) {
                nodes.insert(d, self.nodes.get(&d)?.clone());
            }
        }
        let mut one = Document {
            schema_version: self.schema_version,
            nodes: NodeTable::new(nodes),
            pages: self.pages.clone(),
            vault: self.vault,
            guides: Vec::new(),
            images: FxHashMap::default(),
            variables: Default::default(),
            styles: Default::default(),
            scripts: Vec::new(),
            data: Vec::new(),
            play_export: Default::default(),
            meta: DocumentMeta::default(),
            published: None,
            tokens_link: None,
            restoring: self.restoring,
            laid_widths: LaidWidths::default(),
        };
        one.apply_one(op, &mut DirtySet::default(), &mut Numbering::default())
            .ok()
    }

    /// Apply a single op to `self`, returning the op that would undo it.
    /// `numbering` carries the transaction's child names from one create to the
    /// next. An op may write before it refuses: [`Self::apply`] rolls back what
    /// was written, not what was meant.
    ///
    /// An edit that changes the mode a top-level frame picks by width — its
    /// size, its move to or from the top level, its making into a component —
    /// dirties every layer under it that reads a variable, as a `SetModes` does.
    fn apply_one(
        &mut self,
        op: &Operation,
        dirty: &mut DirtySet,
        numbering: &mut Numbering,
    ) -> Result<Operation, OpError> {
        let subject = match op {
            Operation::Reparent { id, .. } => Some(*id),
            _ => op.overwrites(),
        };
        let before = subject.and_then(|id| self.width_pick(id));
        // A frame with width queries: a resize can move what they pick.
        let queried =
            subject.filter(|id| self.nodes.get(id).is_some_and(|n| !n.queries.is_empty()));
        let picks = queried.map(|id| self.query_picks(id));
        let undo = self.apply_op(op, dirty, numbering)?;
        if let (Some(id), Some(was)) = (queried, picks)
            && self.query_picks(id) != was
        {
            self.dirty_readers_under(id, dirty);
        }
        if let Some(id) = subject
            && self.width_pick(id) != before
        {
            let mut stack = vec![id];
            while let Some(at) = stack.pop() {
                let Some(n) = self.nodes.get(&at) else {
                    continue;
                };
                if n.reads_variables() {
                    dirty.0.insert(at);
                }
                stack.extend(n.children().iter().copied());
            }
        }
        Ok(undo)
    }

    /// [`Self::apply_one`]'s operation itself.
    fn apply_op(
        &mut self,
        op: &Operation,
        dirty: &mut DirtySet,
        numbering: &mut Numbering,
    ) -> Result<Operation, OpError> {
        // A field setter writes its one node and never a name but `SetName`'s;
        // anything structural can add, remove or move a child.
        let keeps_names = match op {
            Operation::CreateNode { .. } => true,
            Operation::SetName { .. } => false,
            _ => op.overwrites().is_some(),
        };
        if !keeps_names {
            numbering.forget();
        }
        match op {
            Operation::CreateNode {
                id,
                parent,
                index,
                kind,
                transform,
                name,
            } => self.op_create(
                *id, *parent, *index, kind, *transform, name, dirty, numbering,
            ),
            Operation::DeleteNode { id } => self.op_delete(*id, dirty),
            Operation::InsertSubtree {
                nodes,
                parent,
                index,
            } => self.op_insert_subtree(nodes, *parent, *index, dirty),
            Operation::SetTransform { id, transform } => {
                self.op_set_transform(*id, *transform, dirty)
            }
            Operation::Reparent {
                id,
                new_parent,
                index,
            } => self.op_reparent(*id, *new_parent, *index, dirty),
            Operation::Reorder { id, index } => self.op_reorder(*id, *index, dirty),
            Operation::SetGeometry { id, geometry } => self.op_set_geometry(*id, geometry, dirty),
            Operation::SetText {
                id,
                content,
                spans,
                para_spans,
            } => self.op_set_text(*id, content, spans, para_spans, dirty),
            Operation::SetTextStyle { id, style, spans } => {
                self.op_set_text_style(*id, style, spans.as_ref(), dirty)
            }
            Operation::SetTextSpans { id, spans } => self.op_set_text_spans(*id, spans, dirty),
            Operation::SetParagraphStyle {
                id,
                paragraph,
                spans,
            } => self.op_set_paragraph_style(*id, paragraph, spans.as_ref(), dirty),
            Operation::SetParagraphSpans { id, spans } => {
                self.op_set_paragraph_spans(*id, spans, dirty)
            }
            Operation::SetBlockStyle { id, block } => self.op_set_block_style(*id, *block, dirty),
            Operation::SetName { id, name } => self.op_set_name(*id, name, dirty),
            Operation::SetVisible { id, visible } => self.op_set_visible(*id, *visible, dirty),
            Operation::SetLocked { id, locked } => self.op_set_locked(*id, *locked, dirty),
            Operation::SetProportionsLocked { id, locked } => {
                self.op_set_proportions_locked(*id, *locked, dirty)
            }
            Operation::SetOpacity { id, opacity } => self.op_set_opacity(*id, *opacity, dirty),
            Operation::SetBlend { id, blend } => self.op_set_blend(*id, *blend, dirty),
            Operation::SetPivot { id, pivot } => self.op_set_pivot(*id, *pivot, dirty),
            Operation::SetClip { id, clip } => self.op_set_clip(*id, *clip, dirty),
            Operation::SetFillHiddenInExport { id, hidden } => {
                self.op_set_fill_hidden_in_export(*id, *hidden)
            }
            Operation::SetMask { id, mask } => self.op_set_mask(*id, *mask, dirty),
            Operation::SetMaskMode { id, mode } => self.op_set_mask_mode(*id, *mode, dirty),
            Operation::SetMaskInverted { id, inverted } => {
                self.op_set_mask_inverted(*id, *inverted, dirty)
            }
            Operation::SetFillRule { id, rule } => self.op_set_fill_rule(*id, *rule, dirty),
            Operation::SetFills { id, fills } => self.op_set_fills(*id, fills, dirty),
            Operation::SetStrokes { id, strokes } => self.op_set_strokes(*id, strokes, dirty),
            Operation::SetEffects { id, effects } => self.op_set_effects(*id, effects, dirty),
            Operation::SetExports { id, exports } => self.op_set_exports(*id, exports, dirty),
            Operation::SetReactions { id, reactions } => {
                self.op_set_reactions(*id, reactions, dirty)
            }
            Operation::SetPlay { id, play } => self.op_set_play(*id, play, dirty),
            Operation::SetTracks { id, tracks } => self.op_set_tracks(*id, tracks, dirty),
            Operation::SetTimeline { id, timeline } => self.op_set_timeline(*id, timeline, dirty),
            Operation::SetClock { id, clock } => self.op_set_clock(*id, clock, dirty),
            Operation::SetLayoutGrids { id, grids } => self.op_set_grids(*id, grids, dirty),
            Operation::SetInsets { id, insets } => self.op_set_insets(*id, insets, dirty),
            Operation::SetDisplay { id, display } => self.op_set_display(*id, display, dirty),
            Operation::SetLayoutItem { id, item } => self.op_set_layout_item(*id, item, dirty),
            Operation::SetComponent { id, component } => Ok(Operation::SetComponent {
                id: *id,
                component: self.swap_field(*id, *component, dirty, |n| &mut n.component)?,
            }),
            Operation::SetLink { id, link } => Ok(Operation::SetLink {
                id: *id,
                link: self.swap_field(*id, *link, dirty, |n| &mut n.link)?,
            }),
            Operation::SetSwap { id, swap } => Ok(Operation::SetSwap {
                id: *id,
                swap: self.swap_field(*id, *swap, dirty, |n| &mut n.swap)?,
            }),
            Operation::SetVariantSet { id, set } => Ok(Operation::SetVariantSet {
                id: *id,
                set: self.swap_field(*id, set.clone(), dirty, |n| &mut n.set)?,
            }),
            Operation::SetVariant { id, values } => Ok(Operation::SetVariant {
                id: *id,
                values: self.swap_field(*id, values.clone(), dirty, |n| &mut n.variant)?,
            }),
            // A key only pairs layers on a variant switch.
            Operation::SetLineage { id, lineage } => Ok(Operation::SetLineage {
                id: *id,
                lineage: self.swap_undrawn(*id, *lineage, |n| &mut n.lineage)?,
            }),
            Operation::SetProperties { id, props } => Ok(Operation::SetProperties {
                id: *id,
                props: self.swap_field(*id, props.clone(), dirty, |n| &mut n.props)?,
            }),
            Operation::SetPageGround { id, ground } => self.op_set_page_ground(*id, *ground),
            Operation::SetPageDraft { id, draft } => self.op_set_page_draft(*id, *draft),
            Operation::SetFlows { id, flows } => self.op_set_flows(*id, flows),
            Operation::SetPagePlay { id, play } => self.op_set_page_play(*id, play),
            Operation::SetPlayExport { settings } => {
                let old = std::mem::replace(&mut self.play_export, settings.clone());
                Ok(Operation::SetPlayExport { settings: old })
            }
            Operation::AddPage {
                id,
                index,
                name,
                ground,
                draft,
                modes,
                flows,
                play,
            } => self.op_add_page(
                *id, *index, name, *ground, *draft, modes, flows, play, dirty,
            ),
            Operation::RemovePage { id } => self.op_remove_page(*id, dirty),
            Operation::MovePage { id, index } => self.op_move_page(*id, *index),
            Operation::AddGuide { guide } => self.op_add_guide(*guide),
            Operation::RemoveGuide { id } => self.op_remove_guide(*id),
            Operation::SetGuidePosition { id, position } => {
                self.op_set_guide_position(*id, *position)
            }
            Operation::SetGuideColor { id, color } => self.op_set_guide_color(*id, *color),
            Operation::SetGuideScope {
                id,
                owner,
                position,
            } => self.op_set_guide_scope(*id, *owner, *position),
            Operation::AddImage { id, entry } => self.op_add_image(id.clone(), entry.clone()),
            Operation::RemoveImage { id } => self.op_remove_image(id.clone()),
            Operation::OpenVault { id } => self.op_open_vault(*id),
            Operation::CloseVault { id } => self.op_close_vault(*id),
            // A record of what a layer was, never drawn.
            Operation::SetDetachedFrom { id, from } => Ok(Operation::SetDetachedFrom {
                id: *id,
                from: self.swap_undrawn(*id, *from, |n| &mut n.detached_from)?,
            }),
            Operation::SetBrush { id, brush } => {
                let node = self.nodes.get(id).ok_or(OpError::NoSuchNode(*id))?;
                if let Some(link) = brush
                    && (link.of == *id || !crate::live_brush::runs_along(node.kind()))
                {
                    return Err(OpError::BrushForKind);
                }
                Ok(Operation::SetBrush {
                    id: *id,
                    brush: self.swap_field(*id, *brush, dirty, |n| &mut n.brush)?,
                })
            }
            Operation::SetOrigin { id, origin } => Ok(Operation::SetOrigin {
                id: *id,
                origin: self.swap_field(*id, origin.clone(), dirty, |n| &mut n.origin)?,
            }),
            Operation::AddVariable { var } => self.op_add_variable(var, dirty),
            Operation::RemoveVariable { id } => self.op_remove_variable(*id, dirty),
            Operation::SetVariable { var } => self.op_set_variable(var, dirty),
            Operation::SetKitModes { kit, modes } => self.op_set_kit_modes(kit, modes, dirty),
            Operation::SetVariableName { id, name } => self.op_set_variable_name(*id, name),
            Operation::SetVariableCell { id, mode, cell } => {
                self.op_set_variable_cell(*id, *mode, cell.clone(), dirty)
            }
            Operation::AddMode {
                collection,
                mode,
                index,
                cells,
            } => self.op_add_mode(*collection, mode, *index, cells, dirty),
            Operation::RemoveMode { id } => self.op_remove_mode(*id, dirty),
            Operation::AddCollection { collection, index } => {
                self.op_add_collection(collection, *index, dirty)
            }
            Operation::RemoveCollection { id } => self.op_remove_collection(*id, dirty),
            Operation::SetCollectionName { id, name } => {
                self.op_set_collection_name(*id, name, dirty)
            }
            Operation::SetBreakpoints { id, breakpoints } => {
                self.op_set_breakpoints(*id, breakpoints, dirty)
            }
            Operation::SetModeName { id, name } => self.op_set_mode_name(*id, name, dirty),
            // Written on any node, so `reset::state_ops` can state every node's
            // mode; *setting* one anywhere but a frame is refused at the commit
            // (`variable::check`), where a transaction is judged by where it ends.
            Operation::SetModes { id, modes } => {
                let node = self.nodes.get_mut(id).ok_or(OpError::NoSuchNode(*id))?;
                let mut modes = modes.clone();
                modes.sort();
                let old = std::mem::replace(&mut node.modes, modes);
                dirty.0.insert(*id);
                // Every bound layer under it now reads another column. A page has no
                // top-level layer above it to carry the change, so name them.
                let mut stack = vec![*id];
                while let Some(at) = stack.pop() {
                    let Some(n) = self.nodes.get(&at) else {
                        continue;
                    };
                    if n.reads_variables() {
                        dirty.0.insert(at);
                    }
                    stack.extend(n.children().iter().copied());
                }
                Ok(Operation::SetModes {
                    id: *id,
                    modes: old,
                })
            }
            // Written on any node, as `SetModes` is; refused anywhere but a frame
            // at the commit (`variable::check`).
            Operation::SetQueries { id, queries } => {
                let old = self.swap_field(*id, queries.clone(), dirty, |n| &mut n.queries)?;
                // Every bound layer inside may now read another column.
                self.dirty_readers_under(*id, dirty);
                Ok(Operation::SetQueries {
                    id: *id,
                    queries: old,
                })
            }
            Operation::SetCornerVars { id, vars } => Ok(Operation::SetCornerVars {
                id: *id,
                vars: self.swap_field(*id, *vars, dirty, |n| &mut n.corner_vars)?,
            }),
            Operation::SetSpacingVars { id, vars } => Ok(Operation::SetSpacingVars {
                id: *id,
                vars: self.swap_field(*id, *vars, dirty, |n| &mut n.spacing_vars)?,
            }),
            Operation::SetVisibleVar { id, var } => Ok(Operation::SetVisibleVar {
                id: *id,
                var: self.swap_field(*id, *var, dirty, |n| &mut n.visible_var)?,
            }),
            Operation::SetSizeVars { id, vars } => Ok(Operation::SetSizeVars {
                id: *id,
                vars: self.swap_field(*id, *vars, dirty, |n| &mut n.size_vars)?,
            }),
            Operation::SetTextVars { id, vars } => Ok(Operation::SetTextVars {
                id: *id,
                vars: self.swap_field(*id, *vars, dirty, |n| &mut n.text_vars)?,
            }),
            Operation::SetOpacityVar { id, var } => Ok(Operation::SetOpacityVar {
                id: *id,
                var: self.swap_field(*id, *var, dirty, |n| &mut n.opacity_var)?,
            }),
            Operation::AddStyle { style } => self.op_add_style(style),
            Operation::RemoveStyle { id } => self.op_remove_style(*id),
            Operation::SetStyleName { id, name } => self.op_set_style_name(*id, name),
            Operation::SetStyleValue { id, value } => self.op_set_style_value(*id, value),
            Operation::SetStyleOrigin { id, origin } => self.op_set_style_origin(*id, origin),
            Operation::AddScript { script, index } => self.op_add_script(script, *index),
            Operation::RemoveScript { id } => self.op_remove_script(*id),
            Operation::SetScriptName { id, name } => self.op_set_script_name(*id, name),
            Operation::SetScriptSource { id, source } => self.op_set_script_source(*id, source),
            // Nothing is dirtied: a description is never drawn.
            Operation::SetDescription { of, text } => {
                let slot = match of {
                    Described::Node(id) => {
                        &mut self
                            .nodes
                            .get_mut(id)
                            .ok_or(OpError::NoSuchNode(*id))?
                            .description
                    }
                    Described::Style(id) => {
                        &mut self
                            .styles
                            .styles
                            .get_mut(id)
                            .ok_or(OpError::NoSuchStyle(*id))?
                            .description
                    }
                    Described::Variable(id) => {
                        &mut self
                            .variables
                            .vars
                            .get_mut(id)
                            .ok_or(OpError::NoSuchVariable(*id))?
                            .description
                    }
                };
                let old = std::mem::replace(slot, text.clone());
                Ok(Operation::SetDescription { of: *of, text: old })
            }
            // Nothing is dirtied either: a link is never drawn.
            Operation::SetDocLink { id, url } => {
                if crate::node::web_link(url).ok().as_ref() != Some(url) {
                    return Err(OpError::BadDocLink);
                }
                Ok(Operation::SetDocLink {
                    id: *id,
                    url: self.swap_undrawn(*id, url.clone(), |n| &mut n.doc_link)?,
                })
            }
            // Nor by an annotation, which the artwork never draws.
            Operation::SetNote { id, text } => Ok(Operation::SetNote {
                id: *id,
                text: self.swap_undrawn(*id, text.clone(), |n| &mut n.note)?,
            }),
            // Nor by a credit, which is never drawn.
            Operation::SetCredit { id, credit } => {
                if credit.as_ref().is_some_and(|c| !c.is_well_formed()) {
                    return Err(OpError::BadCredit);
                }
                Ok(Operation::SetCredit {
                    id: *id,
                    credit: self.swap_undrawn(*id, credit.clone(), |n| &mut n.credit)?,
                })
            }
            // Nor by what a layer is in code, which only the code export reads.
            Operation::SetElement { id, element } => {
                let node = self.nodes.get(id).ok_or(OpError::NoSuchNode(*id))?;
                if let Some(e) = element
                    && !crate::element::offered(&node.kind).is_some_and(|o| o.contains(e))
                {
                    return Err(OpError::ElementForKind);
                }
                Ok(Operation::SetElement {
                    id: *id,
                    element: self.swap_undrawn(*id, *element, |n| &mut n.element)?,
                })
            }
            Operation::SetChart { id, chart } => self.op_set_chart(*id, chart),
            Operation::SetChartParts {
                id,
                parts,
                at,
                ground,
            } => self.op_set_chart_parts(*id, parts, *at, *ground),
            Operation::SetList { id, list } => self.op_set_list(*id, list),
            Operation::SetDataSet { id, set } => self.op_set_data_set(*id, set),
            Operation::InsertDataSet { set, index } => self.op_insert_data_set(set, *index),
            Operation::SetHref { id, href } => {
                if !crate::element::is_href(href) {
                    return Err(OpError::BadHref);
                }
                Ok(Operation::SetHref {
                    id: *id,
                    href: self.swap_undrawn(*id, href.clone(), |n| &mut n.href)?,
                })
            }
            Operation::SetFillStyle { id, style } => Ok(Operation::SetFillStyle {
                id: *id,
                style: self.swap_field(*id, *style, dirty, |n| &mut n.styles.fills)?,
            }),
            Operation::SetStrokeStyle { id, style } => Ok(Operation::SetStrokeStyle {
                id: *id,
                style: self.swap_field(*id, *style, dirty, |n| &mut n.styles.strokes)?,
            }),
            Operation::SetEffectsStyle { id, style } => Ok(Operation::SetEffectsStyle {
                id: *id,
                style: self.swap_field(*id, *style, dirty, |n| &mut n.styles.effects)?,
            }),
            Operation::SetTypeStyle { id, style } => Ok(Operation::SetTypeStyle {
                id: *id,
                style: self.swap_field(*id, *style, dirty, |n| &mut n.styles.text)?,
            }),
            Operation::SetLayoutStyle { id, style } => Ok(Operation::SetLayoutStyle {
                id: *id,
                style: self.swap_field(*id, *style, dirty, |n| &mut n.styles.layout)?,
            }),
            Operation::SetChartStyle { id, style } => Ok(Operation::SetChartStyle {
                id: *id,
                style: self.swap_field(*id, *style, dirty, |n| &mut n.styles.chart)?,
            }),
        }
    }
}

/// A whole-tree rule a document breaks, at the node that breaks it.
pub(crate) enum TreeBreak {
    Link(NodeId, crate::component::LinkRule),
    Chart(NodeId, crate::chart::PlacementRule),
    Vault(NodeId, crate::kit::VaultRule),
}

impl std::fmt::Display for TreeBreak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TreeBreak::Link(id, rule) => write!(f, "node {id:?} {rule}"),
            TreeBreak::Chart(id, rule) => write!(f, "node {id:?} {rule}"),
            TreeBreak::Vault(id, rule) => write!(f, "node {id:?} {rule}"),
        }
    }
}

/// The rules over the whole tree that both [`Document::apply`] (after the last
/// op) and the loader hold a document to, in one list so neither door misses
/// one:
/// - the components': every link resolves, a main is a frame or a group outside
///   any main or instance, an instance's nodes belong to it, no main holds an
///   instance of itself;
/// - where a chart may sit, and no guide in `guide_owners` on one of its parts;
/// - the vault's: an origin on every vault node and on nothing else, a main or
///   a set at each of its children, no origin on two of its mains.
///
/// Whole-document rather than over the dirtied nodes, because a write dirties
/// the node it writes, not the instance or chart below it that it breaks.
pub(crate) fn tree_rules(
    nodes: &FxHashMap<NodeId, crate::node::Node>,
    vault: Option<NodeId>,
    guide_owners: impl IntoIterator<Item = NodeId>,
) -> Result<(), TreeBreak> {
    crate::component::check(nodes).map_err(|(id, rule)| TreeBreak::Link(id, rule))?;
    crate::chart::check(nodes, vault, guide_owners)
        .map_err(|(id, rule)| TreeBreak::Chart(id, rule))?;
    crate::kit::check(nodes, vault).map_err(|(id, rule)| TreeBreak::Vault(id, rule))
}

/// A transaction being applied in place ([`Document::apply`]). Dropped without
/// [`Self::commit`] — refused, or unwinding from a panic — it puts the document
/// back as it was.
struct InPlace<'a> {
    doc: &'a mut Document,
    /// The tables besides the nodes that an operation can write, as they were;
    /// `None` once committed. The nodes are journaled by their own table.
    tables: Option<Tables>,
    /// The whole document as it was, which a rollback must equal. Debug builds
    /// only: it is the clone this type exists to avoid.
    #[cfg(debug_assertions)]
    before: Document,
}

/// Every field of a [`Document`] an operation can write, except the nodes.
/// `meta`, `published` and `schema_version` are not here: no operation reaches
/// them, which the debug comparison in [`InPlace`]'s rollback checks.
struct Tables {
    pages: Vec<crate::page::Page>,
    vault: Option<NodeId>,
    guides: Vec<Guide>,
    images: FxHashMap<ImageId, ImageEntry>,
    variables: crate::variable::Variables,
    styles: crate::style::Styles,
    scripts: Vec<crate::script::Script>,
    /// `None` when the transaction holds no data-set operation, the only ones
    /// that write the data sets: their rows are the one table large enough
    /// that copying it on every commit would cost.
    data: Option<Vec<crate::list::DataSet>>,
    play_export: crate::prototype::PlayExport,
}

impl<'a> InPlace<'a> {
    fn open(doc: &'a mut Document, tx: &Transaction) -> Self {
        let writes_data = tx.0.iter().any(|op| {
            matches!(
                op,
                Operation::SetDataSet { .. } | Operation::InsertDataSet { .. }
            )
        });
        let tables = Tables {
            pages: doc.pages.clone(),
            vault: doc.vault,
            guides: doc.guides.clone(),
            images: doc.images.clone(),
            variables: doc.variables.clone(),
            styles: doc.styles.clone(),
            scripts: doc.scripts.clone(),
            data: writes_data.then(|| doc.data.clone()),
            play_export: doc.play_export.clone(),
        };
        #[cfg(debug_assertions)]
        let before = doc.clone();
        doc.nodes.open_journal();
        Self {
            doc,
            tables: Some(tables),
            #[cfg(debug_assertions)]
            before,
        }
    }

    fn commit(mut self) {
        self.doc.nodes.commit();
        self.tables = None;
    }
}

impl Drop for InPlace<'_> {
    fn drop(&mut self) {
        let Some(tables) = self.tables.take() else {
            return;
        };
        let doc = &mut *self.doc;
        doc.nodes.roll_back();
        doc.pages = tables.pages;
        doc.vault = tables.vault;
        doc.guides = tables.guides;
        doc.images = tables.images;
        doc.variables = tables.variables;
        doc.styles = tables.styles;
        doc.scripts = tables.scripts;
        if let Some(data) = tables.data {
            doc.data = data;
        }
        doc.play_export = tables.play_export;
        // Not while unwinding: a second panic would abort.
        #[cfg(debug_assertions)]
        if !std::thread::panicking() && *doc != self.before {
            let nodes: Vec<NodeId> = doc
                .nodes
                .keys()
                .chain(
                    self.before
                        .nodes
                        .keys()
                        .filter(|id| !doc.nodes.contains_key(id)),
                )
                .filter(|id| doc.nodes.get(id) != self.before.nodes.get(id))
                .copied()
                .take(8)
                .collect();
            panic!("a refused transaction was not rolled back exactly; nodes differing: {nodes:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    //! `InsertSubtree` validation. In-crate because the tests build a `Node` by
    //! struct literal (`pub(crate)` fields) to synthesize malformed subtrees that
    //! capture + remap can never produce but an MCP write tool, an importer or a
    //! paste could.

    use super::*;
    use crate::id::IdSource;
    use crate::io::MAX_TREE_DEPTH;
    use crate::node::{BlendMode, Fill, FillRule, MaskMode, Node, NodeKind, Paint, Pivot, Stroke};
    use crate::op::GeometryPatch;
    use kurbo::{Affine, RoundedRectRadii};
    use kurbo::{Point, Size, Vec2};

    fn base() -> (Document, NodeId, NodeId) {
        let mut ids = IdSource::new(0x5EED);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let ab = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: ab,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 100.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("seed");
        (doc, root, ab)
    }

    /// `ancestors` walks nearest first, and a parent cycle in uncertified
    /// stored nodes ends the walk at the node count.
    ///
    /// flip: `Ancestors::next` without its `left` count → the cycle never ends
    /// and the `take` bound reads more than "bounded".
    #[test]
    fn ancestors_walk_up_nearest_first_and_stop_on_a_cycle() {
        let (mut doc, root, ab) = base();
        assert_eq!(doc.ancestors(ab).collect::<Vec<_>>(), vec![root]);
        assert_eq!(
            doc.self_and_ancestors(ab).collect::<Vec<_>>(),
            vec![ab, root]
        );
        let mut ids = IdSource::new(0xC1);
        let (a, b) = (ids.mint(), ids.mint());
        doc.nodes
            .insert(a, node(a, Some(b), vec![b], NodeKind::Group));
        doc.nodes
            .insert(b, node(b, Some(a), vec![a], NodeKind::Group));
        let n = doc.nodes.len();
        assert_eq!(doc.ancestors(a).take(n + 10).count(), n, "bounded");
    }

    fn node(id: NodeId, parent: Option<NodeId>, children: Vec<NodeId>, kind: NodeKind) -> Node {
        Node {
            id,
            parent,
            children,
            blend: BlendMode::default_for(&kind),
            kind,
            transform: Affine::IDENTITY,
            name: "n".into(),
            visible: true,
            locked: false,
            proportions_locked: false,
            opacity: 1.0,
            clip: false,
            fill_hidden_in_export: false,
            mask: false,
            mask_mode: MaskMode::default(),
            mask_inverted: false,
            fill_rule: FillRule::default(),
            paint: Paint::default(),
            pivot: None,
            exports: Vec::new(),
            effects: Vec::new(),
            grids: Vec::new(),
            insets: Default::default(),
            display: None,
            item: Default::default(),
            component: false,
            link: None,
            swap: None,
            lineage: None,
            set: None,
            variant: Vec::new(),
            props: Vec::new(),
            description: String::new(),
            doc_link: String::new(),
            note: String::new(),
            credit: None,
            chart: None,
            list: None,
            element: None,
            href: String::new(),
            reactions: Vec::new(),
            play: Default::default(),
            tracks: Vec::new(),
            timeline: None,
            clock: Default::default(),
            detached_from: None,
            brush: None,
            origin: None,
            modes: Vec::new(),
            queries: Vec::new(),
            corner_vars: Default::default(),
            spacing_vars: Default::default(),
            visible_var: None,
            size_vars: Default::default(),
            text_vars: Default::default(),
            opacity_var: None,
            styles: Default::default(),
        }
    }

    fn group(id: NodeId, parent: Option<NodeId>, children: Vec<NodeId>) -> Node {
        node(id, parent, children, NodeKind::Group)
    }

    fn insert(doc: &mut Document, nodes: Vec<Node>, parent: NodeId) -> Result<(), OpError> {
        let index = doc.get(parent).unwrap().children().len();
        doc.apply(&Transaction(vec![Operation::InsertSubtree {
            nodes,
            parent,
            index,
        }]))
        .map(|_| ())
    }

    fn card(id: NodeId, parent: NodeId) -> Node {
        node(
            id,
            Some(parent),
            vec![],
            NodeKind::Artboard {
                size: Size::new(10.0, 10.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
        )
    }

    /// A frame may sit in a group, and never under a boolean or a mask, inside an
    /// inserted subtree or above it (§15 D870, D876). Each parent–child pair in
    /// the refused cases is legal alone, so only the chain says no.
    ///
    /// flip: the `barred` seed forced to `false` → fails at "a mask above the
    /// paste"; `bars_frames` not carried down the walk → fails at "a boolean
    /// inside the paste".
    #[test]
    fn a_frame_in_an_inserted_subtree_is_refused_under_a_boolean_or_a_mask_only() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xAA);

        let (g, inner) = (ids.mint(), ids.mint());
        insert(
            &mut doc,
            vec![group(g, None, vec![inner]), card(inner, g)],
            ab,
        )
        .expect("a card in a group is a row of cards");

        let (b, g, inner) = (ids.mint(), ids.mint(), ids.mint());
        let nodes = vec![
            node(
                b,
                None,
                vec![g],
                NodeKind::Boolean {
                    op: crate::node::BoolOp::Union,
                },
            ),
            group(g, Some(b), vec![inner]),
            card(inner, g),
        ];
        let got = insert(&mut doc, nodes, ab);
        assert!(
            matches!(got, Err(OpError::ArtboardPlacement)),
            "a boolean inside the paste: {got:?}"
        );

        let masked = ids.mint();
        let mut m = group(masked, None, vec![]);
        m.mask = true;
        insert(&mut doc, vec![m], ab).expect("an empty mask group");
        let (g, inner) = (ids.mint(), ids.mint());
        let got = insert(
            &mut doc,
            vec![group(g, None, vec![inner]), card(inner, g)],
            masked,
        );
        assert!(
            matches!(got, Err(OpError::ArtboardPlacement)),
            "a mask above the paste: {got:?}"
        );
    }

    /// The other three doors hold the same rule (§15 D876): creating a frame under
    /// a mask, reparenting a group that holds a frame into a boolean, and turning
    /// such a group into a mask. The controls beside each say the refusals are
    /// about the frame.
    ///
    /// flip: each door's check disabled alone → fails at its own assertion
    /// ("create under a mask", "reparent into a boolean", "mask a group with a
    /// card in it").
    #[test]
    fn create_reparent_and_set_mask_refuse_a_frame_under_a_boolean_or_a_mask() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xAB);
        let (plain, masked, boolean, a, b) =
            (ids.mint(), ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let create = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let rect = || NodeKind::Rect {
            size: Size::new(5.0, 5.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let frame = || NodeKind::Artboard {
            size: Size::new(5.0, 5.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(plain, ab, NodeKind::Group),
            create(masked, ab, NodeKind::Group),
            create(a, masked, rect()),
            Operation::SetMask {
                id: masked,
                mask: true,
            },
            create(
                boolean,
                ab,
                NodeKind::Boolean {
                    op: crate::node::BoolOp::Union,
                },
            ),
            create(b, boolean, rect()),
        ]))
        .expect("the fixture");

        let (in_plain, in_masked) = (ids.mint(), ids.mint());
        assert!(
            doc.apply(&Transaction(vec![create(in_plain, plain, frame())]))
                .is_ok(),
            "the control: a frame in a plain group"
        );
        let got = doc.apply(&Transaction(vec![create(in_masked, masked, frame())]));
        assert!(
            matches!(got, Err(OpError::ArtboardPlacement)),
            "create under a mask: {got:?}"
        );

        let bare = ids.mint();
        doc.apply(&Transaction(vec![create(bare, ab, NodeKind::Group)]))
            .unwrap();
        doc.apply(&Transaction(vec![create(ids.mint(), bare, rect())]))
            .unwrap();
        assert!(
            doc.apply(&Transaction(vec![Operation::Reparent {
                id: bare,
                new_parent: boolean,
                index: 0,
            }]))
            .is_ok(),
            "the control: a group with no frame becomes an operand"
        );
        let got = doc.apply(&Transaction(vec![Operation::Reparent {
            id: plain,
            new_parent: boolean,
            index: 0,
        }]));
        assert!(
            matches!(got, Err(OpError::ArtboardPlacement)),
            "reparent into a boolean: {got:?}"
        );

        let got = doc.apply(&Transaction(vec![Operation::SetMask {
            id: plain,
            mask: true,
        }]));
        assert!(
            matches!(got, Err(OpError::ArtboardPlacement)),
            "mask a group with a card in it: {got:?}"
        );
    }

    #[test]
    fn rejects_a_root_kind_anywhere_in_the_subtree() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xBB);
        let (g, inner) = (ids.mint(), ids.mint());
        let nodes = vec![
            group(g, None, vec![inner]),
            node(inner, Some(g), vec![], NodeKind::Root),
        ];
        assert!(matches!(
            insert(&mut doc, nodes, ab),
            Err(OpError::WrongKindForOp)
        ));
    }

    #[test]
    fn rejects_a_child_listed_twice() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xCC);
        let (g, inner) = (ids.mint(), ids.mint());
        let nodes = vec![
            group(g, None, vec![inner, inner]),
            group(inner, Some(g), vec![]),
        ];
        assert!(matches!(
            insert(&mut doc, nodes, ab),
            Err(OpError::MalformedSubtree)
        ));
    }

    #[test]
    fn rejects_out_of_range_opacity() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xDD);
        let g = ids.mint();
        let mut n = group(g, None, vec![]);
        n.opacity = 2.0;
        assert!(matches!(
            insert(&mut doc, vec![n], ab),
            Err(OpError::BadOpacity)
        ));
    }

    /// This door refuses a non-finite pivot as it does the other coordinates
    /// (§15 D639); the value saves as `null` and kills the file on reload. The
    /// route is a paste (`io::clip`, OS-clipboard text no operation guard has
    /// seen), not only in-crate construction.
    ///
    /// Both variants, because `Normalized` holds a `Vec2` and `Local` a `Point`,
    /// and a guard written against one misses the other.
    ///
    /// flip: the clause in `op_insert_subtree`'s field loop → fails at
    /// "Normalized(…) was inserted"; only `Pivot::is_finite`'s `Local` arm →
    /// fails at "Local(…) was inserted".
    #[test]
    fn insert_subtree_refuses_a_non_finite_pivot() {
        for bad in [
            Pivot::Normalized(Vec2::new(0.5, f64::NAN)),
            Pivot::Local(Point::new(f64::INFINITY, 0.0)),
        ] {
            let (mut doc, _root, ab) = base();
            let mut ids = IdSource::new(0xDE);
            let g = ids.mint();
            let mut n = group(g, None, vec![]);
            n.pivot = Some(bad);
            assert!(
                matches!(insert(&mut doc, vec![n], ab), Err(OpError::NonFinite)),
                "{bad:?} was inserted"
            );
            assert!(!doc.contains(g), "{bad:?} left the node behind");
        }
    }

    /// The pivot arm's twin for effects (§15 D641): an infinite blur radius makes
    /// `effect::escaped` report no escape at all, before any file is written.
    ///
    /// flip: the `Effect::is_finite` clause in the field loop → fails at the
    /// `NonFinite` assertion; `op_set_effects`' own guard does not cover this door.
    #[test]
    fn insert_subtree_refuses_a_non_finite_effect() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xEF);
        let g = ids.mint();
        let mut n = group(g, None, vec![]);
        n.effects = crate::item::keyed_by_position([crate::Effect::new(
            crate::EffectKind::layer_blur(f64::INFINITY),
        )]);
        assert!(matches!(
            insert(&mut doc, vec![n], ab),
            Err(OpError::NonFinite)
        ));
        assert!(!doc.contains(g));
    }

    /// Both effect doors refuse a blur past `effect::MAX_BLUR` and take one at
    /// it, and take any in a history step. Flip: either `blur_within_cap` check
    /// removed → that door's `Err` assertion fails; its `!self.restoring` removed
    /// → that door's history-step `expect` fails.
    #[test]
    fn a_blur_past_the_cap_is_refused_at_both_doors() {
        let blur = |radius| {
            crate::item::keyed_by_position([crate::Effect::new(crate::EffectKind::layer_blur(
                radius,
            ))])
        };
        let shadow = |b| {
            crate::item::keyed_by_position([crate::Effect::new(crate::EffectKind::DropShadow(
                crate::Shadow {
                    blur: b,
                    ..crate::Shadow::default()
                },
            ))])
        };
        let cap = crate::effect::MAX_BLUR;
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xF0);
        let g = ids.mint();
        insert(&mut doc, vec![group(g, None, vec![])], ab).expect("a group");
        let set = |doc: &mut Document, effects| {
            doc.apply(&Transaction(vec![Operation::SetEffects { id: g, effects }]))
        };
        set(&mut doc, blur(cap)).expect("a blur at the cap");
        set(&mut doc, shadow(cap)).expect("a shadow at the cap");
        assert!(matches!(
            set(&mut doc, blur(cap + 1.0)),
            Err(OpError::BlurTooLarge)
        ));
        assert!(matches!(
            set(&mut doc, shadow(1e30)),
            Err(OpError::BlurTooLarge)
        ));

        let h = ids.mint();
        let mut n = group(h, None, vec![]);
        n.effects = blur(1e30);
        assert!(matches!(
            insert(&mut doc, vec![n.clone()], ab),
            Err(OpError::BlurTooLarge)
        ));
        assert!(!doc.contains(h));

        // A history step puts back what the document held, so neither door
        // refuses one.
        let restore = |doc: &mut Document, op| doc.apply_restoring(&Transaction(vec![op]));
        restore(
            &mut doc,
            Operation::SetEffects {
                id: g,
                effects: blur(cap + 1.0),
            },
        )
        .expect("SetEffects in a history step");
        restore(
            &mut doc,
            Operation::InsertSubtree {
                parent: ab,
                index: 0,
                nodes: vec![n],
            },
        )
        .expect("InsertSubtree in a history step");
        assert!(doc.contains(h));
    }

    /// A create, a geometry patch, a transform and a pivot past
    /// `limits::GEOMETRY_LIMIT` land at it rather than being refused, and undo puts
    /// back what was there.
    /// flip: `op_create` without `clamp_geometry` → fails at "the created size".
    #[test]
    fn oversized_geometry_lands_at_the_limit_through_the_operations() {
        let lim = crate::limits::GEOMETRY_LIMIT;
        let (mut doc, _root, ab) = base();
        let e = IdSource::new(0xC1A).mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: e,
            parent: ab,
            index: 0,
            kind: NodeKind::Ellipse {
                size: Size::new(1e50, 10.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((-1e50, 5.0))),
            name: None,
        }]))
        .expect("an oversized ellipse is clamped, not refused");
        let n = doc.get(e).unwrap();
        assert_eq!(
            n.kind.box_size(),
            Some(Size::new(lim, 10.0)),
            "the created size"
        );
        assert_eq!(
            n.transform().translation(),
            Vec2::new(-lim, 5.0),
            "the created position"
        );

        let before = doc.get(e).unwrap().clone();
        let out = doc
            .apply(&Transaction(vec![
                Operation::SetGeometry {
                    id: e,
                    geometry: GeometryPatch::Size(Size::new(3.0, 1e300)),
                },
                Operation::SetTransform {
                    id: e,
                    transform: Affine::scale(1e9),
                },
                Operation::SetPivot {
                    id: e,
                    pivot: Some(Pivot::Local(Point::new(1e40, -2.0))),
                },
            ]))
            .expect("clamped, not refused");
        let n = doc.get(e).unwrap();
        assert_eq!(n.kind.box_size(), Some(Size::new(3.0, lim)), "the patch");
        assert_eq!(n.transform(), Affine::scale(lim), "the transform");
        assert_eq!(
            n.pivot(),
            Some(Pivot::Local(Point::new(lim, -2.0))),
            "the pivot"
        );

        doc.apply(&out.inverse).expect("undo");
        assert_eq!(
            doc.get(e).unwrap(),
            &before,
            "undo puts back the old values"
        );
    }

    /// A subtree inserted with a path point and a transform past the limit, a
    /// paste's or an MCP write's door, lands at it.
    /// flip: `op_insert_subtree` without `clamp_geometry` → fails at "the path".
    #[test]
    fn an_inserted_subtree_lands_at_the_limit() {
        let lim = crate::limits::GEOMETRY_LIMIT;
        let (mut doc, _root, ab) = base();
        let p = IdSource::new(0xC1B).mint();
        let mut path = kurbo::BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((2e6, 10.0));
        path.line_to((2e6, -10.0));
        path.close_path();
        let mut n = node(
            p,
            None,
            vec![],
            NodeKind::Path {
                path,
                corner_radii: vec![],
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::default(),
            },
        );
        n.transform = Affine::translate((0.0, 7e9));
        insert(&mut doc, vec![n], ab).expect("clamped, not refused");
        let n = doc.get(p).unwrap();
        let NodeKind::Path { path, .. } = &n.kind else {
            unreachable!()
        };
        assert_eq!(
            path.elements()[1],
            kurbo::PathEl::LineTo(Point::new(lim, 10.0)),
            "the path"
        );
        assert_eq!(
            n.transform().translation(),
            Vec2::new(0.0, lim),
            "the transform"
        );
    }

    /// A file written with a size and a position past the limit opens at it.
    /// flip: `normalize_kind` without `clamp_geometry` → fails at "the loaded size".
    #[test]
    fn a_file_past_the_limit_loads_at_the_limit() {
        let lim = crate::limits::GEOMETRY_LIMIT;
        let (mut doc, _root, ab) = base();
        let e = IdSource::new(0xC1C).mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: e,
            parent: ab,
            index: 0,
            kind: NodeKind::Ellipse {
                size: Size::new(4321.0, 10.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((8765.0, 0.0))),
            name: None,
        }]))
        .expect("an ellipse");
        let json = String::from_utf8(crate::io::save(&doc).unwrap()).unwrap();
        assert_eq!(
            json.matches("4321.0").count(),
            1,
            "the width is in the file"
        );
        assert_eq!(json.matches("8765.0").count(), 1, "the x is in the file");
        let loaded = crate::io::load(
            json.replace("4321.0", "1e50")
                .replace("8765.0", "-1e300")
                .as_bytes(),
        )
        .expect("it loads");
        let n = loaded.get(e).unwrap();
        assert_eq!(
            n.kind.box_size(),
            Some(Size::new(lim, 10.0)),
            "the loaded size"
        );
        assert_eq!(
            n.transform().translation(),
            Vec2::new(-lim, 0.0),
            "the loaded position"
        );
    }

    /// A rect carrying a stroke and a flex layout, both with every length set to
    /// `v`.
    fn stroked_flex(id: NodeId, v: f64) -> Node {
        use crate::container::{Display, Flex};
        let mut n = node(
            id,
            None,
            vec![],
            NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
        );
        n.paint.strokes = crate::item::keyed_by_position([Stroke {
            width: v,
            dashes: vec![v, 2.0],
            ..Stroke::default()
        }]);
        n.display = Some(Display::Flex(Flex {
            row_gap: v,
            padding: [v, 0.0, 0.0, 0.0],
            ..Flex::default()
        }));
        n
    }

    /// The stroke width and the first padding of `id`'s stored values.
    fn stroke_and_padding(doc: &Document, id: NodeId) -> (f64, f64) {
        let n = doc.get(id).unwrap();
        let pad = n.display().map_or(f64::NAN, |d| d.spacing()[2]);
        (n.paint().strokes[0].value.width, pad)
    }

    /// Strokes, layouts, insets, item sizes and a strokes style written past their
    /// limits land at them rather than being refused.
    /// flip: `op_set_strokes` without `clamp_lengths` → fails at "the stroke width".
    #[test]
    fn oversized_strokes_and_layout_land_at_their_limits_through_the_operations() {
        use crate::container::{Dimension, Insets, LayoutItem, LengthPct};
        use crate::node::MAX_STROKE_WIDTH;
        let lim = crate::limits::GEOMETRY_LIMIT;
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xC1D);
        let r = ids.mint();
        insert(&mut doc, vec![stroked_flex(r, 1.0)], ab).expect("a rect");
        let big = stroked_flex(r, 1e50);
        let style = ids.mint_style();
        doc.apply(&Transaction(vec![
            Operation::SetStrokes {
                id: r,
                strokes: big.paint.strokes.clone(),
            },
            Operation::SetDisplay {
                id: r,
                display: big.display.clone(),
            },
            Operation::SetLayoutItem {
                id: r,
                item: LayoutItem {
                    width: Dimension::Px(1e50),
                    ..LayoutItem::default()
                },
            },
            Operation::SetInsets {
                id: r,
                insets: Insets {
                    top: Some(LengthPct::Px(-1e50)),
                    ..Insets::default()
                },
            },
            Operation::AddStyle {
                style: crate::style::Style {
                    id: style,
                    name: "wide".into(),
                    value: crate::style::StyleValue::Strokes(big.paint.strokes.clone()),
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("clamped, not refused");

        let n = doc.get(r).unwrap();
        let stroke = &n.paint().strokes[0].value;
        assert_eq!(stroke.width, MAX_STROKE_WIDTH, "the stroke width");
        assert_eq!(stroke.dashes, vec![MAX_STROKE_WIDTH, 2.0], "the dashes");
        let d = n.display().unwrap();
        assert_eq!(d.spacing()[1], lim, "the row gap");
        assert_eq!(stroke_and_padding(&doc, r).1, lim, "the padding");
        assert_eq!(n.item().width, Dimension::Px(lim), "the item width");
        assert_eq!(n.insets.top, Some(LengthPct::Px(-lim)), "the inset");
        let crate::style::StyleValue::Strokes(s) = &doc.styles.styles[&style].value else {
            unreachable!()
        };
        assert_eq!(s[0].value.width, MAX_STROKE_WIDTH, "the style's stroke");
    }

    /// A subtree inserted with a stroke and a layout past their limits lands at
    /// them.
    /// flip: `op_insert_subtree` without the strokes' `clamp_lengths` → fails at
    /// "the stroke width".
    #[test]
    fn an_inserted_subtree_holds_strokes_and_layout_to_their_limits() {
        let (mut doc, _root, ab) = base();
        let r = IdSource::new(0xC1E).mint();
        insert(&mut doc, vec![stroked_flex(r, 1e50)], ab).expect("clamped, not refused");
        let (width, pad) = stroke_and_padding(&doc, r);
        assert_eq!(width, crate::node::MAX_STROKE_WIDTH, "the stroke width");
        assert_eq!(pad, crate::limits::GEOMETRY_LIMIT, "the padding");
    }

    /// A file written with a stroke and a padding past their limits opens at them.
    /// flip: the node DTO's conversion without the strokes' `clamp_lengths` →
    /// fails at "the loaded stroke width".
    #[test]
    fn a_file_with_strokes_and_layout_past_their_limits_loads_at_them() {
        let (mut doc, _root, ab) = base();
        let r = IdSource::new(0xC1F).mint();
        insert(&mut doc, vec![stroked_flex(r, 4321.0)], ab).expect("a rect");
        let json = String::from_utf8(crate::io::save(&doc).unwrap()).unwrap();
        assert_eq!(
            json.matches("4321.0").count(),
            4,
            "width, dash, gap and padding are in the file"
        );
        let loaded = crate::io::load(json.replace("4321.0", "1e50").as_bytes()).expect("it loads");
        let (width, pad) = stroke_and_padding(&loaded, r);
        assert_eq!(
            width,
            crate::node::MAX_STROKE_WIDTH,
            "the loaded stroke width"
        );
        assert_eq!(pad, crate::limits::GEOMETRY_LIMIT, "the loaded padding");
    }

    /// A write past the limit onto a layer already at it changes nothing, so a
    /// nudge or a drag at the edge is no undo step.
    /// flip: `changes_nothing`'s `SetTransform` arm comparing the raw transform →
    /// fails at "a nudge past the limit".
    #[test]
    fn a_write_past_the_limit_onto_a_layer_at_it_changes_nothing() {
        let lim = crate::limits::GEOMETRY_LIMIT;
        let (mut doc, _root, ab) = base();
        let r = IdSource::new(0xC20).mint();
        let mut n = stroked_flex(r, 1e50);
        n.transform = Affine::translate((lim, 0.0));
        insert(&mut doc, vec![n.clone()], ab).expect("a rect at the limit");
        let nudge = Operation::SetTransform {
            id: r,
            transform: Affine::translate((lim + 1.0, 0.0)),
        };
        assert!(nudge.changes_nothing(&doc), "a nudge past the limit");
        let strokes = Operation::SetStrokes {
            id: r,
            strokes: n.paint.strokes.clone(),
        };
        assert!(strokes.changes_nothing(&doc), "a stroke past the limit");
        let display = Operation::SetDisplay {
            id: r,
            display: n.display.clone(),
        };
        assert!(display.changes_nothing(&doc), "a gap past the limit");
        let back = Operation::SetTransform {
            id: r,
            transform: Affine::translate((lim - 1.0, 0.0)),
        };
        assert!(
            !back.changes_nothing(&doc),
            "control: a nudge back is a change"
        );
    }

    /// A whole text style past `typography::MAX_FONT_SIZE` lands at it through a
    /// create and through `SetTextStyle`, a span the clamp makes default goes,
    /// and a write past the limit onto a style at it changes nothing.
    /// flip: `op_set_text_style` storing the style unclamped → fails at "the set
    /// size".
    #[test]
    fn a_whole_text_style_is_held_to_the_font_size_limit() {
        use crate::typography::{CharAttr, CharSpans, MAX_FONT_SIZE, Span};
        let (mut doc, _root, ab) = base();
        let t = IdSource::new(0xC21).mint();
        let huge = crate::TextStyle {
            font_size: 1e9,
            ..Default::default()
        };
        let spans = CharSpans::from_parts(
            vec![Span {
                start: 0,
                end: 3,
                attr: CharAttr::Size(5e9),
            }],
            &huge,
        );
        assert!(
            !spans.is_empty(),
            "the fixture's span differs from its style"
        );
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: t,
            parent: ab,
            index: 0,
            kind: NodeKind::Text {
                content: "some words".into(),
                style: Box::new(huge.clone()),
                spans,
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: crate::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("an oversized style is clamped, not refused");
        let stored = |doc: &Document| match &doc.get(t).unwrap().kind {
            NodeKind::Text { style, spans, .. } => (style.font_size, spans.is_empty()),
            _ => unreachable!(),
        };
        assert_eq!(stored(&doc), (MAX_FONT_SIZE, true), "the created size");

        let small = crate::TextStyle {
            font_size: 24.0,
            ..Default::default()
        };
        let set = |style: &crate::TextStyle| Operation::SetTextStyle {
            id: t,
            style: style.clone(),
            spans: None,
        };
        assert!(set(&huge).changes_nothing(&doc), "a size past the limit");
        doc.apply(&Transaction(vec![set(&small)])).unwrap();
        assert!(!set(&huge).changes_nothing(&doc), "control: a change");
        doc.apply(&Transaction(vec![set(&huge)])).unwrap();
        assert_eq!(stored(&doc).0, MAX_FONT_SIZE, "the set size");
        let negative = crate::TextStyle {
            font_size: -5.0,
            ..Default::default()
        };
        doc.apply(&Transaction(vec![set(&negative)])).unwrap();
        assert_eq!(stored(&doc).0, 0.0, "a negative size lands at 0");
    }

    /// A text number that is not finite is refused at every text door, and the
    /// document still saves and loads: `serde_json` writes it as `null`.
    /// flip: `op_set_text_style` without its `is_finite` check → fails at
    /// "SetTextStyle".
    #[test]
    fn a_non_finite_text_number_is_refused() {
        use crate::typography::{
            CharAttr, CharSpans, Length, ParaAttr, ParaSpans, ParagraphStyle, Span,
        };
        let (mut doc, _root, ab) = base();
        let t = IdSource::new(0xC22).mint();
        let text = |style: crate::TextStyle| NodeKind::Text {
            content: "some words".into(),
            style: Box::new(style),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing: crate::TextSizing::Auto,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let nan = crate::TextStyle {
            font_size: f64::NAN,
            ..Default::default()
        };
        let create = |kind| Operation::CreateNode {
            id: t,
            parent: ab,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        assert!(
            matches!(
                doc.apply(&Transaction(vec![create(text(nan.clone()))])),
                Err(OpError::NonFinite)
            ),
            "CreateNode"
        );
        doc.apply(&Transaction(vec![create(text(Default::default()))]))
            .expect("control: a finite text");

        let default = crate::TextStyle::default();
        let char_spans = |attr| {
            CharSpans::from_parts(
                vec![Span {
                    start: 0,
                    end: 3,
                    attr,
                }],
                &default,
            )
        };
        let para_spans = |attr| {
            ParaSpans::from_parts(
                vec![Span {
                    start: 0,
                    end: 3,
                    attr,
                }],
                &ParagraphStyle::default(),
            )
        };
        let refused = [
            (
                "SetTextStyle",
                Operation::SetTextStyle {
                    id: t,
                    style: nan,
                    spans: None,
                },
            ),
            (
                "SetTextSpans",
                Operation::SetTextSpans {
                    id: t,
                    spans: char_spans(CharAttr::LetterSpacing(Length::Px(f64::INFINITY))),
                },
            ),
            (
                "SetText",
                Operation::SetText {
                    id: t,
                    content: "some words".into(),
                    spans: char_spans(CharAttr::Size(f64::NAN)),
                    para_spans: Default::default(),
                },
            ),
            (
                "SetParagraphStyle",
                Operation::SetParagraphStyle {
                    id: t,
                    paragraph: ParagraphStyle {
                        indent: Length::Em(f64::NAN),
                        ..Default::default()
                    },
                    spans: None,
                },
            ),
            (
                "SetParagraphSpans",
                Operation::SetParagraphSpans {
                    id: t,
                    spans: para_spans(ParaAttr::Spacing(Length::Px(f64::NAN))),
                },
            ),
        ];
        for (door, op) in refused {
            assert!(
                matches!(doc.apply(&Transaction(vec![op])), Err(OpError::NonFinite)),
                "{door}"
            );
        }
        let bytes = crate::io::save(&doc).expect("saves");
        crate::io::load(&bytes).expect("the document still loads");
    }

    /// A transform past the limit keeps its shape: the linear part is scaled as a
    /// whole, so a rotation keeps its angle and a matrix its handedness.
    /// flip: `clamp_affine` clamping each coefficient on its own → fails at "the
    /// angle".
    #[test]
    fn a_clamped_transform_keeps_its_shape() {
        use crate::limits::{GEOMETRY_LIMIT, clamp_affine};
        let turned = Affine::rotate(30f64.to_radians()) * Affine::scale(2e6);
        let [a, b, ..] = clamp_affine(turned).as_coeffs();
        assert!(
            (b.atan2(a).to_degrees() - 30.0).abs() < 1e-9,
            "the angle: {}",
            b.atan2(a).to_degrees()
        );
        let skewed = Affine::new([2e6, 1e6, 1e6, 0.6e6, 0.0, 0.0]);
        let clamped = clamp_affine(skewed);
        assert!(
            clamped.determinant().signum() == skewed.determinant().signum(),
            "the handedness"
        );
        assert!(
            clamped.as_coeffs()[..4]
                .iter()
                .all(|v| v.abs() <= GEOMETRY_LIMIT),
            "and within the limit"
        );
    }

    /// A clamped transform clamps to itself: a scale that rounds a coefficient
    /// an ulp past the limit is held to it, so a save, a load or an undo moves
    /// nothing.
    /// flip: `clamp_affine` without its per-coefficient clamp → fails at
    /// "within" for this value.
    #[test]
    fn clamping_a_transform_twice_moves_nothing() {
        use crate::limits::{GEOMETRY_LIMIT, clamp_affine};
        let t = Affine::new([26025969.84851452, 0.0, 0.0, 13012984.92425726, 0.0, 0.0]);
        let once = clamp_affine(t);
        assert!(
            once.as_coeffs()[..4]
                .iter()
                .all(|v| v.abs() <= GEOMETRY_LIMIT),
            "within: {once:?}"
        );
        assert_eq!(clamp_affine(once), once, "idempotent");
    }

    /// The pivot arm's twin for **paint** (§15 D831): `op_set_fills` and
    /// `op_set_strokes` ask `Brush::is_finite` (§15 D451), and so must this
    /// door, which a paste reaches.
    ///
    /// Five values, one per clause: a fill's colour, a stroke's brush, a stroke's
    /// `width`, a dash length, and a gradient's `opacity` (finite for
    /// `valid_opacity`, so refused only here, §15 D767). The stroke clauses are
    /// why this arm restates `op_set_strokes`' predicate.
    ///
    /// flip: the fills clause → fails at "fill was inserted"; the strokes clause
    /// → fails at the stroke cases; `s.width.is_finite()` alone → fails at
    /// "stroke width was inserted" with both brush cases green.
    #[test]
    fn insert_subtree_refuses_non_finite_paint() {
        let bad = peniko::Color::new([f32::NAN, 0.0, 0.0, 1.0]);
        let cases: Vec<(&str, Paint)> = vec![
            (
                "fill",
                Paint {
                    fills: crate::item::keyed_by_position([Fill {
                        brush: crate::Brush::Solid(bad).into(),
                        visible: true,
                    }]),
                    ..Paint::default()
                },
            ),
            (
                "stroke brush",
                Paint {
                    strokes: crate::item::keyed_by_position([Stroke {
                        brush: crate::Brush::Solid(bad).into(),
                        ..Stroke::default()
                    }]),
                    ..Paint::default()
                },
            ),
            (
                "stroke width",
                Paint {
                    strokes: crate::item::keyed_by_position([Stroke {
                        width: f64::INFINITY,
                        ..Stroke::default()
                    }]),
                    ..Paint::default()
                },
            ),
            (
                "dash length",
                Paint {
                    strokes: crate::item::keyed_by_position([Stroke {
                        dashes: vec![4.0, f64::NAN],
                        ..Stroke::default()
                    }]),
                    ..Paint::default()
                },
            ),
            (
                // The only case a clipboard payload can actually carry: JSON cannot
                // produce a non-finite `f64`, so the `NaN` cases above die at
                // `from_str`. `1e30` is finite and readable and refused only here
                // (§15 D767). Not `1e39`: the field is an `f32`, and `inf` would
                // be caught by the finiteness half, not the range half pinned here.
                "gradient opacity",
                Paint {
                    fills: crate::item::keyed_by_position([Fill {
                        brush: crate::Brush::Gradient({
                            let mut g =
                                crate::image::GradientBrush::from(peniko::Gradient::default());
                            g.opacity = 1e30;
                            g
                        })
                        .into(),
                        visible: true,
                    }]),
                    ..Paint::default()
                },
            ),
        ];
        for (name, paint) in cases {
            let (mut doc, _root, ab) = base();
            let mut ids = IdSource::new(0xFA);
            let g = ids.mint();
            let mut n = node(
                g,
                None,
                vec![],
                NodeKind::Rect {
                    size: Size::new(5.0, 5.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            );
            n.paint = paint;
            assert!(
                matches!(insert(&mut doc, vec![n], ab), Err(OpError::NonFinite)),
                "{name} was inserted"
            );
            assert!(!doc.contains(g), "{name} left the node behind");
        }
    }

    /// A cycle balances the child count (§15 D832): `[R, A, B]` with `A` and `B`
    /// each other's parent and child has a single root, claims each once, and
    /// `2 + 1 == 3`, yet is reachable from nothing.
    ///
    /// The fixture passes every other check in the function (single root, unique
    /// ids, children listed once, consistent back-pointers, legal kinds), so
    /// `MalformedSubtree` can only come from the reachability walk.
    ///
    /// flip: the walk replaced by `claimed.len() + 1 != nodes.len()` → fails at
    /// "a cycle was inserted"; no other `mastik-core` target covers it.
    #[test]
    fn insert_subtree_refuses_a_cycle_that_balances_the_count() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xC1);
        let (r, a, b) = (ids.mint(), ids.mint(), ids.mint());
        let nodes = vec![
            group(r, None, vec![]),
            group(a, Some(b), vec![b]),
            group(b, Some(a), vec![a]),
        ];
        assert!(
            matches!(insert(&mut doc, nodes, ab), Err(OpError::MalformedSubtree)),
            "a cycle was inserted"
        );
        for id in [r, a, b] {
            assert!(!doc.contains(id), "{id:?} was left behind");
        }
    }

    /// The depth bound on an inserted subtree (§15 D832): a 300-deep chain
    /// arrives in one paste and would fail the loader's check (6) on reload.
    ///
    /// The second case is the one a subtree-relative check gets wrong: two chains
    /// each inside `MAX_TREE_DEPTH` compose to a document that is not, so the
    /// bound reads the parent's depth.
    ///
    /// flip: `parent_depth` pinned to `0` → fails at "two halves composed past
    /// the bound".
    #[test]
    fn insert_subtree_refuses_a_subtree_that_would_nest_too_deep() {
        // A flat chain of `len` groups: the first is the subtree root.
        fn chain(ids: &mut IdSource, len: usize) -> Vec<Node> {
            let minted: Vec<NodeId> = (0..len).map(|_| ids.mint()).collect();
            minted
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    group(
                        *id,
                        i.checked_sub(1).map(|p| minted[p]),
                        minted.get(i + 1).copied().into_iter().collect(),
                    )
                })
                .collect()
        }

        let (mut doc, _root, ab) = base();
        // The seed is a letter pair because the D-number census reads a bare
        // hex `D` plus digits as a dangling citation.
        let mut ids = IdSource::new(0xDA);
        assert!(
            matches!(
                insert(&mut doc, chain(&mut ids, MAX_TREE_DEPTH + 8), ab),
                Err(OpError::TooDeep)
            ),
            "a chain past the bound was inserted"
        );

        // Half the bound fits under an artboard at depth 1, twice over it does not.
        let half = MAX_TREE_DEPTH / 2;
        let first = chain(&mut ids, half);
        let tail = first.last().expect("half is non-empty").id;
        insert(&mut doc, first, ab).expect("half the bound fits");
        assert!(
            matches!(
                insert(&mut doc, chain(&mut ids, half), tail),
                Err(OpError::TooDeep)
            ),
            "two halves composed past the bound"
        );
    }

    /// `io::save_checked` refuses a document the loader would refuse, planted
    /// below the op layer as a non-finite opacity (saved as `null`).
    /// flip: `save_checked` skipping its `load` → fails at "an unloadable save".
    #[test]
    fn a_checked_save_refuses_what_would_not_reopen() {
        let (mut doc, _root, ab) = base();
        crate::io::save_checked(&doc).expect("a sound document saves");
        doc.nodes.get_mut(&ab).expect("the artboard").opacity = f32::NAN;
        assert!(crate::io::save(&doc).is_ok(), "the plain save writes it");
        assert!(
            matches!(
                crate::io::save_checked(&doc),
                Err(crate::io::IoError::WouldNotReopen(_))
            ),
            "an unloadable save"
        );
    }

    /// A reparent or a create that would nest past `MAX_TREE_DEPTH` is refused,
    /// as the loader would refuse the document; two chains each within it
    /// cannot be composed past it by a drag.
    /// flip: `op_reparent` without its depth check → fails at "a drag past the
    /// bound".
    #[test]
    fn a_reparent_or_create_past_the_depth_bound_is_refused() {
        fn chain(ids: &mut IdSource, len: usize) -> Vec<Node> {
            let minted: Vec<NodeId> = (0..len).map(|_| ids.mint()).collect();
            (0..len)
                .map(|i| {
                    group(
                        minted[i],
                        i.checked_sub(1).map(|p| minted[p]),
                        minted.get(i + 1).copied().into_iter().collect(),
                    )
                })
                .collect()
        }
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xB0);
        let half = MAX_TREE_DEPTH / 2 + 8;
        let (a, b) = (chain(&mut ids, half), chain(&mut ids, half));
        let (a_leaf, b_root) = (a.last().unwrap().id, b[0].id);
        insert(&mut doc, a, ab).expect("a fits");
        insert(&mut doc, b, ab).expect("b fits");
        let before = crate::io::save(&doc).unwrap();
        let moved = doc.apply(&Transaction(vec![Operation::Reparent {
            id: b_root,
            new_parent: a_leaf,
            index: 0,
        }]));
        assert!(
            matches!(moved, Err(OpError::TooDeep)),
            "a drag past the bound"
        );
        assert_eq!(crate::io::save(&doc).unwrap(), before, "nothing moved");

        // A create under a node at the bound.
        let (mut doc, _root, ab) = base();
        let deep = chain(&mut ids, MAX_TREE_DEPTH - 1);
        let leaf = deep.last().unwrap().id;
        insert(&mut doc, deep, ab).expect("at the bound");
        let made = doc.apply(&Transaction(vec![Operation::CreateNode {
            id: ids.mint(),
            parent: leaf,
            index: 0,
            kind: NodeKind::Group,
            transform: None,
            name: None,
        }]));
        assert!(
            matches!(made, Err(OpError::TooDeep)),
            "a create past the bound"
        );
    }

    /// Every number a stroke stores is asked at `SetStrokes`, and a dash
    /// pattern that would never end is no pattern.
    /// flip: `Stroke::is_finite` leaving out `dash_offset` → fails at "an
    /// infinite offset".
    #[test]
    fn a_stroke_is_refused_on_any_number_it_cannot_save() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0x5D);
        let r = ids.mint();
        insert(&mut doc, vec![stroked_flex(r, 1.0)], ab).expect("a rect");
        let set = |doc: &mut Document, f: &dyn Fn(&mut Stroke)| {
            let mut s = Stroke::default();
            f(&mut s);
            doc.apply(&Transaction(vec![Operation::SetStrokes {
                id: r,
                strokes: crate::item::keyed_by_position([s]),
            }]))
        };
        let refused = |r: Result<_, OpError>| matches!(r, Err(OpError::NonFinite));
        assert!(
            refused(set(&mut doc, &|s| s.dash_offset = f64::INFINITY)),
            "an infinite offset"
        );
        assert!(refused(set(&mut doc, &|s| s.miter_limit = f64::NAN)));
        assert!(refused(set(&mut doc, &|s| {
            s.sides = crate::StrokeSides::Custom {
                top: 1.0,
                right: f64::NAN,
                bottom: 1.0,
                left: 1.0,
            }
        })));
        let dashes = |doc: &Document| doc.get(r).unwrap().paint().strokes[0].value.dashes.clone();
        set(&mut doc, &|s| s.dashes = vec![4.0, -6.0]).expect("a negative gap");
        assert_eq!(dashes(&doc), [4.0, 0.0], "a negative gap is none");
        set(&mut doc, &|s| s.dashes = vec![-1.0, -1.0]).expect("no length");
        assert!(dashes(&doc).is_empty(), "a pattern of no length is solid");
    }

    #[test]
    fn a_valid_subtree_still_inserts() {
        let (mut doc, _root, ab) = base();
        let mut ids = IdSource::new(0xEE);
        let (g, inner) = (ids.mint(), ids.mint());
        let nodes = vec![
            group(g, None, vec![inner]),
            node(
                inner,
                Some(g),
                vec![],
                NodeKind::Rect {
                    size: Size::new(5.0, 5.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
        ];
        insert(&mut doc, nodes, ab).expect("well-formed subtree inserts");
        assert!(doc.contains(g) && doc.contains(inner));
    }
}
