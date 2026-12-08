//! The text session on the canvas: opening it on a new or existing text node,
//! the Text tool's click on an outline, the session's keyboard and pointer
//! input, its clipboard and spelling rows, restyling mid-session, and closing it.

use super::*;

impl MastikApp {
    /// Open the editor on a text node that has **just been created** — the Text
    /// tool's committed drag, and [`Self::begin_text`]'s second half. The original
    /// is empty, or closing would commit a second undo step; the parts come off
    /// the node, so the drag's `Fixed` sizing is measured.
    pub(super) fn open_text_session(&mut self, id: NodeId) {
        let Some(parts) = self
            .session
            .doc
            .get(id)
            .map(|n| n.kind())
            .and_then(TextParts::of)
        else {
            return;
        };
        self.text = Some(TextSession {
            id,
            editor: TextEdit::new("", parts),
            original: (String::new(), CharSpans::default(), ParaSpans::default()),
            created: true,
            blink: Default::default(),
        });
        self.mode = Mode::TextInsert;
        self.session.info("Type to edit · Esc to finish");
    }

    /// Create an empty **auto-width** text node and enter insert mode — the Text
    /// tool's *click*. Node creation is its own undo step (§9.3). The drag goes
    /// through `create_text` + [`Self::open_text_session`] with `Fixed` sizing.
    pub(super) fn begin_text(&mut self, world: Point) {
        let (parent, parent_world) = self.draw_target(world);
        let local = parent_world.inverse() * world;
        let id = self.session.ids.mint();
        let index = self.child_count(parent);
        let parts = self.new_text_parts();
        let tx = Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Text {
                content: String::new(),
                style: Box::new(parts.style.clone()),
                spans: parts.spans.clone(),
                para_spans: parts.para_spans.clone(),
                paragraph: parts.paragraph.clone(),
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate(local.to_vec2())),
            name: None,
        }]);
        self.session.name_step("Add text", icon::TEXT_T);
        if self.session.commit(tx) {
            self.session.selection.set_one(id);
            self.open_text_session(id);
        }
    }

    /// Turn the shape under the pointer into a rail and start typing along it —
    /// the Text tool's click on an outline. It consumes the layer, so the status
    /// line says so; one transaction, one undo step.
    pub(super) fn begin_text_on_path(&mut self, path: NodeId, world: Point) {
        let parts = self.new_text_parts();
        match build::text_on_new_path(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            path,
            &parts,
            world,
        ) {
            Ok((tx, id)) => {
                self.session.name_step("Add text", icon::TEXT_T);
                if self.session.commit(tx) {
                    self.session.selection.set_one(id);
                    self.open_text_session(id);
                    self.session
                        .info("Type along the path; the shape became the rail — Ctrl+Z to undo");
                }
            }
            Err(e) => self.session.fail(format!("Cannot set on path: {e}")),
        }
    }

    /// Enter insert mode for an existing text node, placing the caret at the
    /// clicked point, or selecting the whole string when there was no click
    /// (`Enter` means "retype this").
    pub(crate) fn begin_edit_text(&mut self, id: Option<NodeId>, world: Option<Point>) {
        let Some(id) = id else {
            self.session.selection.clear();
            return;
        };
        // A lock refuses, its group's included; the menu row and `Enter` both arrive here.
        if mastik_core::is_effectively_locked(&self.session.doc, id) {
            self.session
                .info("This layer is locked — unlock it to edit the text");
            return;
        }
        let doc = &self.session.doc;
        let text = mastik_core::variant::PropKind::Text;
        if let Some(why) = crate::panels::variants::filled_layer(doc, id, text) {
            self.session.selection.set_one(id);
            self.session.info(why);
            return;
        }
        // The text as drawn, bound values resolved (`keep_text_bindings`).
        let Some(kind) = self.session.doc.resolved_kind(id) else {
            return;
        };
        let kind = &*kind;
        let Some(parts) = TextParts::of(kind) else {
            return;
        };
        let Some(content) = TextRef::of(kind).map(|r| r.content.to_owned()) else {
            return;
        };
        let original = (
            content.clone(),
            parts.spans.clone(),
            parts.para_spans.clone(),
        );
        let defaults = self.span_defaults(id, &parts);
        let mut editor = TextEdit::new(content, parts);
        if let Some((style, paragraph)) = defaults {
            editor.keep_spans_against(style, paragraph);
        }
        match world.and_then(|w| self.text_local(id, w)) {
            Some(local) => editor.click(local),
            None => editor.select_all(),
        }
        self.session.selection.set_one(id);
        self.text = Some(TextSession {
            id,
            editor,
            original,
            created: false,
            blink: Default::default(),
        });
        self.mode = Mode::TextInsert;
        // The text takes the keys the bar held: a double-click under the open bar
        // hands the keyboard to the canvas, so the bar closes.
        if self.command_bar.take().is_some() {
            self.end_bar_session();
        }
        self.session.info("Editing text · Esc to finish");
    }

    /// What `id`'s span lists are kept against while it is edited, when a binding
    /// makes that differ from the drawn `parts` (`variable::span_defaults`).
    fn span_defaults(
        &self,
        id: NodeId,
        parts: &TextParts,
    ) -> Option<(mastik_core::TextStyle, mastik_core::ParagraphStyle)> {
        let vars = self.session.doc.get(id)?.text_vars();
        vars.iter()
            .any(Option::is_some)
            .then(|| mastik_core::variable::span_defaults(vars, &parts.style, &parts.paragraph))
    }

    /// Map a world point into a text node's local space.
    fn text_local(&self, id: NodeId, world: Point) -> Option<Point> {
        Some(self.session.preview_world_transform(id)?.inverse() * world)
    }

    /// The text layer under `world`, for the Text tool's click and hover outline.
    /// `pick_leaf` filtered to text: a text node behind a rectangle is covered.
    pub(super) fn text_layer_at(&self, world: Point) -> Option<NodeId> {
        let id = self.pick_leaf(world)?;
        matches!(
            self.session.display_node(id).map(|n| n.kind()),
            Some(NodeKind::Text { .. })
        )
        .then_some(id)
    }

    /// The layer whose **outline** is under `world`, for the Text tool's *type
    /// along this path* affordance and *Blend shapes*' path pick. Unlike
    /// [`Self::pick_leaf`] it measures distance to the outline, so an unfilled
    /// circle counts; nearest wins. Which
    /// kinds qualify is `mastik_core::query::outline_at`'s rule; the tolerance is
    /// `PEN_PICK_PX`.
    pub(crate) fn rail_at(&self, world: Point) -> Option<NodeId> {
        mastik_core::query::outline_at(
            &self.session.resolved,
            &self.session.doc,
            self.session.page,
            world,
            f64::from(PEN_PICK_PX) / self.points_per_world(),
        )
    }

    /// Whether `screen` is inside the box of the text node being edited — the
    /// I-beam's question and `text_mode_input`'s test for whether a click ends the
    /// session. Against the local box, so a rotated layer answers for its own rectangle.
    pub(super) fn over_edited_text(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            return false;
        };
        let world = self.to_world(screen, rect, ppp);
        let Some(local) = self.text_local(id, world) else {
            return false;
        };
        self.session
            .preview_local_box(id)
            .is_some_and(|b| b.contains(local))
    }

    pub(super) fn text_mode_input(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            self.mode = Mode::Normal;
            return;
        };

        // A click inside the node moves the caret; outside, the session ends.
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            if !self.over_edited_text(p, rect, ppp) {
                self.finish_text_edit();
                return;
            }
            if let Some(local) = self.text_local(id, world)
                && let Some(s) = self.text.as_mut()
            {
                if crate::ui::double_clicked(ui, resp) {
                    s.editor.select_word_at(local);
                } else {
                    s.editor.click(local);
                }
            }
        }

        // The middle button pans and only the primary selects; not Space, a character here.
        if resp.drag_started_by(egui::PointerButton::Middle) || self.right_pan(resp) {
            self.drag = Drag::Pan;
        } else if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos()
        {
            let world = self.to_world(p, rect, ppp);
            if let Some(local) = self.text_local(id, world)
                && let Some(s) = self.text.as_mut()
            {
                s.editor.click(local);
            }
            self.drag = Drag::TextSelect;
        }
        if resp.dragged() {
            match self.drag {
                Drag::Pan => self.pan_by_drag(ui, resp),
                Drag::TextSelect => {
                    if let Some(p) = resp.interact_pointer_pos() {
                        let world = self.to_world(p, rect, ppp);
                        if let Some(local) = self.text_local(id, world)
                            && let Some(s) = self.text.as_mut()
                        {
                            s.editor.drag_to(local);
                        }
                    }
                }
                _ => {}
            }
        }
        if resp.drag_stopped() {
            self.drag = Drag::None;
        }

        // Nothing typed into a panel or under a modal reaches the text.
        // `egui_wants_keyboard_input` over-approximates (any focus), as
        // `input::resolve` does; a modal holds the keyboard even when a click on
        // its body has taken the focus away.
        let events = if ui.ctx().egui_wants_keyboard_input() || self.modal_is_up() {
            Vec::new()
        } else {
            ui.input(|i| i.events.clone())
        };
        // Clipboard events carry no modifiers, so the frame's are read: `!alt`
        // because `AltGr+C` arrives as `Event::Copy` (`docs/shortcuts.md` §L2),
        // `!shift` because `Ctrl+Shift+C` (centre paragraph) does too.
        let (alt, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
        let mut changed = false;
        let mut finish = false;
        // A cut or copy's text and toast; the clipboard write is deferred past the
        // loop, the removal is not.
        let mut copied: Option<(String, &'static str)> = None;
        for ev in events {
            let Some(s) = self.text.as_mut() else { break };
            match ev {
                egui::Event::Text(t) => {
                    s.editor.insert(&t);
                    changed = true;
                }
                egui::Event::Paste(t) if !alt => {
                    s.editor.insert(&t);
                    changed = true;
                }
                egui::Event::Copy if !alt && !shift => {
                    copied = non_empty(s.editor.selected_text()).map(|t| (t, "Copied text"))
                }
                egui::Event::Cut if !alt && !shift => {
                    if let Some(text) = s.editor.cut() {
                        copied = Some((text, "Cut"));
                        changed = true;
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let by_word = modifiers.ctrl || modifiers.mac_cmd;
                    match key {
                        egui::Key::Escape => finish = true,
                        egui::Key::Enter => {
                            s.editor.insert("\n");
                            changed = true;
                        }
                        egui::Key::Backspace => {
                            if by_word {
                                s.editor.delete_word_back();
                            } else {
                                s.editor.backspace();
                            }
                            changed = true;
                        }
                        egui::Key::Delete => {
                            s.editor.delete_forward();
                            changed = true;
                        }
                        // All four yield to `Alt` — see [`arrow_moves_caret`].
                        egui::Key::ArrowLeft if arrow_moves_caret(modifiers) => {
                            s.editor.move_left(modifiers.shift, by_word);
                        }
                        egui::Key::ArrowRight if arrow_moves_caret(modifiers) => {
                            s.editor.move_right(modifiers.shift, by_word);
                        }
                        egui::Key::ArrowUp if arrow_moves_caret(modifiers) => {
                            s.editor.move_up(modifiers.shift);
                        }
                        egui::Key::ArrowDown if arrow_moves_caret(modifiers) => {
                            s.editor.move_down(modifiers.shift);
                        }
                        egui::Key::Home => s.editor.move_line_start(modifiers.shift),
                        egui::Key::End => s.editor.move_line_end(modifiers.shift),
                        egui::Key::A if modifiers.command => s.editor.select_all(),
                        // `Tab`/`Shift`+`Tab` nest and un-nest list items, claimed even
                        // when nothing moves: `took_tab` in the app's `ui` hands focus
                        // back so egui's focus ring cannot deafen the session.
                        egui::Key::Tab if !modifiers.command && !modifiers.alt => {
                            let delta = if modifiers.shift { -1 } else { 1 };
                            changed |= s.editor.step_list_level(delta);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        if let Some((text, said)) = copied {
            self.put_text_on_clipboard(ui.ctx(), text, said);
        }
        if finish {
            self.finish_text_edit();
            return;
        }
        if changed {
            self.preview_session();
        }
        ui.ctx().request_repaint();
    }

    /// Copy the text session's selection — the menu's *Copy* row (§6.4).
    pub(crate) fn copy_text_selection(&mut self, ctx: &egui::Context) {
        let Some(text) = self
            .text
            .as_ref()
            .and_then(|s| non_empty(s.editor.selected_text()))
        else {
            return;
        };
        self.put_text_on_clipboard(ctx, text, "Copied text");
    }

    /// Cut the text session's selection — the menu's *Cut* row (§6.4).
    pub(crate) fn cut_text_selection(&mut self, ctx: &egui::Context) {
        let Some(text) = self.text.as_mut().and_then(|s| s.editor.cut()) else {
            return;
        };
        self.put_text_on_clipboard(ctx, text, "Cut");
        self.preview_session();
    }

    /// Insert the system clipboard's text at the caret — the menu's *Paste* row
    /// (§6.4). Reads the clipboard directly, since a menu row gets no
    /// `Event::Paste`.
    pub(crate) fn paste_text_selection(&mut self) {
        let Some(text) = crate::app::system_clipboard_text() else {
            return;
        };
        let Some(s) = self.text.as_mut() else { return };
        s.editor.insert(&text);
        self.preview_session();
    }

    /// Select the whole buffer — the menu's *Select all* row (§6.4).
    pub(crate) fn select_all_text(&mut self) {
        if let Some(s) = self.text.as_mut() {
            s.editor.select_all();
        }
    }

    /// The misspelled word at world point `p` in the text session, with its
    /// suggestions — what the text menu opens with. `None` with spelling off.
    pub(crate) fn misspelling_at(&self, p: Point) -> Option<crate::spell::Misspelling> {
        if !self.prefs.spell_check {
            return None;
        }
        let s = self.text.as_ref()?;
        let world = self.session.preview_world_transform(s.id)?;
        let at = s.editor.index_at(world.inverse() * p);
        self.spell
            .misspelling_at(s.editor.content(), &s.editor.locale_runs(), at)
    }

    /// A spelling row of the text menu (§6.4): put suggestion `n` in place of the
    /// word `m` names, or add that word to the user's dictionary.
    pub(crate) fn spelling_row(&mut self, item: crate::menu::Item, m: crate::spell::Misspelling) {
        match item {
            crate::menu::Item::Suggestion(n) => {
                let Some(with) = m.suggestions.get(usize::from(n)) else {
                    return;
                };
                let Some(s) = self.text.as_mut() else { return };
                if s.editor.content().get(m.range.clone()) != Some(m.word.as_str()) {
                    return;
                }
                s.editor.select_range(m.range);
                s.editor.insert(with);
                self.preview_session();
            }
            crate::menu::Item::AddToDictionary => {
                self.spell.add(m.tag, &m.word);
                self.session
                    .info(format!("Added “{}” to the dictionary", m.word));
            }
            _ => {}
        }
    }

    /// Put copied or cut text on the **system** clipboard, and drop both in-app
    /// payloads, or a later `Ctrl+V` would paste layers the OS clipboard no
    /// longer describes.
    fn put_text_on_clipboard(&mut self, ctx: &egui::Context, text: String, said: &str) {
        ctx.copy_text(text);
        self.clipboard = None;
        self.guide_clipboard = None;
        self.session.info(said);
    }

    /// Close the editing session: one `SetText` for the whole session (§9.3),
    /// or remove the node if it was created and left empty.
    pub(crate) fn finish_text_edit(&mut self) {
        let Some(session) = self.text.take() else {
            return;
        };
        self.mode = Mode::Normal;
        self.session.clear_preview();

        if session.editor.content().is_empty() && session.created {
            // `created`, not an empty `original`: a pre-existing node can be empty.
            self.session.commit_aside(
                Transaction(vec![Operation::DeleteNode { id: session.id }]),
                "Delete",
                icon::TRASH,
            );
            self.session.selection.clear();
            self.session.info("Removed empty text");
            return;
        }
        // Only on success, so a refused commit keeps its own message.
        if session.changed()
            && self.session.commit_aside(
                Transaction(vec![Operation::SetText {
                    id: session.id,
                    content: session.editor.content().to_string(),
                    spans: session.editor.spans().clone(),
                    para_spans: session.editor.para_spans().clone(),
                }]),
                "Edit text",
                icon::TEXT_T,
            )
        {
            self.session.info("Text updated");
        }
    }

    /// Re-open the live editor against a changed style, so restyling from the
    /// inspector mid-session does not strand the caret. The editor's own spans win
    /// (they may hold uncommitted styling); for a write that clears spans use
    /// [`Self::text_session_restyled_after`].
    pub(crate) fn text_session_restyled(&mut self) {
        self.restyle_session(None, None);
    }

    /// [`Self::text_session_restyled`] for a commit that carries span lists. Per
    /// scope, a `SetTextSpans` in the transaction installs that op's list (keyed
    /// to the editor's bytes); a scope it does not mention keeps the editor's.
    pub(crate) fn text_session_restyled_after(&mut self, tx: &Transaction) {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            return;
        };
        let (spans, para_spans) = stated_spans(tx, id);
        self.restyle_session(spans, para_spans);
        // The commit cleared the gesture preview; safe only after a commit.
        self.preview_session();
    }

    /// [`Self::text_session_restyled`] with the two span lists **given** — how a
    /// cancelled field scrub gets its old values back, since a scrub over a
    /// session writes into the editor, not a preview (§9.3).
    pub(crate) fn restyle_session_with(&mut self, spans: CharSpans, para_spans: ParaSpans) {
        self.restyle_session(Some(spans), Some(para_spans));
        self.preview_session();
    }

    /// Re-open the live editor against the document's style, each span list from
    /// the argument where given, else from the editor: the body behind the three
    /// entry points above. The canvas refresh is the caller's: `valve_paragraph`
    /// reaches this mid-drag, where re-previewing would overwrite the preview.
    fn restyle_session(&mut self, spans: Option<CharSpans>, para_spans: Option<ParaSpans>) {
        let Some(id) = self.text.as_ref().map(|s| s.id) else {
            return;
        };
        // As drawn, bound values resolved, as `begin_edit_text` opened it.
        let Some(kind) = self.session.doc.resolved_kind(id) else {
            return;
        };
        let kind = &*kind;
        let Some(parts) = TextParts::of(kind) else {
            return;
        };
        let stored = match kind {
            NodeKind::Text {
                content,
                spans,
                para_spans,
                ..
            } => (content.clone(), spans.clone(), para_spans.clone()),
            _ => return,
        };
        let defaults = self.span_defaults(id, &parts);
        if let Some(s) = self.text.as_mut() {
            let spans = spans.unwrap_or_else(|| s.editor.spans().clone());
            let para_spans = para_spans.unwrap_or_else(|| s.editor.para_spans().clone());
            s.editor.restyle(TextParts {
                spans,
                para_spans,
                ..parts
            });
            if let Some((style, paragraph)) = defaults {
                s.editor.keep_spans_against(style, paragraph);
            }
            // The base moves with the document's content, not the editor's (which
            // may hold uncommitted text), or `changed()` answers yes after any
            // outside write.
            s.original = stored;
        }
    }

    /// Put the live session's own state on the canvas — the `SetText` every
    /// session-scoped write ends with.
    pub(crate) fn preview_session(&mut self) {
        let Some(s) = self.text.as_ref() else {
            return;
        };
        let tx = Transaction(vec![Operation::SetText {
            id: s.id,
            content: s.editor.content().to_string(),
            spans: s.editor.spans().clone(),
            para_spans: s.editor.para_spans().clone(),
        }]);
        // The session's own layout: no second shaping per keystroke.
        let shaped = Some((s.id, s.editor.text_layout()));
        self.session.set_session_preview(&tx, shaped);
    }
}
