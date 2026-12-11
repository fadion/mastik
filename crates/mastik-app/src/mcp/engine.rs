//! The engine's client bookkeeping: each connection's state, keyed clients,
//! the grants and agent log, and the calls waiting on a download or an export.

use super::revisions::Shown;
use super::{Answer, Documents, access, agent_log, assets, group, parse_json_text, propose};
use mastik_mcp::queue::{Call, Conn};
use mastik_mcp::wire::Output;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

/// One client's state: its current document and what it was last shown.
#[derive(Default)]
pub(super) struct Connection {
    pub(super) document: Option<PathBuf>,
    /// Newest last.
    pub(super) shown: VecDeque<Shown>,
    /// When it last called, in [`Engine::tick`]s: the least recent keyed client
    /// is forgotten first.
    used: u64,
    /// The `group_steps` group it has open, on its current document.
    pub(super) group: Option<group::Group>,
    /// Its exports packing on a worker, each answered to its call when done.
    pub(super) exports: Vec<Exporting>,
}

/// An export call's file packing on a worker ([`reads::export_work`]).
///
/// [`reads::export_work`]: super::reads::export_work
pub(super) struct Exporting {
    pub(super) call: Call,
    pub(super) done: std::sync::mpsc::Receiver<Result<Answer, String>>,
}

/// The tools whose file packs on a worker while the call waits.
pub(super) const EXPORTS: [&str; 2] = ["export_prototype", "export_flow_map"];

/// Whether `call` is one of [`EXPORTS`], named or through `call`.
pub(super) fn export_call(call: &Call) -> bool {
    let tool = match call.tool.as_str() {
        "call" => call.args.get("tool").and_then(Value::as_str),
        tool => Some(tool),
    };
    tool.is_some_and(|t| EXPORTS.contains(&t))
}

/// Whose state a call reads: a keyed client's, which outlives its connections,
/// or an unkeyed connection's, which ends with it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Who {
    Key(String),
    Conn(Conn),
}

/// Whose state `call` reads.
pub(super) fn who(call: &Call) -> Who {
    match &call.key {
        Some(key) => Who::Key(key.clone()),
        None => Who::Conn(call.conn),
    }
}

/// The asset tool `call` runs, named or through `call`.
fn assets_tool(call: &Call) -> Option<&'static str> {
    let (tool, args) = match call.tool.as_str() {
        "call" => (
            call.args.get("tool").and_then(Value::as_str)?,
            call.args.get("args").unwrap_or(&Value::Null),
        ),
        tool => (tool, &call.args),
    };
    // A proposal that places an asset waits on its download too.
    if tool == "propose_edit" && !placements(args).is_empty() {
        return Some("propose_edit");
    }
    assets::TOOLS.iter().copied().find(|t| *t == tool)
}

