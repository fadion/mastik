//! The variables table's handlers: variables, their cells, and modes.

use crate::document::Document;
use crate::op::{DirtySet, OpError, Operation};
use crate::variable::{Breakpoints, Collection, CollectionId, KitModes, ModeId, VarId, Variable};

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

    /// A variable's whole record, of the kind it already has.
    pub(in crate::document) fn op_set_variable(
        &mut self,
        var: &Variable,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let v = self
            .variables
            .vars
            .get_mut(&var.id)
            .ok_or(OpError::NoSuchVariable(var.id))?;
        if v.kind != var.kind {
            return Err(OpError::WrongKindForOp);
        }
        let old = std::mem::replace(v, var.clone());
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::SetVariable { var: old })
    }

    pub(in crate::document) fn op_set_kit_modes(
        &mut self,
        kit: &str,
        modes: &Option<KitModes>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let old = match modes {
            Some(m) => self.variables.kits.insert(kit.to_owned(), m.clone()),
            None => self.variables.kits.remove(kit),
        };
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::SetKitModes {
            kit: kit.to_owned(),
            modes: old,
        })
    }

    /// A name is never what a bound field reads, so nothing is dirtied.
    pub(in crate::document) fn op_set_variable_name(
        &mut self,
        id: VarId,
        name: &str,
    ) -> Result<Operation, OpError> {
        let v = self
            .variables
            .vars
            .get_mut(&id)
            .ok_or(OpError::NoSuchVariable(id))?;
        let old = std::mem::replace(&mut v.name, name.to_owned());
        Ok(Operation::SetVariableName { id, name: old })
    }

    pub(in crate::document) fn op_add_collection(
        &mut self,
        collection: &Collection,
        index: usize,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let t = &mut self.variables;
        if t.collection(collection.id).is_some() {
            return Err(OpError::DuplicateCollection(collection.id));
        }
        if let Some(m) = collection.modes.iter().find(|m| t.has_mode(m.id)) {
            return Err(OpError::DuplicateMode(m.id));
        }
        if index > t.collections.len() {
            return Err(OpError::IndexOutOfRange);
        }
        t.collections.insert(index, collection.clone());
        // The order of collections moves which one kits map from.
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::RemoveCollection { id: collection.id })
    }

    pub(in crate::document) fn op_remove_collection(
        &mut self,
        id: CollectionId,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let t = &mut self.variables;
        let index = t
            .collection_index(id)
            .ok_or(OpError::NoSuchCollection(id))?;
        let collection = t.collections.remove(index);
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::AddCollection { collection, index })
    }

    pub(in crate::document) fn op_set_collection_name(
        &mut self,
        id: CollectionId,
        name: &str,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let c = self.collection_mut(id)?;
        let old = std::mem::replace(&mut c.name, name.to_owned());
        // A kit's collection maps from the document's of its name, so a
        // rename can move what every kit-bound layer reads.
        if !self.variables.kits.is_empty() {
            dirty.0.extend(self.bound_nodes());
        }
        Ok(Operation::SetCollectionName { id, name: old })
    }

    pub(in crate::document) fn op_set_breakpoints(
        &mut self,
        id: CollectionId,
        breakpoints: &Option<Breakpoints>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if breakpoints
            .as_ref()
            .is_some_and(|b| b.values().any(|w| !w.is_finite()))
        {
            return Err(OpError::NonFinite);
        }
        let c = self.collection_mut(id)?;
        let old = std::mem::replace(&mut c.breakpoints, breakpoints.clone());
        // Every top-level frame may now pick another mode.
        dirty.0.extend(self.bound_nodes());
        Ok(Operation::SetBreakpoints {
            id,
            breakpoints: old,
        })
    }

    pub(in crate::document) fn op_set_mode_name(
        &mut self,
        id: ModeId,
        name: &str,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let m = self
            .variables
            .collections
            .iter_mut()
            .flat_map(|c| c.modes.iter_mut())
            .find(|m| m.id == id)
            .ok_or(OpError::NoSuchMode(id))?;
        let old = std::mem::replace(&mut m.name, name.to_owned());
        // A kit's column is matched to a document mode by name, so a
        // rename can move what every kit-bound layer reads.
        if !self.variables.kits.is_empty() {
            dirty.0.extend(self.bound_nodes());
        }
        Ok(Operation::SetModeName { id, name: old })
    }

    /// The stored collection `id`, to write one of its fields.
    fn collection_mut(&mut self, id: CollectionId) -> Result<&mut Collection, OpError> {
        self.variables
            .collections
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or(OpError::NoSuchCollection(id))
    }
}
