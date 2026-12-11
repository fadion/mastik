//! What a drag snaps to: the sources the **Snap** menu admits (shapes as the
//! playhead draws them, guides and layout-grid tracks, baselines, visual centres),
//! the outlines a dragged point can land on, and the snapped move.

use super::*;

impl MastikApp {
    /// The snap sources the top bar's **Snap** menu currently admits, with
    /// `moving` excluded from the shape targets. A toggle that is off contributes
    /// an empty candidate list ([`snap::Snapping`]); no modifier switches snapping off.
    pub(crate) fn snapping(&self, moving: &[NodeId]) -> snap::Snapping {
        let zoom = self.points_per_world();
        let view = self.session.camera.viewport(self.canvas_px).view;
        snap::Snapping {
            targets: if self.switches.snap_shapes {
                self.shape_targets(moving, view)
            } else {
                Vec::new()
            },
            // A moved box's row and column, which only `snapped_move` knows.
            beyond: Vec::new(),
            outlines: snap::Outlines::default(),
            guides: if self.switches.snap_guides {
                let mut lines = self.guide_lines();
                let grids = self.layout_grid_lines(moving);
                lines.x.extend(grids.x);
                lines.y.extend(grids.y);
                lines
            } else {
                snap::GuideLines::default()
            },
            baselines: if self.switches.snap_baselines {
                self.baseline_lines(moving, view)
            } else {
                Vec::new()
            },
            pixel: self.switches.snap_grid,
            zoom,
            tolerance_px: f64::from(self.prefs.canvas.snap_px()),
            // The moved layers' centres, which only `snapped_move` knows.
            visual: Vec::new(),
        }
    }

    /// [`snap::targets`] as the canvas draws them: in Motion mode a layer the
    /// playhead moves, and everything under it, is a target where it is drawn
    /// rather than where it is stored.
    fn shape_targets(&self, moving: &[NodeId], view: KRect) -> Vec<KRect> {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let posed = self.session.posed();
        if posed.is_empty() {
            return snap::targets(doc, res, self.session.page, moving, view, SNAP_TARGET_LIMIT);
        }
        let mut skip = moving.to_vec();
        skip.extend(posed.iter().copied());
        let mut out = snap::targets(doc, res, self.session.page, &skip, view, SNAP_TARGET_LIMIT);
        let moving = snap::moving_set(moving);
        for id in mastik_core::build::subtree_nodes(doc, &posed) {
            if out.len() >= SNAP_TARGET_LIMIT {
                break;
            }
            if snap::is_moving(doc, id, &moving) || !doc.shown(id) {
                continue;
            }
            if let Some(b) = self
                .session
                .playhead_bounds(id)
                .filter(|b| b.overlaps(view))
            {
                out.push(b);
            }
        }
        out
    }

    /// The visual centres of the selection's outermost layers, which a move snaps
    /// by while the Align card aligns by them ([`snap::Snapping::visual`]): weighed
    /// on the committed document, each carried to where the playhead draws its
    /// layer, once per revision, shaping, playhead and selection, and not at all
    /// past [`VISUAL_MARKS_MAX`] layers to weigh, as the canvas's marks.
    pub(super) fn visual_snap_centres(&self) -> Vec<Point> {
        if !self.align_visual {
            return Vec::new();
        }
        let rev = self.session.revision();
        let shaped = self.session.shaped();
        let pose = self.session.motion_at();
        let ids = self.session.selection.ids();
        let mut cache = self.visual_snap.borrow_mut();
        if let Some(m) = cache.as_ref()
            && m.rev == rev
            && m.shaped == shaped
            && m.pose == pose
            && m.ids == ids
        {
            return m.marks.clone();
        }
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let members = mastik_core::build::outermost(doc, ids);
        let marks: Vec<Point> = match visual_marks_weight(doc, res, &members) > VISUAL_MARKS_MAX {
            true => Vec::new(),
            false => members
                .iter()
                .filter_map(|id| {
                    let at = mastik_core::centroid::visual_centre(doc, res, *id)?.at();
                    Some(match self.session.unposing(*id) {
                        Some(u) => u.inverse() * at,
                        None => at,
                    })
                })
                .collect(),
        };
        *cache = Some(VisualMarks {
            rev,
            shaped,
            pose,
            ids: ids.to_vec(),
            key: None,
            marks: marks.clone(),
        });
        marks
    }

