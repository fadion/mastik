//! The Align card (align, distribute, the named spacing) and the selection
//! actions it and the keymap run: align, flip, distribute, tidy up.

use super::*;

/// One slot in the Align row. A 24×22 button, or the hairline
/// between two groups of them.
enum AlignCell {
    /// Align to an edge of the target box.
    To(&'static str, Axis, Edge, &'static str),
    /// Even out the gaps along an axis.
    Spread(&'static str, Axis, &'static str),
    Rule,
}
/// The Align row's button box, its own size because no `IconButton` role fits:
/// eight cells and two rules share the column's width, so a cell is narrower
/// than `CONTROL_H`, and the row stands alone in its card, lining up with no
/// field beside it.
const ALIGN_CELL: egui::Vec2 = egui::vec2(24.0, 22.0);

impl MastikApp {
    /// Align and distribute, in a single row: three horizontal
    /// alignments, a rule, three vertical, a rule, then the two distributes.
    ///
    /// [`Self::align_target`] picks the box; a lone top-level layer has none, and
    /// the card is drawn dimmed rather than skipped.
    pub(super) fn inspector_align(&mut self, ui: &mut egui::Ui) {
        // In point-editing mode the same buttons act on the points.
        let points = self.edited_path().map(|id| self.subject_points(id).len());
        // Naming the gap needs two members where spreading needs three.
        let (can_align, can_distribute, can_space) = match points {
            Some(n) => (n >= 2, n >= 3, n >= 2),
            None => {
                // No target dims the row rather than hiding the card.
                let n = build::outermost(&self.session.doc, self.session.selection.ids()).len();
                // Distribute needs an interior to space out.
                (self.align_target().is_some(), n >= 3, n >= 2)
            }
        };
        let on_points = points.is_some();
        // Points have no ink to weigh: the toggle dims and keeps its state.
        let visual = self.align_visual && !on_points;
        let action = ui::HeadAction::toggle(
            icon::VISUAL_CENTRE,
            visual,
            !on_points,
            match (on_points, visual) {
                (true, _) => "Points align by position",
                (false, false) => "Centre by visual weight — align centres on the ink, not the box",
                (false, true) => "Centre by the box again",
            },
        );
        let toggled = self.panel(ui, Card::Align, Some(action), |app, ui| {
            ui.horizontal(|ui| {
                // Spread evenly across the row, with a 3pt floor.
                let ink = 8.0 * ALIGN_CELL.x + 2.0;
                ui.spacing_mut().item_spacing.x = ((ui.available_width() - ink) / 9.0).max(3.0);
                for cell in [
                    AlignCell::To(icon::ALIGN_LEFT, Axis::X, Edge::Min, "Align left"),
                    AlignCell::To(
                        icon::ALIGN_CENTER_HORIZONTAL,
                        Axis::X,
                        Edge::Mid,
                        "Align centres",
                    ),
                    AlignCell::To(icon::ALIGN_RIGHT, Axis::X, Edge::Max, "Align right"),
                    AlignCell::Rule,
                    AlignCell::To(icon::ALIGN_TOP, Axis::Y, Edge::Min, "Align top"),
                    AlignCell::To(
                        icon::ALIGN_CENTER_VERTICAL,
                        Axis::Y,
                        Edge::Mid,
                        "Align middles",
                    ),
                    AlignCell::To(icon::ALIGN_BOTTOM, Axis::Y, Edge::Max, "Align bottom"),
                    AlignCell::Rule,
                    AlignCell::Spread(
                        icon::DISTRIBUTE_H,
                        Axis::X,
                        if on_points {
                            "Distribute horizontally — needs three points"
                        } else {
                            "Distribute horizontal spacing — needs three layers"
                        },
                    ),
                    AlignCell::Spread(
                        icon::DISTRIBUTE_V,
                        Axis::Y,
                        if on_points {
                            "Distribute vertically — needs three points"
                        } else {
                            "Distribute vertical spacing — needs three layers"
                        },
                    ),
                ] {
                    match cell {
                        AlignCell::Rule => ui::rule(ui, ALIGN_CELL.y),
                        AlignCell::To(glyph, axis, at, tip) => {
                            let lit = visual && at == Edge::Mid;
                            let button = match lit {
                                true => ui::icon_button_lit(
                                    ui,
                                    glyph,
                                    ALIGN_CELL,
                                    ui::CONTROL_GLYPH_PT,
                                    can_align,
                                ),
                                false => ui::icon_button_sized(
                                    ui,
                                    glyph,
                                    ALIGN_CELL,
                                    ui::CONTROL_GLYPH_PT,
                                    false,
                                    can_align,
                                ),
                            };
                            let tip = match (lit, axis) {
                                (false, _) => tip,
                                (true, Axis::X) => "Align visual centres",
                                (true, Axis::Y) => "Align visual middles",
                            };
                            if button
                                .on_hover_text(match (can_align, on_points) {
                                    (true, _) => crate::input::tip(
                                        tip,
                                        crate::input::Action::Align(axis, at),
                                    ),
                                    (false, true) => "Select two or more points".to_string(),
                                    (false, false) => "Nothing to align to — this comes down \
                                                       to one top-level layer, with no \
                                                       container and nothing beside it. \
                                                       Select another layer, or put this \
                                                       one in a frame"
                                        .to_string(),
                                })
                                .clicked()
                                && can_align
                            {
                                app.name_action(crate::input::Action::Align(axis, at));
                                if on_points {
                                    app.align_points(axis, at);
                                } else {
                                    app.align(axis, at);
                                }
                            }
                        }
                        AlignCell::Spread(glyph, axis, tip) => {
                            if ui::icon_button_sized(
                                ui,
                                glyph,
                                ALIGN_CELL,
                                ui::CONTROL_GLYPH_PT,
                                false,
                                can_distribute,
                            )
                            .on_hover_text(crate::input::tip(
                                tip,
                                crate::input::Action::Distribute(axis),
                            ))
                            .clicked()
                                && can_distribute
                            {
                                app.name_action(crate::input::Action::Distribute(axis));
                                if on_points {
                                    app.distribute_points(axis);
                                } else {
                                    app.distribute(axis);
                                }
                            }
                        }
                    }
                }
            });
            app.spacing_row(ui, on_points, can_space);
        });
        if toggled {
            self.align_visual = !self.align_visual;
        }
    }

