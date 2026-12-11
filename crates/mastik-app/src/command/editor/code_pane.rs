//! The script editor's code pane: its completion list and editing keys, the
//! caret and selection in the text edit, find in the script, and word drags.

use super::*;

/// The code pane's state, kept with the editor's for the session.
#[derive(Default)]
pub(crate) struct CodePane {
    /// Put the caret on this line (0-based) next frame.
    pub(super) jump: Option<usize>,
    /// Give the code pane the keyboard next frame, the caret where it was.
    pub(super) focus_code: bool,
    /// Select this byte range of the buffer next frame: find's match, a syntax
    /// error's place, or what the help's *Select* and *Replace* pick.
    pub(super) found: Option<std::ops::Range<usize>>,
    /// Find in the script; every part of it resets together ([`close_find`]).
    pub(super) find: Find,
    /// Counts each new text put into the code pane, salting its id
    /// ([`Scripts::code_id`]).
    pub(super) shown: u64,
    /// The code pane's completion list, which opens and shuts as the bar's.
    pub(super) suggest: crate::command::suggest::Suggester,
    /// The completion as last worked out, under what it was worked out for:
    /// the text's hash, the caret, the document's revision and the page.
    pub(super) completed: Option<(
        (u64, usize, u64, mastik_core::NodeId),
        mastik_vm::Completion,
    )>,
    /// The language help over the code pane: hints, hover cards, problems.
    pub(crate) help: crate::command::script_help::Help,
    /// The code had the keyboard at the end of last frame.
    pub(super) code_focused: bool,
    /// A double-click's word, held while the button stays down: dragging then
    /// selects whole words from it, in bytes.
    pub(super) word_drag: Option<std::ops::Range<usize>>,
    /// The last press on the code: when (`ctx` time) and where, to tell a
    /// double-click's second press as it lands.
    pub(super) last_press: Option<(f64, egui::Pos2)>,
    /// The line a closing word just stepped back, until the next letter typed,
    /// any other edit, or another text shown in the pane.
    pub(super) stepped: Option<code_keys::Stepped>,
}

/// Find in the script, while open.
#[derive(Default)]
pub(super) struct Find {
    /// The text sought; `None` while find is closed.
    pub(super) text: Option<String>,
    /// Find's matches in the buffer this frame, ignoring ASCII case.
    pub(super) hits: Vec<std::ops::Range<usize>>,
    /// The current match, by its place in `hits`.
    pub(super) current: usize,
    /// Scroll the current match into view next frame.
    pub(super) reveal: bool,
    /// The hash of the text and the sought text `hits` were found for.
    pub(super) key: u64,
    /// Give find's field the keyboard once it can take it.
    pub(super) focus: bool,
}

/// The completion list open over the code this frame: its rows (the word they
/// replace starts where the list hangs) and the layer each shown row names, for
/// its glyph.
pub(super) struct Offer {
    pub(super) completion: mastik_vm::Completion,
    pub(super) layers: Vec<Option<mastik_core::NodeId>>,
}

