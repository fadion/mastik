//! Where the Type panel's writes land: the character and paragraph valves, the
//! immediate writes, the styling chords, the decoration colour door and the undo
//! step each write is named by.

use super::*;

impl MastikApp {
    /// Write a decoration's thickness or offset, through the valve unless the edit
    /// was a unit click.
    ///
    /// The same fork [`Self::paragraph_length`] makes: a unit click has no drag for
    /// a valve to wait on.
    pub(super) fn decoration_write(
        &mut self,
        e: &OptionalLengthEdit,
        subject: &TypeSubject,
        attr: CharAttr,
    ) {
        if e.immediate {
            self.apply_char_attrs(subject, vec![attr]);
        } else {
            self.char_valve(&e.resp, subject, attr);
        }
    }

    /// Route a character-attribute *field* through the preview→commit valve, or
    /// straight into a live editing session that owns the range (its commit is owed
    /// when it ends, §9.3).
    ///
    /// Outside a session it is an engagement-latched valve ([`ui::valve`]): it
    /// previews while the control is engaged and commits once on the falling edge,
    /// so typing `40` does not commit `4` on its way. No arm commits on a bare
    /// `changed()`.
    pub(super) fn char_valve(
        &mut self,
        resp: &egui::Response,
        subject: &TypeSubject,
        attr: CharAttr,
    ) {
        self.char_valve_engaged(resp, None, subject, attr);
    }

    /// [`Self::char_valve`], told whether the control is engaged when it says so
    /// itself: a control whose keys commit on their own (the axis slider) is
    /// engaged by its press alone, and its press counts as moved. `None` is
    /// [`ui::valve`]'s own reading.
    pub(super) fn char_valve_engaged(
        &mut self,
        resp: &egui::Response,
        engaged: Option<bool>,
        subject: &TypeSubject,
        attr: CharAttr,
    ) {
        if subject.partial {
            self.arm_session_scrub(resp, subject.id);
            // A number typed over *Mixed* equal to the first run's still writes.
            if resp.changed() || ui::typed_commit(resp) {
                self.apply_char_attrs(subject, vec![attr]);
                // A partial subject commits no `commit_edit` until the session ends.
                self.note_live_edit(resp.dragged());
            }
            return;
        }
        // Built unconditionally: `subject` reads through the preview, so an equality
        // guard would withhold the release-frame commit. The engagement is read before
        // the `gesture_cancelled` bail so a cancelled frame spends the transition.
        let valve = match engaged {
            // Such a control's press is a value: the slider jumps to it.
            Some(engaged) => ui::valve_latch(
                resp,
                engaged,
                ui::moved_by_hand(resp) || resp.is_pointer_button_down_on(),
            ),
            None => ui::valve(resp),
        };
        if self.gesture_cancelled {
            return;
        }
        // The edit in flight between the last keystroke and the committing frame;
        // no test needs it, but the valve must not depend on when egui writes back.

        let (step, glyph) = char_step_name(&attr);
        let pending_key = resp.id.with("char-valve-pending");
        let (tx, changes) = char_attrs_tx(subject, vec![attr.clone()]);
        let tx = if changes {
            resp.ctx
                .data_mut(|d| d.insert_temp(pending_key, Some(attr)));
            tx
        } else {
            match resp
                .ctx
                .data(|d| d.get_temp::<Option<CharAttr>>(pending_key))
                .flatten()
            {
                Some(held) => char_attrs_tx(subject, vec![held]).0,
                None => tx,
            }
        };
        // Every moved frame, as `edit_valve` does.
        if valve.moved {
            self.note_edit(Some(resp), &tx);
        }
        if valve.previews() {
            self.session.set_preview(&tx);
        } else if valve.fell {
            // `Escape` abandons a typed value; egui merely surrenders focus.
            if valve.moved && !ui::escaped(resp) {
                self.session.name_step(step, glyph);
                self.commit_edit(tx.clone());
                self.text_session_restyled_after(&tx);
            }
            self.session.clear_gesture_preview();
            resp.ctx
                .data_mut(|d| d.insert_temp::<Option<CharAttr>>(pending_key, None));
        }
        // No arm commits on a bare `changed()`: egui's clamp of an out-of-range
        // stored value marks an untouched field changed.
    }

