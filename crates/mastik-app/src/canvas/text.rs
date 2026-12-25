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
        self.doc_now.text = Some(TextSession {
            id,
            editor: TextEdit::new("", parts),
            original: (String::new(), CharSpans::default(), ParaSpans::default()),
            created: true,
            blink: Default::default(),
        });
        self.doc_now.mode = Mode::TextInsert;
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
        // A live session is committed first, the same text's included: a door that
        // opens another (a Find row, the menu's *Edit text*) is an exit from it.
        self.finish_text_first();
        // A lock refuses, its group's included; the menu row and `Enter` both arrive here.
        if mastik_core::query::is_effectively_locked(&self.session.doc, id) {
            self.session
                .info("This layer is locked — unlock it to edit the text");
            return;
        }
        let doc = &self.session.doc;
        // A list's copy is made again at the next regeneration, so the edit would be lost.
        if mastik_core::list::copy_owner(doc, id).is_some() {
            self.session.info(mastik_core::list::COPY_WORDS);
            return;
        }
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
        self.doc_now.text = Some(TextSession {
            id,
            editor,
            original,
            created: false,
            blink: Default::default(),
        });
        self.doc_now.mode = Mode::TextInsert;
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
        let Some(id) = self.doc_now.text.as_ref().map(|s| s.id) else {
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
        let Some(id) = self.doc_now.text.as_ref().map(|s| s.id) else {
            self.doc_now.mode = Mode::Normal;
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
                && let Some(s) = self.doc_now.text.as_mut()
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
            self.doc_now.drag = Drag::Pan;
        } else if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = resp.interact_pointer_pos()
        {
            // egui calls a press a drag only once the pointer has left it, some
            // letters along in small text.
            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
            let world = self.to_world(press, rect, ppp);
            if let Some(local) = self.text_local(id, world)
                && let Some(s) = self.doc_now.text.as_mut()
            {
                s.editor.click(local);
            }
            self.doc_now.drag = Drag::TextSelect;
        }
        if resp.dragged() {
            match self.doc_now.drag {
                Drag::Pan => self.pan_by_drag(ui, resp),
                Drag::TextSelect => {
                    if let Some(p) = resp.interact_pointer_pos() {
                        let world = self.to_world(p, rect, ppp);
                        if let Some(local) = self.text_local(id, world)
                            && let Some(s) = self.doc_now.text.as_mut()
                        {
                            s.editor.drag_to(local);
                        }
                    }
                }
                _ => {}
            }
        }
        if resp.drag_stopped() {
            self.doc_now.drag = Drag::None;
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
        // because `AltGr+C` arrives as `Event::Copy` (`docs/shortcuts.md` §L2).
        // Copy keeps `!shift` so `Ctrl+Shift+C` (centre paragraph) can never copy;
        // Cut takes Shift, since Windows' `Shift+Delete` arrives as `Event::Cut`.
        let (alt, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
        let mut changed = false;
        let mut finish = false;
        // A cut or copy's text and toast; the clipboard write is deferred past the
        // loop, the removal is not.
        let mut copied: Option<(String, &'static str)> = None;
        for ev in events {
            let Some(s) = self.doc_now.text.as_mut() else {
                break;
            };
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
                egui::Event::Cut if !alt => {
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
            .doc_now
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
        let Some(text) = self.doc_now.text.as_mut().and_then(|s| s.editor.cut()) else {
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
        let Some(s) = self.doc_now.text.as_mut() else {
            return;
        };
        s.editor.insert(&text);
        self.preview_session();
    }

    /// Select the whole buffer — the menu's *Select all* row (§6.4).
    pub(crate) fn select_all_text(&mut self) {
        if let Some(s) = self.doc_now.text.as_mut() {
            s.editor.select_all();
        }
    }

    /// The misspelled word at world point `p` in the text session, with its
    /// suggestions — what the text menu opens with. `None` with spelling off.
    pub(crate) fn misspelling_at(&self, p: Point) -> Option<crate::spell::Misspelling> {
        if !self.prefs.spell_check {
            return None;
        }
        let s = self.doc_now.text.as_ref()?;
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
                let Some(s) = self.doc_now.text.as_mut() else {
                    return;
                };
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
        self.clipboard.layers = None;
        self.clipboard.guides = None;
        self.session.info(said);
    }

    /// Close the editing session: one `SetText` for the whole session (§9.3),
    /// or remove the node if it was created and left empty.
    pub(crate) fn finish_text_edit(&mut self) {
        let Some(session) = self.doc_now.text.take() else {
            return;
        };
        self.doc_now.mode = Mode::Normal;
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
        let Some(id) = self.doc_now.text.as_ref().map(|s| s.id) else {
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
        let Some(id) = self.doc_now.text.as_ref().map(|s| s.id) else {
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
        if let Some(s) = self.doc_now.text.as_mut() {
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
        let Some(s) = self.doc_now.text.as_ref() else {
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

#[cfg(test)]
mod empty_text_session_tests {
    //! Which text nodes an empty close removes: only a node the session created,
    //! not any node whose original content was already empty.

    use super::*;

    fn text_kind() -> NodeKind {
        let parts = mastik_core::TextParts::default();
        NodeKind::Text {
            content: "hello".into(),
            style: Box::new(parts.style.clone()),
            spans: parts.spans.clone(),
            para_spans: parts.para_spans.clone(),
            paragraph: parts.paragraph.clone(),
            block: parts.block,
            sizing: parts.sizing,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        }
    }

    fn app_with_a_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x7E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: text_kind(),
            transform: None,
            name: None,
        }]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    fn content_of(app: &MastikApp, id: NodeId) -> Option<String> {
        let NodeKind::Text { content, .. } = app.session.doc.get(id)?.kind() else {
            return None;
        };
        Some(content.clone())
    }

    /// A layer emptied in an earlier session survives an open-and-close with nothing
    /// typed; a node created by the session and left empty is still removed (the control).
    /// flip: `session.created` back to `session.original.0.is_empty()` → fails at "the layer survives a second session that typed nothing".
    #[test]
    fn a_layer_emptied_in_an_earlier_session_is_not_deleted_by_opening_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_text(&ctx);

        app.begin_edit_text(Some(id), None);
        {
            let s = app.doc_now.text.as_mut().expect("a session");
            s.editor.select_all();
            s.editor.backspace();
        }
        app.finish_text_edit();
        assert_eq!(
            content_of(&app, id).as_deref(),
            Some(""),
            "session 1: emptying a layer leaves it in the document"
        );
        let depth = app.session.history.undo_depth();
        assert!(depth >= 1, "session 1: and it is an edit, not a no-op");

        app.begin_edit_text(Some(id), None);
        app.finish_text_edit();
        assert_eq!(
            content_of(&app, id).as_deref(),
            Some(""),
            "the layer survives a second session that typed nothing"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "and no undo step is spent"
        );

        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0x7F);
        let root = ids.mint();
        app.session.adopt_document(Document::new(root), None);
        app.session.ids = ids;
        app.tool = Tool::Text;
        app.begin_text(Point::new(10.0, 10.0));
        let made = app
            .doc_now
            .text
            .as_ref()
            .expect("a session on a new node")
            .id;
        assert!(
            app.doc_now.text.as_ref().is_some_and(|s| s.created),
            "control fixture: the Text tool's click creates the node it opens"
        );
        app.finish_text_edit();
        assert!(
            app.session.doc.get(made).is_none(),
            "control: a node created and left empty is still removed"
        );
    }

    /// The Text tool's click starts a layer in the Settings default font, and in
    /// Inter once that font is known to be missing.
    /// flip: `begin_text` back on `FontService::default_text_parts` → fails at "in
    /// the default font".
    #[test]
    fn a_new_text_layer_starts_in_the_default_font() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0x7E);
        let root = ids.mint();
        app.session.adopt_document(Document::new(root), None);
        app.session.ids = ids;
        app.prefs.default_font = "Gone Sans".into();
        app.tool = Tool::Text;
        let family_of = |app: &MastikApp, id| match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { style, .. }) => style.font_family.clone(),
            _ => panic!("not a text node"),
        };

        app.begin_text(Point::new(10.0, 10.0));
        let made = app
            .doc_now
            .text
            .as_ref()
            .expect("a session on a new node")
            .id;
        // Pending: the inert service's sources have not landed.
        assert_eq!(family_of(&app, made), "Gone Sans", "in the default font");
        app.finish_text_edit();

        app.fonts.settle_for_test();
        app.begin_text(Point::new(40.0, 40.0));
        let made = app
            .doc_now
            .text
            .as_ref()
            .expect("a session on a new node")
            .id;
        assert_eq!(
            family_of(&app, made),
            "Inter",
            "a default font nothing lists falls back to Inter"
        );
    }
}

#[cfg(test)]
mod rotated_click_away_tests {
    //! A click ending a text session on a rotated node: `text_mode_input` tests the node's
    //! own local rectangle, as the I-beam does, not its upright world bounds.

    use super::*;
    use crate::app::MastikApp;

    /// A `"Hello world"` text node under the root, rotated by `deg` about its own
    /// origin, with a live session open on it.
    fn app_with_rotated_text(ctx: &egui::Context, deg: f64) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(23);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "Hello world".into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::rotate(deg.to_radians())),
            name: None,
        }]))
        .expect("the fixture's text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.begin_edit_text(Some(id), None);
        assert!(app.doc_now.text.is_some(), "the fixture: a session is live");
        (app, id)
    }

    /// The screen rect and scale every sweep below reads through.
    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const PPP: f32 = 1.0;

    /// The `preview_world_bounds` box and `over_edited_text` disagree under rotation and
    /// agree upright (the control against a predicate that is never true).
    #[test]
    fn the_world_box_and_the_local_box_disagree_only_when_the_node_is_rotated() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let count = |deg: f64| {
            let (app, id) = app_with_rotated_text(&ctx, deg);
            let aabb = app
                .session
                .preview_world_bounds(id)
                .expect("the node has a world box");
            let (mut disagree, mut inside_only, mut ibeam_only) = (0, 0, 0);
            for i in 0..120 {
                for j in 0..120 {
                    let w = Point::new(
                        aabb.x0 + aabb.width() * f64::from(i) / 119.0,
                        aabb.y0 + aabb.height() * f64::from(j) / 119.0,
                    );
                    let p = app.to_screen(w, RECT, PPP);
                    let old = aabb.contains(app.to_world(p, RECT, PPP));
                    let now = app.over_edited_text(p, RECT, PPP);
                    if old != now {
                        disagree += 1;
                        if old {
                            inside_only += 1;
                        } else {
                            ibeam_only += 1;
                        }
                    }
                }
            }
            (disagree, inside_only, ibeam_only)
        };

        let (upright, _, _) = count(0.0);
        assert_eq!(
            upright, 0,
            "upright, the two boxes are the same box and nothing may disagree"
        );

        let (rotated, click_only, ibeam_only) = count(45.0);
        assert!(
            rotated > 1000,
            "at 45° the world box strictly contains the local one, so a large \
             minority of the sweep must disagree: {rotated} of 14400"
        );
        assert_eq!(
            ibeam_only, 0,
            "and every disagreement is the same way round — the click said inside \
             where the cursor said outside, never the reverse"
        );
        assert_eq!(click_only, rotated, "which is the same statement, counted");
    }

    /// A click in the corner between the two boxes ends the session, driven through
    /// `canvas_ui`; a click in the middle of the letters is the control.
    #[test]
    fn a_click_between_the_two_boxes_ends_the_session() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let (mut app, id) = app_with_rotated_text(&ctx, 45.0);
        frame(&ctx, &mut app, Vec::new());
        let rect = app.canvas_rect;
        assert!(rect.width() > 1.0, "the fixture: the canvas was laid out");

        let aabb = app
            .session
            .preview_world_bounds(id)
            .expect("the node has a world box");
        app.session.camera.center = aabb.center();

        let corner = Point::new(
            aabb.x0 + aabb.width() * 0.02,
            aabb.y0 + aabb.height() * 0.02,
        );
        assert!(aabb.contains(corner), "the fixture: inside the upright box");
        let at = app.to_screen(corner, rect, PPP);
        assert!(
            rect.contains(at),
            "the fixture: and the point is on the canvas, or no click is delivered \
             at all and the control below cannot say so"
        );
        assert!(
            !app.over_edited_text(at, rect, PPP),
            "the fixture: and outside the letters, so the pointer is not an I-beam"
        );

        let middle = app.to_screen(aabb.center(), rect, PPP);
        click(&ctx, &mut app, middle);
        assert!(
            app.doc_now.text.is_some(),
            "the control: a click inside the letters keeps the session"
        );

        click(&ctx, &mut app, at);
        assert!(
            app.doc_now.text.is_none(),
            "a click outside the letters ends the session"
        );
    }

    /// One frame of the whole canvas, with `events` delivered to it.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                events,
                ..Default::default()
            },
            |ui| {
                app.canvas_ui(ui);
            },
        );
    }

    /// Press and release the primary button at `at`, across the separate frames egui needs.
    fn click(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) {
        let button = |pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        frame(ctx, app, vec![button(true)]);
        frame(ctx, app, vec![button(false)]);
        frame(ctx, app, Vec::new());
    }
}

