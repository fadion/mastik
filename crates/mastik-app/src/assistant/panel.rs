//! The assistant's panel: a `ui::rail_popup` at the rail's foot, as tall as the
//! room above its button less [`TOP_AIR`], with a drag edge on its right. Head, thread,
//! composer. Drawn into a list of acts that run once the drawing is done.

use super::markdown::{self, Act as MdAct};
use super::thread::{Chip, Msg, Note, Part, ToolRow, ToolState};
use super::{Level, MAX_W, MIN_W, TOOLS_SHOWN, Why, ai};
use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use crate::ui;

/// The gap between messages in the thread.
const MSG_GAP: f32 = 14.0;
/// A tool row's height.
const TOOL_H: f32 = 22.0;
/// The head's height: its dropdown's.
const HEAD_H: f32 = ui::CONTROL_H;
/// The least the panel shrinks to: the head, a line of thread and the composer.
const FLOOR_H: f32 = 2.0 * ui::RAIL_POPUP_PAD + HEAD_H + 10.0 + 40.0 + 10.0 + 96.0;
/// A question's bubble at most this share of the thread's width.
const BUBBLE_SHARE: f32 = 0.82;
/// The send button.
const SEND_W: f32 = 26.0;
/// Clear air between the panel's top and the canvas's: room to see what is
/// being asked about.
const TOP_AIR: f32 = 50.0;
/// Above an empty thread's empty state: its rail siblings' air.
const EMPTY_AIR: f32 = ui::EMPTY_AIR;
/// The width of a proposal's *Apply* and, once applied, *Undo* in its place:
/// one width, so the button keeps its size as its word changes.
const PROPOSAL_ACT_W: f32 = 72.0;
/// Why *Ask again* is dimmed: a reply is still being written.
const WAIT_FOR_REPLY: &str = "Wait for the reply to finish";

/// What the panel asked for this frame.
enum Act {
    Send(String, Vec<Chip>),
    /// An option of the last reply, sent as the next question.
    Choose(String),
    Stop,
    NewChat,
    Level(Level),
    Select(String),
    Hover(String),
    RemoveChip(usize),
    RemoveScope,
    AskAgain(usize),
    Regenerate,
    /// Find the program again: *Look again*.
    LookAgain,
    OpenSettings,
    Close,
    Width(f32),
    WidthDone,
    Apply(u64),
    Undo(u64),
    Retry(u64, String),
    OpenScript(String),
}

impl MastikApp {
    /// The rail button's tooltip: what the marks on it mean.
    pub(crate) fn assistant_tip(&self) -> String {
        if self.prefs.private {
            return crate::private::DECLINE_ASK.into();
        }
        let base = "Assistant (Ctrl+Shift+A)";
        if self.assistant.running() && !self.assistant.open {
            return format!("{base} · working");
        }
        if self.assistant.unseen {
            return "Assistant · reply waiting".into();
        }
        base.into()
    }

    /// The rail button's marks: a ring while a turn runs out of sight, a dot
    /// while a reply waits unseen.
    pub(crate) fn paint_assistant_marks(&self, ui: &egui::Ui, button: egui::Rect) {
        let at = egui::pos2(button.right() - 6.5, button.top() + 6.5);
        let p = ui.painter();
        if self.assistant.running() && !self.assistant.open {
            p.circle_filled(at, 4.5, color::card());
            p.circle_stroke(at, 2.75, egui::Stroke::new(1.5, color::accent_300()));
        } else if self.assistant.unseen {
            p.circle_filled(at, 5.5, color::card());
            p.circle_filled(at, 3.5, color::accent_300());
        }
    }

