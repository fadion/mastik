//! The inspector's commit path: `commit_edit`, the preview→commit valve and its chrome
//! hold, and the previews a valve forks off for edits the render overrides cannot carry.

use super::*;

/// Whether `tx`, offered by a control with response `resp`, is an inspector edit worth
/// hiding the selection chrome for — and if so, whether it is a drag still in flight.
///
/// Both halves are needed: `changes_ink` says the edit is visible, the response says an
/// edit happened this frame (a live control's transaction is built every frame). A
/// `None` response comes from [`MastikApp::commit_edit`], reached only on a change.
fn edit_note(resp: Option<&egui::Response>, tx: &Transaction) -> Option<bool> {
    if !tx.changes_ink() {
        return None;
    }
    match resp {
        // Dragged first: a frame that both drags and changes is a scrub.
        Some(r) if r.dragged() => Some(true),
        // `changed()` leaves arrow keys, focus and `lost_focus()` alone.
        Some(r) if r.changed() => Some(false),
        Some(_) => None,
        None => Some(false),
    }
}

impl MastikApp {
    /// Advance [`ChromeHold`] one frame: pick up whatever the last pass's value fields
    /// left behind, then decide whether the chrome comes back. One frame behind, since
    /// the canvas draws before the inspector. The chrome returns on the timeout or on
    /// pointer motion over the canvas, not during a scrub (which wraps the pointer).
    pub(super) fn fold_chrome_hold(&mut self, ctx: &egui::Context) {
        let edit = self.pending_edit.take();
        let canvas = self.canvas_rect;
        let (now, pointer_down, moved_on_canvas) = ctx.input(|i| {
            (
                i.time,
                i.pointer.any_down(),
                i.pointer.delta() != egui::Vec2::ZERO
                    && i.pointer.latest_pos().is_some_and(|p| canvas.contains(p)),
            )
        });
        self.chrome_hold = self
            .chrome_hold
            .advance(now, edit, pointer_down, moved_on_canvas);
        // Asked every held frame; egui keeps the earliest request.
        if let ChromeHold::Until(deadline) = self.chrome_hold {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(deadline - now));
        }
    }

    /// Note that an inspector edit is happening, so the selection chrome gets out of the
    /// way. The transaction decides, not the widget: only an edit that changes what is
    /// drawn (`Transaction::changes_ink`) hides the chrome. `resp` is the control's
    /// response; `None` is a discrete edit whose count starts at once.
    pub(crate) fn note_edit(&mut self, resp: Option<&egui::Response>, tx: &Transaction) {
        let Some(dragging) = edit_note(resp, tx) else {
            return;
        };
        // Or-ed: a drag in flight (no deadline yet) wins over a keystroke.
        self.pending_edit = Some(self.pending_edit.unwrap_or(false) || dragging);
    }

    /// [`Self::note_edit`] where the caller already knows the edit is visible and has no
    /// `Transaction`. `live` is whether a gesture still holds the pointer (a hold with
    /// no deadline until the button comes up). Unconditional only because both callers
    /// guard it: `char_valve`'s partial branch and `picker::pointer_slot`'s press branch.
    pub(crate) fn note_live_edit(&mut self, live: bool) {
        self.pending_edit = Some(self.pending_edit.unwrap_or(false) || live);
    }

    /// Commit an inspector edit, arming the chrome hide if it changes anything drawn.
    ///
    /// The valves (`multi_valve`, `char_valve`) commit here too and also note every
    /// frame, or the box would stay up for the whole drag.
    ///
    /// The panels commit through this or [`Self::edit_valve`], never `session.commit`
    /// directly. Exceptions: [`Self::commit_chrome_edit`], the layers panel, and the
    /// *Group*/*Ungroup* buttons (grouping changes no pixel, though `changes_ink` says
    /// `true` by op). Returns whether the commit took.
    ///
    /// An edit that hides, shows, retypes or refills a layer of a list's template a
    /// filled column drives is refused here with the column's words and no step
    /// (`filled_op`): the regeneration would write the cell back in the same step.
    pub(crate) fn commit_edit(&mut self, tx: Transaction) -> bool {
        if let Some(why) =
            tx.0.iter()
                .find_map(|op| crate::panels::variants::filled_op(&self.session.doc, op))
        {
            self.session.forget_step_name();
            self.session.info(why);
            return false;
        }
        self.note_edit(None, &tx);
        self.session.commit(tx)
    }

    /// [`Self::commit_edit`] for an edit whose **only** visible result is the selection
    /// chrome itself (box trim): it commits without arming the hide.
    pub(crate) fn commit_chrome_edit(&mut self, tx: Transaction) -> bool {
        self.session.commit(tx)
    }

    /// Name the next undo step as `item`'s menu row names it, unless the door that
    /// got here already named it — for a verb that buttons as well as menus reach.
    pub(crate) fn name_step_as(&mut self, item: crate::menu::Item) {
        if !self.session.has_step_name() {
            let spec = item.spec();
            self.session.name_step(spec.label, spec.glyph);
        }
    }

    /// Route an inspector edit through the preview→commit valve: live preview while the
    /// control is held, **one** commit when the edit ends.
    ///
    /// "Ends" is a transition: the valve commits on the frame the control stops being
    /// engaged (dragged or focused), since a typed `DragValue` reports `changed()` per
    /// keystroke and `lost_focus()` twice. `multi_valve` and `char_valve` share this
    /// condition; `valve_condition_gate` enforces it.
    ///
    /// `Escape` cancels through [`Self::cancel_gesture`]. The latch lives in
    /// `Context::data` under the widget's id, read and written in one accessor (nesting
    /// deadlocks). Returns whether this frame committed.
    pub(crate) fn edit_valve(&mut self, resp: &egui::Response, tx: Transaction) -> bool {
        // The latch is updated before anything can bail, so a cancelled frame spends the
        // transition instead of committing on the next one.
        let engaged = resp.dragged() || resp.has_focus();
        let was_engaged = resp.ctx.data_mut(|d| {
            let id = resp.id.with("valve-engaged");
            let was = d.get_temp::<bool>(id).unwrap_or(false);
            d.insert_temp(id, engaged);
            was
        });
        // The scrub was called off; the button is still down, but the edit is over.
        if self.gesture_cancelled {
            return false;
        }
        // Every valved edit arms the chrome hide; a drag's count starts at release.
        self.note_edit(Some(resp), &tx);
        let mut committed = false;
        if engaged {
            self.session.set_preview(&tx);
            self.preview_guide(&tx);
            self.preview_grid(&tx);
            self.preview_backdrop(&tx);
            self.preview_var_cell(&tx);
        } else if was_engaged {
            self.doc_now.guide_previews.clear();
            self.doc_now.var_cell_preview = None;
            self.in_flight.grid_paint = None;
            self.in_flight.backdrop_paint = None;
            // `Escape` abandons the edit (egui does not revert a `DragValue` on it).
            if !resp.ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                committed = self.session.commit(tx);
            }
            // Not `clear_preview`, which would also drop a live text session's preview.
            self.session.clear_gesture_preview();
        }
        committed
    }

    /// The guide half of [`EditorSession::set_preview`]: `RenderOverrides` cannot carry a
    /// guide edit (a guide is chrome), so the valve forks here. Ops naming a guide the
    /// document lacks are skipped, as the commit will refuse them.
    ///
    /// [`EditorSession::set_preview`]: crate::session::EditorSession::set_preview
    pub(crate) fn preview_guide(&mut self, tx: &Transaction) {
        for op in &tx.0 {
            let id = match op {
                Operation::SetGuidePosition { id, .. }
                | Operation::SetGuideColor { id, .. }
                | Operation::SetGuideScope { id, .. } => *id,
                _ => continue,
            };
            // Build on the pending guide so several ops in one transaction compose.
            let pending = self
                .doc_now
                .guide_previews
                .iter()
                .find(|g| g.id == id)
                .copied()
                .or_else(|| self.session.doc.guide(id).copied());
            let Some(mut guide) = pending else { continue };
            match op {
                Operation::SetGuidePosition { position, .. } => guide.position = *position,
                Operation::SetGuideColor { color, .. } => guide.color = *color,
                Operation::SetGuideScope {
                    owner, position, ..
                } => {
                    guide.owner = *owner;
                    guide.position = *position;
                }
                _ => {}
            }
            match self.doc_now.guide_previews.iter_mut().find(|g| g.id == id) {
                Some(slot) => *slot = guide,
                None => self.doc_now.guide_previews.push(guide),
            }
        }
    }

    /// The variables-table half of [`EditorSession::set_preview`]: a picker drag's colour
    /// for a variable's cell, held in [`DocTransient::var_cell_preview`]; the canvas keeps the
    /// committed colour until release.
    ///
    /// [`EditorSession::set_preview`]: crate::session::EditorSession::set_preview
    pub(crate) fn preview_var_cell(&mut self, tx: &Transaction) {
        for op in &tx.0 {
            if let Operation::SetVariableCell {
                id,
                mode,
                cell: mastik_core::Cell::Color(c),
            } = op
            {
                self.doc_now.var_cell_preview = Some((*id, *mode, *c));
            }
        }
    }

    /// The layout-grid half of [`EditorSession::set_preview`] ([`Self::preview_guide`]'s
    /// twin: a grid is chrome). Only a colour change is taken, so a field edit never
    /// writes the picker's buffer. One op per selected frame is gathered; ops disagreeing
    /// with the first about index or colour are dropped.
    ///
    /// [`EditorSession::set_preview`]: crate::session::EditorSession::set_preview
    pub(crate) fn preview_grid(&mut self, tx: &Transaction) {
        let mut held: Option<(Vec<NodeId>, usize, mastik_core::peniko::Color)> = None;
        for op in &tx.0 {
            let Operation::SetLayoutGrids { id, grids } = op else {
                continue;
            };
            let Some(committed) = self.session.doc.get(*id).map(|n| n.grids()) else {
                continue;
            };
            if grids.len() != committed.len() {
                continue;
            }
            let Some(i) = grids.iter().zip(committed).position(|(a, b)| a != b) else {
                continue;
            };
            if grids[i].color == committed[i].color {
                continue;
            }
            match &mut held {
                Some((ids, at, c)) if *at == i && *c == grids[i].color => ids.push(*id),
                Some(_) => {}
                None => held = Some((vec![*id], i, grids[i].color)),
            }
        }
        if let Some(held) = held {
            self.in_flight.grid_paint = Some(held);
        }
    }

    /// The overlay-shade half of the preview: `SetReactions` draws nothing, so a
    /// picker drag on a shade is held in `InFlight::backdrop_paint` for the row
    /// and the picker to read back.
    pub(crate) fn preview_backdrop(&mut self, tx: &Transaction) {
        if let Some(held) = crate::panels::prototype::backdrop_held(&self.session.doc, tx) {
            self.in_flight.backdrop_paint = Some(held);
        }
    }
}

