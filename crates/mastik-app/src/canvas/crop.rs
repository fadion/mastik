//! Image editing's crop: the edited picture, the pan and handle gestures that
//! reframe it, the faded original behind it, and its chrome and *Done* pill.

use super::*;

impl MastikApp {
    /// The image fill being edited: the node, and which fill — derived, like
    /// `edited_path`. The first visible image fill (`edit::croppable_fill`).
    pub(crate) fn edited_image(&self) -> Option<(NodeId, usize)> {
        if self.tool != Tool::ImageEdit {
            return None;
        }
        let [id] = *self.session.selection.ids() else {
            return None;
        };
        // The layers panel can lock a picture while the mode is armed.
        if mastik_core::query::is_effectively_locked(&self.session.doc, id) {
            return None;
        }
        let i = edit::croppable_fill(self.session.doc.get(id)?.paint())?;
        Some((id, i))
    }

    /// The cropped node's frame: its world transform, and its box in local space
    /// — the rectangle `ImageRef::framing` is given, so gesture and renderer agree.
    pub(crate) fn crop_frame(&self, id: NodeId) -> Option<(Affine, KRect)> {
        let world = self.session.resolved.world_transform(id)?;
        let kind = self.session.resolved.used_kind(&self.session.doc, id)?;
        let frame = {
            use mastik_core::kurbo::Shape;
            mastik_core::geometry::local_path(kind)?.bounding_box()
        };
        (frame.width() > 0.0 && frame.height() > 0.0).then_some((world, frame))
    }

    /// The transaction a crop **pan** previews and commits: one `SetFills` with
    /// the rectangle changed and the mode forced to `Crop`.
    pub(super) fn crop_tx(&self, id: NodeId, fill: usize, crop: KRect) -> Option<Transaction> {
        let mut fills = self.session.doc.get(id)?.paint().fills.clone();
        let Some(mastik_core::Brush::Image(img)) = fills.get_mut(fill)?.brush.literal_mut() else {
            return None;
        };
        img.image.fit = mastik_core::ImageFit::Crop;
        img.image.crop = crop;
        Some(Transaction(vec![Operation::SetFills { id, fills }]))
    }

    /// The shape the image card holds `id`'s crop to, as width over height, and
    /// its word: `None` while it is Free.
    pub(crate) fn crop_shape_in_force(&self, id: NodeId, fill: usize) -> Option<(f64, String)> {
        let node = self.session.doc.get(id)?;
        let mastik_core::Brush::Image(img) = node.paint().fills.get(fill)?.brush.literal()? else {
            return None;
        };
        let e = self.session.doc.image(&img.image.id)?;
        let (shape, portrait) = self.crop_aspect.for_picture(&img.image.id);
        let r = shape.ratio(portrait, img.image.oriented_size(e.width, e.height))?;
        Some((r, shape.label(portrait)))
    }

    /// The shape a crop handle drag keeps: the card's, Shift or not, since a
    /// picked shape is the one the crop must end in; with the card on Free,
    /// Shift holds `frame`'s own shape, as Shift does on a resize.
    pub(super) fn crop_held_shape(
        &self,
        id: NodeId,
        fill: usize,
        frame: KRect,
        shift: bool,
    ) -> Option<f64> {
        match (self.crop_shape_in_force(id, fill), shift) {
            (Some((r, _)), _) => Some(r),
            (None, true) => (frame.height() > 0.0).then(|| frame.width() / frame.height()),
            (None, false) => None,
        }
    }

    /// The transaction a crop **handle** drag previews and commits: the node
    /// resized, and the crop reframed so the picture does not move — one
    /// transaction, so neither edit can show or undo without the other. The resize
    /// goes through [`edit::resize_layer`], aimed at the corner of
    /// [`edit::crop_resized`]'s rectangle.
    ///
    /// `held` is the shape the window keeps (width over height), from
    /// [`Self::crop_held_shape`]. A side handle held to a shape grows the other
    /// axis about the middle, which no one held edge reaches, so that box is
    /// written whole (`edit::reshape_box`).
    #[allow(clippy::too_many_arguments)]
    fn crop_resize_tx(
        &self,
        id: NodeId,
        fill: usize,
        handle: Handle,
        frame: KRect,
        start: KRect,
        limit: KRect,
        world: Affine,
        at: Point,
        held: Option<f64>,
    ) -> Option<Transaction> {
        let next = match held {
            Some(r) => edit::crop_resized_held(frame, handle, at, limit, r),
            None => edit::crop_resized(frame, handle, at, limit),
        };
        let (ux, uy) = handle.unit();
        let corner = Point::new(
            next.min_x() + next.width() * ux,
            next.min_y() + next.height() * uy,
        );
        let side = ux == 0.5 || uy == 0.5;
        let mut tx = match (held, side) {
            (Some(_), true) => {
                edit::reshape_box(&self.session.doc, &self.session.resolved, id, next)
            }
            _ => edit::resize_layer(
                &self.session.doc,
                &self.session.resolved,
                id,
                handle,
                world * corner,
                edit::Resize::geometry(false, false),
            ),
        };
        if tx.0.is_empty() {
            return None;
        }
        let mut fills = self.session.doc.get(id)?.paint().fills.clone();
        let Some(mastik_core::Brush::Image(img)) = fills.get_mut(fill)?.brush.literal_mut() else {
            return None;
        };
        img.image.fit = mastik_core::ImageFit::Crop;
        img.image.crop = mastik_core::image::crop_reframed(start, frame, next);
        tx.0.push(Operation::SetFills { id, fills });
        Some(tx)
    }

