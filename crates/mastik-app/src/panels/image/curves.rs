//! The image card's Curves tab: the master tone curve for R, G and B together
//! and each channel's own, drawn over the picture's histogram.
//!
//! The master curve's ends and midtone are the Levels amounts the Adjustments
//! tab shows as rows (black point, white point, midpoint, fade, dim), so both
//! controls write the same numbers. A channel's are its own `ImageAdjust::levels`,
//! which only this tab shows. The input strip under the graph slides the picked
//! curve's black point, midtone and white point across only; the output strip at
//! its left slides fade and dim up and down only. Inner points are
//! `ImageAdjust::curve` (the master's) or `ImageAdjust::curves` (a channel's),
//! stored between that curve's ends.

use crate::app::MastikApp;
use crate::panels::paint::{self, PaintSlot};
use crate::theme::{self, color, icon};
use crate::ui::{self, Prefix, Scrub, menu_action};
use eframe::egui;
use mastik_core::{
    Adjustment, Brush, CURVE_POINTS, CurvePoints, ImageAdjust, ImageId, ImageRef, Levels, NodeId,
};
use mastik_render::HISTOGRAM_BINS;
use std::sync::Arc;

/// Which curve the tab edits, picked on the channel strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Channel {
    /// The master curve, with the Adjustments tab's Levels ends.
    #[default]
    Master,
    /// Red's (0), green's (1) or blue's (2) own curve and Levels, run after the
    /// master.
    Own(usize),
}

impl Channel {
    /// The strip's order.
    const ALL: [Channel; 4] = [
        Channel::Master,
        Channel::Own(0),
        Channel::Own(1),
        Channel::Own(2),
    ];

    fn label(self) -> &'static str {
        match self {
            Channel::Master => "RGB",
            Channel::Own(0) => "Red",
            Channel::Own(1) => "Green",
            Channel::Own(_) => "Blue",
        }
    }

    /// The footer's words: what it resets.
    fn reset_label(self) -> &'static str {
        match self {
            Channel::Master => "Reset curve",
            Channel::Own(0) => "Reset red",
            Channel::Own(1) => "Reset green",
            Channel::Own(_) => "Reset blue",
        }
    }

    /// The curve's and the histogram's ink.
    fn ink(self) -> egui::Color32 {
        match self {
            Channel::Master => theme::text::strong(),
            Channel::Own(0) => color::channel_red(),
            Channel::Own(1) => color::channel_green(),
            Channel::Own(_) => color::channel_blue(),
        }
    }

    /// Which of `mastik_render::tone_histograms`' four this draws over.
    fn histogram(self) -> usize {
        match self {
            Channel::Master => 0,
            Channel::Own(c) => c + 1,
        }
    }

    fn points(self, a: &ImageAdjust) -> &CurvePoints {
        match self {
            Channel::Master => &a.curve,
            Channel::Own(c) => &a.curves[c],
        }
    }

    fn points_mut(self, a: &mut ImageAdjust) -> &mut CurvePoints {
        match self {
            Channel::Master => &mut a.curve,
            Channel::Own(c) => &mut a.curves[c],
        }
    }

    /// This curve's Levels: the master's five amounts, or the channel's own.
    fn levels(self, a: &ImageAdjust) -> Levels {
        match self {
            Channel::Master => a.master_levels(),
            Channel::Own(c) => a.levels[c],
        }
    }

    /// `a` with this curve's Levels replaced by `l`.
    fn set_levels(self, a: &mut ImageAdjust, l: Levels) {
        match self {
            Channel::Master => a.set_master_levels(l),
            Channel::Own(c) => a.levels[c] = l,
        }
    }

    /// Where the curve's two ends sit on the graph.
    fn ends(self, a: &ImageAdjust) -> ([f32; 2], [f32; 2]) {
        self.levels(a).ends()
    }

    /// A stored inner point as the graph shows it.
    fn shown(self, a: &ImageAdjust, p: [f32; 2]) -> [f32; 2] {
        self.levels(a).shown(p)
    }

    /// A point on the graph as an inner point stores it.
    fn stored(self, a: &ImageAdjust, p: [f32; 2]) -> [f32; 2] {
        self.levels(a).stored(p)
    }

    /// The curve the graph draws, at input `x`.
    fn at(self, a: &ImageAdjust, x: f32) -> f32 {
        self.levels(a).at(self.points(a), x)
    }

    /// `a` with this curve straight again: its ends, midtone and points at rest.
    fn straightened(self, a: &ImageAdjust) -> ImageAdjust {
        let mut out = *a;
        self.set_levels(&mut out, Levels::NEUTRAL);
        *self.points_mut(&mut out) = CurvePoints::EMPTY;
        out
    }

    /// The tooltip of end or midtone `h` on a strip, `out` for the output
    /// strip's: the master's are its Adjustments rows' hints.
    fn strip_tip(self, h: Handle, out: bool) -> String {
        let Channel::Own(_) = self else {
            let k = match (h, out) {
                (Handle::White, false) => Adjustment::WhitePoint,
                (Handle::Mid, _) => Adjustment::Midpoint,
                (Handle::White, true) => Adjustment::Dim,
                (_, true) => Adjustment::Fade,
                _ => Adjustment::BlackPoint,
            };
            return k.hint().to_string();
        };
        let name = self.label().to_lowercase();
        match (h, out) {
            (Handle::White, false) => format!("Turn the lightest tones full {name}"),
            (Handle::Mid, _) => format!("Brighten or darken {name} in the middle tones"),
            (Handle::White, true) => format!("Hold {name} down in the lightest tones"),
            (_, true) => format!("Lift {name} in the darkest tones"),
            _ => format!("Take {name} out of the darkest tones"),
        }
    }

    /// Whether this curve is no longer straight: the strip's dot.
    fn bent(self, a: &ImageAdjust) -> bool {
        self.straightened(a) != *a
    }
}

/// One thing on the graph or a strip a pointer can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    /// The curve's black end: black point across, fade up.
    Black,
    /// The curve's white end: white point across, dim down.
    White,
    /// The curve's midtone, on the input strip only: midpoint across.
    Mid,
    /// An inner point, by its index in the edited curve.
    Inner(usize),
}

/// The held handle as kept between frames: an inner point also by its stored
/// input and the curve's length, since an undo that brings a point back before it
/// shifts every index after.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    handle: Handle,
    x: f32,
    len: usize,
}

impl Held {
    fn of(handle: Handle, a: &ImageAdjust, ch: Channel) -> Self {
        let pts = ch.points(a);
        let x = match handle {
            Handle::Inner(i) => pts.as_slice().get(i).map_or(f32::NAN, |p| p[0]),
            _ => f32::NAN,
        };
        Self {
            handle,
            x,
            len: pts.len(),
        }
    }

    /// The handle on `a`: the point holding the same input, else the same index
    /// while the curve keeps its length (a live edit moving the held point
    /// itself), else nothing.
    fn on(self, a: &ImageAdjust, ch: Channel) -> Option<Handle> {
        let Handle::Inner(i) = self.handle else {
            return Some(self.handle);
        };
        let pts = ch.points(a).as_slice();
        pts.iter()
            .position(|p| p[0] == self.x)
            .or((pts.len() == self.len).then_some(i))
            .map(Handle::Inner)
    }
}

/// A drag on the graph or a strip: the handle held, and the adjustment it
/// started from, holding the point the press added when it began on the curve.
#[derive(Clone, Copy)]
struct Drag {
    handle: Handle,
    base: ImageAdjust,
}

/// What the graph's and the strips' presses leave for the rest of the frame: the
/// drag under way, the handle held, the curve drawn, and the one the held handle
/// is filed against.
struct Gesture {
    drag: Option<Drag>,
    pick: Option<Handle>,
    live: ImageAdjust,
    landed: ImageAdjust,
}

/// The graph's inset from its ground, so an end's square at a corner is drawn whole.
const GRAPH_PAD: f32 = 5.0;
/// An end's square, a side.
const END_SIDE: f32 = 7.0;
/// The input strip's ramp, black to white under the graph's input axis.
const RAMP_H: f32 = 6.0;
/// An input triangle's base, across.
const TRI_W: f32 = 9.0;
/// An input triangle's height; its tip touches the ramp's bottom edge.
const TRI_H: f32 = 7.0;
/// The input strip: the ramp, a pixel of air, a triangle and its edge's overhang.
const STRIP_H: f32 = RAMP_H + 1.0 + TRI_H + 1.0;
/// How far past the graph's edge a dragged inner point goes before it is removed.
const OFF_GRAPH: f32 = 16.0;
/// The least input gap a handle keeps from its neighbours, so points stay in
/// order and the ends never meet under a drag.
const MIN_GAP: f32 = 0.01;
/// The smallest the graph is drawn, however short the Settings tab.
const GRAPH_MIN_H: f32 = 80.0;
/// What the graph's tooltip says, on every handle and on the curve.
const GRAPH_TIP: &str = "Click to add a point, drag it off to remove it";

/// `[input, output]` in `0..=1` → a point in `plot`, black at the bottom left.
fn to_screen(plot: egui::Rect, p: [f32; 2]) -> egui::Pos2 {
    egui::pos2(
        plot.left() + p[0] * plot.width(),
        plot.bottom() - p[1] * plot.height(),
    )
}

