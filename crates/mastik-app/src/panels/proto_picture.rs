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
/// A drawn link's weight, and a lit one's.
const LINK_W: f32 = 1.5;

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

/// A pointer's arrow with its tip at `tip`, `s` across.
fn pointer(p: &egui::Painter, tip: egui::Pos2, s: f32, ink: egui::Color32) {
    let pts = [
        (0.0, 0.0),
        (0.0, 1.0),
        (0.27, 0.76),
        (0.47, 1.12),
        (0.62, 1.04),
        (0.43, 0.68),
        (0.76, 0.66),
    ]
    .map(|(x, y)| tip + egui::vec2(x, y) * s);
    p.add(egui::Shape::closed_line(
        pts.to_vec(),
        egui::Stroke::new(1.1, ink),
    ));
}

/// A gesture's mark in `r` (a menu row's glyph column) in `ink`: a pointer on
/// a target, the target dashed for a hover, filled for a press.
pub(super) fn paint_gesture(p: &egui::Painter, r: egui::Rect, g: Gesture, ink: egui::Color32) {
    let s = egui::Stroke::new(1.1, ink);
    let target = egui::Rect::from_min_size(r.min + egui::vec2(0.5, 0.5), egui::vec2(8.0, 8.0));
    let tip = target.center() + egui::vec2(1.0, 1.0);
    let solid = |p: &egui::Painter| p.rect_stroke(target, 1.5, s, egui::StrokeKind::Inside);
    let dashed = |p: &egui::Painter| ui::dashed_rect(p, target.shrink(0.5), s);
    let filled = |p: &egui::Painter| {
        p.rect_filled(target, 1.5, ink.gamma_multiply(0.45));
        solid(p);
    };
    match g {
        Gesture::Click => {
            solid(p);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::DoubleClick => {
            solid(p);
            p.rect_stroke(
                target.translate(egui::vec2(2.0, 2.0)).shrink(2.5),
                1.0,
                s,
                egui::StrokeKind::Inside,
            );
            pointer(p, tip, 7.0, ink);
        }
        Gesture::Press => {
            filled(p);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::PressWhile => {
            filled(p);
            pointer(p, tip, 7.0, ink);
            p.line_segment(
                [
                    egui::pos2(r.left() + 0.5, r.bottom() - 1.0),
                    egui::pos2(r.left() + 6.0, r.bottom() - 1.0),
                ],
                s,
            );
        }
        Gesture::LongPress => {
            solid(p);
            pointer(p, tip, 7.0, ink);
            let c = egui::pos2(r.right() - 3.0, r.top() + 3.0);
            p.circle_stroke(c, 2.6, s);
            p.line_segment([c, c + egui::vec2(0.0, -1.6)], s);
        }
        Gesture::HoverEnter => {
            dashed(p);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::HoverWhile => {
            p.rect_filled(target, 1.5, ink.gamma_multiply(0.3));
            dashed(p);
            pointer(p, tip, 7.0, ink);
        }
        Gesture::HoverLeave => {
            dashed(p);
            pointer(p, target.right_bottom() + egui::vec2(2.0, 1.0), 6.0, ink);
        }
        Gesture::Drag => {
            solid(p);
            p.extend(egui::Shape::dotted_line(
                &[target.center(), r.right_bottom() - egui::vec2(5.0, 5.0)],
                ink,
                2.5,
                0.6,
            ));
            pointer(p, r.right_bottom() - egui::vec2(5.5, 6.5), 6.0, ink);
        }
        Gesture::Swipe => {
            let y = r.center().y - 2.0;
            arrow(
                p,
                egui::pos2(r.right() - 1.0, y),
                egui::pos2(r.left() + 1.0, y),
                ink,
            );
            pointer(p, egui::pos2(r.center().x + 1.0, y + 1.5), 6.0, ink);
        }
        Gesture::Drop => {
            let well = egui::Rect::from_min_max(
                egui::pos2(r.left() + 1.0, r.bottom() - 5.5),
                egui::pos2(r.right() - 1.0, r.bottom() - 0.5),
            );
            ui::dashed_rect(p, well, s);
            arrow(
                p,
                egui::pos2(r.center().x, r.top() + 0.5),
                egui::pos2(r.center().x, well.top() - 1.0),
                ink,
            );
        }
        Gesture::Key => {
            let cap = r.shrink2(egui::vec2(1.0, 2.0));
            p.rect_stroke(cap, 2.5, s, egui::StrokeKind::Inside);
            p.line_segment(
                [
                    egui::pos2(cap.left() + 4.0, cap.bottom() - 3.5),
                    egui::pos2(cap.right() - 4.0, cap.bottom() - 3.5),
                ],
                s,
            );
        }
        Gesture::After => {
            let c = r.center();
            p.circle_stroke(c, 6.0, s);
            p.line_segment([c, c + egui::vec2(0.0, -3.8)], s);
            p.line_segment([c, c + egui::vec2(2.8, 0.0)], s);
        }
        Gesture::Variable => {
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "{x}",
                egui::FontId::proportional(ui::CAPTION_PT),
                ink,
            );
        }
        Gesture::Table => {
            let t = r.shrink(1.5);
            p.rect_stroke(t, 1.5, s, egui::StrokeKind::Inside);
            for f in [1.0 / 3.0, 2.0 / 3.0] {
                let y = t.top() + t.height() * f;
                let x = t.left() + t.width() * f;
                p.line_segment([egui::pos2(t.left(), y), egui::pos2(t.right(), y)], s);
                p.line_segment([egui::pos2(x, t.top()), egui::pos2(x, t.bottom())], s);
            }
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

/// A transition kind's mark in `r`: one screen at once, two crossing for a
/// dissolve, the incoming one filled for a move.
pub(super) fn paint_kind(p: &egui::Painter, r: egui::Rect, k: TransitionKind, ink: egui::Color32) {
    let s = egui::Stroke::new(1.1, ink);
    let fill = ink.gamma_multiply(0.45);
    let phone = egui::vec2(7.0, 12.0);
    let at = |dx: f32| egui::Rect::from_center_size(r.center() + egui::vec2(dx, 0.0), phone);
    let outline = |q: egui::Rect| {
        p.rect_stroke(q, 1.5, s, egui::StrokeKind::Inside);
    };
    let solid = |q: egui::Rect| {
        p.rect_filled(q, 1.5, fill);
        outline(q);
    };
    match k {
        TransitionKind::Instant => outline(at(0.0)),
        TransitionKind::Dissolve => {
            outline(at(-2.0));
            p.rect_filled(at(2.0), 1.5, fill);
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
            p.rect_filled(small, 1.0, ink);
            outline(big);
            p.extend(egui::Shape::dotted_line(
                &[small.center(), big.center()],
                ink,
                2.2,
                0.55,
            ));
        }
        TransitionKind::MoveIn => {
            let q = at(0.0);
            outline(q);
            solid(egui::Rect::from_min_max(
                egui::pos2(q.left(), q.center().y),
                q.max,
            ));
        }
        TransitionKind::MoveOut => {
            let q = at(-2.0);
            solid(q);
            outline(q.translate(egui::vec2(4.0, 0.0)).intersect(r));
        }
        TransitionKind::Push => {
            outline(at(-3.5));
            solid(at(3.5));
        }
        TransitionKind::Slide => {
            outline(at(-2.5));
            solid(at(2.5));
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
    let smart = kind == K::SmartAnimate;
    let instant = kind == K::Instant;
    let base = match &pic.family {
        Family::Screen => match kind {
            K::Instant => format!("{to} replaces {from} at once"),
            K::Dissolve => format!("{to} fades in over {from}"),
            K::SmartAnimate => format!("Layers in both {from} and {to} move; the rest fade"),
            K::MoveIn => format!("{to} moves in {} over {from}", from_side(d)),
            K::MoveOut => format!("{from} moves out {}, showing {to}", toward_side(d)),
            K::Push => format!("{to} pushes {from} out {}", toward_side(d)),
            K::Slide => format!("{to} slides in {} over {from}", from_side(d)),
        },
        Family::Overlay { closing: true, .. } => match kind {
            K::Instant => "Closes the overlay on top at once".into(),
            K::Dissolve => "The overlay on top fades out".into(),
            K::SmartAnimate => {
                "The overlay on top closes; layers in both move, the rest fade".into()
            }
            K::MoveIn | K::Push | K::Slide | K::MoveOut => {
                format!("The overlay on top moves out {}", toward_side(d))
            }
        },
        Family::Overlay { swap, .. } => {
            let s = match kind {
                K::Instant => format!("{to} opens at once"),
                K::Dissolve => format!("{to} fades in"),
                K::SmartAnimate => format!("{to} opens; layers in both move, the rest fade"),
                K::MoveOut => format!("{to} shows as {from} moves out {}", toward_side(d)),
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
            K::SmartAnimate => format!("Layers in both states move to {to}; the rest fade"),
            K::Instant => format!("{from} changes to {to} at once"),
            K::Dissolve => format!("{from} fades to {to}"),
            _ => format!("{from} changes to {to}"),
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
    let corners = |p: &egui::Painter| {
        ui::tile_corner_label(p, rect, egui::Align2::LEFT_TOP, &pic.from);
        ui::tile_corner_label(p, rect, egui::Align2::RIGHT_TOP, &pic.to);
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
            // How far it travels to be off the viewport, along the side it moves toward.
            let off = dv * egui::vec2(SCREEN.x, SCREEN.y);
            let k = match closing {
                true => t,
                false => 1.0 - t,
            };
            let (at, alpha) = match kind {
                K::Dissolve | K::Instant | K::SmartAnimate => {
                    (egui::Vec2::ZERO, 1.0 - k.clamp(0.0, 1.0))
                }
                // A move in comes from the side opposite the one it moves toward.
                K::MoveIn | K::Push | K::Slide if !closing => (-off * k, 1.0),
                _ => (off * k, 1.0),
            };
            twice(&|q, fade| accent_box(q, b.translate(at), fade * alpha));
            edge(p);
            if kind.is_directional() {
                let a = egui::pos2(v.right() + 14.0, v.center().y);
                let len = 14.0;
                arrow(
                    p,
                    a - dv * (len / 2.0),
                    a + dv * (len / 2.0),
                    theme::text::muted(),
                );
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
                theme::text::muted(),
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
                theme::text::muted(),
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

/// The interactions card's head: the layer on a stand-in of its screen, a link
/// to each frame or overlay it leads to in the canvas's link blue, the picked
/// block's links lit, and the actions with no place to go counted in a chip.
/// `layer` is the layer's box in its screen, 0 to 1 each way.
pub(super) fn paint_interactions(
    p: &egui::Painter,
    rect: egui::Rect,
    source: &str,
    layer: egui::Rect,
    reaches: &[Reach],
    more: usize,
) {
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
        let galley = p.layout(
            text.to_owned(),
            egui::FontId::proportional(ui::SMALL_PT),
            ink,
            r.width() + 18.0,
        );
        let mut job_w = galley.size().x;
        if job_w > r.width() + 18.0 {
            job_w = r.width() + 18.0;
        }
        let at = egui::pos2(r.center().x - job_w / 2.0, r.bottom() + 4.0);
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
        p.galley(at, p.layout_job(job), ink);
    };
    label(p, src, source, true);
    let shown = &reaches[..reaches.len().min(REACH_MAX)];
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
        let ink = match r.lit {
            true => color::SELECT,
            false => color::SELECT_DIM,
        };
        let w = if r.lit { LINK_W + 0.5 } else { LINK_W };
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
    p.circle_filled(dot, 3.0, color::SELECT);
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
        let chip = egui::Rect::from_min_size(
            rect.right_bottom() - galley.size() - egui::vec2(14.0, 9.0),
            galley.size() + egui::vec2(8.0, 2.0),
        );
        p.rect_filled(chip, chip.height() / 2.0, theme::color::text_a(23));
        p.galley(
            chip.min + egui::vec2(4.0, 1.0),
            galley,
            theme::text::muted(),
        );
    }
}

/// The interactions diagram's readout: where the layer leads, how many more
/// actions stay on its screen, and how many targets are gone.
pub(super) fn interactions_sentence(
    layer: &str,
    reaches: &[Reach],
    more: usize,
    missing: usize,
) -> String {
    let goes: Vec<String> = reaches
        .iter()
        .map(|r| match r.overlay {
            true => format!("opens {}", r.name),
            false => format!("goes to {}", r.name),
        })
        .collect();
    let mut parts = Vec::new();
    let head = match goes.len() {
        0 => None,
        1 => Some(format!("{layer} {}", goes[0])),
        n => Some(format!(
            "{layer} {} and {}",
            goes[..n - 1].join(", "),
            goes[n - 1]
        )),
    };
    match (head, more) {
        (Some(h), 0) => parts.push(h),
        (Some(h), m) => parts.push(format!("{h}; {m} more act on this screen")),
        (None, 1) => parts.push(format!("{layer} acts on this screen")),
        (None, m) => parts.push(format!("{layer}'s {m} actions act on this screen")),
    }
    let mut s = parts.join("");
    match missing {
        0 => {}
        1 => s.push_str("; 1 target is missing"),
        m => s.push_str(&format!("; {m} targets are missing")),
    }
    s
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
    let land_line = match (s.snap, s.align, across) {
        (Snap::Children, SnapAlign::Centre, false) => Some(v.center().y),
        (Snap::Children, SnapAlign::End, false) => Some(v.bottom() - 6.0),
        (Snap::Children, _, false) => Some(v.top() + 14.0),
        (Snap::Children, SnapAlign::Centre, true) => Some(v.center().x),
        (Snap::Children, SnapAlign::End, true) => Some(v.right() - 5.0),
        (Snap::Children, _, true) => Some(v.left() + 5.0),
        _ => None,
    };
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
    if let Some(at) = land_line {
        let ink = color::SELECT.gamma_multiply(snap_f);
        match across {
            false => arrow(
                p,
                egui::pos2(v.left() - 18.0, at),
                egui::pos2(v.left() - 3.0, at),
                ink,
            ),
            true => arrow(
                p,
                egui::pos2(at, v.top() - 14.0),
                egui::pos2(at, v.top() - 3.0),
                ink,
            ),
        }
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
            // Let go between the first two, it snaps to the nearer: the second.
            let a = pts[0];
            let b = pts[1];
            let ghost_at = a + (b - a) * 0.4 - egui::vec2(0.0, 20.0);
            let to = b - egui::vec2(0.0, 20.0);
            let ghost = egui::Rect::from_center_size(ghost_at, layer);
            let held = egui::Rect::from_center_size(to, layer);
            ui::dashed_rect(
                p,
                ghost,
                egui::Stroke::new(1.0, theme::text::muted().gamma_multiply(release_f)),
            );
            if d.release != Release::Stays {
                let goal = match d.release {
                    Release::Returns => a - egui::vec2(0.0, 20.0),
                    _ => to,
                };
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
            ui::dashed_rect(
                p,
                stop,
                egui::Stroke::new(
                    1.0,
                    theme::text::muted().gamma_multiply(range_f.max(axis_f)),
                ),
            );
            accent_box(p, start, 1.0);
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

    /// The diagram's readout names where the layer goes, then the rest.
    #[test]
    fn the_diagram_says_where_the_layer_leads() {
        let r = |name: &str, overlay| Reach {
            name: name.into(),
            overlay,
            conditional: false,
            lit: true,
        };
        let s = interactions_sentence("Pay", &[r("Checkout", false), r("Promo sheet", true)], 2, 1);
        assert_eq!(
            s,
            "Pay goes to Checkout and opens Promo sheet; 2 more act on this screen; 1 target is missing"
        );
    }

    /// The scrolling readout follows the axis and the snap's edge.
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
}