    /// What a press seeds a crop gesture from: the crop rectangle in force, and
    /// the rectangle the whole picture occupies in the node's local space. Read
    /// from the committed document, since a preview would compound;
    /// [`Self::shown_crop`] is the on-screen twin.
    pub(super) fn crop_state(&self, id: NodeId, fill: usize) -> Option<(KRect, KRect)> {
        let Some(mastik_core::Brush::Image(img)) = self
            .session
            .doc
            .get(id)?
            .paint()
            .fills
            .get(fill)?
            .brush
            .literal()
        else {
            return None;
        };
        let (_, frame) = self.crop_frame(id)?;
        Self::crop_and_limit(&img.image, frame, self.session.doc.image(&img.image.id)?)
    }

    /// The crop rectangle and the picture's box **as on screen**, read through any
    /// live preview, with the frame measured against: [`Self::crop_state`]'s twin.
    fn shown_crop(&self, id: NodeId, fill: usize) -> Option<(KRect, KRect, KRect)> {
        let node = self.session.display_node(id)?;
        let Some(mastik_core::Brush::Image(img)) = node.paint().fills.get(fill)?.brush.literal()
        else {
            return None;
        };
        let frame = self.session.preview_local_box(id)?;
        if frame.width() <= 0.0 || frame.height() <= 0.0 {
            return None;
        }
        let (crop, limit) =
            Self::crop_and_limit(&img.image, frame, self.session.doc.image(&img.image.id)?)?;
        Some((crop, limit, frame))
    }

    /// The rectangle this reference is cropped to in `frame`, and where the whole
    /// picture sits around it. A picture not yet in `Crop` mode seeds
    /// `ImageRef::cover_crop` (a `Fit` picture loses its letterbox, which no crop
    /// can express); the limit is asked of a reference forced to `Crop`.
    fn crop_and_limit(
        img: &mastik_core::ImageRef,
        frame: KRect,
        entry: &mastik_core::ImageEntry,
    ) -> Option<(KRect, KRect)> {
        let (w, h) = (entry.width, entry.height);
        let crop = if img.fit == mastik_core::ImageFit::Crop {
            img.crop
        } else {
            img.cover_crop(frame, w, h)
        };
        let cropped = mastik_core::ImageRef {
            fit: mastik_core::ImageFit::Crop,
            crop,
            ..img.clone()
        };
        Some((crop, cropped.picture_box(frame, w, h)?))
    }

    /// Whether the faded original and its outline are shown: in `Crop` mode only,
    /// since the other modes re-derive the position from the frame. Asked of the
    /// displayed brush, so the ghost arrives on a drag's first frame.
    fn image_ghost_live(&self, id: NodeId, fill: usize) -> bool {
        let Some(node) = self.session.display_node(id) else {
            return false;
        };
        matches!(
            node.paint().fills.get(fill).and_then(|f| f.brush.literal()),
            Some(mastik_core::Brush::Image(img)) if img.image.fit == mastik_core::ImageFit::Crop
        )
    }

