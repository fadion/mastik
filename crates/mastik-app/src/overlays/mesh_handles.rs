//! The mesh gradient's points and lines on the canvas.
//!
//! **The open picker is the mode**, as for a gradient (`crate::overlays::gradient`): while it
//! edits a mesh fill or stroke of the one selected layer under a selecting tool,
//! the canvas draws the mesh's lines along its patch edges and a handle at every
//! point, and the selection box steps aside (`MastikApp::gradient_handles_up`).
//!
//! A click picks a point, Shift adds or drops one, and a Shift-drag inside the
//! layer picks every point in a box; the picker's colour controls edit the picked
//! points (`MastikApp::spread_mesh_colour`). A picked point shows its handles.
//! Dragging a point carries the other picked points and their handles, snapping to
//! the layer box's nine points as a gradient's ends do; dragging a handle bends the
//! edges it leads, its opposite turning with it unless Alt is held. A click on a
//! line adds the crossing line there, splitting the patches so nothing moves, and a
//! right-click on a point offers to remove its row or its column. Every canvas edit
//! is one *Gradient* step through the picker's slot verbs, as a gradient drag is.

use crate::app::MastikApp;
use crate::gesture::Drag;
use crate::input::Mode;
use crate::overlays::gradient::{GUIDE_PICK_PX, HANDLE_R, PICK_PX};
use crate::panels::paint::PaintSlot;
use crate::theme::{color, icon};
use crate::ui::color_to_egui;
use eframe::egui;
use mastik_core::kurbo::{Affine, CubicBez, ParamCurve, Point, Vec2};
use mastik_core::mesh::{self, Line, MeshGradient};
use mastik_core::{Brush, NodeId};

/// How many straight pieces an edge is drawn and hit-tested as.
const EDGE_STEPS: usize = 24;
/// A handle's dot, as a path handle's.
const HANDLE_DOT_R: f32 = crate::canvas::HANDLE_DOT_PX;

/// What a press on the mesh grabbed: point `i`, or point `i`'s handle toward
/// `side` (one of `mesh::UP`, `RIGHT`, `DOWN`, `LEFT`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grab {
    Point(usize),
    Handle(usize, usize),
}

/// A spot on one of the mesh's edges: the edge's line and patch, the parameter
/// along it, and where it is on screen.
#[derive(Clone, Copy, Debug)]
struct OnLine {
    line: Line,
    r: usize,
    c: usize,
    t: f64,
    at: egui::Pos2,
}

/// The edited mesh laid out on screen for one frame.
struct Marks {
    id: NodeId,
    slot: PaintSlot,
    /// As drawn.
    mesh: MeshGradient,
    /// The mesh's unit box to world.
    unit: Affine,
    points: Vec<egui::Pos2>,
    /// The picked points' handles: point, side, and the handle's end.
    handles: Vec<(usize, usize, egui::Pos2)>,
    /// Each edge's line and patch, and its polyline on screen.
    edges: Vec<(Line, usize, usize, Vec<egui::Pos2>)>,
    picked: Vec<usize>,
}

