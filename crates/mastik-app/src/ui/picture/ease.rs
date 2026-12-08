//! The ease graph and the motion thumbnails, with the round handles and grab cursor every
//! graph in the app shares.

use super::*;

// --- graph handles and the ease graph ----------------------------------------

/// How near the pointer must be to a graph's handle to take it: the image
/// Curves graph's points and an [`ease_graph`]'s Bézier handles.
pub const HANDLE_HIT_R: f32 = 7.0;
/// A graph's round handle, its radius.
pub const HANDLE_R: f32 = 3.5;

/// A graph handle's fill: the accent while it is held, the card's ground otherwise.
pub fn handle_fill(held: bool) -> egui::Color32 {
    match held {
        true => color::accent_400(),
        false => color::card(),
    }
}

/// A graph handle's edge.
pub fn handle_edge() -> egui::Stroke {
    egui::Stroke::new(1.5, theme::text::strong())
}

/// A graph's cursor over its handles: a closed hand while one is dragged, an
/// open one over a handle that can be taken.
pub fn handle_cursor(ctx: &egui::Context, dragging: bool, over: bool) {
    if dragging {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if over {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
}

/// An [`ease_graph`]'s height, its graph's inset from its ground, and the lane
/// under the graph where a dot moves as the motion would.
pub const EASE_GRAPH_H: f32 = 96.0;
const EASE_GRAPH_PAD: f32 = 8.0;
const EASE_LANE_H: f32 = 12.0;
/// How long the playing dot rests at its end before it plays again.
const EASE_REST_MS: f64 = 600.0;
/// How many pieces an [`ease_graph`]'s curve is drawn in.
const EASE_STEPS: usize = 96;
/// How long a curve or steps plays when it has no duration of its own: a key's
/// segment lasts until the next key, which the graph does not know.
const EASE_PLAY_MS: f64 = 600.0;
/// How far a cubic handle's y may go, typed or dragged: room for a curve that
/// overshoots its target or dips under its start, without losing the graph's
/// scale. Its x stays within 0..=1, as CSS requires.
pub const CUBIC_Y: std::ops::RangeInclusive<f64> = -2.0..=3.0;

/// A handle drag on an [`ease_graph`]: the handle (0 is P1, 1 is P2), the points
/// it began from and holds now, and the graph's value range when it began, kept
/// so the graph does not rescale under the pointer.
#[derive(Clone, Copy)]
struct EaseDrag {
    handle: usize,
    base: [f64; 4],
    live: [f64; 4],
    lo: f64,
    hi: f64,
}

/// The cubic an [`ease_graph`] keyed `id` was dragged to last frame, while the
/// drag lasts: what fields drawn above the graph show meanwhile.
pub fn ease_graph_held(ctx: &egui::Context, id: egui::Id) -> Option<[f64; 4]> {
    let drag = ctx.data(|d| d.get_temp::<Option<EaseDrag>>(id.with("drag")));
    drag.flatten()
        .filter(|_| ctx.is_being_dragged(id))
        .map(|d| d.live)
}

/// Where the [`ease_graph`] keyed `id` had its motion last frame, 0 at the
/// start and 1 at the end (a spring's overshoot past it), or `None` at rest: the
/// one clock a picture over the graph plays on, held values included.
pub fn ease_graph_progress(ctx: &egui::Context, id: egui::Id) -> Option<f64> {
    ctx.data(|d| d.get_temp::<Option<f64>>(id.with("progress")))
        .flatten()
}

/// Play the [`ease_graph`] keyed `id` this frame as if under the pointer: a
/// picture drawn before it is hovered. Asked each frame it should play.
pub fn ease_graph_play(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(id.with("asked"), true));
}

/// An ease drawn as its value over time in the accent, the target dashed so an
/// overshoot shows, over a lane where a dot moves as the motion would; under the
/// pointer both dots play, rest at the end and play again. A curve shows its
/// two Bézier handles; a drag of one reshapes the graph live and answers the
/// cubic on release, for the caller to commit as one step. A spring's and
/// steps' graphs are read only. `ms` is a curve's duration, `None` for a key's.
pub fn ease_graph(
    ui: &mut egui::Ui,
    id: egui::Id,
    ease: mastik_core::motion::Ease,
    ms: Option<f64>,
    w: f32,
) -> Option<mastik_core::prototype::Easing> {
    use mastik_core::motion::Ease;
    use mastik_core::motion::eval::{segment_progress, settle_ms};
    use mastik_core::prototype::Easing;
    let ctx = ui.ctx().clone();
    let curve = match ease {
        Ease::Curve(c) => Some(c),
        _ => None,
    };
    let editable = curve.is_some() && ui.is_enabled();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, EASE_GRAPH_H), egui::Sense::hover());
    // The bare flag: `Sense::drag()` adds `FOCUSABLE`, a tab stop no key can use.
    let sense = match editable {
        true => egui::Sense::DRAG,
        false => egui::Sense::hover(),
    };
    let resp = ui.interact(rect, id, sense);
    let graph = egui::Rect::from_min_max(
        rect.min + egui::Vec2::splat(EASE_GRAPH_PAD),
        egui::pos2(
            rect.right() - EASE_GRAPH_PAD,
            rect.bottom() - 2.0 * EASE_GRAPH_PAD - EASE_LANE_H,
        ),
    );
    let lane = egui::Rect::from_min_max(
        egui::pos2(graph.left(), graph.bottom() + EASE_GRAPH_PAD),
        egui::pos2(graph.right(), rect.bottom() - EASE_GRAPH_PAD),
    );
    let total = match ease {
        Ease::Spring { .. } => settle_ms(&ease).unwrap_or(0.0),
        _ => ms.unwrap_or(EASE_PLAY_MS),
    }
    .max(1.0);
    let samples = |e: &Ease| -> Vec<f64> {
        (0..=EASE_STEPS)
            .map(|i| segment_progress(e, total * i as f64 / EASE_STEPS as f64, total))
            .collect()
    };
    // Room for an overshoot past the target or under the start, and for handles.
    let fit = |vals: &[f64], pts: Option<[f64; 4]>| {
        let ys = pts.map_or([0.0; 2], |p| [p[1], p[3]]);
        vals.iter()
            .chain(&ys)
            .fold((0.0_f64, 1.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
    };
    let y_in = |(lo, hi): (f64, f64), v: f64| {
        graph.bottom() - ((v - lo) / (hi - lo).max(1e-6)) as f32 * graph.height()
    };
    let x_in = |f: f64| graph.left() + f as f32 * graph.width();
    let at_rest = curve.map(Easing::control_points);
    let rest_range = fit(&samples(&ease), at_rest);
    let hit = |pts: [f64; 4], range: (f64, f64), pos: egui::Pos2| {
        (0..2)
            .map(|h| {
                let c = egui::pos2(x_in(pts[2 * h]), y_in(range, pts[2 * h + 1]));
                (h, c.distance(pos))
            })
            .filter(|(_, d)| *d <= HANDLE_HIT_R)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    };

    let drag_id = id.with("drag");
    // A drag outlives its gesture only in the data (a popover closed under it).
    let mut drag = ctx
        .data(|d| d.get_temp::<Option<EaseDrag>>(drag_id))
        .flatten()
        .filter(|_| editable && (resp.dragged() || resp.drag_stopped()));
    let mut dropped = None;
    if let Some(base) = at_rest.filter(|_| editable && resp.drag_started()) {
        let origin = ctx
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos());
        drag = origin
            .and_then(|o| hit(base, rest_range, o))
            .map(|handle| EaseDrag {
                handle,
                base,
                live: base,
                lo: rest_range.0,
                hi: rest_range.1,
            });
    }
    // The range the graph is drawn in: the drag's, held while it lasts.
    let mut range = None;
    if let Some(d) = drag.as_mut()
        && (resp.dragged() || resp.drag_stopped())
    {
        range = Some((d.lo, d.hi));
        if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
            let span = (d.hi - d.lo).max(1e-6);
            let x = f64::from((pos.x - graph.left()) / graph.width().max(1.0));
            let y = d.lo + f64::from((graph.bottom() - pos.y) / graph.height().max(1.0)) * span;
            let two = |v: f64| (v * 100.0).round() / 100.0;
            d.live[2 * d.handle] = two(x.clamp(0.0, 1.0));
            d.live[2 * d.handle + 1] = two(y.clamp(*CUBIC_Y.start(), *CUBIC_Y.end()));
        }
    }
    // Escape gives the drag up; a release answers it, if it moved the curve.
    if drag.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        drag = None;
        range = None;
    } else if resp.drag_stopped()
        && let Some(d) = drag.take()
        && d.live != d.base
    {
        dropped = Some(d.live);
    }
    // The drag's curve, or on release the one answered, which the caller writes
    // this frame; else the ease as it stands.
    let moved = drag.map(|d| d.live).or(dropped);
    let shown = moved.map_or(ease, |p| Ease::Curve(Easing::Cubic(p)));
    let shown_pts = moved.or(at_rest);
    let vals = samples(&shown);
    let range = range.unwrap_or_else(|| fit(&vals, shown_pts));
    let y_of = |v: f64| y_in(range, v);
    let lane_x = |v: f64| {
        lane.left() + ((v - range.0) / (range.1 - range.0).max(1e-6)) as f32 * lane.width()
    };

    let over = editable
        && drag.is_none()
        && resp
            .hover_pos()
            .zip(shown_pts)
            .is_some_and(|(p, pts)| hit(pts, range, p).is_some());
    handle_cursor(&ctx, drag.is_some(), over);

    let p = ui.painter_at(rect);
    p.rect_filled(rect, egui::CornerRadius::same(BUTTON_R), color::field());
    let rule = egui::Stroke::new(1.0, color::divider());
    let spring = matches!(shown, Ease::Spring { .. });
    p.extend(egui::Shape::dashed_line(
        &[
            egui::pos2(graph.left(), y_of(1.0)),
            egui::pos2(graph.right(), y_of(1.0)),
        ],
        rule,
        3.0,
        3.0,
    ));
    // A curve's handles: an arm from each end to its control point.
    let arms = shown_pts.map(|pts| {
        let p1 = egui::pos2(x_in(pts[0]), y_of(pts[1]));
        let p2 = egui::pos2(x_in(pts[2]), y_of(pts[3]));
        let arm = egui::Stroke::new(1.0, theme::text::muted());
        p.line_segment([egui::pos2(x_in(0.0), y_of(0.0)), p1], arm);
        p.line_segment([egui::pos2(x_in(1.0), y_of(1.0)), p2], arm);
        [p1, p2]
    });
    let line: Vec<egui::Pos2> = vals
        .iter()
        .enumerate()
        .map(|(i, v)| egui::pos2(x_in(i as f64 / EASE_STEPS as f64), y_of(*v)))
        .collect();
    let ink = color::accent_400();
    p.add(egui::Shape::line(line, egui::Stroke::new(2.0, ink)));
    if let Some(arms) = arms {
        for (i, c) in arms.into_iter().enumerate() {
            let held = drag.is_some_and(|d| d.handle == i);
            p.circle(c, HANDLE_R, handle_fill(held), handle_edge());
        }
    }
    // The lane: a track from where it starts to where it lands; a spring's
    // landing ticked, dotted, as the point it overshoots.
    let mid = lane.center().y;
    p.line_segment(
        [egui::pos2(lane.left(), mid), egui::pos2(lane.right(), mid)],
        rule,
    );
    if spring {
        let x = lane_x(1.0);
        p.extend(egui::Shape::dotted_line(
            &[egui::pos2(x, lane.top()), egui::pos2(x, lane.bottom())],
            theme::text::faint(),
            3.0,
            0.75,
        ));
    }
    // Played under the pointer, from when the pointer came or the ease changed;
    // a drag reshapes the curve without starting it over.
    let key = id.with("play");
    let now = ui.input(|i| i.time);
    // A picture drawn above the graph asks this frame ([`ease_graph_play`]).
    let asked = ctx.data_mut(|d| d.remove_temp::<bool>(id.with("asked")).unwrap_or(false));
    let played = match resp.hovered() || drag.is_some() || asked {
        true => {
            let kept = ctx.data(|d| d.get_temp::<(f64, Ease, f64)>(key));
            let start = match kept {
                Some((s, e, t)) if (e == shown && t == total) || drag.is_some() => s,
                _ => now,
            };
            ctx.data_mut(|d| d.insert_temp(key, (start, shown, total)));
            ctx.request_repaint();
            Some(((now - start) * 1000.0 % (total + EASE_REST_MS)).min(total))
        }
        false => {
            ctx.data_mut(|d| d.remove::<(f64, Ease, f64)>(key));
            None
        }
    };
    let edge = egui::Stroke::new(1.5, color::field());
    // A spring runs until it settles: said in the graph's lower right, which
    // its curve has left by then, over the curve where an undershoot reaches.
    if spring {
        p.text(
            egui::pos2(graph.right(), graph.bottom()),
            egui::Align2::RIGHT_BOTTOM,
            format!("Settles in {} ms", total.round()),
            egui::FontId::proportional(SMALL_PT),
            theme::text::muted(),
        );
    }
    let at = |ms: f64| segment_progress(&shown, ms, total);
    let progress = played.map(at);
    ctx.data_mut(|d| d.insert_temp(id.with("progress"), progress));
    match played {
        Some(ms) => {
            let v = at(ms);
            p.circle(
                egui::pos2(x_in(ms / total), y_of(v)),
                4.0,
                theme::text::strong(),
                edge,
            );
            p.circle(egui::pos2(lane_x(v), mid), 5.0, ink, edge);
        }
        None => {
            p.circle(egui::pos2(lane_x(0.0), mid), 5.0, ink, edge);
        }
    }
    ctx.data_mut(|d| d.insert_temp(drag_id, drag));
    if over {
        resp.on_hover_text("Drag a handle to shape the curve");
    }
    dropped.map(Easing::Cubic)
}