/// A point in `plot` → `[input, output]`, unclamped.
fn from_screen(plot: egui::Rect, pos: egui::Pos2) -> [f32; 2] {
    [
        (pos.x - plot.left()) / plot.width().max(1.0),
        (plot.bottom() - pos.y) / plot.height().max(1.0),
    ]
}

/// Where `h` sits on `ch`'s graph, or [`None`] for an inner point that is gone.
/// The midtone sits on the curve at its input.
fn position(a: &ImageAdjust, ch: Channel, h: Handle) -> Option<[f32; 2]> {
    let (black, white) = ch.ends(a);
    match h {
        Handle::Black => Some(black),
        Handle::White => Some(white),
        Handle::Mid => {
            let x = ch.levels(a).midpoint_input();
            Some([x, ch.at(a, x)])
        }
        Handle::Inner(i) => ch.points(a).as_slice().get(i).map(|p| ch.shown(a, *p)),
    }
}

/// Every handle on `ch`'s graph, inner points before the ends so a point lying
/// on an end is the one taken. The midtone is the input strip's alone.
fn handles(a: &ImageAdjust, ch: Channel) -> impl Iterator<Item = (Handle, [f32; 2])> + '_ {
    (0..ch.points(a).len())
        .map(Handle::Inner)
        .chain([Handle::Black, Handle::White])
        .filter_map(move |h| position(a, ch, h).map(|p| (h, p)))
}

/// The handle nearest `pos` within [`ui::HANDLE_HIT_R`].
fn hit(a: &ImageAdjust, ch: Channel, plot: egui::Rect, pos: egui::Pos2) -> Option<Handle> {
    handles(a, ch)
        .map(|(h, p)| (h, to_screen(plot, p).distance(pos)))
        .filter(|(_, d)| *d <= ui::HANDLE_HIT_R)
        .min_by(|x, y| x.1.total_cmp(&y.1))
        .map(|(h, _)| h)
}

/// The triangle on the input strip nearest `x` across (black, midtone or white),
/// within [`ui::HANDLE_HIT_R`]: the strip has one row, so only the distance
/// across counts.
fn strip_hit(a: &ImageAdjust, ch: Channel, plot: egui::Rect, x: f32) -> Option<Handle> {
    [Handle::Black, Handle::Mid, Handle::White]
        .into_iter()
        .filter_map(|h| position(a, ch, h).map(|p| (h, p)))
        .map(|(h, p)| (h, (to_screen(plot, p).x - x).abs()))
        .filter(|(_, d)| *d <= ui::HANDLE_HIT_R)
        .min_by(|p, q| p.1.total_cmp(&q.1))
        .map(|(h, _)| h)
}

/// The triangle on the output strip nearest `y` up and down (black's fade or
/// white's dim), within [`ui::HANDLE_HIT_R`].
fn out_hit(a: &ImageAdjust, ch: Channel, plot: egui::Rect, y: f32) -> Option<Handle> {
    let (black, white) = ch.ends(a);
    [(Handle::Black, black), (Handle::White, white)]
        .into_iter()
        .map(|(h, p)| (h, (to_screen(plot, p).y - y).abs()))
        .filter(|(_, d)| *d <= ui::HANDLE_HIT_R)
        .min_by(|p, q| p.1.total_cmp(&q.1))
        .map(|(h, _)| h)
}

/// `base` with `h` slid to input `x` on the input strip: across only, so the
/// black end keeps its fade and the white end its dim.
fn slid(base: &ImageAdjust, ch: Channel, h: Handle, x: f32) -> ImageAdjust {
    let y = position(base, ch, h).map_or(0.0, |p| p[1]);
    moved(base, ch, h, [x, y], false)
}

/// `base` with end `h` slid to output `y` on the output strip: up and down only,
/// so the ends keep their inputs.
fn out_slid(base: &ImageAdjust, ch: Channel, h: Handle, y: f32) -> ImageAdjust {
    let x = position(base, ch, h).map_or(0.0, |p| p[0]);
    moved(base, ch, h, [x, y], false)
}

/// `a` with a point added on `ch`'s curve at input `x`, and its index, or
/// [`None`] when the curve is full or `x` is not clear of both ends and every
/// point. The point lands where the curve already is, so adding one changes
/// nothing until it is moved.
fn added(a: &ImageAdjust, ch: Channel, x: f32) -> Option<(ImageAdjust, usize)> {
    let ([x0, _], [x1, _]) = ch.ends(a);
    let pts = ch.points(a);
    if pts.len() >= CURVE_POINTS || x <= x0 + MIN_GAP || x >= x1 - MIN_GAP {
        return None;
    }
    if pts
        .as_slice()
        .iter()
        .any(|p| (ch.shown(a, *p)[0] - x).abs() < MIN_GAP)
    {
        return None;
    }
    let mut out = *a;
    let p = ch.stored(a, [x, ch.at(a, x)]);
    let i = ch.points_mut(&mut out).insert(p)?;
    Some((out, i))
}

/// `base` with `h` moved to `to` on `ch`'s graph, held between its neighbours,
/// or with the inner point removed when `off` says it was dragged off the graph.
/// The ends keep their outputs apart, so fade never passes dim's white.
fn moved(base: &ImageAdjust, ch: Channel, h: Handle, to: [f32; 2], off: bool) -> ImageAdjust {
    let mut a = *base;
    let mut l = ch.levels(base);
    let ([bx, by], [wx, wy]) = l.ends();
    let clamp = |v: f32, lo: f32, hi: f32| if lo <= hi { v.clamp(lo, hi) } else { lo };
    match h {
        Handle::Black => {
            l.black_point = clamp(to[0], 0.0, wx - MIN_GAP).max(0.0);
            l.fade = clamp(to[1], 0.0, wy - MIN_GAP).max(0.0);
            ch.set_levels(&mut a, l);
        }
        Handle::White => {
            l.white_point = 1.0 - clamp(to[0], bx + MIN_GAP, 1.0).min(1.0);
            l.dim = 1.0 - clamp(to[1], by + MIN_GAP, 1.0).min(1.0);
            ch.set_levels(&mut a, l);
        }
        Handle::Mid => {
            l.midpoint = l.midpoint_at(to[0]);
            ch.set_levels(&mut a, l);
        }
        Handle::Inner(i) => {
            if off {
                ch.points_mut(&mut a).remove(i);
                return a;
            }
            let ([lx, ly], [rx, ry]) = ch.ends(base);
            let pts = ch.points(base).as_slice();
            let left = i
                .checked_sub(1)
                .and_then(|j| pts.get(j))
                .map_or(lx, |p| ch.shown(base, *p)[0]);
            let right = pts.get(i + 1).map_or(rx, |p| ch.shown(base, *p)[0]);
            let Some(here) = pts.get(i).map(|p| ch.shown(base, *p)[0]) else {
                return a;
            };
            // Crowded between its neighbours, a point keeps its input and still
            // moves up and down.
            let x = if right - left <= 2.0 * MIN_GAP {
                here
            } else {
                to[0].clamp(left + MIN_GAP, right - MIN_GAP)
            };
            let y = to[1].clamp(ly.min(ry), ly.max(ry));
            let p = ch.stored(base, [x, y]);
            ch.points_mut(&mut a).set(i, p);
        }
    }
    // A move that would put the points out of order, or onto an end, is no move:
    // the model refuses such a curve rather than draw it.
    let pts = ch.points(&a).as_slice();
    let ordered =
        pts.iter().all(|p| p[0] > 0.0 && p[0] < 1.0) && pts.windows(2).all(|w| w[0][0] < w[1][0]);
    if ordered { a } else { *base }
}

/// Why the In (`axis` 0) or Out (1) field is dimmed for `pick`, or `None` when
/// it takes a value.
fn field_reason(pick: Option<Handle>, axis: usize) -> Option<&'static str> {
    match (pick, axis) {
        (None, _) => Some("Pick a point on the curve to set it"),
        (Some(Handle::Mid), 1) => Some("The midtone is where the tones come out half way"),
        _ => None,
    }
}

/// `base` with the held `h`, now at `at`, given `percent` on `axis` from its In
/// or Out field.
fn typed(
    base: &ImageAdjust,
    ch: Channel,
    h: Handle,
    mut at: [f32; 2],
    axis: usize,
    percent: f64,
) -> ImageAdjust {
    at[axis] = (percent / 100.0) as f32;
    moved(base, ch, h, at, false)
}

