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
                let chain = mastik_core::group_chain(&self.session.doc, leaf, None);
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
            self.pick_slop(),
            &at,
            &|id| self.session.shown_at_playhead(id),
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
                && !mastik_core::is_effectively_locked(&self.session.doc, *id)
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