    /// The faded whole photograph drawn behind the layer being cropped.
    ///
    /// A `Ghost` at the layer's own index, so the real fill covers the middle and
    /// the offcut shows round it: a `Rect` at [`mastik_core::ImageRef::picture_box`]
    /// with `whole_crop`, carrying the reference's orientation and adjustments.
    /// Re-installed every frame by `draw_canvas` (`RenderOverrides::chrome`).
    pub(super) fn image_ghost(&self) -> Option<(NodeId, mastik_render::Ghost)> {
        if self.retouch.is_some() {
            return None;
        }
        let (id, fill) = self.edited_image()?;
        if !self.image_ghost_live(id, fill) {
            return None;
        }
        let (_, limit, _) = self.shown_crop(id, fill)?;
        let node = self.session.doc.get(id)?;
        let parent = node.parent()?;
        let index = self
            .session
            .doc
            .get(parent)?
            .children()
            .iter()
            .position(|c| *c == id)?;
        let display = self.session.display_node(id)?;
        let Some(mastik_core::Brush::Image(img)) = display.paint().fills.get(fill)?.brush.literal()
        else {
            return None;
        };
        let image = mastik_core::ImageBrush {
            image: mastik_core::ImageRef {
                fit: mastik_core::ImageFit::Crop,
                crop: mastik_core::image::whole_crop(),
                ..img.image.clone()
            },
            sampler: img.sampler,
        };
        // Paired with its layer so the two pixel-snap together (`unsnapped`).
        Some((
            id,
            mastik_render::Ghost {
                parent,
                index,
                node: mastik_render::GhostNode {
                    // A sentinel: a real id would answer lookups for the node, a
                    // minted one would spend a `seq`.
                    id: GHOST_ID,
                    transform: self.session.preview_local_transform(id)?
                        * Affine::translate(limit.origin().to_vec2()),
                    kind: NodeKind::Rect {
                        size: limit.size(),
                        corner_radii: mastik_core::kurbo::RoundedRectRadii::from_single_radius(0.0),
                        corner_smoothing: 0.0,
                    },
                    paint: mastik_core::Paint {
                        fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                            brush: mastik_core::Brush::Image(image).into(),
                            visible: true,
                        }]),
                        strokes: Vec::new(),
                    },
                    effects: Vec::new(),
                    text: None,
                    path: None,
                    rule: mastik_core::FillRule::default(),
                    opacity: display.opacity() * GHOST_ALPHA,
                    blend: mastik_core::BlendMode::Normal,
                    visible: true,
                    clip: false,
                    mask: false,
                    mask_mode: mastik_core::MaskMode::default(),
                    mask_inverted: false,
                    frame: None,
                    brush: None,
                    children: Vec::new(),
                },
            },
        ))
    }

    /// What the pointer would take in image editing, as a cursor: a resize arrow
    /// over a handle, an open hand over the picture, `None` off the frame.
    pub(super) fn crop_hover(
        &self,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<Pointer> {
        let (id, fill) = self.edited_image()?;
        let (world, frame) = self.crop_frame(id)?;
        let at = world.inverse() * self.to_world(resp.hover_pos()?, rect, ppp);
        match (self.crop_handle_at(frame, at), frame.contains(at)) {
            (Some(h), _) => Some(crop_handle_cursor(world, h)),
            (None, true) => (self.crop_state(id, fill).is_some())
                .then_some((egui::CursorIcon::Grab, Some(Bitmap::Pan))),
            (None, false) => None,
        }
    }

    /// The crop handle under a local-space point: a corner first (it lies in two
    /// side bands), then a side.
    fn crop_handle_at(&self, frame: KRect, at: Point) -> Option<Handle> {
        let zoom = self.points_per_world();
        Handle::CORNERS
            .into_iter()
            .map(|h| (h, (box_handle_at(frame, h) - at).hypot()))
            .filter(|(_, d)| *d <= f64::from(HANDLE_PICK_PX) / zoom)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
            .or_else(|| {
                Handle::EDGES
                    .into_iter()
                    .map(|h| (h, box_edge_distance(frame, h, at)))
                    .filter(|(_, d)| *d <= f64::from(EDGE_PICK_PX) / zoom)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(h, _)| h)
            })
    }

    /// Image editing's press/drag/release. A handle moves an edge of the window
    /// (and the layer) with the picture fixed; a drag on the picture slides it
    /// under a fixed window. Neither scales the photograph.
    pub(super) fn image_edit_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let (pressed, released) =
            ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
        // A crop drag whose picture stopped being the edited one mid-drag (the
        // selection changed, the layer went) ends here, or its release would
        // never be seen and the drag, its preview and its cursor would stick.
        let held = match self.doc_now.drag {
            Drag::CropPan { id, fill, .. } | Drag::CropResize { id, fill, .. } => Some((id, fill)),
            _ => None,
        };
        let edited = self.edited_image();
        let frame = edited.and_then(|(id, _)| self.crop_frame(id));
        let (Some((id, fill)), Some((world, frame))) = (edited, frame) else {
            if held.is_some() {
                self.doc_now.drag = Drag::None;
                self.session.clear_gesture_preview();
            }
            return;
        };
        if held.is_some_and(|h| h != (id, fill)) {
            self.doc_now.drag = Drag::None;
            self.session.clear_gesture_preview();
            return;
        }
        // Local space, so a rotated layer crops along its own axes.
        let Some(inv) = world.inverse().into() else {
            return;
        };
        let local = |p: egui::Pos2, app: &Self| -> Point { inv * app.to_world(p, rect, ppp) };

        if pressed
            && resp.contains_pointer()
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            let at = local(p, self);
            let grab_world = self.to_world(p, rect, ppp);
            let Some((start, limit)) = self.crop_state(id, fill) else {
                return;
            };
            self.doc_now.drag = match self.crop_handle_at(frame, at) {
                Some(handle) => Drag::CropResize {
                    id,
                    fill,
                    handle,
                    frame,
                    start,
                    limit,
                    grab_world,
                },
                None if frame.contains(at) => Drag::CropPan {
                    id,
                    fill,
                    start,
                    grab: at,
                    grab_world,
                },
                None => Drag::None,
            };
        }

        let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos()) else {
            return;
        };
        let at = local(p, self);
        let world_at = self.to_world(p, rect, ppp);
        // The subject comes from the drag captured at the press; `travelled`
        // gates the commit only.
        let (next, travelled) = match self.doc_now.drag {
            Drag::CropPan {
                id,
                fill,
                start,
                grab,
                grab_world,
            } => (
                self.crop_tx(
                    id,
                    fill,
                    mastik_core::image::crop_panned(start, at - grab, frame),
                ),
                self.gesture_travelled(world_at - grab_world),
            ),
            Drag::CropResize {
                id,
                fill,
                handle,
                frame,
                start,
                limit,
                grab_world,
            } => {
                let held = self.crop_held_shape(id, fill, frame, ui.input(|i| i.modifiers.shift));
                (
                    self.crop_resize_tx(id, fill, handle, frame, start, limit, world, at, held),
                    self.gesture_travelled(world_at - grab_world),
                )
            }
            _ => (None, false),
        };
        if let Some(tx) = next {
            self.session.set_preview(&tx);
            if released {
                self.doc_now.drag = Drag::None;
                // Even a zero-delta pan forces `fit = Crop`, so a still click would
                // flip a `Fill` picture's mode. The preview stays ungated for
                // `image_ghost_live`.
                if travelled {
                    self.session.name_step("Crop", icon::CROP);
                    self.session.commit(tx);
                } else {
                    self.session.clear_gesture_preview();
                }
            }
        } else if released {
            self.doc_now.drag = Drag::None;
        }
    }

    /// Image editing's own chrome, drawn where `chrome_hidden` has taken the
    /// selection's away: the dashed crop window with hollow handles, and the solid
    /// outline of the whole picture behind it (the limit a handle stops at,
    /// `edit::crop_resized`), drawn only under `Crop`. Read through
    /// [`Self::shown_crop`], so it tracks a drag.
    pub(super) fn draw_crop_box(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some((id, fill)) = self.edited_image() else {
            return;
        };
        let Some(world) = self.session.preview_world_transform(id) else {
            return;
        };
        let Some((_, limit, frame)) = self.shown_crop(id, fill) else {
            return;
        };
        let quad = |b: KRect| -> Vec<egui::Pos2> {
            Handle::CORNERS
                .into_iter()
                .map(|h| self.to_screen(world * box_handle_at(b, h), rect, ppp))
                .collect()
        };
        let picture = self.image_ghost_live(id, fill).then(|| quad(limit));
        let window = quad(frame);
        // The rule of thirds, only while a handle is held: placing the subject is
        // what a crop drag is for, and the lines would clutter a pan.
        if matches!(self.doc_now.drag, Drag::CropResize { .. }) {
            for shape in crop_thirds(&window) {
                painter.add(shape);
            }
        }
        for shape in crop_chrome(&window, picture.as_deref()) {
            painter.add(shape);
        }
    }

    /// Image editing's pointer exit: a *Done* pill in the size badge's slot (free
    /// because `chrome_hidden` holds for the mode). "Done" because every drag
    /// commits on release; while retouching with dabs it is *Apply · N*, the
    /// mode's way to write them. An `Area` like [`Self::origin_fields`], so egui routes
    /// the press itself (`overlay_claim`); upright, as a widget cannot rotate.
    pub(super) fn crop_exit_pill(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<()> {
        let (id, fill) = self.edited_image()?;
        let (edge, _) = self.badge_placement(rect, ppp, egui::Vec2::ZERO)?;
        // The held shape is named on the canvas too, where the drag happens;
        // retouching counts the dabs it applies, and is only Done with none.
        let retouching = self
            .retouch
            .as_ref()
            .map(crate::cards::retouch::Retouch::dabs);
        let word = match (retouching, self.crop_shape_in_force(id, fill)) {
            (Some(0), _) => "Done".to_string(),
            (Some(n), _) => format!("Apply · {n}"),
            (None, Some((_, shape))) => format!("Done · {shape}"),
            (None, None) => "Done".to_string(),
        };

        let size = crate::ui::canvas_pill_size(ui.painter(), &word);
        // `HANDLE_PICK_PX` below the box, the size badge's gap, so the pill stays off the handles.
        let centre = badge_frame(edge, size, HANDLE_PICK_PX).origin;

        let mut done = false;
        egui::Area::new(crop_exit_layer(id).id)
            .order(crop_exit_layer(id).order)
            .fixed_pos(centre - size * 0.5)
            .show(ui.ctx(), |ui| {
                // Allocated: the `Area`'s own response never reports a hover.
                let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                let hue = crate::ui::pill_hue(color::BADGE, resp.hovered());
                crate::ui::canvas_pill(ui.painter(), r.min, egui::Align2::LEFT_TOP, &word, hue);
                // No pointing hand (§9.2): the wash above is the hover answer.
                done = resp.clicked();
            });
        if done {
            match retouching {
                // As Enter does: the picture is written, the tool stays.
                Some(_) => self.finish_retouch(),
                // Through `choose_tool`, as `Enter` and `Escape` do.
                None => self.choose_tool(Tool::Select),
            }
        }
        Some(())
    }
}