impl MastikApp {
    /// The Curves tab's body: the channel strip, the graph between the output
    /// strip and the input strip, the held handle's In and Out, and the reset.
    /// `body_h` is the height above the reset row, the same as the Adjustments
    /// tab's scrolled body, so the card keeps one height.
    pub(super) fn image_curves_tab(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        img: &ImageRef,
        body_h: f32,
    ) {
        let ctx = ui.ctx().clone();
        let pick_id = egui::Id::unique(("image-curve-pick", id));
        let drag_id = egui::Id::unique(("image-curve-drag", id));
        let channel_id = egui::Id::unique(("image-curve-channel", id));
        let a = img.adjust;
        // Live only while the button is down or just let go: a drag cut off by
        // leaving the mode never saw its release, and would hold the grabbing hand.
        let held = ctx.input(|i| i.pointer.primary_down() || i.pointer.primary_released());
        let mut drag = ctx
            .data(|d| d.get_temp::<Option<Drag>>(drag_id))
            .flatten()
            .filter(|_| held);
        let picked = ctx
            .data(|d| d.get_temp::<usize>(channel_id))
            .unwrap_or(0)
            .min(Channel::ALL.len() - 1);
        let mut ch = Channel::ALL[picked];
        let mut pick = ctx
            .data(|d| d.get_temp::<Option<Held>>(pick_id))
            .flatten()
            .and_then(|h| h.on(&a, ch))
            .filter(|h| position(&a, ch, *h).is_some());
        // The curve this frame leaves, which the held point is filed against.
        let landed = a;
        let inner = ui.available_width();
        let gap = ui.spacing().item_spacing.y;

        // The channel strip: a dot on each curve that is no longer straight.
        let bent = Channel::ALL.map(|c| c.bent(&a));
        if let Some(i) = ui::segmented(
            ui,
            inner,
            ui::SEGMENT_CELL_H,
            Channel::ALL.len(),
            picked,
            |p, i, rect, on| {
                ui::segment_label_marked(p, rect, Channel::ALL[i].label(), on, bent[i])
            },
        ) && i != picked
        {
            ctx.data_mut(|d| d.insert_temp(channel_id, i));
            ch = Channel::ALL[i];
            pick = None;
            drag = None;
        }
        // The output strip at the graph's left; the graph keeps the rest, square
        // while the card is tall enough.
        let graph_w = inner - STRIP_H - ui::CARD_COL_GAP;
        let graph_h = (body_h - 3.0 * gap - STRIP_H - 2.0 * ui::CONTROL_H)
            .min(graph_w)
            .max(GRAPH_MIN_H);
        let (out_strip, rect) = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let (o, _) =
                    ui.allocate_exact_size(egui::vec2(STRIP_H, graph_h), egui::Sense::hover());
                let (g, _) =
                    ui.allocate_exact_size(egui::vec2(graph_w, graph_h), egui::Sense::hover());
                (o, g)
            })
            .inner;
        let (strip, _) = ui.allocate_exact_size(egui::vec2(inner, STRIP_H), egui::Sense::hover());
        // The strips hold the picked curve's Levels: the master's or the channel's.
        let strip_sense = egui::Sense::click_and_drag();
        let resp = ui.interact(
            rect,
            egui::Id::unique(("image-curve-graph", id)),
            egui::Sense::click_and_drag(),
        );
        let out_resp = ui.interact(
            out_strip,
            egui::Id::unique(("image-curve-out", id)),
            strip_sense,
        );
        let strip_resp = ui.interact(strip, egui::Id::unique(("image-curve-in", id)), strip_sense);
        let plot = rect.shrink(GRAPH_PAD);

        let mut g = Gesture {
            drag,
            pick,
            live: a,
            landed,
        };
        self.graph_input(ui, &resp, rect, plot, a, ch, &mut g, id, slot, brush);
        // The input strip: a press on a triangle holds that end and slides it
        // across; a click takes it, so In and Out follow it.
        self.strip_input(
            &strip_resp,
            a,
            |p| strip_hit(&a, ch, plot, p.x),
            |base, h, p| slid(base, ch, h, from_screen(plot, p)[0]),
            &mut g,
            id,
            slot,
            brush,
        );
        // The output strip, the input strip's twin up and down: fade and dim.
        self.strip_input(
            &out_resp,
            a,
            |p| out_hit(&a, ch, plot, p.y),
            |base, h, p| out_slid(base, ch, h, from_screen(plot, p)[1]),
            &mut g,
            id,
            slot,
            brush,
        );
        let Gesture {
            drag,
            mut pick,
            live,
            mut landed,
        } = g;
        let on_strip = strip_resp
            .hover_pos()
            .and_then(|p| strip_hit(&live, ch, plot, p.x));
        let on_out = out_resp
            .hover_pos()
            .and_then(|p| out_hit(&live, ch, plot, p.y));
        if (drag.is_some() && strip_resp.dragged()) || (drag.is_none() && on_strip.is_some()) {
            // Across only, as a gradient's stop slides on its bar.
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        } else if (drag.is_some() && out_resp.dragged()) || (drag.is_none() && on_out.is_some()) {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
        } else {
            let over = resp
                .hover_pos()
                .is_some_and(|p| hit(&live, ch, plot, p).is_some());
            ui::handle_cursor(&ctx, drag.is_some(), over);
        }
        let histograms = self.image_histograms(&ctx, &img.id);
        paint_graph(
            ui,
            rect,
            plot,
            &live,
            ch,
            pick,
            histograms.as_deref().map(|h| &h[ch.histogram()]),
        );
        paint_strip(ui, strip, plot, &live, ch, pick);
        paint_out_strip(ui, out_strip, plot, &live, ch, pick);
        resp.on_hover_text(GRAPH_TIP);
        if let Some(h) = on_strip {
            strip_resp.on_hover_text(ch.strip_tip(h, false));
        }
        if let Some(h) = on_out {
            out_resp.on_hover_text(ch.strip_tip(h, true));
        }

        // The held handle's In and Out, so arrows step it and a typed value lands
        // exactly. Dimmed with the reason when nothing is held.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let half = (inner - ui::CARD_COL_GAP) / 2.0;
            let at = pick.and_then(|h| position(&live, ch, h));
            for (axis, word) in [(0, "In"), (1, "Out")] {
                let reason = field_reason(pick, axis);
                let blank = at.is_none();
                let mut v = at.map_or(0.0, |p| f64::from(p[axis]) * 100.0);
                let why = reason.unwrap_or_default();
                let field = ui::disable_unless_why(ui, reason.is_none(), why, |ui| {
                    ui::value_field(
                        ui,
                        egui::vec2(half, ui::CONTROL_H),
                        Prefix::Text(word),
                        &mut v,
                        Scrub::whole(0.25).range(0.0..=100.0),
                        |d| {
                            d.custom_formatter(move |n, r| match blank {
                                true => "–".into(),
                                false => ui::number(0)(n, r),
                            })
                        },
                    )
                })
                .inner;
                if let (None, Some(h), Some(to)) = (reason, pick, at) {
                    let next = typed(&a, ch, h, to, axis, v);
                    landed = next;
                    self.valve_slot(
                        &field,
                        id,
                        slot,
                        paint::map_image(brush, |r| r.adjust = next),
                    );
                }
            }
        });
        let used = ui::CONTROL_H + gap + graph_h + gap + STRIP_H + gap + ui::CONTROL_H;
        if body_h > used {
            ui.add_space(body_h - used);
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let name = ch.label().to_lowercase();
            if menu_action(
                ui,
                ch.bent(&a),
                icon::ARROW_COUNTER_CLOCKWISE,
                ch.reset_label(),
                &|on| match (on, ch) {
                    (true, Channel::Master) => "Put the curve back to a straight line".into(),
                    (false, Channel::Master) => "The curve is already a straight line".into(),
                    (true, _) => format!("Put {name}'s curve back to a straight line"),
                    (false, _) => format!("{}'s curve is already a straight line", ch.label()),
                },
            ) {
                self.write_slot(
                    id,
                    slot,
                    paint::map_image(brush, |r| r.adjust = ch.straightened(&a)),
                );
                pick = None;
            }
        });
        let held = pick.map(|h| Held::of(h, &landed, ch));
        ctx.data_mut(|d| {
            d.insert_temp(drag_id, drag);
            d.insert_temp(pick_id, held);
        });
    }

    /// The graph's presses, starting from the frame's adjustment `a`: a press that
    /// moves holds the handle it began on, or adds a point there and carries it; a
    /// double-click on a point removes it; a click takes a handle or adds a point
    /// where the curve is.
    #[allow(clippy::too_many_arguments)]
    fn graph_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        plot: egui::Rect,
        a: ImageAdjust,
        ch: Channel,
        g: &mut Gesture,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
    ) {
        let ctx = &resp.ctx;
        // A press that moves holds what it began on, or adds a point there.
        if resp.drag_started() {
            let origin = ctx
                .input(|i| i.pointer.press_origin())
                .or(resp.interact_pointer_pos());
            g.drag = origin.and_then(|o| match hit(&a, ch, plot, o) {
                Some(handle) => Some(Drag { handle, base: a }),
                None => added(&a, ch, from_screen(plot, o)[0]).map(|(base, i)| Drag {
                    handle: Handle::Inner(i),
                    base,
                }),
            });
            g.pick = g.drag.map(|d| d.handle);
        }
        if let Some(d) = g.drag
            && (resp.dragged() || resp.drag_stopped())
        {
            if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                let off = !rect.expand(OFF_GRAPH).contains(pos);
                g.live = moved(&d.base, ch, d.handle, from_screen(plot, pos), off);
                if off && matches!(d.handle, Handle::Inner(_)) {
                    g.pick = None;
                }
            }
            g.landed = g.live;
            let live = g.live;
            self.valve_slot(resp, id, slot, paint::map_image(brush, |r| r.adjust = live));
            if resp.drag_stopped() {
                g.drag = None;
            }
        }
        // A double-click on a point removes it; a click takes a handle or adds a
        // point where the curve is.
        let pressed_at = resp.interact_pointer_pos();
        if ui::double_clicked(ui, resp) {
            if let Some(Handle::Inner(i)) = pressed_at.and_then(|p| hit(&a, ch, plot, p)) {
                let mut next = a;
                ch.points_mut(&mut next).remove(i);
                self.write_slot(id, slot, paint::map_image(brush, |r| r.adjust = next));
                g.landed = next;
                g.pick = None;
            }
        } else if resp.clicked()
            && let Some(p) = pressed_at
        {
            match hit(&a, ch, plot, p) {
                Some(h) => g.pick = Some(h),
                None => {
                    if let Some((next, i)) = added(&a, ch, from_screen(plot, p)[0]) {
                        self.write_slot(id, slot, paint::map_image(brush, |r| r.adjust = next));
                        g.landed = next;
                        g.pick = Some(Handle::Inner(i));
                    }
                }
            }
        }
    }

    /// One Levels strip's presses — the input strip's, or its twin the output
    /// strip's — starting from the frame's adjustment `a`: a press on a triangle
    /// (`find` names the one under a point) holds that end and `slide`s it with the
    /// pointer, and a click takes it, so In and Out follow it.
    #[allow(clippy::too_many_arguments)]
    fn strip_input(
        &mut self,
        sr: &egui::Response,
        a: ImageAdjust,
        find: impl Fn(egui::Pos2) -> Option<Handle>,
        slide: impl Fn(&ImageAdjust, Handle, egui::Pos2) -> ImageAdjust,
        g: &mut Gesture,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
    ) {
        let ctx = &sr.ctx;
        if sr.drag_started() {
            let origin = ctx
                .input(|i| i.pointer.press_origin())
                .or(sr.interact_pointer_pos());
            g.drag = origin
                .and_then(&find)
                .map(|handle| Drag { handle, base: a });
            if let Some(d) = g.drag {
                g.pick = Some(d.handle);
            }
        }
        if let Some(d) = g.drag
            && (sr.dragged() || sr.drag_stopped())
        {
            if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                g.live = slide(&d.base, d.handle, pos);
            }
            g.landed = g.live;
            let live = g.live;
            self.valve_slot(sr, id, slot, paint::map_image(brush, |r| r.adjust = live));
            if sr.drag_stopped() {
                g.drag = None;
            }
        }
        if sr.clicked()
            && let Some(h) = sr.interact_pointer_pos().and_then(&find)
        {
            g.pick = Some(h);
        }
    }

    /// Picture `id`'s histograms (luminance, red, green, blue), counted once per
    /// picture and kept in the context, or [`None`] while it has no pixels.
    fn image_histograms(&self, ctx: &egui::Context, id: &ImageId) -> Option<Arc<Histograms>> {
        let key = egui::Id::unique(("image-histogram", &id.0));
        if let Some(h) = ctx.data(|d| d.get_temp::<Arc<Histograms>>(key)) {
            return Some(h);
        }
        let data = self.canvas.images().get(id)?;
        let h = Arc::new(mastik_render::tone_histograms(data));
        ctx.data_mut(|d| d.insert_temp(key, h.clone()));
        Some(h)
    }
}

