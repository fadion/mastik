//! Shape creation: where a drawn shape's corners land, the keys a create drag
//! reads in flight, the create transaction and its commit, a line's dragged
//! ends, the frame a new layer goes into, and the size badge under a shape
//! being drawn.

use super::*;

/// The refusal of a chart placed inside a component, an instance or a mask, in
/// the words every door that places a chart uses.
pub(crate) const CHART_BARRED: &str = "A chart cannot go inside a component, an instance or a mask";

impl MastikApp {
    /// A world point rounded to the pixel grid, when the grid is on, so a shape is
    /// born on whole pixels. Only the grid, not alignment snapping.
    pub(crate) fn pixel_point(&self, world: Point) -> Point {
        if !self.switches.snap_grid {
            return world;
        }
        Point::new(world.x.round(), world.y.round())
    }

    /// Where the far corner of what is being drawn sits: on the pixel grid, and
    /// with Shift, equal extents for boxes (text included) or a direction for a
    /// line, spiral or arc ([`Self::axial_corner`]). The pen arm is unreachable
    /// (`Tool::drags_a_box`) and kept so the fallthrough never squares a pen point.
    fn create_corner(&self, shape: Tool, start: Point, world: Point, shift: bool) -> Point {
        if !shift {
            return self.pixel_point(world);
        }
        match shape {
            Tool::Line | Tool::Spiral | Tool::Arc => self.axial_corner(start, world),
            Tool::Pen => self.pixel_point(world),
            // Rounded before squaring, or the "square" can be a pixel off.
            _ => squared_corner(start, self.pixel_point(world)),
        }
    }

    /// **Both** ends of what is being drawn — the pair every `edit::create_*`
    /// takes. With Alt the press point is the centre and the corner is mirrored
    /// through it, lines and arcs included; a spiral is drawn from its centre
    /// already. Constrain first, mirror second, so Alt+Shift stays square (or on
    /// its octant) and on the pixel grid.
    pub(super) fn create_box(
        &self,
        shape: Tool,
        start: Point,
        world: Point,
        shift: bool,
        alt: bool,
    ) -> (Point, Point) {
        let corner = self.create_corner(shape, start, world, shift);
        match alt && shape != Tool::Spiral {
            true => centred_ends(start, corner),
            false => (start, corner),
        }
    }

    /// `world` pulled onto the nearest eighth of a turn from `start` — a
    /// Shift-drawn line. The direction is an integer step like `(±1, ±1)`, so a
    /// grid-rounded endpoint keeps the exact angle; the length is the pointer's
    /// projection onto it, as [`snap::constrain`] does for a move.
    pub(crate) fn axial_corner(&self, start: Point, world: Point) -> Point {
        const OCTANT: f64 = std::f64::consts::TAU / 8.0;
        let d = world - start;
        if d.hypot() < 1e-9 {
            return start;
        }
        let angle = (d.y.atan2(d.x) / OCTANT).round() * OCTANT;
        let step = Vec2::new(angle.cos().round(), angle.sin().round());
        let mut t = d.dot(step) / step.dot(step);
        if self.switches.snap_grid {
            t = t.round();
        }
        start + step * t
    }

    /// Put one end of a line at `world`; the geometry is [`edit::move_line_end`]'s.
    ///
    /// Shift constrains to eighths about the other end ([`Self::axial_corner`]);
    /// otherwise the point snaps. Not both: a snapped point forced to 45° is on neither.
    pub(super) fn line_end_tx(
        &self,
        id: NodeId,
        which: LineEnd,
        world: Point,
        shift: bool,
    ) -> Transaction {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let Some((start_world, end_world)) = edit::line_ends_world(doc, res, id) else {
            return Transaction::default();
        };
        let anchor = match which {
            LineEnd::Start => end_world,
            LineEnd::End => start_world,
        };
        let target = if shift {
            self.axial_corner(anchor, world)
        } else {
            self.line_end_snap(id, anchor, world).at
        };
        edit::move_line_end(doc, res, id, which, target)
    }

    /// Where a dragged end of line `id` snaps, with `other` its other end: the
    /// tangent and perpendicular snaps are drawn from there.
    fn line_end_snap(&self, id: NodeId, other: Point, world: Point) -> snap::PointSnap {
        let mut s = self.point_snapping(&[id], None, world);
        if self.switches.snap_shapes {
            s.outlines.from.push(other);
        }
        snap::snap_point(world, (true, true), &s)
    }

