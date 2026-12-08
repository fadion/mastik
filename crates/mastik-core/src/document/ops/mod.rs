//! The operation handlers `apply_op` dispatches to, one child per table or
//! node part they write. Each returns the operation that undoes it.

mod data;
mod layout;
mod pages_guides;
mod paint;
mod prototype;
mod scripts;
mod styles;
mod text;
mod tree;
mod variables;

use crate::document::Document;
use crate::id::NodeId;
use crate::node::Node;
use crate::op::{DirtySet, OpError};

impl Document {
    /// Put `value` in layer `id`'s field `field` and return what it held,
    /// dirtying the layer: the one-field setters whose value the artwork reads.
    pub(in crate::document) fn swap_field<T>(
        &mut self,
        id: NodeId,
        value: T,
        dirty: &mut DirtySet,
        field: impl FnOnce(&mut Node) -> &mut T,
    ) -> Result<T, OpError> {
        let old = self.swap_undrawn(id, value, field)?;
        dirty.0.insert(id);
        Ok(old)
    }

    /// [`Self::swap_field`] for a field nothing draws (a note, a credit, a
    /// record of what the layer was), so the layer is not dirtied.
    pub(in crate::document) fn swap_undrawn<T>(
        &mut self,
        id: NodeId,
        value: T,
        field: impl FnOnce(&mut Node) -> &mut T,
    ) -> Result<T, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        Ok(std::mem::replace(field(node), value))
    }
}