impl MastikApp {
    /// The code pane's completion for this frame, before the pane draws: the
    /// list follows what was typed last frame, and while it is up its keys are
    /// taken before the text edit reads them — `↑`/`↓` move, `Tab` takes the
    /// lit row and `Enter` too unless the word already reads as it (then Enter
    /// breaks the line), `Escape` shuts it for the word; `Ctrl+Space` opens it.
    /// Only while the code has the focus. Answers the list to draw.
    pub(super) fn script_suggest(
        &mut self,
        ctx: &egui::Context,
        code_id: egui::Id,
    ) -> Option<Offer> {
        let focused = matches!(
            self.scripts.current,
            Some(Which::Document(_) | Which::Library(_) | Which::Unsaved(_))
        ) && ctx.memory(|m| m.has_focus(code_id));
        let caret = focused
            .then(|| caret_byte(ctx, code_id, &self.scripts.buffer))
            .flatten();
        let completion = caret.map(|caret| {
            let key = (
                egui::util::hash(&self.scripts.buffer),
                caret,
                self.session.revision(),
                self.session.page,
            );
            match &self.scripts.code.completed {
                Some((k, c)) if *k == key => c.clone(),
                _ => {
                    let c = mastik_vm::complete_script(
                        &self.session.doc,
                        self.session.page,
                        &self.scripts.buffer,
                        caret,
                    );
                    self.scripts.code.completed = Some((key, c.clone()));
                    c
                }
            }
        });
        let invoke =
            focused && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Space));
        let s = &mut self.scripts;
        s.code
            .suggest
            .follow(&s.buffer, completion.as_ref(), caret.unwrap_or(0), invoke);
        let rows = completion
            .as_ref()
            .filter(|_| s.code.suggest.on())
            .map_or(0, |c| c.rows.len().min(crate::command::LIST_ROWS));
        // What the pane changes from here on is typing, which next frame's
        // `follow` reads against this.
        s.code.suggest.seen = s.buffer.clone();
        let completion = completion.filter(|_| rows > 0)?;
        s.code.suggest.highlight = s.code.suggest.highlight.min(rows - 1);
        let changes = s.code.suggest.changes(&s.buffer, &completion);
        let (up, down, take, escape) = ctx.input_mut(|i| {
            (
                consume_bare(i, egui::Key::ArrowUp),
                consume_bare(i, egui::Key::ArrowDown),
                consume_bare(i, egui::Key::Tab) || (changes && consume_bare(i, egui::Key::Enter)),
                consume_bare(i, egui::Key::Escape),
            )
        });
        if up || down {
            s.code.suggest.step(rows, up);
        }
        if escape {
            s.code.suggest.dismiss();
        }
        if take {
            let lit = s.code.suggest.highlight;
            self.take_script_row(ctx, code_id, &completion, lit);
            return None;
        }
        if !s.code.suggest.on() {
            return None;
        }
        let shown = &completion.rows[..rows];
        let layers = self.completion_layers(shown);
        Some(Offer { completion, layers })
    }

    /// Take row `i` of `completion` into the code: the caret after what it
    /// wrote, the list shut, the code focused, and the text stored as typing is.
    pub(super) fn take_script_row(
        &mut self,
        ctx: &egui::Context,
        code_id: egui::Id,
        completion: &mastik_vm::Completion,
        i: usize,
    ) {
        let s = &mut self.scripts;
        let Some(at) = s.code.suggest.accept(&mut s.buffer, completion, i) else {
            return;
        };
        // Written, not typed: the list does not open on it.
        s.code.suggest.seen = s.buffer.clone();
        put_selection(ctx, code_id, &s.buffer, code_keys::Sel::caret(at));
        ctx.memory_mut(|m| m.request_focus(code_id));
        self.store_buffer();
    }

    /// The code pane's editing keys, taken out of this frame's events before
    /// the text edit reads them (`code_keys`): `Enter` indents, `Tab` and
    /// `Shift+Tab` work on lines, `Ctrl+/` comments, `Alt+↑`/`↓` move lines and
    /// `Shift+Alt+↑`/`↓` copy them, brackets and quotes pair, and `Backspace`
    /// takes an empty pair. Handling stops at the first event left to the text
    /// edit, so the frame's keys keep their order. Answers whether a character
    /// was left to the text edit to type, for [`code_keys::dedent_closer`].
    pub(super) fn script_keys(&mut self, ctx: &egui::Context, code_id: egui::Id) -> bool {
        let editable = matches!(
            self.scripts.current,
            Some(Which::Document(_) | Which::Library(_) | Which::Unsaved(_))
        );
        if !editable || !ctx.memory(|m| m.has_focus(code_id)) {
            return false;
        }
        let Some(mut sel) = selection(ctx, code_id, &self.scripts.buffer) else {
            return false;
        };
        let mut text = self.scripts.buffer.clone();
        let (mut changed, mut typed) = (false, false);
        let mut clipboard: Option<String> = None;
        ctx.input_mut(|i| {
            let mut kept = Vec::new();
            let mut ours = true;
            for e in std::mem::take(&mut i.events) {
                let next = match &e {
                    _ if !ours => None,
                    // `Ctrl+X` with nothing selected cuts the caret's line.
                    egui::Event::Cut if sel.anchor == sel.caret => {
                        let (s, line) = code_keys::cut_line(&mut text, sel);
                        clipboard = Some(line);
                        Some(s)
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers: m,
                        ..
                    } => edit_key(&mut text, sel, *key, *m),
                    egui::Event::Text(t) => {
                        let mut chars = t.chars();
                        match (chars.next(), chars.next()) {
                            (Some(c), None) => code_keys::type_char(&mut text, sel, c),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let Some(s) = next {
                    sel = s;
                    changed = true;
                    continue;
                }
                if matches!(e, egui::Event::Text(_)) {
                    typed = true;
                }
                ours &= !edits_text(&e);
                kept.push(e);
            }
            i.events = kept;
        });
        // Out of `input_mut`: two context accessors nested deadlock.
        if let Some(line) = clipboard {
            ctx.copy_text(line);
        }
        if changed {
            let s = &mut self.scripts;
            s.buffer = text;
            // The step-back record holds byte offsets into the text as it was.
            s.code.stepped = None;
            // Written, not typed: the completion list does not open on it.
            s.code.suggest.seen = s.buffer.clone();
            put_selection(ctx, code_id, &s.buffer, sel);
            // Typed for the help, though: an auto-paired `(` or `{` opens the
            // call's hint, and the check waits for the rest.
            s.code.help.edited(ctx);
            self.store_buffer();
        }
        typed
    }
}

/// Takes one press of `key` held with no modifier out of this frame's events.
/// Not `consume_key`, which matches logically and ignores an extra Shift or Alt:
/// the completion list would take Shift+Tab or Alt+↑ from the editing keys.
fn consume_bare(i: &mut egui::InputState, key: egui::Key) -> bool {
    let mut hit = false;
    i.events.retain(|e| match e {
        egui::Event::Key {
            key: k,
            pressed: true,
            modifiers,
            ..
        } if !hit && *k == key && modifiers.is_none() => {
            hit = true;
            false
        }
        _ => true,
    });
    hit
}

/// The char index where line `line` (0-based) of `s` starts.
pub(super) fn char_of_line(s: &str, line: usize) -> usize {
    let mut chars = 0;
    for (i, l) in s.split('\n').enumerate() {
        if i == line {
            return chars;
        }
        chars += l.chars().count() + 1;
    }
    s.chars().count()
}

/// The caret's byte offset in `text`, the text edit `id` holds; none before
/// the edit has placed one.
pub(super) fn caret_byte(ctx: &egui::Context, id: egui::Id, text: &str) -> Option<usize> {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| crate::command::char_to_byte(text, r.primary.index.0))
}

/// The text edit `id`'s selection in `text`, in bytes; none before the edit
/// has placed a caret.
pub(super) fn selection(ctx: &egui::Context, id: egui::Id, text: &str) -> Option<code_keys::Sel> {
    let r = egui::TextEdit::load_state(ctx, id)?.cursor.char_range()?;
    Some(code_keys::Sel {
        anchor: crate::command::char_to_byte(text, r.secondary.index.0),
        caret: crate::command::char_to_byte(text, r.primary.index.0),
    })
}

/// Give the text edit `id` the selection `sel` in `text`, for its next draw. An
/// offset past the end or inside a character goes back to the nearest boundary
/// rather than panicking.
pub(super) fn put_selection(ctx: &egui::Context, id: egui::Id, text: &str, sel: code_keys::Sel) {
    let at =
        |b: usize| egui::text::CCursor::new(text[..text.floor_char_boundary(b)].chars().count());
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            at(sel.anchor),
            at(sel.caret),
        )));
    state.store(ctx, id);
}