    /// The Align card's second row: the gap between neighbours, **named** rather
    /// than equalised (`build::distribute_spacing`). With the node tool up it
    /// spaces the selected points (`edit::space_points`).
    fn spacing_row(&mut self, ui: &mut egui::Ui, on_points: bool, enabled: bool) {
        let fw = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
        let size = egui::vec2(fw, ui::CONTROL_H);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            for (axis, glyph, live, dimmed) in [
                (
                    Axis::X,
                    icon::ARROWS_OUT_LINE_HORIZONTAL,
                    if on_points {
                        "Gap between neighbouring points, left to right"
                    } else {
                        "Gap between neighbours, left to right — held at the key layer, else at the leftmost"
                    },
                    if on_points {
                        "Select two or more points"
                    } else {
                        "Select two or more layers"
                    },
                ),
                (
                    Axis::Y,
                    icon::ARROWS_OUT_LINE_VERTICAL,
                    if on_points {
                        "Gap between neighbouring points, top to bottom"
                    } else {
                        "Gap between neighbours, top to bottom — held at the key layer, else at the topmost"
                    },
                    if on_points {
                        "Select two or more points"
                    } else {
                        "Select two or more layers"
                    },
                ),
            ] {
                let gaps = if on_points {
                    self.point_spacings(axis)
                } else {
                    layer_spacings(&self.session, axis)
                };
                let (uniform, mean) = shown_gap(&gaps);
                let mut shown = uniform.unwrap_or(mean);
                let mixed = uniform.is_none();
                let scoped = ui::disable_unless_why(ui, enabled, dimmed, |ui| {
                    value_field(ui, size, Prefix::Icon(glyph), &mut shown, Scrub::whole(0.5), move |d| {
                        d.custom_formatter(move |v, _| {
                            if mixed {
                                "Mixed".to_string()
                            } else {
                                crate::ui::number(2)(v, 0..=0)
                            }
                        })
                    })
                });
                if !enabled {
                    continue;
                }
                let resp = scoped.inner.on_hover_text(live);
                // Building costs an operation per member, so skip it while idle.
                if !ui::interacting(&resp) {
                    continue;
                }
                let tx = if on_points {
                    self.point_spacing_tx(axis, shown)
                } else {
                    self.spacing_tx(axis, shown)
                };
                self.named_valve("Spacing", glyph, &resp, tx);
            }
        });
    }
}