/// A curve's thumbnail in `rect` (a menu row's glyph column): its shape from the
/// lower left to the upper right in `ink`, squeezed to fit an overshoot.
pub fn paint_ease_thumb(
    p: &egui::Painter,
    rect: egui::Rect,
    curve: mastik_core::prototype::Easing,
    ink: egui::Color32,
) {
    const STEPS: usize = 16;
    let vals: Vec<f64> = (0..=STEPS)
        .map(|i| mastik_core::motion::eval::ease(curve, i as f64 / STEPS as f64))
        .collect();
    paint_value_thumb(p, rect, &vals, ink);
}

/// A spring's thumbnail in `rect`, as [`paint_ease_thumb`] draws a curve's: its
/// value until it settles, squeezed to fit the overshoot, so a bouncy feel
/// shows its bounce in the feel menu.
pub fn paint_spring_thumb(
    p: &egui::Painter,
    rect: egui::Rect,
    spring: mastik_core::motion::Ease,
    ink: egui::Color32,
) {
    use mastik_core::motion::eval::{segment_progress, settle_ms};
    const STEPS: usize = 24;
    let total = settle_ms(&spring).unwrap_or(1000.0).max(1.0);
    let vals: Vec<f64> = (0..=STEPS)
        .map(|i| segment_progress(&spring, total * i as f64 / STEPS as f64, total))
        .collect();
    paint_value_thumb(p, rect, &vals, ink);
}