#[cfg(test)]
mod session_rebase_tests {
    //! One editing session is one undo step, even when something outside it writes to the
    //! node: `TextSession::original` is re-based with the editor.

    use super::*;
    use crate::app::MastikApp;

    /// A headless app holding one text node reading `"hello"`, selected.
    fn app_with_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x7E5);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "hello".into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("the fixture's text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    /// The Type panel's character write as `char_attrs_tx` builds it, committed and handed
    /// to `text_session_restyled_after`.
    fn panel_sets_a_character_size(app: &mut MastikApp, id: NodeId, range: std::ops::Range<usize>) {
        let style = match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { style, .. }) => (**style).clone(),
            _ => panic!("the fixture is a text node"),
        };
        let mut spans = CharSpans::default();
        // 40, not the default 24: `Spans::set` stores nothing for a default value and the commit is absorbed.
        spans.set(range, mastik_core::CharAttr::Size(40.0), &style);
        let tx = Transaction(vec![
            Operation::SetTextStyle {
                id,
                style,
                spans: None,
            },
            Operation::SetTextSpans { id, spans },
        ]);
        assert!(
            app.session.commit(tx.clone()),
            "the fixture: the panel's own commit must land"
        );
        app.text_session_restyled_after(&tx);
    }

    /// A styling click under a live session is one undo step, not two; the undo-depth
    /// assertion is a control (the `changes_nothing` guard refuses the duplicate commit).
    /// flip: remove `s.original = stored;` → fails at "the session told the user it had updated something it had not".
    #[test]
    fn a_styling_click_under_a_live_session_is_one_undo_step() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_text(&ctx);
        app.begin_edit_text(Some(id), None);
        let opened = app
            .doc_now
            .text
            .as_ref()
            .expect("the session is live")
            .original
            .clone();
        assert!(
            !app.doc_now.text.as_ref().unwrap().changed(),
            "the control: a session that has just opened has changed nothing"
        );

        let depth0 = app.session.history.undo_depth();
        panel_sets_a_character_size(&mut app, id, 0..2);
        let depth1 = app.session.history.undo_depth();
        assert_eq!(
            depth1,
            depth0 + 1,
            "the fixture: the panel's write must be an undo step of its own"
        );
        let stored_spans = match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { spans, .. }) => spans.clone(),
            _ => panic!("the fixture is a text node"),
        };
        assert_ne!(
            stored_spans, opened.1,
            "the fixture: the panel must have written spans the session did not \
             open with, or `changed()` answers no for the wrong reason"
        );

        let changed = app.doc_now.text.as_ref().unwrap().changed();
        app.finish_text_edit();

        assert_ne!(
            app.session.status().text,
            "Text updated",
            "the session told the user it had updated something it had not"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth1,
            "the session committed a second step over the panel's"
        );
        assert!(!changed, "the session reported a change it did not make");
    }

    /// Typed text still commits after an outside restyle: re-basing `original` onto the
    /// editor would make `changed()` answer no and Escape would throw the text away.
    /// flip: re-base `original` onto the editor's fields → fails at "the typed text was thrown away".
    #[test]
    fn typed_text_survives_an_outside_restyle() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_text(&ctx);
        app.begin_edit_text(Some(id), None);
        app.doc_now
            .text
            .as_mut()
            .expect("the session is live")
            .editor
            .insert("goodbye");
        assert_eq!(
            app.doc_now.text.as_ref().unwrap().editor.content(),
            "goodbye",
            "the fixture: the session holds uncommitted content"
        );

        panel_sets_a_character_size(&mut app, id, 0..2);
        let changed = app.doc_now.text.as_ref().unwrap().changed();
        app.finish_text_edit();

        let content = match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { content, .. }) => content.clone(),
            _ => panic!("the text node survived"),
        };
        assert_eq!(content, "goodbye", "the typed text was thrown away");
        assert!(
            changed,
            "the session forgot it was holding uncommitted text"
        );
    }
}