impl Marks {
    /// The handle or point within [`PICK_PX`] of `at`, handles first.
    fn grab_at(&self, at: egui::Pos2) -> Option<Grab> {
        let nearest = |items: &mut dyn Iterator<Item = (Grab, egui::Pos2)>| {
            items
                .map(|(g, p)| (g, p.distance(at)))
                .filter(|(_, d)| *d <= PICK_PX)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(g, _)| g)
        };
        nearest(
            &mut self
                .handles
                .iter()
                .map(|(i, side, p)| (Grab::Handle(*i, *side), *p)),
        )
        .or_else(|| {
            nearest(
                &mut self
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (Grab::Point(i), *p)),
            )
        })
    }

    /// The nearest spot on an edge within [`GUIDE_PICK_PX`] of `at`.
    fn on_line(&self, at: egui::Pos2) -> Option<OnLine> {
        let mut best: Option<(OnLine, f32)> = None;
        for (line, r, c, pts) in &self.edges {
            for (k, seg) in pts.windows(2).enumerate() {
                let (a, b) = (seg[0], seg[1]);
                let ab = b - a;
                let s = ((at - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                let foot = a + ab * s;
                let d = foot.distance(at);
                if d <= GUIDE_PICK_PX && best.is_none_or(|(_, b)| d < b) {
                    let t = (k as f64 + f64::from(s)) / EDGE_STEPS as f64;
                    let spot = OnLine {
                        line: *line,
                        r: *r,
                        c: *c,
                        t,
                        at: foot,
                    };
                    best = Some((spot, d));
                }
            }
        }
        best.map(|(s, _)| s)
    }

    /// Whether `at` is inside the mesh's unit box on screen, where a Shift-drag
    /// picks points.
    fn inside(&self, at: egui::Pos2, to_s: impl Fn(Point) -> egui::Pos2) -> bool {
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .map(|(x, y)| to_s(self.unit * Point::new(x, y)));
        let side = |a: egui::Pos2, b: egui::Pos2| (b - a).x * (at - a).y - (b - a).y * (at - a).x;
        let signs: Vec<f32> = (0..4)
            .map(|i| side(corners[i], corners[(i + 1) % 4]))
            .collect();
        signs.iter().all(|s| *s >= 0.0) || signs.iter().all(|s| *s <= 0.0)
    }
}

/// The end of handle `side` of point `i`: the control point of the edge it leads,
/// a zero handle's a third of the way along. `None` toward no neighbour.
fn handle_end(m: &MeshGradient, i: usize, side: usize) -> Option<Point> {
    let (r, c) = (i / m.cols, i % m.cols);
    match side {
        mesh::UP if r > 0 => Some(m.col_edge(r - 1, c).p2),
        mesh::DOWN if r + 1 < m.rows => Some(m.col_edge(r, c).p1),
        mesh::LEFT if c > 0 => Some(m.row_edge(r, c - 1).p2),
        mesh::RIGHT if c + 1 < m.cols => Some(m.row_edge(r, c).p1),
        _ => None,
    }
}

/// `edge` as [`EDGE_STEPS`] straight pieces under `to_s`.
fn polyline(edge: CubicBez, to_s: impl Fn(Point) -> egui::Pos2) -> Vec<egui::Pos2> {
    (0..=EDGE_STEPS)
        .map(|k| to_s(edge.eval(k as f64 / EDGE_STEPS as f64)))
        .collect()
}

impl MastikApp {
    /// The mesh the open picker is editing on the canvas: its layer, its slot and
    /// the mesh as drawn. `None` unless a selecting tool is up, the picker shows
    /// the mesh face for a fill or a stroke, and that layer is the whole selection.
    pub(crate) fn edited_mesh(&self) -> Option<(NodeId, PaintSlot, MeshGradient)> {
        if self.doc_now.mode != Mode::Normal || !self.selecting() {
            return None;
        }
        let p = self.doc_now.picker.as_ref()?;
        if p.browse || !matches!(p.slot, PaintSlot::Fill(_) | PaintSlot::Stroke(_)) {
            return None;
        }
        if self.session.selection.ids() != [p.node] {
            return None;
        }
        match self.slot_brush(p.node, p.slot)? {
            Brush::Mesh(m) => Some((p.node, p.slot, m)),
            _ => None,
        }
    }

    /// The mesh's unit box to world for layer `id`: its paint box, under the
    /// layer's transform.
    fn mesh_unit(&self, id: NodeId) -> Option<Affine> {
        let world = self.session.preview_world_transform(id)?;
        let b = self.mesh_box(id)?;
        Some(world * mesh::framing(b).transform)
    }

    /// The box the renderer frames a mesh on: the drawn outline's bounds, which
    /// for a pie ellipse or a rounded polygon or star lie inside the layer's box.
    fn mesh_box(&self, id: NodeId) -> Option<mastik_core::kurbo::Rect> {
        use mastik_core::kurbo::Shape;
        let s = &self.session;
        let kind = s.display_node(id)?.kind().clone();
        if matches!(
            kind,
            mastik_core::NodeKind::Ellipse { .. }
                | mastik_core::NodeKind::Polygon { .. }
                | mastik_core::NodeKind::Star { .. }
        ) {
            // The resolve's outline holds a layout's stretch; a preview's kind is
            // the drag's, read from it.
            let committed = s.doc.get(id).is_some_and(|n| *n.kind() == kind);
            let path = match committed {
                true => s.resolved.local_path(&s.doc, id),
                false => mastik_core::geometry::local_path(&kind),
            };
            if let Some(p) = path {
                return Some(p.bounding_box());
            }
        }
        s.preview_local_box(id)
    }

    fn mesh_marks(&self, rect: egui::Rect, ppp: f32) -> Option<Marks> {
        let (id, slot, m) = self.edited_mesh()?;
        let unit = self.mesh_unit(id)?;
        let to_s = |p: Point| self.to_screen(unit * p, rect, ppp);
        let picked = self.mesh_picked_points(&Brush::Mesh(m.clone()));
        let points = m.points.iter().map(|p| to_s(p.at)).collect();
        let handles = picked
            .iter()
            .flat_map(|i| {
                [mesh::UP, mesh::RIGHT, mesh::DOWN, mesh::LEFT]
                    .into_iter()
                    .filter_map(|side| handle_end(&m, *i, side).map(|h| (*i, side, to_s(h))))
                    .collect::<Vec<_>>()
            })
            .collect();
        let edges = m
            .edges()
            .map(|(line, r, c, e)| (line, r, c, polyline(e, to_s)))
            .collect();
        Some(Marks {
            id,
            slot,
            mesh: m,
            unit,
            points,
            handles,
            edges,
            picked,
        })
    }

    /// Whether the mesh's handles take a press at `screen` — its rung of the
    /// pointer owner's chrome ladder (`canvas::chrome_at`).
    pub(crate) fn mesh_claims(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        self.mesh_marks(rect, ppp)
            .is_some_and(|m| m.grab_at(screen).is_some() || m.on_line(screen).is_some())
    }

    /// The cursor over the mesh: a grab over a point or a handle, the plain arrow
    /// over a bare line, where the ghost dot is the affordance. `None` elsewhere.
    pub(crate) fn mesh_cursor(
        &self,
        screen: Option<egui::Pos2>,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<crate::cursor::Pointer> {
        if matches!(self.doc_now.drag, Drag::Mesh { .. }) {
            return Some(crate::cursor::handle_cursor(true));
        }
        let m = self.mesh_marks(rect, ppp)?;
        let at = screen?;
        if self.selection_locked() {
            return None;
        }
        if m.grab_at(at).is_some() {
            return Some(crate::cursor::handle_cursor(false));
        }
        m.on_line(at).map(|_| crate::cursor::arrow(None))
    }

    /// Pick point `i`: alone, or with `add` added to the picked ones (or dropped
    /// from them when already there).
    fn pick_mesh_point(&mut self, i: usize, add: bool) {
        let Some(p) = &mut self.doc_now.picker else {
            return;
        };
        p.hex = None;
        match (add, p.mesh_points.iter().position(|q| *q == i)) {
            (true, Some(at)) => {
                p.mesh_points.remove(at);
            }
            (true, None) => p.mesh_points.push(i),
            (false, _) => p.mesh_points = vec![i],
        }
    }

    /// Start a drag on the point or handle under `grab`, picking the point first
    /// when it is not picked; with `shift` and nothing under it, inside the layer,
    /// a box pick. False when the press is not the mesh's.
    pub(crate) fn begin_mesh_drag(
        &mut self,
        grab: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        shift: bool,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.mesh_marks(rect, ppp) else {
            return false;
        };
        let press = self.to_world(grab, rect, ppp);
        match m.grab_at(grab) {
            Some(g) => {
                if let Grab::Point(i) = g
                    && !m.picked.contains(&i)
                {
                    self.pick_mesh_point(i, shift);
                }
                self.doc_now.drag = Drag::Mesh {
                    id: m.id,
                    slot: m.slot,
                    grab: g,
                    from: Box::new(m.mesh),
                    press,
                };
                true
            }
            None if shift && m.inside(grab, |p| self.to_screen(p, rect, ppp)) => {
                self.doc_now.drag = Drag::MeshPick { origin: press };
                true
            }
            None => false,
        }
    }

    /// A click on the mesh: on a point it picks it (Shift adds or drops it), on a
    /// handle it does nothing more, on a bare line it adds the crossing line there.
    /// True when the click was the mesh's.
    pub(crate) fn mesh_click(
        &mut self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
        shift: bool,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.mesh_marks(rect, ppp) else {
            return false;
        };
        match m.grab_at(screen) {
            Some(Grab::Point(i)) => {
                self.pick_mesh_point(i, shift);
                return true;
            }
            Some(Grab::Handle(..)) => return true,
            None => {}
        }
        let Some(spot) = m.on_line(screen) else {
            return false;
        };
        let next = match spot.line {
            Line::Row => m.mesh.with_column(spot.c, spot.t),
            Line::Column => m.mesh.with_row(spot.r, spot.t),
        };
        if let Some(next) = next {
            let step = match spot.line {
                Line::Row => "Add mesh column",
                Line::Column => "Add mesh row",
            };
            self.session.name_step(step, icon::PLUS);
            self.write_slot(m.id, m.slot, Brush::Mesh(next));
            self.clear_mesh_points();
        }
        true
    }

    /// A right-click on a point picks it and opens its menu (*Remove row*,
    /// *Remove column*). True when it landed on the mesh's handles, which claim
    /// it from the layer's menu either way.
    pub(crate) fn mesh_secondary(
        &mut self,
        ctx: &egui::Context,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.mesh_marks(rect, ppp) else {
            return false;
        };
        let Some(g) = m.grab_at(screen) else {
            return false;
        };
        if let Grab::Point(point) = g {
            if !m.picked.contains(&point) {
                self.pick_mesh_point(point, false);
            }
            let target = crate::menu::Target::MeshPoint {
                id: m.id,
                slot: m.slot,
                point,
            };
            let world = self.to_world(screen, rect, ppp);
            self.open_context_menu(ctx, target, Some(world));
        }
        true
    }

    /// Remove the row (`row`) or the column through point `point` of the mesh in
    /// `slot` of `id`, as one *Remove mesh row* / *Remove mesh column* step. Refused at two lines, with the
    /// menu row's reason.
    pub(crate) fn remove_mesh_line(
        &mut self,
        id: NodeId,
        slot: PaintSlot,
        point: usize,
        row: bool,
    ) {
        let Some(Brush::Mesh(m)) = self.slot_brush(id, slot) else {
            return;
        };
        let next = match row {
            true => m.without_row(point / m.cols),
            false => m.without_column(point % m.cols),
        };
        let Some(next) = next else {
            self.session.info(MESH_LINES_REFUSED);
            return;
        };
        let (step, glyph) = match row {
            true => ("Remove mesh row", icon::ROWS),
            false => ("Remove mesh column", icon::COLUMNS),
        };
        self.session.name_step(step, glyph);
        self.write_slot(id, slot, Brush::Mesh(next));
        self.clear_mesh_points();
    }

    /// The mesh a drag makes with the pointer at `world`, re-derived from `from`
    /// (the mesh at the press, `press` the press in world space).
    #[allow(clippy::too_many_arguments)]
    fn mesh_drag(
        &self,
        id: NodeId,
        grab: Grab,
        from: &MeshGradient,
        press: Point,
        world: Point,
        (shift, alt): (bool, bool),
        rect: egui::Rect,
        ppp: f32,
    ) -> MeshGradient {
        let Some(unit) = self
            .mesh_unit(id)
            .filter(|t| mastik_core::build::affine_is_invertible(*t))
        else {
            return from.clone();
        };
        let to_unit = unit.inverse();
        let mut out = from.clone();
        match grab {
            Grab::Point(i) => {
                let Some(p) = from.points.get(i) else {
                    return out;
                };
                let mut d = to_unit * world - to_unit * press;
                // The grabbed point snaps to the box, in the layer's own space, and
                // the rest of the picked points move with it.
                if !shift
                    && let (Some(xf), Some(b)) =
                        (self.session.preview_world_transform(id), self.mesh_box(id))
                {
                    let f = mesh::framing(b).transform;
                    let snapped = self.box_snapped(id, xf, f * (p.at + d), rect, ppp);
                    if mastik_core::build::affine_is_invertible(f) {
                        d = (f.inverse() * snapped) - p.at;
                    }
                }
                let mut moved = self.mesh_picked_points(&Brush::Mesh(from.clone()));
                if !moved.contains(&i) {
                    moved = vec![i];
                }
                for j in moved {
                    if let Some(q) = out.points.get_mut(j) {
                        q.at += d;
                    }
                }
            }
            Grab::Handle(i, side) => {
                let Some(p) = from.points.get(i) else {
                    return out;
                };
                let to = to_unit * world - p.at;
                // The opposite handle turns with this one, as a smooth path node's
                // does, once it is a handle of its own.
                let opposite = (side + 2) % 4;
                if !alt
                    && out.points[i].handles[opposite] == Vec2::ZERO
                    && let Some(end) = handle_end(from, i, opposite)
                {
                    out.points[i].handles[opposite] = end - p.at;
                }
                out.set_handle(i, side, to, !alt);
            }
        }
        out
    }

    /// Preview a mesh drag, or the box of a box pick; `world` is the pointer.
    pub(crate) fn update_mesh_drag(&mut self, world: Point, shift: bool, alt: bool) {
        let Drag::Mesh {
            id,
            slot,
            grab,
            from,
            press,
        } = &self.doc_now.drag
        else {
            return;
        };
        let (id, slot, grab, press) = (*id, *slot, *grab, *press);
        let from = from.clone();
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let next = self.mesh_drag(id, grab, &from, press, world, (shift, alt), rect, ppp);
        self.preview_slot(id, slot, Brush::Mesh(next));
    }

    /// Commit a mesh drag: one *Gradient* step for the whole gesture.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_mesh_drag(
        &mut self,
        id: NodeId,
        slot: PaintSlot,
        grab: Grab,
        from: &MeshGradient,
        press: Point,
        world: Point,
        (shift, alt): (bool, bool),
    ) {
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let next = self.mesh_drag(id, grab, from, press, world, (shift, alt), rect, ppp);
        if next == *from {
            self.session.clear_preview();
            return;
        }
        self.session.name_step("Gradient", icon::PAINT_BUCKET);
        self.write_slot(id, slot, Brush::Mesh(next));
    }

    /// End a box pick from `origin` to `world`: every point inside the box joins
    /// the picked ones.
    pub(crate) fn finish_mesh_pick(&mut self, origin: Point, world: Point) {
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let Some(m) = self.mesh_marks(rect, ppp) else {
            return;
        };
        let area = egui::Rect::from_two_pos(
            self.to_screen(origin, rect, ppp),
            self.to_screen(world, rect, ppp),
        );
        let inside: Vec<usize> = m
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| area.contains(**p))
            .map(|(i, _)| i)
            .collect();
        if let Some(p) = &mut self.doc_now.picker {
            for i in inside {
                if !p.mesh_points.contains(&i) {
                    p.mesh_points.push(i);
                }
            }
            p.hex = None;
        }
    }

    /// Whether arrows and Delete are the mesh's: its handles are up and a point is
    /// picked.
    pub(crate) fn mesh_points_up(&self) -> bool {
        self.edited_mesh()
            .is_some_and(|(_, _, m)| !self.mesh_picked_points(&Brush::Mesh(m)).is_empty())
    }

    /// Move the picked points by `delta`, in world units as every nudge is, one
    /// *Gradient* step for a run of taps.
    pub(crate) fn nudge_mesh_points(&mut self, delta: Vec2) {
        let Some((id, slot, mut m)) = self.edited_mesh() else {
            return;
        };
        let Some(unit) = self
            .mesh_unit(id)
            .filter(|t| mastik_core::build::affine_is_invertible(*t))
        else {
            return;
        };
        let to_unit = unit.inverse();
        let d = to_unit * (Point::ZERO + delta) - to_unit * Point::ZERO;
        for i in self.mesh_picked_points(&Brush::Mesh(m.clone())) {
            m.points[i].at += d;
        }
        self.session.name_step("Gradient", icon::PAINT_BUCKET);
        self.write_slot_step(id, slot, Brush::Mesh(m), "nudge-mesh");
    }

    /// The mesh's lines, its points and the picked points' handles, a ghost dot
    /// where a click on a line would add one, and the box of a box pick.
    pub(crate) fn draw_mesh_handles(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        pointer_world: Option<Point>,
    ) {
        let Some(m) = self.mesh_marks(rect, ppp) else {
            return;
        };
        // The gradient guide's ink.
        let under = egui::Stroke::new(3.0, egui::Color32::from_black_alpha(115));
        let line = egui::Stroke::new(1.0, egui::Color32::WHITE);
        for (_, _, _, pts) in &m.edges {
            painter.add(egui::Shape::line(pts.clone(), under));
        }
        for (_, _, _, pts) in &m.edges {
            painter.add(egui::Shape::line(pts.clone(), line));
        }
        // Handles under the points they hang from, as on a path.
        for (i, _, end) in &m.handles {
            let at = m.points[*i];
            painter.line_segment([at, *end], egui::Stroke::new(1.0, color::SELECT_DIM));
            painter.circle_filled(*end, HANDLE_DOT_R, color::SELECT);
        }
        let pointer = painter.ctx().input(|i| i.pointer.latest_pos());
        if self.doc_now.drag.is_none()
            && let Some(at) = pointer
            && m.grab_at(at).is_none()
            && !self.selection_locked()
            && let Some(spot) = m.on_line(at)
        {
            painter.circle_stroke(
                spot.at,
                HANDLE_R - 1.5,
                egui::Stroke::new(3.0, egui::Color32::from_black_alpha(90)),
            );
            painter.circle_stroke(
                spot.at,
                HANDLE_R - 1.5,
                egui::Stroke::new(1.5, egui::Color32::WHITE),
            );
            let text = match spot.line {
                Line::Row => "Add mesh column",
                Line::Column => "Add mesh row",
            };
            let hue = crate::canvas::chrome_hue(&self.session.doc, m.id);
            crate::overlays::paint::paint_label(painter, at, text, None, hue);
        }
        let ring = egui::Stroke::new(2.0, color::SELECT);
        for (i, at) in m.points.iter().enumerate() {
            if m.picked.contains(&i) {
                painter.circle_stroke(*at, HANDLE_R + 5.0, ring);
            }
            painter.circle_stroke(
                *at,
                HANDLE_R + 1.5,
                egui::Stroke::new(1.0, egui::Color32::from_black_alpha(90)),
            );
            painter.circle_filled(*at, HANDLE_R, color_to_egui(m.mesh.points[i].colour));
            painter.circle_stroke(*at, HANDLE_R, egui::Stroke::new(2.0, egui::Color32::WHITE));
        }
        if let (Drag::MeshPick { origin }, Some(end)) = (&self.doc_now.drag, pointer_world) {
            let r = egui::Rect::from_two_pos(
                self.to_screen(*origin, rect, ppp),
                self.to_screen(end, rect, ppp),
            );
            painter.rect_filled(r, egui::CornerRadius::ZERO, color::MARQUEE_FILL);
            painter.rect_stroke(
                r,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.0, color::SELECT),
                egui::StrokeKind::Middle,
            );
        }
    }
}

