//! The cursor over the canvas: what the armed gesture or the active tool is
//! about to do, badged with what the held modifiers make a press there do.

use super::*;

impl MastikApp {
    /// The cursor over the canvas: what the armed gesture or the active tool is
    /// about to do. Panning outranks the tool; otherwise the tool decides.
    ///
    /// Only claims a cursor, never resets one off-canvas: egui starts each frame
    /// at `Default`, and a reset would erase one the layers panel claimed earlier.
    pub(super) fn canvas_cursor(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let Some((icon, bitmap)) = self.canvas_pointer(ui, resp, rect, ppp) else {
            return;
        };
        let ctx = ui.ctx();
        ctx.set_cursor_icon(icon);
        ctx.set_cursor_image(bitmap.and_then(|b| self.cursors.image(ctx, b)));
    }

    /// The cursor [`Self::canvas_cursor`] shows, or `None` where the canvas claims
    /// none (off the canvas with no gesture holding it).
    pub(super) fn canvas_pointer(
        &self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<Pointer> {
        let ctx = ui.ctx();
        // A mirror axis's pill, which covers the canvas, and its drag wherever it goes.
        let grip = ctx.pointer_hover_pos().filter(|_| resp.contains_pointer());
        if let Some(grip) = self.mirror_grip(grip) {
            // An axis pill wears the drawn resize cursor every other canvas
            // handle does.
            return Some(match grip {
                crate::mirror::Grip::Axis(true) => resize_cursor(egui::vec2(1.0, 0.0)),
                crate::mirror::Grip::Axis(false) => resize_cursor(egui::vec2(0.0, 1.0)),
                crate::mirror::Grip::Centre => (egui::CursorIcon::Move, None),
            });
        }
        // `hovered` goes false once a drag leaves the widget.
        let on_canvas = resp.hovered() || resp.dragged();
        if !on_canvas {
            return None;
        }

        let space = space_down(ui);
        let middle = ui.input(|i| i.pointer.middle_down());
        let panning = matches!(self.doc_now.drag, Drag::Pan);
        // Space repositions a shape being drawn instead (`reshape_create`).
        let armed = ((space && self.doc_now.mode == Mode::Normal) || self.tool == Tool::Hand)
            && !matches!(self.doc_now.drag, Drag::Create { .. });

        // `icon` is the stock fallback when `bitmap` is absent or cannot rasterize.
        let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
        let world = pointer.map(|p| self.to_world(p, rect, ppp));
        let mods = ui.input(|i| i.modifiers);
        let pointer_shown = if self.peeking {
            // A peek takes no press, so the cursor promises none.
            arrow(None)
        } else if panning || middle {
            (egui::CursorIcon::Grabbing, Some(Bitmap::Panning))
        } else if armed {
            (egui::CursorIcon::Grab, Some(Bitmap::Pan))
        } else if self.dropper_armed().is_some() {
            // The loupe is the cursor; its ringed middle pixel is the hotspot.
            (egui::CursorIcon::None, None)
        } else if self.blend_picking() || self.brush_picking() || self.pattern_picking() {
            // *Blend shapes* waits for a path, *Apply brush* for a shape, a
            // pattern for its source: a click takes one.
            (egui::CursorIcon::Crosshair, None)
        } else if self.doc_now.text.is_some()
            && (resp.dragged() || pointer.is_some_and(|p| self.over_edited_text(p, rect, ppp)))
        {
            // A live text session owns the cursor over its layer; `dragged()`
            // keeps it through a selection that overshoots the box.
            (egui::CursorIcon::Text, Some(Bitmap::IBeam))
        } else if let Some(cursor) = pointer.and_then(|p| self.ruler_cursor(p, rect)) {
            // The ruler bar takes the press from every tool, so the cursor too.
            cursor
        } else if let Some(s) = &self.warp {
            // An open envelope swallows every press but its handles' (`warp_input`),
            // so the selection's resize and rotate cursors would promise a drag.
            let grabbing = s.grab.is_some();
            let over =
                grabbing || pointer.is_some_and(|p| self.warp_handle_at(p, rect, ppp).is_some());
            match over {
                true => handle_cursor(grabbing),
                false => arrow(None),
            }
        } else {
            match self.tool {
                Tool::Frame
                | Tool::Slice
                | Tool::Rect
                | Tool::Ellipse
                | Tool::Polygon
                | Tool::Star
                | Tool::Line
                | Tool::Spiral
                | Tool::Arc
                | Tool::Chart => create_cursor(mods.alt),
                // A line drawn through shapes, as the pencil's is: the crosshair.
                Tool::Knife => create_cursor(false),
                // The same crosshair, badged with how many images are left to place.
                Tool::Image => {
                    match Remaining::of(self.pending_images.len() + self.pending_videos) {
                        Some(n) => (egui::CursorIcon::Crosshair, Some(Bitmap::Loaded(n))),
                        None => create_cursor(mods.alt),
                    }
                }
                Tool::Pen if self.pen_holds_points(mods.ctrl || mods.command) => {
                    self.pen_points_cursor(world)
                }
                Tool::Pen => (
                    egui::CursorIcon::Crosshair,
                    Some(Bitmap::Pen(self.pen_badge(world, mods.alt))),
                ),
                // Over the selected open path's end, a stroke carries it on.
                Tool::Pencil => {
                    let extends = self.doc_now.drag.is_none()
                        && world.is_some_and(|w| self.pencil_extend_target(w).is_some());
                    (
                        egui::CursorIcon::Crosshair,
                        Some(Bitmap::Pencil(extends.then_some(Badge::Continue))),
                    )
                }
                Tool::Node => match self.point_box_cursor(resp, rect, ppp) {
                    Some(c) => c,
                    None => self.node_cursor(world, mods),
                },
                // An I-beam over a text layer, else the crosshair; not re-read
                // mid-drag. A drag on empty canvas makes a text box, so the plain
                // crosshair, Alt or not.
                Tool::Text => {
                    let world = world.filter(|_| self.doc_now.drag.is_none());
                    // The press's order: existing text beats an outline.
                    match world {
                        Some(w) if self.text_layer_at(w).is_some() => {
                            (egui::CursorIcon::Text, Some(Bitmap::IBeam))
                        }
                        // An outline under the pointer: a click writes along it.
                        Some(w) if self.rail_at(w).is_some() => {
                            (egui::CursorIcon::Text, Some(Bitmap::TextOnPath))
                        }
                        _ => create_cursor(false),
                    }
                }
                // The loupe arm above answers first; this is the fallback.
                Tool::Eyedropper => (egui::CursorIcon::None, None),
                // What a press would do: merge, or with Alt held, remove.
                Tool::ShapeBuilder => arrow(Some(match mods.alt {
                    true => Badge::Minus,
                    false => Badge::Plus,
                })),
                // Handles get resize cursors from `crop_hover`; a held handle
                // keeps its own wherever the pointer goes.
                // The brush's ring is the cursor while retouching.
                Tool::ImageEdit if self.retouch.is_some() => (egui::CursorIcon::None, None),
                Tool::ImageEdit => match self.doc_now.drag {
                    Drag::CropPan { .. } => (egui::CursorIcon::Grabbing, Some(Bitmap::Panning)),
                    Drag::CropResize { id, handle, .. } => match self.crop_frame(id) {
                        Some((world, _)) => crop_handle_cursor(world, handle),
                        None => arrow(None),
                    },
                    _ => match self.crop_hover(resp, rect, ppp) {
                        Some(c) => c,
                        None => arrow(None),
                    },
                },
                // Select and Scale differ only in the rest state.
                Tool::Select | Tool::Scale => {
                    // The press order (`normal_mode_input`): pivot, link dots, handles, guide, rest.
                    if matches!(self.doc_now.drag, Drag::Pivot { .. })
                        || pointer.is_some_and(|p| self.on_pivot(p, rect, ppp).is_some())
                    {
                        (
                            egui::CursorIcon::Move,
                            Some(Bitmap::Arrow(Some(Badge::Pivot))),
                        )
                    } else if matches!(
                        self.doc_now.drag,
                        Drag::Link { .. } | Drag::OverlayAt { .. } | Drag::ProtoMark { .. }
                    ) || pointer.is_some_and(|p| {
                        self.link_knob_at(p, rect, ppp).is_some()
                            || self.ghost_at(p)
                            || self.proto_mark_at(p).is_some()
                    }) {
                        // A link dot or a placed overlay's ghost is taken ahead
                        // of the box's handles under it.
                        self.rest_cursor(None)
                    } else {
                        match &self.doc_now.drag {
                            // A move or marquee passes over handles and guides it
                            // will never grab; zoomed out, the dragged layer's own
                            // handles sit under the pointer the whole way. Alt makes
                            // the move a copy at any point in it.
                            Drag::Move { .. } => match self.doc_now.alt_clone.is_some() {
                                true => arrow(Some(Badge::Duplicate)),
                                false => self.rest_cursor(None),
                            },
                            // The mode the press fixed, not the keys held now.
                            Drag::Marquee { mode, .. } => match mode {
                                MarqueeMode::Toggle => arrow(Some(Badge::Plus)),
                                MarqueeMode::Subtract => arrow(Some(Badge::Minus)),
                                MarqueeMode::Replace => self.rest_cursor(None),
                            },
                            _ => match self.select_cursor(resp, rect, ppp) {
                                Some(c) => c,
                                None => match pointer {
                                    Some(p) => match self.guide_cursor(p, rect, ppp) {
                                        Some(c) => c,
                                        None => self.select_rest_cursor(ui, p, rect, ppp),
                                    },
                                    None => self.rest_cursor(None),
                                },
                            },
                        }
                    }
                }
                Tool::Hand => (egui::CursorIcon::Default, None),
            }
        };
        Some(pointer_shown)
    }

    /// The tool's arrow at rest, or `badge` in place of the tool's own: on the
    /// Scale tool a modifier's badge replaces the scale badge.
    fn rest_cursor(&self, badge: Option<Badge>) -> Pointer {
        match badge {
            Some(b) => arrow(Some(b)),
            None => rest_cursor(self.tool),
        }
    }

    /// The Select tool's arrow over a layer or empty canvas, badged with what the
    /// held modifiers make a press there do, in the press's own order.
    pub(super) fn select_rest_cursor(
        &self,
        ui: &egui::Ui,
        p: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Pointer {
        let mods = ui.input(|i| i.modifiers);
        let over = self.layer_under(ui, p, rect, ppp);
        let badge = if mods.shift {
            Some(Badge::Plus)
        } else if mods.alt {
            // Over a layer a drag duplicates; over empty canvas the marquee removes.
            Some(match over {
                Some(_) => Badge::Duplicate,
                None => Badge::Minus,
            })
        } else if mods.ctrl || mods.command {
            over.map(|_| Badge::Deep)
        } else {
            // A locked selection: a press selects, never moves.
            over.filter(|id| self.session.selection.contains(*id) && self.selection_locked())
                .map(|_| Badge::No)
        };
        self.rest_cursor(badge)
    }

    /// The layer a Select press at `p` would take: `begin_select_drag`'s chain,
    /// without its side effects.
    pub(super) fn layer_under(
        &self,
        ui: &egui::Ui,
        p: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<NodeId> {
        let world = self.to_world(p, rect, ppp);
        if let Some(slice) = self.selected_slice_at(world) {
            return Some(slice);
        }
        self.frame_label_at(ui, p, rect, ppp)
            .or_else(|| self.pick_leaf(world))
            .or_else(|| self.selected_frame_at(world))
            .or_else(|| self.frame_edge_at(world))
            .map(|leaf| self.pick_preview(leaf, ui))
    }

    /// What the pen's press at `world` would do, as its badge: close on the run's
    /// first anchor, join another open end, continue an open end when no path is
    /// in flight, and convert while Alt breaks the handle being pulled.
    pub(super) fn pen_badge(&self, world: Option<Point>, alt: bool) -> Option<Badge> {
        let Some(pen) = &self.doc_now.pen else {
            return world
                .and_then(|w| self.pen_resume_target(w))
                .map(|_| Badge::Continue);
        };
        if pen.shaping {
            return alt.then_some(Badge::Convert);
        }
        let w = world?;
        // The press snaps before its close test, so the badge does too.
        let at = self.pen_point(w, false).0;
        let closes = tools::pen_close_snap(
            &pen.anchors,
            at,
            self.points_per_world(),
            f64::from(PEN_PICK_PX),
        );
        if closes.is_some() {
            return Some(Badge::Close);
        }
        self.pen_join_target(w).map(|_| Badge::Join)
    }

    /// The node tool away from the point box: the pen where its bias arms a verb,
    /// else the node arrow badged with what is under the pointer.
    pub(super) fn node_cursor(&self, world: Option<Point>, mods: egui::Modifiers) -> Pointer {
        let ctrl = mods.ctrl || mods.command;
        // A path in flight is the pen, or with Ctrl the hand on its points.
        if self.doc_now.pen.is_some() {
            if self.pen_holds_points(ctrl) {
                return self.pen_points_cursor(world);
            }
            return (
                egui::CursorIcon::Crosshair,
                Some(Bitmap::Pen(self.pen_badge(world, mods.alt))),
            );
        }
        // The armed pen's Ctrl is point editing, without Ctrl's own meanings here.
        let pen = !(self.pen_bias && ctrl);
        let mods = match self.pen_bias {
            true => egui::Modifiers {
                ctrl: false,
                command: false,
                ..mods
            },
            false => mods,
        };
        let resting = self.doc_now.drag.is_none();
        if resting
            && pen
            && let Some(verb) = world.and_then(|w| self.pen_verb(w))
        {
            let badge = match verb {
                PenVerb::Continue(_) => Badge::Continue,
                PenVerb::Insert(..) => Badge::Plus,
                PenVerb::NewSubpath => Badge::Star,
            };
            return (egui::CursorIcon::Crosshair, Some(Bitmap::Pen(Some(badge))));
        }
        if let Drag::Marquee { mode, .. } = &self.doc_now.drag {
            return node_arrow(match mode {
                MarqueeMode::Toggle => Some(Badge::Plus),
                MarqueeMode::Subtract => Some(Badge::Minus),
                MarqueeMode::Replace => None,
            });
        }
        let ctrl = mods.ctrl || mods.command;
        // Mid-drag the badge is the drag's, with the keys it reads live: Ctrl
        // bends a segment, Alt breaks a handle's pair.
        match &self.doc_now.drag {
            Drag::Segment { .. } => {
                return node_arrow(Some(if ctrl { Badge::Bend } else { Badge::Segment }));
            }
            Drag::Handle { .. } => {
                return node_arrow(Some(if mods.alt { Badge::Convert } else { Badge::Dot }));
            }
            Drag::Points { .. } => return node_arrow(Some(Badge::Anchor)),
            Drag::None => {}
            _ => return node_arrow(None),
        }
        // At rest, in `node_press`'s order: a handle ignores Shift, and Ctrl on an
        // anchor pulls its handles before Shift would select it.
        let grab = world.and_then(|w| self.node_grab(w));
        let badge = match grab {
            Some(NodeGrab::Handle(..)) => Some(if mods.alt { Badge::Convert } else { Badge::Dot }),
            Some(NodeGrab::Anchor(_)) if ctrl => Some(Badge::Convert),
            Some(NodeGrab::Anchor(_)) if mods.shift => Some(Badge::Plus),
            Some(NodeGrab::Anchor(_)) => Some(Badge::Anchor),
            Some(NodeGrab::Segment(..)) if mods.shift => Some(Badge::Plus),
            Some(NodeGrab::Segment(..)) => Some(if ctrl { Badge::Bend } else { Badge::Segment }),
            Some(NodeGrab::Box(_) | NodeGrab::BoxRotate) => None,
            None if mods.shift => Some(Badge::Plus),
            None => mods.alt.then_some(Badge::Minus),
        };
        node_arrow(badge)
    }

    /// What the Select tool's cursor should be over a handle under (or just
    /// outside) the pointer, or through a handle's drag; `None` elsewhere.
    /// Directions are measured in screen space, so they are right on a rotated
    /// layer.
    pub(super) fn select_cursor(
        &self,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<Pointer> {
        // The edited gradient's handles, in the press's order.
        if let Some(c) = self.gradient_cursor(resp.hover_pos(), rect, ppp) {
            return Some(c);
        }
        if let Some(c) = self.mesh_cursor(resp.hover_pos(), rect, ppp) {
            return Some(c);
        }
        if let Some(c) = self.width_cursor(resp.hover_pos(), rect, ppp) {
            return Some(c);
        }
        // Mid-gesture the cursor reports the gesture, so a resize dragged past the
        // opposite corner does not flicker.
        let handles = self.selection_handles(rect, ppp);
        match &self.doc_now.drag {
            // The arc faces from the pivot to the pointer, not the grabbed corner.
            Drag::Rotate { pivot, .. } => {
                let facing = resp
                    .hover_pos()
                    .or_else(|| resp.interact_pointer_pos())
                    .map(|p| Turn::toward(p - self.to_screen(*pivot, rect, ppp)))
                    .unwrap_or_default();
                return Some((egui::CursorIcon::Grabbing, Some(Bitmap::Rotate(facing))));
            }
            Drag::Resize { handle, .. } => {
                return handles.map(|h| resize_cursor(h.screen_direction(*handle)));
            }
            // Along the side, held even if Ctrl is let go part way.
            Drag::Skew { handle, .. } => {
                return handles.map(|h| skew_cursor(h.screen_tangent(*handle)));
            }
            Drag::LineEnd { .. } | Drag::RailOffset { .. } | Drag::ShapeHandle { .. } => {
                return Some(handle_cursor(true));
            }
            Drag::Spacing { id, band, .. } => return Some(self.spacing_cursor(*id, *band)),
            Drag::LooseGap { .. } | Drag::LooseReorder { .. } => return self.loose_cursor(None),
            _ => {}
        }
        let p = resp.hover_pos()?;

        // A shape's corner or arc dot, in the press's order: ahead of the box
        // handles, whose sides and corners it may sit on.
        if let Some(c) = self.shape_handle_cursor(self.shape_handle_at(p, rect, ppp)) {
            return Some(c);
        }

        // A selected set's `+` resolves ahead of the box handles, as the press
        // does: the plain arrow, since no control shows a pointing hand.
        if self.set_plus_at(p, rect, ppp).is_some() {
            return Some(arrow(None));
        }

        // A line's ends, then the rail handle, in the press's order.
        if self.grab_line_end(p, rect, ppp).is_some()
            || self.grab_rail_handle(p, rect, ppp).is_some()
        {
            return Some(handle_cursor(false));
        }

        // A spacing band, in the press's order.
        if let Some((s, i)) = self.spacing_at(p, rect, ppp) {
            return Some(self.spacing_cursor(s.id, s.bands[i].kind));
        }
        if let Some(c) = self.loose_cursor(self.loose_at(p, rect, ppp)) {
            return Some(c);
        }

        let h = handles?;
        let skewing = resp.ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
        match h.armed(p, skewing)? {
            Armed::Resize(handle) => Some(resize_cursor(h.screen_direction(handle))),
            Armed::Skew(handle) => Some(skew_cursor(h.screen_tangent(handle))),
            Armed::Rotate(handle) => Some((
                egui::CursorIcon::Grab,
                Some(Bitmap::Rotate(Turn::toward(h.screen_direction(handle)))),
            )),
        }
    }

    /// The arrow for a corner of the point box, or `None` anywhere else in the
    /// node tool. Measured on screen from the box's centre.
    fn point_box_cursor(
        &self,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<Pointer> {
        let id = self.edited_path()?;
        let turning = |pivot: Point, at: Option<egui::Pos2>| {
            let facing = at
                .map(|p| Turn::toward(p - self.to_screen(pivot, rect, ppp)))
                .unwrap_or_default();
            (egui::CursorIcon::Grabbing, Some(Bitmap::Rotate(facing)))
        };
        if let Drag::PointRotate { pivot, .. } = self.doc_now.drag {
            let at = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
            return Some(turning(pivot, at));
        }
        let (handle, box_) = match self.doc_now.drag {
            Drag::PointBox { handle, box_, .. } => (handle, box_),
            Drag::None => {
                let p = resp.hover_pos()?;
                let box_ = self.point_box(id)?;
                match self.node_grab(self.to_world(p, rect, ppp))? {
                    NodeGrab::Box(handle) => (handle, box_),
                    // Armed but not yet turning: the open hand.
                    NodeGrab::BoxRotate => {
                        let (_, bitmap) = turning(box_.center(), Some(p));
                        return Some((egui::CursorIcon::Grab, bitmap));
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let out = self.to_screen(box_handle_at(box_, handle), rect, ppp)
            - self.to_screen(box_.center(), rect, ppp);
        Some(resize_cursor(out))
    }
}

#[cfg(test)]
mod press_agreement_tests {
    //! The cursor at rest promises what a press there does: the Select cursor
    //! shown before a press is the one the gesture the press starts shows.

    use super::*;
    use mastik_core::kurbo::Size;

    const AREA: egui::Rect =
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 600.0));

    /// One frame with the pointer at `at`, running `f` against a canvas-wide probe.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        at: egui::Pos2,
        f: impl FnOnce(&mut MastikApp, &egui::Ui, &egui::Response),
    ) {
        let mut f = Some(f);
        let input = egui::RawInput {
            screen_rect: Some(AREA),
            events: vec![egui::Event::PointerMoved(at)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let resp = ui.interact(
                AREA,
                egui::Id::unique("press-agreement-probe"),
                egui::Sense::click_and_drag(),
            );
            if let Some(f) = f.take() {
                f(app, ui, &resp);
            }
        });
    }

    /// The cursor resting at `at`, the cursor once a press there began its gesture,
    /// and that gesture.
    fn rest_then_pressed(
        ctx: &egui::Context,
        app: &mut MastikApp,
        at: egui::Pos2,
    ) -> (Option<Pointer>, Option<Pointer>, Drag) {
        app.doc_now.drag = Drag::None;
        let mut rest = None;
        for _ in 0..2 {
            frame(ctx, app, at, |app, ui, resp| {
                rest = app.canvas_pointer(ui, resp, AREA, 1.0);
            });
        }
        frame(ctx, app, at, |app, ui, _| {
            let handles = app.selection_handles(AREA, 1.0);
            app.begin_select_drag(ui, at, AREA, 1.0, &handles, false);
        });
        let mut pressed = None;
        frame(ctx, app, at, |app, ui, resp| {
            pressed = app.canvas_pointer(ui, resp, AREA, 1.0);
        });
        let drag = std::mem::replace(&mut app.doc_now.drag, Drag::None);
        (rest, pressed, drag)
    }

    /// A pointer with a held hand read as the open one and a turn's facing dropped:
    /// a gesture's cursor grips what the resting cursor offered, and a rotation
    /// faces the pointer rather than the corner.
    fn promise(p: Option<Pointer>) -> Option<Pointer> {
        p.map(|(icon, bitmap)| {
            let icon = match icon {
                egui::CursorIcon::Grabbing => egui::CursorIcon::Grab,
                other => other,
            };
            let bitmap = bitmap.map(|b| match b {
                Bitmap::Rotate(_) => Bitmap::Rotate(Turn::default()),
                other => other,
            });
            (icon, bitmap)
        })
    }

    /// Sweep `points` and assert the resting cursor at each is the pressed one;
    /// returns the gestures the presses started, for the caller to check the
    /// fixture reached the kinds it is about.
    fn sweep(
        ctx: &egui::Context,
        app: &mut MastikApp,
        points: impl IntoIterator<Item = egui::Pos2>,
    ) -> Vec<&'static str> {
        let mut drags = Vec::new();
        for at in points {
            let (rest, pressed, drag) = rest_then_pressed(ctx, app, at);
            let drag = kind(&drag);
            assert_eq!(
                promise(rest),
                promise(pressed),
                "at {at:?} the cursor promised {rest:?}, but the press started {drag}, \
                 whose cursor is {pressed:?}"
            );
            drags.push(drag);
        }
        drags
    }

    /// The gesture a press started, by name.
    fn kind(drag: &Drag) -> &'static str {
        match drag {
            Drag::None => "None",
            Drag::Resize { .. } => "Resize",
            Drag::Rotate { .. } => "Rotate",
            Drag::Skew { .. } => "Skew",
            Drag::Move { .. } => "Move",
            Drag::Marquee { .. } => "Marquee",
            Drag::LineEnd { .. } => "LineEnd",
            Drag::RailOffset { .. } => "RailOffset",
            Drag::ShapeHandle { .. } => "ShapeHandle",
            Drag::Spacing { .. } => "Spacing",
            Drag::LooseGap { .. } | Drag::LooseReorder { .. } => "Loose",
            _ => "other",
        }
    }

    /// A headless app on the document `build` makes under the page, with what it
    /// names selected.
    fn app_with(
        ctx: &egui::Context,
        build: impl FnOnce(&mut mastik_core::IdSource, NodeId) -> (Vec<Operation>, Vec<NodeId>),
    ) -> MastikApp {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let (ops, selected) = build(&mut ids, root);
        let mut doc = Document::new(root);
        doc.apply(&Transaction(ops)).expect("the fixture builds");
        app.session.adopt_document(doc, None);
        app.session.selection.set(selected);
        app.canvas_px = (800, 600);
        app
    }

    /// Screen points on a grid `step` apart over `world`'s box grown by `pad` points.
    fn grid(app: &MastikApp, world: KRect, pad: f32, step: f32) -> Vec<egui::Pos2> {
        let a = app.to_screen(Point::new(world.x0, world.y0), AREA, 1.0) - egui::vec2(pad, pad);
        let b = app.to_screen(Point::new(world.x1, world.y1), AREA, 1.0) + egui::vec2(pad, pad);
        let mut out = Vec::new();
        let mut y = a.y;
        while y <= b.y {
            let mut x = a.x;
            while x <= b.x {
                out.push(egui::pos2(x, y));
                x += step;
            }
            y += step;
        }
        out
    }

    fn rect_op(
        id: NodeId,
        parent: NodeId,
        index: usize,
        w: f64,
        h: f64,
        at: Option<(f64, f64)>,
    ) -> Operation {
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, h),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: at.map(Affine::translate),
            name: None,
        }
    }

    /// A selected rectangle's corner, sides, rotate bands, inside and the canvas
    /// round it: each cursor is the one its press's gesture shows.
    /// flip: `select_cursor` arming a skew without Ctrl → fails at a side point.
    #[test]
    fn a_selected_boxs_cursor_is_what_its_press_grabs() {
        let ctx = crate::theme::test_context();
        let mut app = app_with(&ctx, |ids, root| {
            let r = ids.mint();
            (
                vec![rect_op(r, root, 0, 120.0, 80.0, Some((100.0, 100.0)))],
                vec![r],
            )
        });
        let corner = KRect::new(100.0, 100.0, 130.0, 130.0);
        let points = grid(&app, corner, 24.0, 3.0);
        let drags = sweep(&ctx, &mut app, points);
        for want in ["Resize", "Rotate", "Move", "Marquee"] {
            assert!(
                drags.contains(&want),
                "the sweep has to reach a {want} press, or it is about something else: {drags:?}"
            );
        }
    }

    /// A lone line's ends and body: the end grips, the body moves.
    /// flip: `select_cursor` without its line-end arm → fails at the endpoint.
    #[test]
    fn a_lone_lines_cursor_is_what_its_press_grabs() {
        let ctx = crate::theme::test_context();
        let mut app = app_with(&ctx, |ids, root| {
            let line = ids.mint();
            (
                vec![Operation::CreateNode {
                    id: line,
                    parent: root,
                    index: 0,
                    kind: NodeKind::Line {
                        end: Point::new(200.0, 0.0),
                    },
                    transform: Some(Affine::translate((100.0, 100.0))),
                    name: None,
                }],
                vec![line],
            )
        });
        let (_, start, _) = app.line_ends(AREA, 1.0).expect("its endpoints are drawn");
        let points: Vec<_> = (-4..=30)
            .map(|k| egui::pos2(start.x + k as f32 * 3.0, start.y))
            .collect();
        let drags = sweep(&ctx, &mut app, points);
        for want in ["LineEnd", "Move", "Marquee"] {
            assert!(
                drags.contains(&want),
                "the sweep has to reach a {want} press: {drags:?}"
            );
        }
    }

    /// A row of three, laid out with gaps and padding: across its gap line the
    /// bands, the items and the padding each promise their own press.
    /// flip: `select_cursor` without its `spacing_at` arm → fails at the first band point.
    #[test]
    fn a_rows_bands_promise_their_press() {
        let ctx = crate::theme::test_context();
        let mut app = app_with(&ctx, row);
        let points: Vec<_> = (0..=60)
            .map(|k| app.to_screen(Point::new(100.0 + f64::from(k) * 5.0, 135.0), AREA, 1.0))
            .collect();
        let drags = sweep(&ctx, &mut app, points);
        assert!(
            drags.contains(&"Spacing"),
            "the sweep has to reach a band: {drags:?}"
        );
    }

    /// Round the row's corner, where its padding bands meet its box handles, each
    /// point's cursor is the press's.
    /// flip: `spacing_at` with no edge margin, so a band reaches under the
    /// handles → fails at the corner.
    #[test]
    fn a_handle_over_a_band_promises_the_handle() {
        let ctx = crate::theme::test_context();
        let mut app = app_with(&ctx, row);
        let points = grid(&app, KRect::new(100.0, 100.0, 130.0, 130.0), 6.0, 2.0);
        let drags = sweep(&ctx, &mut app, points);
        for want in ["Resize", "Spacing"] {
            assert!(
                drags.contains(&want),
                "the sweep has to reach a {want} press: {drags:?}"
            );
        }
    }

    /// A selected flex row at (100, 100), 400 × 200, its three items 10 apart
    /// inside 20 of padding.
    fn row(ids: &mut mastik_core::IdSource, root: NodeId) -> (Vec<Operation>, Vec<NodeId>) {
        let row = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: row,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((100.0, 100.0))),
            name: None,
        }];
        for i in 0..3 {
            ops.push(rect_op(ids.mint(), row, i, 40.0, 30.0, None));
        }
        ops.push(Operation::SetDisplay {
            id: row,
            display: Some(mastik_core::container::Display::Flex(
                mastik_core::container::Flex {
                    column_gap: 10.0,
                    padding: [20.0; 4],
                    ..Default::default()
                },
            )),
        });
        (ops, vec![row])
    }
}
