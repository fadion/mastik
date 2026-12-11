//! Prototype mode's pictures: drawings of the idea, painted from theme colours,
//! never the document's layers. A picture sits in a [`PICTURE_H`] tile with a
//! readout under it, or as a mark on a menu row where a row of cells would not
//! fit a popover. Names come from the action and its targets; the stand-in
//! screens are not to scale.

use crate::theme::{self, color};
use crate::ui;
use eframe::egui;
use mastik_core::prototype::{
    Direction, FollowRange, OverlayPosition, Release, ScrollAxis, Snap, SnapAlign, Timing,
    TransitionKind, Trigger,
};

/// Every picture's height, the tile and the well alike.
pub(super) const PICTURE_H: f32 = 104.0;
/// What a part a picture does not light keeps of its ink, as the chart's
/// anatomy fades its unlit parts.
const FADED: f32 = 0.2;
/// A stand-in screen's size in a tile.
const SCREEN: egui::Vec2 = egui::vec2(40.0, 68.0);
/// Where a tile rests while nothing plays it: partway, so a move reads as one.
const REST: f32 = 0.6;
/// A drawn link's weight, and a lit one's: a step heavier, as a hovered
/// connector on the canvas is.
const LINK_W: f32 = 1.5;
const LINK_LIT_W: f32 = 2.0;
/// What a link of a block not picked keeps of the blue, as the canvas's dim
/// connectors keep.
const LINK_DIM: f32 = 0.55;

fn faint_ink(a: f32) -> egui::Color32 {
    theme::color::text_a(64).gamma_multiply(a)
}

fn bar_ink(a: f32) -> egui::Color32 {
    theme::color::text_a(40).gamma_multiply(a)
}

/// A stand-in screen's content: three bars under its status bar.
fn content_bars(p: &egui::Painter, r: egui::Rect, fade: f32) {
    for i in 0..3 {
        let y = r.top() + 12.0 + i as f32 * 9.0;
        if y + 5.0 > r.bottom() - 4.0 {
            break;
        }
        let bar = egui::Rect::from_min_max(
            egui::pos2(r.left() + 5.0, y),
            egui::pos2(r.right() - 5.0, y + 5.0),
        );
        p.rect_filled(bar, 1.5, bar_ink(fade));
    }
}

/// A stand-in screen with its bars, lit or not.
fn screen(p: &egui::Painter, r: egui::Rect, lit: bool, fade: f32) {
    ui::paint_stand_in(p, r, lit, fade);
    content_bars(p, r, fade);
}

/// An accent box: an overlay, a changed layer, the layer that acts.
fn accent_box(p: &egui::Painter, r: egui::Rect, fade: f32) {
    p.rect_filled(r, 3.0, color::accent().gamma_multiply(0.45 * fade));
    p.rect_stroke(
        r,
        3.0,
        egui::Stroke::new(1.0, color::accent_300().gamma_multiply(fade)),
        egui::StrokeKind::Inside,
    );
}

/// An arrow from `a` to `b` in `ink`.
fn arrow(p: &egui::Painter, a: egui::Pos2, b: egui::Pos2, ink: egui::Color32) {
    let stroke = egui::Stroke::new(1.25, ink);
    p.line_segment([a, b], stroke);
    let d = (b - a).normalized();
    let n = egui::vec2(-d.y, d.x);
    p.line_segment([b, b - d * 4.0 + n * 3.0], stroke);
    p.line_segment([b, b - d * 4.0 - n * 3.0], stroke);
}

/// [`arrow`] with its shaft dashed.
fn dashed_arrow(p: &egui::Painter, a: egui::Pos2, b: egui::Pos2, ink: egui::Color32) {
    let stroke = egui::Stroke::new(1.25, ink);
    p.extend(egui::Shape::dashed_line(&[a, b], stroke, 3.0, 2.0));
    let d = (b - a).normalized();
    let n = egui::vec2(-d.y, d.x);
    p.line_segment([b, b - d * 4.0 + n * 3.0], stroke);
    p.line_segment([b, b - d * 4.0 - n * 3.0], stroke);
}

/// The unit step a transition moves along: toward its side.
fn toward_vec(d: Direction) -> egui::Vec2 {
    match d {
        Direction::Right => egui::vec2(1.0, 0.0),
        Direction::Up => egui::vec2(0.0, -1.0),
        Direction::Down => egui::vec2(0.0, 1.0),
        Direction::Left | Direction::None => egui::vec2(-1.0, 0.0),
    }
}

// --- the trigger menu's marks --------------------------------------------------

/// A trigger's gesture, as its menu row wears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gesture {
    Click,
    DoubleClick,
    Press,
    PressWhile,
    LongPress,
    HoverEnter,
    HoverWhile,
    HoverLeave,
    Drag,
    Swipe,
    Drop,
    Key,
    After,
    Variable,
    Table,
    ScrollPast,
    FrameOpens,
}

impl Gesture {
    pub(super) fn of(t: &Trigger) -> Self {
        match t {
            Trigger::Click => Self::Click,
            Trigger::DoubleClick => Self::DoubleClick,
            Trigger::Press => Self::Press,
            Trigger::PressWhile => Self::PressWhile,
            Trigger::LongPress { .. } => Self::LongPress,
            Trigger::HoverEnter => Self::HoverEnter,
            Trigger::HoverWhile => Self::HoverWhile,
            Trigger::HoverLeave => Self::HoverLeave,
            Trigger::Drag => Self::Drag,
            Trigger::Swipe { .. } => Self::Swipe,
            Trigger::Drop { .. } => Self::Drop,
            Trigger::Key { .. } => Self::Key,
            Trigger::After { .. } => Self::After,
            Trigger::VariableChanges { .. } => Self::Variable,
            Trigger::TableChanges { .. } => Self::Table,
            Trigger::ScrollPast { .. } => Self::ScrollPast,
            Trigger::FrameOpens => Self::FrameOpens,
        }
    }
}

/// The accent a mark's target wears; a dimmed row's mark (`ink` the disabled
/// ink) stays in that one ink.
fn mark_accent(ink: egui::Color32) -> egui::Color32 {
    match ink == theme::text::disabled() {
        true => ink,
        false => color::accent_300(),
    }
}

/// A pointer's arrow, filled, with its tip at `tip`, `s` tall: a head and a
/// tail, each convex, since egui fills only a convex polygon.
fn pointer(p: &egui::Painter, tip: egui::Pos2, s: f32, ink: egui::Color32) {
    let at = |x: f32, y: f32| tip + egui::vec2(x, y) * s;
    let head = vec![at(0.0, 0.0), at(0.0, 1.0), at(0.76, 0.66)];
    let tail = vec![at(0.22, 0.7), at(0.45, 1.12), at(0.62, 1.04), at(0.4, 0.62)];
    p.add(egui::Shape::convex_polygon(head, ink, egui::Stroke::NONE));
    p.add(egui::Shape::convex_polygon(tail, ink, egui::Stroke::NONE));
}

