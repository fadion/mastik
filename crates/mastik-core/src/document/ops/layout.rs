//! A layer's layout handlers: layout grids, insets, its layout and its
//! layout-item properties.

use crate::document::Document;
use crate::id::NodeId;
use crate::item::Keyed;
use crate::op::{DirtySet, OpError, Operation};

impl Document {
    /// Replace a layer's layout grids (`crate::container::grid`), returning the inverse.
    ///
    /// **`op_set_exports`' twin**, down to the dirty mark: a grid is chrome over
    /// the frame, and the node is marked anyway so a panel sees the edit.
    /// **No kind gate**: the list is inert on a layer the app offers no grids for,
    /// and refusing would make the model's answer depend on which panel asked.
    /// Refused when a grid's number is not finite ([`OpError::NonFinite`]).
    pub(in crate::document) fn op_set_grids(
        &mut self,
        id: NodeId,
        grids: &[Keyed<crate::container::grid::LayoutGrid>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if !grids.iter().all(|g| g.is_finite()) {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.grids, grids.to_vec());
        dirty.0.insert(id);
        Ok(Operation::SetLayoutGrids { id, grids: old })
    }

    /// Replace a layer's insets (`crate::container`, §15 D871).
    ///
    /// **Refused when any length is not finite** ([`OpError::NonFinite`]): an
    /// inset is a position, and a `NaN` one would put the layer nowhere.
    ///
    /// **No kind or parent gate**, on `op_set_grids`' terms: the layout pass
    /// decides whether insets place a layer. The subtree follows the node through
    /// `Resolved::update`'s expansion.
    pub(in crate::document) fn op_set_insets(
        &mut self,
        id: NodeId,
        insets: &crate::container::Insets,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if !insets.is_finite() {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let mut insets = *insets;
        insets.clamp_lengths();
        let old = std::mem::replace(&mut node.insets, insets);
        dirty.0.insert(id);
        Ok(Operation::SetInsets { id, insets: old })
    }

    /// Replace a layer's layout (`crate::container::Display`, §15 D867).
    ///
    /// Refused when a number in it is not finite, `op_set_insets`' rule, and when
    /// it carries a value CSS refuses — a grid track (§15 D914), a negative
    /// padding or gap (§15 D937) — that the node does not already hold; a history
    /// step putting back what the node held is not checked at all
    /// ([`Self::apply_restoring`]). No kind gate: stored on any layer and read on
    /// a frame or a group. The subtree follows the node through
    /// `Resolved::update`'s expansion.
    pub(in crate::document) fn op_set_display(
        &mut self,
        id: NodeId,
        display: &Option<crate::container::Display>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if display.as_ref().is_some_and(|d| !d.is_finite()) {
            return Err(OpError::NonFinite);
        }
        // A value CSS refuses is refused — unless this is a history step putting
        // back what the node held, or the refused part is one the node holds now
        // and the edit only carries it forward (§15 D937).
        let was = self
            .nodes
            .get(&id)
            .ok_or(OpError::NoSuchNode(id))?
            .display();
        if !self.restoring && display.as_ref().is_some_and(|d| !d.is_valid_over(was)) {
            return Err(OpError::BadLayout);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let mut display = display.clone();
        if let Some(d) = &mut display {
            d.clamp_lengths();
        }
        let old = std::mem::replace(&mut node.display, display);
        dirty.0.insert(id);
        Ok(Operation::SetDisplay { id, display: old })
    }

    /// Replace a layer's layout-item properties (`crate::container::LayoutItem`).
    ///
    /// Refused when a number is not finite, and when a value is one CSS refuses —
    /// line 0, `span 0` (`OpError::BadLayout`, §15 D914), a negative grow, shrink,
    /// size, limit or basis (§15 D937) — in a field that does not already hold it;
    /// a history step is not checked ([`Self::apply_restoring`]). The node is
    /// dirtied, and **its parent with it**: an item's properties move its siblings
    /// too, and `Resolved`'s expansion descends from the parent to reach them.
    pub(in crate::document) fn op_set_layout_item(
        &mut self,
        id: NodeId,
        item: &crate::container::LayoutItem,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if !item.is_finite() {
            return Err(OpError::NonFinite);
        }
        // `op_set_display`'s rule (§15 D937).
        let was = *self.nodes.get(&id).ok_or(OpError::NoSuchNode(id))?.item();
        if !self.restoring && !item.is_valid_over(&was) {
            return Err(OpError::BadLayout);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let mut item = *item;
        item.clamp_lengths();
        let old = std::mem::replace(&mut node.item, item);
        let parent = node.parent;
        dirty.0.insert(id);
        if let Some(p) = parent {
            dirty.0.insert(p);
        }
        Ok(Operation::SetLayoutItem { id, item: old })
    }
}