impl MastikApp {
    // --- multi-selection actions ------------------------------------------
    /// The box the selection aligns against: the key layer's box when one is
    /// designated, the selection's union when several layers are picked and none
    /// is, and the container's box when there is one. `None` for a lone top-level
    /// layer, where the only candidate is the whole document.
    pub(crate) fn align_target(&self) -> Option<mastik_core::kurbo::Rect> {
        self.align_target_in(&self.session.doc, &self.session.resolved)
    }
    /// [`Self::align_target`] measured on `doc` and `res`: the drawn document
    /// inside `EditorSession::as_drawn`, so in Motion mode the target is the box
    /// the playhead draws.
    fn align_target_in(
        &self,
        doc: &mastik_core::Document,
        res: &mastik_core::Resolved,
    ) -> Option<mastik_core::kurbo::Rect> {
        let ids = build::outermost(doc, self.session.selection.ids());
        match ids.len() {
            0 => None,
            1 => {
                let parent = doc.get(ids[0]).and_then(|n| n.parent())?;
                if parent == self.session.page {
                    return None;
                }
                res.world_bounds(parent)
            }
            // The key must survive `outermost`: a key nested in another selected layer is
            // no operand, and aligning to a box inside a member moves its ancestor oddly.
            _ => match self.session.selection.key().filter(|k| ids.contains(k)) {
                Some(key) => res.world_bounds(key),
                None => ids
                    .iter()
                    .filter_map(|id| res.world_bounds(*id))
                    .reduce(|a, b| a.union(b)),
            },
        }
    }
    /// Align the selection along one axis, against [`Self::align_target`]; centres
    /// align by weight while the Align card's visual-centre toggle is on
    /// ([`Self::align_visual_centres`]).
    pub(crate) fn align(&mut self, axis: Axis, edge: Edge) {
        if self.align_visual && edge == Edge::Mid {
            self.align_visual_centres(axis);
            return;
        }
        let ids = self.session.selection.ids().to_vec();
        let tx = self
            .session
            .as_drawn(|doc, res| match self.align_target_in(doc, res) {
                Some(target) => build::align(doc, res, &ids, target, axis, edge),
                None => Transaction(Vec::new()),
            });
        if !tx.0.is_empty() && self.commit_edit(tx) {
            self.session.info("Aligned");
        }
    }
    /// Put each selected layer's visual centre ([`mastik_core::centroid`]) where its
    /// box centre would go: the container's centre for a lone layer, the key layer's
    /// visual centre with a key, the selection's centre line otherwise. Text is
    /// measured by its box, and the status line says how many were.
    fn align_visual_centres(&mut self, axis: Axis) {
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        // Measured where the playhead draws the layers (`as_drawn`).
        let mut text = None;
        let tx = self.session.as_drawn(|doc, res| {
            let Some(target) = self.align_target_in(doc, res) else {
                return Transaction(Vec::new());
            };
            let key = self
                .session
                .selection
                .key()
                .filter(|k| ids.len() > 1 && ids.contains(k));
            let at = key
                .and_then(|k| mastik_core::centroid::visual_centre(doc, res, k))
                .map_or(target.center(), |c| c.at());
            let at = match axis {
                Axis::X => at.x,
                Axis::Y => at.y,
            };
            let (tx, said) = mastik_core::centroid::align(doc, res, &ids, at, axis);
            text = Some(said);
            tx
        });
        let Some(text) = text else {
            return;
        };
        // The layers the step moves: not the key, nor one already in place.
        let subjects = tx.subjects();
        let moved = ids.iter().filter(|id| subjects.contains(id)).count();
        self.session
            .name_step("Align visual centres", icon::VISUAL_CENTRE);
        if tx.0.is_empty() || !self.commit_edit(tx) {
            self.session.forget_step_name();
            return;
        }
        self.session.info(visual_align_status(moved, text));
    }
    /// Mirror the selection across the centreline of the box it occupies, or a set
    /// across the lines through its placed origin, which stays where it is.
    pub(crate) fn flip(&mut self, axis: Axis) {
        let ids = self.session.selection.ids().to_vec();
        // The placed origin is measured on the drawn set the mirror acts on.
        let mut about = None;
        let tx = self.session.as_drawn(|doc, res| {
            about = self.session.selection_pivot_world_in(doc, res);
            match about {
                Some(p) => build::flip_about(doc, res, &ids, axis, p),
                None => build::flip(doc, res, &ids, axis),
            }
        });
        let before = self.session.selection_turn_state();
        if !tx.0.is_empty() && self.commit_edit(tx) {
            if let Some(p) = about {
                // Kept on the drawn box the origin was read from.
                let mut drawn = None;
                self.session.as_drawn(|doc, res| {
                    drawn = self.session.selection_resize_box_in(doc, res);
                    Transaction(Vec::new())
                });
                if let Some(b) = drawn {
                    self.session.keep_selection_pivot_on(p, b);
                }
                self.session.note_selection_turn(before);
            }
            self.session.info(match axis {
                Axis::X => "Flipped horizontally",
                Axis::Y => "Flipped vertically",
            });
        }
    }
    /// Space the selection evenly along one axis.
    pub(crate) fn distribute(&mut self, axis: Axis) {
        let ids = self.session.selection.ids().to_vec();
        let tx = self
            .session
            .as_drawn(|doc, res| build::distribute(doc, res, &ids, axis));
        if tx.0.is_empty() {
            self.session.info("Already evenly spaced");
            return;
        }
        if self.commit_edit(tx) {
            self.session.info("Distributed");
        }
    }
    /// Lay the selection out as the grid it is roughly in (`build::tidy_up`).
    pub(crate) fn tidy_up(&mut self) {
        let ids = self.session.selection.ids().to_vec();
        if ids.len() < 2 {
            self.session.info("Select two or more layers to tidy");
            return;
        }
        // As drawn, as `distribute` is: in Motion mode the playhead's pose.
        let tx = self
            .session
            .as_drawn(|doc, res| build::tidy_up(doc, res, &ids));
        if tx.0.is_empty() {
            self.session.info("Already tidy");
            return;
        }
        if self.commit_edit(tx) {
            self.session.info("Tidied up");
        }
    }
    /// The transaction one numeric-spacing edit produces for the layer subject
    /// (`build::distribute_spacing`, held at the key layer).
    ///
    /// Read off the committed tree as drawn, as `resize_tx` does: the target is
    /// absolute, so a base re-derived from the scrub's own preview would
    /// compound, and in Motion mode the gaps are the playhead's.
    pub(crate) fn spacing_tx(&self, axis: Axis, gap: f64) -> Transaction {
        let ids = self.session.selection.ids().to_vec();
        let key = self.session.selection.key();
        self.session
            .as_drawn(|doc, res| build::distribute_spacing(doc, res, &ids, axis, key, gap))
    }
}

