//! The stroke glyphs: small pictures of a stroke's dashes, ends, caps, joins, width profile and
//! alignment, drawn in place of their words.

use super::*;

/// A picture of one stroke setting, drawn by [`stroke_glyph`] in place of its
/// word: the stroke popover's cells and ends dropdowns, and the card's position
/// cells.
#[derive(Clone, Copy, Debug)]
pub enum StrokeGlyph<'a> {
    /// A run across the box in `dashes` (on, off… in any unit: rescaled to the
    /// box, a zero on drawn as a dot; empty is solid), wearing `start` and `end`.
    Line {
        dashes: &'a [f64],
        start: mastik_core::Marker,
        end: mastik_core::Marker,
    },
    /// A thick stub ending in `cap` at a dotted line where the path ends,
    /// pointing right when `at_end`, else left.
    Cap {
        cap: mastik_core::kurbo::Cap,
        at_end: bool,
    },
    /// A corner turned as the join turns it.
    Join(mastik_core::kurbo::Join),
    /// A straight run's silhouette under a width profile; `None` is even.
    Profile(Option<&'a mastik_core::profile::WidthProfile>),
    /// A square outline dotted with a heavy ring inside or around it, or a ring
    /// split where the outline runs through it.
    Align(mastik_core::StrokeAlign),
}

impl StrokeGlyph<'_> {
    /// The box each kind is drawn in inside a [`segmented`] cell or a menu row.
    pub fn size(&self) -> egui::Vec2 {
        match self {
            StrokeGlyph::Line { .. } => egui::vec2(30.0, 8.0),
            StrokeGlyph::Cap { .. } => egui::vec2(18.0, 14.0),
            StrokeGlyph::Join(_) => egui::vec2(24.0, 16.0),
            StrokeGlyph::Profile(_) => egui::vec2(34.0, 16.0),
            StrokeGlyph::Align(_) => egui::vec2(16.0, 16.0),
        }
    }
}

/// Paint `glyph` into `rect` in `ink`, scaled to the box. No part overlaps
/// another, so a translucent ink (the dim and disabled tiers) keeps its tones:
/// one, or two where a cap adds its part in half ink.
pub fn stroke_glyph(
    p: &egui::Painter,
    rect: egui::Rect,
    glyph: StrokeGlyph<'_>,
    ink: egui::Color32,
) {
    match glyph {
        StrokeGlyph::Line { dashes, start, end } => glyph_line(p, rect, dashes, start, end, ink),
        StrokeGlyph::Cap { cap, at_end } => glyph_cap(p, rect, cap, at_end, ink),
        StrokeGlyph::Join(join) => {
            let (sx, sy) = (rect.width() / 24.0, rect.height() / 16.0);
            let at = |x: f32, y: f32| rect.min + egui::vec2(x * sx, y * sy);
            // Heavy and narrow, so a round, a bevelled and a mitred corner differ
            // by more than a pixel at cell size.
            let outline =
                corner_outline(at(6.5, 13.5), at(12.0, 5.5), at(17.5, 13.5), 3.0 * sy, join);
            fan_fill(p, outline, ink);
        }
        StrokeGlyph::Profile(profile) => {
            const STEPS: usize = 24;
            let half = rect.height() * 0.3;
            let sides = |t: f64| profile.map_or((1.0, 1.0), |pr| pr.at(t));
            let x = |t: f64| rect.left() + rect.width() * t as f32;
            // Never a hairline point, so a taper's tip still reads.
            let w = |f: f64| half * (f as f32).max(0.06);
            let mut pts: Vec<egui::Pos2> = (0..=STEPS)
                .map(|i| i as f64 / STEPS as f64)
                .map(|t| egui::pos2(x(t), rect.center().y - w(sides(t).0)))
                .collect();
            pts.extend(
                (0..=STEPS)
                    .rev()
                    .map(|i| i as f64 / STEPS as f64)
                    .map(|t| egui::pos2(x(t), rect.center().y + w(sides(t).1))),
            );
            // Fanned from the widest top point, which sees the whole silhouette.
            let widest = (0..=STEPS)
                .min_by(|a, b| pts[*a].y.total_cmp(&pts[*b].y))
                .unwrap_or(0);
            pts.rotate_left(widest);
            fan_fill(p, pts, ink);
        }
        StrokeGlyph::Align(align) => {
            use mastik_core::StrokeAlign;
            let u = rect.width() / 16.0;
            // The square outline from `EDGE` to `16 - EDGE`, and a band `BAND`
            // thick inside, across or around it.
            const EDGE: f32 = 3.5;
            const BAND: f32 = 3.0;
            let square = |inset: f32| {
                egui::Rect::from_min_max(
                    rect.min + egui::vec2(inset, inset) * u,
                    rect.min + egui::vec2(16.0 - inset, 16.0 - inset) * u,
                )
            };
            match align {
                StrokeAlign::Inside => {
                    ring(p, square(EDGE), BAND * u, ink);
                    dotted_square(p, square(EDGE - 0.5), u, ink);
                }
                StrokeAlign::Outside => {
                    ring(p, square(EDGE - BAND), BAND * u, ink);
                    dotted_square(p, square(EDGE + 0.5), u, ink);
                }
                // Split where the outline runs, so the gap draws it: a line laid
                // over the band would darken a translucent ink.
                StrokeAlign::Center => {
                    let half = (BAND - 1.0) / 2.0;
                    ring(p, square(EDGE - BAND / 2.0), half * u, ink);
                    ring(p, square(EDGE + 0.5), half * u, ink);
                }
            }
        }
    }
}

