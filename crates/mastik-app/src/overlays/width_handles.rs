//! The width handles on the canvas.
//!
//! **The open stroke popover is the mode**, as the open picker is for a gradient:
//! while it is open on a profiled stroke of the one selected layer under a
//! selecting tool, each point of the stroke's width profile is a dot on the path
//! with a diamond on either edge, and the selection box steps aside
//! (`MastikApp::gradient_handles_up`).
//!
//! Dragging a diamond widens both sides of its point, Alt only its own; Shift
//! holds the point's whole width to whole numbers. Dragging the dot slides the
//! point along the path, between its neighbours. A click on the bare path adds a
//! point there at the width already drawn, and a right-click on a point removes
//! it. Every edit keeps the stroke's `width` the widest it draws: the profile is
//! rescaled under it, so the weight field reads the widest point. Each gesture is
//! one *Stroke* step, as every stroke-popover edit is.

use crate::app::MastikApp;
use crate::gesture::Drag;
use crate::input::Mode;
use crate::theme::{color, icon};
use eframe::egui;
use mastik_core::kurbo::{Affine, Point, Vec2};
use mastik_core::profile::{self, WidthPoint, WidthProfile};
use mastik_core::{NodeId, Stroke};

/// A diamond's half-diagonal and a dot's radius, in screen points.
const DIAMOND_R: f32 = 5.0;
const DOT_R: f32 = 4.0;
/// How near a press must land to a handle to grab it, and to the path to add a
/// point there, in screen points.
const PICK_PX: f32 = 8.0;
const PATH_PICK_PX: f32 = 5.0;
/// How far a drag on a tip runs, in screen points, before its direction
/// settles it as a slide or a widening for the rest of the gesture.
const TIP_SETTLE_PX: f32 = 4.0;

/// Which side of the path a diamond sits on, as the path runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

/// What a press on the width handles grabbed: point `i`'s dot, one of its
/// diamonds, or a point so thin its diamonds sit on its dot, which the drag's
/// direction settles: along the path it slides, across it widens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grab {
    Dot(usize),
    Edge(usize, Side),
    Tip(usize),
}

impl Grab {
    fn point(self) -> usize {
        match self {
            Grab::Dot(i) | Grab::Edge(i, _) | Grab::Tip(i) => i,
        }
    }
}

/// One profile point on screen: its dot, and each diamond the stroke draws on.
/// Under Inside or Outside alignment the side the clip takes away has none.
struct Mark {
    dot: egui::Pos2,
    left: Option<egui::Pos2>,
    right: Option<egui::Pos2>,
}

/// The handles on screen this frame.
struct Marks {
    id: NodeId,
    index: usize,
    world: Affine,
    /// The path the stroke is laid along, in the layer's space, its lengths
    /// summed once for every lookup this frame.
    measured: profile::Measured,
    /// The stroke as stored.
    stroke: Stroke,
    /// The reach of a side at the profile's 1, in the layer's units: half the
    /// width when the stroke straddles the outline, the whole width when it is
    /// laid at twice that and clipped to one side.
    unit: f64,
    /// Whether the stroke draws on one side of its outline only.
    aligned: bool,
    points: Vec<Mark>,
}

impl Marks {
    fn grab_at(&self, at: egui::Pos2) -> Option<Grab> {
        let near = |p: egui::Pos2| p.distance(at);
        let mut best: Option<(Grab, f32)> = None;
        for (i, m) in self.points.iter().enumerate() {
            // A diamond on its dot would win every tie, so the point could only
            // widen; the drag picks instead.
            let on_dot = |p: Option<egui::Pos2>| p.is_some_and(|p| p.distance(m.dot) <= DOT_R);
            let dot = match on_dot(m.left) || on_dot(m.right) {
                true => Grab::Tip(i),
                false => Grab::Dot(i),
            };
            for (g, p) in [
                (Grab::Edge(i, Side::Left), m.left),
                (Grab::Edge(i, Side::Right), m.right),
                (dot, Some(m.dot)),
            ] {
                let Some(p) = p else { continue };
                if dot == Grab::Tip(i) && matches!(g, Grab::Edge(..)) {
                    continue;
                }
                let d = near(p);
                if d <= PICK_PX && best.is_none_or(|(_, b)| d < b) {
                    best = Some((g, d));
                }
            }
        }
        best.map(|(g, _)| g)
    }

    /// Point `t`'s place and its left normal, in the layer's space.
    fn station(&self, t: f64) -> Option<(Point, Vec2)> {
        let (p, dir) = self.measured.point_at(t)?;
        Some((p, Vec2::new(-dir.y, dir.x)))
    }