/// The status line after aligning `layers` by visual centre, `text` of them text
/// measured by its box: *Aligned 3 layers; 1 text layer by its box*.
fn visual_align_status(layers: usize, text: usize) -> String {
    if text == 0 {
        return "Aligned".into();
    }
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let whose = if text == 1 { "its" } else { "their" };
    format!(
        "Aligned {layers} layer{}; {text} text layer{} by {whose} box",
        s(layers),
        s(text)
    )
}

/// The gaps the spacing field shows over the selection, read through the preview.
///
/// A scrubbed field re-reads its base every frame, so a base from the committed
/// tree cannot move while the drag previews. An edit computed from a fixed origin
/// (`MastikApp::spacing_tx`) wants the committed tree. Free for headless tests.
pub(crate) fn layer_spacings(session: &EditorSession, axis: Axis) -> Vec<f64> {
    let boxes: Vec<mastik_core::kurbo::Rect> =
        build::outermost(&session.doc, session.selection.ids())
            .into_iter()
            .filter_map(|id| session.preview_world_bounds(id))
            .collect();
    build::gaps_along(&boxes, axis)
}

/// What the spacing field shows, and what a drag on it starts from.
///
/// The first is `None` (Mixed) unless every gap agrees to the precision the field
/// prints (half its last digit); the second is the mean. Not [`Spread`]: that
/// agrees by `PartialEq` (Mixed forever over dragged gaps).
pub(crate) fn shown_gap(gaps: &[f64]) -> (Option<f64>, f64) {
    /// Half of the last digit `ui::number(2)` prints.
    const SAME: f64 = 0.005;
    if gaps.is_empty() {
        return (None, 0.0);
    }
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    let (lo, hi) = gaps
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), g| {
            (lo.min(*g), hi.max(*g))
        });
    ((hi - lo < SAME).then_some(mean), mean)
}