/// A [`StrokeGlyph::Line`]: the run's weight a quarter of the box's height, the
/// markers seven-eighths of it, as the canvas draws a marker three widths long.
fn glyph_line(
    p: &egui::Painter,
    rect: egui::Rect,
    dashes: &[f64],
    start: mastik_core::Marker,
    end: mastik_core::Marker,
    ink: egui::Color32,
) {
    let w = rect.height() / 4.0;
    let h = w / 2.0;
    let m = rect.height() * 0.875;
    let cy = rect.center().y;
    let a = rect.left() + glyph_marker(p, rect.left(), -1.0, cy, h, m, start, ink);
    let b = rect.right() - glyph_marker(p, rect.right(), 1.0, cy, h, m, end, ink);
    if b <= a {
        return;
    }
    // A run's end that meets an open arrow takes its point, so the two fill flush.
    let point = |x: f32, dir: f32, marker| match marker {
        mastik_core::Marker::OpenArrow => Some(egui::pos2(x + dir * h / OPEN_ARROW_TAN, cy)),
        _ => None,
    };
    let run = |p: &egui::Painter, s: f32, e: f32| {
        let mut pts = vec![egui::pos2(s, cy + h)];
        if (s - a).abs() < 1e-3
            && let Some(q) = point(s, -1.0, start)
        {
            pts.push(q);
        }
        pts.push(egui::pos2(s, cy - h));
        pts.push(egui::pos2(e, cy - h));
        if (e - b).abs() < 1e-3
            && let Some(q) = point(e, 1.0, end)
        {
            pts.push(q);
        }
        pts.push(egui::pos2(e, cy + h));
        fan_fill(p, pts, ink);
    };
    let period: f64 = dashes.iter().sum();
    if dashes.is_empty() || period <= 0.0 {
        return run(p, a, b);
    }
    let dotted = dashes.len() == 2 && dashes[0] <= 0.0;
    // A recognisable repeat at any size: a pair repeats every 4.5 weights, dots
    // every 3, a longer list every 6.5.
    let target = match (dotted, dashes.len()) {
        (true, _) => 3.0,
        (false, 2) => 4.5,
        _ => 6.5,
    } * w;
    let scale = target / period as f32;
    let r = h * 1.25;
    let mut x = a;
    let mut on = true;
    for d in dashes.iter().cycle().take(400) {
        if x >= b {
            break;
        }
        let len = *d as f32 * scale;
        if on && len <= 0.0 {
            if x + r <= b + 0.5 {
                p.circle_filled(egui::pos2(x + r, cy), r, ink);
            }
            x += 2.0 * r;
        } else if on {
            run(p, x, (x + len).min(b));
        }
        x += len;
        on = !on;
    }
}