/// `edit_note` against real value fields, in a headless pass.
#[cfg(test)]
mod edit_note_tests {
    use super::{Transaction, edit_note};
    use crate::theme;
    use crate::ui::{self, Prefix, Scrub};
    use mastik_core::Operation;
    use mastik_core::kurbo::Affine;

    /// The transaction a Transform field offers whether or not the number moved.
    fn moves_a_layer() -> Transaction {
        Transaction(vec![Operation::SetTransform {
            id: mastik_core::IdSource::new(1).mint(),
            transform: Affine::IDENTITY,
        }])
    }

    fn renames_a_layer() -> Transaction {
        Transaction(vec![Operation::SetName {
            id: mastik_core::IdSource::new(1).mint(),
            name: "x".into(),
        }])
    }

    /// One pass over a `value_field`: what `edit_note` makes of it, and the field's
    /// painted ground to aim at.
    fn pass(
        ctx: &egui::Context,
        v: &mut f64,
        events: Vec<egui::Event>,
    ) -> (Option<bool>, egui::Rect) {
        let mut note = None;
        let mut rect = egui::Rect::NOTHING;
        let out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let resp = ui::value_field(
                    ui,
                    egui::vec2(120.0, 28.0),
                    Prefix::Text("X"),
                    v,
                    Scrub::whole(0.5),
                    |d| d.max_decimals(2),
                );
                note = edit_note(Some(&resp), &moves_a_layer());
            },
        );
        // The response is a union that shrinks if the prefix strip stops sensing.
        for c in &out.shapes {
            if let egui::Shape::Rect(r) = &c.shape
                && (r.rect.height() - 28.0).abs() < 0.51
            {
                rect = r.rect;
            }
        }
        (note, rect)
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A field nobody is touching is not an edit (`edit_valve` builds a transaction every
    /// frame, so the hold would renew for ever).
    #[test]
    fn a_resting_field_notes_nothing_however_many_frames_pass() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut v = 100.0;
        for frame in 0..10 {
            let (note, _) = pass(&ctx, &mut v, Vec::new());
            assert_eq!(note, None, "frame {frame}: a field at rest noted an edit");
        }
        assert_eq!(v, 100.0, "and the fixture did not move the value");
    }

    /// Hovering is not editing either.
    #[test]
    fn hovering_a_field_notes_nothing() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut v = 100.0;
        pass(&ctx, &mut v, Vec::new());
        let (_, rect) = pass(&ctx, &mut v, Vec::new());
        let at = rect.center();
        let (note, _) = pass(&ctx, &mut v, vec![egui::Event::PointerMoved(at)]);
        assert_eq!(note, None);
        let (note, _) = pass(&ctx, &mut v, Vec::new());
        assert_eq!(note, None, "and it stays nothing while the pointer rests");
    }

    /// A drag reports itself as a drag, so its hold has no deadline until release.
    #[test]
    fn a_drag_notes_itself_as_a_drag_and_its_release_notes_nothing() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut v = 100.0;
        pass(&ctx, &mut v, Vec::new());
        let (_, rect) = pass(&ctx, &mut v, Vec::new());
        let from = rect.center();
        pass(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        let to = egui::pos2(from.x + 30.0, from.y);
        let (note, _) = pass(&ctx, &mut v, vec![egui::Event::PointerMoved(to)]);
        assert_eq!(note, Some(true), "a drag in flight");
        assert_ne!(v, 100.0, "the fixture did not actually scrub");
        let (note, _) = pass(&ctx, &mut v, vec![button(to, false)]);
        assert_eq!(
            note, None,
            "the release notes nothing, which is why the pointer is what ends a scrub"
        );
    }

    /// Typing a digit notes a typed edit, so the count starts at once.
    #[test]
    fn typing_a_digit_notes_a_typed_edit() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut v = 100.0;
        pass(&ctx, &mut v, Vec::new());
        let (_, rect) = pass(&ctx, &mut v, Vec::new());
        let at = rect.center();
        // A click with no travel puts the `DragValue` into its keyboard face.
        pass(
            &ctx,
            &mut v,
            vec![egui::Event::PointerMoved(at), button(at, true)],
        );
        let (note, _) = pass(&ctx, &mut v, vec![button(at, false)]);
        assert_eq!(note, None, "focusing a field to read it is not editing it");
        let (note, _) = pass(&ctx, &mut v, vec![egui::Event::Text("7".into())]);
        assert_eq!(note, Some(false), "a digit that moved the value");
        assert_eq!(v, 7.0, "the fixture did not actually type");
    }

    /// An edit that changes nothing drawn notes nothing; a discrete commit (`None`)
    /// always notes.
    #[test]
    fn an_invisible_edit_notes_nothing_and_a_discrete_one_always_does() {
        assert_eq!(edit_note(None, &renames_a_layer()), None);
        assert_eq!(edit_note(None, &Transaction(Vec::new())), None);
        assert_eq!(
            edit_note(None, &moves_a_layer()),
            Some(false),
            "a button, a swatch, a menu row: instantaneous, so the count starts now"
        );
    }
}

