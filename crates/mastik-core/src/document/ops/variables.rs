//! The variables table's handlers: variables, their cells, and modes.

use crate::document::Document;
use crate::op::{DirtySet, OpError, Operation};

impl Document {
    // ── The variables table (§5.3f, §15 D1039) ────────────────────────────────
    //
    // **Every edit that can change what a bound field reads dirties every node
    // that reads a variable** (`bound_nodes`): no node changed, and `Resolved`'s
    // `update` returns early on an empty set. A scan, not a reverse index: a
    // commit's whole-document checks already walk every node. The table's rules
    // are checked after the last op (`variable::check`), so these handlers refuse
    // only a missing id or a duplicate one.

    pub(in crate::document) fn op_add_variable(
        &mut self,
        var: &crate::variable::Variable,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if self.variables.vars.contains_key(&var.id) {
            return Err(OpError::DuplicateVariable(var.id));
        }
        self.variables.vars.insert(var.id, var.clone());
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::RemoveVariable { id: var.id })
    }

    pub(in crate::document) fn op_remove_variable(
        &mut self,
        id: crate::variable::VarId,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let var = self
            .variables
            .vars
            .remove(&id)
            .ok_or(OpError::NoSuchVariable(id))?;
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::AddVariable { var })
    }

    pub(in crate::document) fn op_set_variable_cell(
        &mut self,
        id: crate::variable::VarId,
        mode: crate::variable::ModeId,
        cell: crate::variable::Cell,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if !self.variables.has_mode(mode) {
            return Err(OpError::NoSuchMode(mode));
        }
        let v = self
            .variables
            .vars
            .get_mut(&id)
            .ok_or(OpError::NoSuchVariable(id))?;
        let old = v
            .cells
            .insert(mode, cell)
            .ok_or(OpError::NoSuchMode(mode))?;
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::SetVariableCell {
            id,
            mode,
            cell: old,
        })
    }

    pub(in crate::document) fn op_add_mode(
        &mut self,
        collection: crate::variable::CollectionId,
        mode: &crate::variable::Mode,
        index: usize,
        cells: &[(crate::variable::VarId, crate::variable::Cell)],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if self.variables.has_mode(mode.id) {
            return Err(OpError::DuplicateMode(mode.id));
        }
        let at = self
            .variables
            .collection_index(collection)
            .ok_or(OpError::NoSuchCollection(collection))?;
        if index > self.variables.collections[at].modes.len() {
            return Err(OpError::IndexOutOfRange);
        }
        for (var, cell) in cells {
            self.variables
                .vars
                .get_mut(var)
                .ok_or(OpError::NoSuchVariable(*var))?
                .cells
                .insert(mode.id, cell.clone());
        }
        self.variables.collections[at]
            .modes
            .insert(index, mode.clone());
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::RemoveMode { id: mode.id })
    }

    /// **The column travels in the inverse**, `op_remove_image`'s reason: the
    /// mode's cells are held nowhere else.
    pub(in crate::document) fn op_remove_mode(
        &mut self,
        id: crate::variable::ModeId,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let collection = self
            .variables
            .collection_of_mode(id)
            .ok_or(OpError::NoSuchMode(id))?
            .id;
        let at = self
            .variables
            .collection_index(collection)
            .expect("found above");
        let index = self
            .variables
            .mode_index(id)
            .ok_or(OpError::NoSuchMode(id))?;
        let mode = self.variables.collections[at].modes.remove(index);
        let cells = self
            .variables
            .vars
            .values_mut()
            .filter_map(|v| v.cells.remove(&id).map(|c| (v.id, c)))
            .collect();
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::AddMode {
            collection,
            mode,
            index,
            cells,
        })
    }
}
