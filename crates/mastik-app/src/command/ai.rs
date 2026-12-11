//! The command bar's `/ai` line: the request sent to the assistant, where it
//! stands in the footer, and its reply's script run as one undo step.

use super::*;

/// The command bar's `/ai` request, from sending to what its reply came to.
#[derive(Clone, Debug)]
pub(super) enum Ai {
    /// Waiting for the assistant's program to be found, then sent with the
    /// labels it names.
    Waiting {
        request: String,
        named: Vec<(String, NodeId)>,
    },
    /// Sent; its reply is the assistant thread's message at `msg`.
    Asking { request: String, msg: usize },
    /// The reply ended: a script `Enter` runs, proposals it applies, or a
    /// sentence it closes.
    Replied { request: String, reply: BarReply },
}

impl Ai {
    pub(super) fn request(&self) -> &str {
        match self {
            Ai::Waiting { request, .. }
            | Ai::Asking { request, .. }
            | Ai::Replied { request, .. } => request,
        }
    }
}

/// The request of a line reading `/ai` and a request, `None` for any other
/// line. A bare `/ai` is one with an empty request.
pub(super) fn ai_request(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("/ai")?;
    match rest.chars().next() {
        None => Some(""),
        Some(c) if c.is_whitespace() => Some(rest.trim()),
        Some(_) => None,
    }
}

/// An error the bar shows that no run raised: a refusal in words.
fn said(message: String) -> mastik_vm::VmError {
    mastik_vm::VmError {
        kind: mastik_vm::ErrorKind::Error,
        message,
        line: None,
        span: None,
        fix: None,
    }
}

/// How long an `/ai` step's name runs before it is cut.
const AI_LABEL_CHARS: usize = 40;

impl MastikApp {
    /// An `/ai` line's footer: where its request stands, what the keys do with
    /// its reply, the right edge's words and the mark that leads it.
    pub(super) fn bar_ai_footer(&self, bar: &Bar) -> (String, String, Mark) {
        let who = self
            .prefs
            .assistant
            .harness()
            .map_or_else(|| "the assistant".to_owned(), |h| h.speaker().to_owned());
        match &bar.ai {
            Some(Ai::Waiting { .. }) => (
                self.prefs.assistant.harness().map_or_else(
                    || "Looking for the assistant…".to_owned(),
                    |h| format!("Looking for {}…", h.label()),
                ),
                "Esc clears".to_owned(),
                Mark::Working,
            ),
            Some(Ai::Asking { .. }) => (
                format!("Asking {who} · the reply shows in the assistant panel"),
                "Esc clears".to_owned(),
                Mark::Working,
            ),
            Some(Ai::Replied { reply, .. }) => match reply {
                BarReply::Script { script, .. } => {
                    let n = script.lines().count();
                    (
                        match self.assistant_level() {
                            Level::Look => "Enter opens it in the editor · the chat can only look",
                            _ => "Enter runs it as one step · Tab opens it in the editor",
                        }
                        .to_owned(),
                        format!("{n} {}", if n == 1 { "line" } else { "lines" }),
                        Mark::None,
                    )
                }
                BarReply::Proposals { ids, .. } => (
                    match ids.len() {
                        1 => "Enter applies it · Tab opens the assistant panel".to_owned(),
                        _ => "Enter applies them · Tab opens the assistant panel".to_owned(),
                    },
                    "Esc clears".to_owned(),
                    Mark::Waiting,
                ),
                BarReply::Said(_) => (
                    "Tab opens the assistant panel".to_owned(),
                    "Enter clears".to_owned(),
                    Mark::None,
                ),
            },
            None => (
                format!("Enter asks {who}"),
                "` picks".to_owned(),
                Mark::None,
            ),
        }
    }

    /// An `/ai` request on its way: sent once the program is found, and once
    /// its turn ends, what the reply came to, or why it is gone on the error
    /// line.
    pub(super) fn bar_ai_poll(&mut self, ctx: &egui::Context, bar: &mut Bar) {
        match bar.ai.clone() {
            Some(Ai::Waiting { request, named }) => self.bar_ai_send(bar, request, &named),
            Some(Ai::Asking { request, msg }) => match self.assistant_bar_reply(msg, &request) {
                None => ctx.request_repaint_after(std::time::Duration::from_millis(250)),
                Some(Ok(reply)) => {
                    let result = match &reply {
                        BarReply::Script { .. } => "Script proposed",
                        BarReply::Proposals { ids, .. } if ids.len() == 1 => "Edit proposed",
                        BarReply::Proposals { .. } => "Edits proposed",
                        BarReply::Said(_) => "Answered",
                    };
                    self.session.command_log.ai_replied(result);
                    bar.ai = Some(Ai::Replied { request, reply });
                }
                Some(Err(why)) => {
                    bar.error = Some((bar.text.clone(), said(why)));
                    bar.ai = None;
                }
            },
            _ => {}
        }
    }