    /// The whole width point `wp` draws, in the layer's units: both sides
    /// centred, the side that shows when aligned.
    fn drawn_width(&self, wp: &WidthPoint, shown: Option<Side>) -> f64 {
        match shown {
            Some(Side::Left) => wp.left * self.unit,
            Some(Side::Right) => wp.right * self.unit,
            None => (wp.left + wp.right) * self.unit,
        }
    }

    /// The side point `i` draws on when the stroke is aligned; `None` when
    /// centred.
    fn shown(&self, i: usize) -> Option<Side> {
        let m = self.points.get(i)?;
        match (self.aligned, m.left, m.right) {
            (false, ..) => None,
            (true, Some(_), None) => Some(Side::Left),
            (true, None, Some(_)) => Some(Side::Right),
            _ => None,
        }
    }

    /// What tip `i` grabbed, by the pointer's `offset` from its point and the
    /// left normal `n` there: across the path on a side it draws, its diamond;
    /// otherwise its dot.
    fn tip_grab(&self, i: usize, offset: Vec2, n: Vec2) -> Grab {
        let across = offset.dot(n);
        let along = offset.dot(Vec2::new(n.y, -n.x));
        let side = if across >= 0.0 {
            Side::Left
        } else {
            Side::Right
        };
        let drawn = match side {
            Side::Left => self.points.get(i).is_some_and(|k| k.left.is_some()),
            Side::Right => self.points.get(i).is_some_and(|k| k.right.is_some()),
        };
        match drawn && across.abs() > along.abs() {
            true => Grab::Edge(i, side),
            false => Grab::Dot(i),
        }
    }
}

/// `points` rescaled so the widest drawn side is 1, and the factor the width
/// takes for the drawing to stay put; unchanged with a factor of 1 when `held`
/// (a bound width cannot move) or when nothing is wide at all. `shown` is each
/// point's one drawn side under Inside or Outside (`Marks::shown`): the side the
/// clip takes away does not count, and is held to 1 like every side.
fn normalised(
    mut points: Vec<WidthPoint>,
    held: bool,
    shown: &[Option<Side>],
) -> (Vec<WidthPoint>, f64) {
    let widest = points
        .iter()
        .enumerate()
        .map(|(i, p)| match shown.get(i).copied().flatten() {
            Some(Side::Left) => p.left,
            Some(Side::Right) => p.right,
            None => p.left.max(p.right),
        })
        .fold(0.0, f64::max);
    let k = match held || widest <= 1e-9 {
        true => 1.0,
        false => widest,
    };
    for p in &mut points {
        p.left = (p.left / k).min(1.0);
        p.right = (p.right / k).min(1.0);
    }
    (points, k)
}

impl MastikApp {
    /// The profiled stroke whose popover is open, when its width handles are on
    /// the canvas: its layer, its index and the stroke as stored. `None` unless a
    /// selecting tool is up, that layer is the whole selection, and the stroke
    /// draws with its profile there.
    pub(crate) fn edited_profile(&self) -> Option<(NodeId, usize, Stroke)> {
        if self.doc_now.mode != Mode::Normal || !self.selecting() {
            return None;
        }
        let index = self.popovers.stroke_menu?;
        let [id] = self.session.selection.ids() else {
            return None;
        };
        // A live brush draws in place of the stroke the handles would shape.
        if mastik_core::live_brush::hides_strokes(&self.session.doc, *id) {
            return None;
        }
        let node = self.session.display_node(*id)?;
        let stroke = node.paint().strokes.get(index)?;
        stroke.drawn_profile(node.kind())?;
        Some((*id, index, stroke.value.clone()))
    }

    fn width_marks(&self, rect: egui::Rect, ppp: f32) -> Option<Marks> {
        let (id, index, stroke) = self.edited_profile()?;
        let world = self.session.preview_world_transform(id)?;
        let node = self.session.display_node(id)?;
        let kind = node.kind();
        let shape = mastik_core::geometry::local_path(kind)
            .or_else(|| self.session.resolved.boolean_path(id).cloned())?;
        let drawn = self.session.doc.resolved_paint(id, node.paint());
        let width = drawn.strokes.get(index).map_or(stroke.width, |s| s.width);
        let path =
            mastik_core::geometry::stroked_path(kind, &shape, width, stroke.markers(), stroke.trim)
                .into_owned();
        // An aligned stroke is laid at twice its width and clipped to the
        // outline's inside or outside, as `build::stroke_ink` draws it.
        let align = match mastik_core::geometry::stroke_align_applies(kind) {
            true => stroke.align,
            false => mastik_core::StrokeAlign::Center,
        };
        let aligned = align != mastik_core::StrokeAlign::Center;
        let unit = if aligned { width } else { width / 2.0 };
        let to_s = |p: Point| self.to_screen(world * p, rect, ppp);
        let profile = stroke.profile.as_ref()?;
        let mut marks = Marks {
            id,
            index,
            world,
            measured: profile::Measured::new(&path),
            stroke: stroke.clone(),
            unit,
            aligned,
            points: Vec::new(),
        };
        let probe = (width * 0.01).max(1e-6);
        marks.points = profile
            .points
            .iter()
            .filter_map(|wp| {
                let (p, n) = marks.station(wp.t)?;
                let left_inside = mastik_core::geometry::winding(&shape, p + n * probe) != 0;
                let (left, right) = match align {
                    mastik_core::StrokeAlign::Center => (true, true),
                    mastik_core::StrokeAlign::Inside => (left_inside, !left_inside),
                    mastik_core::StrokeAlign::Outside => (!left_inside, left_inside),
                };
                Some(Mark {
                    dot: to_s(p),
                    left: left.then(|| to_s(p + n * wp.left * unit)),
                    right: right.then(|| to_s(p - n * wp.right * unit)),
                })
            })
            .collect();
        Some(marks)
    }