#[cfg(test)]
mod session_preview_shape_tests {
    //! A keystroke shapes the edited node once; the preview reuses the editor's layout.
    //! Counted with `mastik_core::text::shapes()`.

    use super::*;
    use crate::app::MastikApp;

    /// A headless app with one text node open for editing, caret at the end.
    fn app_editing_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        app_editing_text_in(ctx, false)
    }

    /// `app_editing_text`, the text in a frame laid out as a flex row, its
    /// items centred, when `in_row`.
    fn app_editing_text_in(ctx: &egui::Context, in_row: bool) -> (MastikApp, NodeId) {
        use mastik_core::container::{AlignItems, Display, Flex, FlexDirection};
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xA4E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (id, row) = (ids.mint(), ids.mint());
        let parts = crate::fonts::FontService::default_text_parts();
        if in_row {
            doc.apply(&Transaction(vec![
                Operation::CreateNode {
                    id: row,
                    parent: root,
                    index: 0,
                    kind: NodeKind::Artboard {
                        size: mastik_core::kurbo::Size::new(400.0, 60.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                },
                Operation::SetDisplay {
                    id: row,
                    display: Some(Display::Flex(Flex {
                        direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        ..Default::default()
                    })),
                },
            ]))
            .expect("the fixture's row");
        }
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: if in_row { row } else { root },
            index: 0,
            kind: NodeKind::Text {
                content: "hello world".into(),
                style: Box::new(parts.style),
                spans: parts.spans,
                para_spans: parts.para_spans,
                paragraph: parts.paragraph,
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("the fixture's text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.begin_edit_text(Some(id), None);
        let editor = &mut app.doc_now.text.as_mut().expect("a live session").editor;
        editor.move_line_end(false);
        (app, id)
    }

    /// Typing one character shapes once and the preview shapes nothing; the editor's count
    /// and the preview's existence guard against a vacuous zero.
    /// flip: `preview_session` passes `None` for the layout → fails at "the preview re-shaped what the editor had just shaped".
    #[test]
    fn a_keystroke_shapes_the_node_once() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_text(&ctx);

        let at = mastik_core::text::shapes();
        app.doc_now
            .text
            .as_mut()
            .expect("a live session")
            .editor
            .insert("x");
        let by_the_editor = mastik_core::text::shapes() - at;
        assert_eq!(
            by_the_editor, 1,
            "the fixture: the keystroke itself must shape exactly once"
        );

        let at = mastik_core::text::shapes();
        app.preview_session();
        assert_eq!(
            mastik_core::text::shapes() - at,
            0,
            "the preview re-shaped what the editor had just shaped"
        );

        assert!(
            app.session.has_gesture_preview() || app.session.preview_text_layout(id).is_some(),
            "the fixture: a preview must actually have been built, or `0` is the \
             count of a build that did not happen"
        );
        let laid = app
            .session
            .preview_text_layout(id)
            .expect("the preview carries the session's layout");
        assert!(
            laid.size.width > 0.0,
            "and it is a real layout rather than an empty stand-in"
        );
    }

    /// A keystroke in a text a flex row lays out is measured by the preview's
    /// layout pass from the layout the preview already holds for its kind: only
    /// the slot's own sized kind, which the row places it at, is shaped (twice,
    /// measured and applied), where every measure once shaped it afresh.
    /// flip: `PreviewView::shaped_for` answering nothing → fails at "the row's
    /// measures re-shaped it" (12).
    #[test]
    fn a_keystroke_in_a_flex_row_is_measured_from_its_preview_layout() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_text_in(&ctx, true);
        app.doc_now
            .text
            .as_mut()
            .expect("a live session")
            .editor
            .insert("x");
        let at = mastik_core::text::shapes();
        app.preview_session();
        assert!(
            app.session.preview_text_layout(id).is_some(),
            "the fixture: a preview was built"
        );
        let shaped = mastik_core::text::shapes() - at;
        assert!(shaped <= 2, "the row's measures re-shaped it: {shaped}");
    }

    /// Control: a caller with no layout in hand still gets a shaped preview.
    #[test]
    fn a_preview_with_nothing_prepared_still_shapes() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_editing_text(&ctx);
        let tx = Transaction(vec![Operation::SetText {
            id,
            content: "hello world and then some".into(),
            spans: Default::default(),
            para_spans: Default::default(),
        }]);

        let at = mastik_core::text::shapes();
        app.session.set_session_preview(&tx, None);
        assert_eq!(
            mastik_core::text::shapes() - at,
            1,
            "the control: with nothing prepared the preview must shape it itself"
        );
    }
}