/// An arc of `sweep` radians round `c` from `start`, in `stroke`.
fn arc(p: &egui::Painter, c: egui::Pos2, r: f32, start: f32, sweep: f32, stroke: egui::Stroke) {
    let pts = (0..=12)
        .map(|i| {
            let a = start + sweep * i as f32 / 12.0;
            c + egui::vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(egui::Shape::line(pts, stroke));
}

/// A gesture's mark in `r` (a menu row's glyph column): a pointer in `ink` on
/// a target in the accent, dashed for a hover; a ring for a click, two for a
/// double click, a dot for a press, an arc for a long press.
pub(super) fn paint_gesture(p: &egui::Painter, r: egui::Rect, g: Gesture, ink: egui::Color32) {
    let s = egui::Stroke::new(1.1, ink);
    let a = mark_accent(ink);
    let target = egui::Rect::from_min_size(r.min + egui::vec2(0.5, 0.5), egui::vec2(8.0, 8.0));
    let tip = target.center() + egui::vec2(1.0, 1.0);
    let solid = |p: &egui::Painter, t: egui::Rect| {
        p.rect_filled(t, 1.5, a.gamma_multiply(0.35));
        p.rect_stroke(t, 1.5, egui::Stroke::new(1.1, a), egui::StrokeKind::Inside);
    };
    let dashed = |p: &egui::Painter, t: egui::Rect| {
        ui::dashed_rect(p, t.shrink(0.5), egui::Stroke::new(1.1, a));
    };
    match g {
        Gesture::Click => {
            solid(p, target);
            p.circle_stroke(tip, 3.2, s);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::DoubleClick => {
            solid(p, target);
            p.circle_stroke(tip, 2.4, s);
            p.circle_stroke(tip, 4.4, s);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::Press => {
            solid(p, target);
            p.circle_filled(tip, 2.4, a);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::PressWhile => {
            solid(p, target);
            pointer(p, tip, 7.0, ink);
            for y in [r.bottom() - 4.0, r.bottom() - 1.5] {
                p.line_segment(
                    [
                        egui::pos2(r.right() - 5.0, y),
                        egui::pos2(r.right() - 0.5, y),
                    ],
                    s,
                );
            }
        }
        Gesture::LongPress => {
            solid(p, target);
            arc(p, tip, 4.0, -std::f32::consts::FRAC_PI_2, 4.7, s);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::HoverEnter => {
            dashed(p, target);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::HoverWhile => {
            p.rect_filled(target, 1.5, a.gamma_multiply(0.25));
            dashed(p, target);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::HoverLeave => {
            solid(p, target);
            arrow(
                p,
                target.center(),
                r.right_bottom() - egui::vec2(1.0, 1.0),
                ink,
            );
        }
        Gesture::Drag => {
            let from =
                egui::Rect::from_min_size(r.min + egui::vec2(0.5, 0.5), egui::vec2(6.0, 6.0));
            let to = egui::Rect::from_min_size(r.min + egui::vec2(6.5, 5.5), egui::vec2(7.0, 7.0));
            dashed(p, from);
            solid(p, to);
            pointer(p, to.center(), 6.0, ink);
        }
        Gesture::Swipe => {
            let y = r.center().y;
            arrow(
                p,
                egui::pos2(r.right() - 3.0, y),
                egui::pos2(r.left() + 1.0, y),
                ink,
            );
            p.circle_filled(egui::pos2(r.right() - 2.0, y), 2.2, a);
        }
        Gesture::Drop => {
            let box_ = egui::Rect::from_center_size(
                egui::pos2(r.center().x, r.top() + 4.0),
                egui::vec2(8.0, 6.0),
            );
            solid(p, box_);
            let c = egui::pos2(r.center().x, r.bottom() - 3.5);
            let d = 3.0;
            let diamond = vec![
                c + egui::vec2(0.0, -d),
                c + egui::vec2(d, 0.0),
                c + egui::vec2(0.0, d),
                c + egui::vec2(-d, 0.0),
            ];
            p.add(egui::Shape::closed_line(diamond, s));
        }
        Gesture::Key => {
            let cap = r.shrink(1.0);
            p.rect_stroke(cap, 2.5, s, egui::StrokeKind::Inside);
            p.text(
                cap.center(),
                egui::Align2::CENTER_CENTER,
                "K",
                egui::FontId::proportional(ui::CAPTION_PT),
                ink,
            );
        }
        Gesture::After => {
            let c = r.center() + egui::vec2(0.0, 1.0);
            p.circle_stroke(c, 5.5, s);
            p.line_segment(
                [
                    egui::pos2(c.x - 1.5, r.top() + 0.5),
                    egui::pos2(c.x + 1.5, r.top() + 0.5),
                ],
                s,
            );
            p.line_segment([c, c + egui::vec2(0.0, -3.5)], egui::Stroke::new(1.1, a));
        }
        // A variable and a table wear the glyphs they wear everywhere else.
        Gesture::Variable | Gesture::Table => {
            let glyph = match g {
                Gesture::Variable => theme::icon::BRACKETS_CURLY,
                _ => theme::icon::TABLE,
            };
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                glyph,
                theme::icon_font(r.height()),
                ink,
            );
        }
        Gesture::ScrollPast => {
            let f = egui::Rect::from_center_size(
                r.center() - egui::vec2(2.0, 0.0),
                egui::vec2(8.0, 13.0),
            );
            p.rect_stroke(f, 1.5, s, egui::StrokeKind::Inside);
            p.line_segment(
                [
                    egui::pos2(f.left() - 1.0, f.center().y),
                    egui::pos2(f.right() + 1.0, f.center().y),
                ],
                s,
            );
            arrow(
                p,
                egui::pos2(r.right() - 1.5, f.top() + 1.0),
                egui::pos2(r.right() - 1.5, f.bottom()),
                ink,
            );
        }
        Gesture::FrameOpens => {
            let f = egui::Rect::from_center_size(r.center(), egui::vec2(9.0, 13.0));
            p.rect_stroke(f, 1.5, s, egui::StrokeKind::Inside);
            p.line_segment(
                [
                    egui::pos2(f.left() + 2.5, f.top() + 2.5),
                    egui::pos2(f.right() - 2.5, f.top() + 2.5),
                ],
                s,
            );
            p.circle_filled(f.center() + egui::vec2(0.0, 1.5), 1.6, ink);
        }
    }
}

// --- the transition kind's marks -------------------------------------------------

/// A transition kind's mark in `r`: the screen left in `ink`, the screen shown
/// in the accent; one screen at once, two crossing for a dissolve, side by
/// side for a push, the one on top for a move or a slide.
pub(super) fn paint_kind(p: &egui::Painter, r: egui::Rect, k: TransitionKind, ink: egui::Color32) {
    let a = mark_accent(ink);
    let phone = egui::vec2(6.5, 12.0);
    let at = |dx: f32| egui::Rect::from_center_size(r.center() + egui::vec2(dx, 0.0), phone);
    // The screen left, its ground faint so the one shown can sit under it.
    let left = |q: egui::Rect| {
        p.rect_filled(q, 1.5, ink.gamma_multiply(0.2));
        p.rect_stroke(
            q,
            1.5,
            egui::Stroke::new(1.1, ink),
            egui::StrokeKind::Inside,
        );
    };
    let shown = |q: egui::Rect, fill: f32| {
        p.rect_filled(q, 1.5, a.gamma_multiply(fill));
        p.rect_stroke(q, 1.5, egui::Stroke::new(1.1, a), egui::StrokeKind::Inside);
    };
    match k {
        TransitionKind::Instant => shown(at(0.0), 0.4),
        TransitionKind::Dissolve => {
            left(at(-2.0));
            shown(at(2.0), 0.2);
        }
        TransitionKind::SmartAnimate => {
            let small = egui::Rect::from_min_size(
                r.left_bottom() + egui::vec2(1.0, -5.5),
                egui::vec2(4.5, 4.5),
            );
            let big = egui::Rect::from_min_size(
                r.right_top() + egui::vec2(-8.5, 1.0),
                egui::vec2(7.5, 7.5),
            );
            p.extend(egui::Shape::dotted_line(
                &[small.center(), big.center()],
                ink,
                2.2,
                0.55,
            ));
            p.rect_filled(small, 1.0, ink);
            shown(big, 0.4);
        }
        // A move keeps one screen still: the one shown comes over the one
        // left, or the one left pulls away off the one shown.
        TransitionKind::MoveIn => {
            left(at(0.0));
            shown(at(3.5), 0.4);
        }
        TransitionKind::MoveOut => {
            shown(at(0.0), 0.4);
            left(at(-3.5));
        }
        TransitionKind::Push => {
            left(at(-3.5));
            shown(at(3.5), 0.4);
        }
        TransitionKind::Slide => {
            left(at(-1.0));
            shown(at(3.0), 0.4);
        }
    }
}

// --- the action's tile -----------------------------------------------------------

/// What an action's tile stands in for: one stand-in per family of action.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Family {
    /// Navigate to, Back: one screen to another.
    Screen,
    /// Open, Swap, Close overlay: a frame over the screen.
    Overlay {
        position: OverlayPosition,
        closing: bool,
        swap: bool,
    },
    /// Scroll to: the content moving under the frame.
    Scroll,
    /// Change to: one state to the next.
    State,
}

/// An action's tile: its family, and the names its corners carry, from the
/// action, never its layers.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ActionPicture {
    pub family: Family,
    pub from: String,
    pub to: String,
}

/// The side a move comes in from, as a readout says it.
fn from_side(d: Direction) -> &'static str {
    match d {
        Direction::Right => "from the left",
        Direction::Up => "from the bottom",
        Direction::Down => "from the top",
        Direction::Left | Direction::None => "from the right",
    }
}

/// The side a move goes toward, as a readout says it.
fn toward_side(d: Direction) -> &'static str {
    match d {
        Direction::Right => "to the right",
        Direction::Up => "up",
        Direction::Down => "down",
        Direction::Left | Direction::None => "to the left",
    }
}

/// The side a move starts on, as a readout says it.
fn on_side(d: Direction) -> &'static str {
    match d {
        Direction::Right => "from the right",
        Direction::Up => "from the top",
        Direction::Down => "from the bottom",
        Direction::Left | Direction::None => "from the left",
    }
}

/// The side across from `d`, a move's none read as the left, as the player
/// reads it.
fn opposite(d: Direction) -> Direction {
    match d {
        Direction::Left | Direction::None => Direction::Right,
        Direction::Right => Direction::Left,
        Direction::Up => Direction::Down,
        Direction::Down => Direction::Up,
    }
}

/// Where an overlay sits `t` of the way through its transition, in viewport
/// sizes from its place, and its opacity: as the player moves it. Opening by a
/// move out arrives from the side it names; closing plays the opening
/// backwards, a move out as a move in from the other side.
pub(super) fn overlay_motion(
    kind: TransitionKind,
    d: Direction,
    closing: bool,
    t: f32,
) -> (egui::Vec2, f32) {
    use TransitionKind as K;
    let (kind, d, t) = match (closing, kind) {
        (true, K::MoveOut) => (K::MoveIn, opposite(d), 1.0 - t),
        (true, k) => (k, d, 1.0 - t),
        (false, k) => (k, d, t),
    };
    let off = toward_vec(d) * (t - 1.0);
    match kind {
        // Shown at once and closed at once: gone as soon as a close starts.
        K::Instant | K::SmartAnimate => (egui::Vec2::ZERO, f32::from(!closing || t >= 1.0)),
        K::Dissolve => (egui::Vec2::ZERO, t.clamp(0.0, 1.0)),
        K::MoveIn | K::Push | K::Slide => (off, 1.0),
        K::MoveOut => (-off, 1.0),
    }
}

/// A timing as a readout says it: *over 300 ms, easing out*, *on a quick
/// spring*. `feel` is a spring's named feel, `None` for a custom one.
pub(super) fn timing_words(t: Timing, feel: Option<&str>) -> String {
    use mastik_core::prototype::Easing;
    match t {
        Timing::Ease { curve, ms } => {
            let how = match curve {
                Easing::Linear => ", evenly",
                Easing::Ease => ", easing",
                Easing::EaseIn => ", easing in",
                Easing::EaseOut => ", easing out",
                Easing::EaseInOut => ", easing in and out",
                _ => ", on a custom curve",
            };
            format!("over {ms} ms{how}")
        }
        Timing::Spring { .. } => match feel {
            Some(f) => format!("on a {} spring", f.to_lowercase()),
            None => "on a custom spring".into(),
        },
    }
}

/// What an action's tile shows, said in a sentence: who moves, which way, and
/// how long it takes (`timing`, from [`timing_words`]).
pub(super) fn tile_sentence(
    pic: &ActionPicture,
    kind: TransitionKind,
    d: Direction,
    timing: &str,
) -> String {
    let (from, to) = (pic.from.as_str(), pic.to.as_str());
    use TransitionKind as K;
    let instant = kind == K::Instant;
    // The player morphs an instance's state under every kind but *Instant*.
    let smart = kind == K::SmartAnimate || (pic.family == Family::State && !instant);
    let base = match &pic.family {
        Family::Screen => match kind {
            K::Instant => format!("{to} replaces {from} at once"),
            K::Dissolve => format!("{to} fades in over {from}"),
            // With a side, the unpaired layers slide toward it instead.
            K::SmartAnimate => match d {
                Direction::None => format!("Layers in both {from} and {to} move; the rest fade"),
                d => format!(
                    "Layers in both {from} and {to} move; the rest slide {}",
                    toward_side(d)
                ),
            },
            K::MoveIn => format!("{to} moves in {} over {from}", from_side(d)),
            K::MoveOut => format!("{from} moves out {}, showing {to}", toward_side(d)),
            K::Push => format!("{to} pushes {from} out {}", toward_side(d)),
            K::Slide => format!("{to} slides in {} over {from}", from_side(d)),
        },
        // An overlay has no layers to pair: smart animate shows it at once.
        Family::Overlay { closing: true, .. } => match kind {
            K::Instant | K::SmartAnimate => "Closes the overlay on top at once".into(),
            K::Dissolve => "The overlay on top fades out".into(),
            // It leaves the way it came: a move in back out the side it came from.
            K::MoveIn | K::Push | K::Slide => {
                format!("The overlay on top moves out {}", toward_side(opposite(d)))
            }
            K::MoveOut => format!("The overlay on top moves out {}", toward_side(d)),
        },
        Family::Overlay { swap, .. } => {
            let s = match kind {
                K::Instant | K::SmartAnimate => format!("{to} opens at once"),
                K::Dissolve => format!("{to} fades in"),
                K::MoveOut => format!("{to} moves in {}", on_side(d)),
                K::MoveIn | K::Push | K::Slide => format!("{to} moves in {}", from_side(d)),
            };
            match swap {
                true => format!("{s} in place of the overlay on top"),
                false => s,
            }
        }
        Family::Scroll => match instant {
            true => format!("{from} jumps to {to}"),
            false => format!("{from} scrolls to {to}"),
        },
        Family::State => match kind {
            K::Instant => format!("{from} changes to {to} at once"),
            _ => format!("Layers in both states move to {to}; the rest fade"),
        },
    };
    match instant || smart {
        true => base,
        false => format!("{base} {timing}"),
    }
}

/// An overlay's box over a viewport `v`, where `position` puts it.
fn overlay_box(v: egui::Rect, position: OverlayPosition) -> egui::Rect {
    let inner = v.shrink(3.0);
    let (w, h) = match position {
        OverlayPosition::TopCentre | OverlayPosition::BottomCentre => {
            (inner.width(), inner.height() * 0.38)
        }
        OverlayPosition::Centre => (inner.width() * 0.8, inner.height() * 0.42),
        _ => (inner.width() * 0.55, inner.height() * 0.3),
    };
    let size = egui::vec2(w, h);
    let align = match position {
        OverlayPosition::TopLeft => egui::Align2::LEFT_TOP,
        OverlayPosition::TopCentre => egui::Align2::CENTER_TOP,
        OverlayPosition::TopRight => egui::Align2::RIGHT_TOP,
        OverlayPosition::BottomLeft => egui::Align2::LEFT_BOTTOM,
        OverlayPosition::BottomCentre => egui::Align2::CENTER_BOTTOM,
        OverlayPosition::BottomRight => egui::Align2::RIGHT_BOTTOM,
        OverlayPosition::Centre | OverlayPosition::Manual { .. } => egui::Align2::CENTER_CENTER,
    };
    align.align_size_within_rect(size, inner)
}

/// An action tile's two top corners: where it starts in the faint ink and where
/// it goes lit, each cut to its half of the tile so two long names never
/// overprint. A lone name has the whole width. Returns where each was drawn.
fn corner_labels(
    p: &egui::Painter,
    rect: egui::Rect,
    from: &str,
    to: &str,
) -> (egui::Rect, egui::Rect) {
    let whole = rect.shrink(ui::TILE_INSET).width();
    let half = (whole - ui::CARD_COL_GAP) / 2.0;
    let w = |other: &str| if other.is_empty() { whole } else { half };
    let (left, right) = (egui::Align2::LEFT_TOP, egui::Align2::RIGHT_TOP);
    (
        ui::tile_corner_label_ink(p, rect, left, from, theme::text::faint(), w(to)),
        ui::tile_corner_label_ink(p, rect, right, to, color::accent_300(), w(from)),
    )
}

/// Paint an action's tile in `rect` at `t` along its motion (0 to 1; a spring
/// passes 1). `None` rests: a screen partway, [`REST`], so a move reads as one;
/// an overlay or a scroll at its end, its arrow saying how it came.
pub(super) fn paint_action_tile(
    p: &egui::Painter,
    rect: egui::Rect,
    pic: &ActionPicture,
    kind: TransitionKind,
    d: Direction,
    t: Option<f32>,
) {
    ui::well_ground(p, rect);
    let playing = t.is_some();
    let rest = match pic.family {
        Family::Screen => REST,
        _ => 1.0,
    };
    let t = t.unwrap_or(rest);
    let v = egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 6.0), SCREEN);
    let dv = toward_vec(d);
    let shift = |k: f32| dv * egui::vec2(SCREEN.x + 6.0, SCREEN.y + 6.0) * k;
    // Where it goes is lit, as the screen shown is.
    let corners = |p: &egui::Painter| {
        corner_labels(p, rect, &pic.from, &pic.to);
    };
    // Drawn twice: whole but faint, then at full strength inside the viewport.
    let twice = |draw: &dyn Fn(&egui::Painter, f32)| {
        draw(&p.with_clip_rect(rect.shrink(1.0)), FADED);
        draw(&p.with_clip_rect(v), 1.0);
    };
    let edge = |p: &egui::Painter| {
        p.rect_stroke(
            v,
            ui::BUTTON_R,
            egui::Stroke::new(1.25, theme::text::strong()),
            egui::StrokeKind::Outside,
        );
    };
    use TransitionKind as K;
    let smart_family =
        kind == K::SmartAnimate && !matches!(pic.family, Family::Overlay { .. } | Family::Scroll);
    if smart_family {
        // Two screens, a small layer on the first growing into its place on the second.
        let a = egui::Rect::from_center_size(rect.center() + egui::vec2(-46.0, 6.0), SCREEN);
        let b = egui::Rect::from_center_size(rect.center() + egui::vec2(46.0, 6.0), SCREEN);
        ui::paint_stand_in(p, a, false, 1.0);
        ui::paint_stand_in(p, b, true, 1.0);
        let s0 = egui::Rect::from_min_size(
            a.left_bottom() + egui::vec2(5.0, -15.0),
            egui::vec2(10.0, 10.0),
        );
        let s1 =
            egui::Rect::from_min_size(b.left_top() + egui::vec2(5.0, 12.0), egui::vec2(30.0, 20.0));
        p.extend(egui::Shape::dotted_line(
            &[s0.center(), s1.center()],
            theme::text::muted(),
            3.0,
            0.6,
        ));
        accent_box(p, s0, if playing { FADED } else { 0.7 });
        accent_box(p, s1, if playing { FADED } else { 1.0 });
        if playing {
            let k = t.clamp(-0.2, 1.2);
            let lerp = |a: f32, b: f32| a + (b - a) * k;
            let m = egui::Rect::from_center_size(
                egui::pos2(
                    lerp(s0.center().x, s1.center().x),
                    lerp(s0.center().y, s1.center().y),
                ),
                egui::vec2(lerp(s0.width(), s1.width()), lerp(s0.height(), s1.height()))
                    .max(egui::Vec2::splat(2.0)),
            );
            accent_box(p, m, 1.0);
        }
        corners(p);
        return;
    }
    match &pic.family {
        Family::Screen => {
            let (from_at, to_at, to_alpha, from_alpha, to_over) = match kind {
                K::Push => (shift(t), shift(t - 1.0), 1.0, 1.0, true),
                K::MoveIn => (egui::Vec2::ZERO, shift(t - 1.0), 1.0, 1.0, true),
                K::MoveOut => (shift(t), egui::Vec2::ZERO, 1.0, 1.0, false),
                K::Slide => (shift(t * 0.3), shift(t - 1.0), 1.0, 1.0, true),
                K::Dissolve | K::Instant | K::SmartAnimate => (
                    egui::Vec2::ZERO,
                    egui::Vec2::ZERO,
                    t.clamp(0.0, 1.0),
                    1.0 - t.clamp(0.0, 1.0),
                    true,
                ),
            };
            twice(&|q, fade| {
                let from =
                    |q: &egui::Painter| screen(q, v.translate(from_at), false, fade * from_alpha);
                let to = |q: &egui::Painter| screen(q, v.translate(to_at), true, fade * to_alpha);
                if to_over {
                    from(q);
                    to(q);
                } else {
                    to(q);
                    from(q);
                }
            });
            edge(p);
        }
        Family::Overlay {
            position, closing, ..
        } => {
            screen(p, v, false, 1.0);
            let b = overlay_box(v, *position);
            let (unit, alpha) = overlay_motion(kind, d, *closing, t);
            let at = unit * SCREEN;
            twice(&|q, fade| accent_box(q, b.translate(at), fade * alpha));
            edge(p);
            // The arrow is the way the motion goes, start to end.
            let way =
                overlay_motion(kind, d, *closing, 1.0).0 - overlay_motion(kind, d, *closing, 0.0).0;
            if way.length() > 0.0 {
                let mid = egui::pos2(v.right() + 14.0, v.center().y);
                let half = way.normalized() * 7.0;
                arrow(p, mid - half, mid + half, color::accent_300());
            }
        }
        Family::Scroll => {
            // A list taller than the frame; the target row lit, rising into view.
            let row_h = 9.0;
            let rows = 8;
            let lit_row = 6;
            let travel = (lit_row as f32 * row_h + 12.0) - (SCREEN.y * 0.4);
            let k = t;
            twice(&|q, fade| {
                for i in 0..rows {
                    let y = v.top() + 12.0 + i as f32 * row_h - travel * k;
                    let r = egui::Rect::from_min_max(
                        egui::pos2(v.left() + 4.0, y),
                        egui::pos2(v.right() - 4.0, y + row_h - 3.0),
                    );
                    match i == lit_row {
                        true => accent_box(q, r, fade),
                        false => {
                            q.rect_filled(r, 1.5, bar_ink(fade));
                        }
                    }
                }
            });
            edge(p);
            let a = egui::pos2(v.right() + 14.0, v.center().y);
            arrow(
                p,
                a + egui::vec2(0.0, 7.0),
                a - egui::vec2(0.0, 7.0),
                color::accent_300(),
            );
        }
        Family::State => {
            // One switch turning: off on the left, the changed one on the right.
            let sw = egui::vec2(36.0, 18.0);
            let a = egui::Rect::from_center_size(rect.center() + egui::vec2(-50.0, 6.0), sw);
            let b = egui::Rect::from_center_size(rect.center() + egui::vec2(50.0, 6.0), sw);
            let knob = |q: &egui::Painter, r: egui::Rect, at: f32, on: bool| {
                let (fill, edge) = match on {
                    true => (color::accent().gamma_multiply(0.45), color::accent_300()),
                    false => (theme::color::text_a(20), faint_ink(1.0)),
                };
                q.rect_filled(r, r.height() / 2.0, fill);
                q.rect_stroke(
                    r,
                    r.height() / 2.0,
                    egui::Stroke::new(1.0, edge),
                    egui::StrokeKind::Inside,
                );
                let x =
                    r.left() + r.height() / 2.0 + (r.width() - r.height()) * at.clamp(-0.1, 1.1);
                q.circle_filled(
                    egui::pos2(x, r.center().y),
                    r.height() / 2.0 - 3.0,
                    theme::text::strong(),
                );
            };
            knob(p, a, 0.0, false);
            arrow(
                p,
                egui::pos2(a.right() + 12.0, a.center().y),
                egui::pos2(b.left() - 12.0, b.center().y),
                color::accent_300(),
            );
            knob(p, b, if playing { t } else { 1.0 }, true);
        }
    }
    corners(p);
}