/// The tangent of half an open arrow's opening: its arms run back `0.85 m` and
/// out `0.5 m`, the canvas's chevron.
const OPEN_ARROW_TAN: f32 = 0.5 / 0.85;

/// Paint `marker` at `tip`, pointing `dir` (±1) along a glyph line at `cy`, and
/// answer how far back from the tip the run stops so the two do not overlap.
#[allow(clippy::too_many_arguments)]
fn glyph_marker(
    p: &egui::Painter,
    tip: f32,
    dir: f32,
    cy: f32,
    h: f32,
    m: f32,
    marker: mastik_core::Marker,
    ink: egui::Color32,
) -> f32 {
    use mastik_core::Marker;
    let at = |back: f32, across: f32| egui::pos2(tip - dir * back, cy + across);
    match marker {
        Marker::None => 0.0,
        Marker::Arrow => {
            p.add(egui::Shape::convex_polygon(
                vec![at(0.0, 0.0), at(m, m * 0.5), at(m, -m * 0.5)],
                ink,
                egui::Stroke::NONE,
            ));
            m
        }
        Marker::OpenArrow => {
            // The miter's point lands on the tip.
            let reach = h * (1.0 + OPEN_ARROW_TAN.powi(2)).sqrt() / OPEN_ARROW_TAN;
            let v = at(reach, 0.0);
            let arm = |s: f32| v + (at(reach + m * 0.85, s * m * 0.5) - at(reach, 0.0));
            let outline =
                corner_outline(arm(1.0), v, arm(-1.0), h, mastik_core::kurbo::Join::Miter);
            let inner = outline[0];
            fan_fill(p, outline, ink);
            // The run reaches the inner corner's x less its taper, where its edge
            // meets the arms.
            (tip - inner.x).abs() + h / OPEN_ARROW_TAN
        }
        Marker::Circle => {
            let r = m * 0.5;
            p.circle_filled(at(r, 0.0), r, ink);
            r + (r * r - h * h).max(0.0).sqrt()
        }
        Marker::Square => {
            let s = m * 0.4;
            p.rect_filled(
                egui::Rect::from_two_pos(at(0.0, -s), at(2.0 * s, s)),
                0.0,
                ink,
            );
            2.0 * s
        }
        Marker::Bar => {
            p.rect_filled(
                egui::Rect::from_two_pos(at(0.0, -m * 0.5), at(2.0 * h, m * 0.5)),
                0.0,
                ink,
            );
            2.0 * h
        }
    }
}

/// A [`StrokeGlyph::Cap`]: a stub half the box tall meeting the path's end a
/// third of the way in from the side it points to, and what the cap adds past
/// that end in half ink. Square is drawn half again longer than it is, so it
/// clearly outruns Round.
fn glyph_cap(
    p: &egui::Painter,
    rect: egui::Rect,
    cap: mastik_core::kurbo::Cap,
    at_end: bool,
    ink: egui::Color32,
) {
    use mastik_core::kurbo::Cap;
    let h = rect.height() / 4.0;
    let cy = rect.center().y;
    let (edge, far, dir) = match at_end {
        true => (rect.left() + rect.width() * 2.0 / 3.0, rect.left(), 1.0),
        false => (rect.left() + rect.width() / 3.0, rect.right(), -1.0),
    };
    p.rect_filled(
        egui::Rect::from_two_pos(egui::pos2(far, cy - h), egui::pos2(edge, cy + h)),
        0.0,
        ink,
    );
    // A second fill beside the stub, never over it, so a translucent ink stays
    // two tones.
    let added = ink.gamma_multiply(0.5);
    match cap {
        Cap::Butt => {}
        Cap::Square => {
            p.rect_filled(
                egui::Rect::from_two_pos(
                    egui::pos2(edge, cy - h),
                    egui::pos2(edge + dir * h * 1.5, cy + h),
                ),
                0.0,
                added,
            );
        }
        Cap::Round => {
            const STEPS: usize = 12;
            let arc = (0..=STEPS).map(|i| {
                let a = std::f32::consts::PI * (i as f32 / STEPS as f32 - 0.5);
                egui::pos2(edge + dir * h * a.cos(), cy + h * a.sin())
            });
            fan_fill(p, arc.collect(), added);
        }
    }
    let u = rect.height() / 14.0;
    dotted_v(p, edge, rect.top() + u, cy - h - u, u, ink);
    dotted_v(p, edge, cy + h + u, rect.bottom() - u, u, ink);
}