    /// Draw the panel when it is open, and do what it asked.
    pub(crate) fn assistant_ui(&mut self, ctx: &egui::Context) {
        if !self.assistant.open {
            self.assistant.hovered = None;
            return;
        }
        let anchor = self.rail_popup_anchor(self.assistant_button);
        // Before the first frame has laid the canvas out.
        if !anchor.is_finite() {
            return;
        }
        let height = (anchor.y - self.canvas_rect.top() - TOP_AIR).max(FLOOR_H);
        let width = self.prefs.assistant.width.clamp(MIN_W, MAX_W);
        let blocked = self.assistant_blocked();
        let level = self.assistant_level();
        let harness = self.prefs.assistant.harness();
        let seal = self
            .assistant
            .found()
            .map(|f| (f.seal, f.seal_sentence.clone()));
        let now = ctx.input(|i| i.time);
        let mut acts: Vec<Act> = Vec::new();

        let resp = ui::rail_popup(ctx, "assistant-panel", anchor, height, |ui| {
            let inner = width - 2.0 * ui::RAIL_POPUP_PAD;
            ui.set_width(inner);
            ui.set_height(height - 2.0 * ui::RAIL_POPUP_PAD - 2.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            self.assistant_head(ui, harness, seal.as_ref(), level, &mut acts);
            ui::card_rule(ui);
            // Last frame's composer with the gap above it, so the thread leaves
            // it exactly its room and the card's foot keeps the card's inset.
            let composer_id = ui.scope_id().with("composer-h");
            let composer_h: f32 = ui.data(|d| d.get_temp(composer_id)).unwrap_or(106.0);
            let thread_h = (ui.available_height() - composer_h).max(40.0);
            // The thread's last room, content height and whether it was held
            // at its end. egui keeps a scroll at its end only after painting,
            // so when the room changes under a thread held there, its offset
            // is set here or the messages lag the composer by a frame.
            let fit_id = ui.scope_id().with("thread-fit");
            let fit: Option<(f32, f32, bool)> = ui.data(|d| d.get_temp(fit_id));
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("assistant-thread")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            if let Some((room, content, true)) = fit
                && (room - thread_h).abs() > 0.5
            {
                scroll = scroll.vertical_scroll_offset((content - thread_h).max(0.0));
            }
            let out = ui
                .allocate_ui(egui::vec2(inner, thread_h), |ui| {
                    ui.set_min_height(thread_h);
                    scroll.show(ui, |ui| {
                        ui.set_width(inner);
                        self.assistant_thread(ui, now, blocked.as_ref(), &mut acts);
                    })
                })
                .inner;
            let room = out.inner_rect.height();
            let at_end = out.state.clamped_offset().y >= out.content_size.y - room - 0.5;
            ui.data_mut(|d| d.insert_temp(fit_id, (room, out.content_size.y, at_end)));
            let top = ui.cursor().top();
            self.assistant_composer(ui, blocked.as_ref(), &mut acts);
            let used = ui.cursor().top() - top;
            // A composer that changed height (a chip, a line) left the thread
            // the wrong room: lay the pass out again before it is shown, or the
            // thread and the composer's foot jump for a frame.
            if (used - composer_h).abs() > 0.5 {
                ui.ctx().request_discard("assistant composer height");
            }
            ui.data_mut(|d| d.insert_temp(composer_id, used));
        });

        // The drag edge on the panel's right.
        let rect = resp.rect;
        // Centred half a point in, on the card's own border, which is inside its rect.
        let edge = egui::Rect::from_min_max(
            egui::pos2(
                rect.right() - 0.5 - ui::DRAG_EDGE_GRAB / 2.0,
                rect.top() + 12.0,
            ),
            egui::pos2(
                rect.right() - 0.5 + ui::DRAG_EDGE_GRAB / 2.0,
                rect.bottom() - 12.0,
            ),
        );
        let edge_resp = egui::Area::new(egui::Id::unique("assistant-edge"))
            .order(egui::Order::Foreground)
            .fixed_pos(edge.min)
            .show(ctx, |ui| {
                ui::drag_edge(
                    ui,
                    egui::Id::unique("assistant-edge-band"),
                    edge,
                    true,
                    &mut self.assistant.edge,
                )
            })
            .inner;
        if edge_resp.dragged() {
            acts.push(Act::Width(
                (width + edge_resp.drag_delta().x).clamp(MIN_W, MAX_W),
            ));
        }
        if edge_resp.drag_stopped() {
            acts.push(Act::WidthDone);
        }
        if self.assistant.running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.assistant.hovered = None;
        for act in acts {
            self.assistant_act(act);
        }
    }

    /// Run one of the panel's acts.
    fn assistant_act(&mut self, act: Act) {
        match act {
            Act::Send(text, chips) => {
                // The scope stays for the next question; the chips go.
                let scope = self.scope_now();
                if self.assistant_send(text, chips, scope) {
                    self.assistant.draft.clear();
                    self.assistant.chips.clear();
                }
            }
            Act::Choose(text) => {
                // An option answers with the chips and scope its question carried.
                let (chips, scope) = self
                    .assistant
                    .msgs
                    .iter()
                    .rev()
                    .find_map(|m| match m {
                        Msg::Person { chips, scope, .. } => Some((chips.clone(), scope.clone())),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.assistant_send(text, chips, scope);
            }
            Act::Stop => self.assistant_stop(),
            Act::NewChat => self.assistant_new_chat(),
            Act::Level(l) => self.assistant_set_level(l),
            Act::Select(id) => self.assistant_select(&id),
            Act::Hover(id) => self.assistant.hovered = Some(id),
            Act::RemoveChip(i) => {
                if i < self.assistant.chips.len() {
                    self.assistant.chips.remove(i);
                }
            }
            Act::RemoveScope => self.assistant.scope = None,
            Act::AskAgain(q) => self.assistant_ask_again(q),
            Act::Regenerate => self.assistant_regenerate(),
            Act::LookAgain => self.assistant_look_again(),
            Act::OpenSettings => {
                self.assistant.open = false;
                let ctx = self.egui_ctx.clone();
                self.toggle_settings(&ctx, Some(crate::settings::SettingsTab::Assistant));
            }
            Act::Close => self.assistant.open = false,
            Act::Width(w) => self.prefs.assistant.width = w,
            Act::WidthDone => self.prefs.save(),
            Act::Apply(id) => self.assistant_apply(id),
            Act::Undo(id) => self.assistant_undo(id),
            Act::OpenScript(source) => self.open_script_editor_with(source),
            Act::Retry(id, name) => {
                // The layers it writes that are still there go with the question.
                let writes: Vec<String> = self
                    .held_proposal(id)
                    .map(|p| p.writes.iter().map(|w| w.to_wire()).collect())
                    .unwrap_or_default();
                let chips = self.selection_chips_of(&writes);
                let scope = self.scope_now();
                self.assistant_send(format!("{name} changed. Propose again."), chips, scope);
            }
        }
    }

    /// The head: the harness and its seal, then Access and *New chat*.
    fn assistant_head(
        &self,
        ui: &mut egui::Ui,
        harness: Option<ai::Harness>,
        seal: Option<&(ai::Seal, String)>,
        level: Level,
        acts: &mut Vec<Act>,
    ) {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), HEAD_H),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let name = harness.map_or("Assistant", |h| h.label());
                ui.label(
                    egui::RichText::new(name)
                        .size(ui::CONTROL_PT)
                        .color(color::text()),
                );
                if let Some((grade, sentence)) = seal {
                    let word = match grade {
                        ai::Seal::Sealed => "Sealed",
                        ai::Seal::Restricted => "Restricted",
                        ai::Seal::Unknown => "Not sealed",
                    };
                    ui.label(ui::glyph_and_text_tinted(
                        icon::LOCK_SIMPLE,
                        word,
                        theme::text::faint(),
                    ))
                    .on_hover_text(sentence.as_str());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui::icon_button(ui, icon::PLUS, 24.0, 15.0, false, true)
                        .on_hover_text("New chat")
                        .clicked()
                    {
                        acts.push(Act::NewChat);
                    }
                    ui.spacing_mut().interact_size.y = ui::CONTROL_H;
                    ui.spacing_mut().button_padding.y = 0.0;
                    let mut picked = level;
                    egui::ComboBox::from_id_salt("assistant-access")
                        .icon(ui::combo_chevron)
                        .selected_text(ui::combo_text(level.label()))
                        .show_ui(ui, |ui| {
                            ui::menu_rows(ui);
                            for l in Level::ALL {
                                ui.selectable_value(&mut picked, l, l.label())
                                    .on_hover_text(level_tip(l));
                            }
                        })
                        .response
                        .on_hover_text("What the agent may do in this chat");
                    if picked != level {
                        acts.push(Act::Level(picked));
                    }
                });
            },
        );
    }

    /// Every message, the live turn's stage under its parts; `blocked` is why
    /// nothing can be sent now, which disables *Regenerate*.
    fn assistant_thread(
        &self,
        ui: &mut egui::Ui,
        now: f64,
        blocked: Option<&Why>,
        acts: &mut Vec<Act>,
    ) {
        ui.spacing_mut().item_spacing.y = MSG_GAP;
        let msgs = &self.assistant.msgs;
        if msgs.is_empty() {
            ui.add_space(EMPTY_AIR);
            ui::empty_state(
                ui,
                Some(icon::SPARKLE),
                "Ask about the design in front of you",
                "Attach layers with the button over them or Ask the assistant on their menu",
                |_| {},
            );
            return;
        }
        let live = self.assistant.live_turn();
        let last_agent = msgs.iter().rposition(|m| matches!(m, Msg::Agent { .. }));
        let last_person = msgs.iter().rposition(|m| matches!(m, Msg::Person { .. }));
        for (i, m) in msgs.iter().enumerate() {
            match m {
                Msg::Person { text, chips, scope } => {
                    self.person_bubble(ui, text, chips, scope.as_ref(), acts);
                }
                Msg::Agent {
                    speaker,
                    parts,
                    stats,
                    ..
                } => {
                    let is_live = live.is_some_and(|(msg, ..)| msg == i);
                    let last = Some(i) == last_agent && last_person < Some(i);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 7.0;
                        speaker_row(ui, speaker);
                        self.agent_parts(ui, i, parts, last && !is_live, acts);
                        if let Some((_, sent, alive, h)) = live.filter(|_| is_live) {
                            let waiting = !alive
                                || match parts.last() {
                                    None => true,
                                    Some(Part::Tool(t)) => t.state != ToolState::Running,
                                    Some(Part::Text(_)) => false,
                                };
                            if waiting {
                                let words = match alive {
                                    false => format!("Starting {}…", h.label()),
                                    true => "Thinking…".into(),
                                };
                                stage_row(ui, &words, now - sent);
                            }
                        }
                        if let Some(s) = stats {
                            let prose = m.prose();
                            turn_foot(ui, s, &prose, last.then_some(blocked), acts);
                        }
                    });
                }
                Msg::Note(Note::Said(t)) => {
                    ui.label(
                        egui::RichText::new(t)
                            .size(ui::SMALL_PT)
                            .color(theme::text::faint()),
                    );
                }
                Msg::Note(Note::Failed {
                    text,
                    question,
                    details,
                }) => self.failure_note(ui, i, text, *question, details, acts),
            }
        }
    }

    /// A question: right-aligned and shrink-wrapped, the frame it was asked in
    /// and its chips above its words.
    fn person_bubble(
        &self,
        ui: &mut egui::Ui,
        text: &str,
        chips: &[Chip],
        scope: Option<&Chip>,
        acts: &mut Vec<Act>,
    ) {
        let max = ui.available_width() * BUBBLE_SHARE;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(color::field())
                .stroke(egui::Stroke::new(1.0, color::field_border()))
                // Rounder than a field: a bubble of the person's words, not a
                // control, so it is not read as one to type in.
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_max_width(max - 20.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        if let Some(s) = scope {
                            let name = self.layer_name(&s.id).unwrap_or_else(|| s.name.clone());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let ink = theme::text::faint();
                                ui.label(
                                    egui::RichText::new(icon::SCOPE_FRAME)
                                        .font(theme::icon_font(ui::CAPTION_PT))
                                        .color(ink),
                                );
                                ui.label(
                                    egui::RichText::new(&name).size(ui::CAPTION_PT).color(ink),
                                );
                            })
                            .response
                            .on_hover_text(format!("Asked in {name}"));
                        }
                        if !chips.is_empty() {
                            self.chip_row(ui, chips, None, false, acts);
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .size(ui::CONTROL_PT)
                                    .color(color::text()),
                            )
                            .wrap(),
                        );
                    });
                });
        });
    }

    /// Chips in a wrapping row; `removable` above the composer, where `scope`
    /// leads the row as a pill with a hairline after it.
    fn chip_row(
        &self,
        ui: &mut egui::Ui,
        chips: &[Chip],
        scope: Option<&Chip>,
        removable: bool,
        acts: &mut Vec<Act>,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            if let Some(s) = scope {
                self.scope_pill(ui, s, acts);
                if !chips.is_empty() {
                    ui::rule(ui, ui::CHIP_H);
                }
            }
            for (n, c) in chips.iter().enumerate() {
                let gone = self.chip_gone(c);
                let name = self.layer_name(&c.id).unwrap_or_else(|| c.name.clone());
                let out = ui::layer_chip(
                    ui,
                    ui::LayerChip {
                        name: &name,
                        number: removable.then_some(n + 1),
                        gone,
                        removable,
                        lit: false,
                        ..Default::default()
                    },
                );
                if out.removed {
                    acts.push(Act::RemoveChip(n));
                } else if !gone {
                    if out.hovered {
                        acts.push(Act::Hover(c.id.clone()));
                    }
                    if out.resp.clicked() {
                        acts.push(Act::Select(c.id.clone()));
                    }
                }
            }
        });
    }

    /// The scope above the composer: a chip like the attached ones, which
    /// outlines its frame on hover and goes to it on a click, naming its page
    /// when that is not the one in front.
    fn scope_pill(&self, ui: &mut egui::Ui, scope: &Chip, acts: &mut Vec<Act>) {
        let gone = self.chip_gone(scope);
        let name = self
            .layer_name(&scope.id)
            .unwrap_or_else(|| scope.name.clone());
        let page = mastik_core::NodeId::from_wire(&scope.id)
            .and_then(|id| self.session.doc.page_of(id))
            .filter(|p| *p != self.session.page)
            .and_then(|p| self.session.doc.get(p))
            .map(|n| n.name().to_owned());
        let out = ui::layer_chip(
            ui,
            ui::LayerChip {
                name: &name,
                gone,
                removable: true,
                scope: true,
                aside: page.as_deref(),
                ..Default::default()
            },
        );
        if out.removed {
            acts.push(Act::RemoveScope);
            return;
        }
        if gone {
            out.resp
                .on_hover_text(format!("{name} was deleted. Questions are not scoped"));
            return;
        }
        if out.hovered {
            acts.push(Act::Hover(scope.id.clone()));
        }
        let resp = out
            .resp
            .on_hover_text(format!("Go to {name}, where the assistant works"));
        if resp.clicked() {
            acts.push(Act::Select(scope.id.clone()));
        }
    }

    /// An agent turn's parts in order: tool rows (after the third folded into
    /// *+N calls*), prose, and a card for each proposal.
    fn agent_parts(
        &self,
        ui: &mut egui::Ui,
        msg: usize,
        parts: &[Part],
        options_live: bool,
        acts: &mut Vec<Act>,
    ) {
        let total = parts.iter().filter(|p| matches!(p, Part::Tool(_))).count();
        let fold_id = egui::Id::unique(("assistant-unfold", self.assistant.thread_epoch, msg));
        let unfolded = ui.data(|d| d.get_temp::<bool>(fold_id).unwrap_or(false));
        let mut seen = 0;
        let layer = |id: &str| self.layer_name(id);
        let look = markdown::Look {
            layer: &layer,
            options_live,
            ink: theme::text::strong(),
        };
        let mut proposals: Vec<u64> = Vec::new();
        for p in parts {
            match p {
                Part::Tool(t) => {
                    seen += 1;
                    if let Some(id) = t.proposal {
                        proposals.push(id);
                    }
                    if seen > TOOLS_SHOWN && !unfolded {
                        if seen == TOOLS_SHOWN + 1 {
                            let more = total - TOOLS_SHOWN;
                            if fold_row(ui, more).clicked() {
                                ui.data_mut(|d| d.insert_temp(fold_id, true));
                            }
                        }
                        continue;
                    }
                    tool_row(ui, t);
                }
                Part::Text(text) => {
                    let blocks = markdown::parsed(ui.ctx(), text);
                    let mut md: Vec<MdAct> = Vec::new();
                    ui.vertical(|ui| markdown::show(ui, &blocks, &look, &mut md));
                    for a in md {
                        acts.push(match a {
                            MdAct::Select(id) => Act::Select(id),
                            MdAct::Hover(id) => Act::Hover(id),
                            MdAct::Choose(line) => Act::Choose(line),
                            MdAct::OpenScript(source) => Act::OpenScript(source),
                        });
                    }
                }
            }
        }
        for id in proposals {
            self.proposal_card(ui, id, acts);
        }
    }

    /// The note a harness leaves when it ends before answering.
    fn failure_note(
        &self,
        ui: &mut egui::Ui,
        msg: usize,
        text: &str,
        question: usize,
        details: &str,
        acts: &mut Vec<Act>,
    ) {
        let details_id = egui::Id::unique(("assistant-details", self.assistant.thread_epoch, msg));
        egui::Frame::NONE
            .fill(color::danger_900())
            .stroke(egui::Stroke::new(1.0, color::danger_800()))
            .corner_radius(egui::CornerRadius::same(5))
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal_top(|ui| {
                    ui.label(
                        egui::RichText::new(icon::WARNING)
                            .font(theme::icon_font(ui::SMALL_PT + 1.5))
                            .color(color::error()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .size(ui::SMALL_PT)
                                .color(theme::text::strong()),
                        )
                        .wrap(),
                    );
                });
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let live = !self.assistant.running();
                    let ask = ui::word_link_live(ui, "Ask again", live);
                    if !live {
                        ask.on_hover_text(WAIT_FOR_REPLY);
                    } else if ask.clicked() {
                        acts.push(Act::AskAgain(question));
                    }
                    if !details.trim().is_empty() {
                        let id = details_id;
                        let open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
                        let word = if open { "Hide details" } else { "Show details" };
                        if ui::word_link(ui, word, true).clicked() {
                            ui.data_mut(|d| d.insert_temp(id, !open));
                        }
                    }
                });
                if ui.data(|d| d.get_temp::<bool>(details_id).unwrap_or(false)) {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(details.trim())
                                .monospace()
                                .size(ui::CAPTION_PT)
                                .color(theme::text::muted()),
                        )
                        .wrap(),
                    );
                }
            });
    }

    /// The composer, or the reason it cannot send. Off wins over every other.
    fn assistant_composer(
        &mut self,
        ui: &mut egui::Ui,
        blocked: Option<&Why>,
        acts: &mut Vec<Act>,
    ) {
        if let Some(why) = blocked.filter(|w| !matches!(w, Why::Looking(_))) {
            egui::Frame::NONE
                .stroke(egui::Stroke::new(1.0, color::field_border()))
                .corner_radius(egui::CornerRadius::same(ui::BUTTON_R))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(why.sentence())
                                .size(ui::SMALL_PT)
                                .color(theme::text::dim()),
                        )
                        .wrap(),
                    );
                    let fix = match why {
                        Why::Off => Some("Open settings"),
                        Why::NotFound(..) | Why::Unsealed(_) => Some("Set the path"),
                        _ => None,
                    };
                    if !why.looks_again() && fix.is_none() {
                        return;
                    }
                    ui.horizontal(|ui| {
                        // The failure note's own gap between its links.
                        ui.spacing_mut().item_spacing.x = 12.0;
                        if why.looks_again() && ui::word_link(ui, "Look again", false).clicked() {
                            acts.push(Act::LookAgain);
                        }
                        if let Some(word) = fix
                            && ui::word_link(ui, word, false).clicked()
                        {
                            acts.push(Act::OpenSettings);
                        }
                    });
                });
            return;
        }
        context_bar(ui, self.assistant.context());
        let running = self.assistant.running();
        let stopping = self.assistant_stopping();
        let edit_id = egui::Id::unique("assistant-composer");
        let chips = self.assistant.chips.clone();
        let scope = self.assistant.scope.clone();
        // A scope whose frame is gone names nothing in the hint.
        let scope_name = scope
            .as_ref()
            .filter(|s| !self.chip_gone(s))
            .and_then(|s| self.layer_name(&s.id));
        let mut draft = std::mem::take(&mut self.assistant.draft);
        let mut send = false;
        // The text has no inset of its own (`TextArea::bare`), so the chips,
        // the text and the hint share this one left edge.
        let framed = ui::field_frame()
            .inner_margin(egui::Margin::symmetric(ui::FIELD_PAD_X as i8, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                if !chips.is_empty() || scope.is_some() {
                    self.chip_row(ui, &chips, scope.as_ref(), true, acts);
                }
                let first = self.assistant.msgs.is_empty();
                let hint = match (scope_name.as_deref(), first) {
                    (None, true) => "Ask about this design".to_owned(),
                    (None, false) => "Ask a follow-up".to_owned(),
                    (Some(name), true) => format!("Ask about {name}"),
                    (Some(name), false) => format!("Ask a follow-up in {name}"),
                };
                let mut area = ui::TextArea::new(&hint, 2);
                area.id = Some(edit_id);
                area.enter_sends = true;
                area.bare = true;
                let resp = ui::text_area(ui, &mut draft, area);
                if self.assistant.focus {
                    resp.request_focus();
                    self.assistant.focus = false;
                }
                if resp.has_focus() {
                    let (enter, up, down) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Enter) && !i.modifiers.shift,
                            i.modifiers.command && i.key_pressed(egui::Key::ArrowUp),
                            i.modifiers.command && i.key_pressed(egui::Key::ArrowDown),
                        )
                    });
                    if enter && !running {
                        send = true;
                    }
                    if up || down {
                        let qs: Vec<String> = self
                            .assistant
                            .questions()
                            .iter()
                            .map(|s| (*s).to_owned())
                            .collect();
                        if !qs.is_empty() {
                            let at = recall_step(self.assistant.recall, up, qs.len());
                            self.assistant.recall = at;
                            draft = at.and_then(|i| qs.get(i).cloned()).unwrap_or_default();
                        }
                    }
                }
                // The hint sits on the row's foot, level with the send button's
                // bottom, so the space under it matches the space beside it.
                let foot = egui::vec2(ui.available_width(), SEND_W);
                ui.allocate_ui_with_layout(
                    foot,
                    egui::Layout::left_to_right(egui::Align::Max),
                    |ui| {
                        ui.label(
                            egui::RichText::new(crate::input::keys(
                                "Enter sends · Shift+Enter breaks the line",
                            ))
                            .size(ui::CAPTION_PT)
                            .color(theme::text::faint()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
                            let (glyph, tip, state) = match running {
                                true if stopping => {
                                    (icon::STOP, "Stopping…", ui::FieldButton::Disabled)
                                }
                                true => (icon::STOP, "Stop the reply", ui::FieldButton::On),
                                false if draft.trim().is_empty() => {
                                    (icon::ARROW_UP, "Send (Enter)", ui::FieldButton::Disabled)
                                }
                                false => (icon::ARROW_UP, "Send (Enter)", ui::FieldButton::On),
                            };
                            let b = ui::field_button(ui, glyph, SEND_W, state).on_hover_text(tip);
                            if b.clicked() {
                                match running {
                                    true if stopping => {}
                                    true => acts.push(Act::Stop),
                                    false => send = true,
                                }
                            }
                        });
                    },
                );
            });
        let _ = framed;
        if send && !draft.trim().is_empty() {
            acts.push(Act::Send(draft.clone(), chips));
        }
        self.assistant.draft = draft;
        // `Escape` in the composer closes the panel, as it closes its siblings.
        if ui.memory(|m| m.has_focus(edit_id)) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            acts.push(Act::Close);
        }
    }

    /// A proposal's card: what it changes, and *Apply* — or why it no longer
    /// applies, or *Undo* once applied.
    fn proposal_card(&self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Act>) {
        let Some(p) = self.held_proposal(id) else {
            ui.label(
                egui::RichText::new("This proposal was not kept; ask again to see it.")
                    .size(ui::SMALL_PT)
                    .color(theme::text::faint()),
            );
            return;
        };
        let here = self.session.path.as_deref() == Some(p.document.as_path());
        let applied = self.assistant.applied.get(&id).copied();
        let stale = match (here, applied) {
            (true, None) => crate::mcp::propose::stale(&self.session, p),
            _ => None,
        };
        egui::Frame::NONE
            .fill(color::panel())
            .stroke(egui::Stroke::new(1.0, color::card_border()))
            .corner_radius(egui::CornerRadius::same(ui::BUTTON_R))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                // Head: the sparkle, the title (the undo step's name), the count.
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(
                                egui::RichText::new(icon::SPARKLE)
                                    .font(theme::icon_font(ui::CONTROL_PT + 1.0))
                                    .color(color::accent_300()),
                            );
                            let count = egui::RichText::new(ui::count(p.changes.len(), "change"))
                                .size(ui::CAPTION_PT)
                                .color(theme::text::faint());
                            let count_w = ui.fonts_mut(|f| {
                                f.layout_no_wrap(
                                    count.text().to_owned(),
                                    egui::FontId::proportional(ui::CAPTION_PT),
                                    egui::Color32::PLACEHOLDER,
                                )
                                .size()
                                .x
                            });
                            // The agent's title, cut before the count with the
                            // whole on hover, so a long one never runs over it.
                            let room = (ui.available_width() - count_w - 8.0).max(0.0);
                            ui.scope(|ui| {
                                ui.set_max_width(room);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&p.title)
                                            .size(ui::CONTROL_PT)
                                            .color(color::text()),
                                    )
                                    .truncate(),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(count);
                                },
                            );
                        });
                    });
                ui::card_rule(ui);
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let (glyph, ink) = match applied {
                            Some(_) => (icon::CHECK, color::saved()),
                            None => (icon::CARET_RIGHT, theme::text::dim()),
                        };
                        for c in &p.changes {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(
                                    egui::RichText::new(glyph)
                                        .font(theme::icon_font(ui::SMALL_PT))
                                        .color(ink),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(c)
                                            .size(ui::SMALL_PT)
                                            .color(theme::text::strong()),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                    });
                ui::card_rule(ui);
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let faint = |t: &str| {
                                egui::RichText::new(t)
                                    .size(ui::CAPTION_PT)
                                    .color(theme::text::faint())
                            };
                            match (applied, &stale, here) {
                                (Some(a), _, _) => {
                                    ui.label(faint("Applied as one step"));
                                    let undoable = here
                                        && a.is_some_and(|a| {
                                            crate::mcp::propose::can_undo(&self.session, &a)
                                        });
                                    if undoable {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui::label_button(
                                                    ui,
                                                    "Undo",
                                                    egui::vec2(PROPOSAL_ACT_W, ui::CONTROL_H),
                                                    ui::FieldButton::Off,
                                                )
                                                .clicked()
                                                {
                                                    acts.push(Act::Undo(id));
                                                }
                                            },
                                        );
                                    }
                                }
                                (None, _, false) => {
                                    ui.label(faint("Made in another document"));
                                }
                                (None, Some(name), true) => {
                                    ui.label(
                                        egui::RichText::new(icon::WARNING)
                                            .font(theme::icon_font(ui::SMALL_PT))
                                            .color(color::warn()),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "{name} changed after this was proposed"
                                            ))
                                            .size(ui::SMALL_PT)
                                            .color(color::warn()),
                                        )
                                        .truncate(),
                                    );
                                    let live = !self.assistant.running();
                                    let ask = ui::word_link_live(ui, "Ask again", live);
                                    if !live {
                                        ask.on_hover_text(WAIT_FOR_REPLY);
                                    } else if ask.clicked() {
                                        acts.push(Act::Retry(id, name.clone()));
                                    }
                                }
                                (None, None, true) => {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui::label_button(
                                                ui,
                                                "Apply",
                                                egui::vec2(PROPOSAL_ACT_W, ui::CONTROL_H),
                                                ui::FieldButton::On,
                                            )
                                            .on_hover_text("Make these changes as one undo step")
                                            .clicked()
                                            {
                                                acts.push(Act::Apply(id));
                                            }
                                        },
                                    );
                                }
                            }
                        });
                    });
            });
    }

    /// The proposal called `id`: the thread's copy, else the window's MCP
    /// host's while it keeps it. A thread read back from its file holds no
    /// photo or icon, so the host's copy, still holding them, wins over it.
    fn held_proposal(&self, id: u64) -> Option<&crate::mcp::propose::Proposal> {
        held_copy(
            self.assistant.proposals.iter().find(|p| p.id == id),
            self.mcp.as_ref().and_then(|h| h.proposal(id)),
        )
    }

    /// Apply a proposal from its card, as one undo step marked as the
    /// assistant's.
    pub(crate) fn assistant_apply(&mut self, id: u64) {
        let Some(p) = self.held_proposal(id).cloned() else {
            return;
        };
        // The person's open text edit is theirs and comes first, as its own
        // step; a proposal it changed the layers of no longer applies.
        self.finish_text_first();
        if let Some(name) = crate::mcp::propose::stale(&self.session, &p) {
            self.session.info(format!(
                "{name} changed after this was proposed. Nothing was changed."
            ));
            return;
        }
        match crate::mcp::propose::apply(&mut self.session, &p) {
            Ok(a) => {
                // A photo counts as used once it lands, not when proposed.
                for h in &p.held {
                    crate::mcp::assets::report_used(self, h);
                }
                self.assistant.applied.insert(id, Some(a));
                if !self.assistant.proposals.iter().any(|k| k.id == id) {
                    self.assistant.proposals.push(p);
                }
                self.assistant.save();
            }
            Err(why) => self.session.info(why),
        }
    }

    /// Undo an applied proposal: its step while it is the last, else alone
    /// under the later ones when they changed other things, saying why not.
    fn assistant_undo(&mut self, id: u64) {
        let Some(Some(a)) = self.assistant.applied.get(&id).copied() else {
            return;
        };
        // A text edit still open would land after the proposal's step.
        self.finish_text_first();
        if !crate::mcp::propose::can_undo(&self.session, &a) {
            return;
        }
        match crate::mcp::propose::undo(&mut self.session, &a) {
            Ok(()) => {
                self.document_rewound();
                self.assistant.applied.remove(&id);
                self.assistant.save();
            }
            // A refused undo already says why, as an error.
            Err(why) if self.session.status().text == why => {}
            Err(why) => self.session.info(why),
        }
    }

    /// Chips for layers by wire id.
    fn selection_chips_of(&self, ids: &[String]) -> Vec<Chip> {
        let doc = &self.session.doc;
        ids.iter()
            .filter_map(|w| {
                let id = mastik_core::NodeId::from_wire(w)?;
                let n = doc.get(id)?;
                let r = self.session.resolved.world_bounds(id);
                Some(Chip {
                    id: w.clone(),
                    name: n.name().to_owned(),
                    kind: mastik_export::snapshot::kind_name(n.kind()).to_owned(),
                    w: r.map_or(0.0, |r| r.width()),
                    h: r.map_or(0.0, |r| r.height()),
                })
            })
            .collect()
    }
}