// --- the interactions card's diagram ---------------------------------------------

/// One place an interaction leads, as the diagram draws it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Reach {
    pub name: String,
    /// Opened over the screen rather than gone to.
    pub overlay: bool,
    /// Taken only when its branch is.
    pub conditional: bool,
    /// Its block is the picked one, or none is picked.
    pub lit: bool,
}

/// How many places the diagram draws; the rest join the chip's count.
pub(super) const REACH_MAX: usize = 3;

/// Where a layer's interactions lead, as the diagram and its readout say it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Leads {
    /// Each place, once, in the order first reached; the first
    /// [`REACH_MAX`] are drawn.
    pub reaches: Vec<Reach>,
    /// What leaves the screen with no place to draw: *goes back*, *closes the
    /// overlay on top*, each once.
    pub leaves: Vec<&'static str>,
    /// The actions that change state on this screen: Set, Change to, Scroll
    /// to, links, scripts, rows.
    pub here: usize,
    /// The places that are gone.
    pub missing: usize,
}

impl Leads {
    /// The places drawn.
    pub(super) fn drawn(&self) -> &[Reach] {
        &self.reaches[..self.reaches.len().min(REACH_MAX)]
    }

    /// The places past [`REACH_MAX`].
    fn past(&self) -> usize {
        self.reaches.len() - self.drawn().len()
    }