    /// Remember what a session-scoped scrub is about to overwrite, on `drag_started`.
    ///
    /// The write goes into the editor, so this snapshot is all `cancel_gesture` can
    /// wind back to — see [`InFlight::session_scrub`].
    ///
    /// [`InFlight::session_scrub`]: crate::app::InFlight::session_scrub
    fn arm_session_scrub(&mut self, resp: &egui::Response, id: NodeId) {
        if !resp.drag_started() {
            return;
        }
        if let Some(s) = self.doc_now.text.as_ref().filter(|s| s.id == id) {
            self.in_flight.session_scrub =
                Some((id, s.editor.spans().clone(), s.editor.para_spans().clone()));
        }
    }

    /// Apply one of `docs/shortcuts.md` §10's styling chords to the live session.
    ///
    /// Every chord goes through the same `apply_char_attrs` / `commit_paragraph` the
    /// panel's controls use, so a chord and a click produce identical edits.
    /// Silent with no session open: [`Action::TextStyle`] resolves only in
    /// `Mode::TextInsert`.
    ///
    /// [`Action::TextStyle`]: crate::input::Action::TextStyle
    pub(crate) fn text_chord(&mut self, chord: TextChord) {
        let Some(id) = self.doc_now.text.as_ref().map(|s| s.id) else {
            return;
        };
        let Some(subject) = TypeSubject::of(self, id) else {
            return;
        };
        match chord {
            TextChord::Bold => self.toggle_face(&subject, true),
            TextChord::Italic => self.toggle_face(&subject, false),
            // Exclusive with strikethrough, as clicking the track is.
            TextChord::Underline => {
                let under = decoration_of(&subject, CharAttrKind::Underline);
                let strike = decoration_of(&subject, CharAttrKind::Strikethrough);
                let attrs = if under.is_some() {
                    vec![CharAttr::Underline(None)]
                } else {
                    vec![
                        CharAttr::Underline(Some(strike.unwrap_or_default())),
                        CharAttr::Strikethrough(None),
                    ]
                };
                self.apply_char_attrs(&subject, attrs);
            }
            TextChord::Size(step) => {
                // `CharAttr::Size` clamps itself, so held keys stop at the ends.
                let next = subject.font_size() + f64::from(step) * FONT_SIZE_STEP;
                self.apply_char_attrs(&subject, vec![CharAttr::Size(next)]);
            }
            TextChord::Tracking(step) => {
                let current = match subject.shown(CharAttrKind::LetterSpacing) {
                    CharAttr::LetterSpacing(l) => l,
                    _ => Length::ZERO,
                };
                // A held key stops where the field's [`Bounds`] stop. The cap is on
                // the control, not the model (a file may hold an out-of-range value),
                // hence [`stepped_into`] and not `clamp` (§15 D425).
                let next = match (
                    current,
                    step_length(current, step, TRACKING_STEP_EM, TRACKING_STEP_PX),
                ) {
                    (Length::Em(c), Length::Em(v)) => {
                        Length::Em(stepped_into(c, v, Bounds::TRACKING.em()))
                    }
                    (Length::Px(c), Length::Px(v)) => {
                        Length::Px(stepped_into(c, v, Bounds::TRACKING.px(subject.font_size())))
                    }
                    // `step_length` keeps the unit, so a mixed pair cannot arise.
                    (_, stepped) => stepped,
                }
                .canonical();
                self.apply_char_attrs(&subject, vec![CharAttr::LetterSpacing(next)]);
            }
            TextChord::Leading(step) => {
                // Auto seeds from what Auto is worth in px, as the field does.
                let current = match subject.shown(CharAttrKind::LineHeight) {
                    CharAttr::LineHeight(v) => v,
                    _ => None,
                };
                let from = current
                    .or_else(|| subject.line_height.map(Length::Px))
                    .unwrap_or(Length::Em(1.0));
                // `Length::canonical` does not bound, so a held key would go negative.
                let next = match (
                    from,
                    step_length(from, step, LEADING_STEP_EM, LEADING_STEP_PX),
                ) {
                    (Length::Em(c), Length::Em(v)) => {
                        Length::Em(stepped_into(c, v, Bounds::LINE_HEIGHT.em()))
                    }
                    (Length::Px(c), Length::Px(v)) => Length::Px(stepped_into(
                        c,
                        v,
                        Bounds::LINE_HEIGHT.px(subject.font_size()),
                    )),
                    (_, stepped) => stepped,
                }
                .canonical();
                self.apply_char_attrs(&subject, vec![CharAttr::LineHeight(Some(next))]);
            }
            // Node-level (see [`TextChord::Align`]); a no-op press leaves no undo step.
            TextChord::Align(align) => {
                if subject.paragraph.align == align {
                    return;
                }
                let mut next = subject.paragraph.clone();
                next.align = align;
                self.commit_paragraph(id, next);
            }
        }
    }