/// A square ring `t` thick just inside `outer`, as four fills that never overlap.
fn ring(p: &egui::Painter, outer: egui::Rect, t: f32, ink: egui::Color32) {
    let (l, r, top, b) = (outer.left(), outer.right(), outer.top(), outer.bottom());
    let fill = |x0: f32, y0: f32, x1: f32, y1: f32| {
        p.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
            0.0,
            ink,
        );
    };
    fill(l, top, r, top + t);
    fill(l, b - t, r, b);
    fill(l, top + t, l + t, b - t);
    fill(r - t, top + t, r, b - t);
}

/// `rect`'s outline dotted, dashes `1.5 u` on and off. Each side stops short of
/// the corner it runs into, which the next side's first dash owns, so no two
/// dashes overlap.
fn dotted_square(p: &egui::Painter, rect: egui::Rect, u: f32, ink: egui::Color32) {
    let stroke = egui::Stroke::new(u.max(0.75), ink);
    for (a, b) in [
        (rect.left_top(), rect.right_top()),
        (rect.right_top(), rect.right_bottom()),
        (rect.right_bottom(), rect.left_bottom()),
        (rect.left_bottom(), rect.left_top()),
    ] {
        let dir = (b - a).normalized();
        // Short of the corner by the next side's half-width.
        let end = (b - a).length() - stroke.width / 2.0;
        let mut t = 0.0;
        while t < end {
            p.line_segment([a + dir * t, a + dir * (t + 1.5 * u).min(end)], stroke);
            t += 3.0 * u;
        }
    }
}

/// A dotted hairline down `x` from `y0` to `y1`, dashes `1.5 u` on and off.
fn dotted_v(p: &egui::Painter, x: f32, y0: f32, y1: f32, u: f32, ink: egui::Color32) {
    let stroke = egui::Stroke::new(u.max(0.75), ink);
    let mut y = y0;
    while y < y1 {
        p.line_segment(
            [egui::pos2(x, y), egui::pos2(x, (y + 1.5 * u).min(y1))],
            stroke,
        );
        y += 3.0 * u;
    }
}

/// The outline of a thick polyline `a → v → c`, `h` either side, turned at `v`
/// as `join` turns it, starting at the inner corner: every other point is seen
/// from there, which is what [`fan_fill`] needs.
fn corner_outline(
    a: egui::Pos2,
    v: egui::Pos2,
    c: egui::Pos2,
    h: f32,
    join: mastik_core::kurbo::Join,
) -> Vec<egui::Pos2> {
    use mastik_core::kurbo::Join;
    let d1 = (v - a).normalized();
    let d2 = (c - v).normalized();
    let (n1, n2) = (egui::vec2(-d1.y, d1.x), egui::vec2(-d2.y, d2.x));
    let turn = d1.x * d2.y - d1.y * d2.x;
    let out = if turn > 0.0 { -1.0 } else { 1.0 };
    let bisect = (n1 + n2).normalized();
    let miter = bisect * h / bisect.dot(n1).max(0.05);
    let (o1, o2) = (v + n1 * h * out, v + n2 * h * out);
    let mut pts = vec![v - miter * out, a - n1 * h * out, a + n1 * h * out];
    match join {
        Join::Miter => pts.push(v + miter * out),
        Join::Bevel => pts.extend([o1, o2]),
        Join::Round => {
            const STEPS: usize = 10;
            let (a1, a2) = ((o1 - v).angle(), (o2 - v).angle());
            let mut sweep = a2 - a1;
            if sweep > std::f32::consts::PI {
                sweep -= std::f32::consts::TAU;
            } else if sweep < -std::f32::consts::PI {
                sweep += std::f32::consts::TAU;
            }
            pts.extend(
                (0..=STEPS)
                    .map(|i| v + egui::Vec2::angled(a1 + sweep * i as f32 / STEPS as f32) * h),
            );
        }
    }
    pts.extend([c + n2 * h * out, c - n2 * h * out]);
    pts
}