    /// Where along the edited stroke's path the point nearest `screen` sits, if
    /// it is within [`PATH_PICK_PX`] on screen.
    fn width_path_at(
        &self,
        m: &Marks,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<f64> {
        if !mastik_core::build::affine_is_invertible(m.world) {
            return None;
        }
        let local = m.world.inverse() * self.to_world(screen, rect, ppp);
        let (t, _) = m.measured.fraction_at(local)?;
        let (p, _) = m.measured.point_at(t)?;
        (self.to_screen(m.world * p, rect, ppp).distance(screen) <= PATH_PICK_PX).then_some(t)
    }

    /// Whether the width handles take a press at `screen`: a handle, or the
    /// path a click adds a point on. The guide ladder and the stroke popover's
    /// click-away both ask.
    pub(crate) fn width_claims(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        self.width_marks(rect, ppp).is_some_and(|m| {
            m.grab_at(screen).is_some() || self.width_path_at(&m, screen, rect, ppp).is_some()
        })
    }

    /// The cursor over the width handles: a grab over one, the arrow over the
    /// bare path, where the ghost dot is the affordance for adding a point.
    pub(crate) fn width_cursor(
        &self,
        screen: Option<egui::Pos2>,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<crate::cursor::Pointer> {
        if matches!(self.doc_now.drag, Drag::WidthPoint { .. }) {
            return Some(crate::cursor::handle_cursor(true));
        }
        let m = self.width_marks(rect, ppp)?;
        let at = screen?;
        if self.selection_locked() {
            return None;
        }
        if m.grab_at(at).is_some() {
            return Some(crate::cursor::handle_cursor(false));
        }
        self.width_path_at(&m, at, rect, ppp)
            .map(|_| crate::cursor::arrow(None))
    }

    /// Start a drag on the width handle under `grab`. False when the press is
    /// not the handles'.
    pub(crate) fn begin_width_drag(
        &mut self,
        grab: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.width_marks(rect, ppp) else {
            return false;
        };
        let Some(g) = m.grab_at(grab) else {
            return false;
        };
        self.doc_now.drag = Drag::WidthPoint {
            id: m.id,
            index: m.index,
            grab: g,
            from: Box::new(m.stroke),
        };
        true
    }

    /// A click on the bare path adds a point there at the width drawn, so the
    /// stroke does not change. True when the click was the handles'.
    pub(crate) fn width_click(&mut self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.width_marks(rect, ppp) else {
            return false;
        };
        if m.grab_at(screen).is_some() {
            return true;
        }
        let Some(t) = self.width_path_at(&m, screen, rect, ppp) else {
            return false;
        };
        let Some(profile) = m.stroke.profile.as_ref() else {
            return true;
        };
        let (left, right) = profile.at(t);
        let mut points = profile.points.clone();
        points.push(WidthPoint { t, left, right });
        points.sort_by(|a, b| a.t.total_cmp(&b.t));
        let next = Stroke {
            profile: Some(WidthProfile { points }),
            ..m.stroke.clone()
        };
        self.commit_width(m.id, m.index, next, ("Add width point", icon::PLUS));
        true
    }

    /// A right-click on a point removes it while another is left. True when it
    /// landed on the handles, which claim it from the context menu either way.
    pub(crate) fn width_secondary(
        &mut self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.width_marks(rect, ppp) else {
            return false;
        };
        let Some(g) = m.grab_at(screen) else {
            return false;
        };
        let Some(profile) = m.stroke.profile.as_ref() else {
            return true;
        };
        if profile.points.len() > 1 {
            let mut points = profile.points.clone();
            points.remove(g.point());
            let mut shown: Vec<_> = (0..profile.points.len()).map(|i| m.shown(i)).collect();
            shown.remove(g.point());
            let (points, k) = normalised(points, m.stroke.width_var.is_some(), &shown);
            let next = Stroke {
                width: m.stroke.width * k,
                profile: Some(WidthProfile { points }),
                ..m.stroke.clone()
            };
            self.commit_width(m.id, m.index, next, ("Remove width point", icon::X));
        }
        true
    }

    /// The stroke a width drag makes with the pointer at `world`, re-derived
    /// from `from`, the stroke at the press.
    fn width_drag_stroke(
        &self,
        grab: Grab,
        from: &Stroke,
        world: Point,
        shift: bool,
        alt: bool,
    ) -> Stroke {
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let Some(m) = self.width_marks(rect, ppp) else {
            return from.clone();
        };
        let Some(profile) = from.profile.as_ref() else {
            return from.clone();
        };
        if !mastik_core::build::affine_is_invertible(m.world) || m.unit <= 0.0 {
            return from.clone();
        }
        // The press's unit: the preview may have rescaled the stroke since.
        let held = from.width_var.is_some();
        let unit = match (held, m.aligned) {
            (true, _) => m.unit,
            (false, true) => from.width,
            (false, false) => from.width / 2.0,
        };
        let local = m.world.inverse() * world;
        let mut points = profile.points.clone();
        let i = grab.point();
        let Some(wp) = points.get(i).copied() else {
            return from.clone();
        };
        let Some((p, n)) = m.station(wp.t) else {
            return from.clone();
        };
        let grab = match grab {
            Grab::Tip(_) => m.tip_grab(i, local - p, n),
            g => g,
        };
        match grab {
            Grab::Dot(_) | Grab::Tip(_) => {
                let lo = if i == 0 { 0.0 } else { points[i - 1].t };
                let hi = points.get(i + 1).map_or(1.0, |p| p.t);
                if let Some((t, _)) = m.measured.fraction_at(local) {
                    points[i].t = t.clamp(lo, hi);
                }
            }
            Grab::Edge(_, side) => {
                let reach = match side {
                    Side::Left => (local - p).dot(n),
                    Side::Right => -(local - p).dot(n),
                }
                .max(0.0)
                    / unit;
                let (own, other) = match side {
                    Side::Left => (wp.left, wp.right),
                    Side::Right => (wp.right, wp.left),
                };
                let other = match alt {
                    true => other,
                    false if own > 1e-9 => other * reach / own,
                    false => reach,
                };
                let (mut own, mut other) = (reach, other);
                if shift {
                    // The point's whole drawn width, in units, to a whole number.
                    let whole = match m.aligned {
                        true => own * unit,
                        false => (own + other) * unit,
                    };
                    let k = match whole > 1e-9 {
                        true => whole.round() / whole,
                        false => 0.0,
                    };
                    own *= k;
                    other *= k;
                }
                let (left, right) = match side {
                    Side::Left => (own, other),
                    Side::Right => (other, own),
                };
                points[i].left = left;
                points[i].right = right;
            }
        }
        let shown: Vec<_> = (0..points.len()).map(|i| m.shown(i)).collect();
        let (points, k) = normalised(points, held, &shown);
        Stroke {
            width: from.width * k,
            profile: Some(WidthProfile { points }),
            ..from.clone()
        }
    }

    /// The transaction writing stroke `index` of `id` as `stroke`.
    fn width_tx(&self, id: NodeId, index: usize, stroke: Stroke) -> mastik_core::Transaction {
        let Some(node) = self.session.doc.get(id) else {
            return mastik_core::Transaction::default();
        };
        let mut strokes = node.paint().strokes.clone();
        match strokes.get_mut(index) {
            Some(s) => s.value = stroke,
            None => return mastik_core::Transaction::default(),
        }
        mastik_core::Transaction(vec![mastik_core::Operation::SetStrokes { id, strokes }])
    }

    /// Commit stroke `index` of `id` as `stroke`, one step named `step`.
    fn commit_width(
        &mut self,
        id: NodeId,
        index: usize,
        stroke: Stroke,
        step: (&str, &'static str),
    ) {
        let tx = self.width_tx(id, index, stroke);
        self.session.name_step(step.0, step.1);
        self.session.commit(tx);
    }

    /// Preview a width drag; `world` is the pointer.
    pub(crate) fn update_width_drag(&mut self, world: Point, shift: bool, alt: bool) {
        let Drag::WidthPoint {
            id,
            index,
            grab,
            from,
        } = &self.doc_now.drag
        else {
            return;
        };
        let (id, index, mut grab) = (*id, *index, *grab);
        if let Some(settled) = self.settled_tip(grab, from, world) {
            grab = settled;
            if let Drag::WidthPoint { grab, .. } = &mut self.doc_now.drag {
                *grab = settled;
            }
        }
        let Drag::WidthPoint { from, .. } = &self.doc_now.drag else {
            return;
        };
        let next = self.width_drag_stroke(grab, from, world, shift, alt);
        let tx = self.width_tx(id, index, next);
        self.session.set_preview(&tx);
    }

    /// A tip's grab settled by the drag's direction once the pointer at `world`
    /// is [`TIP_SETTLE_PX`] from where the tip was pressed; `None` before, or for
    /// any other grab. Settled once, a slide that curves round its path stays a
    /// slide, where judged afresh every frame it would turn into a widening.
    fn settled_tip(&self, grab: Grab, from: &Stroke, world: Point) -> Option<Grab> {
        let Grab::Tip(i) = grab else {
            return None;
        };
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let m = self.width_marks(rect, ppp)?;
        if !mastik_core::build::affine_is_invertible(m.world) {
            return None;
        }
        let wp = from.profile.as_ref()?.points.get(i)?;
        let (p, n) = m.station(wp.t)?;
        let pressed = self.to_screen(m.world * p, rect, ppp);
        if pressed.distance(self.to_screen(world, rect, ppp)) < TIP_SETTLE_PX {
            return None;
        }
        Some(m.tip_grab(i, m.world.inverse() * world - p, n))
    }

    /// Commit a width drag: one *Stroke* step for the whole gesture.
    pub(crate) fn finish_width_drag(
        &mut self,
        (id, index, grab): (NodeId, usize, Grab),
        from: &Stroke,
        world: Point,
        (shift, alt): (bool, bool),
    ) {
        let next = self.width_drag_stroke(grab, from, world, shift, alt);
        if next == *from {
            self.session.clear_preview();
            return;
        }
        self.commit_width(id, index, next, ("Stroke", icon::STROKE));
    }

    /// The profile's dots and diamonds, the ghost dot where a click would add a
    /// point, and a drag's width beside the pointer.
    pub(crate) fn draw_width_handles(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32) {
        let Some(m) = self.width_marks(rect, ppp) else {
            return;
        };
        let under = egui::Stroke::new(3.0, egui::Color32::from_black_alpha(115));
        let line = egui::Stroke::new(1.0, egui::Color32::WHITE);
        let rim = egui::Stroke::new(1.5, color::SELECT);
        let pointer = painter.ctx().input(|i| i.pointer.latest_pos());
        if self.doc_now.drag.is_none()
            && !self.selection_locked()
            && let Some(at) = pointer
            && m.grab_at(at).is_none()
            && let Some(t) = self.width_path_at(&m, at, rect, ppp)
            && let Some((p, _)) = m.measured.point_at(t)
        {
            let ghost = self.to_screen(m.world * p, rect, ppp);
            painter.circle_filled(ghost, DOT_R, egui::Color32::WHITE.gamma_multiply(0.5));
            painter.circle_stroke(ghost, DOT_R, rim);
        }
        let diamond = |c: egui::Pos2| {
            let r = DIAMOND_R;
            egui::Shape::convex_polygon(
                vec![
                    c + egui::vec2(0.0, -r),
                    c + egui::vec2(r, 0.0),
                    c + egui::vec2(0.0, r),
                    c + egui::vec2(-r, 0.0),
                ],
                egui::Color32::WHITE,
                rim,
            )
        };
        for k in &m.points {
            let ends = [k.left.unwrap_or(k.dot), k.right.unwrap_or(k.dot)];
            painter.line_segment(ends, under);
            painter.line_segment(ends, line);
            for d in [k.left, k.right].into_iter().flatten() {
                painter.add(diamond(d));
            }
            painter.circle_filled(k.dot, DOT_R, egui::Color32::WHITE);
            painter.circle_stroke(k.dot, DOT_R, rim);
        }
        if let (Drag::WidthPoint { grab, .. }, Some(at)) = (&self.doc_now.drag, pointer)
            && let Some(wp) = m
                .stroke
                .profile
                .as_ref()
                .and_then(|p| p.points.get(grab.point()))
        {
            let whole = m.drawn_width(wp, m.shown(grab.point()));
            let text = format!("Width {}", crate::ui::number(2)(whole, 0..=2));
            let hue = crate::canvas::chrome_hue(&self.session.doc, m.id);
            crate::overlays::paint::paint_label(painter, at, &text, None, hue);
        }
    }
}

/// The handles driven through the whole canvas with real pointer events. Plain
/// backticks: `cargo doc` cannot see this module.
#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::profile::Preset;
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };

    /// A selected line from (0, 0) to (200, 0) with a 20-wide *Taper both*
    /// stroke, its popover open, the camera on the line's middle at 100%.
    fn app_with_a_taper(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x71D);
        let root = ids.mint();
        let line = ids.mint();
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: line,
                parent: root,
                index: 0,
                kind: NodeKind::Line {
                    end: Point::new(200.0, 0.0),
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetStrokes {
                id: line,
                strokes: mastik_core::item::keyed_by_position([Stroke {
                    width: 20.0,
                    profile: Some(Preset::TaperBoth.profile()),
                    ..Stroke::default()
                }]),
            },
        ]))
        .expect("the line");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(100.0, 0.0);
        app.session.camera.zoom = 1.0;
        app.session.selection.set_one(line);
        app.popovers.stroke_menu = Some(0);
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new(), Default::default());
        }
        (app, line)
    }

    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        let time = ctx.input(|i| i.time) + 0.1;
        let _ = ctx.run_ui(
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
        );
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
            let p = at(app, from + (to - from) * (f64::from(step) / 8.0));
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
    /// `which` there.
    fn click(ctx: &egui::Context, app: &mut MastikApp, w: Point, which: egui::PointerButton) {
        let p = at(app, w);
        frame(
            ctx,
            app,
            vec![egui::Event::PointerMoved(p)],
            Default::default(),
        );
        for _ in 0..40 {
            frame(ctx, app, Vec::new(), Default::default());
        }
        frame(
            ctx,
            app,
            vec![button(p, which, true, Default::default())],
            Default::default(),
        );
        frame(
            ctx,
            app,
            vec![button(p, which, false, Default::default())],
            Default::default(),
        );
        frame(ctx, app, Vec::new(), Default::default());
    }

    fn stroke(app: &MastikApp, id: NodeId) -> Stroke {
        app.session.doc.get(id).unwrap().paint().strokes[0]
            .value
            .clone()
    }

    /// Dragging the middle point's left diamond out to 20 widens both sides of
    /// it to 20, so the stroke's width becomes 40, the widest it draws, and the
    /// profile is rescaled under it; one *Stroke* step, the line unmoved.
    /// flip: removing `begin_width_drag`'s rung from the press → fails at "the
    /// line did not move".
    #[test]
    fn a_diamond_widens_both_sides_and_the_width_stays_the_widest() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        assert!(app.edited_profile().is_some(), "the handles are up");
        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 10.0),
            Point::new(100.0, 20.0),
            Default::default(),
        );
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the line did not move");
        let s = stroke(&app, id);
        assert!((s.width - 40.0).abs() < 1e-6, "the width: {}", s.width);
        let mid = s.profile.as_ref().unwrap().points[1];
        assert!(
            (mid.left - 1.0).abs() < 1e-6 && (mid.right - 1.0).abs() < 1e-6,
            "{mid:?}"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        let step = app.session.history.done().last().expect("a step");
        assert_eq!(step.note.label, "Stroke");
    }

    /// With Alt only the grabbed side moves.
    /// flip: `width_drag_stroke` ignoring `alt` → fails at the right side.
    #[test]
    fn alt_widens_only_its_own_side() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 10.0),
            Point::new(100.0, 20.0),
            egui::Modifiers::ALT,
        );
        let s = stroke(&app, id);
        let mid = s.profile.as_ref().unwrap().points[1];
        assert!((s.width - 40.0).abs() < 1e-6, "the width: {}", s.width);
        assert!((mid.left - 1.0).abs() < 1e-6, "the left: {mid:?}");
        assert!(
            (mid.right - 0.5).abs() < 1e-6,
            "the right side kept its 10: {mid:?}"
        );
    }

    /// A click on the bare path adds a point at the width drawn there, so the
    /// stroke draws as it did; a right-click on it takes it away again.
    /// flip: removing `width_click`'s rung from the click → fails at "added".
    #[test]
    fn a_click_adds_a_point_and_a_right_click_removes_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        let before = stroke(&app, id).profile.unwrap();
        click(
            &ctx,
            &mut app,
            Point::new(50.0, 0.0),
            egui::PointerButton::Primary,
        );
        let added = stroke(&app, id).profile.unwrap();
        assert_eq!(added.points.len(), 4, "added");
        let t = added.points[1].t;
        assert!((t - 0.25).abs() < 1e-3, "at a quarter: {t}");
        assert!(
            (added.at(t).0 - before.at(t).0).abs() < 1e-9,
            "drawn as it was"
        );
        assert_eq!(app.session.selection.ids(), [id], "still selected");
        click(
            &ctx,
            &mut app,
            Point::new(50.0, 0.0),
            egui::PointerButton::Secondary,
        );
        assert_eq!(stroke(&app, id).profile.unwrap().points.len(), 3, "removed");
    }

    /// A 100×100 rect at the origin with a 10-wide stroke aligned `align`,
    /// widest at an eighth of the way round, selected with its popover open.
    fn app_with_an_aligned_rect(
        ctx: &egui::Context,
        align: mastik_core::StrokeAlign,
    ) -> (MastikApp, NodeId) {
        let (mut app, line) = app_with_a_taper(ctx);
        let rect = app.session.ids.mint();
        let root = app
            .session
            .doc
            .get(line)
            .and_then(|n| n.parent())
            .expect("a parent");
        let point = |t, w| WidthPoint {
            t,
            left: w,
            right: w,
        };
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 1,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(100.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetStrokes {
                id: rect,
                strokes: mastik_core::item::keyed_by_position([Stroke {
                    width: 10.0,
                    align,
                    profile: Some(WidthProfile {
                        points: vec![point(0.0, 0.5), point(0.125, 1.0), point(1.0, 0.5)],
                    }),
                    ..Stroke::default()
                }]),
            },
            Operation::DeleteNode { id: line },
        ])));
        app.session.camera.center = Point::new(50.0, 50.0);
        app.session.selection.set_one(rect);
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new(), Default::default());
        }
        (app, rect)
    }

    /// Under Inside the widest point's one diamond sits a whole width in from
    /// the outline, on the ink's inner edge, and the clipped side has none; a
    /// drag to that edge leaves the stroke as it was, and 5 further in widens
    /// the drawn band by 5. Outside mirrors it.
    /// flip: `width_marks` taking `unit` as half the width under alignment →
    /// fails at "a width in".
    #[test]
    fn aligned_handles_sit_on_the_drawn_edge() {
        for align in [
            mastik_core::StrokeAlign::Inside,
            mastik_core::StrokeAlign::Outside,
        ] {
            let ctx = crate::theme::test_context();
            let (mut app, id) = app_with_an_aligned_rect(&ctx, align);
            let m = app.width_marks(RECT, 1.0).expect("the handles are up");
            let k = &m.points[1];
            let edge = match (k.left, k.right) {
                (Some(e), None) | (None, Some(e)) => e,
                other => panic!("{align:?}: one diamond, not {other:?}"),
            };
            assert!(
                (edge.distance(k.dot) - 10.0).abs() < 0.01,
                "{align:?}: a width in: {}",
                edge.distance(k.dot)
            );
            let world = app.to_world(edge, RECT, 1.0);
            let inside = (0.0..=100.0).contains(&world.x) && (0.0..=100.0).contains(&world.y);
            assert_eq!(
                inside,
                align == mastik_core::StrokeAlign::Inside,
                "{align:?}: {world:?}"
            );
            let dot = app.to_world(k.dot, RECT, 1.0);
            let further = world + (world - dot) * 0.5;
            drag(&ctx, &mut app, world, world, Default::default());
            assert!(
                (stroke(&app, id).width - 10.0).abs() < 1e-6,
                "{align:?}: unmoved"
            );
            drag(&ctx, &mut app, world, further, Default::default());
            let s = stroke(&app, id);
            assert!(
                (s.width - 15.0).abs() < 1e-6,
                "{align:?}: the band is 15: {}",
                s.width
            );
        }
    }

    /// A taper's tip has both diamonds on its dot: a drag along the path
    /// slides it and keeps it a tip, a drag across widens it.
    /// flip: `grab_at` keeping the diamonds' grabs on a point whose diamonds
    /// sit on its dot → fails at "slid".
    #[test]
    fn a_tip_slides_along_and_widens_across() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        drag(
            &ctx,
            &mut app,
            Point::new(0.0, 0.0),
            Point::new(40.0, 0.0),
            Default::default(),
        );
        let tip = stroke(&app, id).profile.unwrap().points[0];
        assert!((tip.t - 0.2).abs() < 1e-3, "slid: {tip:?}");
        assert!(tip.left == 0.0 && tip.right == 0.0, "still a tip: {tip:?}");
        drag(
            &ctx,
            &mut app,
            Point::new(40.0, 0.0),
            Point::new(40.0, 6.0),
            Default::default(),
        );
        let tip = stroke(&app, id).profile.unwrap().points[0];
        assert!((tip.t - 0.2).abs() < 1e-3, "stayed: {tip:?}");
        assert!(tip.left > 0.0, "widened: {tip:?}");
    }

    /// A tip's drag settles once: one that set off along the path stays a slide
    /// when it then wanders further off the path than along it from the press.
    /// flip: `update_width_drag` not writing the settled grab back → fails at
    /// "still a slide".
    #[test]
    fn a_tip_settled_as_a_slide_stays_one() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        let primary = egui::PointerButton::Primary;
        let start = at(&app, Point::new(0.0, 0.0));
        let none = egui::Modifiers::default();
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(start)], none);
        frame(
            &ctx,
            &mut app,
            vec![button(start, primary, true, none)],
            none,
        );
        let path = [(10.0, 0.0), (20.0, 0.0), (30.0, 0.0), (40.0, 0.0)];
        let path = path.into_iter().chain([(40.0, 20.0), (40.0, 41.0)]);
        for (x, y) in path {
            let p = at(&app, Point::new(x, y));
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)], none);
        }
        let end = at(&app, Point::new(40.0, 41.0));
        frame(
            &ctx,
            &mut app,
            vec![button(end, primary, false, none)],
            none,
        );
        frame(&ctx, &mut app, Vec::new(), none);
        let tip = stroke(&app, id).profile.unwrap().points[0];
        assert!((tip.t - 0.2).abs() < 1e-3, "still a slide: {tip:?}");
        assert!(tip.left == 0.0 && tip.right == 0.0, "still a tip: {tip:?}");
    }

    /// Under Inside, an Alt drag of the widest point's one diamond halfway in
    /// narrows the width to the band drawn: the clipped side's value does not
    /// hold it up.
    /// flip: `normalised` taking the widest of both sides → fails at "the band".
    #[test]
    fn an_aligned_width_is_the_widest_drawn_side() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_an_aligned_rect(&ctx, mastik_core::StrokeAlign::Inside);
        let m = app.width_marks(RECT, 1.0).expect("the handles are up");
        let k = &m.points[1];
        let edge = k.left.or(k.right).expect("one diamond");
        let (edge, dot) = (
            app.to_world(edge, RECT, 1.0),
            app.to_world(k.dot, RECT, 1.0),
        );
        let half = dot + (edge - dot) * 0.5;
        drag(&ctx, &mut app, edge, half, egui::Modifiers::ALT);
        let s = stroke(&app, id);
        assert!((s.width - 5.0).abs() < 1e-6, "the band: {}", s.width);
        let p = s.profile.expect("a profile");
        assert!(
            p.points.iter().all(|w| w.left <= 1.0 && w.right <= 1.0),
            "every side held to 1: {p:?}"
        );
    }

    /// A dot dragged past its neighbour stops on it.
    /// flip: dropping the dot's clamp between its neighbours → fails at "held".
    #[test]
    fn a_dot_slides_between_its_neighbours() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        drag(
            &ctx,
            &mut app,
            Point::new(0.0, 0.0),
            Point::new(150.0, 0.0),
            Default::default(),
        );
        let p = stroke(&app, id).profile.unwrap();
        let tip = p.points[0];
        assert!((tip.t - 0.5).abs() < 1e-9 && tip.left == 0.0, "held: {p:?}");
    }

    /// Shift holds the point's whole width to whole units.
    /// flip: `width_drag_stroke` ignoring `shift` → fails at "whole".
    #[test]
    fn shift_rounds_the_point_to_whole_units() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        // Shift is held once the drag is under way, as a press with it adds
        // to the selection.
        let start = at(&app, Point::new(100.0, 10.0));
        let end = at(&app, Point::new(100.0, 23.3));
        let (primary, shift) = (egui::PointerButton::Primary, egui::Modifiers::SHIFT);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(start)],
            Default::default(),
        );
        let press = button(start, primary, true, Default::default());
        frame(&ctx, &mut app, vec![press], Default::default());
        for step in 1..=4 {
            let p = start + (end - start) * (step as f32 / 4.0);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)], shift);
        }
        frame(
            &ctx,
            &mut app,
            vec![button(end, primary, false, shift)],
            shift,
        );
        frame(&ctx, &mut app, Vec::new(), Default::default());
        let s = stroke(&app, id);
        assert!((s.width - 47.0).abs() < 1e-6, "whole: {}", s.width);
    }

    /// A width bound to a variable cannot move, so a diamond dragged outward
    /// leaves the width and holds the point at 1.
    /// flip: `normalised` ignoring `held` → fails at "the width held".
    #[test]
    fn a_bound_width_holds_and_clamps_the_fractions() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_taper(&ctx);
        use mastik_core::variable::{Cell, CollectionId, Mode, VarKind, Variable};
        let mode = app.session.ids.mint_mode();
        let v = app.session.ids.mint_var();
        let mut s = stroke(&app, id);
        s.width_var = Some(v);
        let Transaction(set) = app.width_tx(id, 0, s);
        let mut ops = vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: v,
                    name: "stroke/thick".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(20.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ];
        ops.extend(set);
        assert!(app.session.commit(Transaction(ops)), "bound");
        frame(&ctx, &mut app, Vec::new(), Default::default());
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 10.0),
            Point::new(100.0, 20.0),
            Default::default(),
        );
        let s = stroke(&app, id);
        assert!((s.width - 20.0).abs() < 1e-6, "the width held: {}", s.width);
        let mid = s.profile.unwrap().points[1];
        assert!(mid.left <= 1.0 && mid.right <= 1.0, "{mid:?}");
    }

    /// Without the popover open the handles are down and a press on the line
    /// is the line's.
    #[test]
    fn the_handles_need_the_popover() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = app_with_a_taper(&ctx);
        app.popovers.stroke_menu = None;
        assert!(app.edited_profile().is_none());
        assert!(!app.width_claims(at(&app, Point::new(100.0, 10.0)), RECT, 1.0));
    }
}
