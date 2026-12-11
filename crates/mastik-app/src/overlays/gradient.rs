//! The gradient handles on the canvas.
//!
//! **The open picker is the mode.** While it edits a gradient fill or stroke of the
//! one selected layer under a selecting tool, the canvas draws the gradient's guide
//! (a linear's line, a radial's axes and outline, a sweep's ring), its handles and
//! its stops, and the selection box steps aside (`MastikApp::editing_in_place`). The
//! stops are the picker's stop bar's: selecting one here selects it there.
//!
//! Every edit goes through the picker's slot verbs on the brush **as drawn**
//! (`MastikApp::slot_brush`), so a gradient layout stretches is edited on the box it
//! is drawn on. A drag re-derives from the brush at the press each frame, previews
//! through `preview_slot` and commits once through `write_slot`.
//!
//! **An open progressive blur is the same mode.** While its effect popover is open,
//! the blur's ramp is a line with an end handle at each radius, drawn and dragged as
//! a linear gradient's ends are; each end is filled grey by its radius. A drag
//! writes the ramp on the layer's normalised box and commits one *Effects* step.
//!
//! **So is an open shadow**: its offset is a handle on a stem from the layer's
//! centre, as on the popover's tile. A drag moves it by the pointer's travel from
//! the press, so the handle never jumps to the pointer however far the zoom has
//! shrunk the offset under it; a badge says the offset. One *Effects* step.
//!
//! **A pattern's face is the same mode** too: one tile outlined dashed, its corner
//! a round handle that slides the pattern (snapping to the box's nine points) and
//! its far corner a square one that scales it along the tile's diagonal (Shift
//! for steps of 25%). A drag commits one *Pattern* step.

use crate::app::MastikApp;
use crate::gesture::Drag;
use crate::input::Mode;
use crate::panels::paint::{self, PaintKind, PaintSlot};
use crate::theme::{color, icon};
use crate::ui::color_to_egui;
use eframe::egui;
use mastik_core::kurbo::{Affine, Point, Rect, Vec2};
use mastik_core::peniko::Color;
use mastik_core::{Brush, Effect, NodeId};

/// A handle's drawn radius, and the dots' that stand for the stops between.
pub(crate) const HANDLE_R: f32 = 6.0;
const DOT_R: f32 = 4.5;
/// How near a press must land to a handle or a dot to grab it, and to the guide to
/// add a stop there, in screen points.
pub(crate) const PICK_PX: f32 = 8.0;
pub(crate) const GUIDE_PICK_PX: f32 = 5.0;
/// How near an end or a centre must come to one of the box's nine points to snap
/// to it, in screen points.
const SNAP_PX: f32 = 6.0;
/// A sweep has no radius, so its stops sit on a ring of this screen radius.
const RING_PX: f32 = 50.0;
/// A pattern tile's outline dashes, on then off, in screen points.
const TILE_DASH: (f32, f32) = (4.0, 3.0);
/// An offset this near either end is the handle's, drawn as no dot of its own.
const END_EPS: f32 = 1e-4;

/// What a press on the gradient grabbed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grab {
    /// A linear's offset-0 end.
    Start,
    /// A linear's offset-1 end.
    End,
    /// A radial's or a sweep's centre.
    Centre,
    /// A radial's first axis: its radius, and its turn.
    AxisA,
    /// A radial's second axis: the other radius only.
    AxisB,
    /// A sweep's start, on the ring.
    Turn,
    /// The stop at this index, between the ends.
    Stop(usize),
    /// A pattern's origin: the first tile's corner, which slides the pattern.
    Origin,
    /// The first tile's far corner, which scales the tiles.
    TileCorner,
    /// A shadow's centre: where its offset puts the layer's centre.
    Offset,
}

/// The guide the stops sit on, in screen points; a pattern has none.
enum Guide {
    Segment(egui::Pos2, egui::Pos2),
    Ring(egui::Pos2, f32),
    None,
}

/// What the handles edit: a gradient paint, or a progressive blur's ramp.
enum Edited {
    Paint {
        slot: PaintSlot,
        /// As drawn, in the layer's space.
        brush: Box<Brush>,
    },
    /// Effect `index` of the layer, as stored (its ramp on the normalised box),
    /// and its start and end radii as drawn.
    Ramp {
        index: usize,
        effect: Box<Effect>,
        radii: (f64, f64),
    },
    /// Effect `index` of the layer, a shadow, as stored, and its offset as drawn.
    Offset {
        index: usize,
        effect: Box<Effect>,
        offset: Vec2,
    },
}

/// The edited gradient laid out on screen for one frame.
struct Marks {
    id: NodeId,
    edit: Edited,
    /// The layer's space to world.
    world: Affine,
    /// Bound to a variable: the handles are drawn faded and take no press.
    held: bool,
    handles: Vec<(Grab, egui::Pos2, Option<Color>)>,
    stops: Vec<(usize, egui::Pos2, Color)>,
    guide: Guide,
    /// A radial's outer edge, as a closed polyline.
    outline: Vec<egui::Pos2>,
    /// A pattern's first tile, its four corners, drawn dashed.
    tile: Vec<egui::Pos2>,
}

impl Marks {
    /// The handle or dot within [`PICK_PX`] of `at`, handles first.
    fn grab_at(&self, at: egui::Pos2) -> Option<Grab> {
        if self.held {
            return None;
        }
        let nearest = |items: &mut dyn Iterator<Item = (Grab, egui::Pos2)>| {
            items
                .map(|(g, p)| (g, p.distance(at)))
                .filter(|(_, d)| *d <= PICK_PX)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(g, _)| g)
        };
        nearest(&mut self.handles.iter().map(|(g, p, _)| (*g, *p)))
            .or_else(|| nearest(&mut self.stops.iter().map(|(i, p, _)| (Grab::Stop(*i), *p))))
    }

    /// Whether `at` is on the guide's bare stretch, where a click adds a stop.
    fn on_guide(&self, at: egui::Pos2) -> bool {
        if self.held {
            return false;
        }
        match self.guide {
            Guide::Segment(a, b) => crate::canvas::distance_to_segment(at, a, b) <= GUIDE_PICK_PX,
            Guide::Ring(c, r) => (at.distance(c) - r).abs() <= GUIDE_PICK_PX,
            Guide::None => false,
        }
    }
}

/// `v` turned a quarter, clockwise on screen.
fn perp(v: Vec2) -> Vec2 {
    Vec2::new(-v.y, v.x)
}

/// `d` held to the nearest eighth of a turn, its length along that direction kept.
pub(crate) fn eighths(d: Vec2) -> Vec2 {
    let step = std::f64::consts::FRAC_PI_4;
    let u = Vec2::from_angle((d.y.atan2(d.x) / step).round() * step);
    u * d.dot(u).max(0.0)
}

impl MastikApp {
    /// The gradient the open picker is editing on the canvas: its layer, its slot,
    /// and the brush as drawn. `None` unless a selecting tool is up, the picker
    /// shows a gradient or pattern face (not *Variables*) for a fill or a stroke,
    /// and that layer is the whole selection.
    pub(crate) fn edited_gradient(&self) -> Option<(NodeId, PaintSlot, Brush)> {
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
        let brush = self.slot_brush(p.node, p.slot)?;
        let kind = paint::kind_of(&brush);
        (kind.is_gradient() || kind == PaintKind::Pattern).then_some((p.node, p.slot, brush))
    }

    /// The stop the picker's colour controls edit.
    fn gradient_stop(&self) -> usize {
        self.doc_now.picker.as_ref().map_or(0, |p| p.stop)
    }

    fn select_gradient_stop(&mut self, i: usize) {
        if let Some(p) = &mut self.doc_now.picker {
            p.stop = i;
            p.hex = None;
        }
    }

    /// The progressive blur whose popover is open, when its ramp's ends are on the
    /// canvas: its layer, its index and the effect as stored. `None` unless a
    /// selecting tool is up and that layer is the whole selection.
    pub(crate) fn edited_ramp(&self) -> Option<(NodeId, usize, Effect)> {
        if self.doc_now.mode != Mode::Normal || !self.selecting() {
            return None;
        }
        let (id, index) = self.popovers.effect_menu?;
        if self.session.selection.ids() != [id] {
            return None;
        }
        let node = self.session.display_node(id)?;
        let effect = node.effects().get(index)?;
        effect.kind.ramp()?;
        Some((id, index, effect.value.clone()))
    }

    /// The shadow, drop or inner, whose popover is open, when its offset handle is
    /// on the canvas: as [`Self::edited_ramp`] answers for a progressive blur.
    pub(crate) fn edited_shadow(&self) -> Option<(NodeId, usize, Effect)> {
        if self.doc_now.mode != Mode::Normal || !self.selecting() {
            return None;
        }
        let (id, index) = self.popovers.effect_menu?;
        if self.session.selection.ids() != [id] {
            return None;
        }
        let node = self.session.display_node(id)?;
        let effect = node.effects().get(index)?;
        shadow_of(&effect.kind)?;
        Some((id, index, effect.value.clone()))
    }