/// Greps the workspace for the superseded commit expression (`lost_focus()` with
/// `changed()`), which compiles and passes every other gate.
#[cfg(test)]
mod valve_condition_gate {
    use std::path::{Path, PathBuf};

    /// The marker a line carries to say it is a gate ("is anything happening to this
    /// control?") rather than a commit condition. A marker beside the code travels
    /// with it, where a list of exempt locations rots.
    const OK: &str = "valve-gate-not-a-commit";

    fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// The file with `//` comments blanked (not removed, so offsets still name real
    /// lines). A `//` inside a string literal is blanked too; the failure mode is a
    /// missed hit, not a false one.
    fn without_comments(src: &str) -> String {
        src.lines()
            .map(|l| match l.find("//") {
                Some(i) => format!("{}{}", &l[..i], " ".repeat(l.len() - i)),
                None => l.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// No control may decide it is finished from `lost_focus()` and `changed()`
    /// together: a typed `DragValue` reports both on several frames, so it would
    /// commit per keystroke. The engagement latch (`dragged() || has_focus()`)
    /// replaces it; a gate that only decides whether to build a transaction carries
    /// the marker. Windowed rather than line-matched, because `cargo fmt` wraps.
    #[test]
    fn nothing_commits_on_the_expression_d316_removed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates/");
        let mut files = Vec::new();
        rs_files(root, &mut files);
        assert!(files.len() > 100, "the sweep found {} files", files.len());

        let mut hits = Vec::new();
        for path in &files {
            let Ok(src) = std::fs::read_to_string(path) else {
                continue;
            };
            let code = without_comments(&src);
            for (at, _) in code.match_indices("lost_focus()") {
                let from = at.saturating_sub(160);
                let to = (at + 160).min(code.len());
                let Some(window) = code.get(from..to) else {
                    continue;
                };
                if !window.contains("changed()") {
                    continue;
                }
                // The marker is looked for in the original text, since `code` has
                // blanked it.
                let line = code[..at].matches('\n').count() + 1;
                // Sixteen lines back and four forward: a wrapped condition puts the
                // term well below the comment that excuses it.
                let near = src
                    .lines()
                    .skip(line.saturating_sub(16))
                    .take(20)
                    .any(|l| l.contains(OK));
                if !near {
                    hits.push(format!("{}:{line}", path.display()));
                }
            }
        }
        // valve-gate-not-a-commit: the message below quotes the two names.
        assert!(
            hits.is_empty(),
            "a control is deciding it is finished from `lost_focus()` and \
             `changed()`, which is the expression §15 D316 removed. Use the \
             engagement latch, or mark the line `{OK}` if it is a gate rather \
             than a commit condition:\n  {}",
            hits.join("\n  ")
        );
    }
}

/// What `MastikApp::edit_valve` reports, which a caller depends on.
#[cfg(test)]
mod edit_valve_report_tests {
    use super::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    fn app_with_a_rect(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xE7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        (app, rect)
    }

    /// One frame: a `DragValue` whose number becomes an opacity, routed through
    /// the valve. Returns the widget's rect and what the valve reported.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        id: NodeId,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, bool) {
        let mut out = (egui::Rect::NOTHING, false);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(280.0, 300.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let mut pct = app
                    .session
                    .doc
                    .get(id)
                    .map_or(100.0, |n| n.opacity() * 100.0);
                #[expect(clippy::disallowed_methods, reason = "a test's probe widget")]
                let resp = ui.add(egui::DragValue::new(&mut pct).range(0.0..=100.0));
                let tx = Transaction(vec![Operation::SetOpacity {
                    id,
                    opacity: pct / 100.0,
                }]);
                out = (resp.rect, app.edit_valve(&resp, tx));
            },
        );
        out
    }