/// The crop window's thirds: two hairlines each way across `window`, its screen
/// corners clockwise from the top-left, in the picture outline's dim ink.
fn crop_thirds(window: &[egui::Pos2]) -> Vec<egui::Shape> {
    let [tl, tr, _, bl] = window else {
        return Vec::new();
    };
    let (across, down) = (*tr - *tl, *bl - *tl);
    let stroke = egui::Stroke::new(1.0, color::SELECT_DIM);
    [1.0 / 3.0, 2.0 / 3.0]
        .into_iter()
        .flat_map(|t| {
            [
                egui::Shape::line_segment([*tl + across * t, *tl + across * t + down], stroke),
                egui::Shape::line_segment([*tl + down * t, *tl + down * t + across], stroke),
            ]
        })
        .collect()
}

/// Image editing's chrome: the dashed crop window, its four hollow corner
/// handles, and the outline of the whole picture behind it when there is one.
/// Both quads are screen corners, clockwise from the top-left.
fn crop_chrome(window: &[egui::Pos2], picture: Option<&[egui::Pos2]>) -> Vec<egui::Shape> {
    let mut out = Vec::new();
    if let Some(picture) = picture {
        out.push(egui::Shape::closed_line(
            picture.to_vec(),
            egui::Stroke::new(1.0, color::SELECT_DIM),
        ));
    }
    // Closed by repeating the first corner: `dashed_line` takes a polyline.
    let mut closed = window.to_vec();
    if let Some(first) = closed.first().copied() {
        closed.push(first);
    }
    out.extend(egui::Shape::dashed_line(
        &closed,
        egui::Stroke::new(CROP_STROKE_PX, color::SELECT),
        CROP_DASH_PX,
        CROP_GAP_PX,
    ));
    for at in window {
        out.push(egui::Shape::rect_stroke(
            egui::Rect::from_center_size(*at, egui::Vec2::splat(HANDLE_PX)),
            egui::CornerRadius::ZERO,
            egui::Stroke::new(HANDLE_STROKE_PX, color::SELECT),
            egui::StrokeKind::Middle,
        ));
    }
    out
}