    /// Whether gradient, mesh (`crate::overlays::mesh_handles`), ramp, shadow or width
    /// handles (`crate::overlays::width_handles`) are on the canvas, which the selection's
    /// own handles step aside for.
    pub(crate) fn gradient_handles_up(&self) -> bool {
        self.edited_gradient().is_some()
            || self.edited_mesh().is_some()
            || self.edited_ramp().is_some()
            || self.edited_shadow().is_some()
            || self.edited_profile().is_some()
    }

    /// The handles on screen this frame: the picker's gradient's, else the open
    /// progressive blur's ramp or shadow's offset.
    fn gradient_marks(&self, rect: egui::Rect, ppp: f32) -> Option<Marks> {
        self.paint_marks(rect, ppp)
            .or_else(|| self.ramp_marks(rect, ppp))
            .or_else(|| self.offset_marks(rect, ppp))
    }

    /// A shadow's offset as one handle at the layer's centre moved by it, on a stem
    /// from the centre as the tile draws it; faded and still while bound.
    fn offset_marks(&self, rect: egui::Rect, ppp: f32) -> Option<Marks> {
        let (id, index, effect) = self.edited_shadow()?;
        let world = self.session.preview_world_transform(id)?;
        let centre = self.session.preview_local_box(id)?.center();
        // The offset as drawn, a bound one read through its variable.
        let node = self.session.display_node(id)?;
        let drawn = self.session.doc.resolved_effects(id, node.effects());
        let offset = shadow_of(&drawn.get(index)?.kind)?.offset;
        let (c, at) = (
            self.to_screen(world * centre, rect, ppp),
            self.to_screen(world * (centre + offset), rect, ppp),
        );
        let held = self.offset_binding(&[id], index).is_some();
        Some(Marks {
            id,
            world,
            held,
            handles: vec![(Grab::Offset, at, Some(offset_ink(held)))],
            stops: Vec::new(),
            guide: match at.distance(c) > 0.5 {
                true => Guide::Segment(c, at),
                false => Guide::None,
            },
            outline: Vec::new(),
            tile: Vec::new(),
            edit: Edited::Offset {
                index,
                effect: Box::new(effect),
                offset,
            },
        })
    }

    /// A progressive blur's ramp as handles: its two ends on the layer's box, each
    /// filled with a grey for its radius ([`ramp_grey`]), and the line between.
    fn ramp_marks(&self, rect: egui::Rect, ppp: f32) -> Option<Marks> {
        let (id, index, effect) = self.edited_ramp()?;
        let world = self.session.preview_world_transform(id)?;
        let bounds = self.session.preview_local_box(id)?;
        let ramp = *effect.kind.ramp()?;
        // The radii as drawn, a bound one read through its variable.
        let node = self.session.display_node(id)?;
        let drawn = self.session.doc.resolved_effects(id, node.effects());
        let [_, _, start, end] = drawn.get(index)?.numbers();
        let (start, end) = (start.unwrap_or(0.0), end.unwrap_or(0.0));
        let (a, b) = ramp.on_box(bounds);
        let to_s = |p: Point| self.to_screen(world * p, rect, ppp);
        let most = start.max(end);
        Some(Marks {
            id,
            world,
            held: false,
            handles: vec![
                (Grab::Start, to_s(a), Some(ramp_grey(start, most))),
                (Grab::End, to_s(b), Some(ramp_grey(end, most))),
            ],
            stops: Vec::new(),
            guide: Guide::Segment(to_s(a), to_s(b)),
            outline: Vec::new(),
            tile: Vec::new(),
            edit: Edited::Ramp {
                index,
                effect: Box::new(effect),
                radii: (start, end),
            },
        })
    }