#[cfg(test)]
mod spacing_readout_tests {
    //! Which tree the spacing field reads. `EditorSession` is device-free, so this is
    //! testable where the panel that draws the field is not.

    use super::layer_spacings;
    use crate::session::EditorSession;
    use mastik_core::build::Axis;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::{NodeId, NodeKind, Operation, Transaction, build};

    /// Three 10-wide rects at x = 0, 30 and 60 inside the starter artboard, all
    /// selected — two gaps of 20.
    fn three_selected() -> (EditorSession, Vec<NodeId>) {
        let mut s = EditorSession::new();
        let parent = s.doc.get(s.doc.first_page()).unwrap().children()[0];
        let mut made = Vec::new();
        for (i, x) in [0.0, 30.0, 60.0].into_iter().enumerate() {
            let id = s.ids.mint();
            assert!(s.commit(Transaction(vec![Operation::CreateNode {
                id,
                parent,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(mastik_core::kurbo::Affine::translate((x, 0.0))),
                name: None,
            }])));
            made.push(id);
        }
        s.selection.set(made.clone());
        (s, made)
    }

    /// The spacing readout follows a live preview: a scrubbed field re-reads its base every frame,
    /// so a base from the committed tree would reset the gap each frame.
    #[test]
    fn the_spacing_readout_follows_a_live_preview_rather_than_the_committed_tree() {
        let (mut s, ids) = three_selected();
        assert_eq!(
            layer_spacings(&s, Axis::X),
            vec![20.0, 20.0],
            "the fixture should start at two gaps of 20"
        );

        let tx = build::distribute_spacing(&s.doc, &s.resolved, &ids, Axis::X, None, 40.0);
        assert!(!tx.0.is_empty(), "the preview transaction moved nothing");
        s.set_preview(&tx);

        let shown = layer_spacings(&s, Axis::X);
        assert!(
            shown.iter().all(|g| (g - 40.0).abs() < 1e-6),
            "the field would read {shown:?} while previewing 40 — the base cannot \
             move, so the scrub resets to the committed gap every frame"
        );
        assert_eq!(
            build::gaps_along(
                &ids.iter()
                    .filter_map(|id| s.resolved.world_bounds(*id))
                    .collect::<Vec<_>>(),
                Axis::X
            ),
            vec![20.0, 20.0],
            "the committed tree should not have moved"
        );
    }
}