/// The resize cursor for crop handle `h` on a layer drawn through `world`, at
/// the angle the handle faces once the layer's rotation is applied.
pub(super) fn crop_handle_cursor(world: Affine, h: Handle) -> Pointer {
    let (ox, oy) = h.outward();
    let d = (world * Point::new(ox, oy)) - (world * Point::ZERO);
    resize_cursor(egui::vec2(d.x as f32, d.y as f32))
}

/// The layer image editing's *Done* pill lives in; the pill and the wheel handler
/// must agree on the id, as for [`origin_fields_layer`].
pub(super) fn crop_exit_layer(id: NodeId) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(("crop-exit", id)))
}

#[cfg(test)]
mod crop_chrome_tests {
    //! Image editing's chrome: these pin the shapes `crop_chrome` returns, not where
    //! it is called from.

    use super::*;

    /// The window, 100×60 at (20, 30), corners clockwise from the top-left.
    fn window() -> Vec<egui::Pos2> {
        vec![
            egui::pos2(20.0, 30.0),
            egui::pos2(120.0, 30.0),
            egui::pos2(120.0, 90.0),
            egui::pos2(20.0, 90.0),
        ]
    }

    /// Every dash segment the chrome emitted, as endpoint pairs.
    fn segments(shapes: &[egui::Shape]) -> Vec<[egui::Pos2; 2]> {
        shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points, .. } => Some(*points),
                _ => None,
            })
            .collect()
    }

    /// All four sides carry dashes, asserted per side, at a weight no lighter than
    /// the handles.
    #[test]
    fn the_crop_window_is_dashed_on_all_four_sides() {
        let w = window();
        let segs = segments(&crop_chrome(&w, None));
        // Top y = 30, right x = 120, bottom y = 90, left x = 20.
        let on = |pick: fn(egui::Pos2) -> f32, at: f32| {
            segs.iter()
                .filter(|[a, b]| (pick(*a) - at).abs() < 0.51 && (pick(*b) - at).abs() < 0.51)
                .count()
        };
        for (name, count) in [
            ("top", on(|p| p.y, 30.0)),
            ("right", on(|p| p.x, 120.0)),
            ("bottom", on(|p| p.y, 90.0)),
            ("left", on(|p| p.x, 20.0)),
        ] {
            assert!(
                count > 0,
                "the {name} side carries no dashes — the quad was not closed, so \
                 the box is drawn with an edge missing. All sides: {segs:?}"
            );
        }
        // Genuinely dashed, measured against the constants so retuning follows.
        let perimeter = 2.0 * (100.0 + 60.0);
        let expect = (perimeter / (CROP_DASH_PX + CROP_GAP_PX)) as usize;
        assert!(
            segs.len() + 4 >= expect && segs.len() > 8,
            "{} segments for a {perimeter}pt perimeter at a {CROP_DASH_PX}/\
             {CROP_GAP_PX} dash, where about {expect} are due — that is not the \
             dash the constants describe",
            segs.len()
        );
        // The weight keeps it distinct from the 1.2px selection hairline.
        for s in &crop_chrome(&w, None) {
            if let egui::Shape::LineSegment { stroke, .. } = s {
                assert!(
                    stroke.width >= HANDLE_STROKE_PX,
                    "the dash paints {} against a {HANDLE_STROKE_PX}pt handle — \
                     a hairline with gaps in it reads as the selection box",
                    stroke.width
                );
            }
        }
    }

    /// An unclosed quad (four points, no repeat) leaves the left side bare, which is why `crop_chrome` closes it.
    #[test]
    fn an_unclosed_quad_leaves_one_side_bare() {
        let w = window();
        let segs = segments(&egui::Shape::dashed_line(
            &w,
            egui::Stroke::new(CROP_STROKE_PX, color::SELECT),
            CROP_DASH_PX,
            CROP_GAP_PX,
        ));
        let left = segs
            .iter()
            .filter(|[a, b]| (a.x - 20.0).abs() < 0.51 && (b.x - 20.0).abs() < 0.51)
            .count();
        assert_eq!(
            left, 0,
            "the unclosed version drew the left side after all, so the closing \
             step this test justifies is not doing anything"
        );
    }

    /// Four hollow handles, and the picture's outline (one closed `Path`) only when there is a crop.
    #[test]
    fn the_handles_are_hollow_and_the_pictures_outline_is_conditional() {
        let w = window();
        let count = |shapes: &[egui::Shape]| {
            let rects = shapes
                .iter()
                .filter(|s| matches!(s, egui::Shape::Rect(_)))
                .count();
            let paths = shapes
                .iter()
                .filter(|s| matches!(s, egui::Shape::Path(_)))
                .count();
            (rects, paths)
        };

        let (rects, paths) = count(&crop_chrome(&w, None));
        assert_eq!(rects, 4, "four corners, four handles");
        assert_eq!(paths, 0, "no crop, so no outline round the whole picture");

        let picture = vec![
            egui::pos2(0.0, 10.0),
            egui::pos2(200.0, 10.0),
            egui::pos2(200.0, 120.0),
            egui::pos2(0.0, 120.0),
        ];
        let shapes = crop_chrome(&w, Some(&picture));
        let (rects, paths) = count(&shapes);
        assert_eq!(rects, 4, "the handles did not change");
        assert_eq!(paths, 1, "the picture's outline is one closed path");

        // Hollow: a filled handle covers the corner it places.
        for s in &shapes {
            if let egui::Shape::Rect(r) = s {
                assert_eq!(
                    r.fill,
                    egui::Color32::TRANSPARENT,
                    "a crop handle is filled, so it covers the corner it marks"
                );
                assert!(r.stroke.width > 0.0, "a hollow handle needs its ring");
            }
        }
    }
}