/// The line both motion thumbnails draw: `vals`, evenly spaced from the left
/// of `rect` to its right, 0 at the bottom and 1 at the top, the whole squeezed
/// to fit whatever passes either.
fn paint_value_thumb(p: &egui::Painter, rect: egui::Rect, vals: &[f64], ink: egui::Color32) {
    let (lo, hi) = vals
        .iter()
        .fold((0.0_f64, 1.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let box_ = rect.shrink(1.5);
    let last = vals.len().saturating_sub(1).max(1) as f32;
    let line = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            egui::pos2(
                box_.left() + i as f32 / last * box_.width(),
                box_.bottom() - ((v - lo) / (hi - lo)) as f32 * box_.height(),
            )
        })
        .collect();
    p.add(egui::Shape::line(line, egui::Stroke::new(1.5, ink)));
}

#[cfg(test)]
mod ease_clock_tests {
    use super::{ease_graph, ease_graph_play, ease_graph_progress};
    use mastik_core::motion::Ease;
    use mastik_core::prototype::Easing;

    /// A picture asking the graph to play starts its clock with the pointer
    /// away, and the graph rests again once nothing asks.
    /// flip: `ease_graph` ignoring `asked` → fails at "a picture plays it".
    #[test]
    fn a_picture_plays_the_graphs_clock() {
        let ctx = crate::theme::test_context();
        let id = egui::Id::unique("clock");
        let frame = |ask: bool, t: f64| {
            let input = egui::RawInput {
                time: Some(t),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                if ask {
                    ease_graph_play(ui.ctx(), id);
                }
                ease_graph(ui, id, Ease::Curve(Easing::Linear), Some(300.0), 200.0);
            });
        };
        frame(false, 0.0);
        assert_eq!(ease_graph_progress(&ctx, id), None, "at rest unasked");
        frame(true, 0.1);
        frame(true, 0.25);
        let at = ease_graph_progress(&ctx, id).expect("a picture plays it");
        assert!(at > 0.0 && at <= 1.0, "partway: {at}");
        frame(false, 0.3);
        assert_eq!(ease_graph_progress(&ctx, id), None, "rests once let go");
    }
}