    /// What the chip counts: everything the diagram does not draw but a gone
    /// target, which the readout names.
    pub(super) fn chip(&self) -> usize {
        self.past() + self.leaves.len() + self.here
    }

    /// Nothing to draw or say: a layer whose only action is an empty branch.
    pub(super) fn is_empty(&self) -> bool {
        self.reaches.is_empty() && self.leaves.is_empty() && self.here == 0 && self.missing == 0
    }
}

/// The interactions card's head: the layer on a stand-in of its screen, a link
/// to each frame or overlay it leads to in the selection's blue, the picked
/// block's links lit, and what is not drawn counted in a chip ([`Leads::chip`]).
/// `layer` is the layer's box in its screen, 0 to 1 each way.
pub(super) fn paint_interactions(
    p: &egui::Painter,
    rect: egui::Rect,
    source: &str,
    layer: egui::Rect,
    leads: &Leads,
) {
    let reaches = leads.drawn();
    let more = leads.chip();
    ui::well_ground(p, rect);
    let size = egui::vec2(36.0, 62.0);
    let top = rect.top() + 10.0;
    let src = egui::Rect::from_min_size(egui::pos2(rect.left() + 14.0, top), size);
    screen(p, src, false, 1.0);
    let unit = |u: egui::Rect| {
        egui::Rect::from_min_max(
            src.min + u.min.to_vec2() * src.size(),
            src.min + u.max.to_vec2() * src.size(),
        )
    };
    let lay = unit(layer).intersect(src.shrink(3.0)).union(
        egui::Rect::from_center_size(unit(layer).center(), egui::vec2(6.0, 4.0))
            .intersect(src.shrink(3.0)),
    );
    accent_box(p, lay, 1.0);
    let label = |p: &egui::Painter, r: egui::Rect, text: &str, lit: bool| {
        let ink = match lit {
            true => theme::text::muted(),
            false => theme::text::faint(),
        };
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.to_owned(),
            egui::FontId::proportional(ui::SMALL_PT),
            ink,
        );
        job.wrap = egui::text::TextWrapping {
            max_width: r.width() + 18.0,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let galley = p.layout_job(job);
        let at = egui::pos2(r.center().x - galley.size().x / 2.0, r.bottom() + 4.0);
        p.galley(at, galley, ink);
    };
    label(p, src, source, true);
    let shown = reaches;
    let x0 = src.right() + 40.0;
    let room = rect.right() - 12.0 - x0;
    let n = shown.len().max(1) as f32;
    let step = match shown.len() {
        0 | 1 => 0.0,
        _ => ((room - size.x) / (n - 1.0)).min(size.x + 26.0),
    };
    let dot = egui::pos2(lay.right(), lay.center().y);
    let mut targets = Vec::new();
    for (i, r) in shown.iter().enumerate() {
        let t = egui::Rect::from_min_size(egui::pos2(x0 + step * i as f32, top), size);
        let entry = egui::pos2(t.left(), t.top() + t.height() * (0.3 + 0.18 * i as f32));
        let (ink, w) = match r.lit {
            true => (color::select_ink(), LINK_LIT_W),
            false => (color::select_ink().gamma_multiply(LINK_DIM), LINK_W),
        };
        let c1 = dot + egui::vec2((entry.x - dot.x) * 0.5, 0.0);
        let c2 = entry - egui::vec2((entry.x - dot.x) * 0.5, 0.0);
        let curve = egui::epaint::CubicBezierShape::from_points_stroke(
            [dot, c1, c2, entry],
            false,
            egui::Color32::TRANSPARENT,
            egui::Stroke::new(w, ink),
        );
        let pts = curve.flatten(Some(0.5));
        match (r.conditional, r.overlay) {
            (true, _) => p.extend(egui::Shape::dotted_line(&pts, ink, 4.0, w * 0.6)),
            (false, true) => p.extend(egui::Shape::dashed_line(
                &pts,
                egui::Stroke::new(w, ink),
                5.0,
                3.0,
            )),
            (false, false) => {
                p.add(egui::Shape::line(pts.clone(), egui::Stroke::new(w, ink)));
            }
        }
        targets.push((t, r));
    }
    p.circle_filled(dot, 3.0, color::select_ink());
    for (t, r) in targets {
        // On the well's own ground, so a link to a later place passes under it.
        p.rect_filled(t, ui::BUTTON_R, color::field());
        match r.overlay {
            true => {
                ui::paint_stand_in(p, t, false, 0.6);
                let b = overlay_box(t, OverlayPosition::BottomCentre);
                accent_box(p, b, if r.lit { 1.0 } else { 0.55 });
            }
            false => screen(p, t, r.lit, 1.0),
        }
        label(p, t, &r.name, r.lit);
    }
    if more > 0 {
        let text = format!("+{more}");
        let galley = p.layout_no_wrap(
            text,
            egui::FontId::proportional(ui::SMALL_PT),
            theme::text::muted(),
        );
        // Its ends are round, so the words keep a radius in from each side.
        let h = galley.size().y + 2.0;
        let pad = h / 2.0;
        let size = egui::vec2(galley.size().x + 2.0 * pad, h);
        let chip = egui::Rect::from_min_size(
            rect.right_bottom() - size - egui::vec2(ui::TILE_INSET, ui::TILE_INSET),
            size,
        );
        p.rect_filled(chip, pad, theme::color::text_a(23));
        p.galley(
            chip.min + egui::vec2(pad, 1.0),
            galley,
            theme::text::muted(),
        );
    }
}

