//! The scripts' handlers (`crate::script`). A script is never run by an
//! operation and never drawn, so these dirty nothing.

use crate::document::Document;
use crate::op::{OpError, Operation};
use crate::script::{Script, ScriptId};

impl Document {
    pub(in crate::document) fn op_add_script(
        &mut self,
        script: &Script,
        index: usize,
    ) -> Result<Operation, OpError> {
        if self.scripts.iter().any(|s| s.id == script.id) {
            return Err(OpError::DuplicateScript(script.id));
        }
        if index > self.scripts.len() {
            return Err(OpError::IndexOutOfRange);
        }
        self.scripts.insert(index, script.clone());
        Ok(Operation::RemoveScript { id: script.id })
    }

    pub(in crate::document) fn op_remove_script(
        &mut self,
        id: ScriptId,
    ) -> Result<Operation, OpError> {
        let index = self
            .scripts
            .iter()
            .position(|s| s.id == id)
            .ok_or(OpError::NoSuchScript(id))?;
        let script = self.scripts.remove(index);
        Ok(Operation::AddScript { script, index })
    }

    pub(in crate::document) fn op_set_script_name(
        &mut self,
        id: ScriptId,
        name: &str,
    ) -> Result<Operation, OpError> {
        let s = self.script_mut(id)?;
        let old = std::mem::replace(&mut s.name, name.to_owned());
        Ok(Operation::SetScriptName { id, name: old })
    }

    pub(in crate::document) fn op_set_script_source(
        &mut self,
        id: ScriptId,
        source: &str,
    ) -> Result<Operation, OpError> {
        let s = self.script_mut(id)?;
        let old = std::mem::replace(&mut s.source, source.to_owned());
        Ok(Operation::SetScriptSource { id, source: old })
    }

    /// The stored script `id`, to write one of its fields.
    fn script_mut(&mut self, id: ScriptId) -> Result<&mut Script, OpError> {
        self.scripts
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(OpError::NoSuchScript(id))
    }
}