    /// [`Self::snapping`] for a dragged **point** near `near`, with the outlines it can
    /// land on ([`snap::Outlines`]): the anchors, centres and segments of the shapes in
    /// view outside `moving`, and of `own`'s path, the one being edited, its anchors
    /// but the moving ones and its segments but those touching them. Under *Snap to
    /// shapes*, as the boxes are.
    pub(crate) fn point_snapping(
        &self,
        moving: &[NodeId],
        own: Option<(NodeId, &[PointRef])>,
        near: Point,
    ) -> snap::Snapping {
        let mut s = self.snapping(moving);
        if !self.switches.snap_shapes {
            return s;
        }
        // As far as a hint reaches, which is further than a snap.
        let reach = s.hint_px() / self.points_per_world();
        let reach = KRect::from_center_size(near, (2.0 * reach, 2.0 * reach));
        let out = &mut s.outlines;
        let keep = |seg: PathSeg, out: &mut snap::Outlines| {
            if snap::reaches(seg, reach) {
                out.segments.push(seg);
            }
        };
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let view = self.session.camera.viewport(self.canvas_px).view;
        let mut taken = 0;
        let moving_ids = snap::moving_set(moving);
        for id in mastik_core::query::nodes_in_view(res, self.session.page, view) {
            if snap::is_moving(doc, id, &moving_ids) || !doc.shown(id) {
                continue;
            }
            let Some(path) = res.local_path(doc, id) else {
                continue;
            };
            let Some(world) = res.world_transform(id) else {
                continue;
            };
            let path = world * path;
            for el in path.elements() {
                match el {
                    PathEl::MoveTo(p) | PathEl::LineTo(p) => out.anchors.push(*p),
                    PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => out.anchors.push(*p),
                    PathEl::ClosePath => {}
                }
            }
            for seg in path.segments() {
                keep(seg, out);
            }
            out.centres.extend(res.world_bounds(id).map(|b| b.center()));
            taken += 1;
            if taken >= SNAP_TARGET_LIMIT {
                break;
            }
        }
        if let Some((id, points)) = own
            && let Some((_, subpaths)) = self.edited_subpaths(id)
        {
            for (s_i, sub) in subpaths.iter().enumerate() {
                for (a_i, a) in sub.anchors.iter().enumerate() {
                    if !points.contains(&(s_i, a_i)) {
                        out.anchors.push(a.at);
                    }
                    let Some((from, to)) = edit::segment_ends(&subpaths, (s_i, a_i)) else {
                        continue;
                    };
                    if points.contains(&from) || points.contains(&to) {
                        continue;
                    }
                    let (p, q) = (
                        &subpaths[from.0].anchors[from.1],
                        &subpaths[to.0].anchors[to.1],
                    );
                    let seg = match p.out == Vec2::ZERO && q.back == Vec2::ZERO {
                        true => PathSeg::Line(mastik_core::kurbo::Line::new(p.at, q.at)),
                        false => edit::segment_cubic(&subpaths, (s_i, a_i)).map_or(
                            PathSeg::Line(mastik_core::kurbo::Line::new(p.at, q.at)),
                            PathSeg::Cubic,
                        ),
                    };
                    keep(seg, out);
                }
            }
        }
        s
    }

    /// The edges of every visible layout-grid track, in world space, for
    /// [`snap::Snapping`]'s guide source: drawn lines, as ruler guides are, so a match
    /// needs no mark of its own. Empty while layout grids are hidden. A frame being
    /// carried is skipped, its grid moving with it, and so is one turned off the axes:
    /// snapping is axis-aligned.
    fn layout_grid_lines(&self, moving: &[NodeId]) -> snap::GuideLines {
        let mut out = snap::GuideLines::default();
        if !self.switches.layout_grids {
            return out;
        }
        let doc = &self.session.doc;
        let moving = snap::moving_set(moving);
        for id in self.artboards() {
            let Some(node) = doc.get(id) else { continue };
            if node.grids().is_empty()
                || !self.shown_visible(id)
                || snap::is_moving(doc, id, &moving)
            {
                continue;
            }
            // The display node's kind, as `draw_layout_grids` reads: the used box,
            // where a hug, a stretch or a bound size draws the grid.
            let Some(NodeKind::Artboard { size, .. }) =
                self.session.display_node(id).map(|n| n.kind())
            else {
                continue;
            };
            // The preview's place, with the preview's box above: the lines are where
            // `draw_layout_grids` draws them, a flex relayout included.
            let Some(world) = self.session.preview_world_transform(id) else {
                continue;
            };
            // Axis-aligned: straight or mirrored, or a quarter turn that swaps the axes.
            let c = world.as_coeffs();
            let swapped = match (
                c[1].abs() < 1e-9 && c[2].abs() < 1e-9,
                c[0].abs() < 1e-9 && c[3].abs() < 1e-9,
            ) {
                (true, _) => false,
                (false, true) => true,
                (false, false) => continue,
            };
            let box_ = KRect::new(0.0, 0.0, size.width, size.height);
            for grid in node.grids().iter().filter(|g| g.visible) {
                for track in mastik_core::container::grid::tracks(grid, *size) {
                    let band = track.intersect(box_);
                    if band.width() <= 0.0 || band.height() <= 0.0 {
                        continue;
                    }
                    let (a, b) = (world * band.origin(), world * Point::new(band.x1, band.y1));
                    match (grid.axis == mastik_core::GridAxis::Columns) != swapped {
                        true => out.x.extend([a.x, b.x]),
                        false => out.y.extend([a.y, b.y]),
                    }
                }
            }
        }
        out
    }

