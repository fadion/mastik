//! A node's paint and compositing handlers: fills, strokes, effects, exports,
//! opacity, blend, clip, masks and fill rule.

use crate::document::{Document, export_spec_is_usable};
use crate::effect::Effect;
use crate::export::ExportSpec;
use crate::id::NodeId;
use crate::item::Keyed;
use crate::node::{BlendMode, Fill, FillRule, MaskMode, NodeKind, Stroke};
use crate::op::{DirtySet, OpError, Operation};

impl Document {
    pub(in crate::document) fn op_set_fills(
        &mut self,
        id: NodeId,
        fills: &[Keyed<Fill>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // Invariant 8's paint half (§15 D451): a `NaN` gradient stop offset or
        // colour channel is written to the file as `null` and kills the document
        // on the way back in, so it is refused here.
        if !fills.iter().all(|f| f.brush.is_finite()) {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        if !is_paintable(&node.kind) {
            return Err(OpError::WrongKindForOp);
        }
        let old = std::mem::replace(&mut node.paint.fills, fills.to_vec());
        dirty.0.insert(id);
        Ok(Operation::SetFills { id, fills: old })
    }

    pub(in crate::document) fn op_set_strokes(
        &mut self,
        id: NodeId,
        strokes: &[Keyed<Stroke>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // The same refusal `op_set_fills` makes (§15 D451), plus a stroke's own
        // numbers: the width and dash lengths are written to the same file.
        if !strokes.iter().all(|s| {
            s.brush.is_finite()
                && s.width.is_finite()
                && s.marker_size.is_finite()
                && s.dashes.iter().all(|d| d.is_finite())
        }) {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        // `is_paintable`, the same gate `op_set_fills` uses (§15 D400).
        if !is_paintable(&node.kind) {
            return Err(OpError::WrongKindForOp);
        }
        let mut strokes = strokes.to_vec();
        strokes.iter_mut().for_each(|s| s.value.clamp_lengths());
        let old = std::mem::replace(&mut node.paint.strokes, strokes);
        dirty.0.insert(id);
        Ok(Operation::SetStrokes { id, strokes: old })
    }

    /// The effect stack (§5.3a).
    ///
    /// **No `is_paintable` gate**: effects are carried by anything that
    /// composites, which is every kind but the root (the document, not a layer —
    /// the line `op_create` and `op_delete` draw). A blur over a group is ordinary.
    ///
    /// The stack is written whole, so this is also the reorder, the removal and
    /// the visibility toggle. See [`Operation::SetEffects`].
    pub(in crate::document) fn op_set_effects(
        &mut self,
        id: NodeId,
        effects: &[Keyed<Effect>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // Invariant 8's third family (§15 D641). Checked before the node is looked
        // up so the reported error is the interesting one, as in
        // `op_insert_subtree`.
        if !effects.iter().all(|e| e.is_finite()) {
            return Err(OpError::NonFinite);
        }
        // The loader clamps, so a history step should never carry a radius past
        // the cap; standing the check down for one anyway keeps an undo from
        // failing over a value the document already held.
        if !self.restoring && !effects.iter().all(|e| crate::effect::blur_within_cap(e)) {
            return Err(OpError::BlurTooLarge);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        if matches!(node.kind, NodeKind::Root) {
            return Err(OpError::WrongKindForOp);
        }
        let old = std::mem::replace(&mut node.effects, effects.to_vec());
        dirty.0.insert(id);
        Ok(Operation::SetEffects { id, effects: old })
    }

    /// The list of files this layer produces (§7).
    ///
    /// **No kind gate**: the field is on the `Node`, and "can this be exported"
    /// is answered by whether it has bounds, not by what it is.
    ///
    /// The node is dirtied though nothing drawn changes, so the layers panel can
    /// mark an exportable layer without a second notification path.
    pub(in crate::document) fn op_set_exports(
        &mut self,
        id: NodeId,
        exports: &[Keyed<ExportSpec>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // Invariant 8's export half (§15 D492): a zero width or a negative
        // multiplier would export a junk file named for a size it does not have.
        // The app's own UI and the parser already refuse these, so the model was
        // the only door without the guard, where a hand-edited file or another
        // tool comes in.
        if !exports.iter().all(|k| export_spec_is_usable(k)) {
            return Err(OpError::BadExportSpec);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.exports, exports.to_vec());
        dirty.0.insert(id);
        Ok(Operation::SetExports { id, exports: old })
    }

    pub(in crate::document) fn op_set_opacity(
        &mut self,
        id: NodeId,
        opacity: f32,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if !(0.0..=1.0).contains(&opacity) {
            return Err(OpError::BadOpacity);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.opacity;
        node.opacity = opacity;
        dirty.0.insert(id);
        Ok(Operation::SetOpacity { id, opacity: old })
    }

    /// Like opacity, the mode changes only how this node's layer composites, so
    /// the node alone is dirtied.
    pub(in crate::document) fn op_set_blend(
        &mut self,
        id: NodeId,
        blend: BlendMode,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        if !blend.allowed_on(&node.kind) {
            return Err(OpError::WrongKindForOp);
        }
        let old = node.blend;
        node.blend = blend;
        dirty.0.insert(id);
        Ok(Operation::SetBlend { id, blend: old })
    }

    /// Turning a clip off lets descendants paint outside the frame, so the
    /// frame's own bounds are not the whole story any more — the subtree is
    /// dirtied, not just the node.
    pub(in crate::document) fn op_set_clip(
        &mut self,
        id: NodeId,
        clip: bool,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.clip;
        node.clip = clip;
        for d in self.subtree_ids(id) {
            dirty.0.insert(d);
        }
        Ok(Operation::SetClip { id, clip: old })
    }

    /// Dirties nothing: the canvas draws the frame's fills either way, and only an
    /// export reads the flag. Inert on a kind with no frame, as [`Self::op_set_clip`]'s.
    pub(in crate::document) fn op_set_fill_hidden_in_export(
        &mut self,
        id: NodeId,
        hidden: bool,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.fill_hidden_in_export;
        node.fill_hidden_in_export = hidden;
        Ok(Operation::SetFillHiddenInExport { id, hidden: old })
    }

    /// **Refused on a kind that cannot be one**, unlike [`Self::op_set_clip`],
    /// whose flag sits inert: the walk has to decide whether a mask paints, so a
    /// state with no answer must not get into the tree.
    ///
    /// Only `id` and its subtree are dirtied. Being masked is a fact about where
    /// a sibling sits; the parent's box is recomputed by `Resolved::update`'s
    /// walk up from here.
    pub(in crate::document) fn op_set_mask(
        &mut self,
        id: NodeId,
        mask: bool,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let kind = &self.nodes.get(&id).ok_or(OpError::NoSuchNode(id))?.kind;
        if mask && !kind.can_mask() {
            return Err(OpError::WrongKindForOp);
        }
        // A group holding a frame cannot become a mask: its outline would be a
        // union with a page in it (§15 D876). `can_mask` already keeps a frame
        // itself off, so this is only ever about what is inside.
        if mask && self.holds_a_frame(id) {
            return Err(OpError::ArtboardPlacement);
        }
        let node = self.nodes.get_mut(&id).expect("looked up above");
        let old = node.mask;
        node.mask = mask;
        for d in self.subtree_ids(id) {
            dirty.0.insert(d);
        }
        Ok(Operation::SetMask { id, mask: old })
    }

    /// **No kind gate and no mask gate**: the mode is inert and kept on a layer
    /// that is not a mask — see [`Node::mask_mode`](crate::node::Node::mask_mode). The subtree is dirtied like
    /// `op_set_mask`'s, since the mode changes how everything above is drawn.
    pub(in crate::document) fn op_set_mask_mode(
        &mut self,
        id: NodeId,
        mode: MaskMode,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.mask_mode;
        node.mask_mode = mode;
        for d in self.subtree_ids(id) {
            dirty.0.insert(d);
        }
        Ok(Operation::SetMaskMode { id, mode: old })
    }

    /// Gated like `op_set_mask_mode` — not at all — and dirtying the subtree for
    /// the same reason: the flag flips which side of the mask the run shows on.
    pub(in crate::document) fn op_set_mask_inverted(
        &mut self,
        id: NodeId,
        inverted: bool,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.mask_inverted;
        node.mask_inverted = inverted;
        for d in self.subtree_ids(id) {
            dirty.0.insert(d);
        }
        Ok(Operation::SetMaskInverted { id, inverted: old })
    }

    /// Set how `id`'s geometry decides its interior (§15 D239).
    ///
    /// **The node alone, not the subtree**, unlike `op_set_mask_mode`: a fill rule
    /// changes only the shape it is on and is not inherited.
    ///
    /// Accepts any kind, as `op_set_mask_mode` does: on a kind with no outline it
    /// is inert and remembered, as `clip` is on a kind with no frame.
    pub(in crate::document) fn op_set_fill_rule(
        &mut self,
        id: NodeId,
        rule: FillRule,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.fill_rule;
        node.fill_rule = rule;
        dirty.0.insert(id);
        Ok(Operation::SetFillRule { id, rule: old })
    }
}

/// Whether a paint op may target this kind — [`NodeKind::takes_paint`], and
/// nothing else.
///
/// One list, so a new kind cannot be paintable to the panels and unpaintable to
/// the op layer (§15 D400).
fn is_paintable(kind: &NodeKind) -> bool {
    kind.takes_paint()
}
