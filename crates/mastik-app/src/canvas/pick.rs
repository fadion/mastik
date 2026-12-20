//! What a click on the canvas picks: the hit test as the playhead draws the page,
//! the leaf a click resolves to before group policy, occupied frames and their
//! edges, and the one chain every door asks.

use super::*;

impl MastikApp {
    /// The node a click at `world` resolves to, before group policy.
    ///
    /// [`hit_test`] minus occupied page frames, whose background passes presses to
    /// the marquee; an empty frame and the name tag ([`Self::frame_label_at`]) stay
    /// clickable. A frame inside another frame, a group or an instance is not
    /// skipped.
    pub(crate) fn pick_leaf(&self, world: Point) -> Option<NodeId> {
        self.leaf_of(&self.hits_at(world))
    }

    /// The whole layer a click at `world` names, as a click selects it: the
    /// leaf lifted to its outermost group or instance, else the innermost
    /// occupied frame whose empty part or edge is under `world`.
    pub(crate) fn pick_whole(&self, world: Point) -> Option<NodeId> {
        let hits = self.hits_at(world);
        match self.leaf_of(&hits) {
            Some(leaf) => {
                let chain = mastik_core::query::group_chain(&self.session.doc, leaf, None);
                Some(pick_from_chain(false, false, &chain, leaf))
            }
            None => hits
                .iter()
                .copied()
                .find(|id| self.is_occupied_frame(*id))
                .or_else(|| self.frame_edge_at(world)),
        }
    }

    /// Every layer under `world`, topmost first ([`hit_test`]).
    fn hits_at(&self, world: Point) -> Vec<NodeId> {
        self.posed_hits(world, self.pick_slop(), self.entered_group)
    }

    /// Every layer a drop at `world` lands on, topmost first: as the canvas
    /// picks, where the playhead draws each layer, with no slop and no group
    /// entered.
    pub(crate) fn drop_hits(&self, world: Point) -> Vec<NodeId> {
        self.posed_hits(world, 0.0, None)
    }