/// A `propose_edit`'s `place_asset` calls: each one's number in `calls`, from
/// 1, and its arguments.
pub(super) fn placements(args: &Value) -> Vec<(usize, Value)> {
    args.get("calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, c)| propose::call_name(c) == Some(propose::PLACE))
        .map(|(i, c)| (i + 1, c.get("args").cloned().unwrap_or_else(|| json!({}))))
        .collect()
}

/// The client `call` comes from as its steps record it
/// ([`mastik_core::StepNote::agent`]): its key, or its connection in this
/// process, so an unkeyed client's steps stop being its own when it reconnects,
/// as its revisions do.
pub(super) fn agent(call: &Call) -> String {
    match who(call) {
        Who::Key(key) => keyed_agent(&key),
        Who::Conn(conn) => format!("conn:{}:{conn}", std::process::id()),
    }
}

/// [`agent`] for the client that gave `key`.
pub(super) fn keyed_agent(key: &str) -> String {
    format!("key:{key}")
}

/// How many keyed clients a host remembers after their connections close. A
/// harness that starts a process per turn comes back on a new connection each
/// turn with the same key.
pub(super) const CLIENTS: usize = 32;

/// How many proposals a host keeps for the person to apply; the oldest goes
/// first.
pub(super) const PROPOSALS: usize = 64;

/// The tool handlers and every client's state.
#[derive(Default)]
pub(crate) struct Engine {
    pub(super) clients: HashMap<Who, Connection>,
    /// The connections open now, which `serve` waits on.
    live: std::collections::HashSet<Conn>,
    /// The key each open connection called with, so a keyed client's open
    /// group closes when its last connection does.
    keys: HashMap<Conn, String>,
    tick: u64,
    /// The levels the window granted its chats.
    pub(super) grants: access::Grants,
    /// What the chats proposed, newest last.
    pub(super) proposals: VecDeque<propose::Proposal>,
    /// The last proposal's id.
    pub(super) proposed: u64,
    /// Where a granted chat's calls are written.
    pub(super) log: agent_log::Log,
    /// Asset calls waiting on a download, run again as downloads land.
    pub(super) later: Vec<Later>,
    /// Set while a call is answered, when it must wait for a download.
    pub(super) waiting: bool,
    /// What a placement answered with a pending id finally answered, by that
    /// id, newest last.
    finished: VecDeque<(String, Output)>,
    /// The last pending id handed out.
    pending: u64,
}

/// An asset call waiting on the network.
pub(super) struct Later {
    call: Call,
    /// When it was first taken.
    pub(super) since: std::time::Instant,
    /// The id it was answered with once it waited past [`assets::WAIT`]; it
    /// keeps running, and its answer is kept under the id.
    pending: Option<String>,
}

/// How many finished placements are kept for `place_asset`'s `pending`.
const FINISHED: usize = 16;

impl Engine {
    /// Forget a connection that closed, and its state unless a key holds it.
    /// A group the client left open closes: an unkeyed client's with its
    /// connection, a keyed one's with the last connection it called on.
    /// Answers whether it had called: a connection that only looked whether the
    /// endpoint answers, as `endpoint::hosts` does, is no client leaving.
    pub(crate) fn closed(&mut self, docs: &mut impl Documents, conn: Conn) -> bool {
        let mut open = self
            .clients
            .remove(&Who::Conn(conn))
            .and_then(|mut c| c.group.take());
        if let Some(key) = self.keys.remove(&conn)
            && !self.keys.values().any(|k| *k == key)
        {
            open = open.or_else(|| {
                self.clients
                    .get_mut(&Who::Key(key))
                    .and_then(|c| c.group.take())
            });
        }
        if let Some(g) = open {
            group::close(docs, g);
        }
        self.live.remove(&conn)
    }

    /// The assistant's turn for the chat keyed `key` has ended: a group it left
    /// open closes, as one a disconnecting client leaves.
    pub(crate) fn turn_ended(&mut self, docs: &mut impl Documents, key: &str) {
        let open = self
            .clients
            .get_mut(&Who::Key(key.to_owned()))
            .and_then(|c| c.group.take());
        if let Some(g) = open {
            group::close(docs, g);
        }
    }

    /// The documents some client is using, for a host deciding what it may close.
    pub(crate) fn in_use(&self) -> impl Iterator<Item = &Path> {
        self.clients.values().filter_map(|c| c.document.as_deref())
    }

    /// Whether a keyed client's state is held, which a host keeps for its next
    /// connection.
    pub(crate) fn remembers_clients(&self) -> bool {
        self.clients.keys().any(|w| matches!(w, Who::Key(_)))
    }

    /// The state `call` reads and writes, made when new; the least recently
    /// used keyed client is forgotten past [`CLIENTS`].
    pub(super) fn client(&mut self, call: &Call) -> &mut Connection {
        self.live.insert(call.conn);
        if let Some(key) = &call.key {
            self.keys.insert(call.conn, key.clone());
        }
        self.tick += 1;
        let who = who(call);
        if !self.clients.contains_key(&who) && matches!(who, Who::Key(_)) {
            let keyed = self
                .clients
                .iter()
                .filter(|(w, _)| matches!(w, Who::Key(_)));
            if keyed.clone().count() >= CLIENTS
                && let Some(oldest) = keyed.min_by_key(|(_, c)| c.used).map(|(w, _)| w.clone())
            {
                self.clients.remove(&oldest);
            }
        }
        let tick = self.tick;
        let client = self.clients.entry(who).or_default();
        client.used = tick;
        client
    }

    /// The levels granted to the window's chats, shared with its endpoint.
    pub(crate) fn grants(&self) -> access::Grants {
        self.grants.clone()
    }

    /// The proposal called `id`, while it is among the last [`PROPOSALS`].
    pub(crate) fn proposal(&self, id: u64) -> Option<&propose::Proposal> {
        self.proposals.iter().find(|p| p.id == id)
    }

    /// A document renamed or saved elsewhere: every client using it at `was`
    /// goes on using it at `now`, its open group too, rather than being told
    /// it is no longer open.
    pub(crate) fn document_moved(&mut self, was: &std::path::Path, now: &std::path::Path) {
        for c in self.clients.values_mut() {
            if c.document.as_deref() == Some(was) {
                c.document = Some(now.to_path_buf());
            }
            if let Some(g) = &mut c.group {
                g.moved(was, now);
            }
        }
    }

    /// [`Self::handle_or_wait`] for a test that wants an answer now: a call that
    /// would wait on a download is refused.
    #[cfg(test)]
    pub(crate) fn handle(&mut self, docs: &mut impl Documents, call: Call) -> Output {
        self.handle_or_wait(docs, call).unwrap_or_else(|| {
            // The one `handle_or_wait` just kept.
            self.later.pop();
            Output::error("It is still downloading; call again shortly.")
        })
    }

    /// Answer one call, or `None` when it waits on a download: it is kept, and
    /// [`Self::run_later`] answers it on its own reply. A chat granted a level,
    /// by its key or by the process calling, acts under the chat's key, is
    /// refused a tool above its level, and has the call written to the agent
    /// log. A chat's key this window holds no grant for (a chat of an earlier
    /// run, or one ended long ago) is refused rather than answered as an
    /// ungranted client's.
    pub(crate) fn handle_or_wait(
        &mut self,
        docs: &mut impl Documents,
        call: Call,
    ) -> Option<Output> {
        // Only an asset call or an export waits, and the rest can carry megabytes
        // of arguments.
        let again = (assets_tool(&call).is_some() || export_call(&call)).then(|| call.again());
        self.waiting = false;
        let out = self.handle_now(docs, call);
        let (true, Some(again)) = (std::mem::take(&mut self.waiting), again) else {
            return Some(out);
        };
        self.later.push(Later {
            call: again,
            since: std::time::Instant::now(),
            pending: None,
        });
        None
    }

    /// Whether some call waits on a download.
    pub(crate) fn has_later(&self) -> bool {
        !self.later.is_empty()
    }

    /// Run again each call waiting on a download, answering those that no longer
    /// wait. A placement still waiting past [`assets::WAIT`] is answered with a
    /// pending id and keeps running; a search is answered as not done.
    pub(crate) fn run_later(&mut self, docs: &mut impl Documents) {
        for mut l in std::mem::take(&mut self.later) {
            let again = l.call.again();
            self.waiting = false;
            let out = self.handle_now(docs, l.call);
            let waits = std::mem::take(&mut self.waiting);
            if !waits {
                match l.pending {
                    None => {
                        let _ = again.reply.send(out);
                    }
                    Some(id) => {
                        self.finished.push_back((id, out));
                        if self.finished.len() > FINISHED {
                            self.finished.pop_front();
                        }
                    }
                }
                continue;
            }
            // An export waits for its worker, however long the packing takes.
            if l.pending.is_none()
                && assets_tool(&again).is_some()
                && l.since.elapsed() >= assets::WAIT
            {
                // The download goes on; a proposal asked again finds it.
                if assets_tool(&again) == Some("propose_edit") {
                    let _ = again.reply.send(Output::error(format!(
                        "The photo did not download within {} s, so nothing was proposed. It goes on downloading: propose again shortly.",
                        assets::WAIT.as_secs()
                    )));
                    continue;
                }
                if assets_tool(&again) == Some("search_assets") {
                    let _ = again.reply.send(Output::error(format!(
                        "The search did not answer within {} s: the service is slow or out of reach. Call again shortly.",
                        assets::WAIT.as_secs()
                    )));
                    continue;
                }
                self.pending += 1;
                let id = format!("p{}", self.pending);
                let _ = again.reply.send(Output::json(json!({
                    "pending": id,
                    "said": "The photo is still downloading and lands when it arrives; call `place_asset` with `pending` for what it made.",
                })));
                l.pending = Some(id);
            }
            l.call = again;
            self.later.push(l);
        }
    }

    /// [`Self::handle_or_wait`] with nothing kept: `self.waiting` says whether
    /// it waits.
    fn handle_now(&mut self, docs: &mut impl Documents, mut call: Call) -> Output {
        parse_json_text(&mut call);
        let Some((key, level)) = self.grants.resolve(call.key.as_deref(), call.pid) else {
            if call
                .key
                .as_deref()
                .is_some_and(crate::assistant::is_client_key)
            {
                return Output::error(access::CHAT_ENDED);
            }
            return self.answer(docs, call);
        };
        call.key = Some(key.clone());
        let tool = match call.tool.as_str() {
            "call" => call.args.get("tool").and_then(Value::as_str),
            tool => Some(tool),
        }
        .unwrap_or("call")
        .to_owned();
        let out = match level.map(|level| access::refused(level, &call)) {
            None => Output::error(access::CHAT_ENDED),
            Some(Some(why)) => Output::error(why),
            Some(None) => self.answer(docs, call),
        };
        let document = self
            .clients
            .get(&Who::Key(key.clone()))
            .and_then(|c| c.document.clone());
        self.log
            .write(&tool, document.as_deref(), &key, !out.is_error);
        out
    }

    /// `place_asset` with `pending`: what the placement made once it landed,
    /// answered once, or that it still downloads.
    pub(super) fn pending_answer(&mut self, id: &str) -> Output {
        if let Some(i) = self.finished.iter().position(|(p, _)| p == id)
            && let Some((_, out)) = self.finished.remove(i)
        {
            return out;
        }
        if self.later.iter().any(|l| l.pending.as_deref() == Some(id)) {
            return Output::json(json!({ "pending": id, "said": "Still downloading." }));
        }
        Output::error(format!(
            "No placement is pending as `{id}`: its answer was read already, or it never was"
        ))
    }
}