/// What each level lets the agent do, for its menu row and Settings' cell.
pub(crate) fn level_tip(l: Level) -> &'static str {
    match l {
        Level::Look => "Read and export the document",
        Level::Propose => "Read, and propose edits you apply",
        Level::Edit => "Read and edit the document; each edit is an undo step",
    }
}

/// The speaker's name over an agent's turn, in bold, with the sparkle.
fn speaker_row(ui: &mut egui::Ui, speaker: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // The glyph's ink sits high in its box beside the name.
        nudged_label(
            ui,
            egui::RichText::new(icon::SPARKLE)
                .font(theme::icon_font(ui::SMALL_PT + 0.5))
                .color(color::accent_300()),
            1.0,
        );
        ui.label(ui::bold(
            egui::RichText::new(speaker)
                .size(ui::CAPTION_PT)
                .color(theme::text::muted()),
        ));
    });
}

/// A label in a centred row, drawn `dy` lower than the row would put it.
fn nudged_label(ui: &mut egui::Ui, text: egui::RichText, dy: f32) {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    // Twice the nudge taller, so centring the box moves the text by `dy`.
    let size = galley.size() + egui::vec2(0.0, 2.0 * dy);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().galley(
        rect.min + egui::vec2(0.0, 2.0 * dy),
        galley,
        theme::text::faint(),
    );
}