/// The interactions diagram's readout: where the layer leads (the places
/// drawn, then what leaves with no place, then how many more places), how
/// many more actions change state on its screen, and how many targets are gone.
pub(super) fn interactions_sentence(layer: &str, leads: &Leads) -> String {
    let mut goes: Vec<String> = leads
        .drawn()
        .iter()
        .map(|r| match r.overlay {
            true => format!("opens {}", r.name),
            false => format!("goes to {}", r.name),
        })
        .collect();
    goes.extend(leads.leaves.iter().map(|l| (*l).to_string()));
    match leads.past() {
        0 => {}
        1 => goes.push("leads to 1 more place".into()),
        n => goes.push(format!("leads to {n} more places")),
    }
    let mut s = match goes.as_slice() {
        [] => String::new(),
        [one] => format!("{layer} {one}"),
        [rest @ .., last] => format!("{layer} {} and {last}", rest.join(", ")),
    };
    let first = s.is_empty();
    match (first, leads.here) {
        (_, 0) => {}
        (true, 1) => s = format!("{layer} changes state here"),
        (true, n) => s = format!("{layer}'s {n} actions change state here"),
        (false, 1) => s.push_str("; 1 more changes state here"),
        (false, n) => s.push_str(&format!("; {n} more change state here")),
    }
    let gone = match leads.missing {
        0 => None,
        1 => Some("1 target is missing".to_string()),
        n => Some(format!("{n} targets are missing")),
    };
    match (gone, s.is_empty()) {
        (None, _) => s,
        (Some(g), true) => format!("{layer}'s {g}"),
        (Some(g), false) => format!("{s}; {g}"),
    }
}

// --- the Prototype card's drawings -----------------------------------------------

/// The part of the scrolling drawing a control sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollPart {
    Axis,
    Pinned,
    Snap,
}

/// What the scrolling drawing shows of a frame.
pub(super) struct ScrollPicture<'a> {
    pub axis: ScrollAxis,
    pub snap: Snap,
    pub align: SnapAlign,
    /// The children pinned in it, by name.
    pub pinned: &'a [String],
}

fn fade_of(lit: Option<ScrollPart>, part: ScrollPart) -> f32 {
    match lit {
        Some(l) if l != part => FADED,
        _ => 1.0,
    }
}

/// Where the scrolling drawing's frame `v` lands a snapped child, across or
/// down as the frame scrolls; `None` unless it snaps to children. A frame that
/// does not scroll keeps a stored snap the player never uses.
fn land_line(s: &ScrollPicture<'_>, v: egui::Rect) -> Option<f32> {
    if s.axis == ScrollAxis::None {
        return None;
    }
    let across = s.axis == ScrollAxis::Horizontal;
    match (s.snap, s.align, across) {
        (Snap::Children, SnapAlign::Centre, false) => Some(v.center().y),
        (Snap::Children, SnapAlign::End, false) => Some(v.bottom() - 6.0),
        (Snap::Children, _, false) => Some(v.top() + 14.0),
        (Snap::Children, SnapAlign::Centre, true) => Some(v.center().x),
        (Snap::Children, SnapAlign::End, true) => Some(v.right() - 5.0),
        (Snap::Children, _, true) => Some(v.left() + 5.0),
        _ => None,
    }
}

/// The *Scrolling* section's drawing: the frame over its content, the axis it
/// scrolls on as arrows, its pinned bar, and the child a snap lands. `lit`
/// lights the part the last-touched control sets and fades the rest.
pub(super) fn paint_scrolling(
    p: &egui::Painter,
    rect: egui::Rect,
    s: &ScrollPicture<'_>,
    lit: Option<ScrollPart>,
) {
    ui::well_ground(p, rect);
    let across = s.axis == ScrollAxis::Horizontal;
    let v = match across {
        true => egui::Rect::from_center_size(rect.center(), egui::vec2(SCREEN.y, SCREEN.x + 4.0)),
        false => egui::Rect::from_center_size(rect.center(), egui::vec2(SCREEN.x + 6.0, SCREEN.y)),
    };
    let scrolls = s.axis != ScrollAxis::None;
    let axis_f = fade_of(lit, ScrollPart::Axis);
    let snap_f = fade_of(lit, ScrollPart::Snap);
    let pin_f = fade_of(lit, ScrollPart::Pinned);
    // The children: past the frame when it scrolls, faint outside it.
    let n = if scrolls { 6 } else { 3 };
    let pitch = 13.0;
    let child = |i: usize| -> egui::Rect {
        match across {
            true => egui::Rect::from_min_size(
                egui::pos2(v.left() + 5.0 + i as f32 * pitch * 1.2, v.top() + 8.0),
                egui::vec2(pitch * 1.2 - 4.0, v.height() - 16.0),
            ),
            false => egui::Rect::from_min_size(
                egui::pos2(v.left() + 5.0, v.top() + 14.0 + i as f32 * pitch),
                egui::vec2(v.width() - 10.0, pitch - 4.0),
            ),
        }
    };
    // The snapped child sits where its edge lands.
    let landed = 1;
    let land_line = land_line(s, v);
    let offset = match (land_line, across) {
        (Some(y), false) => {
            let c = child(landed);
            let at = match s.align {
                SnapAlign::Centre => c.center().y,
                SnapAlign::End => c.bottom(),
                SnapAlign::Start => c.top(),
            };
            egui::vec2(0.0, y - at)
        }
        (Some(x), true) => {
            let c = child(landed);
            let at = match s.align {
                SnapAlign::Centre => c.center().x,
                SnapAlign::End => c.right(),
                SnapAlign::Start => c.left(),
            };
            egui::vec2(x - at, 0.0)
        }
        (None, _) => egui::Vec2::ZERO,
    };
    for (clip, fade) in [(rect.shrink(1.0), FADED), (v, 1.0)] {
        let q = p.with_clip_rect(clip);
        for i in 0..n {
            let r = child(i).translate(offset);
            let lit_child = land_line.is_some() && i == landed;
            let f = fade
                * if lit_child {
                    snap_f
                } else {
                    axis_f.max(snap_f).min(1.0)
                };
            match lit_child {
                true => {
                    q.rect_filled(r, 2.0, bar_ink(f));
                    q.rect_stroke(
                        r,
                        2.0,
                        egui::Stroke::new(1.25, theme::text::strong().gamma_multiply(f)),
                        egui::StrokeKind::Inside,
                    );
                }
                false => {
                    q.rect_filled(r, 2.0, bar_ink(f));
                }
            }
        }
    }
    ui::paint_stand_in(p, v, false, 1.0);
    p.rect_stroke(
        v,
        ui::BUTTON_R,
        egui::Stroke::new(1.25, theme::text::strong()),
        egui::StrokeKind::Outside,
    );
    if !s.pinned.is_empty() {
        let bar = egui::Rect::from_min_max(
            v.min + egui::vec2(2.0, 2.0),
            egui::pos2(v.right() - 2.0, v.top() + 9.0),
        );
        accent_box(p, bar, pin_f);
    }
    // Where a child lands: a dashed pointer at the line, as a snap reads.
    if let Some(at) = land_line {
        let ink = color::select_ink().gamma_multiply(snap_f);
        let (a, b) = match across {
            false => (
                egui::pos2(v.left() - 18.0, at),
                egui::pos2(v.left() - 3.0, at),
            ),
            true => (
                egui::pos2(at, v.top() - 14.0),
                egui::pos2(at, v.top() - 3.0),
            ),
        };
        dashed_arrow(p, a, b, ink);
    }
    let ink = theme::text::muted().gamma_multiply(axis_f);
    if matches!(s.axis, ScrollAxis::Vertical | ScrollAxis::Both) {
        let x = v.right() + 16.0;
        arrow(
            p,
            egui::pos2(x, v.center().y),
            egui::pos2(x, v.top() + 6.0),
            ink,
        );
        arrow(
            p,
            egui::pos2(x, v.center().y),
            egui::pos2(x, v.bottom() - 6.0),
            ink,
        );
    }
    if matches!(s.axis, ScrollAxis::Horizontal | ScrollAxis::Both) {
        let y = v.bottom() + 10.0;
        arrow(
            p,
            egui::pos2(v.center().x, y),
            egui::pos2(v.left() + 6.0, y),
            ink,
        );
        arrow(
            p,
            egui::pos2(v.center().x, y),
            egui::pos2(v.right() - 6.0, y),
            ink,
        );
    }
}