    /// [`Self::hits_at`] with its slop and entered group given.
    fn posed_hits(&self, world: Point, slop: f64, entered: Option<NodeId>) -> Vec<NodeId> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        // In Motion mode a layer is hit where the playhead draws it: each layer,
        // and each frame clipping it and mask cutting it, is tested with the
        // pointer carried back by the pose of its nearest moved ancestor (or
        // itself), and shown as the playhead shows it, so `hit_test`'s rules
        // hold on the drawn page.
        let carried: Vec<(NodeId, Point)> = self
            .session
            .posed()
            .into_iter()
            .filter_map(|p| {
                let committed = res.world_transform(p)?;
                let drawn = self.session.preview_world_transform(p)?;
                Some((p, committed * drawn.inverse() * world))
            })
            .collect();
        let at = |id: NodeId| {
            doc.self_and_ancestors(id)
                .find_map(|a| carried.iter().find(|(p, _)| *p == a).map(|(_, at)| *at))
                .unwrap_or(world)
        };
        let points: Vec<Point> = std::iter::once(world)
            .chain(carried.iter().map(|(_, p)| *p))
            .collect();
        mastik_core::query::hit_test_posed(
            res,
            doc,
            self.session.page,
            &points,
            slop,
            &at,
            &|id| self.session.shown_at_playhead(id),
            entered,
        )
    }

    /// [`Self::pick_leaf`] over hits already taken.
    fn leaf_of(&self, hits: &[NodeId]) -> Option<NodeId> {
        let doc = &self.session.doc;
        hits.iter().copied().find(|id| {
            // A chart picks whole, its parts never: the frame is the leaf. A
            // list frame is what `hit_test` answers for a copy, so a list
            // standing on the page is kept too.
            !self.is_occupied_frame(*id)
                || group_fence(doc, *id).is_some()
                || mastik_core::component::instance_root(doc, *id).is_some()
                || crate::app::is_chart(doc, *id)
                || doc.get(*id).is_some_and(|n| n.list().is_some())
        })
    }

    /// The picking allowance a hit test gets, in **world** units: [`PICK_SLOP_PX`]
    /// at the current zoom.
    pub(super) fn pick_slop(&self) -> f64 {
        f64::from(PICK_SLOP_PX) / self.points_per_world()
    }

    /// Logical points per world unit — what every pointer allowance is divided by.
    /// Points, not `camera.zoom`'s device pixels, so a target does not shrink as
    /// the display scale grows. Framing (`reveal_selection`'s margin) stays in
    /// device pixels.
    pub(crate) fn points_per_world(&self) -> f64 {
        self.session.camera.zoom.max(1e-6) / f64::from(self.canvas_ppp.max(1e-3))
    }

    /// A page frame with at least one layer in it — the case `pick_leaf` skips. A
    /// frame inside another frame or a group is picked as a group is.
    pub(super) fn is_occupied_frame(&self, id: NodeId) -> bool {
        let doc = &self.session.doc;
        mastik_core::query::is_page_frame(doc, id)
            && doc.get(id).is_some_and(|n| !n.children().is_empty())
    }

    /// A selected frame whose own box `world` falls in: dragging from inside it
    /// moves it, over its layers as over its empty parts, rather than grabbing a
    /// layer or starting a marquee. Not over a layer of another painted above
    /// it, which the pointer rings and the press grabs, nor in the corners a
    /// rotated frame's world bounds hold beyond its box. A layer painted
    /// *under* the frame (another frame's child it overlaps) never wins.
    pub(super) fn selected_frame_at(&self, world: Point) -> Option<NodeId> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let hits = self.hits_at(world);
        let leaf = self.leaf_of(&hits);
        let at = |id: NodeId| hits.iter().position(|h| *h == id);
        // Topmost first: a leaf hit after the frame is painted beneath it.
        let above = |l: NodeId, id: NodeId| match (at(l), at(id)) {
            (Some(l), Some(f)) => l < f,
            _ => true,
        };
        self.session.selection.ids().iter().copied().find(|id| {
            self.is_occupied_frame(*id)
                && leaf.is_none_or(|l| mastik_core::query::is_within(doc, l, *id) || !above(l, *id))
                && res
                    .world_transform(*id)
                    .zip(mastik_core::query::local_box(doc, res, *id))
                    .is_some_and(|(at, b)| b.contains(at.inverse() * world))
        })
    }

    /// An **occupied** frame whose border passes within [`FRAME_EDGE_PICK_PX`] of
    /// `world` — `context-menus.md` §2's C5. The edge, so the interior stays the
    /// marquee's. The band is the world box, so a rotated frame's is its
    /// axis-aligned bounds. `.rev()`: `artboards` is paint order, so the last of
    /// two nested matches is the inner one.
    pub(super) fn frame_edge_at(&self, world: Point) -> Option<NodeId> {
        let slop = f64::from(FRAME_EDGE_PICK_PX) / self.points_per_world();
        self.artboards().into_iter().rev().find(|id| {
            // `Selection::set_one` filters nothing; only the name tag takes a locked frame.
            self.is_occupied_frame(*id)
                && self.shown_visible(*id)
                && !mastik_core::query::is_effectively_locked(&self.session.doc, *id)
                && self.session.resolved.world_bounds(*id).is_some_and(|b| {
                    b.inflate(slop, slop).contains(world)
                        && !b.inflate(-slop, -slop).contains(world)
                })
        })
    }

    /// Whether `id` is on screen: it and every ancestor switched on, read through
    /// [`crate::session::EditorSession::display_node`] so the eye previews.
    /// Visibility only, not `locked`.
    pub(crate) fn shown_visible(&self, id: NodeId) -> bool {
        self.session
            .doc
            .self_and_ancestors(id)
            .all(|c| self.session.display_node(c).is_some_and(|n| n.visible()))
    }

    /// What a click at `screen` picks — the **one** chain every door uses
    /// (`context-menus.md` §2 C1, C5): the name tag (an occupied frame's handle,
    /// which [`Self::pick_leaf`] skips), then the leaf, then [`Self::frame_edge_at`]
    /// so a layer near a border wins. [`Self::begin_select_drag`] adds
    /// [`Self::selected_frame_at`], which this chain must not.
    pub(super) fn pick_at_pointer(
        &self,
        ui: &egui::Ui,
        screen: egui::Pos2,
        world: Point,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        self.frame_label_at(ui, screen, rect, ppp)
            .or_else(|| self.pick_leaf(world))
            .or_else(|| self.frame_edge_at(world))
    }
}

