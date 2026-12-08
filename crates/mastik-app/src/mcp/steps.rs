//! How a multi-step MCP write ends: its joined step stamped as the client's.

use crate::session::EditorSession;

/// Stamp the step on top of `s`'s history as `client`'s call of `tool`: named
/// `label` when given, and its glyph set to `glyph` when given, else kept. The
/// caller joins its steps first, each its own way. Answers the note, for a
/// caller that marks more on it; `None` with an empty history.
pub(super) fn seal_mcp_step<'s>(
    s: &'s mut EditorSession,
    label: Option<String>,
    client: impl Into<String>,
    tool: &str,
    glyph: Option<&'static str>,
) -> Option<&'s mut mastik_core::StepNote> {
    let note = s.history.current_note_mut()?;
    if let Some(label) = label {
        note.label = label;
    }
    note.origin = mastik_core::Origin::Mcp {
        client: client.into(),
        tool: tool.into(),
    };
    if let Some(glyph) = glyph {
        note.glyph = glyph.into();
    }
    Some(note)
}