    /// Apply character attributes now — for clicks and unit toggles, which have no
    /// drag for a valve to wait on.
    pub(in crate::panels) fn apply_char_attrs(
        &mut self,
        subject: &TypeSubject,
        attrs: Vec<CharAttr>,
    ) {
        self.apply_char_attrs_as(subject, attrs, None);
    }

    /// A text colour written as one value over a session's whole range: a hex
    /// typed over *Mixed* makes every run that colour, the first run's
    /// included, where the opacity field's write keeps each run's hue
    /// (`per_run`).
    pub(super) fn apply_char_colour(&mut self, subject: &TypeSubject, attr: CharAttr) {
        if !subject.partial {
            self.apply_char_attrs(subject, vec![attr]);
            return;
        }
        if let Some(s) = self.doc_now.text.as_mut().filter(|s| s.id == subject.id) {
            s.editor.style_selection(attr);
        }
        self.preview_session();
    }

    /// [`Self::apply_char_attrs`], its commit folding into the run of `run`'s verb
    /// when one is named (a key step), as a nudge's does.
    pub(super) fn apply_char_attrs_as(
        &mut self,
        subject: &TypeSubject,
        attrs: Vec<CharAttr>,
        run: Option<&'static str>,
    ) {
        if subject.partial {
            if let Some(s) = self.doc_now.text.as_mut().filter(|s| s.id == subject.id) {
                for attr in attrs {
                    match per_run(subject, attr) {
                        Ok((kind, f)) => s.editor.style_selection_per_run(kind, f),
                        Err(attr) => s.editor.style_selection(attr),
                    }
                }
            }
            self.preview_session();
            return;
        }
        // No preview is in play here, so equality is the right question: a no-op
        // click must leave no undo step.
        let step = attrs.first().map(char_step_name);
        let (tx, changes) = char_attrs_tx(subject, attrs);
        if changes {
            if let Some((label, glyph)) = step {
                self.session.name_step(label, glyph);
            }
            match run {
                Some(verb) => {
                    self.note_edit(None, &tx);
                    self.session.commit_run(tx.clone(), verb);
                }
                None => {
                    self.commit_edit(tx.clone());
                }
            }
            // A session on a bare caret reaches here, so the editor must adopt the
            // cleared span list.
            self.text_session_restyled_after(&tx);
        }
    }

