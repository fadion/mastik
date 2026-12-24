//! The assistant (`docs/design/assistant.md`): a chat with a coding agent the person already
//! uses, started as a child process sealed to Mastik's MCP tools and shown in a
//! panel at the rail's foot.
//!
//! Mastik holds no model and no key. This module keeps one conversation per
//! document, starts and stops the harness's session, turns its events into the
//! thread, and decides when the composer can send.

pub(crate) mod canvas;
pub(crate) mod markdown;
pub(crate) mod panel;
pub(crate) mod prompt;
pub(crate) mod thread;

pub(crate) use crate::mcp::access::Level;
pub(crate) use mastik_ai as ai;

use crate::app::MastikApp;
use mastik_core::NodeId;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use thread::{Chip, Msg, Note, Part, Stats, ToolRow, ToolState};

/// The panel's width, and the range its drag edge keeps it in.
pub(crate) const WIDTH: f32 = 400.0;
pub(crate) const MIN_W: f32 = 360.0;
pub(crate) const MAX_W: f32 = 640.0;

/// How many tool rows a turn shows before folding the rest.
pub(crate) const TOOLS_SHOWN: usize = 3;

/// Settings ▸ Assistant, per machine. None of it is a secret.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AssistantPrefs {
    /// The harness's key; empty is *Off*. An unknown key reads as off and is
    /// kept until the person picks, never turned into another harness.
    pub agent: String,
    /// The program's path, empty for found automatically.
    pub program: String,
    /// Passed verbatim; empty omits the flag.
    pub model: String,
    /// In the harness's own words; empty for its default.
    pub effort: String,
    /// The access level a new chat starts at, by key.
    pub access: String,
    /// Added to every system prompt, after Mastik's own.
    pub instructions: String,
    /// The panel's width.
    pub width: f32,
}

impl Default for AssistantPrefs {
    fn default() -> Self {
        Self {
            agent: String::new(),
            program: String::new(),
            model: String::new(),
            effort: String::new(),
            access: Level::default().key().into(),
            instructions: String::new(),
            width: WIDTH,
        }
    }
}

impl AssistantPrefs {
    /// The harness picked, `None` for *Off* or a key this build does not know.
    pub(crate) fn harness(&self) -> Option<ai::Harness> {
        ai::Harness::from_key(&self.agent)
    }

    /// The program override, `None` for found automatically.
    pub(crate) fn program_path(&self) -> Option<PathBuf> {
        let p = self.program.trim();
        (!p.is_empty()).then(|| PathBuf::from(p))
    }

    /// The default access level.
    pub(crate) fn level(&self) -> Level {
        Level::from_key(&self.access).unwrap_or_default()
    }
}

/// What the session runs with; a change to any of it restarts it, but for
/// `level`, which [`MastikApp::assistant_set_level`] gives a session it keeps.
#[derive(Clone, Debug, PartialEq)]
struct Started {
    harness: ai::Harness,
    program: Option<PathBuf>,
    model: String,
    effort: String,
    instructions: String,
    level: Level,
    doc: Option<PathBuf>,
}

/// The running session.
struct Live {
    session: ai::Session,
    started: Started,
    /// The client key the harness's MCP proxy carries.
    key: String,
    /// The host's grants, which hold the key's level until the session ends.
    grants: Option<crate::mcp::access::Grants>,
    /// The thread the session's system prompt replays, kept to write that
    /// prompt again for a new level.
    replay: String,
    /// How full the conversation's context was at its latest model call; a
    /// new session starts a new conversation, so it goes with this one.
    context: Option<ai::Reading>,
}

impl Drop for Live {
    /// A key outlives no session: its level is revoked with it.
    fn drop(&mut self) {
        if let Some(g) = &self.grants {
            g.revoke(&self.key);
        }
    }
}

/// The turn in flight.
struct Running {
    /// The agent's message being written.
    msg: usize,
    /// The person's question it answers.
    question: usize,
    /// When it was sent, in egui time.
    sent: f64,
    /// The harness has sent its first event.
    alive: bool,
    harness: ai::Harness,
    /// Lines that were not JSON, for *Show details*.
    diagnostics: String,
    /// *Stop* was pressed; the turn ends when the harness says it has.
    stopping: bool,
    /// What the agent had been shown before this turn, put back if the turn
    /// is refused before the harness reads it.
    look_before: Option<prompt::Look>,
    /// The level this turn told the agent of, owed again if it is refused so.
    told_level: Option<Level>,
    /// What the agent had seen of the scope before this turn, put back as
    /// `look_before` is.
    scope_before: Option<(String, u64)>,
}

/// Finding the program, off the UI thread: a probe runs it.
enum Lookup {
    /// Settings' text changed at this time; the probe waits for it to settle.
    Typed(ai::Harness, Option<PathBuf>, std::time::Instant),
    Pending(
        ai::Harness,
        Option<PathBuf>,
        Receiver<Result<ai::Found, ai::NotFound>>,
    ),
    Done(
        ai::Harness,
        Option<PathBuf>,
        Result<ai::Found, ai::NotFound>,
    ),
}

/// Why the composer cannot send, the first that holds; off wins.
#[derive(Clone, Debug)]
pub(crate) enum Why {
    Off,
    Private,
    Looking(ai::Harness),
    NotFound(ai::Harness, ai::NotFound),
    /// The probe did not finish: nothing was refused, and looking again may
    /// answer.
    Unanswered(ai::Harness),
    Unsealed(ai::Harness),
    NoDocument,
}

impl Why {
    /// The sentence the composer shows.
    pub(crate) fn sentence(&self) -> String {
        match self {
            Why::Off => "The assistant is off. Choose an agent in Settings › Assistant.".into(),
            Why::Private => crate::private::DECLINE_ASK.into(),
            Why::Looking(h) => format!("Looking for {}…", h.label()),
            Why::NotFound(h, nf) => {
                let places = match nf.looked_in.is_empty() {
                    true => "its install folders and on PATH".to_owned(),
                    false => nf
                        .looked_in
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                };
                format!(
                    "{} was not found. Mastik looked for {} in {places}.",
                    h.label(),
                    nf.program
                )
            }
            Why::Unanswered(h) => format!(
                "{} did not answer when Mastik checked how it can be restricted, so Mastik has \
                 not started it.",
                h.label()
            ),
            Why::Unsealed(h) => format!(
                "{} could not be started with its own tools off, so Mastik will not start it.",
                h.label()
            ),
            Why::NoDocument => "Save the document to ask about it.".into(),
        }
    }

    /// Whether another look may change the answer: the program installed or
    /// updated since, or a probe that did not finish.
    pub(crate) fn looks_again(&self) -> bool {
        matches!(
            self,
            Why::NotFound(..) | Why::Unanswered(_) | Why::Unsealed(_)
        )
    }
}

/// The note a harness that exited signed out leaves: what to do, then *Ask
/// again*, which starts a new session.
fn signed_out_note(h: ai::Harness) -> String {
    format!(
        "{} is not signed in. Run {} once in a terminal to sign in, then ask again.",
        h.label(),
        h.program()
    )
}

/// The assistant's state in the window.
#[derive(Default)]
pub(crate) struct Assistant {
    pub(crate) open: bool,
    pub(crate) msgs: Vec<Msg>,
    /// Where `msgs` are kept, and the tab and document they belong to.
    file: Option<PathBuf>,
    doc: Option<(Option<crate::tabs::TabId>, Option<String>, Option<PathBuf>)>,
    /// Attached to the next question.
    pub(crate) chips: Vec<Chip>,
    /// The top-level frame every question is asked in until it is removed. It
    /// belongs to the document in front, not the thread, so *New chat* keeps it.
    pub(crate) scope: Option<Chip>,
    /// The scopes of the documents behind, by tab, put back when one comes to
    /// the front. Never saved.
    scopes: std::collections::HashMap<Option<crate::tabs::TabId>, Chip>,
    pub(crate) draft: String,
    /// The earlier question `Ctrl+↑` has stepped to, from the newest.
    pub(crate) recall: Option<usize>,
    /// Counts the threads shown, so a row's unfolded state, kept by message
    /// index, does not carry over to another thread.
    pub(crate) thread_epoch: u64,
    /// This chat's level; Settings holds the default.
    pub(crate) level: Option<Level>,
    live: Option<Live>,
    running: Option<Running>,
    lookup: Option<Lookup>,
    /// Settings' own lookup, for the agent and path not yet saved, so its
    /// hint answers the moment either changes without moving the panel's.
    settings_lookup: Option<Lookup>,
    /// A reply arrived while the panel was shut.
    pub(crate) unseen: bool,
    /// Move the keyboard to the composer this frame.
    pub(crate) focus: bool,
    /// What the agent was shown at its last turn.
    look: Option<prompt::Look>,
    /// The level the live session was given since its last turn, which the
    /// next turn's preamble tells the agent of.
    level_news: Option<Level>,
    /// The scope as the live session was last pictured it: its frame's id and
    /// [`prompt::subtree_hash`].
    scope_shown: Option<(String, u64)>,
    /// Proposals applied from their cards, by proposal id, with the undo step
    /// each made; `None` when a reloaded thread could not find that step again.
    pub(crate) applied: std::collections::HashMap<u64, Option<crate::mcp::propose::Applied>>,
    /// The proposals this thread's cards show, copied from the host as each
    /// arrives and saved with the thread, so a card outlives the host's memory.
    pub(crate) proposals: Vec<crate::mcp::propose::Proposal>,
    /// The layer a chip under the pointer outlines.
    pub(crate) hovered: Option<String>,
    /// The panel's drag edge lights after the layers panel's dwell.
    pub(crate) edge: crate::ui::EdgeDwell,
    /// Counts sessions, so each gets its own client key.
    sessions: u64,
    /// Each harness's program, model and effort as last set in Settings this
    /// session, which come back when it is picked again.
    pub(crate) remembered: std::collections::HashMap<String, (String, String, String)>,
}

impl Assistant {
    /// How full the live conversation's context is, once its harness has said.
    pub(crate) fn context(&self) -> Option<ai::Reading> {
        self.live.as_ref().and_then(|l| l.context)
    }

    /// Whether a turn is in flight.
    pub(crate) fn running(&self) -> bool {
        self.running.is_some()
    }

    /// The live turn's message, its send time and whether the harness has
    /// spoken yet.
    pub(crate) fn live_turn(&self) -> Option<(usize, f64, bool, ai::Harness)> {
        self.running
            .as_ref()
            .map(|r| (r.msg, r.sent, r.alive, r.harness))
    }