#[cfg(test)]
mod string_binding_session_tests {
    //! A text bound to a string variable, edited on the canvas: the session opens on the
    //! string drawn, closing it unedited keeps the binding, typing detaches it.

    use super::*;
    use mastik_core::{Cell, Mode, VarKind, Variable};

    /// A text holding *Hello*, its content bound to `copy/cta` (*Sign in*).
    fn app_with_bound_text(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (text, mode, var) = (ids.mint(), ids.mint_mode(), ids.mint_var());
        let parts = crate::fonts::FontService::default_text_parts();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: text,
                parent: root,
                index: 0,
                kind: NodeKind::Text {
                    content: "Hello".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: Some(Affine::translate((400.0, 400.0))),
                name: None,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "copy/cta".into(),
                    kind: VarKind::String,
                    cells: [(mode, Cell::String("Sign in".into()))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(text);
        app.canvas_px = (800, 600);
        let key = crate::panels::binding::FieldKey::Content { id: text };
        app.bind_field(key, var);
        assert_eq!(app.field_var(key), Some(var), "bound through the app");
        (app, text)
    }

    /// The session opens on the string drawn and leaves the binding alone if nothing is
    /// typed; typing detaches it to what was typed.
    /// flip: `begin_edit_text` reads the stored kind (`doc.get(id)`) → fails at "the editor holds the bound string".
    #[test]
    fn a_session_on_a_bound_text_edits_what_it_draws() {
        let ctx = crate::theme::test_context();
        let (mut app, text) = app_with_bound_text(&ctx);
        app.begin_edit_text(Some(text), None);
        assert_eq!(
            app.doc_now
                .text
                .as_ref()
                .map(|s| s.editor.content().to_string()),
            Some("Sign in".to_string()),
            "the editor holds the bound string"
        );
        app.finish_text_edit();
        assert!(
            app.session.doc.get(text).unwrap().text_vars()[0].is_some(),
            "closed unedited, still bound"
        );

        app.begin_edit_text(Some(text), None);
        if let Some(s) = app.doc_now.text.as_mut() {
            s.editor.select_all();
            s.editor.insert("Log in");
        }
        app.finish_text_edit();
        let n = app.session.doc.get(text).unwrap();
        let NodeKind::Text { content, .. } = n.kind() else {
            unreachable!()
        };
        assert_eq!(
            (content.as_str(), n.text_vars()[0]),
            ("Log in", None),
            "typing detaches the content to what was typed"
        );
    }
}

#[cfg(test)]
mod bound_default_span_tests {
    //! A run equal to a bound default's drawn value is a value of its own: the editor
    //! and the Type card keep span lists against the literal (`variable::span_defaults`).

    use super::*;
    use crate::app::MastikApp;
    use crate::panels::TypeSubject;
    use mastik_core::typography::{CharAttr, CharAttrKind};
    use mastik_core::{Cell, Document, IdSource, Mode, Operation, Transaction, VarKind, Variable};

    /// "foo bar" in a Dark frame, its size bound to a variable reading 16 in Light
    /// and 24 in Dark, and "foo" pinned to 24 by a run of its own.
    fn app_with_a_pinned_run(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, text) = (ids.mint(), ids.mint());
        let (light, dark, size) = (ids.mint_mode(), ids.mint_mode(), ids.mint_var());
        let parts = crate::fonts::FontService::default_text_parts();
        let mode = |id, name: &str| Mode {
            id,
            name: name.into(),
        };
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: mastik_core::kurbo::Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: text,
                parent: frame,
                index: 0,
                kind: NodeKind::Text {
                    content: "foo bar".into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(light, "Light"),
                index: 0,
                cells: vec![],
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(dark, "Dark"),
                index: 1,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: size,
                    name: "type/size".into(),
                    kind: VarKind::Number,
                    cells: [(light, Cell::Number(16.0)), (dark, Cell::Number(24.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetModes {
                id: frame,
                modes: vec![dark],
            },
        ]))
        .expect("the fixture");
        let mut vars = [None; 7];
        vars[mastik_core::variable::TEXT_SIZE] = Some(size);
        doc.apply(&Transaction(mastik_core::build::bind_text_ops(
            &doc, text, vars,
        )))
        .expect("the bound size");
        let NodeKind::Text { style, spans, .. } = doc.get(text).unwrap().kind() else {
            unreachable!()
        };
        let mut spans = spans.clone();
        spans.set(0..3, CharAttr::Size(24.0), style);
        doc.apply(&Transaction(vec![Operation::SetTextSpans {
            id: text,
            spans,
        }]))
        .expect("the pinned run");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(text);
        app.canvas_px = (800, 600);
        (app, text)
    }

    /// The stored size of the character at `byte`: a run's, else the literal.
    fn stored_size(app: &MastikApp, id: NodeId, byte: usize) -> CharAttr {
        let NodeKind::Text { style, spans, .. } = app.session.doc.get(id).unwrap().kind() else {
            unreachable!()
        };
        spans.resolve(style, byte).get(CharAttrKind::Size)
    }

    /// **A keystroke and a whole-node write keep a run equal to a bound default's
    /// drawn value**: "foo" stays 24 when Dark draws the default at 24 too.
    ///
    /// flip: `begin_edit_text` not calling `keep_spans_against` → fails at *"a
    /// keystroke"*; `one_char_attrs_tx` clearing against the drawn style → fails
    /// at *"an italic toggle"*.
    #[test]
    fn a_run_equal_to_a_bound_default_survives_an_edit() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_pinned_run(&ctx);
        assert_eq!(
            stored_size(&app, id, 1),
            CharAttr::Size(24.0),
            "fixture: pinned"
        );

        app.begin_edit_text(Some(id), None);
        if let Some(s) = app.doc_now.text.as_mut() {
            s.editor.move_right(false, false);
            s.editor.insert("!");
        }
        app.finish_text_edit();
        assert_eq!(
            stored_size(&app, id, 1),
            CharAttr::Size(24.0),
            "a keystroke"
        );

        let subject = TypeSubject::of(&app, id).expect("a subject");
        app.toggle_face(&subject, false);
        assert_eq!(
            TypeSubject::of(&app, id).map(|s| s.style.italic),
            Some(true),
            "fixture: italic"
        );
        assert_eq!(
            stored_size(&app, id, 1),
            CharAttr::Size(24.0),
            "an italic toggle"
        );
    }
}

#[cfg(test)]
mod begin_over_live_tests {
    use super::*;
    use mastik_core::{Operation, Transaction};