    /// [`Self::apply_char_attrs`] with each layer's own attributes — `each` is asked
    /// once per layer, for writes whose value depends on the layer (a unit click, a
    /// variant merged into each layer's own axes).
    pub(super) fn apply_char_attrs_each(
        &mut self,
        subject: &TypeSubject,
        each: impl Fn(&TypeSubject) -> Vec<CharAttr>,
    ) {
        if subject.others.is_empty() {
            self.apply_char_attrs(subject, each(subject));
            return;
        }
        let step = each(subject).first().map(char_step_name);
        let mut tx = Transaction(Vec::new());
        let mut changes = false;
        for m in std::iter::once(subject).chain(&subject.others) {
            let (more, moved) = one_char_attrs_tx(m, each(m));
            tx.0.extend(more.0);
            changes |= moved;
        }
        if changes {
            if let Some((label, glyph)) = step {
                self.session.name_step(label, glyph);
            }
            self.commit_edit(tx);
        }
    }

    /// Attribute `kind` over `subject` and every other layer it holds, each
    /// piece's own value passed through `convert` with its layer, the font size it
    /// is drawn at and its bytes: a unit switch, which must change the unit and
    /// not what any run draws. A line height's pieces are cut where the face
    /// changes too ([`TypeSubject::cuts_for`]). In a session the selection's
    /// pieces; outside one each layer's whole text.
    pub(super) fn apply_char_converted(
        &mut self,
        subject: &TypeSubject,
        kind: CharAttrKind,
        convert: impl Fn(&TypeSubject, &CharAttr, f64, &std::ops::Range<usize>) -> CharAttr,
    ) {
        if subject.partial {
            if let Some(s) = self.doc_now.text.as_mut().filter(|s| s.id == subject.id) {
                s.editor
                    .style_selection_sized(kind, &subject.cuts_for(kind), |old, size, at| {
                        convert(subject, old, size, at)
                    });
            }
            self.preview_session();
            return;
        }
        let step = char_step_name(&subject.shown(kind));
        let mut tx = Transaction(Vec::new());
        let mut changes = false;
        for m in std::iter::once(subject).chain(&subject.others) {
            let (more, moved) = build::char_converted(
                &m.styling(),
                m.range.clone(),
                kind,
                &m.cuts_for(kind),
                |old, size, at| convert(m, old, size, at),
            );
            tx.0.extend(more.0);
            changes |= moved;
        }
        if changes {
            self.session.name_step(step.0, step.1);
            self.commit_edit(tx.clone());
            self.text_session_restyled_after(&tx);
        }
    }

    /// The colour the detached picker should show for a decoration: its own if it
    /// has one, otherwise the text's, which is what the decoration is drawn in.
    ///
    /// `None` when there is no decoration to colour, which is how the picker learns
    /// to close itself.
    pub(crate) fn char_slot_color(&self, id: NodeId, slot: CharSlot) -> Option<Color> {
        let subject = TypeSubject::of(self, id)?;
        match slot {
            CharSlot::Color => Some(match attr!(subject, Color, Color) {
                Some(c) => c,
                None => subject.text_color(),
            }),
            CharSlot::Decoration(side) => {
                let d = decoration_of(&subject, side.kind())?;
                Some(d.color.unwrap_or_else(|| subject.text_color()))
            }
        }
    }

