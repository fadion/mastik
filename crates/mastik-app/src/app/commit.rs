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
    /// engaged, since a typed `DragValue` reports `changed()` per keystroke and
    /// `lost_focus()` twice. It previews and commits only once the user moved the
    /// value, so a caller may hand it a lossy transaction every frame. The latch is
    /// [`crate::ui::valve`], which `multi_valve` and `char_valve` read too;
    /// `valve_condition_gate` enforces it. The commit goes through
    /// [`Self::commit_edit`], so a valved edit meets the same refusals as a click.
    ///
    /// `Escape` cancels through [`Self::cancel_gesture`]. Returns whether this frame
    /// committed.
    pub(crate) fn edit_valve(&mut self, resp: &egui::Response, tx: Transaction) -> bool {
        // The latch is updated before anything can bail, so a cancelled frame spends the
        // transition instead of committing on the next one.
        let valve = crate::ui::valve(resp);
        self.edit_valve_as(resp, valve, tx)
    }

    /// [`Self::edit_valve`] on a latch the caller read, for a control whose press is
    /// already a value ([`crate::ui::valve_pressed`]).
    pub(crate) fn edit_valve_as(
        &mut self,
        resp: &egui::Response,
        valve: crate::ui::Valve,
        tx: Transaction,
    ) -> bool {
        // The scrub was called off; the button is still down, but the edit is over.
        if self.gesture_cancelled {
            return false;
        }
        // Every valved edit arms the chrome hide; a drag's count starts at release.
        if valve.moved {
            self.note_edit(Some(resp), &tx);
        }
        let mut committed = false;
        if valve.previews() {
            self.session.set_preview(&tx);
            self.preview_guide(&tx);
            self.preview_grid(&tx);
            self.preview_backdrop(&tx);
            self.preview_var_cell(&tx);
        } else if valve.fell {
            self.doc_now.guide_previews.clear();
            self.doc_now.var_cell_preview = None;
            self.in_flight.grid_paint = None;
            self.in_flight.backdrop_paint = None;
            // `Escape` abandons the edit (egui does not revert a `DragValue` on it).
            if valve.moved && !crate::ui::escaped(resp) {
                committed = self.commit_edit(tx);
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

/// Greps the sources for the valve expressions the shared latch superseded
/// (`lost_focus()` with `changed()`; `dragged() || has_focus()`), which compile
/// and pass every other gate.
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

    /// No control decides it is held from `dragged() || has_focus()`, nor released
    /// from `!dragged() && !has_focus()`: `Response::has_focus` is false while the
    /// window is unfocused, so a gate reading it ends the edit and commits a
    /// half-typed number when the user switches windows. `ui::engaged` reads
    /// `Memory`'s focus instead.
    /// flip: the key popover's Value gate back to `!rv.dragged() && !rv.has_focus()`
    /// → fails here.
    #[test]
    fn engagement_is_read_through_ui_engaged() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rs_files(&src_dir, &mut files);
        assert!(files.len() > 100, "the sweep found {} files", files.len());
        let mut hits = Vec::new();
        for path in &files {
            let Ok(src) = std::fs::read_to_string(path) else {
                continue;
            };
            let code = without_comments(&src);
            let held = code.match_indices("dragged() ||");
            for (at, _) in held.chain(code.match_indices("dragged() &&")) {
                let to = (at + 60).min(code.len());
                if code.get(at..to).is_some_and(|w| w.contains("has_focus()")) {
                    let line = code[..at].matches('\n').count() + 1;
                    hits.push(format!("{}:{line}", path.display()));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "read a control's engagement with `ui::engaged`, not from \
             `Response::has_focus`:\n  {}",
            hits.join("\n  ")
        );
    }

    /// No control decides it is finished from `changed()` without a drag: a
    /// typed `DragValue` reports `changed()` on each keystroke, so typing 1024
    /// would land 1, 10 and 102 first. A typed value lands on `Enter` or defocus.
    /// flip: `widths_fold`'s `done` back to `changed() && !dragged()` → fails here.
    #[test]
    fn nothing_finishes_on_a_change_that_is_not_a_drag() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates/");
        let mut files = Vec::new();
        rs_files(root, &mut files);
        let mut hits = Vec::new();
        for path in &files {
            let Ok(src) = std::fs::read_to_string(path) else {
                continue;
            };
            let code = without_comments(&src);
            for (at, _) in code.match_indices("changed() && !") {
                let to = (at + 40).min(code.len());
                if code.get(at..to).is_some_and(|w| w.contains("dragged()")) {
                    let line = code[..at].matches('\n').count() + 1;
                    hits.push(format!("{}:{line}", path.display()));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "a typed value is committing per keystroke; land it on \
             `drag_stopped() || ui::defocus_commits(..)`:\n  {}",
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

/// The valve commits only what the user moved: a focus, a still press or a
/// window blur is not an edit.
#[cfg(test)]
mod valve_moved_tests {
    use super::MastikApp;
    use crate::ui::{self, Prefix, Scrub};
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// The opacity the fixture stores: a fraction the field shows rounded.
    const STORED: f32 = 0.3737;

    fn app_with_a_rect(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xE8);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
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
            },
            Operation::SetOpacity {
                id: rect,
                opacity: STORED,
            },
        ]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        (app, rect)
    }

    /// The frames a test drives, on a clock it advances a sixtieth of a second each.
    struct Clock {
        time: f64,
    }

    impl Clock {
        /// One frame of a `value_field` over the rect's opacity in percent whose
        /// transaction writes the *whole* percent: lossy unless the number moved,
        /// as a field seeded from a rounded or mixed reading is. Answers the rect.
        fn frame(
            &mut self,
            ctx: &egui::Context,
            app: &mut MastikApp,
            id: NodeId,
            events: Vec<egui::Event>,
            focused: bool,
        ) -> egui::Rect {
            self.time += 1.0 / 60.0;
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 300.0),
                    )),
                    time: Some(self.time),
                    focused,
                    events,
                    ..Default::default()
                },
                |ui| {
                    let shown = app.session.display_node(id).map_or(1.0, |n| n.opacity());
                    let mut pct = f64::from(shown) * 100.0;
                    let resp = ui::value_field(
                        ui,
                        egui::vec2(120.0, ui::CONTROL_H),
                        Prefix::Text("O"),
                        &mut pct,
                        Scrub::whole(0.5).range(0.0..=100.0),
                        |d| d,
                    );
                    let tx = Transaction(vec![Operation::SetOpacity {
                        id,
                        opacity: (pct.round() / 100.0) as f32,
                    }]);
                    app.edit_valve(&resp, tx);
                    rect = resp.rect;
                },
            );
            rect
        }

        fn idle(&mut self, ctx: &egui::Context, app: &mut MastikApp, id: NodeId, n: usize) {
            for _ in 0..n {
                self.frame(ctx, app, id, Vec::new(), true);
            }
        }
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn opacity(app: &MastikApp, id: NodeId) -> f32 {
        app.session.doc.get(id).expect("the rect").opacity()
    }

    /// The fixture laid out, the pointer over the field's digits.
    fn settled(ctx: &egui::Context) -> (MastikApp, NodeId, Clock, egui::Pos2) {
        crate::theme::install(ctx);
        let (mut app, id) = app_with_a_rect(ctx);
        let mut clock = Clock { time: 0.0 };
        let mut at = egui::Pos2::ZERO;
        for _ in 0..2 {
            at = clock
                .frame(ctx, &mut app, id, Vec::new(), true)
                .right_center()
                - egui::vec2(20.0, 0.0);
        }
        clock.frame(ctx, &mut app, id, vec![egui::Event::PointerMoved(at)], true);
        (app, id, clock, at)
    }

    /// A click into the field and a click away writes nothing and previews nothing,
    /// though the field's transaction is lossy.
    /// flip: `ui::moved_by_hand` counting a focused field as moved → fails at "nothing
    /// previewed".
    #[test]
    fn a_click_in_and_out_commits_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, id, mut clock, at) = settled(&ctx);
        let depth0 = app.session.history.undo_depth();
        clock.frame(&ctx, &mut app, id, vec![button(at, true)], true);
        clock.frame(&ctx, &mut app, id, vec![button(at, false)], true);
        clock.idle(&ctx, &mut app, id, 2);
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "the fixture reached a focused field"
        );
        assert!(!app.session.has_gesture_preview(), "nothing previewed");
        let away = egui::pos2(5.0, 260.0);
        clock.frame(&ctx, &mut app, id, vec![button(away, true)], true);
        clock.frame(&ctx, &mut app, id, vec![button(away, false)], true);
        clock.idle(&ctx, &mut app, id, 2);
        assert_eq!(opacity(&app, id), STORED, "nothing committed");
        assert_eq!(app.session.history.undo_depth(), depth0, "and no step");
    }

    /// A press held still past egui's click window becomes a drag without moving;
    /// it neither rounds the stored value nor commits a step.
    /// flip: `ui::moved_by_hand` counting a drag that did not travel → fails at "kept"
    /// (the field's own half is `a_still_press_leaves_a_fraction_alone`).
    #[test]
    fn a_still_press_held_past_the_click_window_commits_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, id, mut clock, at) = settled(&ctx);
        let depth0 = app.session.history.undo_depth();
        clock.frame(&ctx, &mut app, id, vec![button(at, true)], true);
        // Past `max_click_duration` (0.8 s) with the pointer still.
        for _ in 0..60 {
            clock.frame(&ctx, &mut app, id, Vec::new(), true);
        }
        clock.frame(&ctx, &mut app, id, vec![button(at, false)], true);
        clock.idle(&ctx, &mut app, id, 2);
        assert_eq!(opacity(&app, id), STORED, "the stored fraction is kept");
        assert_eq!(app.session.history.undo_depth(), depth0, "and no step");
    }

    /// The same still press through the prefix strip.
    /// flip: `ui::moved_by_hand` counting a drag that did not travel → fails at "kept".
    #[test]
    fn a_still_press_on_the_prefix_commits_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, id, mut clock, _) = settled(&ctx);
        let rect = clock.frame(&ctx, &mut app, id, Vec::new(), true);
        // The answered rect is the number's unioned with the strip's.
        let prefix = rect.left_center() + egui::vec2(3.0, 0.0);
        let depth0 = app.session.history.undo_depth();
        clock.frame(
            &ctx,
            &mut app,
            id,
            vec![egui::Event::PointerMoved(prefix)],
            true,
        );
        clock.frame(&ctx, &mut app, id, vec![button(prefix, true)], true);
        for _ in 0..60 {
            clock.frame(&ctx, &mut app, id, Vec::new(), true);
        }
        clock.frame(&ctx, &mut app, id, vec![button(prefix, false)], true);
        clock.idle(&ctx, &mut app, id, 2);
        assert_eq!(opacity(&app, id), STORED, "the stored fraction is kept");
        assert_eq!(app.session.history.undo_depth(), depth0, "and no step");
    }

    /// Switching windows while a number is half typed commits nothing; `Escape`
    /// on return abandons all of it.
    /// flip: `ui::engaged` reading `Response::has_focus` → fails at "no step on the blur".
    #[test]
    fn a_window_blur_mid_typing_commits_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, id, mut clock, at) = settled(&ctx);
        let depth0 = app.session.history.undo_depth();
        clock.frame(&ctx, &mut app, id, vec![button(at, true)], true);
        clock.frame(&ctx, &mut app, id, vec![button(at, false)], true);
        clock.idle(&ctx, &mut app, id, 1);
        clock.frame(
            &ctx,
            &mut app,
            id,
            vec![egui::Event::Text("5".into())],
            true,
        );
        assert!(app.session.has_gesture_preview(), "the keystroke previews");
        clock.frame(
            &ctx,
            &mut app,
            id,
            vec![egui::Event::WindowFocused(false)],
            false,
        );
        clock.frame(&ctx, &mut app, id, Vec::new(), false);
        assert_eq!(
            app.session.history.undo_depth(),
            depth0,
            "no step on the blur"
        );
        clock.frame(
            &ctx,
            &mut app,
            id,
            vec![egui::Event::WindowFocused(true)],
            true,
        );
        clock.frame(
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
            true,
        );
        clock.idle(&ctx, &mut app, id, 2);
        assert_eq!(opacity(&app, id), STORED, "Escape abandoned the number");
        assert_eq!(app.session.history.undo_depth(), depth0, "and no step");
    }

    /// The control: a typed number still lands as one step.
    #[test]
    fn a_typed_number_commits_once() {
        let ctx = crate::theme::test_context();
        let (mut app, id, mut clock, at) = settled(&ctx);
        let depth0 = app.session.history.undo_depth();
        clock.frame(&ctx, &mut app, id, vec![button(at, true)], true);
        clock.frame(&ctx, &mut app, id, vec![button(at, false)], true);
        clock.idle(&ctx, &mut app, id, 1);
        for ch in "50".chars() {
            clock.frame(
                &ctx,
                &mut app,
                id,
                vec![egui::Event::Text(ch.to_string())],
                true,
            );
        }
        let away = egui::pos2(5.0, 260.0);
        clock.frame(&ctx, &mut app, id, vec![button(away, true)], true);
        clock.frame(&ctx, &mut app, id, vec![button(away, false)], true);
        clock.idle(&ctx, &mut app, id, 2);
        assert_eq!(opacity(&app, id), 0.5, "the typed number landed");
        assert_eq!(app.session.history.undo_depth() - depth0, 1, "as one step");
    }

    /// The control: a scrub that travels still lands as one step.
    #[test]
    fn a_scrub_commits_once() {
        let ctx = crate::theme::test_context();
        let (mut app, id, mut clock, at) = settled(&ctx);
        let depth0 = app.session.history.undo_depth();
        clock.frame(&ctx, &mut app, id, vec![button(at, true)], true);
        for dx in 1..=10 {
            let to = at + egui::vec2(dx as f32 * 4.0, 0.0);
            clock.frame(
                &ctx,
                &mut app,
                id,
                vec![egui::Event::PointerMoved(to)],
                true,
            );
        }
        let end = at + egui::vec2(40.0, 0.0);
        clock.frame(&ctx, &mut app, id, vec![button(end, false)], true);
        clock.idle(&ctx, &mut app, id, 2);
        assert_ne!(opacity(&app, id), STORED, "the scrub moved the number");
        assert_eq!(app.session.history.undo_depth() - depth0, 1, "as one step");
    }
}