/// `mastik_render::tone_histograms`' four counts.
type Histograms = [[u32; HISTOGRAM_BINS]; 4];

/// `h`'s fill, as [`ui::handle_fill`] gives it.
fn handle_fill(pick: Option<Handle>, h: Handle) -> egui::Color32 {
    ui::handle_fill(pick == Some(h))
}

/// The midtone triangle's fill at rest: grey, as Levels draws it, between the
/// black end's and the white end's grounds.
fn mid_fill(pick: Option<Handle>) -> egui::Color32 {
    match pick == Some(Handle::Mid) {
        true => color::accent_400(),
        false => theme::text::muted(),
    }
}

/// A triangle with its tip at `tip`, its base `TRI_H` away along `toward`.
fn triangle(p: &egui::Painter, tip: egui::Pos2, toward: egui::Vec2, fill: egui::Color32) {
    let across = egui::vec2(-toward.y, toward.x) * (TRI_W / 2.0);
    let base = tip + toward * TRI_H;
    p.add(egui::Shape::convex_polygon(
        vec![tip, base + across, base - across],
        fill,
        ui::handle_edge(),
    ));
}

/// What a strip's ramp runs to from black: white on the master, the channel's
/// own ink on a channel.
fn ramp_top(ch: Channel) -> egui::Color32 {
    match ch {
        Channel::Master => egui::Color32::WHITE,
        Channel::Own(_) => ch.ink(),
    }
}

/// The output strip, the input strip turned a quarter: a ramp up the graph's
/// output axis, and right of it a triangle pointing left at each end's output,
/// fade's and dim's.
fn paint_out_strip(
    ui: &egui::Ui,
    strip: egui::Rect,
    plot: egui::Rect,
    a: &ImageAdjust,
    ch: Channel,
    pick: Option<Handle>,
) {
    let p = ui.painter_at(strip.expand2(egui::vec2(0.0, 1.0)));
    let ramp = egui::Rect::from_min_max(
        egui::pos2(strip.left(), plot.top()),
        egui::pos2(strip.left() + RAMP_H, plot.bottom()),
    );
    ui::paint_ramp_up(
        &p,
        ramp,
        &[(0.0, egui::Color32::BLACK), (1.0, ramp_top(ch))],
    );
    ui::mask_corners(&p, ramp, 2.0, color::card());
    let (black, white) = ch.ends(a);
    for (h, end) in [(Handle::Black, black), (Handle::White, white)] {
        let tip = egui::pos2(ramp.right() + 1.0, to_screen(plot, end).y);
        triangle(&p, tip, egui::vec2(1.0, 0.0), handle_fill(pick, h));
    }
}

/// The input strip: a ramp spanning the graph's input axis (black to white, or
/// to the channel's ink), and under it a triangle pointing up at each end's
/// input, drawn as the graph draws that end, and a grey one at the midtone's.
fn paint_strip(
    ui: &egui::Ui,
    strip: egui::Rect,
    plot: egui::Rect,
    a: &ImageAdjust,
    ch: Channel,
    pick: Option<Handle>,
) {
    // A triangle at either end reaches past the plot to within half a pixel of
    // the strip's side, and its edge a little further.
    let p = ui.painter_at(strip.expand2(egui::vec2(1.0, 0.0)));
    let ramp = egui::Rect::from_min_max(
        egui::pos2(plot.left(), strip.top()),
        egui::pos2(plot.right(), strip.top() + RAMP_H),
    );
    ui::paint_ramp(
        &p,
        ramp,
        &[(0.0, egui::Color32::BLACK), (1.0, ramp_top(ch))],
    );
    ui::mask_corners(&p, ramp, 2.0, color::card());
    let (black, white) = ch.ends(a);
    let mid = [ch.levels(a).midpoint_input(), 0.0];
    for (at, fill) in [
        (black, handle_fill(pick, Handle::Black)),
        (mid, mid_fill(pick)),
        (white, handle_fill(pick, Handle::White)),
    ] {
        let tip = egui::pos2(to_screen(plot, at).x, ramp.bottom() + 1.0);
        triangle(&p, tip, egui::vec2(0.0, 1.0), fill);
    }
}

/// The graph: its ground, the histogram, quarter lines, the straight line dashed
/// behind the curve, on a channel the other channels' bent curves faintly, the
/// curve in `ch`'s ink and every handle, the held one in the accent.
fn paint_graph(
    ui: &egui::Ui,
    rect: egui::Rect,
    plot: egui::Rect,
    a: &ImageAdjust,
    ch: Channel,
    pick: Option<Handle>,
    histogram: Option<&[u32; HISTOGRAM_BINS]>,
) {
    let p = ui.painter_at(rect);
    p.rect_filled(rect, egui::CornerRadius::same(ui::BUTTON_R), color::field());
    if let Some(bins) = histogram {
        // Square-root heights, so a picture's few darkest pixels still show
        // beside a sky that fills half the frame.
        let top = bins.iter().copied().max().unwrap_or(0).max(1) as f32;
        let ink = match ch {
            Channel::Master => theme::text::faint().gamma_multiply(0.5),
            Channel::Own(_) => ch.ink().gamma_multiply(0.3),
        };
        let w = plot.width() / HISTOGRAM_BINS as f32;
        for (i, n) in bins.iter().enumerate() {
            let h = plot.height() * (*n as f32 / top).sqrt();
            if h > 0.0 {
                let x = plot.left() + i as f32 * w;
                p.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x, plot.bottom() - h),
                        egui::pos2(x + w, plot.bottom()),
                    ),
                    0.0,
                    ink,
                );
            }
        }
    }
    let rule = egui::Stroke::new(1.0, color::divider());
    for q in [0.25, 0.5, 0.75] {
        p.line_segment([to_screen(plot, [q, 0.0]), to_screen(plot, [q, 1.0])], rule);
        p.line_segment([to_screen(plot, [0.0, q]), to_screen(plot, [1.0, q])], rule);
    }
    p.extend(egui::Shape::dashed_line(
        &[to_screen(plot, [0.0, 0.0]), to_screen(plot, [1.0, 1.0])],
        egui::Stroke::new(1.0, theme::text::faint()),
        3.0,
        3.0,
    ));
    let steps = (plot.width() / 2.0).max(2.0) as usize;
    let line = |c: Channel| -> Vec<egui::Pos2> {
        (0..=steps)
            .map(|i| {
                let x = i as f32 / steps as f32;
                to_screen(plot, [x, c.at(a, x)])
            })
            .collect()
    };
    if ch != Channel::Master {
        for other in Channel::ALL {
            if other != ch && other != Channel::Master && other.bent(a) {
                p.add(egui::Shape::line(
                    line(other),
                    egui::Stroke::new(1.0, other.ink().gamma_multiply(0.45)),
                ));
            }
        }
    }
    p.add(egui::Shape::line(
        line(ch),
        egui::Stroke::new(1.5, ch.ink()),
    ));
    for (h, at) in handles(a, ch) {
        let c = to_screen(plot, at);
        let fill = handle_fill(pick, h);
        let edge = ui::handle_edge();
        match h {
            Handle::Inner(_) => {
                p.circle(c, ui::HANDLE_R, fill, edge);
            }
            // `handles` never answers the midtone: it lives on the input strip.
            Handle::Black | Handle::White | Handle::Mid => {
                let sq = egui::Rect::from_center_size(c, egui::vec2(END_SIDE, END_SIDE));
                p.rect(
                    sq,
                    egui::CornerRadius::same(1),
                    fill,
                    edge,
                    egui::StrokeKind::Middle,
                );
            }
        }
    }
}