    fn paint_marks(&self, rect: egui::Rect, ppp: f32) -> Option<Marks> {
        let (id, slot, brush) = self.edited_gradient()?;
        let world = self.session.preview_world_transform(id)?;
        let to_s = |p: Point| self.to_screen(world * p, rect, ppp);
        let stops = paint::stops_of(&brush);
        let at = |t: f32| paint::sample(&stops, t);
        let mut handles = Vec::new();
        let mut outline = Vec::new();
        let mut tile = Vec::new();
        // Where offset `t` sits on screen.
        let place: Box<dyn Fn(f32) -> Option<egui::Pos2> + '_>;
        let guide = match paint::kind_of(&brush) {
            // One tile outlined: its corner the origin, its far corner the scale.
            PaintKind::Pattern => {
                let r = self.pattern_tile(&brush)?;
                tile = [
                    r.origin(),
                    Point::new(r.x1, r.y0),
                    Point::new(r.x1, r.y1),
                    Point::new(r.x0, r.y1),
                ]
                .into_iter()
                .map(to_s)
                .collect();
                handles.push((Grab::Origin, to_s(r.origin()), None));
                handles.push((Grab::TileCorner, to_s(Point::new(r.x1, r.y1)), None));
                place = Box::new(|_| None);
                Guide::None
            }
            PaintKind::Linear => {
                let (a, b) = paint::linear_ends(&brush)?;
                handles.push((Grab::Start, to_s(a), Some(at(0.0))));
                handles.push((Grab::End, to_s(b), Some(at(1.0))));
                place = Box::new(|t| paint::guide_point(&brush, t).map(to_s));
                Guide::Segment(to_s(a), to_s(b))
            }
            PaintKind::Radial => {
                let (c, a, b) = paint::radial_axes(&brush)?;
                handles.push((Grab::Centre, to_s(c), Some(at(0.0))));
                handles.push((Grab::AxisA, to_s(c + a), Some(at(1.0))));
                handles.push((Grab::AxisB, to_s(c + b), None));
                outline = (0..64)
                    .map(|i| {
                        let (s, k) = (f64::from(i) / 64.0 * std::f64::consts::TAU).sin_cos();
                        to_s(c + a * k + b * s)
                    })
                    .collect();
                place = Box::new(|t| paint::guide_point(&brush, t).map(to_s));
                Guide::Segment(to_s(c), to_s(c + a))
            }
            PaintKind::Sweep => {
                let (c, _) = paint::sweep_geom(&brush)?;
                let cs = to_s(c);
                // A shape-space direction onto the ring, measured on screen so the
                // ring stays round under any transform.
                let on_ring = move |d: Vec2| {
                    let v = to_s(c + d) - cs;
                    (v.length() > 1e-6).then(|| cs + v.normalized() * RING_PX)
                };
                handles.push((Grab::Centre, cs, None));
                handles.push((
                    Grab::Turn,
                    on_ring(paint::sweep_dir(&brush, 0.0)?)?,
                    Some(at(0.0)),
                ));
                let held = &brush;
                place = Box::new(move |t| paint::sweep_dir(held, t).and_then(on_ring));
                Guide::Ring(cs, RING_PX)
            }
            PaintKind::Solid | PaintKind::Image | PaintKind::Mesh => {
                return None;
            }
        };
        let dots = stops
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| *t > END_EPS && *t < 1.0 - END_EPS)
            .filter_map(|(i, (t, c))| place(*t).map(|p| (i, p, *c)))
            .collect();
        drop(place);
        Some(Marks {
            id,
            edit: Edited::Paint {
                slot,
                brush: Box::new(brush),
            },
            world,
            held: false,
            handles,
            stops: dots,
            guide,
            outline,
            tile,
        })
    }

    /// The first tile of the pattern `brush` paints, in its layer's space: at its
    /// origin, the source's box at its scale.
    fn pattern_tile(&self, brush: &Brush) -> Option<Rect> {
        let Brush::Pattern(p) = brush else {
            return None;
        };
        let source =
            mastik_core::pattern::tile_box(&self.session.doc, &self.session.resolved, p.source)?;
        Some(Rect::from_origin_size(p.origin, source.size() * p.scale))
    }

    /// Whether the gradient's handles take a press at `screen` — its rung of the
    /// pointer owner's chrome ladder (`canvas::chrome_at`).
    pub(crate) fn gradient_claims(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        self.gradient_marks(rect, ppp)
            .is_some_and(|m| m.grab_at(screen).is_some() || m.on_guide(screen))
    }

    /// The cursor over the gradient's handles: a grab over one, and the plain arrow
    /// over the bare guide, where the ghost dot is the affordance for adding a
    /// stop. `None` elsewhere.
    pub(crate) fn gradient_cursor(
        &self,
        screen: Option<egui::Pos2>,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<crate::cursor::Pointer> {
        if matches!(
            self.doc_now.drag,
            Drag::Gradient { .. } | Drag::EffectHandle { .. }
        ) {
            return Some(crate::cursor::handle_cursor(true));
        }
        let m = self.gradient_marks(rect, ppp)?;
        let at = screen?;
        if self.selection_locked() {
            return None;
        }
        if m.grab_at(at).is_some() {
            return Some(crate::cursor::handle_cursor(false));
        }
        m.on_guide(at).then(|| crate::cursor::arrow(None))
    }

    /// Start a drag on the gradient's handle or stop under `grab`, selecting the
    /// stop it names. False when the press is not the gradient's.
    pub(crate) fn begin_gradient_drag(
        &mut self,
        grab: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.gradient_marks(rect, ppp) else {
            return false;
        };
        let Some(g) = m.grab_at(grab) else {
            return false;
        };
        self.doc_now.drag = match m.edit {
            Edited::Paint { slot, brush } => {
                if let Some(i) = self.stop_of_grab(&brush, g) {
                    self.select_gradient_stop(i);
                }
                Drag::Gradient {
                    id: m.id,
                    slot,
                    grab: g,
                    from: brush,
                }
            }
            Edited::Ramp { index, effect, .. } | Edited::Offset { index, effect, .. } => {
                Drag::EffectHandle {
                    id: m.id,
                    index,
                    grab: g,
                    from: effect,
                    press: self.to_world(grab, rect, ppp),
                }
            }
        };
        true
    }

    /// The stop a grab stands for: a dot's own, or the one at the end a handle
    /// sits on. `None` for a handle that carries no stop.
    fn stop_of_grab(&self, brush: &Brush, g: Grab) -> Option<usize> {
        let stops = paint::stops_of(brush);
        let last = stops.len().saturating_sub(1);
        match (g, paint::kind_of(brush)) {
            (Grab::Stop(i), _) => Some(i),
            (Grab::Start | Grab::Turn, _) | (Grab::Centre, PaintKind::Radial) => Some(0),
            (Grab::End | Grab::AxisA, _) => Some(last),
            (Grab::Centre | Grab::AxisB | Grab::Origin | Grab::TileCorner | Grab::Offset, _) => {
                None
            }
        }
    }

    /// A click on the gradient: on a handle or a dot it selects that stop, on the
    /// bare guide it adds one there (sampled, so the ramp does not change) and
    /// selects it. True when the click was the gradient's.
    pub(crate) fn gradient_click(
        &mut self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.gradient_marks(rect, ppp) else {
            return false;
        };
        let grab = m.grab_at(screen);
        if grab.is_none() && !m.on_guide(screen) {
            return false;
        }
        // A ramp has no stops: a click on it is only kept from the artwork.
        let Edited::Paint { slot, brush } = &m.edit else {
            return true;
        };
        if let Some(g) = grab {
            if let Some(i) = self.stop_of_grab(brush, g) {
                self.select_gradient_stop(i);
            }
            return true;
        }
        let local = m.world.inverse() * self.to_world(screen, rect, ppp);
        let Some(t) = paint::offset_at(brush, local) else {
            return true;
        };
        let mut stops = paint::stops_of(brush);
        stops.push((t, paint::sample_of(brush, t)));
        let next = paint::with_stops(brush, stops);
        let index = paint::stops_of(&next)
            .iter()
            .position(|s| s.0 == t)
            .unwrap_or(0);
        self.session.name_step("Add stop", icon::PLUS);
        self.write_slot(m.id, *slot, next);
        self.select_gradient_stop(index);
        true
    }

    /// A right-click on a stop's dot removes the stop, as on the picker's bar, while
    /// more than two are left. True when it landed on the gradient's handles, which
    /// claim it from the context menu either way.
    pub(crate) fn gradient_secondary(
        &mut self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        if self.selection_locked() {
            return false;
        }
        let Some(m) = self.gradient_marks(rect, ppp) else {
            return false;
        };
        let Some(g) = m.grab_at(screen) else {
            return false;
        };
        let Edited::Paint { slot, brush } = &m.edit else {
            return true;
        };
        let mut stops = paint::stops_of(brush);
        if let Grab::Stop(i) = g
            && stops.len() > 2
        {
            stops.remove(i);
            let last = stops.len() - 1;
            self.session.name_step("Remove stop", icon::X);
            self.write_slot(m.id, *slot, paint::with_stops(brush, stops));
            let keep = paint::removed_index(i, self.gradient_stop())
                .unwrap_or(i)
                .min(last);
            self.select_gradient_stop(keep);
        }
        true
    }

    /// The brush a gradient drag makes with the pointer at `world`, re-derived from
    /// `from` (the brush at the press), and the index the dragged stop sorts to.
    pub(crate) fn gradient_drag_brush(
        &self,
        grab: Grab,
        from: &Brush,
        world: Point,
        shift: bool,
        rect: egui::Rect,
        ppp: f32,
    ) -> (Brush, Option<usize>) {
        let Some((id, _, _)) = self.edited_gradient() else {
            return (from.clone(), None);
        };
        let Some(xf) = self
            .session
            .preview_world_transform(id)
            .filter(|t| mastik_core::build::affine_is_invertible(*t))
        else {
            return (from.clone(), None);
        };
        let p = xf.inverse() * world;
        let snapped = |p: Point| match shift {
            true => p,
            false => self.box_snapped(id, xf, p, rect, ppp),
        };
        let next = match grab {
            Grab::Start | Grab::End => {
                let Some((a, b)) = paint::linear_ends(from) else {
                    return (from.clone(), None);
                };
                let fixed = if grab == Grab::Start { b } else { a };
                let moved = self.moved_end(id, xf, fixed, p, shift, rect, ppp);
                match grab {
                    Grab::Start => paint::with_linear_ends(from, moved, b),
                    _ => paint::with_linear_ends(from, a, moved),
                }
            }
            Grab::Centre => match paint::kind_of(from) {
                PaintKind::Radial => match paint::radial_axes(from) {
                    Some((_, a, b)) => paint::with_radial_axes(from, snapped(p), a, b),
                    None => from.clone(),
                },
                _ => match paint::sweep_geom(from) {
                    Some((_, deg)) => paint::with_sweep_geom(from, snapped(p), deg),
                    None => from.clone(),
                },
            },
            Grab::AxisA => match paint::radial_axes(from) {
                Some((c, a, b)) => {
                    let a2 = p - c;
                    if a2.hypot() < 1e-6 {
                        return (from.clone(), None);
                    }
                    // The second axis stays square to the first, on the side it was.
                    let side = if a.cross(b) >= 0.0 { 1.0 } else { -1.0 };
                    let len = if shift { a2.hypot() } else { b.hypot() };
                    paint::with_radial_axes(from, c, a2, perp(a2).normalize() * len * side)
                }
                None => from.clone(),
            },
            Grab::AxisB => match paint::radial_axes(from) {
                Some((c, a, b)) => {
                    let n = perp(a).normalize();
                    let n = if n.dot(b) >= 0.0 { n } else { -n };
                    let len = (p - c).dot(n).abs().max(0.5);
                    paint::with_radial_axes(from, c, a, n * len)
                }
                None => from.clone(),
            },
            Grab::Turn => match paint::sweep_geom(from) {
                Some((c, _)) => {
                    let v = p - c;
                    let mut deg = v.y.atan2(v.x).to_degrees();
                    if shift {
                        deg = (deg / 45.0).round() * 45.0;
                    }
                    paint::with_sweep_geom(from, c, deg.rem_euclid(360.0))
                }
                None => from.clone(),
            },
            Grab::Stop(i) => {
                let Some(t) = paint::offset_at(from, p) else {
                    return (from.clone(), None);
                };
                let mut stops = paint::stops_of(from);
                let Some(moved) = stops.get_mut(i) else {
                    return (from.clone(), None);
                };
                moved.0 = t;
                let colour = moved.1;
                let next = paint::with_stops(from, stops);
                let index = paint::stops_of(&next)
                    .iter()
                    .position(|s| s.0 == t && s.1 == colour);
                return (next, index);
            }
            Grab::Origin => match from {
                Brush::Pattern(pat) => Brush::Pattern(mastik_core::pattern::PatternPaint {
                    origin: snapped(p),
                    ..pat.clone()
                }),
                _ => from.clone(),
            },
            // The far corner along the tile's diagonal, so the tile keeps its
            // shape; Shift holds it to steps of 25%.
            Grab::TileCorner => match (from, self.pattern_tile(from)) {
                (Brush::Pattern(pat), Some(r)) => {
                    let d = Vec2::new(r.width(), r.height()) / pat.scale;
                    let mut scale = (p - pat.origin).dot(d) / d.hypot2().max(1e-12);
                    if shift {
                        scale = (scale * 4.0).round() / 4.0;
                    }
                    let range = mastik_core::pattern::SCALE_RANGE;
                    Brush::Pattern(mastik_core::pattern::PatternPaint {
                        scale: scale.clamp(*range.start(), *range.end()),
                        ..pat.clone()
                    })
                }
                _ => from.clone(),
            },
            // A shadow's handle, never a paint's.
            Grab::Offset => from.clone(),
        };
        (next, None)
    }

    /// Preview a gradient drag; `world` is the pointer.
    pub(crate) fn update_gradient_drag(&mut self, world: Point, shift: bool) {
        let Drag::Gradient {
            id,
            slot,
            grab,
            from,
        } = &self.doc_now.drag
        else {
            return;
        };
        let (id, slot, grab, from) = (*id, *slot, *grab, from.clone());
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let (next, index) = self.gradient_drag_brush(grab, &from, world, shift, rect, ppp);
        self.preview_slot(id, slot, next);
        if let Some(i) = index {
            self.select_gradient_stop(i);
        }
    }

    /// Commit a gradient drag: one undo step for the whole gesture.
    pub(crate) fn finish_gradient_drag(
        &mut self,
        id: NodeId,
        slot: PaintSlot,
        grab: Grab,
        from: &Brush,
        world: Point,
        shift: bool,
    ) {
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let (next, index) = self.gradient_drag_brush(grab, from, world, shift, rect, ppp);
        let name = match from {
            Brush::Pattern(_) => "Pattern",
            _ => "Gradient",
        };
        self.session.name_step(name, icon::PAINT_BUCKET);
        self.write_slot(id, slot, next);
        if let Some(i) = index {
            self.select_gradient_stop(i);
        }
    }

    /// `p` (layer space, under `xf` to world) moved onto one of layer `id`'s
    /// box's nine points within [`SNAP_PX`] of it on screen, or left as it is.
    pub(crate) fn box_snapped(
        &self,
        id: NodeId,
        xf: Affine,
        p: Point,
        rect: egui::Rect,
        ppp: f32,
    ) -> Point {
        let Some(b) = self.session.preview_local_box(id) else {
            return p;
        };
        let at = self.to_screen(xf * p, rect, ppp);
        box_points(b)
            .into_iter()
            .map(|q| (q, self.to_screen(xf * q, rect, ppp).distance(at)))
            .filter(|(_, d)| *d <= SNAP_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(p, |(q, _)| q)
    }

    /// Where a dragged end of a line goes with the pointer at `p`, the other end at
    /// `fixed`: held to eighths of a turn about `fixed` under Shift, else snapped
    /// to the box ([`Self::box_snapped`]). A linear gradient's ends and a ramp's.
    #[allow(clippy::too_many_arguments)]
    fn moved_end(
        &self,
        id: NodeId,
        xf: Affine,
        fixed: Point,
        p: Point,
        shift: bool,
        rect: egui::Rect,
        ppp: f32,
    ) -> Point {
        match shift {
            true => fixed + eighths(p - fixed),
            false => self.box_snapped(id, xf, p, rect, ppp),
        }
    }

    /// The effect a ramp drag makes with the pointer at `world`, re-derived from
    /// `from` (the effect at the press): the grabbed end moved, on the layer's box
    /// normalised as the ramp stores it.
    fn ramp_drag_effect(
        &self,
        id: NodeId,
        grab: Grab,
        from: &Effect,
        world: Point,
        shift: bool,
    ) -> Effect {
        let (rect, ppp) = (self.canvas_rect, self.canvas_ppp);
        let (Some(xf), Some(b), Some(ramp)) = (
            self.session
                .preview_world_transform(id)
                .filter(|t| mastik_core::build::affine_is_invertible(*t)),
            self.session.preview_local_box(id),
            from.kind.ramp(),
        ) else {
            return from.clone();
        };
        if b.width() <= 0.0 || b.height() <= 0.0 {
            return from.clone();
        }
        let (a, z) = ramp.on_box(b);
        let fixed = if grab == Grab::Start { z } else { a };
        let moved = self.moved_end(id, xf, fixed, xf.inverse() * world, shift, rect, ppp);
        let unit = Point::new((moved.x - b.x0) / b.width(), (moved.y - b.y0) / b.height());
        let mut out = from.clone();
        if let Some((_, Some(r))) = out.kind.blur_mut() {
            match grab {
                Grab::Start => r.from = unit,
                _ => r.to = unit,
            }
        }
        out
    }

    /// The effect a shadow's offset drag makes with the pointer at `world`,
    /// re-derived from `from` (the effect at the press, `press` in the world): the
    /// offset moved by the pointer's travel since the press, the travel read as
    /// the tile's throw reads a point (`thrown`: whole units, Shift keeping one
    /// axis still), so a fractional offset keeps its fraction.
    fn offset_drag_effect(
        &self,
        id: NodeId,
        from: &Effect,
        press: Point,
        world: Point,
        shift: bool,
    ) -> Effect {
        let (Some(xf), Some(s)) = (
            self.session
                .preview_world_transform(id)
                .filter(|t| mastik_core::build::affine_is_invertible(*t)),
            shadow_of(&from.kind),
        ) else {
            return from.clone();
        };
        let travel = crate::panels::thrown(xf, xf.inverse() * press, world, Vec2::ZERO, shift);
        // Held to the X and Y fields' range, so repeated drags never pile up past it.
        let offset = crate::panels::offset_in_reach(s.offset + travel);
        let mut out = from.clone();
        if let mastik_core::EffectKind::DropShadow(s) | mastik_core::EffectKind::InnerShadow(s) =
            &mut out.kind
        {
            s.offset = offset;
        }
        out
    }

    /// The effect a canvas handle's drag makes: a ramp end's or a shadow's offset.
    fn handle_drag_effect(
        &self,
        (id, grab): (NodeId, Grab),
        from: &Effect,
        press: Point,
        world: Point,
        shift: bool,
    ) -> Effect {
        match grab {
            Grab::Offset => self.offset_drag_effect(id, from, press, world, shift),
            _ => self.ramp_drag_effect(id, grab, from, world, shift),
        }
    }

    /// The transaction writing effect `index` of `id` as `effect`.
    fn effect_tx(&self, id: NodeId, index: usize, effect: Effect) -> mastik_core::Transaction {
        let Some(node) = self.session.doc.get(id) else {
            return mastik_core::Transaction::default();
        };
        let mut effects = node.effects().to_vec();
        match effects.get_mut(index) {
            Some(e) => e.value = effect,
            None => return mastik_core::Transaction::default(),
        }
        mastik_core::Transaction(vec![mastik_core::Operation::SetEffects { id, effects }])
    }

    /// Preview a ramp end's or a shadow offset's drag; `world` is the pointer.
    pub(crate) fn update_handle_drag(&mut self, world: Point, shift: bool) {
        let Drag::EffectHandle {
            id,
            index,
            grab,
            from,
            press,
        } = &self.doc_now.drag
        else {
            return;
        };
        let (id, index, grab, press) = (*id, *index, *grab, *press);
        let next = self.handle_drag_effect((id, grab), from, press, world, shift);
        let tx = self.effect_tx(id, index, next);
        self.session.set_preview(&tx);
    }

    /// Commit a ramp end's or a shadow offset's drag: one *Effects* step for the
    /// whole gesture.
    pub(crate) fn finish_handle_drag(
        &mut self,
        (id, index, grab): (NodeId, usize, Grab),
        (from, press): (&Effect, Point),
        world: Point,
        shift: bool,
    ) {
        let next = self.handle_drag_effect((id, grab), from, press, world, shift);
        if next == *from {
            self.session.clear_preview();
            return;
        }
        let glyph = crate::panels::effect_glyph(&next.kind);
        let tx = self.effect_tx(id, index, next);
        self.session.name_step("Effects", glyph);
        self.session.commit(tx);
    }

    /// The gradient's guide, handles and stops, and a drag's value beside the
    /// pointer.
    pub(crate) fn draw_gradient_handles(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let Some(m) = self.gradient_marks(rect, ppp) else {
            return;
        };
        let (under, line) = guide_strokes();
        let both = |shape: &dyn Fn(egui::Stroke) -> egui::Shape| {
            painter.add(shape(under));
            painter.add(shape(line));
        };
        if !m.outline.is_empty() {
            let pts = m.outline.clone();
            both(&|s| egui::Shape::closed_line(pts.clone(), s));
        }
        match m.guide {
            Guide::Segment(a, b) => both(&|s| egui::Shape::line_segment([a, b], s)),
            Guide::Ring(c, r) => both(&|s| egui::Shape::circle_stroke(c, r, s)),
            Guide::None => {}
        }
        // A pattern's tile: dashed white over the guide's black underlay.
        if !m.tile.is_empty() {
            let mut ring = m.tile.clone();
            ring.push(m.tile[0]);
            painter.add(egui::Shape::closed_line(m.tile.clone(), under));
            painter.extend(egui::Shape::dashed_line(
                &ring,
                line,
                TILE_DASH.0,
                TILE_DASH.1,
            ));
        }
        // A radial's second axis is a spoke of its own.
        if let (Some((_, c, _)), Some((_, b, _))) = (
            m.handles.iter().find(|h| h.0 == Grab::Centre),
            m.handles.iter().find(|h| h.0 == Grab::AxisB),
        ) {
            let (c, b) = (*c, *b);
            both(&|s| egui::Shape::line_segment([c, b], s));
        }
        let selected = self.gradient_stop();
        let ring = egui::Stroke::new(2.0, color::SELECT);
        let pointer = painter.ctx().input(|i| i.pointer.latest_pos());
        // A hollow ghost where a click on the bare guide would add a stop; a ramp
        // has no stops to add.
        if self.doc_now.drag.is_none()
            && let Edited::Paint { brush, .. } = &m.edit
            && let Some(at) = pointer
            && m.grab_at(at).is_none()
            && m.on_guide(at)
            && !self.selection_locked()
        {
            let local = m.world.inverse() * self.to_world(at, rect, ppp);
            if let Some(t) = paint::offset_at(brush, local) {
                let stops = paint::stops_of(brush);
                let ghost = match m.guide {
                    Guide::Segment(a, b) => {
                        let ab = b - a;
                        let k = ((at - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                        a + ab * k
                    }
                    Guide::Ring(c, r) => c + (at - c).normalized() * r,
                    Guide::None => at,
                };
                painter.circle_filled(
                    ghost,
                    DOT_R,
                    color_to_egui(paint::sample(&stops, t)).gamma_multiply(0.7),
                );
                painter.circle_stroke(ghost, DOT_R, egui::Stroke::new(1.0, egui::Color32::WHITE));
            }
        }
        for (i, at, c) in &m.stops {
            if *i == selected {
                painter.circle_stroke(*at, DOT_R + 5.0, ring);
            }
            painter.circle_filled(*at, DOT_R, color_to_egui(*c));
            painter.circle_stroke(*at, DOT_R, egui::Stroke::new(1.5, egui::Color32::WHITE));
        }
        let stopped = match &m.edit {
            Edited::Paint { brush, .. } => self.stop_on_handle(brush, selected),
            Edited::Ramp { .. } | Edited::Offset { .. } => None,
        };
        for (g, at, fill) in &m.handles {
            if stopped == Some(*g) {
                painter.circle_stroke(*at, HANDLE_R + 5.0, ring);
            }
            paint_handle_halo(painter, *at);
            let ink = fill.map_or(egui::Color32::WHITE, color_to_egui);
            match g {
                // The radii and a pattern's scale are squares, so they do not
                // read as stops.
                Grab::AxisA | Grab::AxisB | Grab::TileCorner => {
                    let r = egui::Rect::from_center_size(*at, egui::vec2(10.0, 10.0));
                    painter.rect_filled(r, egui::CornerRadius::same(2), ink);
                    painter.rect_stroke(
                        r,
                        egui::CornerRadius::same(2),
                        egui::Stroke::new(2.0, egui::Color32::WHITE),
                        egui::StrokeKind::Middle,
                    );
                }
                _ => paint_round_handle(painter, *at, ink),
            }
        }
        // A gradient's readout, the dragged ramp end's radius, or the offset.
        let readout = match (&self.doc_now.drag, &m.edit) {
            // A pattern's tile size and scale, either handle.
            (Drag::Gradient { .. }, Edited::Paint { brush, .. })
                if let Brush::Pattern(p) = &**brush =>
            {
                self.pattern_tile(brush).map(|r| {
                    format!(
                        "{:.0} × {:.0} · {:.0}%",
                        r.width(),
                        r.height(),
                        p.scale * 100.0
                    )
                })
            }
            (Drag::Gradient { grab, .. }, Edited::Paint { brush, .. }) => {
                gradient_readout(brush, *grab)
            }
            (Drag::EffectHandle { grab, .. }, Edited::Ramp { radii, .. }) => {
                let r = if *grab == Grab::Start {
                    radii.0
                } else {
                    radii.1
                };
                Some(crate::ui::number(2)(r, 0..=2))
            }
            (Drag::EffectHandle { .. }, Edited::Offset { offset, .. }) => {
                let n = crate::ui::number(2);
                Some(format!(
                    "X {} · Y {}",
                    n(offset.x, 0..=2),
                    n(offset.y, 0..=2)
                ))
            }
            _ => None,
        };
        if let (Some(text), Some(at)) = (readout, pointer) {
            let hue = crate::canvas::chrome_hue(&self.session.doc, m.id);
            crate::overlays::paint::paint_label(painter, at, &text, None, hue);
        }
    }

    /// The handle the selected stop sits on, for its ring: the first stop's at
    /// offset 0, the last's at offset 1.
    fn stop_on_handle(&self, brush: &Brush, selected: usize) -> Option<Grab> {
        let stops = paint::stops_of(brush);
        let t = stops.get(selected)?.0;
        let kind = paint::kind_of(brush);
        match (t <= END_EPS, t >= 1.0 - END_EPS, kind) {
            (true, _, PaintKind::Linear) => Some(Grab::Start),
            (true, _, PaintKind::Radial) => Some(Grab::Centre),
            (true, _, PaintKind::Sweep) | (_, true, PaintKind::Sweep) => Some(Grab::Turn),
            (_, true, PaintKind::Linear) => Some(Grab::End),
            (_, true, PaintKind::Radial) => Some(Grab::AxisA),
            _ => None,
        }
    }
}

/// A guide's two strokes, the dark underlay and the white line over it, so a
/// guide reads on any picture: the canvas's and the effect tile's.
pub(crate) fn guide_strokes() -> (egui::Stroke, egui::Stroke) {
    (
        egui::Stroke::new(3.0, egui::Color32::from_black_alpha(115)),
        egui::Stroke::new(1.0, egui::Color32::WHITE),
    )
}

/// The faint dark ring every handle wears outside its own, so a white handle
/// reads on a white picture.
pub(crate) fn paint_handle_halo(painter: &egui::Painter, at: egui::Pos2) {
    painter.circle_stroke(
        at,
        HANDLE_R + 1.5,
        egui::Stroke::new(1.0, egui::Color32::from_black_alpha(90)),
    );
}

/// A round handle: `ink` inside a white ring, [`HANDLE_R`] across.
pub(crate) fn paint_round_handle(painter: &egui::Painter, at: egui::Pos2, ink: egui::Color32) {
    painter.circle_filled(at, HANDLE_R, ink);
    painter.circle_stroke(at, HANDLE_R, egui::Stroke::new(2.0, egui::Color32::WHITE));
}

/// A shadow's offset handle's fill, on the canvas and on the tile: white, or
/// half faded while its X or Y is bound to a variable.
pub(crate) fn offset_ink(held: bool) -> Color {
    Color::WHITE.with_alpha(if held { 0.5 } else { 1.0 })
}

/// The shadow an effect kind casts, drop or inner.
fn shadow_of(kind: &mastik_core::EffectKind) -> Option<&mastik_core::Shadow> {
    match kind {
        mastik_core::EffectKind::DropShadow(s) | mastik_core::EffectKind::InnerShadow(s) => Some(s),
        _ => None,
    }
}

/// The grey a ramp end's handle is filled with: white for no blur, darkening
/// towards the stronger of the two radii, `most`. Data, like a gradient handle's
/// stop colour, so not a theme colour: it reads the same in both themes.
pub(crate) fn ramp_grey(radius: f64, most: f64) -> Color {
    let k = match most > 0.0 {
        true => (radius / most).clamp(0.0, 1.0),
        false => 0.0,
    };
    // From white to a dark grey that still shows its white ring.
    let v = (255.0 - k * 200.0).round() as u8;
    Color::from_rgb8(v, v, v)
}

/// The box's corners, edge midpoints and centre: where an end or a centre snaps.
fn box_points(b: Rect) -> [Point; 9] {
    let (x0, x1, y0, y1) = (b.x0, b.x1, b.y0, b.y1);
    let (xm, ym) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    [
        Point::new(x0, y0),
        Point::new(xm, y0),
        Point::new(x1, y0),
        Point::new(x0, ym),
        Point::new(xm, ym),
        Point::new(x1, ym),
        Point::new(x0, y1),
        Point::new(xm, y1),
        Point::new(x1, y1),
    ]
}

/// What a drag's badge says: a linear's angle and length, a radial's radii and
/// turn, a sweep's start, a stop's offset. `None` for a moved centre.
fn gradient_readout(brush: &Brush, grab: Grab) -> Option<String> {
    match grab {
        Grab::Start | Grab::End => {
            let (a, b) = paint::linear_ends(brush)?;
            let deg = paint::linear_angle(brush)?;
            Some(format!("{:.0}° · {:.0}", deg, (b - a).hypot()))
        }
        Grab::AxisA | Grab::AxisB => {
            let (_, a, b) = paint::radial_axes(brush)?;
            let turn = a.y.atan2(a.x).to_degrees();
            let turn = (turn.abs() > 0.05).then(|| format!(" · {:.0}°", -turn));
            Some(format!(
                "{:.0} × {:.0}{}",
                a.hypot(),
                b.hypot(),
                turn.unwrap_or_default()
            ))
        }
        Grab::Turn => paint::sweep_geom(brush).map(|(_, deg)| format!("{deg:.0}°")),
        Grab::Stop(_) | Grab::Centre | Grab::Origin | Grab::TileCorner | Grab::Offset => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eighths_hold_the_angle_and_keep_the_projected_length() {
        let d = eighths(Vec2::new(10.0, 1.0));
        assert!((d - Vec2::new(10.0, 0.0)).hypot() < 1e-9, "{d:?}");
        let d = eighths(Vec2::new(10.0, 9.0));
        assert!((d.x - d.y).abs() < 1e-9, "a diagonal: {d:?}");
    }

    #[test]
    fn a_point_off_the_segment_measures_to_its_nearest_end() {
        let (a, b) = (egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0));
        let d = crate::canvas::distance_to_segment;
        assert_eq!(d(egui::pos2(5.0, 3.0), a, b), 3.0);
        assert_eq!(d(egui::pos2(14.0, 3.0), a, b), 5.0);
    }
}

/// The handles driven through the whole canvas with real pointer events — press,
/// drag, release through `canvas_ui`. Plain backticks: `cargo doc` cannot see
/// this module.
#[cfg(test)]
mod canvas_tests {
    use super::*;
    use crate::panels::Picker;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };

    /// A selected 200 × 100 rect at the origin filled with a black-to-white linear
    /// from (0, 50) to (200, 50), the picker open on that fill, the camera on the
    /// rect's centre at 100%.
    fn app_with_a_ramp(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x6AD);
        let root = ids.mint();
        let rect = ids.mint();
        let brush = paint::with_linear_ends(
            &paint::default_brush(
                PaintKind::Linear,
                vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
                Size::new(200.0, 100.0),
            ),
            Point::new(0.0, 50.0),
            Point::new(200.0, 50.0),
        );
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
                    brush: brush.into(),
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

    fn fill(app: &MastikApp, id: NodeId) -> Brush {
        app.session.doc.get(id).unwrap().paint().fills[0]
            .brush
            .literal()
            .cloned()
            .expect("a literal fill")
    }

    fn near(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    /// Dragging the far end moves only that end, as one undo step.
    ///
    /// flip: removing `begin_gradient_drag`'s rung from `begin_select_drag` →
    /// fails at the ends assertion (the press moves the rect instead).
    #[test]
    fn dragging_a_linear_end_moves_only_that_end() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        assert!(app.edited_gradient().is_some(), "the handles are up");
        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(200.0, 50.0),
            Point::new(150.0, 80.0),
            Default::default(),
        );
        let (a, b) = paint::linear_ends(&fill(&app, id)).expect("linear");
        assert!(
            near(a, Point::new(0.0, 50.0)) && near(b, Point::new(150.0, 80.0)),
            "{a:?} {b:?}"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
    }

    /// An end snaps to the box's corner within 6 points; with Shift it holds to an
    /// eighth of a turn about the other end instead.
    ///
    /// flip: `snapped` returning `p` unchanged → fails at the snap assertion.
    #[test]
    fn an_end_snaps_to_the_box_and_shift_holds_eighths() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        drag(
            &ctx,
            &mut app,
            Point::new(200.0, 50.0),
            Point::new(197.0, 3.0),
            Default::default(),
        );
        let (_, b) = paint::linear_ends(&fill(&app, id)).expect("linear");
        assert!(
            near(b, Point::new(200.0, 0.0)),
            "snapped to the corner: {b:?}"
        );
        drag(
            &ctx,
            &mut app,
            Point::new(200.0, 0.0),
            Point::new(150.0, 58.0),
            egui::Modifiers::SHIFT,
        );
        let (a, b) = paint::linear_ends(&fill(&app, id)).expect("linear");
        assert!(
            (b.y - a.y).abs() < 1e-6,
            "level with the start: {a:?} {b:?}"
        );
    }

    /// A click on the bare line adds a stop there, sampled, and selects it; a
    /// right-click on its dot removes it and opens no menu.
    ///
    /// flip: `gradient_secondary` returning false → fails at the menu assertion.
    #[test]
    fn a_click_on_the_line_adds_a_stop_and_a_right_click_removes_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        click(
            &ctx,
            &mut app,
            Point::new(100.0, 50.0),
            egui::PointerButton::Primary,
        );
        let stops = paint::stops_of(&fill(&app, id));
        assert_eq!(stops.len(), 3, "{stops:?}");
        assert!((stops[1].0 - 0.5).abs() < 1e-6);
        assert_eq!(
            stops[1].1,
            paint::sample(&[stops[0], stops[2]], 0.5),
            "sampled"
        );
        assert_eq!(app.doc_now.picker.as_ref().unwrap().stop, 1, "and selected");

        click(
            &ctx,
            &mut app,
            Point::new(100.0, 50.0),
            egui::PointerButton::Secondary,
        );
        assert_eq!(paint::stops_of(&fill(&app, id)).len(), 2, "removed");
        assert!(
            app.context_menu.is_none(),
            "the dot kept the button from the menu"
        );
    }

    /// Removing a stop below the selected one keeps the same stop selected.
    /// flip: the removal clamping the old index (`stop.min(last)`) → fails at
    /// "the same stop".
    #[test]
    fn removing_a_stop_below_keeps_the_selected_one() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        let primary = egui::PointerButton::Primary;
        click(&ctx, &mut app, Point::new(100.0, 50.0), primary);
        click(&ctx, &mut app, Point::new(150.0, 50.0), primary);
        let stops = paint::stops_of(&fill(&app, id));
        assert_eq!(stops.len(), 4, "fixture: two stops added {stops:?}");
        assert_eq!(app.doc_now.picker.as_ref().unwrap().stop, 2, "fixture");
        let chosen = stops[2];
        click(
            &ctx,
            &mut app,
            Point::new(100.0, 50.0),
            egui::PointerButton::Secondary,
        );
        let stops = paint::stops_of(&fill(&app, id));
        assert_eq!(stops.len(), 3, "removed");
        let at = app.doc_now.picker.as_ref().unwrap().stop;
        assert_eq!(stops[at], chosen, "the same stop");
    }

    /// The box's corner handle does not arm while the gradient's are up: a drag
    /// from the corner leaves the size alone.
    ///
    /// flip: dropping the `edited_gradient` gate from `selection_handles` → fails
    /// at the size assertion.
    #[test]
    fn the_box_handles_step_aside() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        drag(
            &ctx,
            &mut app,
            Point::new(200.0, 100.0),
            Point::new(260.0, 140.0),
            Default::default(),
        );
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.kind().box_size(), Some(Size::new(200.0, 100.0)));
    }

    /// A radial's second handle sets only the second radius.
    #[test]
    fn a_radial_s_second_handle_sets_only_its_radius() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        let radial = paint::convert(&fill(&app, id), PaintKind::Radial, Size::new(200.0, 100.0));
        app.write_slot(id, PaintSlot::Fill(0), radial);
        frame(&ctx, &mut app, Vec::new(), Default::default());
        // Centre (100, 50), radius 50: the second axis ends at (100, 100).
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 100.0),
            Point::new(100.0, 80.0),
            Default::default(),
        );
        let (c, a, b) = paint::radial_axes(&fill(&app, id)).expect("radial");
        assert!(near(c, Point::new(100.0, 50.0)), "{c:?}");
        assert!((a - Vec2::new(50.0, 0.0)).hypot() < 1e-6, "{a:?}");
        assert!((b - Vec2::new(0.0, 30.0)).hypot() < 1e-6, "{b:?}");
    }

    /// With the pivot shown, a press on a radial's centre, where the hidden pivot
    /// marker also sits, moves the gradient and leaves the pivot alone.
    ///
    /// flip: dropping the `edited_gradient` gate from `on_pivot` → fails at the
    /// centre assertion.
    #[test]
    fn a_hidden_pivot_does_not_take_a_centre_s_press() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        app.show_pivot = true;
        let radial = paint::convert(&fill(&app, id), PaintKind::Radial, Size::new(200.0, 100.0));
        app.write_slot(id, PaintSlot::Fill(0), radial);
        frame(&ctx, &mut app, Vec::new(), Default::default());
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 50.0),
            Point::new(60.0, 30.0),
            Default::default(),
        );
        let (c, _, _) = paint::radial_axes(&fill(&app, id)).expect("radial");
        assert!(near(c, Point::new(60.0, 30.0)), "{c:?}");
        assert_eq!(
            app.session.doc.get(id).unwrap().pivot(),
            None,
            "the pivot stayed"
        );
    }

    /// Dragging a sweep's start round its ring turns where offset 0 begins.
    #[test]
    fn dragging_a_sweep_s_start_turns_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        let sweep = paint::convert(&fill(&app, id), PaintKind::Sweep, Size::new(200.0, 100.0));
        app.write_slot(id, PaintSlot::Fill(0), sweep);
        frame(&ctx, &mut app, Vec::new(), Default::default());
        // Centre (100, 50), start at three o'clock on a 50-point ring.
        drag(
            &ctx,
            &mut app,
            Point::new(150.0, 50.0),
            Point::new(100.0, 100.0),
            Default::default(),
        );
        let (_, deg) = paint::sweep_geom(&fill(&app, id)).expect("sweep");
        assert!((deg - 90.0).abs() < 1e-3, "straight down: {deg}");
    }

    /// **A handle dragged on a layer drawn wider than its paint box stores the end
    /// back on that box**: a rect bound to a width reading 200 in Light and 400 in
    /// Dark, in a Dark frame, its ramp stored across 200 and drawn across 400. The
    /// end dragged to 300 drawn is 150 stored.
    ///
    /// flip: `stored_on_box` returning `drawn` → fails at the stored end (300).
    #[test]
    fn a_handle_on_a_stretched_layer_stores_the_end_on_its_paint_box() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        let root = app.session.doc.first_page();
        let mut ids = IdSource::new(0x5A7);
        let board = ids.mint();
        let (light, dark) = (ids.mint_mode(), ids.mint_mode());
        let w = ids.mint_var();
        let mode = |id, name: &str| mastik_core::Mode {
            id,
            name: name.into(),
        };
        let mut doc = app.session.doc.clone();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: board,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(600.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::Reparent {
                id,
                new_parent: board,
                index: 0,
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(light, "Light"),
                index: 0,
                cells: vec![],
            },
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mode(dark, "Dark"),
                index: 1,
                cells: vec![],
            },
            Operation::AddVariable {
                var: mastik_core::Variable {
                    id: w,
                    name: "w".into(),
                    kind: mastik_core::VarKind::Number,
                    cells: [
                        (light, mastik_core::Cell::Number(200.0)),
                        (dark, mastik_core::Cell::Number(400.0)),
                    ]
                    .into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetModes {
                id: board,
                modes: vec![dark],
            },
        ]))
        .expect("a Dark frame and a width variable");
        doc.apply(&Transaction(mastik_core::build::bind_size_ops(
            &doc,
            id,
            [Some(w), None],
        )))
        .expect("the bound width");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(200.0, 50.0);
        app.session.camera.zoom = 1.0;
        app.session.selection.set_one(id);
        app.doc_now.picker = Some(Picker::new(id, PaintSlot::Fill(0), egui::pos2(0.0, 0.0)));
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new(), Default::default());
        }
        assert_eq!(
            app.session.resolved.world_bounds(id).map(|r| r.width()),
            Some(400.0),
            "fixture: drawn at Dark's 400"
        );
        drag(
            &ctx,
            &mut app,
            Point::new(400.0, 50.0),
            Point::new(300.0, 50.0),
            Default::default(),
        );
        let (a, b) = paint::linear_ends(&fill(&app, id)).expect("linear");
        assert!(
            near(a, Point::new(0.0, 50.0)) && near(b, Point::new(150.0, 50.0)),
            "the stored end: {a:?} {b:?}"
        );
    }

    /// Resizing the layer carries its gradient with the box.
    ///
    /// flip: dropping `keep_gradients` from `commit_inner` → fails at the ends.
    #[test]
    fn a_resize_carries_the_gradient() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        app.session.commit(Transaction(vec![Operation::SetGeometry {
            id,
            geometry: mastik_core::GeometryPatch::Size(Size::new(400.0, 50.0)),
        }]));
        let (a, b) = paint::linear_ends(&fill(&app, id)).expect("linear");
        assert!(
            near(a, Point::new(0.0, 25.0)) && near(b, Point::new(400.0, 25.0)),
            "{a:?} {b:?}"
        );
    }

    /// With a progressive background blur's popover open, its ramp's end snaps to
    /// the box's top-right corner, stored on the normalised box, as one undo step
    /// that leaves the rect where it was.
    ///
    /// flip: `gradient_marks` without its `ramp_marks` arm → fails at the ramp
    /// assertion (the press moves the rect instead).
    #[test]
    fn dragging_a_ramp_end_snaps_it_to_the_box() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        app.doc_now.picker = None;
        app.session.commit(Transaction(vec![Operation::SetEffects {
            id,
            effects: mastik_core::item::keyed_by_position([Effect::new(
                mastik_core::EffectKind::BackgroundBlur {
                    radius: 24.0,
                    ramp: Some(mastik_core::BlurRamp::down(0.0)),
                },
            )]),
        }]));
        app.popovers.effect_menu = Some((id, 0));
        frame(&ctx, &mut app, Vec::new(), Default::default());
        assert!(app.edited_ramp().is_some(), "the ramp's ends are up");
        assert!(app.gradient_handles_up(), "and the box steps aside");
        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 100.0),
            Point::new(197.0, 3.0),
            Default::default(),
        );
        let node = app.session.doc.get(id).unwrap();
        let ramp = *node.effects()[0].kind.ramp().expect("still progressive");
        assert!(
            near(ramp.from, Point::new(0.5, 0.0)) && near(ramp.to, Point::new(1.0, 0.0)),
            "the end on the box's top-right corner: {ramp:?}"
        );
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// The ramp's Start handle moves the start and leaves the end; with Shift
    /// the start is held to an eighth of a turn about the end.
    /// flip: `ramp_drag_effect` writing a Start drag to `to` → fails at "the
    /// start moved"; `fixed` taking the start for a Start drag → fails at "an
    /// eighth about the end".
    #[test]
    fn dragging_a_ramps_start_moves_only_the_start() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_ramp(&ctx);
        app.doc_now.picker = None;
        app.session.commit(Transaction(vec![Operation::SetEffects {
            id,
            effects: mastik_core::item::keyed_by_position([Effect::new(
                mastik_core::EffectKind::BackgroundBlur {
                    radius: 24.0,
                    ramp: Some(mastik_core::BlurRamp::down(0.0)),
                },
            )]),
        }]));
        app.popovers.effect_menu = Some((id, 0));
        frame(&ctx, &mut app, Vec::new(), Default::default());
        let ramp = |app: &MastikApp| {
            *app.session.doc.get(id).unwrap().effects()[0]
                .kind
                .ramp()
                .expect("still progressive")
        };
        let end = ramp(&app).to;
        drag(
            &ctx,
            &mut app,
            Point::new(100.0, 0.0),
            Point::new(3.0, 97.0),
            Default::default(),
        );
        let r = ramp(&app);
        assert!(near(r.from, Point::new(0.0, 1.0)), "the start moved: {r:?}");
        assert!(near(r.to, end), "the end stayed: {r:?}");
        // From (0, 100), Shift toward (150, 20): held to the 45° ray up from the
        // end at (100, 100), on the box's 200 × 100.
        drag(
            &ctx,
            &mut app,
            Point::new(0.0, 100.0),
            Point::new(150.0, 20.0),
            egui::Modifiers::SHIFT,
        );
        let r = ramp(&app);
        let (dx, dy) = ((r.from.x - r.to.x) * 200.0, (r.from.y - r.to.y) * 100.0);
        assert!(
            (dx.abs() - dy.abs()).abs() < 1e-6 && dx > 0.0 && dy < 0.0,
            "an eighth about the end: {r:?}"
        );
        assert!(near(r.to, end), "the end stayed under Shift: {r:?}");
    }

    /// The ramp fixture's rect, its picker closed, carrying a drop shadow at
    /// (10, 20) whose popover is open.
    fn app_with_a_shadow(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let (mut app, id) = app_with_a_ramp(ctx);
        app.doc_now.picker = None;
        app.session.commit(Transaction(vec![Operation::SetEffects {
            id,
            effects: mastik_core::item::keyed_by_position([Effect::new(
                mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
                    offset: Vec2::new(10.0, 20.0),
                    ..Default::default()
                }),
            )]),
        }]));
        app.popovers.effect_menu = Some((id, 0));
        frame(ctx, &mut app, Vec::new(), Default::default());
        (app, id)
    }

    fn offset(app: &MastikApp, id: NodeId) -> Vec2 {
        match &app.session.doc.get(id).unwrap().effects()[0].kind {
            mastik_core::EffectKind::DropShadow(s) => s.offset,
            other => panic!("a drop shadow: {other:?}"),
        }
    }

    /// At 25%, where the handle covers the offset it sets, a drag from 3 points
    /// off the handle moves the offset by the pointer's travel alone, as one undo
    /// step that leaves the rect where it was.
    ///
    /// flip: `offset_drag_effect` reading the pointer's place rather than its
    /// travel since the press → fails at the offset assertion (102 across, not 90).
    #[test]
    fn a_shadows_handle_moves_its_offset_by_the_pointers_travel() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_shadow(&ctx);
        app.session.camera.zoom = 0.25;
        frame(&ctx, &mut app, Vec::new(), Default::default());
        assert!(app.edited_shadow().is_some(), "the handle is up");
        assert!(app.gradient_handles_up(), "and the box steps aside");
        let depth = app.session.history.undo_depth();
        // The handle sits at (110, 70); 3 points right of it is 12 units at 25%.
        let press = Point::new(122.0, 70.0);
        drag(
            &ctx,
            &mut app,
            press,
            press + Vec2::new(80.0, 80.0),
            Default::default(),
        );
        assert_eq!(offset(&app, id), Vec2::new(90.0, 100.0));
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// A fractional offset keeps its fraction under a drag: the travel is
    /// added in whole units, so an axis the pointer did not move stays, and a
    /// drag brought back to its press changes nothing.
    ///
    /// flip: `offset_drag_effect` rounding the whole offset rather than the
    /// travel → fails at "y untouched".
    #[test]
    fn a_fractional_shadow_offset_moves_by_whole_units_of_travel() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_shadow(&ctx);
        app.session.commit(Transaction(vec![Operation::SetEffects {
            id,
            effects: mastik_core::item::keyed_by_position([Effect::new(
                mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
                    offset: Vec2::new(4.5, 0.5),
                    ..Default::default()
                }),
            )]),
        }]));
        frame(&ctx, &mut app, Vec::new(), Default::default());
        assert!(app.edited_shadow().is_some(), "fixture: the handle is up");
        // The box's centre is (100, 50), so the handle sits at (104.5, 50.5).
        let handle = Point::new(104.5, 50.5);
        drag(
            &ctx,
            &mut app,
            handle,
            handle + Vec2::new(20.0, 0.0),
            Default::default(),
        );
        assert_eq!(offset(&app, id), Vec2::new(24.5, 0.5), "y untouched");

        let depth = app.session.history.undo_depth();
        let handle = Point::new(124.5, 50.5);
        let primary = egui::PointerButton::Primary;
        let none = egui::Modifiers::default();
        let over = at(&app, handle);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(over)], none);
        let press = button(at(&app, handle), primary, true, none);
        frame(&ctx, &mut app, vec![press], none);
        for d in [10.0, 30.0, 10.0, 0.0] {
            let p = at(&app, handle + Vec2::new(d, 0.0));
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)], none);
        }
        let release = button(at(&app, handle), primary, false, none);
        frame(&ctx, &mut app, vec![release], none);
        frame(&ctx, &mut app, Vec::new(), none);
        assert_eq!(offset(&app, id), Vec2::new(24.5, 0.5), "back where it was");
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "a drag brought back makes no step"
        );
    }

    /// A drag carrying the offset past the inspector's range stops at it, so
    /// repeated drags never pile the offset up beyond what the field offers.
    ///
    /// flip: `offset_drag_effect` adding the travel unclamped → fails at "held to
    /// the range".
    #[test]
    fn a_shadow_offset_dragged_past_its_range_stops_at_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_shadow(&ctx);
        app.session.commit(Transaction(vec![Operation::SetEffects {
            id,
            effects: mastik_core::item::keyed_by_position([Effect::new(
                mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
                    offset: Vec2::new(9_995.0, 0.0),
                    ..Default::default()
                }),
            )]),
        }]));
        // The box's centre is (100, 50), so the handle sits at (10 095, 50).
        let handle = Point::new(10_095.0, 50.0);
        app.session.camera.center = handle;
        frame(&ctx, &mut app, Vec::new(), Default::default());
        assert!(app.edited_shadow().is_some(), "fixture: the handle is up");
        drag(
            &ctx,
            &mut app,
            handle,
            handle + Vec2::new(20.0, 0.0),
            Default::default(),
        );
        assert_eq!(
            offset(&app, id),
            Vec2::new(10_000.0, 0.0),
            "held to the range"
        );
    }

    /// While X is bound to a variable the handle is drawn but takes no press: the
    /// drag from it leaves the offset as stored.
    ///
    /// flip: `grab_at` without its `held` gate → fails at the offset assertion.
    #[test]
    fn a_bound_offset_handle_takes_no_press() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with_a_shadow(&ctx);
        let mut doc = app.session.doc.clone();
        let mut ids = IdSource::new(0x6B0);
        let (mode, var) = (ids.mint_mode(), ids.mint_var());
        doc.apply(&Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: mastik_core::Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: mastik_core::Variable {
                    id: var,
                    name: "x".into(),
                    kind: mastik_core::VarKind::Number,
                    cells: [(mode, mastik_core::Cell::Number(10.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("a variable");
        let item = doc.get(id).unwrap().effects()[0].id;
        let bind = mastik_core::build::bind_effect_ops(&doc, id, item, mastik_core::EFFECT_X, var);
        doc.apply(&Transaction(bind)).expect("the binding");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.popovers.effect_menu = Some((id, 0));
        frame(&ctx, &mut app, Vec::new(), Default::default());
        assert!(app.edited_shadow().is_some(), "the handle is drawn");
        let before = offset(&app, id);
        drag(
            &ctx,
            &mut app,
            Point::new(110.0, 70.0),
            Point::new(150.0, 90.0),
            Default::default(),
        );
        assert_eq!(offset(&app, id), before);
    }

    /// A selected 200 × 100 rect at the origin filled with a pattern of a 20 × 10
    /// rect at (300, 0), the picker open on that fill. Answers the app, the
    /// filled rect and the source.
    fn app_with_a_pattern(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x6AE);
        let root = ids.mint();
        let (rect, source) = (ids.mint(), ids.mint());
        let kind = |w, h| NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: rect,
                parent: root,
                index: 0,
                kind: kind(200.0, 100.0),
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::CreateNode {
                id: source,
                parent: root,
                index: 1,
                kind: kind(20.0, 10.0),
                transform: Some(Affine::translate((300.0, 0.0))),
                name: Some("Leaf".into()),
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: Brush::Pattern(mastik_core::pattern::PatternPaint::new(source)).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("the fixture");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(100.0, 50.0);
        app.session.camera.zoom = 1.0;
        app.session.selection.set_one(rect);
        app.doc_now.picker = Some(Picker::new(rect, PaintSlot::Fill(0), egui::pos2(0.0, 0.0)));
        for _ in 0..2 {
            frame(ctx, &mut app, Vec::new(), Default::default());
        }
        (app, rect, source)
    }

    fn pattern(app: &MastikApp, id: NodeId) -> mastik_core::pattern::PatternPaint {
        match fill(app, id) {
            Brush::Pattern(p) => p,
            other => panic!("a pattern: {other:?}"),
        }
    }

    /// The tile's far corner scales the pattern along the tile's diagonal and the
    /// origin slides it, each one undo step, the rect itself left where it was.
    ///
    /// flip: `edited_gradient` refusing a pattern → fails at "the handles are up".
    #[test]
    fn a_patterns_handles_scale_and_slide_it() {
        let ctx = crate::theme::test_context();
        let (mut app, id, _) = app_with_a_pattern(&ctx);
        assert!(app.edited_gradient().is_some(), "the handles are up");
        let depth = app.session.history.undo_depth();
        drag(
            &ctx,
            &mut app,
            Point::new(20.0, 10.0),
            Point::new(40.0, 20.0),
            Default::default(),
        );
        assert!(
            (pattern(&app, id).scale - 2.0).abs() < 1e-6,
            "{:?}",
            pattern(&app, id)
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        drag(
            &ctx,
            &mut app,
            Point::new(0.0, 0.0),
            Point::new(30.0, 25.0),
            Default::default(),
        );
        assert!(near(pattern(&app, id).origin, Point::new(30.0, 25.0)));
        let node = app.session.doc.get(id).unwrap();
        assert_eq!(node.transform(), Affine::IDENTITY, "the rect did not move");
    }

    /// *Pick a layer…* takes the layer clicked, refuses the filled layer itself
    /// with the reason in the status line, and Escape ends the wait before it
    /// closes the picker.
    ///
    /// flip: the Escape ladder without `cancel_pattern_pick` → fails at "the
    /// picker stays".
    #[test]
    fn picking_a_source_on_the_canvas() {
        let ctx = crate::theme::test_context();
        let (mut app, id, source) = app_with_a_pattern(&ctx);
        app.write_slot(id, PaintSlot::Fill(0), Brush::Solid(Color::BLACK));
        app.doc_now.picker.as_mut().unwrap().pattern_pick = true;
        app.pattern_pick_at(Point::new(50.0, 50.0));
        assert_eq!(
            app.session.status().text,
            mastik_core::pattern::Refusal::PartOf.message()
        );
        assert!(matches!(fill(&app, id), Brush::Solid(_)), "refused");
        app.pattern_pick_at(Point::new(305.0, 5.0));
        assert_eq!(pattern(&app, id).source, source);
        assert!(!app.pattern_picking(), "the wait ends");

        app.doc_now.picker.as_mut().unwrap().pattern_pick = true;
        app.escape(&ctx);
        assert!(!app.pattern_picking(), "the wait ends");
        assert!(app.doc_now.picker.is_some(), "the picker stays");
        app.escape(&ctx);
        assert!(app.doc_now.picker.is_none(), "the next press closes it");
    }

    /// In a frame holding the filled rect, a circle beside it is tiled itself,
    /// not the frame; the frame's empty part names the frame, refused as the
    /// rect's own; another frame's empty part tiles that frame whole.
    ///
    /// flip: `pattern_source_at` lifting the hit to the page's top layer →
    /// fails at "the circle, not its frame".
    #[test]
    fn a_pick_takes_the_shape_or_the_frame_under_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x6AF);
        let root = ids.mint();
        let [one, rect, circle, two, dot] = std::array::from_fn(|_| ids.mint());
        let board = |w, h| NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let shape = |id, parent, index, ellipse: bool, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index,
            kind: match ellipse {
                true => NodeKind::Ellipse {
                    size: Size::new(40.0, 40.0),
                    arc: Default::default(),
                },
                false => NodeKind::Rect {
                    size: Size::new(40.0, 40.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
            },
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: one,
                parent: root,
                index: 0,
                kind: board(200.0, 100.0),
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            shape(rect, one, 0, false, (10.0, 10.0)),
            shape(circle, one, 1, true, (100.0, 10.0)),
            Operation::CreateNode {
                id: two,
                parent: root,
                index: 1,
                kind: board(100.0, 100.0),
                transform: Some(Affine::translate((300.0, 0.0))),
                name: None,
            },
            shape(dot, two, 0, true, (10.0, 10.0)),
        ]))
        .expect("the fixture");
        app.session.adopt_document(doc, None);
        app.session.camera.center = Point::new(200.0, 50.0);
        app.session.camera.zoom = 1.0;
        app.session.selection.set_one(rect);
        app.doc_now.picker = Some(Picker::new(rect, PaintSlot::Fill(0), egui::pos2(0.0, 0.0)));
        for _ in 0..2 {
            frame(&ctx, &mut app, Vec::new(), Default::default());
        }
        assert!(app.session.doc.is_page(root), "the frames stand on a page");
        let at = |app: &MastikApp, x, y| app.pattern_source_at(Point::new(x, y));
        assert_eq!(
            at(&app, 120.0, 30.0),
            Some(Ok(circle)),
            "the circle, not its frame"
        );
        assert_eq!(
            at(&app, 180.0, 90.0),
            Some(Err(mastik_core::pattern::Refusal::PartOf)),
            "the rect's own frame"
        );
        assert_eq!(
            at(&app, 380.0, 90.0),
            Some(Ok(two)),
            "the other frame whole"
        );
        assert_eq!(
            at(&app, 30.0, 30.0),
            Some(Err(mastik_core::pattern::Refusal::PartOf))
        );
    }

    /// Deleting a source says how many fills it leaves without one.
    #[test]
    fn deleting_a_source_says_what_lost_it() {
        let ctx = crate::theme::test_context();
        let (mut app, _, source) = app_with_a_pattern(&ctx);
        app.session.selection.set_one(source);
        app.delete_selection();
        assert_eq!(
            app.session.status().text,
            "Deleted “Leaf” — 1 pattern fill lost its source · Ctrl+Z to undo"
        );
    }
}
