//! The MCP's `undo` and `redo`: a client takes back only its own steps.

use super::Answer;
use crate::session::EditorSession;
use serde_json::{Value, json};

/// `undo`: take back the latest step this client made and has not taken back.
/// On top of the history it is undone; under later steps, the person's or
/// another client's, it is taken back alone as a new step when those changed
/// other things (`EditorSession::revert`), and refused, naming why, when not.
pub(super) fn undo(s: &mut EditorSession, agent: &str) -> Result<Answer, String> {
    let mine = |n: &mastik_core::StepNote| n.agent.as_deref() == Some(agent);
    let latest = s
        .history
        .done()
        .rev()
        .find(|v| mine(v.note) && v.note.reverts.is_none() && !s.history.is_reverted(v.serial))
        .map(|v| (v.serial, v.note.label.clone()));
    let top = s.history.done().next_back().map(|v| v.serial);
    let json = |v: Value| Ok(Answer::Json(v));
    match latest {
        Some((serial, label)) if Some(serial) == top => {
            json(json!({ "undone": s.undo().then_some(label) }))
        }
        Some((serial, label)) => match s.revert(serial) {
            Ok(()) => json(json!({ "undone": label, "under_later_steps": true })),
            Err(why) => Err(format!("Your step `{label}`: {why}. Nothing was changed")),
        },
        // The client's own *Undo* step on top is not undone: that would put
        // back the edit it took back.
        None if s
            .history
            .done()
            .next_back()
            .is_some_and(|v| mine(v.note) && v.note.reverts.is_some()) =>
        {
            json(json!({ "undone": null }))
        }
        None => {
            let step = own_step(s.history.done().next_back(), agent, "undo")?;
            json(json!({ "undone": s.undo().then_some(step).flatten() }))
        }
    }
}

/// Refuse an agent's `undo` or `redo` of a step it did not make: the history is
/// the person's too, and one agent call must not take back their work or another
/// client's. A step is this client's when it carries its [`agent`], not merely
/// its name: two sessions of one harness share that. Answers the step's name as
/// the History panel lists it, `None` at the end of the history.
///
/// [`agent`]: super::agent
pub(super) fn own_step(
    step: Option<mastik_core::StepView<'_>>,
    agent: &str,
    verb: &str,
) -> Result<Option<String>, String> {
    let Some(step) = step else {
        return Ok(None);
    };
    match &step.note.origin {
        _ if step.note.agent.as_deref() == Some(agent) => Ok(Some(step.note.label.clone())),
        mastik_core::Origin::Mcp { client: c, .. } => Err(format!(
            "The step to {verb} is `{}`, made by another client ({c}), not by you: nothing was changed",
            step.note.label
        )),
        mastik_core::Origin::User => Err(format!(
            "The step to {verb} is the person's `{}`: nothing was changed. Ask them, or reverse your own edit with a write",
            step.note.label
        )),
    }
}