    /// The thread before the question just asked and its empty answer, replayed
    /// for a new session of `harness`. A thread another harness wrote is not
    /// replayed; a note saying so goes above the question, once per thread.
    fn replay_for(&mut self, harness: &str) -> String {
        let earlier = &self.msgs[..self.msgs.len().saturating_sub(2)];
        let applied = |id| self.applied.contains_key(&id);
        if let Some(r) = prompt::replay(earlier, harness, &self.proposals, &applied) {
            return r;
        }
        let note = Msg::Note(Note::Said(WITHHELD.into()));
        if !earlier.contains(&note) {
            self.msgs.insert(self.msgs.len().saturating_sub(2), note);
        }
        String::new()
    }

    /// The seal of the program found, for the head.
    pub(crate) fn found(&self) -> Option<&ai::Found> {
        match &self.lookup {
            Some(Lookup::Done(_, _, Ok(f))) => Some(f),
            _ => None,
        }
    }

    /// The person's questions, newest last.
    pub(crate) fn questions(&self) -> Vec<&str> {
        self.msgs
            .iter()
            .filter_map(|m| match m {
                Msg::Person { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Save the thread, leaving out a turn still streaming; a failure is
    /// logged, since the thread is still in memory.
    fn save(&self) -> bool {
        let Some(file) = &self.file else {
            return true;
        };
        let streaming = self.running.as_ref().map(|r| r.msg);
        let applied = |id| self.applied.get(&id).map(|a| a.map(|a| a.depth()));
        let saved = thread::for_saving(&self.msgs, streaming, &self.proposals, &applied);
        match thread::save(file, &saved) {
            Ok(()) => true,
            Err(e) => {
                log::warn!(
                    "assistant: could not save the chat to {}: {e}",
                    file.display()
                );
                false
            }
        }
    }

    /// End the session; a running turn ends with `why` as its note.
    fn end_session(&mut self, why: Option<&str>) {
        if let Some(mut live) = self.live.take() {
            live.session.stop();
            // The level goes now; the rest of the ending (withdrawing a harness's
            // registration, a bounded wait) runs off the UI thread.
            if let Some(g) = &live.grants {
                g.revoke(&live.key);
            }
            let _ = std::thread::Builder::new()
                .name("assistant-end".into())
                .spawn(move || drop(live));
        }
        if self.running.take().is_some()
            && let Some(why) = why
        {
            self.msgs.push(Msg::Note(Note::Said(why.into())));
        }
        self.look = None;
        self.level_news = None;
        self.scope_shown = None;
    }
}

/// The session's client key: unique per session in this window.
fn client_key(n: u64) -> String {
    format!("{CLIENT_KEY_PREFIX}{}-{n}", std::process::id())
}

const CLIENT_KEY_PREFIX: &str = "assistant-";

/// The note a session that cannot replay the thread leaves, once per thread.
const WITHHELD: &str = "The earlier thread was written by another agent and is not replayed.";

/// Whether `key` is one [`client_key`] makes: the proxy serving it is a chat's.
pub(crate) fn is_client_key(key: &str) -> bool {
    key.starts_with(CLIENT_KEY_PREFIX)
}

/// Where sessions make their run folders.
pub(crate) fn run_root() -> PathBuf {
    crate::infra::machine_dir::root_or_temp().join("run")
}

/// At launch, off the UI thread: remove what sessions of a closed Mastik left
/// behind, and, only while the assistant is on, probe its program so the
/// panel need not wait. Off starts nothing.
pub(crate) fn at_launch(prefs: &AssistantPrefs) {
    let warm = prefs.harness().map(|h| (h, prefs.program_path()));
    let _ = std::thread::Builder::new()
        .name("assistant-launch".into())
        .spawn(move || {
            ai::sweep(&run_root());
            if let Some((h, program)) = warm {
                ai::warm(h, program);
            }
        });
}

/// A tool call's argument in the agent's terms: a layer id, a query, a name.
fn arg_of(input: &serde_json::Value) -> String {
    const KEYS: [&str; 8] = [
        "id", "ids", "query", "name", "verb", "title", "document", "tool",
    ];
    for k in KEYS {
        match input.get(k) {
            Some(serde_json::Value::String(s)) => return s.clone(),
            Some(serde_json::Value::Array(a)) if !a.is_empty() => {
                let first = a[0].as_str().unwrap_or_default();
                return match a.len() {
                    1 => first.to_owned(),
                    n => format!("{first} +{}", n - 1),
                };
            }
            _ => {}
        }
    }
    String::new()
}

/// A tool result cut short: *image*, the error's first line, or a line count.
fn result_of(text: &str, is_error: bool, image: bool) -> String {
    if image {
        return "image".into();
    }
    if is_error {
        let line = text.lines().next().unwrap_or("failed").trim();
        return match line.char_indices().nth(60) {
            Some((i, _)) => format!("{}…", &line[..i]),
            None => line.to_owned(),
        };
    }
    let lines = text.lines().count().max(1);
    match lines {
        1 => "1 line".into(),
        n => format!("+{n} lines"),
    }
}

/// The proposal id a `propose_edit` result names.
fn proposal_in(text: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()?
        .get("proposal")?
        .as_u64()
}

/// What the command bar's `/ai` request came to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// Sent; the reply is the thread's message at this place.
    Sent(usize),
    /// The program is still being looked for: nothing was sent yet.
    Looking,
    /// Why nothing will be sent.
    Refused(String),
}

/// What an ended `/ai` reply came to. `said` is its sentence of what it did or
/// what the script does, which is all the bar shows of it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BarReply {
    /// A script the person runs, from a reply that changed nothing.
    Script {
        script: String,
        said: Option<String>,
    },
    /// The edits it proposed, by proposal id, which the person applies.
    Proposals { ids: Vec<u64>, said: Option<String> },
    /// Edits it made itself, or an answer.
    Said(Option<String>),
}

/// An ended `/ai` reply's [`BarReply`]. Proposals come first; a script counts
/// only from a reply that wrote nothing, since one that edited has done the
/// work and its code block shows how.
fn bar_reply(parts: &[Part]) -> BarReply {
    let tools = || {
        parts.iter().filter_map(|p| match p {
            Part::Tool(t) if t.state == ToolState::Done => Some(t),
            _ => None,
        })
    };
    let proposals: Vec<u64> = tools().filter_map(|t| t.proposal).collect();
    // `call` is a door to the level's other tools; its row names the one it ran.
    let wrote = tools().any(|t| {
        let tool = match t.name.as_str() {
            "call" => t.arg.as_str(),
            name => name,
        };
        !crate::mcp::access::allowed(Level::Look, tool)
    });
    let prose: Vec<&str> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Text(t) => Some(t.as_str()),
            Part::Tool(_) => None,
        })
        .collect();
    let blocks = markdown::parse(&prose.join("\n\n"));
    let sentence = |b: &markdown::Block| match b {
        markdown::Block::Para(spans) => {
            let text: String = spans
                .iter()
                .map(|s| match s {
                    markdown::Span::Text(t)
                    | markdown::Span::Strong(t)
                    | markdown::Span::Em(t)
                    | markdown::Span::Code(t) => t.as_str(),
                })
                .collect();
            let text = text.trim().trim_end_matches(':').trim_end().to_owned();
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    };
    let last_said = |upto: usize| blocks[..upto].iter().rev().find_map(sentence);
    if !proposals.is_empty() {
        return BarReply::Proposals {
            ids: proposals,
            said: last_said(blocks.len()),
        };
    }
    let code: Vec<(usize, &str, &str)> = blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| match b {
            markdown::Block::Code { lang, text } => Some((i, lang.as_str(), text.as_str())),
            _ => None,
        })
        .collect();
    let luau = code
        .iter()
        .rev()
        .find(|(_, lang, _)| markdown::is_luau(lang));
    let bare = match code.as_slice() {
        [c @ (_, "", _)] => Some(c),
        _ => None,
    };
    match luau.or(bare) {
        Some((at, _, text)) if !wrote => BarReply::Script {
            script: text.trim_end().to_owned(),
            said: last_said(*at),
        },
        _ => BarReply::Said(last_said(blocks.len())),
    }
}

impl MastikApp {
    /// The level the chat in front runs at.
    pub(crate) fn assistant_level(&self) -> Level {
        self.assistant
            .level
            .unwrap_or_else(|| self.prefs.assistant.level())
    }

    /// Why the composer cannot send now, or `None`.
    pub(crate) fn assistant_blocked(&mut self) -> Option<Why> {
        let Some(h) = self.prefs.assistant.harness() else {
            return Some(Why::Off);
        };
        if self.prefs.private {
            return Some(Why::Private);
        }
        if self.session.path.is_none() {
            return Some(Why::NoDocument);
        }
        match self.assistant_lookup(h) {
            None => Some(Why::Looking(h)),
            Some(Err(nf)) => Some(Why::NotFound(h, nf)),
            Some(Ok(f)) if !f.answered => Some(Why::Unanswered(h)),
            Some(Ok(f)) if f.seal == ai::Seal::Unknown => Some(Why::Unsealed(h)),
            Some(Ok(_)) => None,
        }
    }

    /// *Look again*: find the program afresh, its `--help` probed again, for a
    /// program installed or updated since, or a probe that did not finish.
    pub(crate) fn assistant_look_again(&mut self) {
        if let Some(h) = self.prefs.assistant.harness() {
            ai::forget_probes(h);
        }
        self.assistant.lookup = None;
    }

    /// Hold the panel's lookup for `h` as running (`None`) or as ended with
    /// `found`, so a test never runs a real program.
    #[cfg(test)]
    pub(crate) fn hold_lookup(
        &mut self,
        h: ai::Harness,
        found: Option<Result<ai::Found, ai::NotFound>>,
    ) {
        let over = self.prefs.assistant.program_path();
        self.assistant.lookup = Some(match found {
            Some(f) => Lookup::Done(h, over, f),
            None => {
                let (tx, rx) = std::sync::mpsc::channel();
                // A dropped sender reads as a probe that died, which looks again.
                std::mem::forget(tx);
                Lookup::Pending(h, over, rx)
            }
        });
    }

    /// The program for `h` as Settings asks for it, looked up off the UI
    /// thread; `None` while the probe runs.
    fn assistant_lookup(&mut self, h: ai::Harness) -> Option<Result<ai::Found, ai::NotFound>> {
        let over = self.prefs.assistant.program_path();
        poll_lookup(
            &mut self.assistant.lookup,
            &self.egui_ctx,
            h,
            over,
            std::time::Duration::ZERO,
        )
    }

    /// The program Settings' unsaved `h` and `over` name, looked up off the
    /// UI thread; `None` while the probe runs.
    pub(crate) fn assistant_settings_lookup(
        &mut self,
        h: ai::Harness,
        over: Option<PathBuf>,
    ) -> Option<Result<ai::Found, ai::NotFound>> {
        poll_lookup(
            &mut self.assistant.settings_lookup,
            &self.egui_ctx,
            h,
            over,
            TYPING_QUIET,
        )
    }
}