#[cfg(test)]
mod crop_click_tests {
    //! A click in image-edit mode commits nothing: `crop_tx` writes `ImageFit::Crop`
    //! unconditionally, so a zero-delta pan would change the picture's mode.

    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{Fill, ImageEntry, ImageFit, ImageFormat, ImageSource, image::image_brush};

    /// A 100×100 rect carrying one picture fill, selected, with image editing armed
    /// and the picture's entry in the document (`crop_state` needs its shape).
    fn app_cropping(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        let image = mastik_core::ImageId("a-photo".into());
        doc.apply(&Transaction(vec![
            Operation::AddImage {
                id: image.clone(),
                entry: ImageEntry {
                    source: ImageSource::Embedded(vec![0u8; 8].into()),
                    format: ImageFormat::Png,
                    width: 200,
                    height: 100,
                },
            },
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: image_brush(image).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        app.tool = Tool::ImageEdit;
        app.canvas_px = (400, 300);
        app.session.camera.zoom = 1.0;
        app.session.camera.center = mastik_core::kurbo::Point::new(50.0, 50.0);
        (app, rect)
    }

    fn fit(app: &MastikApp, id: NodeId) -> ImageFit {
        match app.session.doc.get(id).expect("the rect").paint().fills[0]
            .brush
            .literal()
        {
            Some(mastik_core::Brush::Image(img)) => img.image.fit,
            other => panic!("the fixture paints a picture, not {other:?}"),
        }
    }

    /// One frame of `image_edit_input` alone, over a canvas-shaped response.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let size = egui::vec2(400.0, 300.0);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| {
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let resp = ui.interact(
                    rect,
                    egui::Id::unique("crop-click-canvas"),
                    egui::Sense::click_and_drag(),
                );
                app.image_edit_input(ui, &resp, rect, 1.0);
            },
        );
    }