#[cfg(test)]
mod card_tests {
    //! The image card's three tabs, driven through `inspector_ui`.
    use super::*;
    use crate::panels::ImageCard;
    use mastik_core::kurbo::Size;
    use mastik_core::{NodeKind, Operation, Transaction};

    pub(super) fn frame(
        app: &mut MastikApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 1600.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui.set_max_width(280.0);
            app.inspector_ui(ui)
        })
    }

    /// A rect filled with a picture, selected and in image editing.
    pub(super) fn editing(ctx: &egui::Context) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xC2);
        let root = ids.mint();
        let rect = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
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
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(ImageId("a-photo".into())).into(),
                    visible: true,
                }]),
            },
        ]))
        .unwrap();
        // A picture with pixels, so Settings shows its whole asset section and
        // Curves its histogram.
        let photo = ImageId("a-photo".into());
        doc.apply(&Transaction(vec![Operation::AddImage {
            id: photo.clone(),
            entry: mastik_core::ImageEntry {
                source: mastik_core::ImageSource::Embedded(vec![0u8; 16].into()),
                format: mastik_core::ImageFormat::Png,
                width: 4,
                height: 3,
            },
        }]))
        .unwrap();
        let ramp: Vec<u8> = (0..12u8)
            .flat_map(|i| [i * 20, i * 20, i * 20, 255])
            .collect();
        app.canvas.images_mut().adopt(
            &photo,
            mastik_core::peniko::ImageData {
                data: mastik_core::peniko::Blob::new(Arc::new(ramp)),
                format: mastik_core::peniko::ImageFormat::Rgba8,
                alpha_type: mastik_core::peniko::ImageAlphaType::Alpha,
                width: 4,
                height: 3,
            },
        );
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        app.tool = crate::tools::Tool::ImageEdit;
        assert_eq!(app.edited_image(), Some((rect, 0)), "fixture: editing");
        (app, rect)
    }

    /// The card's height after a few frames on `tab`.
    fn card_h(app: &mut MastikApp, ctx: &egui::Context, rect: NodeId, tab: ImageCard) -> f32 {
        app.image_tab = tab;
        for _ in 0..4 {
            frame(app, ctx, Vec::new());
        }
        ctx.memory(|m| m.area_rect(egui::Id::unique(("image-edit", rect))))
            .expect("the card is open")
            .height()
    }

    /// Every tab is the Settings tab's height, folds shut or open, so switching
    /// tabs never resizes the card and the open folds scroll instead.
    ///
    /// flip: the Adjustments tab's scroll area without `min_scrolled_height` and
    /// shrinking in height (either alone holds it) → fails at "every fold shut".
    #[test]
    fn every_tab_keeps_the_settings_tabs_height() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let settings = card_h(&mut app, &ctx, rect, ImageCard::Settings);
        assert!(
            ctx.data(|d| d.get_temp::<f32>(egui::Id::unique(("image-card-body-h", false))))
                .is_some(),
            "the Settings tab's body is measured where it is drawn, not guessed"
        );
        let body = ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique(("image-card-body-h", false))))
            .unwrap_or_default();
        assert!(
            (body - crate::panels::image::IMAGE_BODY_FALLBACK_H).abs() < 0.5,
            "the fallback a card opened on another tab keeps is the Settings body, {body}: \
             a popup can shrink but never grow back"
        );
        let first = card_h(&mut app, &ctx, rect, ImageCard::Adjustments);
        assert!(
            (first - settings).abs() < 0.5,
            "Adjustments, Colour and Looks folded: {first} against Settings' {settings}"
        );
        for section in mastik_core::AdjustSection::ALL {
            app.collapsed_panels
                .insert(crate::panels::image_fold_key(section));
        }
        let shut = card_h(&mut app, &ctx, rect, ImageCard::Adjustments);
        assert!(
            (shut - settings).abs() < 0.5,
            "Adjustments, every fold shut: {shut} against Settings' {settings}"
        );
        for key in crate::panels::IMAGE_FOLDED {
            app.collapsed_panels.remove(&key);
        }
        let open = card_h(&mut app, &ctx, rect, ImageCard::Adjustments);
        assert!(
            (open - settings).abs() < 0.5,
            "Adjustments, every fold open: {open} against Settings' {settings}"
        );
        let curves = card_h(&mut app, &ctx, rect, ImageCard::Curves);
        assert!(
            (curves - settings).abs() < 0.5,
            "Curves: {curves} against Settings' {settings}"
        );
    }

    /// A click on the graph's empty middle adds a point on the curve, written to
    /// the picture's fill as one step.
    ///
    /// flip: `added` answering `None` → fails at "one point added".
    #[test]
    fn a_click_on_the_graph_adds_a_point() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let graph = graph_rect(&mut app, &ctx, rect);
        let at = graph.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        frame(&mut app, &ctx, vec![button(true)]);
        frame(&mut app, &ctx, vec![button(false)]);
        frame(&mut app, &ctx, Vec::new());
        let fill = &app.session.doc.get(rect).unwrap().paint().fills;
        let adjust = fill
            .iter()
            .find_map(|f| paint::image_of(f.brush.drawn()).map(|r| r.adjust))
            .expect("still a picture");
        assert_eq!(adjust.curve.len(), 1, "one point added");
        let [x, _] = adjust.curve_shown(adjust.curve.as_slice()[0]);
        assert!((x - 0.5).abs() < 0.02, "where the click was: {x}");
    }

    /// On a channel, a click on the graph adds a point to that channel's own
    /// curve and leaves the master's alone; its strips draw their own five
    /// triangles, as the master's do.
    ///
    /// flip: `added` called with `Channel::Master` in the click arm → fails at
    /// "red's own curve".
    #[test]
    fn a_click_on_a_channel_adds_to_its_own_curve() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("image-curve-channel", rect)), 1usize));
        let graph = graph_rect(&mut app, &ctx, rect);
        let out = frame(&mut app, &ctx, Vec::new());
        let triangles = out
            .shapes
            .iter()
            .filter(|c| matches!(&c.shape, egui::Shape::Path(p) if p.points.len() == 3))
            .count();
        assert_eq!(triangles, 5, "a channel has its own Levels strips");
        let at = graph.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        frame(&mut app, &ctx, vec![button(true)]);
        frame(&mut app, &ctx, vec![button(false)]);
        frame(&mut app, &ctx, Vec::new());
        let a = adjust_of(&app, rect);
        assert_eq!(a.curves[0].len(), 1, "red's own curve");
        assert!(a.curve.is_empty(), "the master is untouched");
    }

    /// The Balance fold, opened, draws the tone strip and its three rows.
    #[test]
    fn the_balance_fold_draws_its_tones_and_rows() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        app.collapsed_panels.remove(&crate::panels::image_fold_key(
            mastik_core::AdjustSection::Balance,
        ));
        for section in [
            mastik_core::AdjustSection::Light,
            mastik_core::AdjustSection::Colour,
        ] {
            app.collapsed_panels
                .insert(crate::panels::image_fold_key(section));
        }
        card_h(&mut app, &ctx, rect, ImageCard::Adjustments);
        let out = frame(&mut app, &ctx, Vec::new());
        let mut words = Vec::new();
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                words.push(t.galley.text().to_owned());
            }
        }
        for want in [
            "Balance",
            "Midtones",
            "Cyan · Red",
            "Magenta · Green",
            "Yellow · Blue",
        ] {
            assert!(words.iter().any(|w| w == want), "{want} drawn: {words:?}");
        }
    }

    /// The graph's rect in `out`, found by shape (the card fades in, scaling its
    /// fills): the one rect inside the card's width at least the graph's least
    /// size each way.
    fn find_graph(out: &egui::FullOutput) -> egui::Rect {
        let inner = ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD);
        out.shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Rect(r)
                    if r.rect.width() < inner - 0.5
                        && r.rect.width() >= GRAPH_MIN_H
                        && r.rect.height() >= GRAPH_MIN_H =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("the graph is drawn")
    }

    /// The graph's rect on the Curves tab.
    fn graph_rect(app: &mut MastikApp, ctx: &egui::Context, rect: NodeId) -> egui::Rect {
        card_h(app, ctx, rect, ImageCard::Curves);
        let out = frame(app, ctx, Vec::new());
        find_graph(&out)
    }

    /// The picture's adjustments as the document holds them.
    fn adjust_of(app: &MastikApp, rect: NodeId) -> ImageAdjust {
        let fill = &app.session.doc.get(rect).unwrap().paint().fills;
        fill.iter()
            .find_map(|f| paint::image_of(f.brush.drawn()).map(|r| r.adjust))
            .expect("still a picture")
    }

    /// Press at `from`, move through `path` a frame at a time, release at its end.
    fn drag(app: &mut MastikApp, ctx: &egui::Context, from: egui::Pos2, path: &[egui::Pos2]) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(app, ctx, vec![egui::Event::PointerMoved(from)]);
        frame(app, ctx, vec![button(from, true)]);
        for p in path {
            frame(app, ctx, vec![egui::Event::PointerMoved(*p)]);
        }
        let end = *path.last().unwrap_or(&from);
        frame(app, ctx, vec![button(end, false)]);
        frame(app, ctx, Vec::new());
    }

    /// A drag left behind with no button down (one cut off by leaving the mode)
    /// does not hold the grabbing hand. flip: `image_curves_tab` reading the
    /// stored drag whatever the button → fails at "no grabbing hand".
    #[test]
    fn a_stale_drag_does_not_hold_the_hand() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let graph = graph_rect(&mut app, &ctx, rect);
        let stale = Some(Drag {
            handle: Handle::Black,
            base: ImageAdjust::default(),
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("image-curve-drag", rect)), stale));
        // The pointer far from the graph, so only a held drag would grab.
        let away = graph.right_bottom() + egui::vec2(0.0, 300.0);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(away)]);
        let out = frame(&mut app, &ctx, Vec::new());
        assert_ne!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::Grabbing,
            "no grabbing hand"
        );
    }

    /// A press on the graph's empty middle that drags adds a point there and
    /// carries it, all as one undo step. flip: the drag's `None =>` arm answering
    /// no drag → fails at "one point".
    #[test]
    fn a_drag_on_empty_graph_adds_and_carries_a_point_in_one_step() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let graph = graph_rect(&mut app, &ctx, rect);
        let depth = app.session.history.undo_depth();
        let at = graph.center();
        let up = |dy: f32| at - egui::vec2(0.0, dy);
        drag(&mut app, &ctx, at, &[up(10.0), up(20.0), up(30.0)]);
        let a = adjust_of(&app, rect);
        assert_eq!(a.curve.len(), 1, "one point");
        let [x, y] = a.curve_shown(a.curve.as_slice()[0]);
        assert!(
            y > ImageAdjust::NEUTRAL.curve_at(x) + 0.05,
            "carried up: {x}, {y}"
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// A point added by a drag between two others stays held through the drag
    /// and after it lands: the card reads the previewed curve, which holds it.
    /// flip: `Held::on` finding no inner point → fails at "held mid-drag".
    #[test]
    fn an_added_and_dragged_point_stays_held() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let graph = graph_rect(&mut app, &ctx, rect);
        let at = |f: f32| egui::pos2(graph.left() + graph.width() * f, graph.center().y);
        for f in [0.2, 0.8] {
            drag(&mut app, &ctx, at(f), &[at(f) + egui::vec2(0.0, 4.0)]);
        }
        assert_eq!(adjust_of(&app, rect).curve.len(), 2, "fixture: two points");
        let mid = at(0.5);
        let held = |app: &MastikApp| {
            let a = adjust_of(app, rect);
            ctx.data(|d| d.get_temp::<Option<Held>>(egui::Id::unique(("image-curve-pick", rect))))
                .flatten()
                .map(|h| (h, a.curve.len()))
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(mid)]);
        frame(&mut app, &ctx, vec![button(mid, true)]);
        for dy in [10.0, 20.0, 30.0] {
            frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(mid - egui::vec2(0.0, dy))],
            );
            let (h, _) = held(&app).expect("held mid-drag");
            assert_eq!(h.handle, Handle::Inner(1), "held mid-drag");
        }
        frame(
            &mut app,
            &ctx,
            vec![button(mid - egui::vec2(0.0, 30.0), false)],
        );
        frame(&mut app, &ctx, Vec::new());
        let a = adjust_of(&app, rect);
        assert_eq!(a.curve.len(), 3, "fixture: added");
        let held = ctx
            .data(|d| d.get_temp::<Option<Held>>(egui::Id::unique(("image-curve-pick", rect))))
            .flatten();
        assert_eq!(
            held.and_then(|h| h.on(&a, Channel::Master)),
            Some(Handle::Inner(1)),
            "held after"
        );
    }

    /// A point dragged well off the graph goes, as one step. flip: `off` measured
    /// against a reach four times `OFF_GRAPH` → fails at "removed".
    #[test]
    fn a_point_dragged_off_the_graph_goes() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let graph = graph_rect(&mut app, &ctx, rect);
        let at = graph.center();
        drag(&mut app, &ctx, at, &[at + egui::vec2(0.0, 6.0)]);
        assert_eq!(adjust_of(&app, rect).curve.len(), 1, "the fixture: a point");
        let depth = app.session.history.undo_depth();
        let below = egui::pos2(at.x, graph.bottom() + OFF_GRAPH + 40.0);
        let shown = adjust_of(&app, rect).curve_shown(adjust_of(&app, rect).curve.as_slice()[0]);
        let from = super::to_screen(graph.shrink(GRAPH_PAD), shown);
        drag(&mut app, &ctx, from, &[from + egui::vec2(0.0, 20.0), below]);
        assert_eq!(adjust_of(&app, rect).curve.len(), 0, "removed");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// The graph stays square with the input strip under it, and a diagonal drag
    /// on the strip's black triangle writes black point alone, as one step: the
    /// master's on RGB, red's own on Red, each leaving the other's alone.
    ///
    /// flip: the strip's drag calling `moved` with the pointer's whole position
    /// instead of `slid` → fails at "fade untouched"; the strip's drag calling
    /// `slid` with `Channel::Master` → fails at "red's black point" (Red).
    #[test]
    fn dragging_the_black_triangle_writes_black_point_only() {
        for picked in [0usize, 1] {
            black_triangle_drag(picked);
        }
    }

    fn black_triangle_drag(picked: usize) {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("image-curve-channel", rect)), picked));
        card_h(&mut app, &ctx, rect, ImageCard::Curves);
        let out = frame(&mut app, &ctx, Vec::new());
        let inner = ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD);
        let graph = find_graph(&out);
        assert!(
            (graph.height() - graph.width()).abs() < 0.5,
            "the strips did not take the graph's square: {} against {}",
            graph.height(),
            graph.width()
        );
        // Found by shape: the triangles are the only three-cornered paths, and
        // the input strip's are the ones under the graph.
        let black = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Path(path) if path.points.len() == 3 => {
                    Some(egui::Rect::from_points(&path.points))
                }
                _ => None,
            })
            .filter(|t| t.top() > graph.bottom())
            .min_by(|p, q| p.center().x.total_cmp(&q.center().x))
            .expect("the triangles are drawn");
        assert!(
            black.top() > graph.bottom()
                && (black.center().x - (graph.left() + GRAPH_PAD)).abs() < 1.0,
            "fixture: the black triangle under the graph's left end, {black:?}"
        );
        let at = black.center();
        let to = at + egui::vec2(inner * 0.2, -30.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let steps_before = app.session.history.undo_depth();
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        frame(&mut app, &ctx, vec![button(at, true)]);
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(at + (to - at) * 0.5)],
        );
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
        frame(&mut app, &ctx, vec![button(to, false)]);
        frame(&mut app, &ctx, Vec::new());
        let fill = &app.session.doc.get(rect).unwrap().paint().fills;
        let adjust = fill
            .iter()
            .find_map(|f| paint::image_of(f.brush.drawn()).map(|r| r.adjust))
            .expect("still a picture");
        let plot_w = graph.width() - 2.0 * GRAPH_PAD;
        let want = (to.x - (graph.left() + GRAPH_PAD)) / plot_w;
        let (moved, other) = match picked {
            0 => (adjust.master_levels(), adjust.levels[0]),
            _ => (adjust.levels[0], adjust.master_levels()),
        };
        assert!(
            (moved.black_point - want).abs() < 0.02,
            "{}'s black point where the drag ended: {} against {want}",
            ["the master", "red"][picked],
            moved.black_point
        );
        assert_eq!(moved.fade, 0.0, "fade untouched");
        assert!(
            other.is_neutral(),
            "the other curve's Levels untouched: {other:?}"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            steps_before + 1,
            "the drag is one step"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(200.0, 100.0))
    }

    /// Dragging the black end writes black point and fade, and the white end
    /// white point and dim, the numbers the Adjustments rows show.
    /// flip: `moved` writing `a.white_point = x` for the white end → fails at
    /// "white point 20".
    #[test]
    fn dragging_an_end_writes_its_rows() {
        let m = Channel::Master;
        let a = moved(&ImageAdjust::NEUTRAL, m, Handle::Black, [0.14, 0.3], false);
        assert!((a.black_point - 0.14).abs() < 1e-6 && (a.fade - 0.3).abs() < 1e-6);
        let a = moved(&ImageAdjust::NEUTRAL, m, Handle::White, [0.8, 0.5], false);
        assert!(
            (a.white_point - 0.2).abs() < 1e-6,
            "white point 20, got {}",
            a.white_point
        );
        assert!((a.dim - 0.5).abs() < 1e-6, "dim 50, got {}", a.dim);
        assert_eq!(a.fade, 0.0, "the white end leaves fade alone");
    }

    /// The input strip slides an end across only: the black end keeps its fade
    /// and the white end its dim, and a slide stops short of the other end. The
    /// output strip slides an end up and down only.
    /// flip: `slid` passing output 0 → fails at "fade kept".
    #[test]
    fn sliding_an_end_moves_it_across_only() {
        let a = ImageAdjust {
            fade: 0.3,
            white_point: 0.2,
            dim: 0.1,
            ..ImageAdjust::NEUTRAL
        };
        let b = slid(&a, Channel::Master, Handle::Black, 0.25);
        assert!((b.black_point - 0.25).abs() < 1e-6, "{}", b.black_point);
        assert!((b.fade - 0.3).abs() < 1e-6, "fade kept, got {}", b.fade);
        let w = slid(&a, Channel::Master, Handle::White, 0.6);
        assert!((w.white_point - 0.4).abs() < 1e-6, "{}", w.white_point);
        assert!((w.dim - 0.1).abs() < 1e-6, "dim kept, got {}", w.dim);
        let far = slid(&a, Channel::Master, Handle::Black, 0.95);
        assert!(
            far.black_point <= 0.8 - MIN_GAP + 1e-6,
            "{}",
            far.black_point
        );
        let up = out_slid(&a, Channel::Master, Handle::Black, 0.5);
        assert!(
            (up.fade - 0.5).abs() < 1e-6 && up.black_point == 0.0,
            "{up:?}"
        );
        let down = out_slid(&a, Channel::Master, Handle::White, 0.6);
        assert!((down.dim - 0.4).abs() < 1e-6, "dim 40, got {}", down.dim);
        assert!((down.white_point - 0.2).abs() < 1e-6, "input kept");
        let past = out_slid(&a, Channel::Master, Handle::Black, 0.95);
        assert!(
            past.fade <= 0.9 - MIN_GAP + 1e-6,
            "fade stops under dim's white"
        );
    }

    /// A press on the input strip takes the triangle nearest across within
    /// reach, whatever its height (the midtone's at rest half way between the
    /// ends), and none far from all three; the output strip's, nearest up and down.
    #[test]
    fn a_strip_press_takes_the_nearest_end_across() {
        let a = ImageAdjust {
            black_point: 0.1,
            fade: 0.5,
            white_point: 0.3,
            ..ImageAdjust::NEUTRAL
        };
        let x = |v| to_screen(plot(), [v, 0.0]).x;
        assert_eq!(
            strip_hit(&a, Channel::Master, plot(), x(0.1) + 3.0),
            Some(Handle::Black)
        );
        assert_eq!(
            strip_hit(&a, Channel::Master, plot(), x(0.7) - 3.0),
            Some(Handle::White)
        );
        assert_eq!(
            strip_hit(&a, Channel::Master, plot(), x(0.4)),
            Some(Handle::Mid)
        );
        assert_eq!(strip_hit(&a, Channel::Master, plot(), x(0.25)), None);
        let y = |v| to_screen(plot(), [0.0, v]).y;
        assert_eq!(
            out_hit(&a, Channel::Master, plot(), y(0.5) + 2.0),
            Some(Handle::Black)
        );
        assert_eq!(
            out_hit(&a, Channel::Master, plot(), y(1.0)),
            Some(Handle::White)
        );
        assert_eq!(out_hit(&a, Channel::Master, plot(), y(0.75)), None);
    }

    /// Sliding the midtone writes midpoint alone, the triangle lands where it
    /// was let go, and it never reaches an end.
    #[test]
    fn sliding_the_midtone_writes_midpoint() {
        let a = ImageAdjust::NEUTRAL;
        let b = slid(&a, Channel::Master, Handle::Mid, 0.3);
        assert!(
            b.midpoint > 0.0,
            "left of half way brightens: {}",
            b.midpoint
        );
        assert!(
            (b.midpoint_input() - 0.3).abs() < 1e-3,
            "{}",
            b.midpoint_input()
        );
        assert_eq!(ImageAdjust { midpoint: 0.0, ..b }, a, "nothing else moved");
        let far = slid(&a, Channel::Master, Handle::Mid, 0.0);
        assert!(far.midpoint_input() > 0.0, "short of the black end");
    }

    /// A channel's curve has ends of its own, not the master's, adds and moves
    /// its points on its own axes, and leaves the master curve alone; its reset
    /// takes its points and its Levels and nothing else.
    ///
    /// flip: `Channel::levels` answering the master's for a channel → fails at
    /// "red's own black end".
    #[test]
    fn a_channel_edits_its_own_points() {
        let red = Channel::Own(0);
        let a = ImageAdjust {
            black_point: 0.2,
            ..ImageAdjust::NEUTRAL
        };
        assert_eq!(
            position(&a, red, Handle::Black),
            Some([0.0, 0.0]),
            "red's own black end, not the master's"
        );
        assert_eq!(
            hit(&a, red, plot(), to_screen(plot(), [0.0, 0.0])),
            Some(Handle::Black)
        );
        let (b, i) = added(&a, red, 0.5).expect("room");
        assert_eq!(b.curves[0].as_slice(), &[[0.5, 0.5]], "on its own axes");
        assert!(b.curve.is_empty() && b.curves[1].is_empty(), "alone");
        let c = moved(&b, red, Handle::Inner(i), [0.4, 0.8], false);
        assert_eq!(c.curves[0].as_slice(), &[[0.4, 0.8]]);
        let d = moved(&c, red, Handle::White, [0.8, 0.9], false);
        assert!(
            (d.levels[0].white_point - 0.2).abs() < 1e-6,
            "red's white point"
        );
        assert!((d.levels[0].dim - 0.1).abs() < 1e-6, "red's dim");
        assert_eq!(
            d.master_levels(),
            a.master_levels(),
            "the master's Levels stay"
        );
        assert!(red.bent(&d) && !Channel::Own(1).bent(&d));
        assert_eq!(
            red.straightened(&d),
            a,
            "its reset takes its points and Levels only"
        );
    }

    /// An end is held short of the other end, so a drag never crosses them.
    #[test]
    fn an_end_stops_short_of_the_other() {
        let a = ImageAdjust {
            white_point: 0.5,
            ..ImageAdjust::NEUTRAL
        };
        let moved = moved(&a, Channel::Master, Handle::Black, [0.9, 0.0], false);
        assert!(
            moved.black_point <= 0.5 - MIN_GAP + 1e-6,
            "the black end passed the white end: {}",
            moved.black_point
        );
    }

    /// A click on the curve adds a point where the curve already is, so the
    /// picture does not change until the point is moved; a full curve adds none.
    #[test]
    fn a_click_adds_a_point_on_the_curve() {
        let a = ImageAdjust {
            fade: 0.2,
            ..ImageAdjust::NEUTRAL
        };
        let m = Channel::Master;
        let (b, i) = added(&a, m, 0.5).expect("room on the curve");
        assert_eq!(i, 0);
        let [x, y] = b.curve_shown(b.curve.as_slice()[0]);
        assert!((x - 0.5).abs() < 1e-6 && (y - a.curve_at(0.5)).abs() < 1e-6);
        for t in [0.1, 0.3, 0.7, 0.9] {
            assert!(
                (b.curve_at(t) - a.curve_at(t)).abs() < 1e-5,
                "adding a point bent the curve at {t}"
            );
        }
        let mut full = a;
        for k in 0..CURVE_POINTS {
            full.curve.insert([0.1 + 0.1 * k as f32, 0.5]);
        }
        assert!(added(&full, m, 0.95).is_none(), "the curve holds eight");
        assert!(added(&a, m, 0.0).is_none(), "nothing is added on an end");
    }

    /// An inner point moves between its neighbours, and dragged off the graph it
    /// goes. flip: `moved` ignoring `off` → fails at "dragged off, it goes".
    #[test]
    fn an_inner_point_stays_between_its_neighbours() {
        let mut a = ImageAdjust::NEUTRAL;
        a.curve.insert([0.3, 0.3]);
        a.curve.insert([0.6, 0.6]);
        let m = Channel::Master;
        let b = moved(&a, m, Handle::Inner(0), [0.9, 0.5], false);
        let x = b.curve_shown(b.curve.as_slice()[0])[0];
        assert!(
            x <= 0.6 - MIN_GAP + 1e-6,
            "the point passed its neighbour: {x}"
        );
        assert!(b.pipeline().is_some(), "and the curve still draws");
        let gone = moved(&a, m, Handle::Inner(0), [0.3, 2.0], true);
        assert_eq!(gone.curve.len(), 1, "dragged off, it goes");
    }

    /// The In and Out fields are dimmed with their reasons when nothing is held
    /// and on the midtone's Out, and a typed In lands the held point there; the
    /// white end's Out is dim's.
    /// flip: `field_reason` without the midtone's arm → fails at "the midtone's Out".
    #[test]
    fn the_in_and_out_fields_say_why_and_land_a_typed_value() {
        assert!(field_reason(None, 0).is_some() && field_reason(None, 1).is_some());
        assert!(
            field_reason(Some(Handle::Mid), 1).is_some(),
            "the midtone's Out"
        );
        assert_eq!(
            field_reason(Some(Handle::White), 1),
            None,
            "white's Out is dim"
        );
        assert_eq!(field_reason(Some(Handle::Mid), 0), None);
        assert_eq!(field_reason(Some(Handle::Inner(0)), 1), None);
        let m = Channel::Master;
        let white = position(&ImageAdjust::NEUTRAL, m, Handle::White).unwrap();
        let dimmed = typed(&ImageAdjust::NEUTRAL, m, Handle::White, white, 1, 80.0);
        assert!(
            (dimmed.dim - 0.2).abs() < 1e-6,
            "Out 80 is dim 20: {}",
            dimmed.dim
        );
        let mut a = ImageAdjust::NEUTRAL;
        a.curve.insert([0.5, 0.5]);
        let at = position(&a, m, Handle::Inner(0)).expect("held");
        let b = typed(&a, m, Handle::Inner(0), at, 0, 30.0);
        let [x, _] = b.curve_shown(b.curve.as_slice()[0]);
        assert!((x - 0.30).abs() < 1e-6, "In 30 lands at 0.30: {x}");
    }

    /// The held point follows its own input when an undo brings a point back
    /// before it, rather than staying on its old index. flip: `Held::on` keeping
    /// the index → fails at "the same point".
    #[test]
    fn the_held_point_survives_a_point_coming_back_before_it() {
        let mut both = ImageAdjust::NEUTRAL;
        both.curve.insert([0.3, 0.3]);
        both.curve.insert([0.7, 0.7]);
        let mut one = ImageAdjust::NEUTRAL;
        one.curve.insert([0.7, 0.7]);
        let m = Channel::Master;
        let held = Held::of(Handle::Inner(0), &one, m);
        assert_eq!(held.on(&both, m), Some(Handle::Inner(1)), "the same point");
        // A live edit moving the held point keeps it by index.
        let mut moved_it = one;
        moved_it.curve.set(0, [0.75, 0.7]);
        assert_eq!(held.on(&moved_it, m), Some(Handle::Inner(0)));
        assert_eq!(
            Held::of(Handle::White, &one, m).on(&both, m),
            Some(Handle::White)
        );
    }

    /// A point with no room across between its neighbours keeps its input and
    /// still moves up and down. flip: the crowded arm returning the base → fails
    /// at "it moved up".
    #[test]
    fn a_crowded_point_still_moves_up_and_down() {
        let mut a = ImageAdjust::NEUTRAL;
        for x in [0.40, 0.415, 0.43] {
            a.curve.insert([x, x]);
        }
        a.white_point = 0.4;
        let before = a.curve_shown(a.curve.as_slice()[1]);
        let b = moved(
            &a,
            Channel::Master,
            Handle::Inner(1),
            [before[0] + 0.05, 0.9],
            false,
        );
        let after = b.curve_shown(b.curve.as_slice()[1]);
        assert!((after[1] - 0.9).abs() < 1e-6, "it moved up: {after:?}");
        assert!(
            (after[0] - before[0]).abs() < 1e-6,
            "on its own input: {after:?}"
        );
    }

    /// A press lands on the nearest handle within reach, and screen and graph
    /// coordinates round-trip.
    #[test]
    fn a_press_takes_the_nearest_handle() {
        let a = ImageAdjust {
            black_point: 0.1,
            ..ImageAdjust::NEUTRAL
        };
        let m = Channel::Master;
        let at = to_screen(plot(), [0.1, 0.0]);
        assert_eq!(
            hit(&a, m, plot(), at + egui::vec2(2.0, -2.0)),
            Some(Handle::Black)
        );
        assert_eq!(
            hit(&a, m, plot(), to_screen(plot(), [1.0, 1.0])),
            Some(Handle::White)
        );
        assert_eq!(hit(&a, m, plot(), to_screen(plot(), [0.5, 0.5])), None);
        let back = from_screen(plot(), to_screen(plot(), [0.25, 0.75]));
        assert!((back[0] - 0.25).abs() < 1e-5 && (back[1] - 0.75).abs() < 1e-5);
    }
}