/// How long Settings' Path text must stay unchanged before it is probed: the
/// probe runs the program, and each half-typed name would run whatever it
/// names.
const TYPING_QUIET: std::time::Duration = std::time::Duration::from_millis(700);

/// `ai::find`, which runs the program it finds. A test finds none, so an app it
/// drives never starts the assistant installed on the machine.
fn find(h: ai::Harness, over: Option<&std::path::Path>) -> Result<ai::Found, ai::NotFound> {
    if cfg!(test) {
        return Err(ai::NotFound {
            program: h.program(),
            looked_in: Vec::new(),
        });
    }
    ai::find(h, over)
}

/// The lookup in `slot` for `h` and `over`, started afresh when either
/// differs from the one it holds and has stayed so for `quiet`; `None` while
/// it waits or its probe runs.
fn poll_lookup(
    slot: &mut Option<Lookup>,
    ctx: &egui::Context,
    h: ai::Harness,
    over: Option<PathBuf>,
    quiet: std::time::Duration,
) -> Option<Result<ai::Found, ai::NotFound>> {
    let stale = match &*slot {
        Some(Lookup::Typed(lh, lo, since)) if *lh == h && *lo == over => {
            let left = quiet.saturating_sub(since.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                return None;
            }
            true
        }
        Some(Lookup::Typed(..)) => {
            *slot = Some(Lookup::Typed(h, over, std::time::Instant::now()));
            ctx.request_repaint_after(quiet);
            return None;
        }
        Some(Lookup::Pending(lh, lo, _)) | Some(Lookup::Done(lh, lo, _)) => *lh != h || *lo != over,
        None => true,
    };
    let waited = matches!(slot, Some(Lookup::Typed(..)));
    if stale && !quiet.is_zero() && !waited && slot.is_some() {
        *slot = Some(Lookup::Typed(h, over, std::time::Instant::now()));
        ctx.request_repaint_after(quiet);
        return None;
    }
    if stale {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let o = over.clone();
        let spawned = std::thread::Builder::new()
            .name("assistant-find".into())
            .spawn(move || {
                let _ = tx.send(find(h, o.as_deref()));
                ctx.request_repaint();
            });
        if spawned.is_err() {
            return Some(find(h, over.as_deref()));
        }
        *slot = Some(Lookup::Pending(h, over, rx));
    }
    if let Some(Lookup::Pending(lh, lo, rx)) = &*slot {
        match rx.try_recv() {
            Ok(found) => {
                *slot = Some(Lookup::Done(*lh, lo.clone(), found));
            }
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                return None;
            }
        }
    }
    match &*slot {
        Some(Lookup::Done(_, _, r)) => Some(r.clone()),
        _ => None,
    }
}

impl MastikApp {
    /// Open or close the panel. Opening closes its siblings, which share its
    /// place; closing keeps the thread, the draft and a running turn.
    pub(crate) fn toggle_assistant(&mut self) {
        if self.assistant.open {
            self.assistant.open = false;
        } else {
            self.open_assistant();
        }
    }

    /// Open the panel, attaching nothing.
    pub(crate) fn open_assistant(&mut self) {
        if self.prefs.private {
            self.session.info(crate::private::DECLINE_ASK);
            return;
        }
        self.kits.picker = None;
        self.vars.browser = None;
        self.doc_now.asset_panel = None;
        self.assistant.open = true;
        self.assistant.unseen = false;
        self.assistant.focus = true;
        // A program missing or a probe that did not finish is looked for again
        // each time the panel opens; a probe's answer is kept.
        if let Some(Lookup::Done(_, _, found)) = &self.assistant.lookup
            && !found.as_ref().is_ok_and(|f| f.answered)
        {
            self.assistant.lookup = None;
        }
    }

    /// Attach the selection as chips, open the panel and focus the composer:
    /// the context menu's *Ask the assistant* and the ask button.
    pub(crate) fn ask_assistant(&mut self) {
        let chips = self.selection_chips();
        for c in chips {
            if !self.assistant.chips.iter().any(|k| k.id == c.id) {
                self.assistant.chips.push(c);
            }
        }
        self.open_assistant();
    }