    /// Send `request` to the assistant, or wait while its program is looked
    /// for: the lookup starts on the first ask, so a refusal here would leave
    /// the bar stuck on *Looking for…* though the program is about to be found.
    fn bar_ai_send(&mut self, bar: &mut Bar, request: String, named: &[(String, NodeId)]) {
        match self.assistant_ask_bar(&request, named) {
            Asked::Sent(msg) => {
                self.session.command_log.asked(&request);
                bar.ai = Some(Ai::Asking { request, msg });
            }
            Asked::Looking => {
                bar.ai = Some(Ai::Waiting {
                    request,
                    named: named.to_vec(),
                })
            }
            Asked::Refused(why) => {
                bar.error = Some((bar.text.clone(), said(why)));
                bar.ai = None;
            }
        }
    }

    /// `Enter` on an `/ai` line: act on what its reply came to (run the script,
    /// apply the proposals, or close on its sentence), else send the request
    /// with the layers its labels name; nothing while it is on its way.
    pub(super) fn bar_ai_enter(&mut self, bar: &mut Bar, named: &[(String, NodeId)]) {
        let Some(request) = ai_request(&bar.text).map(str::to_owned) else {
            return;
        };
        // The script runs with the bar back in its place, where its landing
        // reports: it stays proposed until the run lands.
        if let Some(Ai::Replied {
            request,
            reply: BarReply::Script { script, .. },
        }) = &bar.ai
        {
            let (request, script) = (request.clone(), script.clone());
            self.command_bar = Some(std::mem::take(bar));
            self.run_ai_script(&request, &script);
            *bar = self.command_bar.take().unwrap_or_default();
            return;
        }
        match bar.ai.take() {
            Some(Ai::Replied {
                reply: BarReply::Proposals { ids, .. },
                ..
            }) => {
                // Each applies as its own step, as from its card; one a later
                // edit made stale says so on the status line.
                for id in ids {
                    self.assistant_apply(id);
                }
                *bar = Bar::default();
            }
            Some(Ai::Replied {
                reply: BarReply::Said(_),
                ..
            }) => *bar = Bar::default(),
            Some(on_its_way) => bar.ai = Some(on_its_way),
            None if request.is_empty() => {
                bar.error = Some((bar.text.clone(), said("Type a request after /ai".into())));
            }
            None => self.bar_ai_send(bar, request, named),
        }
    }

    /// Run an `/ai` reply's script on the selection as one undo step named by
    /// the request, marked as the assistant's: the person runs it, the agent
    /// wrote it. The bar's labels read in it as in a line.
    fn run_ai_script(&mut self, request: &str, script: &str) {
        let selection = self.session.selection.ids().to_vec();
        let labels = self.bar_labels();
        let label: String = match request.chars().count() > AI_LABEL_CHARS {
            true => format!(
                "{}…",
                request.chars().take(AI_LABEL_CHARS - 1).collect::<String>()
            ),
            false => request.to_owned(),
        };
        let speaker = self
            .prefs
            .assistant
            .harness()
            .map_or_else(|| "the assistant".to_owned(), |h| h.speaker().to_owned());
        self.begin_run(
            format!("{speaker}'s script"),
            running::Code::Script(script.to_owned()),
            false,
            selection,
            labels,
            Default::default(),
            &label,
            icon::SPARKLE,
            running::After::Ai {
                request: request.to_owned(),
                script: script.to_owned(),
                speaker,
            },
        );
    }

    /// An `/ai` script's run landed, its step already marked as the agent's
    /// (`running`): logged on the request's entry, what it made selected, and
    /// the bar cleared if it still shows the reply.
    pub(crate) fn ai_script_landed(
        &mut self,
        request: &str,
        script: String,
        outcome: mastik_vm::Outcome,
        counts: host::Counts,
        serial: Option<u64>,
    ) {
        if let Some(ids) = outcome.selection {
            self.session.selection.set(ids);
        }
        let result = outcome
            .printed
            .last()
            .cloned()
            .or_else(|| counts.said())
            .unwrap_or_else(|| "Nothing changed".into());
        self.session
            .command_log
            .ai_ran(request, script, result, serial);
        if let Some(bar) = self.command_bar.as_mut()
            && matches!(&bar.ai, Some(Ai::Replied { request: r, .. }) if r == request)
        {
            *bar = Bar::default();
        }
    }

    /// An `/ai` script's run of `request` changed nothing: the error under the
    /// bar's field while the bar still holds that reply, the script still
    /// proposed, else on the status line, as the landing checks the request too.
    pub(crate) fn ai_script_failed(&mut self, request: &str, mut e: mastik_vm::VmError) {
        // The script's place is not the field's: its span would squiggle the
        // request.
        e.span = None;
        e.fix = None;
        if e.kind == mastik_vm::ErrorKind::Stopped {
            e.message = "Stopped — nothing changed".into();
        }
        match self.command_bar.as_mut() {
            Some(bar) if matches!(&bar.ai, Some(Ai::Replied { request: r, .. }) if r == request) => {
                bar.error = Some((bar.text.clone(), e))
            }
            _ => self.session.fail(e.message),
        }
    }
}