    /// A text layer at `x` holding `content` on the first page.
    fn add_text(app: &mut MastikApp, x: f64, content: &str) -> NodeId {
        let id = app.session.ids.mint();
        let parts = crate::fonts::FontService::default_text_parts();
        app.session
            .try_commit(Transaction(vec![Operation::CreateNode {
                id,
                parent: app.session.doc.first_page(),
                index: 0,
                kind: NodeKind::Text {
                    content: content.into(),
                    style: Box::new(parts.style),
                    spans: parts.spans,
                    para_spans: parts.para_spans,
                    paragraph: parts.paragraph,
                    block: parts.block,
                    sizing: parts.sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: Some(Affine::translate((x, 400.0))),
                name: None,
            }]))
            .expect("add the text");
        id
    }

    fn content(app: &MastikApp, id: NodeId) -> String {
        match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Text { content, .. }) => content.to_string(),
            other => panic!("not a text: {other:?}"),
        }
    }

    /// Dragging across a word selects it from the letter pressed, not from where
    /// the pointer stood when egui called it a drag.
    /// flip: `text_mode_input` clicking at the pointer's place → fails, the first
    /// letters left out.
    #[test]
    fn a_text_drag_selects_from_the_press() {
        let mut d = crate::driver::Driver::new("text-drag");
        let text = d.layers_named("Text 1")[0];
        let bounds = d.app.session.resolved.world_bounds(text);
        let bounds = bounds.expect("the text is on the page");
        d.app.begin_edit_text(Some(text), None);
        d.settle();
        let y = bounds.center().y;
        // Far enough that its first step is some letters long.
        d.drag_world(
            Point::new(bounds.x0 + 1.0, y),
            Point::new(bounds.x1 + 300.0, y),
        );
        let session = d.app.doc_now.text.as_ref().expect("still editing");
        assert_eq!(session.editor.selected_text(), content(&d.app, text));
    }

    /// Opening an edit on another text, or on the same one again, commits the
    /// typing of the session that was live first.
    /// flip: `begin_edit_text` replacing a live session without
    /// `finish_text_first` → fails at "A's typing is kept".
    #[test]
    fn opening_an_edit_over_a_live_one_keeps_its_typing() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let a = add_text(&mut app, 100.0, "alpha");
        let b = add_text(&mut app, 400.0, "beta");
        let depth = app.session.history.undo_depth();
        app.begin_edit_text(Some(a), None);
        app.doc_now
            .text
            .as_mut()
            .expect("live")
            .editor
            .insert("XYZ");
        app.begin_edit_text(Some(b), None);
        assert_eq!(content(&app, a), "XYZ", "A's typing is kept");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "as one step");

        app.doc_now.text.as_mut().expect("live").editor.insert("QQ");
        app.begin_edit_text(Some(b), None);
        assert_eq!(
            content(&app, b),
            "QQ",
            "the same text reopened keeps it too"
        );
    }
}