/// The code pane's edit for `key` pressed with `m`, applied to `text`; `None`
/// for a key the text edit keeps. `Alt+↑`/`↓` at the text's first or last
/// line is still taken, so it never moves the caret instead.
pub(super) fn edit_key(
    text: &mut String,
    sel: code_keys::Sel,
    key: egui::Key,
    m: egui::Modifiers,
) -> Option<code_keys::Sel> {
    use egui::Key;
    let alt = m.alt && !m.command && !m.ctrl;
    match key {
        Key::Enter if m.is_none() => Some(code_keys::newline(text, sel)),
        Key::Tab if m.is_none() => Some(code_keys::indent(text, sel)),
        Key::Tab if m.matches_exact(egui::Modifiers::SHIFT) => Some(code_keys::outdent(text, sel)),
        Key::Slash if m.matches_exact(egui::Modifiers::COMMAND) => {
            Some(code_keys::toggle_comment(text, sel))
        }
        Key::ArrowUp | Key::ArrowDown if alt && m.shift => {
            Some(code_keys::duplicate_lines(text, sel, key == Key::ArrowUp))
        }
        Key::ArrowUp | Key::ArrowDown if alt => {
            Some(code_keys::move_lines(text, sel, key == Key::ArrowUp).unwrap_or(sel))
        }
        Key::Backspace if m.is_none() => code_keys::backspace_pair(text, sel),
        _ => None,
    }
}

