//! The status line: what it reports, how a write joins or replaces what is
//! showing, and the detach sentence a commit says.

use super::*;

/// What the status line is reporting. Errors are kept distinct so the chrome
/// can colour them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatusKind {
    Info,
    Error,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub text: String,
    pub kind: StatusKind,
    /// When it was written: the floating status bar shows a message for a few
    /// seconds from here. Writing the same sentence again restarts the clock.
    pub at: Instant,
    /// The frame it was written in (`EditorSession::next_status_pass`).
    pass: u64,
}

impl Default for Status {
    /// Empty: the status line reports what just happened, and at startup nothing has.
    fn default() -> Self {
        Self {
            text: String::new(),
            kind: StatusKind::Info,
            at: Instant::now(),
            pass: 0,
        }
    }
}

impl EditorSession {
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// What the last commit's passes detached, as `(styles, variables)` by
    /// name — empty after a commit that detached nothing or did not land. For a
    /// door whose own report replaces the status the commit wrote, so the detach is
    /// said in it rather than lost under it.
    pub fn last_detached(&self) -> &(Vec<String>, Vec<String>) {
        &self.last_detached
    }

    /// The slot itself, so a test can age a message past its hold.
    #[cfg(test)]
    pub fn status_mut(&mut self) -> &mut Status {
        &mut self.status
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.say(text.into(), StatusKind::Info);
    }

    pub fn fail(&mut self, text: impl Into<String>) {
        self.say(text.into(), StatusKind::Error);
    }

    /// Start a new frame's status writes; the app calls it once a frame.
    pub fn next_status_pass(&mut self) {
        self.status_pass += 1;
    }

    /// Write the status line. **An error written this frame is never replaced**: a
    /// later message joins it, so a refusal is not hidden by the report that follows
    /// it in the same handler. A sentence already there is not said twice. A write in
    /// a later frame replaces whatever is showing, as a new action's report should.
    pub(super) fn say(&mut self, text: String, kind: StatusKind) {
        let old = &self.status;
        // An empty write is a clear, and clears.
        let join = old.pass == self.status_pass
            && old.kind == StatusKind::Error
            && !old.text.is_empty()
            && !text.is_empty();
        let (text, kind) = match join {
            true if old.text.split(STATUS_JOIN).any(|t| t == text) => {
                (old.text.clone(), StatusKind::Error)
            }
            true => (
                format!("{}{STATUS_JOIN}{text}", old.text),
                StatusKind::Error,
            ),
            false => (text, kind),
        };
        self.status = Status {
            text,
            kind,
            at: Instant::now(),
            pass: self.status_pass,
        };
    }
}

/// What separates two messages joined on the status line.
pub const STATUS_JOIN: &str = " · ";

/// What the floating status says when the commit detached something the edit
/// wrote over: *Detached surface/raised*, *Detached space/gap*, or a count —
/// *3 styles*, *2 variables*, *3 styles and variables* — `None` when nothing was.
pub(crate) fn said_detached(styles: Vec<String>, vars: Vec<String>) -> Option<String> {
    match (styles.as_slice(), vars.as_slice()) {
        ([], []) => None,
        ([one], []) | ([], [one]) => Some(format!("Detached {one}")),
        (many, []) => Some(format!("Detached {} styles", many.len())),
        ([], many) => Some(format!("Detached {} variables", many.len())),
        (s, v) => Some(format!(
            "Detached {} styles and variables",
            s.len() + v.len()
        )),
    }
}