/// The waiting line: the spinner, the stage and the seconds since the send.
fn stage_row(ui: &mut egui::Ui, words: &str, secs: f64) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        ui::spinner(ui, ui::CONTROL_GLYPH_PT - 2.0, color::accent_300());
        ui.label(
            egui::RichText::new(words)
                .size(ui::CONTROL_PT)
                .color(theme::text::dim()),
        );
        // Smaller than the stage's words, so centring sets it high of their line.
        nudged_label(
            ui,
            egui::RichText::new(format!("{} s", secs.max(0.0) as u64))
                .size(ui::SMALL_PT)
                .color(theme::text::faint()),
            1.0,
        );
    });
}

/// A tool call: its name in mono, its argument, a status dot and its result.
fn tool_row(ui: &mut egui::Ui, t: &ToolRow) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, TOOL_H), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, color::field());
    let y = rect.center().y;
    let dot = egui::pos2(rect.left() + 8.0 + 3.0, y);
    match t.state {
        ToolState::Running => {
            p.circle_stroke(dot, 2.5, egui::Stroke::new(1.5, color::accent_300()));
        }
        ToolState::Done => {
            p.circle_filled(dot, 3.0, color::saved());
        }
        ToolState::Failed => {
            p.circle_filled(dot, 3.0, color::error());
        }
    }
    let name_ink = match t.state {
        ToolState::Failed => color::error(),
        _ => theme::text::strong(),
    };
    let name = p.layout_no_wrap(
        t.name.clone(),
        egui::FontId::monospace(ui::SMALL_PT),
        name_ink,
    );
    let name_x = rect.left() + 8.0 + 6.0 + 8.0;
    let name_w = name.size().x;
    p.galley(egui::pos2(name_x, y - name.size().y / 2.0), name, name_ink);
    let result_ink = match t.state {
        ToolState::Failed => color::error().gamma_multiply(0.75),
        _ => theme::text::faint(),
    };
    let result = p.layout_no_wrap(
        t.result.clone(),
        egui::FontId::proportional(ui::CAPTION_PT),
        result_ink,
    );
    let result_x = rect.right() - 8.0 - result.size().x;
    let result_w = result.size().x;
    p.galley(
        egui::pos2(result_x, y - result.size().y / 2.0),
        result,
        result_ink,
    );
    let arg_x = name_x + name_w + 8.0;
    let room = result_x - 8.0 - arg_x;
    if room > 12.0 && !t.arg.is_empty() {
        let job = egui::text::LayoutJob {
            wrap: egui::text::TextWrapping::truncate_at_width(room),
            ..egui::text::LayoutJob::simple_singleline(
                t.arg.clone(),
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::faint(),
            )
        };
        let arg = ui.fonts_mut(|f| f.layout_job(job));
        ui.painter().galley(
            egui::pos2(arg_x, y - arg.size().y / 2.0),
            arg,
            theme::text::faint(),
        );
    }
    let _ = result_w;
}