/// Whether the text edit changes its text or its caret on `e`: once one such
/// event is left to it, the events after it are left to it too.
pub(super) fn edits_text(e: &egui::Event) -> bool {
    use egui::Key;
    match e {
        egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut => true,
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            modifiers.command
                || matches!(
                    key,
                    Key::Enter
                        | Key::Tab
                        | Key::Backspace
                        | Key::Delete
                        | Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::ArrowUp
                        | Key::ArrowDown
                        | Key::Home
                        | Key::End
                        | Key::PageUp
                        | Key::PageDown
                )
        }
        _ => false,
    }
}

/// Find's row under the head's right end, kept on screen as a menu is: the
/// canvas Find's field with the count at its end, its previous and next arrows
/// and its close. Every match is marked in the code (`paint_find_marks`) and
/// the field keeps the keyboard: `Enter` steps on, `Shift+Enter` back, and
/// closing (`Escape` or ✕) selects the current match in the code.
pub(super) fn find_row(ui: &mut egui::Ui, s: &mut Scripts, head: egui::Rect) {
    let ctx = ui.ctx().clone();
    let field_id = egui::Id::unique(FIND_FIELD);
    // Asked before the field is drawn: `Enter` steps while it has the keyboard,
    // and the field keeps it.
    let in_field = ctx.memory(|m| m.has_focus(field_id));
    let (enter, shift, escape) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.modifiers.shift,
            i.key_pressed(egui::Key::Escape),
        )
    });
    let mut step: Option<isize> = (enter && in_field).then_some(if shift { -1 } else { 1 });
    let mut close = false;
    let size = egui::vec2(
        FIND_W + crate::boxes::find::STEP_BUTTONS_W + 2.0 * (ui::MENU_PAD + ui::MENU_BORDER),
        ui::CONTROL_H + 2.0 * (ui::MENU_PAD + ui::MENU_BORDER),
    );
    let at = head.right_bottom() + egui::vec2(-HEAD_INSET - size.x, ui::MENU_GAP);
    let before = s.code.find.text.clone().unwrap_or_default();
    let n = s.code.find.hits.len();
    let count = match (before.is_empty(), n) {
        (true, _) => String::new(),
        (false, 0) => "0".to_owned(),
        (false, n) => format!("{} of {n}", s.code.find.current.min(n - 1) + 1),
    };
    egui::Area::new(egui::Id::unique(FIND_ID))
        .order(egui::Order::Foreground)
        .fixed_pos(ui::menu_place(&ctx, at, size))
        .show(&ctx, |ui| {
            ui::menu_frame(ui::MENU_PAD).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let Some(find) = s.code.find.text.as_mut() else {
                        return;
                    };
                    let look = ui::NoteField {
                        glyph: icon::MAGNIFYING_GLASS,
                        hint: "Find in script",
                        note: &count,
                        warm: n == 0 && !find.is_empty(),
                        toggles_w: 0.0,
                    };
                    let (resp, _) = ui::note_field(ui, FIND_FIELD, find, FIND_W, look);
                    // Asked until it holds: a new area's first frame only sizes
                    // itself, and a field there cannot take the keyboard.
                    if s.code.find.focus {
                        match resp.has_focus() {
                            true => s.code.find.focus = false,
                            false => resp.request_focus(),
                        }
                    }
                    // egui lets go of the field on `Escape` before it is drawn.
                    if escape && resp.lost_focus() {
                        close = true;
                    }
                    use crate::boxes::find::StepButton;
                    match crate::boxes::find::step_buttons(ui, n > 0) {
                        Some(StepButton::Step(by)) => step = Some(by),
                        Some(StepButton::Close) => close = true,
                        None => {}
                    }
                });
            });
        });
    let now = s.code.find.text.clone().unwrap_or_default();
    let key = egui::util::hash((&s.buffer, &now));
    if key != s.code.find.key {
        s.code.find.key = key;
        s.code.find.hits = find_matches(&s.buffer, &now);
        if now != before {
            // A new text starts at the first match at or after the caret.
            let caret = caret_byte(&ctx, s.code_id(), &s.buffer).unwrap_or(0);
            s.code.find.current = s
                .code
                .find
                .hits
                .iter()
                .position(|r| r.start >= caret)
                .unwrap_or(0);
            s.code.find.reveal = !s.code.find.hits.is_empty();
        }
        s.code.find.current = s
            .code
            .find
            .current
            .min(s.code.find.hits.len().saturating_sub(1));
    }
    if let Some(by) = step
        && !s.code.find.hits.is_empty()
    {
        let n = s.code.find.hits.len() as isize;
        s.code.find.current = (s.code.find.current as isize + by).rem_euclid(n) as usize;
        s.code.find.reveal = true;
    }
    if close {
        if let Some(r) = s.code.find.hits.get(s.code.find.current).cloned() {
            s.code.found = Some(r);
        } else {
            s.code.focus_code = true;
        }
        close_find(s);
    }
}