    fn click(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A press and release with no travel commits nothing and changes no mode (asserted
    /// first, since the transaction itself is not a no-op: it writes `Crop`).
    /// flip: commit unconditionally → fails at the mode assertion (`Crop` for `Fill`).
    #[test]
    fn a_click_in_image_edit_mode_commits_nothing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_cropping(&ctx);
        let depth0 = app.session.history.undo_depth();
        assert_eq!(fit(&app, id), ImageFit::Fill, "the fixture is a Fill");

        let at = egui::pos2(200.0, 150.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, vec![click(at, true)]);
        frame(&ctx, &mut app, vec![click(at, false)]);
        frame(&ctx, &mut app, Vec::new());

        assert_eq!(
            fit(&app, id),
            ImageFit::Fill,
            "a click did not silently change the picture's mode"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth0,
            "and left no undo step behind it"
        );
    }

    /// Control for the test above: a drag that travels still commits and flips the mode.
    #[test]
    fn a_travelled_crop_pan_still_commits() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_cropping(&ctx);
        let depth0 = app.session.history.undo_depth();

        let at = egui::pos2(200.0, 150.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, vec![click(at, true)]);
        assert!(
            matches!(app.doc_now.drag, Drag::CropPan { .. }),
            "the press armed a pan, which is the state both tests are about"
        );
        for step in 1..=3 {
            let to = at + egui::vec2(10.0 * step as f32, 0.0);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        }
        let end = at + egui::vec2(30.0, 0.0);
        frame(&ctx, &mut app, vec![click(end, false)]);

        assert_eq!(fit(&app, id), ImageFit::Crop, "a real pan crops");
        assert_eq!(
            app.session.history.undo_depth() - depth0,
            1,
            "and is one undo step"
        );
    }