/// *N more calls*, the folded rows' stand-in; a click opens them.
fn fold_row(ui: &mut egui::Ui, more: usize) -> egui::Response {
    ui::more_row(ui, TOOL_H, &ui::count(more, "more call"))
}

/// Under a finished turn: its time and tokens, *Copy*, and on the last turn
/// (`regenerate` is `Some`) *Regenerate*, disabled with its reason while
/// nothing can be sent.
fn turn_foot(
    ui: &mut egui::Ui,
    s: &super::thread::Stats,
    prose: &str,
    regenerate: Option<Option<&Why>>,
    acts: &mut Vec<Act>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let mut words = format!("{} s", s.seconds.round() as u64);
        let mut tip = None;
        if let Some(t) = s.tokens {
            words.push_str(&format!(" · {} tokens", tokens(t)));
            // Every model step re-reads the conversation, so most of a long
            // turn's count is the same context read back from the cache.
            if let Some(share) = s.cached.and_then(|c| cached_share(c, t)) {
                words.push_str(&format!(" · {share}% cached"));
                tip = Some(format!(
                    "Summed over the turn's model steps, each of which reads the \
                     conversation again; {share}% was read back from the prompt cache"
                ));
            }
        }
        let label = ui.label(
            egui::RichText::new(words)
                .size(ui::CAPTION_PT)
                .color(theme::text::faint()),
        );
        if let Some(tip) = tip {
            label.on_hover_text(tip);
        }
        if ui::row_act(ui, icon::COPY, "Copy reply").clicked() {
            ui.ctx().copy_text(prose.to_owned());
        }
        let Some(blocked) = regenerate else {
            return;
        };
        let b = ui::icon_button_as(
            ui,
            icon::ARROW_CLOCKWISE,
            ui::IconButton::RowAct,
            false,
            blocked.is_none(),
        );
        match blocked {
            Some(why) => {
                b.on_hover_text(why.sentence().trim_end_matches('.'));
            }
            None => {
                if b.on_hover_text("Regenerate").clicked() {
                    acts.push(Act::Regenerate);
                }
            }
        }
    });
}