    fn click(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// The valve reports `true` on exactly the frame it commits and never on a
    /// keystroke frame, so a caller can act after a commit without predicting one.
    #[test]
    fn the_valve_reports_true_on_one_frame_and_it_is_not_a_keystroke() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_with_a_rect(&ctx);
        let mut at = egui::Pos2::ZERO;
        for _ in 0..2 {
            at = frame(&ctx, &mut app, id, Vec::new()).0.center();
        }

        let mut reports = Vec::new();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![click(at, true)],
            vec![click(at, false)],
            Vec::new(),
        ] {
            reports.push(frame(&ctx, &mut app, id, events).1);
        }
        let typed = reports.len();
        for ch in "50".chars() {
            reports.push(frame(&ctx, &mut app, id, vec![egui::Event::Text(ch.to_string())]).1);
        }
        let after_typing = reports.len();
        let away = egui::pos2(5.0, 260.0);
        for events in [
            vec![click(away, true)],
            vec![click(away, false)],
            Vec::new(),
            Vec::new(),
        ] {
            reports.push(frame(&ctx, &mut app, id, events).1);
        }

        assert_eq!(
            reports.iter().filter(|r| **r).count(),
            1,
            "one edit, one committing frame: {reports:?}"
        );
        assert!(
            reports[typed..after_typing].iter().all(|r| !r),
            "and none of the keystroke frames is it: {reports:?}"
        );
    }

    // No `undo_depth` assertion: the probe's committing transaction is a no-op, and
    // the valve reports the frame, not a document change.

    /// An abandoned edit reports `false` on every frame, though `lost_focus()` is
    /// just as true when `Escape` was the way out.
    #[test]
    fn an_escaped_edit_reports_nothing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_with_a_rect(&ctx);
        let mut at = egui::Pos2::ZERO;
        for _ in 0..2 {
            at = frame(&ctx, &mut app, id, Vec::new()).0.center();
        }
        frame(&ctx, &mut app, id, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, id, vec![click(at, true)]);
        frame(&ctx, &mut app, id, vec![click(at, false)]);
        frame(&ctx, &mut app, id, Vec::new());
        for ch in "50".chars() {
            frame(&ctx, &mut app, id, vec![egui::Event::Text(ch.to_string())]);
        }

        let mut reports = Vec::new();
        reports.push(
            frame(
                &ctx,
                &mut app,
                id,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            )
            .1,
        );
        for _ in 0..3 {
            reports.push(frame(&ctx, &mut app, id, Vec::new()).1);
        }

        assert!(
            reports.iter().all(|r| !r),
            "nothing committed, so nothing is reported: {reports:?}"
        );
        assert!(
            (app.session.doc.get(id).unwrap().opacity() - 1.0).abs() < 1e-9,
            "and the opacity is untouched"
        );
    }
}