/// The scrolling drawing's readout.
pub(super) fn scrolling_sentence(s: &ScrollPicture<'_>) -> String {
    let (how, start, centre, end) = match s.axis {
        ScrollAxis::None => ("Does not scroll", "", "", ""),
        ScrollAxis::Vertical => ("Scrolls up and down", "top", "middle", "bottom"),
        ScrollAxis::Horizontal => ("Scrolls side to side", "left", "middle", "right"),
        ScrollAxis::Both => ("Scrolls every way", "start", "middle", "end"),
    };
    let mut out = how.to_string();
    if s.axis != ScrollAxis::None {
        match s.snap {
            Snap::None => {}
            Snap::Children => {
                let at = match s.align {
                    SnapAlign::Start => start,
                    SnapAlign::Centre => centre,
                    SnapAlign::End => end,
                };
                out.push_str(&format!("; each child lands at the {at}"));
            }
            Snap::Pages => out.push_str("; it rests on whole pages"),
        }
    }
    match s.pinned {
        [] => {}
        [one] => out.push_str(&format!(". {one} stays put")),
        [one, rest @ ..] => out.push_str(&format!(". {one} and {} more stay put", rest.len())),
    }
    out
}

/// The part of the dragging drawing a control sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DragPart {
    Axis,
    Range,
    Points,
    Release,
    Settle,
}

/// What the dragging drawing shows of a layer that follows the drag.
pub(super) struct DragPicture<'a> {
    pub axis: ScrollAxis,
    pub range: FollowRange,
    pub release: Release,
    /// Every snap point, the drawn place first, by name and offset.
    pub points: &'a [(String, f64, f64)],
}

fn drag_fade(lit: Option<DragPart>, parts: &[DragPart]) -> f32 {
    match lit {
        Some(l) if !parts.contains(&l) => FADED,
        _ => 1.0,
    }
}

/// The *Dragging* section's drawing: the layer, the way it may go as arrows or
/// a track of its snap points, its parent's box when it stays inside, and a
/// ghost where a release takes it. `lit` lights what the last-touched control
/// sets and fades the rest.
pub(super) fn paint_dragging(
    p: &egui::Painter,
    rect: egui::Rect,
    d: &DragPicture<'_>,
    lit: Option<DragPart>,
) {
    ui::well_ground(p, rect);
    let ink = theme::text::muted();
    let layer = egui::vec2(26.0, 18.0);
    let c = rect.center();
    let axis_f = drag_fade(lit, &[DragPart::Axis]);
    let range_f = drag_fade(lit, &[DragPart::Range]);
    let points_f = drag_fade(lit, &[DragPart::Points, DragPart::Range]);
    let release_f = drag_fade(lit, &[DragPart::Release, DragPart::Settle]);
    let dirs: &[egui::Vec2] = match d.axis {
        ScrollAxis::Vertical => &[egui::vec2(0.0, -1.0), egui::vec2(0.0, 1.0)],
        ScrollAxis::Horizontal => &[egui::vec2(-1.0, 0.0), egui::vec2(1.0, 0.0)],
        _ => &[
            egui::vec2(-1.0, 0.0),
            egui::vec2(1.0, 0.0),
            egui::vec2(0.0, -1.0),
            egui::vec2(0.0, 1.0),
            egui::vec2(-0.7, -0.7),
            egui::vec2(0.7, -0.7),
            egui::vec2(-0.7, 0.7),
            egui::vec2(0.7, 0.7),
        ],
    };
    match d.range {
        FollowRange::Points if d.points.len() > 1 => {
            // A track through the points, scaled to the tile.
            let (mut lo, mut hi) = (
                egui::vec2(f32::MAX, f32::MAX),
                egui::vec2(f32::MIN, f32::MIN),
            );
            for (_, x, y) in d.points {
                let v = egui::vec2(*x as f32, *y as f32);
                lo = lo.min(v);
                hi = hi.max(v);
            }
            let span = (hi - lo).max(egui::Vec2::splat(1.0));
            let area = egui::Rect::from_center_size(
                c + egui::vec2(0.0, 8.0),
                egui::vec2(rect.width() - 80.0, 40.0),
            );
            let place = |x: f64, y: f64| {
                let u = (egui::vec2(x as f32, y as f32) - lo) / span;
                let u = egui::vec2(
                    if hi.x - lo.x < 1.0 { 0.5 } else { u.x },
                    if hi.y - lo.y < 1.0 { 0.5 } else { u.y },
                );
                area.min + u * area.size()
            };
            let pts: Vec<egui::Pos2> = d.points.iter().map(|(_, x, y)| place(*x, *y)).collect();
            p.add(egui::Shape::line(
                pts.clone(),
                egui::Stroke::new(1.0, faint_ink(points_f)),
            ));
            // Let go between the first two, past the middle: it stays there,
            // goes back to the first, or snaps to the nearer, the second.
            let lift = egui::vec2(0.0, 20.0);
            let (a, b) = (pts[0], pts[1]);
            let ghost_at = a + (b - a) * 0.6 - lift;
            let goal = points_settle(d.release, a - lift, ghost_at, b - lift);
            let ghost = egui::Rect::from_center_size(ghost_at, layer);
            let held = egui::Rect::from_center_size(goal, layer);
            if d.release != Release::Stays {
                ui::dashed_rect(
                    p,
                    ghost,
                    egui::Stroke::new(1.0, theme::text::muted().gamma_multiply(release_f)),
                );
                let mid =
                    ghost.center_top() + (goal - ghost.center()) * 0.5 - egui::vec2(0.0, 14.0);
                let curve = egui::epaint::QuadraticBezierShape::from_points_stroke(
                    [
                        ghost.center_top(),
                        mid,
                        egui::pos2(goal.x, goal.y - layer.y / 2.0),
                    ],
                    false,
                    egui::Color32::TRANSPARENT,
                    egui::Stroke::new(1.25, ink.gamma_multiply(release_f)),
                );
                p.add(curve);
            }
            accent_box(p, held, release_f.max(axis_f));
            for (i, ((name, ..), at)) in d.points.iter().zip(&pts).enumerate() {
                let r = 4.0;
                let diamond = vec![
                    *at + egui::vec2(0.0, -r),
                    *at + egui::vec2(r, 0.0),
                    *at + egui::vec2(0.0, r),
                    *at + egui::vec2(-r, 0.0),
                ];
                match i {
                    1 => p.add(egui::Shape::convex_polygon(
                        diamond,
                        color::accent_300().gamma_multiply(points_f),
                        egui::Stroke::NONE,
                    )),
                    _ => p.add(egui::Shape::closed_line(
                        diamond,
                        egui::Stroke::new(1.25, theme::text::strong().gamma_multiply(points_f)),
                    )),
                };
                if i == 0 || i + 1 == pts.len() {
                    p.text(
                        *at + egui::vec2(0.0, 8.0),
                        egui::Align2::CENTER_TOP,
                        name,
                        egui::FontId::proportional(ui::SMALL_PT),
                        theme::text::faint().gamma_multiply(points_f),
                    );
                }
            }
        }
        FollowRange::Parent => {
            let parent = rect.shrink2(egui::vec2(48.0, 12.0));
            ui::dashed_rect(
                p,
                parent,
                egui::Stroke::new(1.0, theme::text::muted().gamma_multiply(range_f)),
            );
            let start = egui::Rect::from_min_size(parent.min + egui::vec2(8.0, 8.0), layer);
            let stop = match d.axis {
                ScrollAxis::Vertical => egui::Rect::from_min_size(
                    egui::pos2(start.left(), parent.bottom() - 8.0 - layer.y),
                    layer,
                ),
                ScrollAxis::Horizontal => egui::Rect::from_min_size(
                    egui::pos2(parent.right() - 8.0 - layer.x, start.top()),
                    layer,
                ),
                _ => egui::Rect::from_min_size(parent.max - layer - egui::vec2(8.0, 8.0), layer),
            };
            p.extend(egui::Shape::dotted_line(
                &[start.center(), stop.center()],
                ink.gamma_multiply(axis_f),
                4.0,
                0.8,
            ));
            accent_box(p, start, 1.0);
            // Where it stops is where it is let go, at the parent's edge.
            released(p, start, stop, d.release, range_f.max(release_f), release_f);
        }
        _ => {
            let box_ = egui::Rect::from_center_size(c, layer);
            accent_box(p, box_, 1.0);
            for d in dirs {
                let a = c + egui::vec2(d.x * (layer.x / 2.0 + 6.0), d.y * (layer.y / 2.0 + 6.0));
                let b = a + *d * 12.0;
                match dirs.len() {
                    2 => arrow(p, a, b, ink.gamma_multiply(axis_f)),
                    _ => {
                        p.line_segment([a, b], egui::Stroke::new(1.25, ink.gamma_multiply(axis_f)));
                    }
                }
            }
            // Free and staying, nothing settles: no ghost to draw.
            if d.release != Release::Stays {
                let let_go = box_.translate(egui::vec2(64.0, 16.0));
                released(p, box_, let_go, d.release, release_f, release_f);
            }
        }
    }
}