    /// [`Self::line_end_snap`] for the overlay: what the drag of `which` end of
    /// `id` to `world` landed on. Nothing while Shift constrains the angle.
    pub(super) fn line_end_marks(
        &self,
        id: NodeId,
        which: LineEnd,
        world: Point,
        shift: bool,
    ) -> snap::Marks {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let Some((start, end)) = edit::line_ends_world(doc, res, id) else {
            return snap::Marks::default();
        };
        let other = match which {
            LineEnd::Start => end,
            LineEnd::End => start,
        };
        match shift {
            true => snap::Marks::default(),
            false => self.line_end_snap(id, other, world).into(),
        }
    }

    /// The two keys a create drag reads in flight (`docs/shortcuts.md` §9):
    /// `Space` repositions the uncommitted shape, `↑`/`↓` step its count: sides,
    /// points, a spiral's half turns or an arc's sweep (`tools::drawn_count`).
    /// `dispatch` drops a `Nudge` while a create drag is up, so the arrows do not
    /// also move the selection.
    pub(super) fn reshape_create(&mut self, ui: &egui::Ui, world: Point) {
        let space = space_down(ui);
        let snap = self.switches.snap_grid;
        let (up, down) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
            )
        });
        let Drag::Create {
            start,
            sides,
            last,
            shape,
            ..
        } = &mut self.doc_now.drag
        else {
            return;
        };
        // The far corner tracks the pointer, so moving `start` translates the box.
        // On the pixel grid `start` stays on whole pixels, the fraction it was not
        // moved by carried in `last` so a slow hand still moves it.
        let mut carried = Vec2::ZERO;
        if space {
            let moved = *start + (world - *last);
            *start = match snap {
                true => Point::new(moved.x.round(), moved.y.round()),
                false => moved,
            };
            carried = moved - *start;
        }
        *last = world - carried;

        *sides = tools::step_drawn_count(*shape, *sides, up, down);
    }

    pub(crate) fn begin_create(&mut self, world: Point) {
        let shape = self.tool;
        // Everything goes where it was drawn, frames included (§5.3).
        let (parent, parent_world) = self.draw_target(world);
        let id = self.session.ids.mint();
        self.doc_now.drag = Drag::Create {
            id,
            parent,
            parent_world,
            start: world,
            shape,
            sides: tools::drawn_count(shape),
            last: world,
        };
        // A chart cannot live inside a component, an instance or a mask: said at
        // the press, in the tool's words, rather than refused at the release.
        if shape == Tool::Chart && self.chart_barred_here(world) {
            self.doc_now.drag = Drag::None;
            self.session.fail(CHART_BARRED);
        }
    }

    /// Whether a chart drawn at `world` would be refused for where it lands:
    /// tried on a copy of the document, so the rule stays the core's alone.
    fn chart_barred_here(&self, world: Point) -> bool {
        let Some(tx) = self.create_tx(world, world + Vec2::new(1.0, 1.0)) else {
            return false;
        };
        let mut trial = self.session.doc.clone();
        matches!(
            trial.apply(&tx),
            Err(mastik_core::OpError::ChartPlacement(
                _,
                mastik_core::chart::PlacementRule::InComponent
            ))
        )
    }

    /// Turn the live `Drag::Create` into a committed layer spanning `from`–`to`:
    /// the one tail for the drag's release and [`Self::click_create`]. Clears
    /// `self.doc_now.drag` on every path, or the next frame's overlay reads it again.
    pub(crate) fn commit_create(&mut self, id: NodeId, shape: Tool, from: Point, to: Point) {
        // A video still preparing is drawn as a spot it lands in once ready.
        if shape == Tool::Image
            && self.pending_images.is_empty()
            && let Drag::Create { start, .. } = self.doc_now.drag
        {
            self.doc_now.drag = Drag::None;
            let world = KRect::from_points(from, to);
            self.spot_pending_video(crate::import::Spot { at: start, world });
            return;
        }
        let tx = self.create_tx(from, to);
        self.doc_now.drag = Drag::None;
        let label = match shape {
            Tool::Frame => "Add frame",
            Tool::Slice => "Add slice",
            Tool::Rect => "Add rectangle",
            Tool::Ellipse => "Add ellipse",
            Tool::Polygon => "Add polygon",
            Tool::Star => "Add star",
            Tool::Line => "Add line",
            Tool::Spiral => "Add spiral",
            Tool::Arc => "Add arc",
            Tool::Text => "Add text",
            Tool::Image => "Place image",
            Tool::Chart => "Insert chart",
            _ => "Add shape",
        };
        self.session
            .name_step(label, crate::menu::Item::Tool(shape).spec().glyph);
        if let Some(tx) = tx
            && self.session.commit(tx)
        {
            self.session.selection.set_one(id);
            if shape == Tool::Text {
                self.open_text_session(id);
            } else if shape == Tool::Image {
                self.placed_one_image();
            } else if shape == Tool::Slice {
                // Slices are cut in runs, so the tool stays on.
                self.session
                    .info("Slice cut; it exports PNG at 1× until you change it");
            } else {
                self.choose_tool(Tool::Select);
                self.session.info("Created shape");
            }
        }
    }

    /// A shape at [`tools::CLICK_CREATE_SIZE`] where the pointer clicked, for the
    /// tools whose click answers [`ClickCreate::DefaultBox`]. Synthesizes a
    /// short-lived `Drag::Create` for the release's tail, not a second creation
    /// path. The press is the top-left corner, or the centre with Alt.
    pub(crate) fn click_create(&mut self, world: Point, alt: bool) {
        self.begin_create(self.pixel_point(world));
        let Drag::Create {
            id, start, shape, ..
        } = self.doc_now.drag
        else {
            return;
        };
        let (from, to) = click_box(start, alt, tools::click_size(shape));
        self.commit_create(id, shape, from, to);
    }

    /// Build the create transaction for the in-flight `Drag::Create`. Both ends
    /// are passed in: under Alt the near one is mirrored ([`Self::create_box`]).
    pub(super) fn create_tx(&self, start: Point, corner: Point) -> Option<Transaction> {
        let Drag::Create {
            id,
            parent,
            parent_world,
            shape,
            sides,
            ..
        } = &self.doc_now.drag
        else {
            return None;
        };
        let (id, parent, parent_world, shape, sides) =
            (*id, *parent, *parent_world, *shape, *sides);
        let index = self.child_count(parent);
        // Settings ▸ Canvas ▸ *New layers*. A chart keeps its own white ground.
        let (frame_fill, shape_fill) = (self.prefs.canvas.frame_fill, self.prefs.canvas.shape_fill);
        Some(match shape {
            Tool::Frame => {
                edit::create_artboard(id, parent, index, parent_world, start, corner, frame_fill)
            }
            Tool::Chart => edit::create_chart(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                mastik_core::chart::starting_ground(&self.session.doc, parent),
                mastik_core::chart::Chart::sample(self.switches.rail_chart),
            ),
            Tool::Slice => edit::create_slice(id, parent, index, parent_world, start, corner),
            Tool::Rect => {
                edit::create_rect(id, parent, index, parent_world, start, corner, shape_fill)
            }
            Tool::Ellipse => {
                edit::create_ellipse(id, parent, index, parent_world, start, corner, shape_fill)
            }
            Tool::Polygon => edit::create_polygon(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                sides,
                shape_fill,
            ),
            Tool::Star => edit::create_star(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                sides,
                shape_fill,
            ),
            Tool::Line => edit::create_line(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                PEN_STROKE_COLOR,
                PEN_STROKE_WIDTH,
            ),
            Tool::Spiral => edit::create_spiral(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                sides,
                edit::solid_stroke(PEN_STROKE_COLOR, PEN_STROKE_WIDTH),
            ),
            Tool::Arc => edit::create_arc(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                edit::arc_sweep(sides),
                edit::solid_stroke(PEN_STROKE_COLOR, PEN_STROKE_WIDTH),
            ),
            Tool::Text => edit::create_text(
                id,
                parent,
                index,
                parent_world,
                start,
                corner,
                &self.new_text_parts(),
            ),
            // `None` when the cursor has nothing left to place.
            Tool::Image => {
                let pending = self.pending_images.first()?;
                let (pid, entry, given) = (
                    pending.id.clone(),
                    (!self.session.doc.has_image(&pending.id)).then(|| pending.entry.clone()),
                    pending.name.clone(),
                );
                edit::create_image_in_box(
                    id,
                    parent,
                    index,
                    parent_world,
                    start,
                    corner,
                    pid,
                    entry,
                    Some(self.image_layer_name(parent, given)),
                )
            }
            // Not box-dragging tools (`drags_a_box`).
            Tool::Pen
            | Tool::Pencil
            | Tool::Node
            | Tool::ImageEdit
            | Tool::Select
            | Tool::Scale
            | Tool::ShapeBuilder
            | Tool::Knife
            | Tool::Hand
            | Tool::Eyedropper => {
                return None;
            }
        })
    }

    /// The innermost frame **containing** the point, by its true rectangle as
    /// guides take it ([`Self::frame_at_world`]), so a rotated frame's corners
    /// outside it are open canvas. No fallback — see [`Self::draw_target`],
    /// which is what creation goes through.
    pub(super) fn target_artboard(&self, world: Point) -> Option<(NodeId, Affine)> {
        let id = self.frame_at_world(world)?;
        Some((id, self.session.resolved.world_transform(id)?))
    }

    /// Where a layer drawn at `world` belongs: the frame under the point, or the
    /// current page; there is no fallback frame.
    pub(crate) fn draw_target(&self, world: Point) -> (NodeId, Affine) {
        self.target_artboard(world)
            .unwrap_or((self.session.page, Affine::IDENTITY))
    }

    /// `into` with its world transform where a caller chose the parent (a side
    /// panel drop, `drop_container_at`), else [`Self::draw_target`]'s answer.
    pub(super) fn parent_or_target(&self, into: Option<NodeId>, world: Point) -> (NodeId, Affine) {
        match into {
            Some(p) => (
                p,
                self.session
                    .preview_world_transform(p)
                    .unwrap_or(Affine::IDENTITY),
            ),
            None => self.draw_target(world),
        }
    }

    /// The box the in-flight create drag would commit, in world units; one answer
    /// for the outline and the pill. `None` with no create, no pointer, or the
    /// Line tool.
    pub(super) fn create_outline_box(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<KRect> {
        let Drag::Create { start, shape, .. } = &self.doc_now.drag else {
            return None;
        };
        if matches!(shape, Tool::Line | Tool::Spiral | Tool::Arc) {
            return None;
        }
        let p = resp.interact_pointer_pos()?;
        let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
        let (from, to) = self.create_box(*shape, *start, self.to_world(p, rect, ppp), shift, alt);
        Some(KRect::new(
            from.x.min(to.x),
            from.y.min(to.y),
            from.x.max(to.x),
            from.y.max(to.y),
        ))
    }

    /// The size pill under a shape being *drawn*: `draw_size_badge` reads
    /// `selection.ids()`, and a shape being drawn is not selected until it commits.
    /// The count `↑`/`↓` step goes beside the pointer: a polygon's sides or a star's
    /// points as well as the size, a spiral's turns or an arc's sweep instead.
    pub(super) fn draw_create_badge(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) -> Option<()> {
        // Beside the pointer, as every pointer readout sits (`overlays::paint::paint_label`).
        // A polygon or star keeps its size pill too; a spiral or arc has no box.
        if let Drag::Create { shape, sides, .. } = &self.doc_now.drag
            && let Some(label) = tools::drawn_count_label(*shape, *sides)
            && let Some(at) = resp.interact_pointer_pos()
        {
            crate::overlays::paint::paint_label(painter, at, &label, None, color::BADGE);
        }
        let box_ = self.create_outline_box(ui, rect, ppp, resp)?;
        let label = size_label(box_);
        // Upright, so the edge is stated rather than searched for.
        let screen = self.world_rect_to_screen(box_, rect, ppp);
        let edge = BadgeEdge {
            mid: egui::pos2(screen.center().x, screen.bottom()),
            dir: egui::vec2(1.0, 0.0),
            out: egui::vec2(0.0, 1.0),
        };
        paint_size_pill(painter, edge, label, &[], color::BADGE);
        Some(())
    }
}