    /// Write a colour the detached picker is editing back into a decoration.
    ///
    /// Routes to `apply_char_attrs` for a click and `char_valve` for a drag, for both
    /// character-scoped slots ([`crate::panels::paint::PaintSlot::char_scoped`]);
    /// while a live session owns the range the write belongs in its spans (§9.3).
    ///
    /// Returns whether it had anything to write, which is `preview_slot`'s answer.
    /// A gradient collapses to its first stop; the picker disables its gradient tabs
    /// for these slots ([`crate::panels::paint::PaintSlot::takes_gradients`]).
    pub(crate) fn write_char_slot(
        &mut self,
        id: NodeId,
        slot: CharSlot,
        brush: &Brush,
        how: CharWrite<'_>,
    ) -> bool {
        // A commit reads the committed document: the press frame has just put this
        // colour in the preview, so `apply_char_attrs` would see no change.
        let subject = match how {
            CharWrite::Commit | CharWrite::Step(_) => TypeSubject::committed(self, id),
            CharWrite::Valve(_) | CharWrite::Preview => TypeSubject::of(self, id),
        };
        let Some(subject) = subject else {
            return false;
        };
        let Some((_, color)) = super::paint::stops_of(brush).first().copied() else {
            return false;
        };
        let Some(attr) = char_color_attr(&subject, slot, Some(color)) else {
            return false;
        };
        // A live selection writes straight into the editor's spans (§9.3);
        // `char_valve`'s `changed()` gate would miss the picker's raw regions.
        if subject.partial {
            // `valve_slot` runs every frame, and writing on every call would overwrite
            // the control under the pointer.
            //
            // valve-gate-not-a-commit: the write goes into the live session, not a valve.
            if let CharWrite::Valve(resp) = how {
                if !(resp.dragged() || resp.drag_stopped() || resp.changed() || resp.lost_focus()) {
                    return false;
                }
                self.note_live_edit(resp.dragged());
            }
            self.apply_char_attrs(&subject, vec![attr]);
            return true;
        }
        match how {
            CharWrite::Commit => self.apply_char_attrs(&subject, vec![attr]),
            CharWrite::Step(verb) => self.apply_char_attrs_as(&subject, vec![attr], Some(verb)),
            CharWrite::Valve(resp) => self.char_valve(resp, &subject, attr),
            // Not through `char_valve`: a press that never becomes a drag has no
            // release frame to clear the preview.
            CharWrite::Preview => {
                let (tx, _) = char_attrs_tx(&subject, vec![attr]);
                self.session.set_preview(&tx);
            }
        }
        true
    }

    /// A **node-level** paragraph write: alignment, the last line of a justified
    /// paragraph, the base direction. Nothing spannable comes through here.
    pub(super) fn commit_paragraph(&mut self, id: NodeId, paragraph: ParagraphStyle) {
        if self.commit_edit(Transaction(vec![Operation::SetParagraphStyle {
            id,
            paragraph,
            spans: None,
        }])) {
            self.text_session_restyled();
        }
    }

    /// Apply one spannable paragraph attribute now, for clicks and unit chips.
    ///
    /// [`apply_char_attrs`]'s twin, with the same two targets: a live session gets it
    /// in its own `ParaSpans` (committed when it ends, §9.3); anything else sets the
    /// node's defaults and drops that attribute's overrides.
    ///
    /// [`apply_char_attrs`]: Self::apply_char_attrs
    pub(super) fn apply_para_attrs(&mut self, subject: &TypeSubject, attrs: Vec<ParaAttr>) {
        if subject.para_partial {
            if let Some(s) = self.doc_now.text.as_mut().filter(|s| s.id == subject.id) {
                for attr in attrs {
                    s.editor.style_paragraph(attr);
                }
            }
            self.preview_session();
            return;
        }
        let step = attrs.first().map(para_step_name);
        let (tx, changes) = para_attrs_tx(subject, attrs);
        if changes {
            if let Some((label, glyph)) = step {
                self.session.name_step(label, glyph);
            }
            self.commit_edit(tx);
            self.text_session_restyled();
        }
    }