#[cfg(test)]
mod moving_card_tests {
    //! The image card on a moving picture.
    use super::card_tests::{editing, frame};
    use crate::panels::ImageCard;
    use mastik_core::{ImageId, Operation, Transaction};

    fn texts(out: &egui::FullOutput) -> Vec<String> {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    /// A moving GIF's card is the Settings body under a plain *GIF* head, with
    /// the Poster rows and the frames in its readout, whatever tab was last
    /// picked for a still.
    ///
    /// flip: `image_edit_card` taking `image_tab` for a moving picture → fails
    /// at "the Poster rows".
    #[test]
    fn a_gif_card_is_settings_under_a_plain_head_with_a_poster() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let mut gif = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
            for px in [[255, 0, 0, 255], [0, 0, 255, 255]] {
                let f = image::RgbaImage::from_pixel(4, 3, image::Rgba(px));
                enc.encode_frame(image::Frame::new(f)).unwrap();
            }
        }
        let id = ImageId("a-gif".into());
        app.session.commit(Transaction(vec![
            Operation::AddImage {
                id: id.clone(),
                entry: mastik_core::ImageEntry {
                    source: mastik_core::ImageSource::Embedded(gif.into()),
                    format: mastik_core::ImageFormat::Gif,
                    width: 4,
                    height: 3,
                },
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(id.clone()).into(),
                    visible: true,
                }]),
            },
        ]));
        app.canvas.images_mut().prepare(&app.session.doc);
        app.canvas.images_mut().settle_opens();
        assert!(
            app.canvas.images().motion(&id).is_some(),
            "fixture: it moves"
        );
        app.image_tab = ImageCard::Adjustments;
        let mut out = frame(&mut app, &ctx, Vec::new());
        for _ in 0..3 {
            out = frame(&mut app, &ctx, Vec::new());
        }
        let t = texts(&out);
        assert!(t.iter().any(|s| s == "GIF"), "the plain head: {t:?}");
        assert!(!t.iter().any(|s| s == "Adjustments"), "no tab strip: {t:?}");
        assert!(t.iter().any(|s| s == "POSTER"), "the Poster rows: {t:?}");
        assert!(t.iter().any(|s| s == "First frame"), "{t:?}");
        assert!(
            t.iter().any(|s| s.ends_with("2 frames, 0.2 s")),
            "the readout counts frames and length: {t:?}"
        );
        assert!(
            ctx.data(|d| d.get_temp::<f32>(egui::Id::unique(("image-card-body-h", true))))
                .is_some(),
            "a moving picture's body height is its own"
        );
    }

    /// A click into a GIF's Poster field over a poster partway through its frame
    /// (0.15 s, in the second frame from 0.1 s) and `Enter` writes nothing: the
    /// field shows the frame, whose start is another poster.
    /// flip: `ui::moved_by_hand` counting a focused field as moved → fails at
    /// "poster kept".
    #[test]
    fn a_click_through_a_gif_poster_mid_frame_writes_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = editing(&ctx);
        let mut gif = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
            for px in [[255, 0, 0, 255], [0, 0, 255, 255]] {
                let f = image::RgbaImage::from_pixel(4, 3, image::Rgba(px));
                enc.encode_frame(image::Frame::new(f)).unwrap();
            }
        }
        let id = ImageId("a-gif".into());
        let mut brush = mastik_core::image::image_brush(id.clone());
        if let mastik_core::Brush::Image(b) = &mut brush {
            b.image.poster = 0.15;
        }
        app.session.commit(Transaction(vec![
            Operation::AddImage {
                id: id.clone(),
                entry: mastik_core::ImageEntry {
                    source: mastik_core::ImageSource::Embedded(gif.into()),
                    format: mastik_core::ImageFormat::Gif,
                    width: 4,
                    height: 3,
                },
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: brush.into(),
                    visible: true,
                }]),
            },
        ]));
        app.canvas.images_mut().prepare(&app.session.doc);
        app.canvas.images_mut().settle_opens();
        let poster =
            |app: &crate::app::MastikApp| match app.session.doc.get(rect).unwrap().paint().fills[0]
                .value
                .brush
                .literal()
            {
                Some(mastik_core::Brush::Image(b)) => b.image.poster,
                other => panic!("the picture, not {other:?}"),
            };
        let depth = app.session.history.undo_depth();
        let mut out = frame(&mut app, &ctx, Vec::new());
        for _ in 0..3 {
            out = frame(&mut app, &ctx, Vec::new());
        }
        let at = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "2" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("the Poster field reads the second frame");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(at), button(true)],
        );
        frame(&mut app, &ctx, vec![button(false)]);
        frame(&mut app, &ctx, Vec::new());
        let focused = ctx.memory(|m| m.focused()).is_some();
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(poster(&app), 0.15, "poster kept");
        assert_eq!(app.session.history.undo_depth(), depth, "and no step");
        assert!(focused, "the fixture: the click reached the field");
    }
}