/// Where the *Snap points* drawing settles the layer let go at `let_go` between
/// the points `start` and `next`, as the player's release does: it stays, goes
/// back to where it is drawn, or snaps to whichever point is nearer.
fn points_settle(
    release: Release,
    start: egui::Pos2,
    let_go: egui::Pos2,
    next: egui::Pos2,
) -> egui::Pos2 {
    match release {
        Release::Stays => let_go,
        Release::Returns => start,
        Release::Snaps if let_go.distance(next) < let_go.distance(start) => next,
        Release::Snaps => start,
    }
}

/// Where a release leaves the layer let go at `let_go`: staying, there, as the
/// layer; else a ghost there and an arrow back to `home`, where it is drawn.
/// `ghost_f` and `arrow_f` are what each keeps of its ink.
fn released(
    p: &egui::Painter,
    home: egui::Rect,
    let_go: egui::Rect,
    release: Release,
    ghost_f: f32,
    arrow_f: f32,
) {
    match release {
        Release::Stays => accent_box(p, let_go, ghost_f),
        Release::Returns | Release::Snaps => {
            ui::dashed_rect(
                p,
                let_go,
                egui::Stroke::new(1.0, theme::text::muted().gamma_multiply(ghost_f)),
            );
            let from = let_go.center_top();
            let to = home.center_top();
            let mid = from + (to - from) * 0.5 - egui::vec2(0.0, 14.0);
            p.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                [from, mid, to],
                false,
                egui::Color32::TRANSPARENT,
                egui::Stroke::new(1.25, theme::text::muted().gamma_multiply(arrow_f)),
            ));
        }
    }
}

/// The dragging drawing's readout.
pub(super) fn dragging_sentence(d: &DragPicture<'_>) -> String {
    let way = match d.axis {
        ScrollAxis::Vertical => "up and down",
        ScrollAxis::Horizontal => "sideways",
        _ => "any way",
    };
    let mut s = format!("Follows the drag {way}");
    if d.range == FollowRange::Parent {
        s.push_str(" inside its parent");
    }
    let names: Vec<&str> = d.points.iter().map(|(n, ..)| n.as_str()).collect();
    match (d.release, names.as_slice()) {
        (Release::Stays, _) if d.range == FollowRange::Free => {
            s.push_str(" and stays where it is let go")
        }
        (Release::Stays, _) => s.push_str(" and stays where it is let go, within its range"),
        (Release::Returns, _) => s.push_str(" and goes back where it is drawn"),
        // Its points all removed, the drawn place is the one left to snap to.
        (Release::Snaps, [a]) => s.push_str(&format!(" and snaps back to {a}")),
        (Release::Snaps, [a, b]) => s.push_str(&format!(" and snaps to the nearer of {a} and {b}")),
        (Release::Snaps, n) => s.push_str(&format!(
            " and snaps to the nearest of its {} points",
            n.len()
        )),
    }
    s
}

// --- the overlay's place ---------------------------------------------------------

/// The overlay positions on the place well's dots, in screen order; the middle
/// row's sides are none.
pub(super) const PLACE_DOTS: [Option<OverlayPosition>; 9] = [
    Some(OverlayPosition::TopLeft),
    Some(OverlayPosition::TopCentre),
    Some(OverlayPosition::TopRight),
    None,
    Some(OverlayPosition::Centre),
    None,
    Some(OverlayPosition::BottomLeft),
    Some(OverlayPosition::BottomCentre),
    Some(OverlayPosition::BottomRight),
];

/// The stand-in screen in the place well, in the well's space.
pub(super) fn place_screen(size: egui::Vec2) -> egui::Rect {
    egui::Rect::from_center_size((size / 2.0).to_pos2(), egui::vec2(56.0, size.y - 16.0))
}

/// The overlay's box in the place well, in the well's space: at its place, or
/// for *Manual* off to one side, not to scale.
pub(super) fn place_box(size: egui::Vec2, at: OverlayPosition) -> egui::Rect {
    let s = place_screen(size);
    match at {
        OverlayPosition::Manual { .. } => egui::Rect::from_min_size(
            s.min + egui::vec2(s.width() * 0.4, 12.0),
            egui::vec2(s.width() * 0.5, s.height() * 0.3),
        ),
        other => overlay_box(s, other),
    }
}