/// The name at byte `b` of `text` (the character after `b`, else the one
/// before), or that one character when it is not part of a name.
fn word_at(text: &str, b: usize) -> std::ops::Range<usize> {
    let name = |c: char| c.is_alphanumeric() || c == '_';
    let after = text[b..].chars().next();
    let before = text[..b].chars().next_back();
    let at = match (after, before) {
        (Some(c), _) if name(c) => b,
        (_, Some(c)) if name(c) => b - c.len_utf8(),
        (Some(c), _) => return b..b + c.len_utf8(),
        _ => return b..b,
    };
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| name(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|(_, c)| !name(*c))
        .map_or(text.len(), |(i, _)| at + i);
    start..end
}

/// A double-click held and dragged selects whole words: from the second
/// press, while the button stays down, the selection runs from the clicked
/// word to the word under the pointer, either way. A second press is one egui's
/// own double-click options would count, as the text edit's word select does.
pub(super) fn drag_words(ui: &egui::Ui, s: &mut Scripts, out: &egui::text_edit::TextEditOutput) {
    let (delay, dist) = ui.ctx().options(|o| {
        (
            o.input_options.max_double_click_delay,
            o.input_options.max_click_dist,
        )
    });
    let (pressed, down, pos, now) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            i.time,
        )
    });
    let byte_at = |p: egui::Pos2| {
        let c = out.galley.cursor_from_pos(p - out.galley_pos).index.0;
        crate::command::char_to_byte(&s.buffer, c)
    };
    if pressed
        && let Some(p) = pos
        && out.response.rect.contains(p)
    {
        let second = s
            .code
            .last_press
            .is_some_and(|(t, q)| now - t <= delay && q.distance(p) < dist);
        s.code.last_press = Some((now, p));
        s.code.word_drag = second.then(|| word_at(&s.buffer, byte_at(p)));
    }
    if !down {
        s.code.word_drag = None;
        return;
    }
    let (Some(first), Some(p)) = (s.code.word_drag.clone(), pos) else {
        return;
    };
    // An undo or an outside write while the button is held leaves the word's
    // offsets from another text.
    if !s.buffer.is_char_boundary(first.start) || !s.buffer.is_char_boundary(first.end) {
        s.code.word_drag = None;
        return;
    }
    let here = word_at(&s.buffer, byte_at(p));
    let (anchor, caret) = match here.start < first.start {
        true => (first.end, here.start),
        false => (first.start, here.end.max(first.end)),
    };
    let chars = |b: usize| egui::text::CCursor::new(s.buffer[..b].chars().count());
    let mut state = out.state.clone();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            chars(anchor),
            chars(caret),
        )));
    state.store(ui.ctx(), out.response.id);
}