    /// List marker `next` over `subject`'s paragraphs, one step. A marker is
    /// right-aligned on the start edge, so a gutter opens on each paragraph
    /// whose start indent resolves to zero; a paragraph indented already keeps
    /// its indent. When every paragraph is bare the gutter is one write with the
    /// marker, as the node's default outside a session.
    pub(super) fn pick_marker(&mut self, subject: &TypeSubject, next: Option<ListMarker>) {
        let size = subject.style.font_size;
        let indents = subject.para_spans.runs_of(
            &subject.paragraph,
            ParaAttrKind::IndentStart,
            subject.para_range.clone(),
        );
        let bare: Vec<Range<usize>> = indents
            .iter()
            .filter(|(_, a)| matches!(a, ParaAttr::IndentStart(l) if l.resolve(size) == 0.0))
            .map(|(r, _)| r.clone())
            .collect();
        let every = indents.is_empty() || bare.len() == indents.len();
        let attrs = match every {
            true => marker_attrs(next, subject.shown_paragraph().indent_start, size),
            false => vec![ParaAttr::Marker(next)],
        };
        let gutter = ParaAttr::IndentStart(Length::Px(DEFAULT_LIST_GUTTER));
        let runs: Vec<(Range<usize>, ParaAttr)> = match (every, next) {
            (false, Some(_)) => bare.into_iter().map(|r| (r, gutter)).collect(),
            _ => Vec::new(),
        };
        if subject.para_partial {
            if let Some(s) = self.doc_now.text.as_mut().filter(|s| s.id == subject.id) {
                for attr in attrs {
                    s.editor.style_paragraph(attr);
                }
                s.editor.style_paragraph_runs(runs);
            }
            self.preview_session();
            return;
        }
        let (label, glyph) = para_step_name(&ParaAttr::Marker(next));
        let (tx, changes) = build::para_defaults_and_runs(
            &subject.styling(),
            subject.para_range.clone(),
            attrs,
            runs,
        );
        if changes {
            self.session.name_step(label, glyph);
            self.commit_edit(tx);
            self.text_session_restyled();
        }
    }

    /// A spannable paragraph write through the drag valve.
    ///
    /// The transaction is built unconditionally, as in `char_valve`: `subject` reads
    /// through the preview, so a change guard would withhold the release-frame commit.
    pub(super) fn valve_paragraph(
        &mut self,
        resp: &egui::Response,
        subject: &TypeSubject,
        attr: ParaAttr,
    ) {
        if subject.para_partial {
            self.arm_session_scrub(resp, subject.id);
            // A typed value equal to the first paragraph's still makes the range
            // agree: over a disagreeing range the field shows a dash, not it.
            if resp.changed() || ui::typed_commit(resp) {
                self.apply_para_attrs(subject, vec![attr]);
                self.note_live_edit(resp.dragged());
            }
            return;
        }
        let (label, glyph) = para_step_name(&attr);
        let (tx, _) = para_attrs_tx(subject, vec![attr]);
        self.named_valve(label, glyph, resp, tx);
        self.text_session_restyled();
    }

    pub(super) fn commit_block(&mut self, id: NodeId, block: BlockStyle) {
        if self.commit_edit(Transaction(vec![Operation::SetBlockStyle { id, block }])) {
            self.text_session_restyled();
        }
    }

    /// [`Self::commit_block`] for box trim, whose only visible result is the
    /// selection box itself: trimming never moves the ink, so the chrome hide would
    /// remove the only thing to see.
    pub(super) fn commit_trim(&mut self, id: NodeId, block: BlockStyle) {
        if self.commit_chrome_edit(Transaction(vec![Operation::SetBlockStyle { id, block }])) {
            self.text_session_restyled();
        }
    }
}

/// The undo-history name of a character attribute's edit: its field's name and glyph.
fn char_step_name(attr: &CharAttr) -> (&'static str, &'static str) {
    match attr {
        CharAttr::Family(_) => ("Font", icon::TEXT_AA),
        CharAttr::Size(_) => ("Font size", icon::TEXT_SIZE),
        CharAttr::Weight(_) => ("Font weight", icon::STROKE_WEIGHT),
        CharAttr::Italic(_) => ("Italic", icon::TEXT_ITALIC),
        CharAttr::Variations(_) => ("Axes", icon::SLIDERS_HORIZONTAL),
        CharAttr::Features(_) => ("OpenType", icon::TEXT_AA),
        CharAttr::Locale(_) => ("Language", icon::TRANSLATE),
        CharAttr::LineHeight(_) => ("Line height", icon::ARROWS_VERTICAL),
        CharAttr::LetterSpacing(_) => ("Letter spacing", icon::ARROWS_HORIZONTAL),
        CharAttr::WordSpacing(_) => ("Word spacing", icon::ARROWS_IN_LINE_HORIZONTAL),
        CharAttr::Underline(_) => ("Underline", icon::TEXT_UNDERLINE),
        CharAttr::Strikethrough(_) => ("Strikethrough", icon::TEXT_STRIKETHROUGH),
        CharAttr::Case(_) => ("Case", icon::TEXT_AA),
        CharAttr::BaselineShift(_) => ("Baseline shift", icon::TEXT_SUPERSCRIPT),
        CharAttr::Color(_) => ("Text colour", icon::PAINT_BUCKET),
    }
}