/// Why a mesh's row or column cannot go, as its menu row and the status line say.
pub(crate) const MESH_LINES_REFUSED: &str = "A mesh keeps at least two lines each way";

#[cfg(test)]
mod canvas_tests {
    use super::*;
    use crate::panels::Picker;
    use mastik_core::kurbo::Size;
    use mastik_core::peniko::Color;
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };

    /// A selected 200 × 100 rect at the origin filled with an even `rows` × `cols`
    /// mesh, red at the top left and blue at the bottom right, the picker open on
    /// that fill, the camera on the rect's centre at 100%.
    fn app_with_a_mesh(ctx: &egui::Context, rows: usize, cols: usize) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x3E5);
        let root = ids.mint();
        let rect = ids.mint();
        let red = Color::from_rgb8(255, 0, 0);
        let blue = Color::from_rgb8(0, 0, 255);
        let m = MeshGradient::grid(rows, cols, |u, v| {
            mesh::mix(red, blue, ((u + v) / 2.0) as f32, false)
        });
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(200.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: Brush::Mesh(m).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("the rect");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(100.0, 50.0);
        app.session.camera.zoom = 1.0;
        app.session.selection.set_one(rect);
        app.doc_now.picker = Some(Picker::new(rect, PaintSlot::Fill(0), egui::pos2(0.0, 0.0)));
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new(), Default::default());
        }
        (app, rect)
    }

    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        let time = ctx.input(|i| i.time) + 0.1;
        ctx.run_ui(
            crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(RECT),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                modifiers,
            ),
            |ui| app.canvas_ui(ui),
        )
    }

    fn button(
        at: egui::Pos2,
        button: egui::PointerButton,
        pressed: bool,
        modifiers: egui::Modifiers,
    ) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        }
    }

    fn at(app: &MastikApp, w: Point) -> egui::Pos2 {
        app.to_screen(w, RECT, 1.0)
    }

    /// Press at world `from`, drag to `to` in eight steps holding `modifiers`,
    /// release.
    fn drag(
        ctx: &egui::Context,
        app: &mut MastikApp,
        from: Point,
        to: Point,
        modifiers: egui::Modifiers,
    ) {
        let start = at(app, from);
        let primary = egui::PointerButton::Primary;
        frame(ctx, app, vec![egui::Event::PointerMoved(start)], modifiers);
        frame(
            ctx,
            app,
            vec![button(start, primary, true, modifiers)],
            modifiers,
        );
        for step in 1..=8 {
            let p = at(app, from + (to - from) * (step as f64 / 8.0));
            frame(ctx, app, vec![egui::Event::PointerMoved(p)], modifiers);
        }
        let end = at(app, to);
        frame(
            ctx,
            app,
            vec![button(end, primary, false, modifiers)],
            modifiers,
        );
        frame(ctx, app, Vec::new(), Default::default());
    }

    /// Move onto world `w`, wait out the double-click window, press and release
    /// `which` there holding `modifiers`.
    fn click(
        ctx: &egui::Context,
        app: &mut MastikApp,
        w: Point,
        which: egui::PointerButton,
        modifiers: egui::Modifiers,
    ) {
        let p = at(app, w);
        frame(ctx, app, vec![egui::Event::PointerMoved(p)], modifiers);
        for _ in 0..40 {
            frame(ctx, app, Vec::new(), modifiers);
        }
        frame(ctx, app, vec![button(p, which, true, modifiers)], modifiers);
        frame(
            ctx,
            app,
            vec![button(p, which, false, modifiers)],
            modifiers,
        );
        frame(ctx, app, Vec::new(), Default::default());
    }

    fn mesh_of(app: &MastikApp, id: NodeId) -> MeshGradient {
        match app.session.doc.get(id).unwrap().paint().fills[0]
            .brush
            .literal()
        {
            Some(Brush::Mesh(m)) => m.clone(),
            other => panic!("not a mesh: {other:?}"),
        }
    }

    fn picked(app: &MastikApp) -> Vec<usize> {
        app.doc_now
            .picker
            .as_ref()
            .map(|p| p.mesh_points.clone())
            .unwrap_or_default()
    }

    fn near(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    /// A click picks a point, Shift-click adds one, and Shift-click again drops it.
    /// flip: removing `mesh_click`'s rung from the canvas's click path → fails at
    /// "picked".
    #[test]
    fn a_click_picks_a_point_and_shift_adds_one() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_a_mesh(&ctx, 2, 2);
        assert!(app.edited_mesh().is_some(), "the handles are up");
        let primary = egui::PointerButton::Primary;
        click(
            &ctx,
            &mut app,
            Point::new(0.0, 0.0),
            primary,
            Default::default(),
        );
        assert_eq!(picked(&app), vec![0], "picked");
        let shift = egui::Modifiers::SHIFT;
        click(&ctx, &mut app, Point::new(200.0, 100.0), primary, shift);
        assert_eq!(picked(&app), vec![0, 3], "added");
        click(&ctx, &mut app, Point::new(0.0, 0.0), primary, shift);
        assert_eq!(picked(&app), vec![3], "dropped");
    }

    /// A Shift-drag inside the layer picks the points in its box.
    /// flip: `begin_mesh_drag` declining a press on nothing → fails at the pick.
    #[test]
    fn a_shift_drag_inside_the_layer_picks_a_box_of_points() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 3);
        drag(
            &ctx,
            &mut app,
            Point::new(60.0, 20.0),
            Point::new(210.0, 110.0),
            egui::Modifiers::SHIFT,
        );
        let mut got = picked(&app);
        got.sort();
        assert_eq!(got, vec![4, 5], "the bottom row's right two points");
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
    }

    /// Dragging a point moves it, as one *Gradient* step, and leaves the layer.
    /// flip: removing `begin_mesh_drag`'s rung from `begin_select_drag` → fails at
    /// the point's place (the press moves the rect instead).
    #[test]
    fn dragging_a_point_moves_it_as_one_step() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(200.0, 100.0),
            Point::new(150.0, 70.0),
            Default::default(),
        );
        let m = mesh_of(&app, id);
        assert!(
            near(m.points[3].at, Point::new(0.75, 0.7)),
            "{:?}",
            m.points[3].at
        );
        assert!(near(m.points[0].at, Point::ZERO), "the others stay");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
        assert_eq!(picked(&app), vec![3], "the dragged point is picked");
    }

    /// A dragged point snaps to the box's nine points within 6 points, and not
    /// with Shift.
    /// flip: `mesh_drag` skipping `box_snapped` → fails at "snapped".
    #[test]
    fn a_dragged_point_snaps_to_the_box() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        drag(
            &ctx,
            &mut app,
            Point::new(200.0, 100.0),
            Point::new(197.0, 53.0),
            Default::default(),
        );
        let at = mesh_of(&app, id).points[3].at;
        assert!(near(at, Point::new(1.0, 0.5)), "snapped: {at:?}");
    }

    /// Dragging a picked point's handle bends its edge, the opposite handle
    /// turning with it; with Alt the opposite stays.
    /// flip: `mesh_drag` passing `mirror` false → fails at "turned with it".
    #[test]
    fn a_handle_bends_its_edge_and_alt_breaks_the_pair() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 3, 3);
        let primary = egui::PointerButton::Primary;
        // The centre point, at (100, 50); its right handle a third of the way on.
        click(
            &ctx,
            &mut app,
            Point::new(100.0, 50.0),
            primary,
            Default::default(),
        );
        let right = Point::new(100.0 + 100.0 / 3.0, 50.0);
        drag(
            &ctx,
            &mut app,
            right,
            right + Vec2::new(0.0, 20.0),
            Default::default(),
        );
        let h = mesh_of(&app, id).points[4].handles;
        assert!(h[mesh::RIGHT].y > 0.15, "bent: {h:?}");
        // Opposite the right handle, at its own length.
        let (r, l) = (h[mesh::RIGHT], h[mesh::LEFT]);
        assert!(
            l.y < -0.1 && r.cross(l).abs() < 1e-9,
            "turned with it: {h:?}"
        );
        assert!(
            (l.hypot() - 1.0 / 6.0).abs() < 1e-6,
            "its length kept: {h:?}"
        );
        let left = mesh_of(&app, id).points[4].handles[mesh::LEFT];
        let end = Point::new(100.0 + 100.0 / 3.0, 70.0);
        drag(
            &ctx,
            &mut app,
            end,
            end + Vec2::new(0.0, 10.0),
            egui::Modifiers::ALT,
        );
        let after = mesh_of(&app, id).points[4].handles[mesh::LEFT];
        assert!(
            near(after.to_point(), left.to_point()),
            "held: {left:?} {after:?}"
        );
    }

    /// A click on a row line adds a column through that spot, splitting the
    /// patches, as one step.
    /// flip: `mesh_click` answering false on a line → fails at the count.
    #[test]
    fn a_click_on_a_line_adds_the_crossing_line() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let depth = app.session.history.undo_depth();
        let primary = egui::PointerButton::Primary;
        click(
            &ctx,
            &mut app,
            Point::new(50.0, 0.0),
            primary,
            Default::default(),
        );
        let m = mesh_of(&app, id);
        assert_eq!((m.rows, m.cols), (2, 3));
        let p = m.point(0, 1).unwrap().at;
        assert!((p.x - 0.25).abs() < 0.02 && p.y.abs() < 1e-9, "{p:?}");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        // And a column line adds a row.
        click(
            &ctx,
            &mut app,
            Point::new(0.0, 25.0),
            primary,
            Default::default(),
        );
        assert_eq!(mesh_of(&app, id).rows, 3);
    }

    /// A right-click on a point opens its menu over the open picker; *Remove row*
    /// removes the point's row, and at two rows the row is dim with its reason.
    /// flip: `open_context_menu` closing the picker for a mesh point → fails at
    /// "the picker stays".
    #[test]
    fn a_points_menu_removes_its_row() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 3, 2);
        let secondary = egui::PointerButton::Secondary;
        click(
            &ctx,
            &mut app,
            Point::new(0.0, 50.0),
            secondary,
            Default::default(),
        );
        assert!(app.context_menu.is_some(), "a menu");
        assert!(app.doc_now.picker.is_some(), "the picker stays");
        let target = app.context_menu.as_ref().unwrap().target;
        assert!(matches!(
            target,
            crate::menu::Target::MeshPoint { point: 2, .. }
        ));
        let rows = app.open_menu_rows();
        let row = |item: crate::menu::Item| {
            rows.iter()
                .flatten()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };
        assert_eq!(row(crate::menu::Item::RemoveMeshRow), Some((true, None)));
        assert_eq!(
            row(crate::menu::Item::RemoveMeshColumn),
            Some((false, Some(MESH_LINES_REFUSED))),
            "two columns"
        );
        app.context_menu = None;
        app.perform_menu_item(&ctx, crate::menu::Item::RemoveMeshRow, target, None);
        let m = mesh_of(&app, id);
        assert_eq!((m.rows, m.cols), (2, 2));
        assert!(near(m.point(1, 0).unwrap().at, Point::new(0.0, 1.0)));
    }

    /// Escape drops the picked points first and closes the picker on the next
    /// press; Delete with points picked removes nothing and says why.
    /// flip: dropping `clear_mesh_points`' rung from `escape` → fails at "still
    /// open".
    #[test]
    fn escape_drops_the_points_before_the_picker() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let primary = egui::PointerButton::Primary;
        click(
            &ctx,
            &mut app,
            Point::new(0.0, 0.0),
            primary,
            Default::default(),
        );
        assert_eq!(picked(&app), vec![0]);
        let before = mesh_of(&app, id);
        app.dispatch(&ctx, crate::input::Action::Delete);
        assert_eq!(mesh_of(&app, id), before, "nothing removed");
        assert!(app.session.doc.get(id).is_some(), "nor the layer");
        assert!(
            app.session
                .status()
                .text
                .contains("cannot be removed alone")
        );
        app.escape(&ctx);
        assert!(picked(&app).is_empty(), "the points went");
        assert!(app.doc_now.picker.is_some(), "still open");
        app.escape(&ctx);
        assert!(app.doc_now.picker.is_none(), "then the picker");
    }

    /// The arrows nudge the picked points by a layer unit, in the unit box, as one
    /// step for a run of taps.
    /// flip: dropping the mesh's `Nudge` rung → fails at the point (the layer moves).
    #[test]
    fn the_arrows_nudge_the_picked_points() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let primary = egui::PointerButton::Primary;
        click(
            &ctx,
            &mut app,
            Point::new(0.0, 0.0),
            primary,
            Default::default(),
        );
        let depth = app.session.history.undo_depth();
        for _ in 0..2 {
            app.dispatch(&ctx, crate::input::Action::Nudge(Vec2::new(10.0, 0.0)));
        }
        let at = mesh_of(&app, id).points[0].at;
        assert!(near(at, Point::new(0.1, 0.0)), "20 of 200: {at:?}");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
    }

    /// The picker's colour controls write one point; every picked point takes it.
    /// flip: `slot_transaction` without `spread_mesh_colour` → fails at point 3.
    #[test]
    fn a_colour_reaches_every_picked_point() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        if let Some(p) = &mut app.doc_now.picker {
            p.mesh_points = vec![0, 3];
        }
        let brush = Brush::Mesh(mesh_of(&app, id));
        let mut stops = crate::panels::paint::stops_of(&brush);
        stops[0].1 = Color::WHITE;
        let next = crate::panels::paint::with_stops(&brush, stops);
        app.write_slot(id, PaintSlot::Fill(0), next);
        let m = mesh_of(&app, id);
        assert_eq!(m.points[0].colour, Color::WHITE);
        assert_eq!(m.points[3].colour, Color::WHITE, "the other picked point");
        assert_ne!(
            m.points[1].colour,
            Color::WHITE,
            "an unpicked one keeps its own"
        );
    }

    /// The first picked point's own colour, written again, reaches the other
    /// picked points too. flip: `spread_mesh_colour` returning on no change →
    /// fails at "the other picked point".
    #[test]
    fn the_first_points_own_colour_reaches_every_picked_point() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let first = mesh_of(&app, id).points[0].colour;
        assert_ne!(
            mesh_of(&app, id).points[3].colour,
            first,
            "fixture: they differ"
        );
        if let Some(p) = &mut app.doc_now.picker {
            p.mesh_points = vec![0, 3];
        }
        let brush = Brush::Mesh(mesh_of(&app, id));
        let stops = crate::panels::paint::stops_of(&brush);
        let next = crate::panels::paint::with_stops(&brush, stops);
        app.write_slot(id, PaintSlot::Fill(0), next);
        assert_eq!(
            mesh_of(&app, id).points[3].colour,
            first,
            "the other picked point"
        );
    }

    /// A write that changes the mesh itself and no point (the fill's opacity)
    /// leaves every picked point its own colour.
    /// flip: `spread_mesh_colour` spreading on no changed point whatever else
    /// moved → fails at "the other picked point".
    #[test]
    fn a_mesh_opacity_write_recolours_no_picked_point() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let theirs = mesh_of(&app, id).points[3].colour;
        assert_ne!(
            mesh_of(&app, id).points[0].colour,
            theirs,
            "fixture: they differ"
        );
        if let Some(p) = &mut app.doc_now.picker {
            p.mesh_points = vec![0, 3];
        }
        let brush = Brush::Mesh(mesh_of(&app, id));
        let faded = crate::panels::paint::with_alpha(&brush, 0.5);
        app.write_slot(id, PaintSlot::Fill(0), faded);
        assert_eq!(
            mesh_of(&app, id).points[3].colour,
            theirs,
            "the other picked point"
        );
    }

    /// An opacity written over its own preview, as a valve's commit frame does,
    /// recolours no picked point either.
    /// flip: `spread_mesh_colour` judging the mesh's own change only against the
    /// previewed brush → fails at "the other picked point".
    #[test]
    fn a_mesh_opacity_committed_over_its_preview_recolours_no_picked_point() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let theirs = mesh_of(&app, id).points[3].colour;
        if let Some(p) = &mut app.doc_now.picker {
            p.mesh_points = vec![0, 3];
        }
        let brush = Brush::Mesh(mesh_of(&app, id));
        let faded = crate::panels::paint::with_alpha(&brush, 0.5);
        app.preview_slot(id, PaintSlot::Fill(0), faded.clone());
        app.write_slot(id, PaintSlot::Fill(0), faded);
        let m = mesh_of(&app, id);
        assert!(
            (m.opacity - 0.5).abs() < 1e-6,
            "fixture: the opacity landed, {}",
            m.opacity
        );
        assert_eq!(m.points[3].colour, theirs, "the other picked point");
    }

    /// An undo drops the picked points, whose indices would name other points
    /// on a mesh of other counts.
    /// flip: `document_rewound` without `clear_mesh_points` → fails at "unpicked".
    #[test]
    fn an_undo_unpicks_the_mesh_points() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_mesh(&ctx, 2, 2);
        let brush = Brush::Mesh(mesh_of(&app, id));
        let mut stops = crate::panels::paint::stops_of(&brush);
        stops[0].1 = Color::WHITE;
        app.write_slot(
            id,
            PaintSlot::Fill(0),
            crate::panels::paint::with_stops(&brush, stops),
        );
        if let Some(p) = &mut app.doc_now.picker {
            p.mesh_points = vec![1];
        }
        app.undo();
        assert!(
            app.doc_now
                .picker
                .as_ref()
                .is_some_and(|p| p.mesh_points.is_empty()),
            "unpicked"
        );
    }
}