#[cfg(test)]
mod frame_edge_tests {
    //! An occupied frame is picked on its edge from every door (`context-menus.md` §2, C5).

    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, Operation, Transaction};

    /// A 200×200 frame at the origin holding one 10×10 rect, so it is occupied.
    fn fixture(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xED9E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        let inside = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::CreateNode {
                id: inside,
                parent: board,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((90.0, 90.0))),
                name: None,
            },
        ]))
        .expect("a frame with something in it");
        app.session.adopt_document(doc, None);
        (app, board, inside)
    }

    /// An occupied frame's border answers, its middle does not (`pick_leaf` skips it so a
    /// marquee can cross its contents), and its contents win their own pixels.
    /// flip: drop the `!…inflate(-slop)` term → fails at "the middle of a frame is not the frame".
    /// Dropping the `is_occupied_frame` term does not bite: this fixture's frame is occupied.
    #[test]
    fn a_frames_edge_is_pickable_and_its_middle_is_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (app, board, inside) = fixture(&ctx);
        assert!(
            app.is_occupied_frame(board),
            "the fixture must reach the state: an *empty* frame is a different rule"
        );
        let slop = app.pick_slop();
        assert!(
            slop > 0.0 && slop < 50.0,
            "the fixture must reach the state: a usable band at this zoom, got {slop}"
        );
        // Wider than a line's pick: six points either side is still the edge, ten in is not.
        let pt = 1.0 / app.points_per_world();
        for (at, what) in [
            (
                Point::new(100.0, 6.0 * pt),
                "six points inside the top border",
            ),
            (Point::new(100.0, -6.0 * pt), "six points outside it"),
        ] {
            assert_eq!(app.frame_edge_at(at), Some(board), "{what} is the edge");
        }
        assert_eq!(
            app.frame_edge_at(Point::new(100.0, 10.0 * pt)),
            None,
            "ten points inside is the interior"
        );

        for (at, what) in [
            (Point::new(100.0, slop / 2.0), "just inside the top border"),
            (Point::new(100.0, -slop / 2.0), "just outside it"),
            (Point::new(slop / 2.0, 100.0), "the left border"),
            (Point::new(200.0 - slop / 2.0, 100.0), "the right border"),
        ] {
            assert_eq!(
                app.frame_edge_at(at),
                Some(board),
                "{what} is the frame's edge"
            );
        }

        assert_eq!(
            app.frame_edge_at(Point::new(100.0, 100.0)),
            None,
            "the middle of a frame is not the frame — which is what `pick_leaf` \
             skipping an occupied frame exists for, and what widening the chain \
             with `selected_frame_at` would have broken"
        );
        assert_eq!(
            app.frame_edge_at(Point::new(-50.0, -50.0)),
            None,
            "and neither is empty canvas well outside it"
        );

        assert_eq!(
            app.pick_leaf(Point::new(95.0, 95.0)),
            Some(inside),
            "control: the rect inside the frame is picked as itself"
        );
    }

    /// The frame edge is reached through the `pick_at_pointer` chain, not just `frame_edge_at`;
    /// the point comes from `to_screen` so `frame_label_at` cannot answer first.
    /// flip: delete the `.or_else(|| self.frame_edge_at(world))` link → fails at "the border is reached through the chain".
    #[test]
    fn a_frames_edge_is_reached_through_the_shipped_chain() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (app, board, inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let slop = app.pick_slop();

        let _ = ctx.run_ui(Default::default(), |ui| {
            let edge = Point::new(100.0, slop / 2.0);
            assert_eq!(
                app.pick_at_pointer(ui, app.to_screen(edge, rect, 1.0), edge, rect, 1.0),
                Some(board),
                "the border is reached through the chain, not just through the \
                 helper"
            );
            let middle = Point::new(150.0, 150.0);
            assert_eq!(
                app.pick_at_pointer(ui, app.to_screen(middle, rect, 1.0), middle, rect, 1.0),
                None,
                "control: the interior is still not the frame, so the link did \
                 not widen into `selected_frame_at`'s answer"
            );
            let over = Point::new(95.0, 95.0);
            assert_eq!(
                app.pick_at_pointer(ui, app.to_screen(over, rect, 1.0), over, rect, 1.0),
                Some(inside),
                "control: contents still win their own pixels"
            );
        });
    }

    /// A locked or hidden frame is not selectable by its border (`Selection::set_one`
    /// filters nothing); each case first asserts the border answers.
    /// flip: delete the lock term, keep `shown_visible` → fails on the locked case only.
    #[test]
    fn a_locked_or_hidden_frames_edge_is_not_pickable() {
        for (what, op) in [
            ("locked", |id| Operation::SetLocked { id, locked: true }),
            ("hidden", |id| Operation::SetVisible { id, visible: false }),
        ] as [(&str, fn(NodeId) -> Operation); 2]
        {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, board, _inside) = fixture(&ctx);
            let slop = app.pick_slop();
            let edge = Point::new(100.0, slop / 2.0);
            assert_eq!(
                app.frame_edge_at(edge),
                Some(board),
                "control ({what}): the fixture must reach the band before the \
                 flag is set, or this test passes for the wrong reason"
            );
            app.session
                .commit(Transaction(vec![op(board)]))
                .then_some(())
                .expect("the flag is settable");
            assert_eq!(
                app.frame_edge_at(edge),
                None,
                "a {what} frame is not selectable by its border"
            );
        }
    }

    /// A press on the border grabs the frame as a click selects it, and keeps
    /// `entered_group`; the frame starts unselected, or `selected_frame_at` would answer.
    /// flip: delete the fourth link of `begin_select_drag` → fails at the drag-arm assertion.
    #[test]
    fn a_press_on_a_frames_edge_grabs_it_rather_than_starting_a_marquee() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, _inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let slop = app.pick_slop();
        let edge = Point::new(100.0, slop / 2.0);
        assert!(
            !app.session.selection.contains(board),
            "the fixture must reach the state: with the frame already selected, \
             `selected_frame_at` answers and there is nothing to show"
        );
        app.entered_group = Some(board);

        let screen = app.to_screen(edge, rect, 1.0);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });

        assert!(
            matches!(app.doc_now.drag, Drag::Move { .. }),
            "a press on the border grabs the frame rather than starting a marquee"
        );
        assert!(
            app.session.selection.contains(board),
            "and selects it, like the click does"
        );
        assert_eq!(
            app.entered_group,
            Some(board),
            "and does not clear the entered group, which only the marquee arm does"
        );
    }

    /// A drag pressed on a layer with Ctrl held draws a marquee, leaving the
    /// layer unselected; without Ctrl the same press moves it.
    /// flip: `begin_select_drag` not reading Ctrl → fails at "a marquee".
    #[test]
    fn a_ctrl_drag_on_a_layer_draws_a_marquee() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _, inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        let press = |app: &mut MastikApp, modifiers: egui::Modifiers| {
            app.doc_now.drag = Drag::None;
            app.session.selection.clear();
            let input = crate::input::with_modifiers(egui::RawInput::default(), modifiers);
            let _ = ctx.run_ui(input, |ui| {
                app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
            });
        };
        press(&mut app, egui::Modifiers::NONE);
        assert!(
            matches!(app.doc_now.drag, Drag::Move { .. }) && app.session.selection.contains(inside),
            "fixture: a plain press grabs the layer"
        );
        press(&mut app, egui::Modifiers::COMMAND);
        assert!(
            matches!(app.doc_now.drag, Drag::Marquee { .. }),
            "a marquee"
        );
        assert!(app.session.selection.is_empty(), "the layer is not grabbed");
    }

    /// A drag pressed on a layer inside a selected page frame moves the frame,
    /// the layer left unselected.
    /// flip: `begin_select_drag` asking `pick_leaf` before `selected_frame_at`
    /// → fails at "the frame stays the selection".
    #[test]
    fn a_drag_over_a_selected_frames_layer_moves_the_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, inside) = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        assert!(
            app.pick_leaf(Point::new(95.0, 95.0)) == Some(inside),
            "fixture: the press lands on the layer"
        );
        app.session.selection.set_one(board);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });
        assert!(matches!(app.doc_now.drag, Drag::Move { .. }), "a move");
        assert_eq!(
            app.session.selection.ids(),
            [board],
            "the frame stays the selection"
        );
    }

    /// A drag pressed on a loose layer painted above a selected page frame grabs
    /// that layer, as the pointer's ring promised, not the frame.
    /// flip: `selected_frame_at` ignoring the leaf under the press → fails at
    /// "the layer above is grabbed".
    #[test]
    fn a_drag_over_a_layer_above_a_selected_frame_grabs_the_layer() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, _) = fixture(&ctx);
        let page = app.session.page;
        let above = app.session.ids.mint();
        let top = app.session.doc.get(page).unwrap().children().len();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: above,
            parent: page,
            index: top,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((85.0, 85.0))),
            name: Some("Badge".into()),
        }])));
        assert_eq!(
            app.pick_leaf(Point::new(95.0, 95.0)),
            Some(above),
            "fixture: the press lands on the loose layer"
        );
        app.session.selection.set_one(board);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });
        assert_eq!(
            app.session.selection.ids(),
            [above],
            "the layer above is grabbed"
        );
    }

    /// A drag pressed on a selected page frame's empty part, over a layer of
    /// another frame painted beneath it, moves the selected frame.
    /// flip: `selected_frame_at` without its paint-order test → fails at "the
    /// selected frame keeps the press".
    #[test]
    fn a_drag_over_a_layer_beneath_a_selected_frame_keeps_the_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, _) = fixture(&ctx);
        let page = app.session.page;
        let (under, hidden) = (app.session.ids.mint(), app.session.ids.mint());
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: under,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((-100.0, -100.0))),
                name: None,
            },
            Operation::CreateNode {
                id: hidden,
                parent: under,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((110.0, 110.0))),
                name: None,
            },
        ])));
        assert_eq!(
            app.pick_leaf(Point::new(20.0, 20.0)),
            Some(hidden),
            "fixture: the press lands over the layer beneath"
        );
        app.session.selection.set_one(board);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(20.0, 20.0), rect, 1.0);
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
        });
        assert_eq!(
            app.session.selection.ids(),
            [board],
            "the selected frame keeps the press"
        );
    }

    /// A press inside the selected slice, over the rect, moves the slice; with the
    /// slice let go the same press passes through to the rect.
    /// flip: `begin_select_drag` without its selected-slice arm → fails at "keeps the slice".
    #[test]
    fn a_press_inside_the_selected_slice_moves_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, board, inside) = fixture(&ctx);
        let slice = app.session.ids.mint();
        let tx = edit::create_slice(
            slice,
            board,
            1,
            Affine::IDENTITY,
            Point::new(50.0, 50.0),
            Point::new(150.0, 150.0),
        );
        assert!(app.session.commit(tx), "the slice is cut");
        app.session.selection.set_one(slice);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let screen = app.to_screen(Point::new(95.0, 95.0), rect, 1.0);
        let press = |app: &mut MastikApp| {
            app.doc_now.drag = Drag::None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                app.begin_select_drag(ui, screen, rect, 1.0, &None, false);
            });
        };

        press(&mut app);
        assert!(matches!(app.doc_now.drag, Drag::Move { .. }));
        assert_eq!(
            app.session.selection.single(),
            Some(slice),
            "keeps the slice"
        );

        app.session.selection.clear();
        press(&mut app);
        assert_eq!(
            app.session.selection.single(),
            Some(inside),
            "passes through"
        );
    }
}

#[cfg(test)]
mod pointer_allowance_tests {
    //! A pointer allowance is the same number of points at every display scale.
    use crate::app::MastikApp;
    use mastik_core::kurbo::Point;

    /// The pick band measured on screen through `to_screen` (not `pick_slop * points_per_world`,
    /// which is circular) at 100, 125, 150 and 200%, plus the snap tolerance.
    /// flip: `points_per_world` answers `camera.zoom` alone → fails at 125%.
    #[test]
    fn the_pick_band_is_four_points_at_every_display_scale() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.session.camera.zoom = 1.0;
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            app.canvas_ppp = ppp;
            let slop = app.pick_slop();
            let a = app.to_screen(Point::new(0.0, 0.0), rect, ppp);
            let b = app.to_screen(Point::new(slop, 0.0), rect, ppp);
            let points = (b.x - a.x).abs();
            assert!(
                (points - 4.0).abs() < 1e-3,
                "at {}% the band is {points} points, and it is 4 at every scale",
                ppp * 100.0
            );
            assert_eq!(
                app.snapping(&[]).zoom,
                app.points_per_world(),
                "and snapping's tolerance scale is the same conversion"
            );
        }
    }
}