/// Fill a polygon every point of which is seen from its first, in one shape:
/// egui fans a fill from its first point once the winding is clockwise, so an
/// anticlockwise one is turned round that point rather than reversed.
fn fan_fill(p: &egui::Painter, mut pts: Vec<egui::Pos2>, ink: egui::Color32) {
    if pts.len() < 3 {
        return;
    }
    let mut area = 0.0_f32;
    let mut prev = pts[pts.len() - 1];
    for q in &pts {
        area += prev.x * q.y - q.x * prev.y;
        prev = *q;
    }
    if area < 0.0 {
        pts[1..].reverse();
    }
    p.add(egui::Shape::Path(egui::epaint::PathShape {
        points: pts,
        closed: true,
        fill: ink,
        stroke: egui::epaint::PathStroke::NONE,
    }));
}

#[cfg(test)]
mod stroke_glyph_tests {
    use super::*;
    use mastik_core::kurbo::{Cap, Join};

    /// The ink `g` lays down drawn in its own box at the origin, as rects.
    fn ink(g: StrokeGlyph<'_>) -> (egui::Rect, Vec<egui::Rect>) {
        let ctx = crate::theme::test_context();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, g.size());
        let out = ctx.run_ui(Default::default(), |ui| {
            stroke_glyph(ui.painter(), rect, g, egui::Color32::WHITE);
        });
        let parts = out
            .shapes
            .iter()
            .map(|c| c.shape.visual_bounding_rect())
            .filter(|r| r.is_positive())
            .collect();
        (rect, parts)
    }

    fn reach(parts: &[egui::Rect]) -> egui::Rect {
        parts.iter().fold(egui::Rect::NOTHING, |a, r| a.union(*r))
    }

    /// Every cap, join and position glyph stays in its box; a square cap reaches
    /// past a round one; a bevelled corner stops below a round one, which stops
    /// below a mitre's point.
    ///
    /// flip: `glyph_cap` extending a square cap by `h` → fails at "square outruns round"
    #[test]
    fn the_glyphs_stay_in_their_box_and_tell_their_kinds_apart() {
        for at_end in [false, true] {
            let tip = |cap| {
                let (rect, parts) = ink(StrokeGlyph::Cap { cap, at_end });
                let r = reach(&parts);
                assert!(rect.expand(0.5).contains_rect(r), "{cap:?} in its box");
                match at_end {
                    true => r.right(),
                    false => -r.left(),
                }
            };
            assert!(
                tip(Cap::Square) > tip(Cap::Round) + 1.0,
                "square outruns round"
            );
            assert!(tip(Cap::Round) > tip(Cap::Butt) + 1.0, "round outruns butt");
        }
        let top = |join| {
            let (rect, parts) = ink(StrokeGlyph::Join(join));
            let r = reach(&parts);
            assert!(rect.expand(0.5).contains_rect(r), "{join:?} in its box");
            r.top()
        };
        assert!(
            top(Join::Miter) + 1.0 < top(Join::Round),
            "the mitre's point rises above the round"
        );
        assert!(
            top(Join::Round) + 0.5 < top(Join::Bevel),
            "the round rises above the bevel's cut"
        );
        for align in [
            mastik_core::StrokeAlign::Inside,
            mastik_core::StrokeAlign::Center,
            mastik_core::StrokeAlign::Outside,
        ] {
            let (rect, parts) = ink(StrokeGlyph::Align(align));
            assert!(
                rect.expand(0.5).contains_rect(reach(&parts)),
                "{align:?} in its box"
            );
        }
    }
}
