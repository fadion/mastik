//! A text node's handlers: its content, character and paragraph styles and
//! spans, and its block style.

use crate::document::Document;
use crate::id::NodeId;
use crate::node::{BlockStyle, CharSpans, NodeKind, ParaSpans, ParagraphStyle, TextStyle};
use crate::op::{DirtySet, OpError, Operation};

impl Document {
    pub(in crate::document) fn op_set_text(
        &mut self,
        id: NodeId,
        content: &str,
        spans: &CharSpans,
        para_spans: &ParaSpans,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // See [`OpError::NonFinite`]: a `NaN` in a span saves as an unopenable file.
        if !spans.is_finite() || !para_spans.is_finite() {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let NodeKind::Text {
            content: c,
            spans: sp,
            para_spans: psp,
            style,
            paragraph,
            ..
        } = &mut node.kind
        else {
            return Err(OpError::WrongKindForOp);
        };
        let old_content = std::mem::replace(c, content.to_string());
        // Clamped to the new content, so an op assembled by hand — or replayed
        // out of order — cannot install a span pointing past the end of the
        // string it is meant to describe.
        let old_spans = std::mem::replace(sp, spans.clamped(content, style));
        let old_para_spans = std::mem::replace(psp, para_spans.clamped(content, paragraph));
        dirty.0.insert(id);
        Ok(Operation::SetText {
            id,
            content: old_content,
            spans: old_spans,
            para_spans: old_para_spans,
        })
    }

    pub(in crate::document) fn op_set_text_style(
        &mut self,
        id: NodeId,
        style: &TextStyle,
        spans: Option<&CharSpans>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // See [`OpError::NonFinite`]; asked before the clamp, which keeps a `NaN`.
        if !style.is_finite() || spans.is_some_and(|s| !s.is_finite()) {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let NodeKind::Text {
            content,
            style: s,
            spans: sp,
            ..
        } = &mut node.kind
        else {
            return Err(OpError::WrongKindForOp);
        };
        let mut style = style.clone();
        style.clamp_size();
        let old = std::mem::replace(s, Box::new(style));
        let old_spans = match spans {
            // Re-stated against the new default — `Spans::restated` has why, and the
            // render preview of this op goes through the same function.
            None => {
                let restated = sp.restated(s);
                std::mem::replace(sp, restated)
            }
            // The list as it stood before an earlier re-statement dropped something
            // from it — see the op's own docs. Clamped exactly as `op_set_text_spans`
            // clamps, so an op assembled by hand cannot install a span pointing past
            // the end of the string.
            Some(given) => std::mem::replace(sp, given.clamped(content, s)),
        };
        dirty.0.insert(id);
        Ok(Operation::SetTextStyle {
            id,
            style: *old,
            spans: Some(old_spans),
        })
    }

    pub(in crate::document) fn op_set_text_spans(
        &mut self,
        id: NodeId,
        spans: &CharSpans,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // See [`OpError::NonFinite`].
        if !spans.is_finite() {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let NodeKind::Text {
            content,
            style,
            spans: sp,
            ..
        } = &mut node.kind
        else {
            return Err(OpError::WrongKindForOp);
        };
        let old = std::mem::replace(sp, spans.clamped(content, style));
        dirty.0.insert(id);
        Ok(Operation::SetTextSpans { id, spans: old })
    }

    pub(in crate::document) fn op_set_paragraph_style(
        &mut self,
        id: NodeId,
        paragraph: &ParagraphStyle,
        spans: Option<&ParaSpans>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // See [`OpError::NonFinite`].
        if !paragraph.is_finite() || spans.is_some_and(|s| !s.is_finite()) {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let NodeKind::Text {
            content,
            paragraph: p,
            para_spans: sp,
            ..
        } = &mut node.kind
        else {
            return Err(OpError::WrongKindForOp);
        };
        let old = std::mem::replace(p, paragraph.clone());
        let old_spans = match spans {
            // Re-stated against the new defaults, exactly as `op_set_text_style` does
            // for the character scope and through the same function.
            None => {
                let restated = sp.restated(p);
                std::mem::replace(sp, restated)
            }
            Some(given) => std::mem::replace(sp, given.clamped(content, p)),
        };
        dirty.0.insert(id);
        Ok(Operation::SetParagraphStyle {
            id,
            paragraph: old,
            spans: Some(old_spans),
        })
    }

    pub(in crate::document) fn op_set_paragraph_spans(
        &mut self,
        id: NodeId,
        spans: &ParaSpans,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // See [`OpError::NonFinite`].
        if !spans.is_finite() {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let NodeKind::Text {
            content,
            paragraph,
            para_spans: sp,
            ..
        } = &mut node.kind
        else {
            return Err(OpError::WrongKindForOp);
        };
        let old = std::mem::replace(sp, spans.clamped(content, paragraph));
        dirty.0.insert(id);
        Ok(Operation::SetParagraphSpans { id, spans: old })
    }

    pub(in crate::document) fn op_set_block_style(
        &mut self,
        id: NodeId,
        block: BlockStyle,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let NodeKind::Text { block: b, .. } = &mut node.kind else {
            return Err(OpError::WrongKindForOp);
        };
        let old = std::mem::replace(b, block);
        dirty.0.insert(id);
        Ok(Operation::SetBlockStyle { id, block: old })
    }
}