#[cfg(test)]
mod align_card_tests {
    //! The Align card is drawn for every selection and dims what does not apply.
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::{Affine, Size};

    const AREA: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(280.0, 900.0),
    };

    /// Two rects side by side (x 0 and x 200), top-level or in a group, the right-hand one selected.
    ///
    /// The second rect gives the nested case somewhere to move to: a group of one child aligns to
    /// that child's own bounds and could not tell an inert card from a live one.
    fn app_with_pair(ctx: &egui::Context, in_group: bool) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let parent = if in_group {
            let g = ids.mint();
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id: g,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            }]))
            .expect("a group");
            g
        } else {
            root
        };
        let mut rect = |x: f64| {
            let id = ids.mint();
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id,
                parent,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((x, 0.0))),
                name: None,
            }]))
            .expect("a rect");
            id
        };
        let _left = rect(0.0);
        let right = rect(200.0);
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(right);
        (app, right)
    }

    /// The height the Align card occupies, drawn on the real panel.
    fn card_height(in_group: bool) -> f32 {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _) = app_with_pair(&ctx, in_group);
        let mut height = 0.0;
        // Two passes: ids and sizes settle on the first.
        for _ in 0..2 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(AREA),
                    ..Default::default()
                },
                |ui| {
                    let before = ui.min_rect().height();
                    app.inspector_align(ui);
                    height = ui.min_rect().height() - before;
                },
            );
        }
        height
    }

    /// A lone top-level layer gets the same (dimmed) card height as a nested one, so the panel does not jump.
    #[test]
    fn a_lone_top_level_layer_gets_the_same_card_as_a_nested_one() {
        let (top, nested) = (card_height(false), card_height(true));
        assert!(
            top > 0.0 && nested > 0.0,
            "the Align card should be drawn for both: {top} at the top level, \
             {nested} inside a group"
        );
        assert_eq!(
            top, nested,
            "the same card, dimmed or live: {top} at the top level against \
             {nested} inside a group"
        );
    }

    /// A frame picked with its own children draws the dimmed card too: `inspector` routes on the
    /// raw selection length (three) while `align_target` measures after `build::outermost` (one).
    #[test]
    fn a_frame_selected_with_its_children_dims_the_card_too() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, right) = app_with_pair(&ctx, true);
        let group = app
            .session
            .doc
            .get(right)
            .and_then(|n| n.parent())
            .expect("the pair's group");
        let kids = app
            .session
            .doc
            .get(group)
            .map(|n| n.children().to_vec())
            .expect("two children");
        assert_eq!(kids.len(), 2, "the fixture should hold two rects");
        let mut ids = vec![group];
        ids.extend(kids);
        app.session.selection.set(ids);
        assert_eq!(
            app.session.selection.len(),
            3,
            "the panel routes on this count, and it has to be the multi one"
        );

        let mut height = 0.0;
        for _ in 0..2 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(AREA),
                    ..Default::default()
                },
                |ui| {
                    let before = ui.min_rect().height();
                    app.inspector_align(ui);
                    height = ui.min_rect().height() - before;
                },
            );
        }
        assert!(
            height > 0.0,
            "the Align card should be drawn for a frame and its children too"
        );
    }

    /// `MastikApp::align` refuses with no target, so the dimmed card is inert; the nested half is
    /// the control that proves align works at all. It pins the guard in `align`, not the card.
    #[test]
    fn align_moves_a_nested_layer_and_leaves_a_top_level_one_alone() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);

        let (mut app, id) = app_with_pair(&ctx, false);
        let before = app.session.resolved.world_bounds(id);
        app.align(Axis::X, Edge::Min);
        assert_eq!(
            app.session.resolved.world_bounds(id),
            before,
            "a top-level layer has no target, so Align left must do nothing"
        );

        let (mut app, id) = app_with_pair(&ctx, true);
        app.align(Axis::X, Edge::Min);
        assert_eq!(
            app.session.resolved.world_bounds(id).map(|b| b.min_x()),
            Some(0.0),
            "inside a group the same press should land it on the group's left edge"
        );
    }

    /// A 24-unit frame holding a filled play triangle 7 × 8 at (8, 8), and a filled
    /// square beside it; the triangle is selected.
    fn app_with_play(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(2);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let (frame, play, square) = (ids.mint(), ids.mint(), ids.mint());
        let mut path = mastik_core::kurbo::BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((7.0, 4.0));
        path.line_to((0.0, 8.0));
        path.close_path();
        let fill = |id| Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                visible: true,
            }]),
        };
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(24.0, 24.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: play,
                parent: frame,
                index: 0,
                kind: NodeKind::Path {
                    path,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: mastik_core::symmetry::PathMirror::NONE,
                },
                transform: Some(Affine::translate((8.0, 8.0))),
                name: None,
            },
            fill(play),
            Operation::CreateNode {
                id: square,
                parent: frame,
                index: 1,
                kind: NodeKind::Rect {
                    size: Size::new(4.0, 4.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((18.0, 2.0))),
                name: None,
            },
            fill(square),
        ]))
        .expect("the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(play);
        (app, play, square)
    }

    fn centroid_of(app: &MastikApp, id: NodeId) -> Point {
        let (doc, res) = (&app.session.doc, &app.session.resolved);
        mastik_core::centroid::visual_centre(doc, res, id)
            .expect("a centre")
            .at()
    }

    /// With the toggle on, *Align centres* puts a lone triangle's centroid on its
    /// frame's centre, a third of its width from the flat side; off, its box's.
    ///
    /// flip: `align` ignoring `align_visual` → fails at "the centroid on the centre".
    #[test]
    fn align_centres_by_weight_while_the_toggle_is_on() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, play, _) = app_with_play(&ctx);
        app.align_visual = true;
        app.align(Axis::X, Edge::Mid);
        let at = centroid_of(&app, play).x;
        assert!((at - 12.0).abs() < 1e-6, "the centroid on the centre: {at}");
        let box_x = app.session.resolved.world_bounds(play).unwrap().center().x;
        assert!((box_x - (12.0 + 3.5 - 7.0 / 3.0)).abs() < 1e-6, "{box_x}");

        // Edges are about boxes, so the toggle leaves them alone.
        app.align(Axis::X, Edge::Min);
        let left = app.session.resolved.world_bounds(play).unwrap().min_x();
        assert!(left.abs() < 1e-9, "{left}");

        app.align_visual = false;
        app.align(Axis::X, Edge::Mid);
        let box_x = app.session.resolved.world_bounds(play).unwrap().center().x;
        assert!((box_x - 12.0).abs() < 1e-9, "off, the box: {box_x}");
    }

    /// With a key layer, the others' centroids go to the key's, and only they are
    /// marked on the canvas: the key's centre is the target, not a mover.
    #[test]
    fn a_key_layer_is_the_target_and_not_marked() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, play, square) = app_with_play(&ctx);
        app.session.selection.set(vec![play, square]);
        app.session.selection.set_key(square);
        app.align_visual = true;
        assert_eq!(app.visual_centre_marks(), vec![centroid_of(&app, play)]);
        // Another key, with the document and selection unchanged, marks again.
        // flip: `visual_centre_marks` keyed without the key → fails here.
        app.session.selection.set_key(play);
        assert_eq!(app.visual_centre_marks(), vec![centroid_of(&app, square)]);
        app.session.selection.set_key(square);

        app.align(Axis::Y, Edge::Mid);
        let (p, s) = (centroid_of(&app, play), centroid_of(&app, square));
        assert!(
            (p.y - s.y).abs() < 1e-6 && (s.y - 4.0).abs() < 1e-9,
            "{p:?} {s:?}"
        );
        // Weighed again once the document moved.
        assert_eq!(app.visual_centre_marks(), vec![p]);
    }

    /// Past `VISUAL_MARKS_MAX` layers to weigh none is marked, whether they are
    /// selected or held in one selected group; at the cap each is marked.
    ///
    /// flip: `visual_centre_marks` capping on the outermost count → fails at "a
    /// group of 101".
    #[test]
    fn the_marks_stop_past_the_layers_they_would_weigh() {
        use crate::canvas::VISUAL_MARKS_MAX;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(2);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let (frame, group) = (ids.mint(), ids.mint());
        let square = |id, parent, index: usize| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(4.0, 4.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((index as f64 * 8.0, 0.0))),
            name: None,
        };
        let mut ops = vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(2000.0, 2000.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: group,
                parent: frame,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((0.0, 100.0))),
                name: None,
            },
        ];
        let n = VISUAL_MARKS_MAX + 1;
        let loose: Vec<NodeId> = (0..n).map(|_| ids.mint()).collect();
        let held: Vec<NodeId> = (0..n).map(|_| ids.mint()).collect();
        ops.extend(
            loose
                .iter()
                .enumerate()
                .map(|(i, id)| square(*id, frame, i + 1)),
        );
        ops.extend(held.iter().enumerate().map(|(i, id)| square(*id, group, i)));
        doc.apply(&Transaction(ops)).expect("the fixture");
        app.session.adopt_document(doc, None);
        app.align_visual = true;

        app.session.selection.set(loose.clone());
        assert!(app.visual_centre_marks().is_empty(), "101 selected");
        app.session
            .selection
            .set(loose[..VISUAL_MARKS_MAX].to_vec());
        assert_eq!(
            app.visual_centre_marks().len(),
            VISUAL_MARKS_MAX,
            "100 selected"
        );
        app.session.selection.set(vec![group]);
        assert!(app.visual_centre_marks().is_empty(), "a group of 101");
    }

    /// The marks hide while a drag or a scrub moves the selection: they are weighed
    /// on the committed document and would stay behind.
    ///
    /// flip: `visual_marks_shown` ignoring the drag → fails at "hidden while dragging".
    #[test]
    fn the_marks_hide_while_the_selection_moves() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, play, _) = app_with_play(&ctx);
        assert!(!app.visual_marks_shown(), "off with the toggle");
        app.align_visual = true;
        assert!(app.visual_marks_shown());
        app.doc_now.drag = crate::gesture::Drag::Move {
            anchor: Point::new(0.0, 0.0),
        };
        assert!(!app.visual_marks_shown(), "hidden while dragging");
        app.doc_now.drag = crate::gesture::Drag::None;
        let (doc, res) = (&app.session.doc, &app.session.resolved);
        let nudge = build::move_by_world(doc, res, &[play], Vec2::new(4.0, 0.0)).unwrap();
        app.session.set_preview(&nudge);
        assert!(
            app.session.has_gesture_preview(),
            "fixture: a gesture's preview"
        );
        assert!(!app.visual_marks_shown(), "hidden while a scrub previews");
    }

    /// The status line names the text layers measured by their box.
    #[test]
    fn the_status_names_the_text_that_fell_back() {
        assert_eq!(visual_align_status(3, 0), "Aligned");
        assert_eq!(
            visual_align_status(3, 1),
            "Aligned 3 layers; 1 text layer by its box"
        );
        assert_eq!(
            visual_align_status(2, 2),
            "Aligned 2 layers; 2 text layers by their box"
        );
    }
}