/// Every place `needle` stands in `text`, ignoring ASCII case, not overlapping.
fn find_matches(text: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    let (hay, n) = (text.as_bytes(), needle.as_bytes());
    let mut out = Vec::new();
    let mut i = 0;
    while i + n.len() <= hay.len() {
        if hay[i..i + n.len()].eq_ignore_ascii_case(n)
            && text.is_char_boundary(i)
            && text.is_char_boundary(i + n.len())
        {
            out.push(i..i + n.len());
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Find's matches over the laid-out code, as the canvas Find marks them: each
/// in the accent wash, the current one ringed; the current one scrolled into
/// view when find moved to it. Only the matches on the rows in view are laid
/// out, walked in order with one running character count, so a long script's
/// thousands of matches cost the screen's few each frame.
pub(super) fn paint_find_marks(
    ui: &mut egui::Ui,
    s: &mut Scripts,
    out: &egui::text_edit::TextEditOutput,
) {
    if s.code.find.text.is_none() {
        return;
    }
    let text = s.buffer.as_str();
    let fits = |r: &std::ops::Range<usize>| {
        r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end)
    };
    if std::mem::take(&mut s.code.find.reveal)
        && let Some(r) = s
            .code
            .find
            .hits
            .get(s.code.find.current)
            .filter(|r| fits(r))
    {
        let rect = crate::command::script_help::span_rect(out, text, r);
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    // The characters the rows in view hold, a line's slack each way.
    let clip = ui.clip_rect();
    let char_at = |x: f32, y: f32| {
        out.galley
            .cursor_from_pos(egui::vec2(x, y - out.galley_pos.y))
            .index
            .0
    };
    let first = char_at(0.0, clip.top() - ui::CODE_LINE_H);
    let last = char_at(f32::INFINITY, clip.bottom() + ui::CODE_LINE_H);
    let (from, to) = (
        crate::command::char_to_byte(text, first),
        crate::command::char_to_byte(text, last),
    );
    let lo = s.code.find.hits.partition_point(|r| r.end < from);
    let hi = s.code.find.hits.partition_point(|r| r.start <= to);
    let at = |c: usize| {
        out.galley
            .pos_from_cursor(egui::text::CCursor::new(c))
            .translate(out.galley_pos.to_vec2())
    };
    let (mut chars, mut byte) = (first, from);
    for (i, r) in s.code.find.hits.iter().enumerate().take(hi).skip(lo) {
        if r.start < byte || !fits(r) {
            continue;
        }
        chars += text[byte..r.start].chars().count();
        byte = r.start;
        let (a, b) = (at(chars), at(chars + text[r.clone()].chars().count()));
        // A match that wraps onto the next row is marked on its first.
        let rect = match (a.center().y - b.center().y).abs() < 1.0 {
            true => a.union(b),
            false => a,
        };
        let current = i == s.code.find.current;
        let stroke = match current {
            true => egui::Stroke::new(1.5, color::accent()),
            false => egui::Stroke::NONE,
        };
        ui.painter().rect(
            rect,
            2.0,
            color::accent().gamma_multiply_u8(77),
            stroke,
            egui::StrokeKind::Outside,
        );
    }
}

/// Find's area and its field.
pub(super) const FIND_ID: &str = "script-find";
pub(super) const FIND_FIELD: &str = "script-find-field";

/// Close find, its next search starting from the top again.
pub(super) fn close_find(s: &mut Scripts) {
    s.code.find = Find::default();
}

/// The code pane's completion list's width.
const SUGGEST_W: f32 = 380.0;

/// The code pane's completion list: the bar's rows on a dropdown's ground,
/// hung [`ui::MENU_GAP`] under the word being completed, or over it when below
/// has no room; not drawn while that word is scrolled out of `code_view`.
/// Answers the row clicked and the row the pointer moved onto.
#[expect(
    clippy::too_many_arguments,
    reason = "the list reads the pane's laid-out text, the window's id and the document; \
              bundling them would only move the list"
)]
pub(super) fn suggest_list(
    ctx: &egui::Context,
    window: egui::Id,
    offer: &Offer,
    out: &egui::text_edit::TextEditOutput,
    text: &str,
    code_view: egui::Rect,
    lit: usize,
    doc: &mastik_core::Document,
) -> (Option<usize>, Option<usize>) {
    let c = &offer.completion;
    let start = text.get(..c.replace.start).map_or(0, |t| t.chars().count());
    let word = out
        .galley
        .pos_from_cursor(egui::text::CCursor::new(start))
        .translate(out.galley_pos.to_vec2());
    if !code_view.intersects(word) {
        return (None, None);
    }
    let frame = ui::menu_frame(crate::ui::card_row::PAD);
    let inner = egui::vec2(SUGGEST_W, crate::command::completion_height(&c.rows));
    let size = inner + frame.total_margin().sum();
    let at = ui::dropdown_place(ctx, word, size, ui::PopupGap::Menu);
    egui::Area::new(window.with("suggest"))
        .order(egui::Order::Foreground)
        .constrain(false)
        .fixed_pos(at)
        .show(ctx, |ui| {
            frame
                .show(ui, |ui| {
                    ui.set_width(inner.x);
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, crate::ui::card_row::ROW_GAP);
                    let layer_of = |i: usize| {
                        offer
                            .layers
                            .get(i)
                            .copied()
                            .flatten()
                            .and_then(|id| doc.get(id))
                    };
                    crate::command::completion_rows(ui, &c.rows, lit, layer_of)
                })
                .inner
        })
        .inner
}