    /// Every text baseline in view, in world space, for [`snap::Snapping`].
    ///
    /// Read off the cached `TextLayout::baselines`, never re-shaped every frame of
    /// a drag. Rotated or skewed text is excluded: snapping is axis-aligned.
    pub(super) fn baseline_lines(&self, moving: &[NodeId], view: KRect) -> Vec<f64> {
        let mut out = Vec::new();
        let moving = crate::snap::moving_set(moving);
        for id in mastik_core::query::nodes_in_view(&self.session.resolved, self.session.page, view)
        {
            // As `snap::targets`: a group must not snap to its own text.
            if crate::snap::is_moving(&self.session.doc, id, &moving) {
                continue;
            }
            if self.session.doc.get(id).is_some() && !self.session.doc.shown(id) {
                continue;
            }
            let (Some(layout), Some(world)) = (
                self.session.resolved.text_layout(id),
                self.session.resolved.world_transform(id),
            ) else {
                continue;
            };
            let m = world.as_coeffs();
            if m[1].abs() > 1e-9 || m[2].abs() > 1e-9 {
                continue;
            }
            for local in &layout.baselines {
                out.push((world * Point::new(0.0, *local)).y);
            }
            if out.len() >= SNAP_TARGET_LIMIT {
                break;
            }
        }
        out
    }

    /// The delta a move should actually apply, and the lines explaining it:
    /// `raw` constrained to one axis if Shift is held, then snapped along the
    /// axes left. The constraint is enforced inside the snap ([`snap::snap_rect`]'s
    /// `axes`), so no snap slides the layer off the locked line.
    pub(super) fn snapped_move(&self, raw: Vec2, shift: bool) -> (Vec2, snap::Marks) {
        // A move frame asks this from the drag, its ink, the frame-drop outline
        // and the flex landing with the same pointer: one answer a pass.
        let key = crate::app::MoveSnapKey {
            pass: self.egui_ctx.cumulative_pass_nr(),
            revision: self.session.revision(),
            raw,
            shift,
            visual: self.align_visual,
            switches: self.switches,
        };
        if let Some((k, answer)) = &*self.move_snap_memo.borrow()
            && *k == key
        {
            return answer.clone();
        }
        let answer = self.snapped_move_now(raw, shift);
        *self.move_snap_memo.borrow_mut() = Some((key, answer.clone()));
        answer
    }

    /// [`Self::snapped_move`] worked out afresh.
    fn snapped_move_now(&self, raw: Vec2, shift: bool) -> (Vec2, snap::Marks) {
        let axes = snap::move_axes(raw, shift);
        let delta = snap::constrain(raw, axes);
        if self.session.selection.is_empty() {
            return (delta, snap::Marks::default());
        }
        // Where the layers are drawn: in Motion mode, at the playhead.
        let Some(bounds) = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.session.playhead_bounds(*id))
            .reduce(|a, b| a.union(b))
        else {
            return (delta, snap::Marks::default());
        };
        // An Alt-drag leaves the originals where they are, so they are targets like
        // any other layer: a copy dragged past its original takes the row's gap.
        let moving = match self.doc_now.alt_clone {
            Some(_) => Vec::new(),
            None => self.session.selection.ids().to_vec(),
        };
        let mut snapping = self.snapping(&moving);
        snapping.visual = self
            .visual_snap_centres()
            .into_iter()
            .map(|c| c - bounds.center())
            .collect();
        if self.switches.snap_shapes {
            // The rest of a row may be off-screen; a gap copied from it still counts.
            // A layer the playhead poses is left out: its stored place is not where
            // it is drawn, and `shape_targets` has it where it is.
            let view = self.session.camera.viewport(self.canvas_px).view;
            let mut skip = moving.clone();
            skip.extend(self.session.posed());
            snapping.beyond = snap::beyond(
                &self.session.doc,
                &self.session.resolved,
                self.session.page,
                &skip,
                view,
                bounds + delta,
                SNAP_TARGET_LIMIT,
            );
        }
        let result = snap::snap_rect(bounds + delta, axes, &snapping);
        (delta + result.adjust, result.marks)
    }
}