/// The dot an arrow press moves to from dot `from` ([`PLACE_DOTS`]), `dx`
/// across and `dy` down: over a side the middle row has none of, on to the
/// next row; at the grid's edge, or with nothing that way, it stays.
pub(super) fn place_step(from: usize, dx: i8, dy: i8) -> usize {
    let (mut col, mut row) = ((from % 3) as i8, (from / 3) as i8);
    loop {
        let (c, r) = (col + dx, row + dy);
        if !(0..3).contains(&c) || !(0..3).contains(&r) || (dx == 0 && dy == 0) {
            return from;
        }
        (col, row) = (c, r);
        let i = (row * 3 + col) as usize;
        if PLACE_DOTS[i].is_some() {
            return i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic(family: Family) -> ActionPicture {
        ActionPicture {
            family,
            from: "Cart".into(),
            to: "Checkout".into(),
        }
    }

    /// A push says who pushes whom, which way, and its timing.
    #[test]
    fn a_push_reads_as_the_design_says() {
        let t = timing_words(
            Timing::Ease {
                curve: mastik_core::prototype::Easing::EaseOut,
                ms: 300,
            },
            None,
        );
        let s = tile_sentence(
            &pic(Family::Screen),
            TransitionKind::Push,
            Direction::Left,
            &t,
        );
        assert_eq!(
            s,
            "Checkout pushes Cart out to the left over 300 ms, easing out"
        );
    }

    /// Smart animate says what the player does with the unpaired layers: they
    /// fade with no side and slide toward one; a state changes the same way
    /// under every kind but *Instant*.
    /// flip: `tile_sentence` reading smart animate's side as none → fails at
    /// "slide toward the side"; reading a state's dissolve as a fade → fails at
    /// "a state morphs".
    #[test]
    fn smart_animate_and_a_state_read_as_they_play() {
        let screen = pic(Family::Screen);
        let s = |p: &ActionPicture, k, d| tile_sentence(p, k, d, "over 300 ms");
        assert_eq!(
            s(&screen, TransitionKind::SmartAnimate, Direction::None),
            "Layers in both Cart and Checkout move; the rest fade"
        );
        assert_eq!(
            s(&screen, TransitionKind::SmartAnimate, Direction::Left),
            "Layers in both Cart and Checkout move; the rest slide to the left",
            "slide toward the side"
        );
        assert_eq!(
            s(
                &pic(Family::State),
                TransitionKind::Dissolve,
                Direction::None
            ),
            "Layers in both states move to Checkout; the rest fade",
            "a state morphs"
        );
    }

    /// A move in toward the top comes in from the bottom; smart animate says no timing.
    #[test]
    fn a_move_comes_from_the_far_side() {
        let o = pic(Family::Overlay {
            position: OverlayPosition::BottomCentre,
            closing: false,
            swap: false,
        });
        let s = tile_sentence(
            &o,
            TransitionKind::MoveIn,
            Direction::Up,
            "over 240 ms, easing out",
        );
        assert_eq!(
            s,
            "Checkout moves in from the bottom over 240 ms, easing out"
        );
        let s = tile_sentence(
            &pic(Family::State),
            TransitionKind::SmartAnimate,
            Direction::None,
            "x",
        );
        assert_eq!(s, "Layers in both states move to Checkout; the rest fade");
    }

    fn reach(name: &str, overlay: bool) -> Reach {
        Reach {
            name: name.into(),
            overlay,
            conditional: false,
            lit: true,
        }
    }

    /// The diagram's readout names where the layer goes, then the rest.
    #[test]
    fn the_diagram_says_where_the_layer_leads() {
        let leads = Leads {
            reaches: vec![reach("Checkout", false), reach("Promo sheet", true)],
            leaves: vec![],
            here: 2,
            missing: 1,
        };
        assert_eq!(
            interactions_sentence("Pay", &leads),
            "Pay goes to Checkout and opens Promo sheet; 2 more change state here; 1 target is missing"
        );
        assert_eq!(leads.chip(), 2);
    }

    /// Places past the third are places, not actions on this screen; Back
    /// leaves; one more is singular; nothing but gone targets says so.
    /// flip: `interactions_sentence` leaving out the places past the third →
    /// fails at "more places".
    #[test]
    fn the_readout_counts_places_and_leaving_apart() {
        let five = Leads {
            reaches: ["A", "B", "C", "D", "E"].map(|n| reach(n, false)).to_vec(),
            leaves: vec!["goes back"],
            here: 1,
            missing: 0,
        };
        assert_eq!(
            interactions_sentence("Pay", &five),
            "Pay goes to A, goes to B, goes to C, goes back and leads to 2 more places; \
             1 more changes state here",
            "more places"
        );
        assert_eq!(
            five.chip(),
            2 + 1 + 1,
            "the chip counts all it does not draw"
        );
        let gone = Leads {
            missing: 1,
            ..Leads::default()
        };
        assert_eq!(
            interactions_sentence("Pay", &gone),
            "Pay's 1 target is missing"
        );
        assert!(Leads::default().is_empty());
    }

    /// An overlay moves as the player moves it: in from the far side of its
    /// direction, a move out arriving from the side it names, and closing back
    /// the way it came, or at once under *Instant* and *Smart animate*; the
    /// arrow and the sentence say the same.
    /// flip: `overlay_motion` closing a move in toward its side → fails at
    /// "a move in leaves the way it came".
    #[test]
    fn an_overlay_moves_as_the_player_moves_it() {
        use TransitionKind as K;
        let end_x = |k, closing, t| overlay_motion(k, Direction::Left, closing, t).0.x;
        // Opening a move in toward the left: from the right, to its place.
        assert_eq!(end_x(K::MoveIn, false, 0.0), 1.0);
        assert_eq!(end_x(K::MoveIn, false, 1.0), 0.0);
        // Opening a move out toward the left: from the left.
        assert_eq!(
            end_x(K::MoveOut, false, 0.0),
            -1.0,
            "a move out arrives from its side"
        );
        // Closing a move in: back out to the right, the way it came.
        assert_eq!(
            end_x(K::MoveIn, true, 1.0),
            1.0,
            "a move in leaves the way it came"
        );
        assert_eq!(end_x(K::Push, true, 1.0), 1.0);
        // Closing a move out: out to the left, the side it names.
        assert_eq!(end_x(K::MoveOut, true, 1.0), -1.0);
        let o = |closing| ActionPicture {
            family: Family::Overlay {
                position: OverlayPosition::Centre,
                closing,
                swap: false,
            },
            from: "Cart".into(),
            to: "Menu".into(),
        };
        assert_eq!(
            tile_sentence(&o(true), K::MoveIn, Direction::Left, "over 1 ms"),
            "The overlay on top moves out to the right over 1 ms"
        );
        assert_eq!(
            tile_sentence(&o(false), K::MoveOut, Direction::Left, "over 1 ms"),
            "Menu moves in from the left over 1 ms"
        );
        assert_eq!(
            tile_sentence(&o(false), K::SmartAnimate, Direction::None, "x"),
            "Menu opens at once",
            "an overlay pairs no layers"
        );
        // A smart-animate or instant close rests with the overlay gone.
        for k in [K::SmartAnimate, K::Instant] {
            assert_eq!(
                overlay_motion(k, Direction::None, true, 1.0).1,
                0.0,
                "{k:?} closed"
            );
            assert_eq!(
                overlay_motion(k, Direction::None, false, 1.0).1,
                1.0,
                "{k:?} open"
            );
        }
    }

    /// The arrows step between the seven places, over the middle row's sides.
    #[test]
    fn the_arrows_step_over_the_missing_sides() {
        assert_eq!(
            place_step(0, 0, 1),
            6,
            "top left down skips the missing side"
        );
        assert_eq!(place_step(4, 1, 0), 4, "the centre has no side to step to");
        assert_eq!(place_step(1, 0, 1), 4);
        assert_eq!(place_step(8, 1, 0), 8, "the edge stays");
        assert_eq!(place_step(7, -1, 0), 6);
    }

    /// No picture panics on a degenerate input: a zero-size tile, empty names,
    /// points that coincide, a drag with only its drawn point.
    #[test]
    fn degenerate_pictures_paint_without_panicking() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let p = ui.painter();
            let zero = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::ZERO);
            let pic = ActionPicture {
                family: Family::Scroll,
                from: String::new(),
                to: String::new(),
            };
            for t in [None, Some(-0.3), Some(1.4)] {
                paint_action_tile(p, zero, &pic, TransitionKind::Push, Direction::None, t);
            }
            paint_interactions(p, zero, "", egui::Rect::ZERO, &Leads::default());
            let same = [("A".to_string(), 5.0, 5.0), ("B".to_string(), 5.0, 5.0)];
            let one = [("A".to_string(), 0.0, 0.0)];
            for points in [&same[..], &one[..]] {
                for range in [FollowRange::Free, FollowRange::Parent, FollowRange::Points] {
                    let d = DragPicture {
                        axis: ScrollAxis::Both,
                        range,
                        release: Release::Snaps,
                        points,
                    };
                    paint_dragging(p, zero, &d, Some(DragPart::Release));
                }
            }
        });
    }

    /// Snapping with only the drawn place left snaps back to it.
    #[test]
    fn a_snap_with_no_points_snaps_back() {
        let one = [("Start".to_string(), 0.0, 0.0)];
        let d = DragPicture {
            axis: ScrollAxis::Vertical,
            range: FollowRange::Free,
            release: Release::Snaps,
            points: &one,
        };
        assert_eq!(
            dragging_sentence(&d),
            "Follows the drag up and down and snaps back to Start"
        );
    }

    /// The scrolling readout follows the axis and the snap's edge, and the
    /// drawing lands a child only while the frame scrolls.
    /// flip: `land_line` reading the stored snap of a frame that does not
    /// scroll → fails at "no landing without a scroll".
    #[test]
    fn the_scrolling_readout_follows_axis_and_snap() {
        let pinned = ["Top bar".to_string()];
        let s = ScrollPicture {
            axis: ScrollAxis::Vertical,
            snap: Snap::Children,
            align: SnapAlign::Start,
            pinned: &pinned,
        };
        assert_eq!(
            scrolling_sentence(&s),
            "Scrolls up and down; each child lands at the top. Top bar stays put"
        );
        let v = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(60.0, 100.0));
        assert!(
            land_line(&s, v).is_some(),
            "a scrolling frame lands a child"
        );
        let still = ScrollPicture {
            axis: ScrollAxis::None,
            ..s
        };
        assert_eq!(
            scrolling_sentence(&still),
            "Does not scroll. Top bar stays put"
        );
        assert_eq!(land_line(&still, v), None, "no landing without a scroll");
    }

    /// Under *Snap points* the drawing settles the layer where the player's
    /// release leaves it: where let go, back at the start, or on the nearer.
    /// flip: `points_settle` answering the second point for every snap →
    /// fails at "nearer the start".
    #[test]
    fn snap_points_settle_where_the_release_leaves_the_layer() {
        let (start, let_go, next) = (
            egui::pos2(0.0, 0.0),
            egui::pos2(60.0, 0.0),
            egui::pos2(100.0, 0.0),
        );
        let at = |r, let_go| points_settle(r, start, let_go, next);
        assert_eq!(at(Release::Stays, let_go), let_go, "stays where let go");
        assert_eq!(at(Release::Returns, let_go), start, "goes back");
        assert_eq!(at(Release::Snaps, let_go), next, "snaps to the nearer");
        let early = egui::pos2(40.0, 0.0);
        assert_eq!(at(Release::Snaps, early), start, "nearer the start");
    }

    /// Snapping between two points names both.
    #[test]
    fn a_two_point_snap_names_both() {
        let pts = [
            ("Open".to_string(), 0.0, 0.0),
            ("Closed".to_string(), -240.0, 0.0),
        ];
        let d = DragPicture {
            axis: ScrollAxis::Horizontal,
            range: FollowRange::Points,
            release: Release::Snaps,
            points: &pts,
        };
        assert_eq!(
            dragging_sentence(&d),
            "Follows the drag sideways and snaps to the nearer of Open and Closed"
        );
    }

    /// The place well offers seven places and no middle-row sides.
    #[test]
    fn the_place_well_has_seven_dots() {
        assert_eq!(PLACE_DOTS.iter().filter(|d| d.is_some()).count(), 7);
        assert!(PLACE_DOTS[3].is_none() && PLACE_DOTS[5].is_none());
    }

    /// Two long corner names on an action tile keep apart and inside the tile;
    /// a lone long name gets the whole width.
    /// flip: `corner_labels` giving each name the whole width → fails at "keep apart".
    #[test]
    fn long_corner_names_keep_apart() {
        let ctx = crate::theme::test_context();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let p = ui.painter();
            let tile = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(236.0, 120.0));
            let inner = tile.shrink(ui::TILE_INSET);
            let (from, to) = ("Shopping cart overview", "Order confirmation page");
            let (l, r) = corner_labels(p, tile, from, to);
            assert!(l.max.x < r.min.x, "keep apart: {l:?} {r:?}");
            assert!(l.min.x >= inner.min.x - 0.5 && r.max.x <= inner.max.x + 0.5);
            let (lone, _) = corner_labels(p, tile, "State=Default, Size=Large", "");
            assert!(
                lone.width() > inner.width() / 2.0,
                "a lone name takes the width"
            );
            assert!(lone.max.x <= inner.max.x + 0.5, "and stays in the tile");
        });
    }
}