/// `cached` as a whole percentage of `total`, `None` when there is none to
/// show.
fn cached_share(cached: u64, total: u64) -> Option<u64> {
    let share = (cached.min(total) as f64 / total as f64 * 100.0).round() as u64;
    (total > 0 && cached > 0).then_some(share)
}

/// Of a proposal's thread copy `own` and its MCP host's `host`, the one to
/// apply: the thread's, unless it holds no asset where the host's does, as a
/// thread read back from its file after a tab switch does.
fn held_copy<'a>(
    own: Option<&'a crate::mcp::propose::Proposal>,
    host: Option<&'a crate::mcp::propose::Proposal>,
) -> Option<&'a crate::mcp::propose::Proposal> {
    match own {
        Some(own) if own.held.is_empty() && host.is_some_and(|h| !h.held.is_empty()) => host,
        Some(own) => Some(own),
        None => host,
    }
}

/// A token count as the foot shows it: `850`, `3.1k`, `1.0M`. A count that
/// rounds to a thousand thousands reads in millions, never `1000.0k`.
fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..999_950 => format!("{:.1}k", n as f64 / 1000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

/// The air between the context bar and the composer under it, closer than the
/// panel's 10 so the two read as one group.
const CONTEXT_GAP: f32 = 6.0;

/// Added to the panel's 10 above the context bar, which sits that much nearer
/// the composer than the thread.
const CONTEXT_DROP: f32 = 4.0;

/// The context bar's share and its tooltip's lines (the head, the counts, a
/// faint note), or `None` while there is no share to show: no reading yet, or
/// none with a window, which some harnesses name only at a turn's end and
/// some never do.
fn context_reading(r: Option<ai::Reading>) -> Option<(f32, String, String, String)> {
    const AFTER: &str = "A new chat starts empty.";
    let r = r?;
    let w = r.window.filter(|w| *w > 0)?;
    let share = r.used as f64 / w as f64;
    let note = match share as f32 >= ui::LEVEL_RED {
        true => format!(
            "Near the model's limit: the agent may start forgetting the start of the chat. \
             {AFTER}"
        ),
        false => format!("What the agent's next step reads. {AFTER}"),
    };
    Some((
        share as f32,
        // Rounded down, as `ui::meter_readout` reads a share: never full before it is.
        format!("Context {}% full", r.used * 100 / w),
        format!("{} of {} tokens", tokens(r.used), tokens(w)),
        note,
    ))
}

/// How full the conversation's context is: a [`ui::level_bar`] the composer's
/// width, [`CONTEXT_GAP`] above it, the numbers in its tooltip; nothing while
/// [`context_reading`] has nothing to show.
fn context_bar(ui: &mut egui::Ui, reading: Option<ai::Reading>) {
    let Some((share, head, counts, note)) = context_reading(reading) else {
        return;
    };
    ui.add_space(CONTEXT_DROP);
    // egui spaces an item from the next as it places it, so the gap is set
    // before the bar, not after.
    let panel_gap = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = CONTEXT_GAP;
    let w = ui.available_width();
    ui::level_bar(ui, egui::Id::unique("assistant-context"), w, share).on_hover_ui(|ui| {
        ui.label(egui::RichText::new(head).color(theme::text::strong()));
        ui.label(counts);
        ui.label(egui::RichText::new(note).color(theme::text::dim()));
    });
    ui.spacing_mut().item_spacing.y = panel_gap;
}

/// The question `Ctrl+↑` (`up`) or `Ctrl+↓` steps to among `len` questions,
/// from `recall`; one past this thread's end, left from another, starts over.
fn recall_step(recall: Option<usize>, up: bool, len: usize) -> Option<usize> {
    match (recall.filter(|&i| i < len), up) {
        _ if len == 0 => None,
        (None, true) => Some(len - 1),
        (None, false) => None,
        (Some(i), true) => Some(i.saturating_sub(1)),
        (Some(i), false) if i + 1 < len => Some(i + 1),
        (Some(_), false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card read back from its thread's file, holding no asset, applies the
    /// host's copy that still holds it; otherwise the thread's own.
    /// flip: `held_copy` taking the thread's copy first → fails at "the host's".
    #[test]
    fn a_card_read_back_applies_the_hosts_held_copy() {
        use crate::mcp::assets::Held;
        use crate::mcp::propose::Proposal;
        let credit: mastik_core::Credit = serde_json::from_value(serde_json::json!({
            "kind": "icon", "text": "Icon", "author": "A", "provider": "P", "licence": "MIT",
        }))
        .unwrap();
        let bare = Proposal {
            id: 7,
            key: None,
            document: std::path::PathBuf::new(),
            title: "Add an icon".into(),
            changes: Vec::new(),
            calls: Vec::new(),
            labels: Vec::new(),
            rev: 0,
            writes: Vec::new(),
            before: Vec::new(),
            client: String::new(),
            held: Vec::new(),
        };
        let holding = Proposal {
            held: vec![Held::Icon {
                name: "star".into(),
                svg: "<svg/>".into(),
                credit,
            }],
            ..bare.clone()
        };
        let chosen = held_copy(Some(&bare), Some(&holding)).unwrap();
        assert_eq!(chosen.held.len(), 1, "the host's");
        let chosen = held_copy(Some(&holding), Some(&bare)).unwrap();
        assert_eq!(chosen.held.len(), 1, "the thread's own");
        assert!(held_copy(Some(&bare), None).is_some_and(|p| p.held.is_empty()));
    }

    /// While a script runs, an applied card's *Undo* is refused and the card
    /// stays applied, its step still in the history.
    /// flip: `propose::undo` answering `Ok` whatever `undo` did → fails at
    /// "still applied".
    #[test]
    fn a_cards_undo_during_a_run_keeps_it_applied() {
        use mastik_mcp::queue::Call;
        use serde_json::{Value, json};
        let dir = std::env::temp_dir().join(format!(
            "mastik-assistant-held-undo-{}",
            crate::session::random_actor()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("card.mastik");
        let mut ids = mastik_core::IdSource::new(crate::session::random_actor());
        let doc = mastik_core::Document::new(ids.mint());
        let page = doc.first_page().to_wire();
        std::fs::write(&file, mastik_core::io::save(&doc).unwrap()).unwrap();
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut engine = crate::mcp::Engine::default();
        let mut call = |app: &mut MastikApp, tool: &str, args: Value| {
            let (reply, _answer) = std::sync::mpsc::sync_channel(1);
            let out = engine.handle(app, Call::new(1, None, tool, args, reply));
            assert!(!out.is_error, "{tool}: {:?}", out.content);
            out.structured.unwrap()
        };
        let document = json!({ "document": file.display().to_string() });
        call(&mut app, "use_document", document);
        app.activate_tab(app.tab_of_path(&file).unwrap());
        let made = call(
            &mut app,
            "create_text",
            json!({ "parent": page, "text": "Hello" }),
        );
        let id = made["created"][0].as_str().unwrap().to_owned();
        let proposed = call(
            &mut app,
            "propose_edit",
            json!({
                "title": "Rename the greeting",
                "calls": [{ "verb": "set_name", "args": { "node": id, "name": "Greeting" } }],
            }),
        );
        let pid = proposed["proposal"].as_u64().unwrap();
        app.assistant
            .proposals
            .push(engine.proposal(pid).expect("held").clone());
        app.assistant_apply(pid);
        assert!(
            app.assistant.applied.contains_key(&pid),
            "the fixture: applied"
        );
        let depth = app.session.history.undo_depth();

        let wait = crate::command::running::INLINE.replace(std::time::Duration::ZERO);
        app.run_bar_line("while true do end");
        crate::command::running::INLINE.set(wait);
        assert!(
            app.session.script_run.is_some(),
            "the fixture: a run in flight"
        );
        app.assistant_undo(pid);
        assert!(app.assistant.applied.contains_key(&pid), "still applied");
        assert_eq!(app.session.history.undo_depth(), depth, "nothing undone");
        app.stop_script_run();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A token count reads in its unit, and one just under a million that rounds
    /// to it reads in millions.
    /// flip: the `k` arm running to 1,000,000 → fails at 999,960.
    #[test]
    fn token_counts_read_short() {
        assert_eq!(tokens(850), "850");
        assert_eq!(tokens(3100), "3.1k");
        assert_eq!(tokens(999_940), "999.9k");
        assert_eq!(tokens(999_960), "1.0M");
        assert_eq!(tokens(1_000_000), "1.0M");
    }

    /// The context bar fills to the share of a named window and warns from
    /// `LEVEL_RED`; it is hidden before any reading and for a reading with no
    /// window (or a zero one). Its percentage rounds down.
    /// flip: `context_reading` without its window `?` → fails at "no window";
    /// rounding the percentage to nearest → fails at "rounded down".
    #[test]
    fn the_context_bar_reads_its_share_or_hides() {
        let r = |used, window| Some(ai::Reading { used, window });
        let (share, head, counts, note) = context_reading(r(44_932, Some(1_000_000))).unwrap();
        assert_eq!(share, 0.044_932);
        assert_eq!(head, "Context 4% full");
        assert_eq!(counts, "44.9k of 1.0M tokens");
        assert!(
            note.starts_with("What the agent's next step reads"),
            "{note}"
        );

        let (_, head, _, note) = context_reading(r(176_000, Some(200_000))).unwrap();
        assert_eq!(head, "Context 88% full");
        assert!(note.starts_with("Near the model's limit"), "{note}");
        let (_, head, _, _) = context_reading(r(199_100, Some(200_000))).unwrap();
        assert_eq!(head, "Context 99% full", "rounded down, never full early");

        assert_eq!(context_reading(r(18_000, None)), None, "no window");
        assert_eq!(
            context_reading(r(10, Some(0))),
            None,
            "a zero window is no window"
        );
        assert_eq!(context_reading(None), None, "nothing read yet");
    }

    /// Shown, the bar sits the panel's gap plus `CONTEXT_DROP` under what is
    /// above it and `CONTEXT_GAP` over what follows, and leaves the panel's
    /// gap as it was; hidden, it takes no room.
    /// flip: `context_bar` setting `CONTEXT_GAP` after the bar → fails at "over the composer".
    #[test]
    fn the_context_bar_sits_nearer_the_composer() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let layout = |reading: Option<ai::Reading>| {
            let mut out = (egui::Rect::NOTHING, egui::Rect::NOTHING, 0.0);
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                let (above, _) =
                    ui.allocate_exact_size(egui::vec2(376.0, 20.0), egui::Sense::empty());
                context_bar(ui, reading);
                let (below, _) =
                    ui.allocate_exact_size(egui::vec2(376.0, 20.0), egui::Sense::empty());
                out = (above, below, ui.spacing().item_spacing.y);
            });
            out
        };
        let (above, below, gap) = layout(Some(ai::Reading {
            used: 90_400,
            window: Some(258_400),
        }));
        let room = below.top() - above.bottom();
        assert!(
            (room - (10.0 + CONTEXT_DROP + ui::LEVEL_BAR_H + CONTEXT_GAP)).abs() < 0.51,
            "over the composer: {room} between the two"
        );
        assert_eq!(gap, 10.0, "the panel's gap is left as it was");
        let (above, below, _) = layout(None);
        assert!(
            (below.top() - above.bottom() - 10.0).abs() < 0.51,
            "hidden, it takes no room"
        );
    }

    /// A recall left past the end by a longer thread starts at the newest.
    /// flip: `recall_step` without its `filter` → fails at `Some(6)`.
    #[test]
    fn recall_from_a_longer_thread_stays_in_range() {
        assert_eq!(recall_step(Some(7), true, 2), Some(1));
        assert_eq!(recall_step(Some(7), false, 2), None);
        assert_eq!(recall_step(None, true, 2), Some(1));
        assert_eq!(recall_step(Some(1), true, 2), Some(0));
        assert_eq!(recall_step(Some(0), false, 2), Some(1));
        assert_eq!(recall_step(None, true, 0), None);
    }

    /// A question asked in a scope records it, and the scope stays for the next
    /// question while the chips go; *New chat* keeps it; a deleted frame's
    /// scope is not sent.
    /// flip: `assistant_act`'s `Send` clearing the scope with the chips → fails
    /// at "the scope stays".
    #[test]
    fn a_scope_stays_after_a_question_and_goes_with_its_frame() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.prefs.assistant.agent = "claude".into();
        let h = app.prefs.assistant.harness().expect("an agent");
        app.session.path = Some(std::env::temp_dir().join("assistant-scope.mastik"));
        app.hold_lookup(
            h,
            Some(Ok(ai::Found {
                path: std::path::PathBuf::new(),
                seal: ai::Seal::Sealed,
                seal_sentence: String::new(),
                answered: true,
            })),
        );
        assert!(app.assistant_blocked().is_none(), "the fixture can send");
        let page = app.session.page;
        let home = crate::assistant::canvas::tests::add_frame(&mut app, page, "Home");
        let card = crate::palette::tests::add_rect(&mut app);
        app.session.selection.set_one(home);
        app.toggle_assistant_scope();
        assert!(app.scoped_to(home), "the menu's row scopes");
        app.session.selection.set_one(card);
        app.ask_assistant();
        let chips = app.assistant.chips.clone();
        app.assistant_act(Act::Send("Add a hero image".into(), chips));
        let Some(Msg::Person { scope, chips, .. }) = app.assistant.msgs.first() else {
            panic!("the question was not recorded: {:?}", app.assistant.msgs);
        };
        assert_eq!(scope.as_ref().map(|c| c.name.as_str()), Some("Home"));
        assert_eq!(chips.len(), 1, "the fixture attached the card");
        assert!(app.assistant.chips.is_empty(), "the chips go");
        assert!(app.scoped_to(home), "the scope stays");

        app.assistant_new_chat();
        assert!(app.scoped_to(home), "New chat keeps it");

        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::DeleteNode { id: home }
        ])));
        assert!(app.scope_now().is_none(), "a gone frame scopes nothing");
    }

    /// *Apply* ends the person's open text edit first, as its own step, and a
    /// proposal that edit made stale is then refused rather than applied over it.
    /// flip: `assistant_apply` without its `finish_text_first` → fails at "the
    /// edit ended".
    #[test]
    fn apply_keeps_the_persons_typing() {
        use mastik_mcp::queue::Call;
        use serde_json::{Value, json};
        let dir = std::env::temp_dir().join(format!(
            "mastik-assistant-apply-{}",
            crate::session::random_actor()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("card.mastik");
        let mut ids = mastik_core::IdSource::new(crate::session::random_actor());
        let doc = mastik_core::Document::new(ids.mint());
        let page = doc.first_page().to_wire();
        std::fs::write(&file, mastik_core::io::save(&doc).unwrap()).unwrap();
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut engine = crate::mcp::Engine::default();
        let mut call = |app: &mut MastikApp, tool: &str, args: Value| {
            let (reply, _answer) = std::sync::mpsc::sync_channel(1);
            let out = engine.handle(app, Call::new(1, None, tool, args, reply));
            assert!(!out.is_error, "{tool}: {:?}", out.content);
            out.structured.unwrap()
        };
        let document = json!({ "document": file.display().to_string() });
        call(&mut app, "use_document", document);
        app.activate_tab(app.tab_of_path(&file).unwrap());
        let made = call(
            &mut app,
            "create_text",
            json!({ "parent": page, "text": "Hello" }),
        );
        let id = mastik_core::NodeId::from_wire(made["created"][0].as_str().unwrap()).unwrap();
        let proposed = call(
            &mut app,
            "propose_edit",
            json!({
                "title": "Remove the greeting",
                "calls": [{ "verb": "delete_node", "args": { "nodes": [id.to_wire()] } }],
            }),
        );
        let pid = proposed["proposal"].as_u64().unwrap();
        app.assistant
            .proposals
            .push(engine.proposal(pid).expect("held").clone());
        let node = app.session.doc.get(id).unwrap();
        let parts = mastik_core::TextParts::of(node.kind()).unwrap();
        let original = (
            "Hello".to_owned(),
            parts.spans.clone(),
            parts.para_spans.clone(),
        );
        app.text = Some(crate::preview::TextSession {
            id,
            editor: mastik_core::TextEdit::new("Hello there", parts),
            original,
            created: false,
            blink: Default::default(),
        });
        app.mode = crate::input::Mode::TextInsert;
        assert!(
            crate::mcp::propose::stale(&app.session, &app.assistant.proposals[0]).is_none(),
            "the card offers Apply"
        );
        app.assistant_apply(pid);
        assert!(app.text.is_none(), "the edit ended");
        assert!(
            !app.assistant.applied.contains_key(&pid),
            "refused as stale"
        );
        let mastik_core::NodeKind::Text { content, .. } = app.session.doc.get(id).unwrap().kind()
        else {
            panic!("not a text");
        };
        assert_eq!(content.as_str(), "Hello there", "typing kept");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