    /// The selection as chips.
    pub(crate) fn selection_chips(&self) -> Vec<Chip> {
        self.session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.chip_of(*id))
            .collect()
    }

    /// A layer as a chip, as it is now.
    fn chip_of(&self, id: NodeId) -> Option<Chip> {
        let n = self.session.doc.get(id)?;
        let r = self.session.resolved.world_bounds(id);
        Some(Chip {
            id: id.to_wire(),
            name: n.name().to_owned(),
            kind: mastik_export::snapshot::kind_name(n.kind()).to_owned(),
            w: r.map_or(0.0, |r| r.width()),
            h: r.map_or(0.0, |r| r.height()),
        })
    }

    /// The layer the assistant could be scoped to: the selection when it is
    /// one frame placed directly on its page, a screen.
    pub(crate) fn scope_candidate(&self) -> Option<NodeId> {
        let [id] = self.session.selection.ids()[..] else {
            return None;
        };
        let n = self.session.doc.get(id)?;
        (matches!(n.kind(), mastik_core::NodeKind::Artboard { .. })
            && n.parent().is_some_and(|p| self.session.doc.is_page(p)))
        .then_some(id)
    }

    /// Whether the assistant is scoped to `id`.
    pub(crate) fn scoped_to(&self, id: NodeId) -> bool {
        self.assistant
            .scope
            .as_ref()
            .is_some_and(|c| c.id == id.to_wire())
    }

    /// The scope button and the menu's row: scope the assistant to the
    /// selected frame, opening the panel, or remove the scope it already has.
    pub(crate) fn toggle_assistant_scope(&mut self) {
        let Some(id) = self.scope_candidate() else {
            return;
        };
        if self.scoped_to(id) {
            self.assistant.scope = None;
            return;
        }
        self.scope_assistant_to(id);
    }

    /// Scope the assistant to frame `id`, replacing any scope it had, and open
    /// the panel with the composer focused, as attaching does.
    pub(crate) fn scope_assistant_to(&mut self, id: NodeId) {
        if self.prefs.private {
            return self.open_assistant();
        }
        self.assistant.scope = self.chip_of(id);
        self.open_assistant();
    }

    /// The scope as it goes with a question: its name and size as they are now,
    /// and nothing once its frame is gone.
    pub(crate) fn scope_now(&self) -> Option<Chip> {
        let c = self.assistant.scope.as_ref()?;
        self.chip_of(NodeId::from_wire(&c.id)?)
    }

    /// Whether every selected layer is attached already: the selection's ask
    /// button gives way to its layers' lit ones.
    pub(crate) fn selection_attached(&self) -> bool {
        let ids = self.session.selection.ids();
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.assistant.chips.iter().any(|c| c.id == id.to_wire()))
    }

    /// Whether a chip's layer is gone from the document.
    pub(crate) fn chip_gone(&self, chip: &Chip) -> bool {
        NodeId::from_wire(&chip.id).is_none_or(|id| self.session.doc.get(id).is_none())
    }

    /// Select a layer by its wire id and zoom to it, on its own page.
    pub(crate) fn assistant_select(&mut self, wire: &str) {
        let Some(id) = NodeId::from_wire(wire).filter(|id| self.session.doc.get(*id).is_some())
        else {
            return;
        };
        if let Some(page) = self.session.doc.page_of(id) {
            self.go_to_page(page);
        }
        self.session.selection.set_one(id);
        self.zoom_to(self.selection_bounds());
    }

    /// A layer's name by wire id, for chips in replies.
    pub(crate) fn layer_name(&self, wire: &str) -> Option<String> {
        let id = NodeId::from_wire(wire)?;
        self.session.doc.get(id).map(|n| n.name().to_owned())
    }

    /// End a live chat whose grant no longer holds, on any view: private mode,
    /// the assistant turned off, or its tab no longer the one in front.
    /// [`Self::assistant_pass`] runs only under the editor, and the agents'
    /// calls are drained on every view, so without this a tab closed from the
    /// library kept its chat's grant, and the agent was told to reopen it.
    pub(crate) fn assistant_guard(&mut self) {
        if self.assistant.live.is_none() {
            return;
        }
        let why = if self.prefs.private {
            "Stopped: private mode turned the assistant off."
        } else if self.prefs.assistant.harness().is_none() {
            "Stopped: the assistant was turned off."
        } else if self
            .assistant
            .doc
            .as_ref()
            .is_some_and(|(tab, ..)| *tab != self.tabs.active)
        {
            "Stopped: the document in front changed."
        } else {
            return;
        };
        self.assistant.end_session(Some(why));
        self.assistant.save();
    }

    /// The frame's assistant work, whether or not the panel shows: follow the
    /// document in front, turn private mode into off, drain the session's
    /// events. Runs under the editor only; [`Self::assistant_guard`] holds the
    /// grant on every view.
    pub(crate) fn assistant_pass(&mut self, ctx: &egui::Context) {
        self.assistant_follow_document();
        if self.prefs.private {
            if self.assistant.open {
                self.assistant.open = false;
            }
            if self.assistant.live.is_some() {
                self.assistant
                    .end_session(Some("Stopped: private mode turned the assistant off."));
                self.assistant.save();
            }
            return;
        }
        if self.prefs.assistant.harness().is_none() && self.assistant.live.is_some() {
            self.assistant
                .end_session(Some("Stopped: the assistant was turned off."));
            self.assistant.save();
        }
        let events = match self.assistant.live.as_mut() {
            Some(live) => live.session.poll(),
            None => return,
        };
        if events.is_empty() {
            if self.assistant.running.is_some() {
                // The seconds count.
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            return;
        }
        let turn = self.assistant.running.is_some();
        let key = self.assistant.live.as_ref().map(|l| l.key.clone());
        for e in events {
            self.assistant_event(e);
        }
        // A `group_steps` group the agent left open closes with its turn.
        if turn
            && self.assistant.running.is_none()
            && let Some(key) = key
        {
            self.mcp_turn_ended(&key);
        }
        ctx.request_repaint();
    }

    /// Load the chat of the document in front when it changes; a running turn
    /// on the one left stops, with a note.
    fn assistant_follow_document(&mut self) {
        let now = (
            self.tabs.active,
            self.session.doc.meta().id.clone(),
            self.session.path.clone(),
        );
        if self.assistant.doc.as_ref() == Some(&now) {
            return;
        }
        // The same document under a new name or a newly minted id keeps its
        // thread and its session, and moves its file. Two tabs holding copies
        // of one file share an id, so the tab must match too.
        let same = self.assistant.doc.as_ref().is_some_and(|(tab, id, path)| {
            *tab == now.0 && ((id.is_some() && *id == now.1) || (path.is_some() && *path == now.2))
        });
        if same {
            // The live session goes on at the new path: the host's clients move
            // with it, and the session counts as started there.
            if let Some((_, _, Some(was))) = &self.assistant.doc
                && let Some(path) = &now.2
                && was != path
                && let Some(host) = &mut self.mcp
            {
                host.document_moved(was, path);
            }
            if let Some(live) = &mut self.assistant.live {
                live.started.doc = now.2.clone();
            }
            let file = thread::file_for(now.1.as_deref(), now.2.as_deref());
            if file != self.assistant.file {
                // The old file goes only once the new one is written.
                let old = std::mem::replace(&mut self.assistant.file, file);
                if self.assistant.save()
                    && let Some(old) = old
                    && Some(&old) != self.assistant.file.as_ref()
                {
                    let _ = std::fs::remove_file(old);
                }
            }
            self.assistant.doc = Some(now);
            return;
        }
        if self.assistant.doc.is_some() {
            self.assistant
                .end_session(Some("Stopped: the document in front changed."));
            self.assistant.save();
        }
        let file = thread::file_for(now.1.as_deref(), now.2.as_deref());
        let saved = file.as_deref().map(thread::load).unwrap_or_default();
        self.assistant.msgs = saved.msgs;
        // An applied card's undo step is found again in the document's
        // history, whose serials were minted afresh.
        let applied: Vec<(&crate::mcp::propose::Proposal, Option<usize>)> = saved
            .proposals
            .iter()
            .filter(|k| k.applied)
            .map(|k| (&k.proposal, k.depth))
            .collect();
        let steps = crate::mcp::propose::applied_steps(&self.session, &applied);
        self.assistant.applied = applied.iter().map(|(p, _)| p.id).zip(steps).collect();
        self.assistant.proposals = saved.proposals.into_iter().map(|k| k.proposal).collect();
        self.assistant.file = file;
        let a = &mut self.assistant;
        if let Some((tab, ..)) = &a.doc
            && let Some(scope) = a.scope.take()
        {
            a.scopes.insert(*tab, scope);
        }
        a.scope = a.scopes.remove(&now.0);
        // A closed tab's scope goes with it.
        let tabs = &self.tabs;
        a.scopes
            .retain(|tab, _| tab.is_none_or(|t| tabs.get(t).is_some()));
        self.assistant.doc = Some(now);
        self.assistant.chips.clear();
        self.assistant.level = None;
        self.assistant.look = None;
        self.assistant.recall = None;
        self.assistant.thread_epoch += 1;
    }

    /// One event from the session, into the live turn.
    fn assistant_event(&mut self, e: ai::Event) {
        if matches!(e, ai::Event::Stopped) {
            self.assistant_stopped();
            return;
        }
        if let ai::Event::Refused(why) = e {
            let Some(r) = self.assistant.running.take() else {
                return;
            };
            // The harness never read the turn, so it was never shown this look,
            // nor told of its level.
            self.assistant.look = r.look_before;
            self.assistant.scope_shown = r.scope_before;
            if r.told_level.is_some() && self.assistant.level_news.is_none() {
                self.assistant.level_news = r.told_level;
            }
            self.assistant.msgs.push(Msg::Note(Note::Failed {
                text: why.to_string(),
                question: r.question,
                details: r.diagnostics,
            }));
            self.assistant.save();
            return;
        }
        let a = &mut self.assistant;
        let Some(r) = a.running.as_mut() else {
            return;
        };
        let msg = r.msg;
        let parts = match a.msgs.get_mut(msg) {
            Some(Msg::Agent { parts, .. }) => parts,
            _ => return,
        };
        let mut proposed = None;
        match e {
            ai::Event::Alive => r.alive = true,
            ai::Event::Context(reading) => {
                if let Some(l) = a.live.as_mut() {
                    // A reading without a window keeps the one already named.
                    let window = reading.window.or(l.context.and_then(|c| c.window));
                    l.context = Some(ai::Reading { window, ..reading });
                }
            }
            ai::Event::Text(t) => {
                r.alive = true;
                match parts.last_mut() {
                    Some(Part::Text(s)) => s.push_str(&t),
                    _ => parts.push(Part::Text(t)),
                }
            }
            ai::Event::ToolCall { id, name, input } => {
                r.alive = true;
                parts.push(Part::Tool(ToolRow {
                    id,
                    arg: arg_of(&input),
                    name,
                    state: ToolState::Running,
                    result: String::new(),
                    proposal: None,
                }));
            }
            ai::Event::ToolResult {
                id,
                text,
                is_error,
                image,
            } => {
                let row = parts.iter_mut().rev().find_map(|p| match p {
                    Part::Tool(t) if t.id == id => Some(t),
                    _ => None,
                });
                if let Some(t) = row {
                    t.state = match is_error {
                        true => ToolState::Failed,
                        false => ToolState::Done,
                    };
                    t.result = result_of(&text, is_error, image);
                    // `call` is a door to the level's other tools; its row
                    // names the one it ran.
                    let proposes =
                        t.name == "propose_edit" || (t.name == "call" && t.arg == "propose_edit");
                    if proposes && !is_error {
                        t.proposal = proposal_in(&text);
                        proposed = t.proposal;
                    }
                }
            }
            // Taken before the borrow above.
            ai::Event::Stopped | ai::Event::Refused(_) => {}
            ai::Event::Diagnostic(line) => {
                r.diagnostics.push_str(&line);
                r.diagnostics.push('\n');
            }
            ai::Event::Done {
                seconds,
                input_tokens,
                cached_tokens,
                output_tokens,
                is_error,
            } => {
                let tokens = match (input_tokens, output_tokens) {
                    (None, None) => None,
                    (i, o) => Some(i.unwrap_or(0) + o.unwrap_or(0)),
                };
                if let Some(Msg::Agent { stats, .. }) = a.msgs.get_mut(msg) {
                    *stats = Some(Stats {
                        seconds,
                        tokens,
                        cached: cached_tokens.filter(|_| tokens.is_some()),
                    });
                }
                // A turn the harness ended as failed says so, whether or not it
                // wrote a reason.
                if is_error && let Some(r) = a.running.take() {
                    a.msgs.push(Msg::Note(Note::Failed {
                        text: format!("{} ended the turn with an error.", r.harness.label()),
                        question: r.question,
                        details: r.diagnostics,
                    }));
                }
                a.running = None;
                if !a.open {
                    a.unseen = true;
                }
                a.save();
            }
            ai::Event::Exited {
                code,
                signed_out,
                diagnostics,
            } => {
                let r = a.running.take().expect("checked above");
                let label = r.harness.label();
                // Signed out blocks nothing: the session ends below, so once
                // the person has signed in, *Ask again* starts a new one.
                let text = match (signed_out, code) {
                    (true, _) => signed_out_note(r.harness),
                    (false, Some(c)) => {
                        format!("{label} stopped before answering (exit code {c}).")
                    }
                    (false, None) => format!("{label} stopped before answering."),
                };
                let mut details = r.diagnostics;
                details.push_str(&diagnostics);
                a.msgs.push(Msg::Note(Note::Failed {
                    text,
                    question: r.question,
                    details,
                }));
                // A child that died takes its thread with it; the next question
                // starts a session and replays the prose. Ended as any session
                // is, so its withdrawal runs off the UI thread.
                a.end_session(None);
                if !a.open {
                    a.unseen = true;
                }
                a.save();
            }
        }
        // The thread keeps its own copy, which it saves; the host keeps only
        // its last few, in memory.
        if let Some(id) = proposed
            && !self.assistant.proposals.iter().any(|p| p.id == id)
            && let Some(p) = self.mcp.as_ref().and_then(|h| h.proposal(id))
        {
            self.assistant.proposals.push(p.clone());
        }
    }

    /// Send a question with the chips attached, asked in `scope`; `text` is the
    /// person's words. Answers whether the question was taken: `false` leaves
    /// the draft for the person, as while the program is still being looked for.
    pub(crate) fn assistant_send(
        &mut self,
        text: String,
        chips: Vec<Chip>,
        scope: Option<Chip>,
    ) -> bool {
        self.assistant_send_as(text, chips, scope, None)
    }

    /// The command bar's `/ai`: send `request` with the selection attached, for
    /// an edit or, when it asks for one, a Luau script; `named` are the labels
    /// the request names, which a script reads too. While the program is still
    /// being looked for nothing is sent and the bar asks again.
    pub(crate) fn assistant_ask_bar(&mut self, request: &str, named: &[(String, NodeId)]) -> Asked {
        if self.assistant.running.is_some() {
            return Asked::Refused(
                "The assistant is answering: wait for it, or stop it in its panel".into(),
            );
        }
        match self.assistant_blocked() {
            None => {}
            Some(Why::Looking(_)) => return Asked::Looking,
            Some(why) => return Asked::Refused(why.sentence()),
        }
        let chips = self.selection_chips();
        let mut turn = prompt::bar_request(request);
        let labels: Vec<(&str, String)> = named
            .iter()
            .map(|(label, id)| (label.as_str(), id.to_wire()))
            .collect();
        turn.push_str(&prompt::bar_labels(&labels));
        let scope = self.scope_now();
        self.assistant_send_as(format!("/ai {request}"), chips, scope, Some(turn));
        match &self.assistant.running {
            Some(r) => Asked::Sent(r.msg),
            None => Asked::Refused(
                self.assistant
                    .msgs
                    .iter()
                    .rev()
                    .find_map(|m| match m {
                        Msg::Note(Note::Failed { text, .. }) => Some(text.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "The assistant could not start".into()),
            ),
        }
    }

    /// What the reply at `msg` to `/ai request` came to, once its turn has
    /// ended (`None` while it runs). `Err` when the thread no longer holds that
    /// question there: a new chat, or another document's thread in front.
    pub(crate) fn assistant_bar_reply(
        &self,
        msg: usize,
        request: &str,
    ) -> Option<Result<BarReply, String>> {
        if self
            .assistant
            .running
            .as_ref()
            .is_some_and(|r| r.msg == msg)
        {
            return None;
        }
        let asked = msg
            .checked_sub(1)
            .and_then(|q| self.assistant.msgs.get(q))
            .is_some_and(
                |m| matches!(m, Msg::Person { text, .. } if *text == format!("/ai {request}")),
            );
        let (true, Some(Msg::Agent { parts, .. })) = (asked, self.assistant.msgs.get(msg)) else {
            return Some(Err("The reply is gone from the assistant's thread".into()));
        };
        Some(Ok(bar_reply(parts)))
    }

    /// [`Self::assistant_send`], the model given `turn` in place of `text` when
    /// there is one, while the thread shows `text`.
    fn assistant_send_as(
        &mut self,
        text: String,
        chips: Vec<Chip>,
        scope: Option<Chip>,
        turn: Option<String>,
    ) -> bool {
        let text = text.trim().to_owned();
        if text.is_empty() || self.assistant.running.is_some() {
            return false;
        }
        if self.assistant_blocked().is_some() {
            return false;
        }
        // A question of the panel's own: the bar's `/ai` request in the log
        // takes no more of the assistant's steps.
        if turn.is_none() {
            self.session.command_log.close_ai();
        }
        let Some(h) = self.prefs.assistant.harness() else {
            return false;
        };
        let chips: Vec<Chip> = chips.into_iter().filter(|c| !self.chip_gone(c)).collect();
        let scope = scope.filter(|c| !self.chip_gone(c));
        let earlier: Vec<String> = {
            let q = self.assistant.questions();
            q.iter()
                .rev()
                .take(prompt::EARLIER)
                .rev()
                .map(|s| (*s).to_owned())
                .collect()
        };
        self.assistant.msgs.push(Msg::Person {
            text: text.clone(),
            chips: chips.clone(),
            scope: scope.clone(),
        });
        self.assistant.msgs.push(Msg::Agent {
            speaker: h.speaker().into(),
            harness: h.key().into(),
            parts: Vec::new(),
            stats: None,
        });
        self.assistant.recall = None;
        let now = self.egui_ctx.input(|i| i.time);
        let ensured = self.assistant_ensure_session(h);
        // Taken after the session starts: a new one may insert a note above the question.
        let msg = self.assistant.msgs.len() - 1;
        let question = msg - 1;
        if let Err(why) = ensured {
            self.assistant.msgs.push(Msg::Note(Note::Failed {
                text: why,
                question,
                details: String::new(),
            }));
            self.assistant.save();
            return true;
        }
        // The preamble: what moved since the last turn, the page, the selection.
        let snap = mastik_export::snapshot(&self.session.doc, &self.session.resolved);
        let rev = self.session.revision();
        let page_id = self.session.page.to_wire();
        let page = self
            .session
            .doc
            .get(self.session.page)
            .map(|n| n.name().to_owned())
            .unwrap_or_default();
        let selection: Vec<String> = self
            .session
            .selection
            .ids()
            .iter()
            .map(|id| id.to_wire())
            .collect();
        let earlier_refs: Vec<&str> = earlier.iter().map(String::as_str).collect();
        // The scope is pictured while the agent has not seen it as it is now;
        // it leads, and stands in for the same frame attached.
        let scope_seen = scope
            .as_ref()
            .map(|c| (c.id.clone(), prompt::subtree_hash(&snap, &c.id)));
        let scope_due = scope_seen.is_some() && scope_seen != self.assistant.scope_shown;
        let mut pictured: Vec<Chip> = scope.iter().filter(|_| scope_due).cloned().collect();
        pictured.extend(
            chips
                .iter()
                .filter(|c| !pictured.iter().any(|p| p.id == c.id))
                .cloned()
                .collect::<Vec<_>>(),
        );
        let (pictured, images): (Vec<Chip>, Vec<Vec<u8>>) = match h.takes_images() {
            true => self.chip_renders(&pictured).into_iter().unzip(),
            false => (pictured, Vec::new()),
        };
        let scope_pictured =
            scope_due && pictured.first().map(|c| &c.id) == scope.as_ref().map(|c| &c.id);
        let look = prompt::Look::of(rev, &snap, &self.session.doc);
        let pre = prompt::preamble(&prompt::Turn {
            rev,
            now: &look,
            snap: &snap,
            since: self.assistant.look.as_ref(),
            page: &page,
            selection: &selection,
            attached: &chips,
            scope: scope.as_ref(),
            earlier: &earlier_refs,
            page_id: &page_id,
            level: self.assistant.level_news,
            pictured: &pictured,
            scope_pictured,
            images: h.takes_images(),
        });
        let turn = ai::Turn {
            text: format!("{pre}{}", turn.as_deref().unwrap_or(&text)),
            images,
        };
        let sent = match self.assistant.live.as_mut() {
            Some(live) => live.session.send(turn),
            None => return true,
        };
        match sent {
            // What the agent was shown moves on only with a turn it was sent.
            Ok(()) => {
                let look_before = self.assistant.look.replace(look);
                let told_level = self.assistant.level_news.take();
                let scope_before = match scope_pictured {
                    true => std::mem::replace(&mut self.assistant.scope_shown, scope_seen),
                    false => self.assistant.scope_shown.clone(),
                };
                self.assistant.running = Some(Running {
                    msg,
                    question,
                    sent: now,
                    alive: false,
                    harness: h,
                    diagnostics: String::new(),
                    stopping: false,
                    look_before,
                    told_level,
                    scope_before,
                });
            }
            Err(refusal) => {
                self.assistant.msgs.push(Msg::Note(Note::Failed {
                    text: refusal.to_string(),
                    question,
                    details: String::new(),
                }));
            }
        }
        self.assistant.save();
        true
    }

    /// Each pictured layer at 1×, or smaller where its longer side would pass
    /// [`crate::mcp::PNG_CEILING`], for a harness whose input takes images,
    /// beside its chip; a layer with nothing to draw is left out.
    fn chip_renders(&self, chips: &[Chip]) -> Vec<(Chip, Vec<u8>)> {
        chips
            .iter()
            .filter_map(|c| {
                let id = NodeId::from_wire(&c.id)?;
                // 1×, scaled down so a large board stays a bounded raster.
                let view = mastik_export::extent(&self.session.resolved, &[id])?;
                let longest = view.width().max(view.height()).max(1.0);
                let opts = mastik_export::png::RasterOpts {
                    scale: (crate::mcp::PNG_CEILING as f64 / longest).min(1.0),
                    ..Default::default()
                };
                let r = mastik_export::png::raster_of(
                    &self.session.doc,
                    &self.session.resolved,
                    &[id],
                    &opts,
                )?;
                let png = mastik_export::png::encode_rgba8(&r.rgba, r.width, r.height);
                Some((c.clone(), png))
            })
            .collect()
    }

    /// What a session for `h` would be started with now.
    fn assistant_started(&self, h: ai::Harness) -> Started {
        let p = &self.prefs.assistant;
        Started {
            harness: h,
            program: p.program_path(),
            model: p.model.trim().to_owned(),
            effort: p.effort.clone(),
            instructions: p.instructions.clone(),
            level: self.assistant_level(),
            doc: self.session.path.clone(),
        }
    }

    /// Start a session unless the live one was started with what Settings and
    /// the head ask for now.
    fn assistant_ensure_session(&mut self, h: ai::Harness) -> Result<(), String> {
        let want = self.assistant_started(h);
        if self
            .assistant
            .live
            .as_ref()
            .is_some_and(|l| l.started == want)
        {
            return Ok(());
        }
        self.assistant.end_session(None);
        // The chat's level lives in the window's grants; with no endpoint there
        // is nowhere to hold it.
        if self.mcp.is_none() {
            return Err(
                "Mastik could not open its connection for agents, so the assistant cannot work \
                 on this document. Restart Mastik and try again."
                    .into(),
            );
        }
        let found = match self.assistant_lookup(h) {
            Some(Ok(f)) => f,
            Some(Err(nf)) => return Err(Why::NotFound(h, nf).sentence()),
            None => return Err(Why::Looking(h).sentence()),
        };
        let replay = self.assistant.replay_for(h.key());
        self.assistant.level_news = None;
        self.assistant.sessions += 1;
        let key = client_key(self.assistant.sessions);
        let Ok(exe) = std::env::current_exe() else {
            return Err("Mastik could not find its own program to serve the agent.".into());
        };
        let mut mcp_args = vec!["mcp-proxy".to_owned(), "--client".to_owned(), key.clone()];
        if let Some(doc) = &want.doc {
            mcp_args.push("--document".into());
            mcp_args.push(doc.display().to_string());
        }
        let config = ai::Config {
            harness: h,
            program: found.path.clone(),
            model: want.model.clone(),
            effort: want.effort.clone(),
            allowed_tools: self.assistant_tools(want.level),
            system_prompt: prompt::system(want.level, &want.instructions, &replay),
            mcp_exe: exe,
            mcp_args,
            run_root: run_root(),
        };
        let ctx = self.egui_ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx.request_repaint());
        // Granted by key before the child can connect, then by process too.
        self.assistant_grant(&key, want.level, Arc::new(|_| false));
        let session = match ai::Session::start(config, wake) {
            Ok(s) => s,
            Err(r) => {
                if let Some(host) = &self.mcp {
                    host.grants().revoke(&key);
                }
                return Err(r.to_string());
            }
        };
        self.assistant_grant(&key, want.level, session.owner());
        self.assistant.live = Some(Live {
            session,
            started: want,
            key,
            grants: self.mcp.as_ref().map(|h| h.grants()),
            replay,
            context: None,
        });
        self.assistant.look = None;
        Ok(())
    }

    /// The bare MCP tool names a level lists to the harness.
    fn assistant_tools(&self, level: Level) -> Vec<String> {
        crate::mcp::access::listed(level)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    /// Tell the MCP host which level a chat's key and its processes hold.
    fn assistant_grant(&self, key: &str, level: Level, owner: crate::mcp::access::Owns) {
        if let Some(host) = &self.mcp {
            host.grants().grant(key, level, owner);
        }
    }

    /// Stop the running turn; it ends when the harness says it has.
    pub(crate) fn assistant_stop(&mut self) {
        let Some(r) = self.assistant.running.as_mut() else {
            return;
        };
        r.stopping = true;
        match self.assistant.live.as_mut() {
            Some(live) => live.session.stop(),
            None => self.assistant_stopped(),
        }
    }

    /// The stopped turn has ended. The next question resumes the session, or,
    /// when the harness never named its conversation (Copilot names it only as
    /// a turn ends), starts a new one with the thread's prose replayed.
    fn assistant_stopped(&mut self) {
        if self.assistant.running.take().is_none() {
            return;
        }
        let resumes = self
            .assistant
            .live
            .as_ref()
            .is_some_and(|l| l.session.resumable());
        let note = match resumes {
            true => "Stopped. The next question resumes the session.",
            false => {
                self.assistant.end_session(None);
                "Stopped. The next question starts a new session with the thread so far."
            }
        };
        self.assistant.msgs.push(Msg::Note(Note::Said(note.into())));
        self.assistant.save();
    }

    /// Whether *Stop* was pressed and the harness has not yet ended the turn.
    pub(crate) fn assistant_stopping(&self) -> bool {
        self.assistant.running.as_ref().is_some_and(|r| r.stopping)
    }

    /// Start the thread over.
    pub(crate) fn assistant_new_chat(&mut self) {
        self.assistant.end_session(None);
        self.assistant.msgs.clear();
        self.assistant.applied.clear();
        self.assistant.proposals.clear();
        self.assistant.recall = None;
        self.assistant.thread_epoch += 1;
        self.assistant.save();
        self.assistant.focus = true;
    }

    /// Switch the chat's level, keeping the session where its harness can take
    /// the new grant ([`Self::assistant_regrant`]); where it cannot, the session
    /// ends and the next question starts one with the prose replayed.
    pub(crate) fn assistant_set_level(&mut self, level: Level) {
        if self.assistant_level() == level {
            return;
        }
        self.assistant.level = Some(level);
        self.assistant_follow_level();
    }

    /// Bring the live session to the level the chat runs at now: regranted
    /// in place, or ended when its harness cannot keep its conversation.
    fn assistant_follow_level(&mut self) {
        let level = self.assistant_level();
        let behind = self
            .assistant
            .live
            .as_ref()
            .is_some_and(|l| l.started.level != level);
        if behind && !self.assistant_regrant(level) {
            self.assistant
                .end_session(Some("Stopped: the access level changed."));
            self.assistant.save();
        }
    }

    /// Give the live session `level` and keep it: the host's grant changes at
    /// once, the harness takes the new tools and system prompt from the next
    /// question, whose preamble tells the agent. `false` when the harness
    /// cannot keep the conversation (`ai::Session::set_access`), nothing
    /// changed.
    fn assistant_regrant(&mut self, level: Level) -> bool {
        let tools = self.assistant_tools(level);
        let Some(live) = self.assistant.live.as_mut() else {
            return false;
        };
        let system = prompt::system(level, &live.started.instructions, &live.replay);
        if !live.session.set_access(tools, system) {
            return false;
        }
        live.started.level = level;
        // The host's grants, which the session holds until it ends.
        if let Some(g) = &live.grants {
            g.grant(&live.key, level, live.session.owner());
        }
        self.assistant.level_news = Some(level);
        true
    }

    /// Ask the question a failure note answered again, with its chips and in
    /// its scope.
    pub(crate) fn assistant_ask_again(&mut self, question: usize) {
        if let Some(Msg::Person { text, chips, scope }) = self.assistant.msgs.get(question).cloned()
        {
            self.assistant_send(text, chips, scope);
        }
    }

    /// Drop the last turn and ask its question again. A send that is not taken
    /// (the assistant blocked, a turn running) puts the turn back; the panel
    /// draws the button disabled while nothing can be sent.
    pub(crate) fn assistant_regenerate(&mut self) {
        let Some(q) = self
            .assistant
            .msgs
            .iter()
            .rposition(|m| matches!(m, Msg::Person { .. }))
        else {
            return;
        };
        let Some(Msg::Person { text, chips, scope }) = self.assistant.msgs.get(q).cloned() else {
            return;
        };
        let dropped = self.assistant.msgs.split_off(q);
        if !self.assistant_send(text, chips, scope) {
            self.assistant.msgs.extend(dropped);
        }
    }

    /// After Settings saves: a change to what the session was started with
    /// stops it, with a note when a turn was running, and finding the program
    /// starts again.
    pub(crate) fn assistant_settings_saved(&mut self, before: &AssistantPrefs) {
        let now = &self.prefs.assistant;
        if before.agent != now.agent || before.program != now.program {
            self.assistant.lookup = None;
        }
        let changed = before.agent != now.agent
            || before.program != now.program
            || before.model != now.model
            || before.effort != now.effort
            || before.instructions != now.instructions;
        if changed && self.assistant.live.is_some() {
            self.assistant
                .end_session(Some("Stopped: the assistant's settings changed."));
            self.assistant.save();
        }
        // A chat on the default access follows it, as a switch in the head does.
        self.assistant_follow_level();
        let now = &self.prefs.assistant;
        if let Some(h) = now.harness() {
            ai::warm(h, now.program_path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every character of the off sentence draws a glyph of the UI face, not
    /// the missing-glyph box: its menu path joins with `›`, which the face has.
    /// flip: `Why::sentence` joining with `▸` (U+25B8) → fails at "draws".
    #[test]
    fn the_off_sentence_draws_no_missing_glyph() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let uv = |s: &str| {
            let g = ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    s.to_owned(),
                    egui::FontId::proportional(crate::ui::SMALL_PT),
                    egui::Color32::WHITE,
                )
            });
            g.rows[0].glyphs[0].uv_rect
        };
        let tofu = uv("\u{10FFFD}");
        let words = Why::Off.sentence();
        for c in words.chars().filter(|c| !c.is_whitespace()) {
            assert_ne!(uv(&c.to_string()), tofu, "{c:?} of {words:?} draws");
        }
    }

    /// Lowering a live chat's level keeps its session and changes the host's
    /// grant for its key at once, so its next write is refused.
    ///
    /// flip: `assistant_regrant` returning before the grant → fails at "the
    /// host's grant"; `assistant_follow_level` comparing the wanted level with
    /// itself → fails at "the session's level".
    #[test]
    fn a_lowered_level_regrants_the_live_session() {
        use crate::mcp::access::{Grants, Level, allowed};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let grants = Grants::default();
        let key = client_key(7);
        grants.grant(&key, Level::Edit, Arc::new(|_| false));
        app.assistant.level = Some(Level::Edit);
        app.assistant.live = Some(Live {
            session: ai::Session::idle(ai::Harness::Codex),
            started: Started {
                harness: ai::Harness::Codex,
                program: None,
                model: String::new(),
                effort: String::new(),
                instructions: String::new(),
                level: Level::Edit,
                doc: None,
            },
            key: key.clone(),
            grants: Some(grants.clone()),
            replay: String::new(),
            context: None,
        });
        app.assistant_set_level(Level::Look);
        let live = app.assistant.live.as_ref().expect("the session is kept");
        assert_eq!(live.started.level, Level::Look, "the session's level");
        let (_, now) = grants.resolve(Some(&key), None).expect("a grant");
        assert_eq!(now, Some(Level::Look), "the host's grant");
        assert!(!allowed(Level::Look, "set"), "a write is refused at Look");
        assert_eq!(app.assistant.level_news, Some(Level::Look));
    }

    /// A live chat whose tab is no longer in front loses its grant on any view,
    /// the library included, where `assistant_pass` never runs; the same tab
    /// keeps it.
    /// flip: `assistant_guard` without its tab term → fails at "the session
    /// ended".
    #[test]
    fn a_chat_s_grant_ends_with_its_tab_on_any_view() {
        use crate::mcp::access::{Grants, Level};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.prefs.assistant.agent = ai::Harness::Codex.key().into();
        let grants = Grants::default();
        let key = client_key(9);
        grants.grant(&key, Level::Edit, Arc::new(|_| false));
        app.assistant.live = Some(Live {
            session: ai::Session::idle(ai::Harness::Codex),
            started: Started {
                harness: ai::Harness::Codex,
                program: None,
                model: String::new(),
                effort: String::new(),
                instructions: String::new(),
                level: Level::Edit,
                doc: None,
            },
            key: key.clone(),
            grants: Some(grants.clone()),
            replay: String::new(),
            context: None,
        });
        app.assistant_follow_document();
        app.assistant_guard();
        assert!(
            app.assistant.live.is_some(),
            "control: the same tab keeps it"
        );
        // The tab closed from the library: nothing in front.
        app.tabs.active = match app.tabs.active {
            Some(_) => None,
            None => Some(crate::tabs::TabId::default()),
        };
        app.assistant_guard();
        assert!(app.assistant.live.is_none(), "the session ended");
        let (_, now) = grants.resolve(Some(&key), None).expect("a key");
        assert_eq!(now, None, "revoked");
    }

    /// A chat's grant ends at once, on this frame, when the document in front
    /// changes, private mode starts or the assistant is turned off.
    /// flip: `assistant_follow_document` without its `end_session` → fails at
    /// "another document"; `assistant_pass`'s private arm without it → fails at
    /// "private mode".
    #[test]
    fn a_chat_s_grant_ends_with_its_document_private_mode_and_the_switch() {
        use crate::mcp::access::{Grants, Level};
        let ctx = crate::theme::test_context();
        type Door = (&'static str, fn(&mut MastikApp));
        let doors: [Door; 3] = [
            ("another document", |app| {
                app.assistant.doc = Some((
                    app.tabs.active,
                    Some("another".into()),
                    Some(PathBuf::from("another.mastik")),
                ));
            }),
            ("private mode", |app| app.prefs.private = true),
            ("turned off", |app| {
                app.prefs.assistant.agent = String::new()
            }),
        ];
        for (door, change) in doors {
            let mut app = MastikApp::headless(&ctx);
            app.prefs.assistant.agent = ai::Harness::Codex.key().into();
            let grants = Grants::default();
            let key = client_key(11);
            grants.grant(&key, Level::Edit, Arc::new(|_| false));
            app.assistant_follow_document();
            app.assistant.live = Some(Live {
                session: ai::Session::idle(ai::Harness::Codex),
                started: Started {
                    harness: ai::Harness::Codex,
                    program: None,
                    model: String::new(),
                    effort: String::new(),
                    instructions: String::new(),
                    level: Level::Edit,
                    doc: None,
                },
                key: key.clone(),
                grants: Some(grants.clone()),
                replay: String::new(),
                context: None,
            });
            change(&mut app);
            app.assistant_pass(&ctx);
            let (_, now) = grants.resolve(Some(&key), None).expect("a key");
            assert_eq!(now, None, "{door}");
        }
    }

    /// The proxy knows a chat's own key, and only that, as an assistant's.
    #[test]
    fn a_chat_s_key_reads_as_an_assistant_s() {
        assert!(is_client_key(&client_key(3)));
        assert!(!is_client_key("claude-code"));
        assert!(!is_client_key(""));
    }

    /// A tool's argument is the id, query or name it was given.
    #[test]
    fn a_tool_s_argument_is_what_it_was_given() {
        assert_eq!(arg_of(&json!({ "id": "4:31", "depth": 2 })), "4:31");
        assert_eq!(
            arg_of(&json!({ "ids": ["4:31", "4:32", "4:33"] })),
            "4:31 +2"
        );
        assert_eq!(arg_of(&json!({ "depth": 2 })), "");
    }

    /// A result reads as an image, its error's first line, or a line count.
    #[test]
    fn a_result_is_cut_short() {
        assert_eq!(result_of("", false, true), "image");
        assert_eq!(
            result_of("no layer 4:12\nmore", true, false),
            "no layer 4:12"
        );
        assert_eq!(result_of("a\nb\nc", false, false), "+3 lines");
    }

    /// A proposal's id is read from `propose_edit`'s answer.
    #[test]
    fn a_proposal_id_is_read_from_its_answer() {
        assert_eq!(proposal_in(r#"{"proposal": 7, "changes": []}"#), Some(7));
        assert_eq!(proposal_in("refused"), None);
    }

    /// An `/ai` reply that proposed edits is its proposals, a script beside
    /// them notwithstanding; one that only read gives its script and the
    /// sentence before the block; a plain answer gives its last sentence.
    ///
    /// flip: `bar_reply` checking for a script before proposals → fails at
    /// "proposals first".
    #[test]
    fn a_bar_reply_is_proposals_then_script_then_sentence() {
        let row = |name: &str, proposal: Option<u64>| {
            Part::Tool(ToolRow {
                id: name.into(),
                name: name.into(),
                arg: String::new(),
                state: ToolState::Done,
                result: String::new(),
                proposal,
            })
        };
        let script = "Turns blue fills green:\n\n```luau\nfor _, l in sel do\nend\n```";
        assert_eq!(
            bar_reply(&[row("propose_edit", Some(3)), Part::Text(script.into())]),
            BarReply::Proposals {
                ids: vec![3],
                said: Some("Turns blue fills green".into())
            },
            "proposals first"
        );
        assert_eq!(
            bar_reply(&[row("find_nodes", None), Part::Text(script.into())]),
            BarReply::Script {
                script: "for _, l in sel do\nend".into(),
                said: Some("Turns blue fills green".into())
            },
            "a read leaves the script the person's to run"
        );
        assert_eq!(
            bar_reply(&[Part::Text("No **blue** layers here.".into())]),
            BarReply::Said(Some("No blue layers here.".into()))
        );
    }

    /// A window with one rectangle, *Card*, selected.
    fn app_with_card(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let id = crate::palette::tests::add_rect(&mut app);
        app.session.selection.set_one(id);
        (app, id)
    }

    /// An attached layer longer than the ceiling is drawn scaled down to it.
    /// flip: `chip_renders` at a fixed 1× → fails at the width.
    #[test]
    fn a_long_chip_is_drawn_within_the_ceiling() {
        use mastik_core::{NodeKind, Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let s = &mut app.session;
        let (id, parent) = (s.ids.mint(), s.doc.first_page());
        assert!(s.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(20_000.0, 10.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        let chip = app.chip_of(id).unwrap();
        let [(_, png)] = &app.chip_renders(&[chip])[..] else {
            panic!("one render");
        };
        let w = image::load_from_memory(png).unwrap().width();
        assert!(w <= crate::mcp::PNG_CEILING as u32 && w > 4000, "{w}");
    }

    /// *Ask the assistant* attaches the selection once, opens the panel and
    /// closes its siblings; opening a sibling closes it again.
    /// flip: `ask_assistant` dropping its already-attached check → fails at the
    /// chip count.
    #[test]
    fn asking_attaches_the_selection_once_and_shares_the_place() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_card(&ctx);
        app.doc_now.asset_panel = Some(Default::default());
        app.ask_assistant();
        app.ask_assistant();
        assert_eq!(app.assistant.chips.len(), 1);
        assert_eq!(app.assistant.chips[0].id, id.to_wire());
        assert_eq!(app.assistant.chips[0].name, "Card");
        assert!(app.assistant.open && app.assistant.focus);
        assert!(
            app.doc_now.asset_panel.is_none(),
            "the assets panel shares its place"
        );
        assert!(app.selection_attached(), "the ask buttons are lit");
        app.toggle_assets();
        assert!(!app.assistant.open, "opening a sibling closes it");
    }

    /// Private mode closes the panel and refuses to open it.
    /// flip: `assistant_pass` leaving the panel open → fails at the first assert.
    #[test]
    fn private_mode_turns_the_assistant_off() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_card(&ctx);
        app.assistant.open = true;
        app.prefs.private = true;
        app.assistant_pass(&ctx);
        assert!(!app.assistant.open);
        app.toggle_assistant();
        assert!(!app.assistant.open, "refused in private mode");
        app.prefs.private = false;
        app.toggle_assistant();
        assert!(app.assistant.open, "the fixture can open it otherwise");
    }

    /// A document whose id is minted after the chat began keeps its thread; a
    /// different document loads its own.
    /// flip: `assistant_follow_document` without its `same` branch → fails at
    /// the kept thread.
    #[test]
    fn a_newly_minted_id_keeps_the_thread() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_card(&ctx);
        // Per run, so a run that panicked leaves nothing this one loads.
        let path = std::env::temp_dir().join(format!(
            "mastik-assistant-mint-{}-{:?}.mastik",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        app.session.path = Some(path.clone());
        app.assistant_pass(&ctx);
        assert!(app.assistant.msgs.is_empty(), "the fixture starts empty");
        app.assistant.msgs.push(Msg::Person {
            text: "q".into(),
            chips: Vec::new(),
            scope: None,
        });
        let mut meta = app.session.doc.meta().clone();
        meta.id = Some("minted-id-test".into());
        app.session.doc.set_meta(meta);
        app.assistant_pass(&ctx);
        assert_eq!(app.assistant.msgs.len(), 1, "the thread is kept");
        // Leave nothing behind in the machine folder.
        app.assistant.msgs.clear();
        app.assistant.save();
        app.session.path = Some(path.with_file_name("mastik-assistant-other.mastik"));
        app.session
            .doc
            .set_meta(mastik_core::DocumentMeta::default());
        app.assistant.msgs.push(Msg::Note(Note::Said("x".into())));
        app.assistant_pass(&ctx);
        assert!(
            app.assistant.msgs.is_empty(),
            "another document has its own"
        );
    }

    /// A chip whose layer was deleted reads as gone, and is not sent.
    #[test]
    fn a_deleted_layer_s_chip_is_gone() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_card(&ctx);
        app.ask_assistant();
        let chip = app.assistant.chips[0].clone();
        assert!(!app.chip_gone(&chip));
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::DeleteNode { id }
        ])));
        assert!(app.chip_gone(&chip));
    }

    /// With the assistant off, the composer says so and nothing is sent.
    /// flip: `assistant_blocked` answering `None` while off → fails at `Off`.
    #[test]
    fn off_blocks_the_composer_and_sends_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_card(&ctx);
        assert!(matches!(app.assistant_blocked(), Some(Why::Off)));
        app.assistant_send("Why does it wrap?".into(), Vec::new(), None);
        assert!(app.assistant.msgs.is_empty());
    }

    /// A program found and probed, `answered` or not.
    fn found(seal: ai::Seal, answered: bool) -> ai::Found {
        ai::Found {
            path: PathBuf::new(),
            seal,
            seal_sentence: String::new(),
            answered,
        }
    }

    /// A window whose assistant is Claude Code, found sealed, on a saved
    /// document, its thread a question and the answer being written.
    fn app_asking(ctx: &egui::Context) -> MastikApp {
        let (mut app, _) = app_with_card(ctx);
        app.prefs.assistant.agent = "claude".into();
        let h = app.prefs.assistant.harness().expect("an agent");
        app.session.path = Some(PathBuf::from("asking.mastik"));
        app.hold_lookup(h, Some(Ok(found(ai::Seal::Sealed, true))));
        app.assistant.msgs = vec![
            Msg::Person {
                text: "Why does it wrap?".into(),
                chips: Vec::new(),
                scope: None,
            },
            Msg::Agent {
                speaker: h.speaker().into(),
                harness: h.key().into(),
                parts: Vec::new(),
                stats: None,
            },
        ];
        app.assistant.running = Some(Running {
            msg: 1,
            question: 0,
            sent: 0.0,
            alive: false,
            harness: h,
            diagnostics: String::new(),
            stopping: false,
            look_before: None,
            told_level: None,
            scope_before: None,
        });
        app
    }

    /// A thread another harness wrote gets its note above the question, so the
    /// question and its answer stay the last two messages a send indexes.
    /// flip: push the note at the end → fails at the note's place.
    #[test]
    fn the_not_replayed_note_goes_above_the_question() {
        let ctx = crate::theme::test_context();
        let mut app = app_asking(&ctx);
        app.assistant.running = None;
        app.assistant.msgs.insert(
            0,
            Msg::Agent {
                speaker: "Codex".into(),
                harness: "codex".into(),
                parts: Vec::new(),
                stats: None,
            },
        );
        assert_eq!(app.assistant.replay_for("claude"), "");
        let n = app.assistant.msgs.len();
        assert_eq!(n, 4, "the note was added");
        assert!(matches!(&app.assistant.msgs[1], Msg::Note(Note::Said(s)) if s == WITHHELD));
        assert!(
            matches!(app.assistant.msgs[n - 2], Msg::Person { .. }),
            "the question's place"
        );
        assert!(matches!(app.assistant.msgs[n - 1], Msg::Agent { .. }));
        app.assistant.replay_for("claude");
        assert_eq!(app.assistant.msgs.len(), 4, "said once per thread");
    }

    /// A proposal made through `call` gets its card as a direct one does: the
    /// row names the tool `call` ran.
    /// flip: `assistant_event` reading a proposal only off a `propose_edit` row
    /// → fails at "the card".
    #[test]
    fn a_proposal_made_through_call_gets_its_card() {
        let ctx = crate::theme::test_context();
        let mut app = app_asking(&ctx);
        app.assistant_event(ai::Event::ToolCall {
            id: "t1".into(),
            name: "call".into(),
            input: json!({ "tool": "propose_edit", "args": { "title": "Tidy", "calls": [] } }),
        });
        app.assistant_event(ai::Event::ToolResult {
            id: "t1".into(),
            text: r#"{"proposal": 5, "changes": []}"#.into(),
            is_error: false,
            image: false,
        });
        let Some(Msg::Agent { parts, .. }) = app.assistant.msgs.get(1) else {
            panic!("the agent's message");
        };
        let proposal = parts.iter().find_map(|p| match p {
            Part::Tool(t) => Some(t.proposal),
            _ => None,
        });
        assert_eq!(proposal, Some(Some(5)), "the card");
    }

    /// A harness that exits signed out leaves a note saying how to sign in,
    /// and blocks nothing, so *Ask again* works once the person has.
    /// flip: `assistant_blocked` refusing after a signed-out note → fails at
    /// "the composer can send".
    #[test]
    fn a_signed_out_exit_says_how_and_blocks_nothing() {
        let ctx = crate::theme::test_context();
        let mut app = app_asking(&ctx);
        assert!(app.assistant_blocked().is_none(), "the fixture can send");
        app.assistant_event(ai::Event::Exited {
            code: Some(1),
            signed_out: true,
            diagnostics: "Not logged in".into(),
        });
        let Some(Msg::Note(Note::Failed { text, question, .. })) = app.assistant.msgs.last() else {
            panic!("no failure note: {:?}", app.assistant.msgs);
        };
        assert!(text.contains("Run claude once in a terminal"), "{text}");
        assert_eq!(*question, 0, "Ask again asks the question");
        assert!(app.assistant_blocked().is_none(), "the composer can send");
    }

    /// *Regenerate* while nothing can be sent keeps the turn it would drop.
    /// flip: `assistant_regenerate` not putting the turn back → fails at the
    /// message count.
    #[test]
    fn regenerating_while_blocked_keeps_the_turn() {
        let ctx = crate::theme::test_context();
        let mut app = app_asking(&ctx);
        app.assistant.running = None;
        if let Some(Msg::Agent { stats, .. }) = app.assistant.msgs.get_mut(1) {
            *stats = Some(Stats {
                seconds: 3.0,
                tokens: None,
                cached: None,
            });
        }
        app.prefs.assistant.agent.clear();
        assert!(matches!(app.assistant_blocked(), Some(Why::Off)));
        app.assistant_regenerate();
        assert_eq!(app.assistant.msgs.len(), 2, "{:?}", app.assistant.msgs);
        assert!(matches!(app.assistant.msgs[1], Msg::Agent { .. }));
    }

    /// A probe that did not finish blocks with *Look again*, not as a refusal,
    /// and is looked for again when the panel opens; a probe's answer is kept.
    /// flip: `open_assistant` keeping every lookup → fails at "opening looks
    /// again".
    #[test]
    fn an_unanswered_probe_is_looked_for_again() {
        let ctx = crate::theme::test_context();
        let mut app = app_asking(&ctx);
        app.assistant.running = None;
        let h = app.prefs.assistant.harness().unwrap();
        app.hold_lookup(h, Some(Ok(found(ai::Seal::Unknown, false))));
        let why = app.assistant_blocked();
        assert!(matches!(why, Some(Why::Unanswered(_))), "{why:?}");
        assert!(why.is_some_and(|w| w.looks_again()));
        app.open_assistant();
        assert!(app.assistant.lookup.is_none(), "opening looks again");
        app.hold_lookup(h, Some(Ok(found(ai::Seal::Unknown, true))));
        assert!(matches!(app.assistant_blocked(), Some(Why::Unsealed(_))));
        app.open_assistant();
        assert!(app.assistant.found().is_some(), "an answer is kept");
    }

    /// A turn refused before the harness read it leaves what the agent was
    /// shown as it was, so the next turn's changes and outline are not lost.
    /// flip: the `Refused` arm without putting `look_before` back → fails at
    /// the revision.
    #[test]
    fn a_refused_turn_keeps_what_the_agent_was_shown() {
        let ctx = crate::theme::test_context();
        let mut app = app_asking(&ctx);
        let look = |rev| prompt::Look {
            rev,
            ..Default::default()
        };
        app.assistant.look = Some(look(7));
        if let Some(r) = app.assistant.running.as_mut() {
            r.look_before = Some(look(3));
        }
        app.assistant_event(ai::Event::Refused(ai::Refusal::Busy));
        assert!(app.assistant.running.is_none());
        assert_eq!(app.assistant.look.map(|l| l.rev), Some(3));
    }

    /// The panel draws a thread holding every kind of message, and its marks.
    #[test]
    fn the_panel_draws_every_kind_of_message() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_card(&ctx);
        app.canvas_rect =
            egui::Rect::from_min_size(egui::pos2(46.0, 40.0), egui::vec2(1200.0, 800.0));
        app.assistant_button =
            egui::Rect::from_min_size(egui::pos2(8.0, 700.0), egui::vec2(30.0, 30.0));
        app.ask_assistant();
        // A scope, so the composer's pill and the question's scope line draw too.
        app.assistant.scope = app.assistant.chips.first().cloned();
        app.assistant.msgs = vec![
            Msg::Person {
                text: "Why does it wrap?".into(),
                chips: app.assistant.chips.clone(),
                scope: app.assistant.scope.clone(),
            },
            Msg::Agent {
                speaker: "Claude".into(),
                harness: "claude".into(),
                parts: (0..5)
                    .map(|i| {
                        Part::Tool(ToolRow {
                            id: format!("t{i}"),
                            name: "get_node".into(),
                            arg: id.to_wire(),
                            state: ToolState::Done,
                            result: "+24 lines".into(),
                            proposal: None,
                        })
                    })
                    .chain([Part::Text(format!(
                        "It is **Fixed**: set {} to Fill.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```options\n- Fill\n- Hug\n```",
                        id.to_wire()
                    ))])
                    .collect(),
                stats: Some(Stats {
                    seconds: 14.0,
                    tokens: Some(3100),
                    cached: Some(2852),
                }),
            },
            Msg::Note(Note::Failed {
                text: "Claude Code stopped before answering (exit code 1).".into(),
                question: 0,
                details: "boom".into(),
            }),
        ];
        let mut texts = Vec::new();
        for _ in 0..3 {
            let out = ctx.run_ui(egui::RawInput::default(), |ui| app.assistant_ui(ui.ctx()));
            texts = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>();
        }
        let all = texts.join("|");
        assert!(
            texts.iter().any(|t| t == "2 more calls"),
            "the fourth call on folds, its count said once: {all}"
        );
        assert!(all.contains("Ask again"), "{all}");
        assert!(
            all.contains("14 s · 3.1k tokens · 92% cached"),
            "the cache's share follows the count: {all}"
        );
        assert!(all.contains("Fill"), "the options draw as buttons: {all}");
        assert!(all.contains("The assistant is off"), "{all}");
    }

    /// Settings' Path text is probed only once it has stayed unchanged for the
    /// quiet time: each edit restarts the wait, and only a settled text starts
    /// a lookup.
    ///
    /// flip: `poll_lookup` without its `Typed` wait → fails at "a fresh edit
    /// waits".
    #[test]
    fn a_typed_path_is_probed_once_it_settles() {
        let ctx = crate::theme::test_context();
        let h = ai::Harness::ALL[0];
        let quiet = std::time::Duration::from_secs(60);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut slot = Some(Lookup::Pending(h, None, rx));
        let typed = |s: &str| Some(PathBuf::from(s));
        assert!(poll_lookup(&mut slot, &ctx, h, typed("no"), quiet).is_none());
        assert!(
            matches!(&slot, Some(Lookup::Typed(_, o, _)) if *o == typed("no")),
            "a fresh edit waits"
        );
        poll_lookup(&mut slot, &ctx, h, typed("notepad"), quiet);
        assert!(matches!(&slot, Some(Lookup::Typed(_, o, _)) if *o == typed("notepad")));
        let long_ago = std::time::Instant::now() - quiet * 2;
        slot = Some(Lookup::Typed(h, typed("missing-program"), long_ago));
        poll_lookup(&mut slot, &ctx, h, typed("missing-program"), quiet);
        assert!(
            matches!(&slot, Some(Lookup::Pending(..) | Lookup::Done(..))),
            "a settled text is looked up"
        );
    }

    /// When the composer grows (a chip attached, a line broken), the thread's
    /// last message and the composer's text land where they rest on that very
    /// frame, not one frame late, and the panel itself does not move.
    /// flip: `assistant_ui` without its `request_discard` → fails at "the
    /// composer"; without the thread's `vertical_scroll_offset` → fails at
    /// "the thread"; `ui::rail_popup` constrained to the window → fails at
    /// "the panel stays put".
    #[test]
    fn the_thread_and_composer_move_together_when_the_composer_grows() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _) = app_with_card(&ctx);
        app.canvas_rect =
            egui::Rect::from_min_size(egui::pos2(46.0, 40.0), egui::vec2(1200.0, 800.0));
        app.assistant_button =
            egui::Rect::from_min_size(egui::pos2(8.0, 700.0), egui::vec2(30.0, 30.0));
        let h = ai::Harness::ALL[0];
        app.prefs.assistant.agent = h.key().to_owned();
        app.session.path = Some(PathBuf::from("probe.mastik"));
        let (_tx, rx) = std::sync::mpsc::channel();
        app.assistant.lookup = Some(Lookup::Pending(h, None, rx));
        app.toggle_assistant();
        app.assistant.msgs = (0..12)
            .map(|i| Msg::Person {
                text: format!("Question {i}"),
                chips: Vec::new(),
                scope: None,
            })
            .collect();
        // The last question's top, the composer text's top and the head's top.
        let at = |out: &egui::FullOutput| {
            let y = |pick: &dyn Fn(&str) -> bool| {
                out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if pick(t.galley.text()) => Some(t.pos.y),
                    _ => None,
                })
            };
            (
                y(&|t| t == "Question 11"),
                y(&|t| t.starts_with("Ask a") || t.starts_with("abc")),
                y(&|t| t == h.label()),
            )
        };
        // The window ends just under the panel, as it does in the app: a pass
        // whose content overflowed would be pushed up by the window's edge.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 738.0));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            at(&ctx.run_ui(input, |ui| app.assistant_ui(ui.ctx())))
        };
        let settled = |app: &mut MastikApp| {
            let mut last = frame(app, vec![]);
            for _ in 0..3 {
                last = frame(app, vec![]);
            }
            last
        };
        type At = (Option<f32>, Option<f32>, Option<f32>);
        let check = |what: &str, before: At, first: At, rest: At| {
            assert_ne!(before, rest, "{what} moved the composer at all");
            assert!(first.2.is_some(), "{what}: the head is drawn");
            assert_eq!(first.2, before.2, "{what}: the panel stays put");
            assert_eq!(
                first.1, rest.1,
                "{what}: the composer lands on the first frame"
            );
            assert_eq!(
                first.0, rest.0,
                "{what}: the thread lands on the first frame"
            );
        };
        let before = settled(&mut app);
        app.ask_assistant();
        assert_eq!(app.assistant.chips.len(), 1, "a chip is attached");
        let first = frame(&mut app, vec![]);
        let rest = settled(&mut app);
        check("a chip", before, first, rest);

        app.assistant.focus = true;
        let shift_enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        // The composer shows two rows empty: the first break fills the second.
        frame(&mut app, vec![egui::Event::Text("abc".into())]);
        frame(&mut app, vec![shift_enter.clone()]);
        for n in 0..2 {
            frame(&mut app, vec![egui::Event::Text("abc".into())]);
            let before = settled(&mut app);
            let first = frame(&mut app, vec![shift_enter.clone()]);
            let rest = settled(&mut app);
            check(&format!("line {n}"), before, first, rest);
        }
    }
}
