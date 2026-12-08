//! The styles table's handlers. Styles are document-level, like the variables:
//! a style's values are written onto its users by ops of their own
//! (`style::settle`), so these dirty nothing.

use crate::document::Document;
use crate::op::{OpError, Operation};
use crate::style::{Style, StyleId, StyleValue};

impl Document {
    pub(in crate::document) fn op_add_style(
        &mut self,
        style: &Style,
    ) -> Result<Operation, OpError> {
        if !crate::style::survives_save(&style.value) {
            return Err(OpError::NonFinite);
        }
        if self.styles.styles.contains_key(&style.id) {
            return Err(OpError::DuplicateStyle(style.id));
        }
        let mut stored = style.clone();
        stored.value.clamp_lengths();
        self.styles.styles.insert(style.id, stored);
        Ok(Operation::RemoveStyle { id: style.id })
    }

    pub(in crate::document) fn op_remove_style(
        &mut self,
        id: StyleId,
    ) -> Result<Operation, OpError> {
        let style = self
            .styles
            .styles
            .remove(&id)
            .ok_or(OpError::NoSuchStyle(id))?;
        Ok(Operation::AddStyle { style })
    }

    pub(in crate::document) fn op_set_style_name(
        &mut self,
        id: StyleId,
        name: &str,
    ) -> Result<Operation, OpError> {
        let s = self.style_mut(id)?;
        let old = std::mem::replace(&mut s.name, name.to_owned());
        Ok(Operation::SetStyleName { id, name: old })
    }

    pub(in crate::document) fn op_set_style_value(
        &mut self,
        id: StyleId,
        value: &StyleValue,
    ) -> Result<Operation, OpError> {
        if !crate::style::survives_save(value) {
            return Err(OpError::NonFinite);
        }
        let s = self.style_mut(id)?;
        if s.slot() != value.slot() {
            return Err(OpError::WrongKindForOp);
        }
        let mut value = value.clone();
        value.clamp_lengths();
        let old = std::mem::replace(&mut s.value, value);
        Ok(Operation::SetStyleValue { id, value: old })
    }

    pub(in crate::document) fn op_set_style_origin(
        &mut self,
        id: StyleId,
        origin: &Option<crate::style::StyleOrigin>,
    ) -> Result<Operation, OpError> {
        let s = self.style_mut(id)?;
        let old = std::mem::replace(&mut s.origin, origin.clone());
        Ok(Operation::SetStyleOrigin { id, origin: old })
    }

    /// The stored style `id`, to write one of its fields.
    fn style_mut(&mut self, id: StyleId) -> Result<&mut Style, OpError> {
        self.styles
            .styles
            .get_mut(&id)
            .ok_or(OpError::NoSuchStyle(id))
    }
}