/// A write over a session's selection as one rule per run, where the value the
/// writer built from the first run's (`subject.shown`) must not land whole on
/// the others: an axis list keeps each run's other axes and only the tags that
/// moved change, and a colour whose hue the writer kept (the opacity field's)
/// changes each run's alpha alone. `Err` hands the attribute back for one value
/// over the range.
#[allow(clippy::type_complexity)]
fn per_run(
    subject: &TypeSubject,
    attr: CharAttr,
) -> Result<(CharAttrKind, Box<dyn Fn(&CharAttr) -> CharAttr>), CharAttr> {
    match attr {
        CharAttr::Variations(next) => {
            let CharAttr::Variations(base) = subject.shown(CharAttrKind::Variations) else {
                return Err(CharAttr::Variations(next));
            };
            Ok((
                CharAttrKind::Variations,
                Box::new(move |old| match old {
                    CharAttr::Variations(list) => {
                        CharAttr::Variations(axes_moved(list, &base, &next))
                    }
                    other => other.clone(),
                }),
            ))
        }
        CharAttr::Color(Some(next)) => {
            let base = match subject.shown(CharAttrKind::Color) {
                CharAttr::Color(own) => own.unwrap_or_else(|| subject.text_color()),
                _ => subject.text_color(),
            };
            if next.with_alpha(1.0) != base.with_alpha(1.0) {
                return Err(CharAttr::Color(Some(next)));
            }
            let alpha = next.components[3];
            let text = subject.text_color();
            Ok((
                CharAttrKind::Color,
                Box::new(move |old| match old {
                    CharAttr::Color(own) => {
                        CharAttr::Color(Some(own.unwrap_or(text).with_alpha(alpha)))
                    }
                    other => other.clone(),
                }),
            ))
        }
        other => Err(other),
    }
}

/// `list` with the axes `next` moved from `base` set, and those `next` dropped
/// from `base` taken out; every other axis of `list` kept.
fn axes_moved(
    list: &[AxisSetting],
    base: &[AxisSetting],
    next: &[AxisSetting],
) -> Vec<AxisSetting> {
    let mut out: Vec<AxisSetting> = list
        .iter()
        .copied()
        .filter(|a| next.iter().any(|n| n.tag == a.tag) || !base.iter().any(|b| b.tag == a.tag))
        .collect();
    for n in next {
        if base.iter().any(|b| b.tag == n.tag && b.value == n.value) {
            continue;
        }
        match out.iter_mut().find(|a| a.tag == n.tag) {
            Some(a) => a.value = n.value,
            None => out.push(*n),
        }
    }
    out
}

/// [`char_step_name`] for a paragraph attribute.
fn para_step_name(attr: &ParaAttr) -> (&'static str, &'static str) {
    match attr {
        ParaAttr::Spacing(_) => ("Paragraph spacing", icon::PARAGRAPH),
        ParaAttr::Indent(_) | ParaAttr::IndentStart(_) | ParaAttr::IndentEnd(_) => {
            ("Indent", icon::TEXT_INDENT)
        }
        ParaAttr::Hanging(_) => ("Hanging indent", icon::TEXT_OUTDENT),
        ParaAttr::Marker(_) => ("List", icon::LIST_DASHES),
        ParaAttr::Level(_) => ("List level", icon::TEXT_INDENT),
    }
}