    /// A crop pan released with Space held still commits: the gesture in flight
    /// keeps the pointer through the whole canvas input, not just its own.
    /// flip: `tool_owner`'s image-edit rung asking `free` alone → fails at "a pan
    /// released under Space crops".
    #[test]
    fn a_crop_pan_released_under_space_still_commits() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_cropping(&ctx);
        let depth0 = app.session.history.undo_depth();
        let size = egui::vec2(400.0, 300.0);
        let normal = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                    let resp = ui.interact(
                        rect,
                        egui::Id::unique("crop-space-canvas"),
                        egui::Sense::click_and_drag(),
                    );
                    app.normal_mode_input(ui, &resp, rect, 1.0);
                },
            );
        };
        let space = |pressed| egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let at = egui::pos2(200.0, 150.0);
        normal(&mut app, vec![egui::Event::PointerMoved(at)]);
        normal(&mut app, vec![egui::Event::PointerMoved(at)]);
        normal(&mut app, vec![click(at, true)]);
        for step in 1..=3 {
            let to = at + egui::vec2(10.0 * step as f32, 0.0);
            normal(&mut app, vec![egui::Event::PointerMoved(to)]);
        }
        assert!(
            matches!(app.doc_now.drag, Drag::CropPan { .. }),
            "the fixture: a pan in flight"
        );
        let end = at + egui::vec2(30.0, 0.0);
        normal(&mut app, vec![space(true)]);
        normal(&mut app, vec![click(end, false)]);
        normal(&mut app, vec![space(false)]);
        assert_eq!(
            fit(&app, id),
            ImageFit::Crop,
            "a pan released under Space crops"
        );
        assert_eq!(app.session.history.undo_depth() - depth0, 1, "one step");
    }

    /// A crop pan whose picture stops being the edited one mid-drag ends, its
    /// preview with it, rather than waiting for a release it can no longer see.
    /// flip: `image_edit_input` returning on a lost edited image with the drag
    /// left up → fails at "the drag ends".
    #[test]
    fn a_crop_pan_whose_picture_is_deselected_ends() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _) = app_cropping(&ctx);
        let at = egui::pos2(200.0, 150.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut app, vec![click(at, true)]);
        let to = at + egui::vec2(30.0, 0.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        assert!(
            app.session.has_gesture_preview(),
            "the fixture: a pan previewed"
        );
        app.session.selection.clear();
        frame(&ctx, &mut app, vec![click(to, false)]);
        assert!(app.doc_now.drag.is_none(), "the drag ends");
        assert!(!app.session.has_gesture_preview(), "and its preview goes");
    }

    /// A shape picked on the card holds through a handle drag with Shift down;
    /// on Free, Shift holds the box's own shape.
    /// flip: `crop_held_shape` letting go of the card's shape under Shift →
    /// fails at "Shift keeps the picked shape".
    #[test]
    fn shift_does_not_let_go_of_a_picked_crop_shape() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_cropping(&ctx);
        let frame = KRect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(
            app.crop_held_shape(id, 0, frame, false),
            None,
            "Free holds nothing"
        );
        assert_eq!(
            app.crop_held_shape(id, 0, frame, true),
            Some(2.0),
            "Free with Shift holds the box's shape"
        );
        app.crop_aspect = crate::panels::CropAspect {
            picture: Some(mastik_core::ImageId("a-photo".into())),
            shape: crate::panels::CropShape::Square,
            portrait: false,
        };
        assert_eq!(app.crop_held_shape(id, 0, frame, false), Some(1.0));
        assert_eq!(
            app.crop_held_shape(id, 0, frame, true),
            Some(1.0),
            "Shift keeps the picked shape"
        );
    }

    /// A held crop handle keeps its resize cursor wherever the pointer goes: over
    /// the picture, where the open hand is, and off the layer, where the arrow is.
    /// flip: dropping `canvas_cursor`'s `Drag::CropResize` arm → fails at "over
    /// the picture".
    #[test]
    fn a_held_crop_handle_keeps_its_resize_cursor() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, id) = app_cropping(&ctx);
        let size = egui::vec2(400.0, 300.0);
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let icon = |app: &mut MastikApp, at: egui::Pos2| {
            let mut last = egui::CursorIcon::Default;
            for _ in 0..2 {
                let out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(area),
                        events: vec![egui::Event::PointerMoved(at)],
                        ..Default::default()
                    },
                    |ui| {
                        let resp = ui.interact(
                            area,
                            egui::Id::unique("crop-cursor-probe"),
                            egui::Sense::click_and_drag(),
                        );
                        app.canvas_cursor(ui, &resp, area, 1.0);
                    },
                );
                last = out.platform_output.cursor_icon;
            }
            last
        };
        // The layer spans 150..250 across and 100..200 down on this canvas.
        let inside = egui::pos2(200.0, 150.0);
        let outside = egui::pos2(40.0, 40.0);
        assert_eq!(
            icon(&mut app, inside),
            egui::CursorIcon::Grab,
            "fixture: at rest the picture shows the open hand"
        );
        let frame = KRect::new(0.0, 0.0, 100.0, 100.0);
        app.doc_now.drag = Drag::CropResize {
            id,
            fill: 0,
            handle: Handle::BottomRight,
            frame,
            start: frame,
            limit: frame,
            grab_world: Point::new(100.0, 100.0),
        };
        let resize = crop_handle_cursor(Affine::IDENTITY, Handle::BottomRight).0;
        assert_eq!(icon(&mut app, inside), resize, "over the picture");
        assert_eq!(icon(&mut app, outside), resize, "off the layer");
    }
}
