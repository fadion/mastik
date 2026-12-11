//! The Chart card's drawn choices: a picture for every option that is a shape
//! (a variant, a bar order, a legend's place), painted in a segmented cell's
//! or a drawn toggle's ink. Each is drawn on a 26 × 16 grid, centred in its
//! cell and shrunk to fit a narrower one; the cell's tooltip names it.

use eframe::egui;
use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};

/// The grid a glyph is drawn on.
const GRID: egui::Vec2 = vec2(26.0, 16.0);
/// A see-through part's share of the ink: the other half of a pair, a track.
const TINT: f32 = 0.4;

/// One mark of a glyph, in grid units.
enum Mark {
    /// A filled box at `x, y`, `w × h`, its ink scaled by the share.
    Fill(f32, f32, f32, f32, f32),
    /// A polyline `width` wide at a share of the ink, dashed or not.
    Line(Vec<(f32, f32)>, f32, f32, bool),
    /// A filled polygon at a share of the ink.
    Poly(Vec<(f32, f32)>, f32),
    /// A disc at `x, y` of radius `r`, filled or ringed.
    Dot(f32, f32, f32, bool),
    /// A box fading from the full ink at its top to an eighth at its foot.
    Fade(f32, f32, f32, f32),
}

/// What a drawn choice pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Glyph {
    Grouped,
    Stacked,
    Percent,
    /// A bar chart's variants, the column ones on their side.
    GroupedAcross,
    StackedAcross,
    PercentAcross,
    Straight,
    Smooth,
    Step,
    AreaOverlap,
    AreaStacked,
    AreaPercent,
    Pie,
    Donut,
    WaterfallUp,
    WaterfallAcross,
    RadarLines,
    RadarFilled,
    Bars,
    Lollipops,
    Flat,
    Fade,
    OrderTable,
    OrderDescending,
    OrderAscending,
    HeadCircle,
    HeadSquare,
    HeadDiamond,
    HeadTriangle,
    HeadFilled,
    HeadHollow,
    PointsNone,
    PointsHollow,
    PointsFilled,
    StrokeSolid,
    StrokeOutline,
    GridNone,
    GridSolid,
    GridDashed,
    AngleFlat,
    AngleSlanted,
    AngleUpright,
    SideLeft,
    SideRight,
    SideBottom,
    SideTop,
    ValuesOff,
    ValuesInside,
    ValuesOutside,
    ValuesEnd,
    LegendOff,
    LegendTop,
    LegendBottom,
    LegendLeft,
    LegendRight,
    AlignStart,
    AlignCentre,
    AlignEnd,
    /// A side legend's alignment, upright.
    AlignTop,
    AlignMiddle,
    AlignFoot,
    SwatchSquare,
    SwatchCircle,
    SwatchLine,
    Muted,
    Faded,
    ValueAxis,
    CategoryAxis,
    /// An axis's line or its tick marks, upright or across: the Axes toggles.
    AxisLine(bool),
    AxisTicks(bool),
    /// Bars rounded at the top only, or at every corner.
    RoundTop,
    RoundAll,
}

fn r(x: f32, y: f32, w: f32, h: f32) -> Mark {
    Mark::Fill(x, y, w, h, 1.0)
}

fn t(x: f32, y: f32, w: f32, h: f32) -> Mark {
    Mark::Fill(x, y, w, h, TINT)
}

fn line(pts: &[(f32, f32)], w: f32) -> Mark {
    Mark::Line(pts.to_vec(), w, 1.0, false)
}

/// The points of an arc round `c` of radius `rad` from `a0` to `a1` (radians,
/// clockwise from three o'clock).
fn arc(c: (f32, f32), rad: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
    let n = 16;
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            (c.0 + rad * a.cos(), c.1 + rad * a.sin())
        })
        .collect()
}

/// The first vertex of `pts` from which every other vertex turns the same way,
/// so a fan of triangles from it fills the polygon exactly: any vertex of a
/// convex polygon, a reflex one of a concave outline. `None` when no vertex is.
fn fan_start(pts: &[(f32, f32)]) -> Option<usize> {
    let n = pts.len();
    (0..n).find(|&s| {
        let o = pts[s];
        let mut sign = 0.0_f32;
        (1..n.saturating_sub(1)).all(|i| {
            let (a, b) = (pts[(s + i) % n], pts[(s + i + 1) % n]);
            let cross = (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
            if cross.abs() < 1e-4 {
                return true;
            }
            if sign == 0.0 {
                sign = cross.signum();
            }
            cross.signum() == sign
        })
    })
}

/// The points of a cubic from `a` to `b` leaving and arriving level, a smooth
/// line's step between two values.
fn ease(a: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)> {
    let mid = (a.0 + b.0) / 2.0;
    let (p1, p2) = ((mid, a.1), (mid, b.1));
    (1..=8)
        .map(|i| {
            let s = i as f32 / 8.0;
            let u = 1.0 - s;
            let x =
                u * u * u * a.0 + 3.0 * u * u * s * p1.0 + 3.0 * u * s * s * p2.0 + s * s * s * b.0;
            let y =
                u * u * u * a.1 + 3.0 * u * u * s * p1.1 + 3.0 * u * s * s * p2.1 + s * s * s * b.1;
            (x, y)
        })
        .collect()
}

/// A head of shape `glyph` at `x, y`, `rad` across its middle.
fn head(glyph: Glyph, x: f32, y: f32, rad: f32) -> Mark {
    match glyph {
        Glyph::HeadSquare => {
            Mark::Fill(x - rad * 0.88, y - rad * 0.88, rad * 1.76, rad * 1.76, 1.0)
        }
        Glyph::HeadDiamond => Mark::Poly(
            vec![
                (x, y - rad * 1.15),
                (x + rad * 1.15, y),
                (x, y + rad * 1.15),
                (x - rad * 1.15, y),
            ],
            1.0,
        ),
        Glyph::HeadTriangle => Mark::Poly(
            vec![
                (x, y - rad * 1.15),
                (x + rad * 1.1, y + rad * 0.8),
                (x - rad * 1.1, y + rad * 0.8),
            ],
            1.0,
        ),
        _ => Mark::Dot(x, y, rad, true),
    }
}

fn marks(glyph: Glyph) -> Vec<Mark> {
    use Glyph as G;
    const POINTS: [(f32, f32); 4] = [(2.0, 11.0), (9.0, 6.0), (16.0, 9.0), (24.0, 4.0)];
    let frame = || {
        Mark::Line(
            vec![
                (3.0, 2.5),
                (23.0, 2.5),
                (23.0, 13.5),
                (3.0, 13.5),
                (3.0, 2.5),
            ],
            1.0,
            0.45,
            false,
        )
    };
    match glyph {
        G::Grouped => vec![
            r(3.0, 6.0, 3.0, 8.0),
            r(14.0, 3.0, 3.0, 11.0),
            t(7.0, 9.0, 3.0, 5.0),
            t(18.0, 7.0, 3.0, 7.0),
        ],
        G::Stacked => vec![
            r(5.0, 8.0, 5.0, 6.0),
            r(16.0, 6.0, 5.0, 8.0),
            t(5.0, 4.0, 5.0, 3.4),
            t(16.0, 1.5, 5.0, 3.9),
        ],
        G::Percent => vec![
            r(5.0, 7.0, 5.0, 7.0),
            r(16.0, 5.0, 5.0, 9.0),
            t(5.0, 1.5, 5.0, 4.9),
            t(16.0, 1.5, 5.0, 2.9),
        ],
        G::GroupedAcross => vec![
            r(4.0, 2.0, 10.0, 2.5),
            r(4.0, 8.5, 16.0, 2.5),
            t(4.0, 5.0, 6.0, 2.5),
            t(4.0, 11.5, 12.0, 2.5),
        ],
        G::StackedAcross => vec![
            r(4.0, 2.5, 8.0, 4.5),
            r(4.0, 9.0, 11.0, 4.5),
            t(12.6, 2.5, 5.0, 4.5),
            t(15.6, 9.0, 6.0, 4.5),
        ],
        G::PercentAcross => vec![
            r(4.0, 2.5, 10.0, 4.5),
            r(4.0, 9.0, 13.0, 4.5),
            t(14.6, 2.5, 7.4, 4.5),
            t(17.6, 9.0, 4.4, 4.5),
        ],
        G::Straight => vec![line(
            &[
                (2.0, 12.0),
                (8.0, 6.5),
                (14.0, 9.0),
                (20.0, 3.5),
                (24.0, 5.0),
            ],
            1.4,
        )],
        G::Smooth => {
            let pts = [
                (2.0, 12.0),
                (8.0, 6.5),
                (14.0, 9.0),
                (20.0, 3.5),
                (24.0, 5.0),
            ];
            let mut all = vec![pts[0]];
            for w in pts.windows(2) {
                all.extend(ease(w[0], w[1]));
            }
            vec![Mark::Line(all, 1.4, 1.0, false)]
        }
        G::Step => vec![line(
            &[
                (2.0, 12.0),
                (5.0, 12.0),
                (5.0, 6.5),
                (11.0, 6.5),
                (11.0, 9.0),
                (17.0, 9.0),
                (17.0, 3.5),
                (24.0, 3.5),
            ],
            1.4,
        )],
        G::AreaOverlap => vec![
            Mark::Poly(
                vec![
                    (2.0, 14.0),
                    (2.0, 9.0),
                    (9.0, 5.0),
                    (16.0, 8.0),
                    (24.0, 3.0),
                    (24.0, 14.0),
                ],
                TINT,
            ),
            Mark::Poly(
                vec![
                    (2.0, 14.0),
                    (2.0, 11.0),
                    (9.0, 9.0),
                    (16.0, 11.0),
                    (24.0, 8.0),
                    (24.0, 14.0),
                ],
                1.0,
            ),
        ],
        G::AreaStacked => vec![
            Mark::Poly(
                vec![
                    (2.0, 14.0),
                    (2.0, 11.0),
                    (9.0, 9.0),
                    (16.0, 10.0),
                    (24.0, 8.0),
                    (24.0, 14.0),
                ],
                1.0,
            ),
            Mark::Poly(
                vec![
                    (2.0, 11.0),
                    (2.0, 7.0),
                    (9.0, 4.0),
                    (16.0, 6.0),
                    (24.0, 2.0),
                    (24.0, 8.0),
                    (16.0, 10.0),
                    (9.0, 9.0),
                ],
                TINT,
            ),
        ],
        G::AreaPercent => vec![
            Mark::Poly(
                vec![
                    (2.0, 14.0),
                    (2.0, 8.0),
                    (9.0, 10.0),
                    (16.0, 7.0),
                    (24.0, 9.0),
                    (24.0, 14.0),
                ],
                1.0,
            ),
            Mark::Poly(
                vec![
                    (2.0, 8.0),
                    (2.0, 2.0),
                    (24.0, 2.0),
                    (24.0, 9.0),
                    (16.0, 7.0),
                    (9.0, 10.0),
                ],
                TINT,
            ),
        ],
        G::Pie | G::Donut => {
            let c = (13.0, 8.0);
            let top = -std::f32::consts::FRAC_PI_2;
            let split = top + std::f32::consts::TAU * 0.33;
            let end = top + std::f32::consts::TAU;
            // A donut's wedge is a band along its middle radius: an annular
            // sector is never star-shaped, so no fan fills it.
            let (rad, hole) = (6.0, 3.5);
            let wedge = |a0: f32, a1: f32, share: f32| match glyph {
                G::Donut => {
                    Mark::Line(arc(c, (rad + hole) / 2.0, a0, a1), rad - hole, share, false)
                }
                _ => {
                    let mut p = vec![c];
                    p.extend(arc(c, rad, a0, a1));
                    Mark::Poly(p, share)
                }
            };
            vec![wedge(top, split, 1.0), wedge(split, end, TINT)]
        }
        G::WaterfallUp => vec![
            r(3.0, 9.0, 4.0, 5.0),
            r(9.0, 5.0, 4.0, 4.0),
            t(15.0, 5.0, 4.0, 3.0),
            r(21.0, 8.0, 4.0, 6.0),
        ],
        G::WaterfallAcross => vec![
            r(3.0, 2.0, 7.0, 2.5),
            r(10.0, 5.0, 6.0, 2.5),
            t(13.0, 8.0, 3.0, 2.5),
            r(3.0, 11.0, 10.0, 2.5),
        ],
        G::RadarLines | G::RadarFilled => {
            let shape = vec![
                (13.0, 1.5),
                (19.5, 6.0),
                (17.0, 14.0),
                (9.0, 14.0),
                (6.5, 6.0),
                (13.0, 1.5),
            ];
            let mut m = vec![Mark::Line(shape.clone(), 1.3, 1.0, false)];
            if glyph == G::RadarFilled {
                m.insert(0, Mark::Poly(shape, TINT));
            }
            m
        }
        G::Bars => vec![
            r(4.0, 6.0, 4.0, 8.0),
            r(11.0, 3.0, 4.0, 11.0),
            r(18.0, 8.0, 4.0, 6.0),
        ],
        G::Lollipops => vec![
            line(&[(6.0, 14.0), (6.0, 7.0)], 1.4),
            line(&[(13.0, 14.0), (13.0, 4.0)], 1.4),
            line(&[(20.0, 14.0), (20.0, 9.5)], 1.4),
            Mark::Dot(6.0, 5.6, 1.9, true),
            Mark::Dot(13.0, 2.8, 1.9, true),
            Mark::Dot(20.0, 8.1, 1.9, true),
        ],
        G::Flat => vec![r(8.0, 3.0, 10.0, 11.0)],
        G::Fade => vec![Mark::Fade(8.0, 3.0, 10.0, 11.0)],
        G::OrderTable => vec![
            r(3.0, 7.0, 4.0, 7.0),
            r(9.0, 3.0, 4.0, 11.0),
            r(15.0, 10.0, 4.0, 4.0),
            r(21.0, 5.0, 4.0, 9.0),
        ],
        G::OrderDescending => vec![
            r(3.0, 3.0, 4.0, 11.0),
            r(9.0, 5.0, 4.0, 9.0),
            r(15.0, 7.0, 4.0, 7.0),
            r(21.0, 10.0, 4.0, 4.0),
        ],
        G::OrderAscending => vec![
            r(3.0, 10.0, 4.0, 4.0),
            r(9.0, 7.0, 4.0, 7.0),
            r(15.0, 5.0, 4.0, 9.0),
            r(21.0, 3.0, 4.0, 11.0),
        ],
        G::HeadCircle | G::HeadSquare | G::HeadDiamond | G::HeadTriangle => {
            vec![head(glyph, 13.0, 8.0, 3.6)]
        }
        G::HeadFilled => vec![Mark::Dot(13.0, 8.0, 3.6, true)],
        G::HeadHollow => vec![Mark::Dot(13.0, 8.0, 3.2, false)],
        G::PointsNone => vec![line(&POINTS, 1.3)],
        G::PointsHollow => {
            // The line stops at each ring, so the ring reads hollow on any ground.
            let gap = 1.9;
            let mut m = Vec::new();
            for w in POINTS.windows(2) {
                let (a, b) = (w[0], w[1]);
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
                let cut_a = if a == POINTS[0] { 0.0 } else { gap };
                let cut_b = if b == POINTS[3] { 0.0 } else { gap };
                m.push(line(
                    &[
                        (a.0 + ux * cut_a, a.1 + uy * cut_a),
                        (b.0 - ux * cut_b, b.1 - uy * cut_b),
                    ],
                    1.3,
                ));
            }
            m.push(Mark::Dot(9.0, 6.0, 1.9, false));
            m.push(Mark::Dot(16.0, 9.0, 1.9, false));
            m
        }
        G::PointsFilled => vec![
            line(&POINTS, 1.3),
            Mark::Dot(9.0, 6.0, 2.2, true),
            Mark::Dot(16.0, 9.0, 2.2, true),
        ],
        G::StrokeSolid => vec![r(8.0, 4.0, 10.0, 9.0)],
        G::StrokeOutline => vec![
            Mark::Fill(8.0, 4.0, 10.0, 9.0, 0.3),
            line(
                &[
                    (8.6, 4.6),
                    (17.4, 4.6),
                    (17.4, 12.4),
                    (8.6, 12.4),
                    (8.6, 4.6),
                ],
                1.2,
            ),
        ],
        G::GridNone | G::GridSolid | G::GridDashed => {
            let mut m = vec![line(&[(3.0, 2.0), (3.0, 14.0), (24.0, 14.0)], 1.3)];
            if glyph != G::GridNone {
                let dashed = glyph == G::GridDashed;
                let x0 = if dashed { 5.0 } else { 3.0 };
                for y in [10.0, 6.0, 2.0] {
                    m.push(Mark::Line(
                        vec![(x0, y), (24.0, y)],
                        1.0,
                        if dashed { 0.65 } else { 0.5 },
                        dashed,
                    ));
                }
            }
            m
        }
        G::AngleFlat => [6.0, 12.0, 18.0]
            .map(|x| line(&[(x, 8.0), (x + 4.0, 8.0)], 1.6))
            .into(),
        G::AngleSlanted => [6.0, 12.0, 18.0]
            .map(|x| line(&[(x, 10.5), (x + 4.0, 5.5)], 1.6))
            .into(),
        G::AngleUpright => [8.0, 13.0, 18.0]
            .map(|x| line(&[(x, 12.0), (x, 4.0)], 1.6))
            .into(),
        G::SideLeft => vec![
            line(&[(6.0, 2.0), (6.0, 14.0)], 1.6),
            line(&[(6.0, 4.0), (9.0, 4.0)], 1.6),
            line(&[(6.0, 8.0), (9.0, 8.0)], 1.6),
            line(&[(6.0, 12.0), (9.0, 12.0)], 1.6),
        ],
        G::SideRight => vec![
            line(&[(20.0, 2.0), (20.0, 14.0)], 1.6),
            line(&[(17.0, 4.0), (20.0, 4.0)], 1.6),
            line(&[(17.0, 8.0), (20.0, 8.0)], 1.6),
            line(&[(17.0, 12.0), (20.0, 12.0)], 1.6),
        ],
        G::SideBottom => vec![
            line(&[(3.0, 12.0), (23.0, 12.0)], 1.6),
            line(&[(7.0, 12.0), (7.0, 9.0)], 1.6),
            line(&[(13.0, 12.0), (13.0, 9.0)], 1.6),
            line(&[(19.0, 12.0), (19.0, 9.0)], 1.6),
        ],
        G::SideTop => vec![
            line(&[(3.0, 4.0), (23.0, 4.0)], 1.6),
            line(&[(7.0, 4.0), (7.0, 7.0)], 1.6),
            line(&[(13.0, 4.0), (13.0, 7.0)], 1.6),
            line(&[(19.0, 4.0), (19.0, 7.0)], 1.6),
        ],
        G::ValuesOff => vec![t(9.0, 3.0, 8.0, 10.0)],
        G::ValuesInside => vec![t(9.0, 3.0, 8.0, 10.0), r(10.5, 7.2, 5.0, 1.8)],
        G::ValuesOutside => vec![t(9.0, 6.0, 8.0, 7.0), r(10.5, 2.2, 5.0, 1.8)],
        G::ValuesEnd => vec![t(9.0, 3.0, 8.0, 10.0), r(10.5, 4.4, 5.0, 1.8)],
        G::LegendOff => vec![frame(), Mark::Fill(6.0, 5.0, 14.0, 6.0, 0.35)],
        G::LegendTop => vec![
            frame(),
            Mark::Fill(6.0, 7.5, 14.0, 4.0, 0.35),
            r(6.0, 4.2, 3.0, 1.6),
            r(11.0, 4.2, 3.0, 1.6),
            r(16.0, 4.2, 3.0, 1.6),
        ],
        G::LegendBottom => vec![
            frame(),
            Mark::Fill(6.0, 4.5, 14.0, 4.0, 0.35),
            r(6.0, 10.2, 3.0, 1.6),
            r(11.0, 10.2, 3.0, 1.6),
            r(16.0, 10.2, 3.0, 1.6),
        ],
        G::LegendLeft => vec![
            frame(),
            Mark::Fill(11.0, 5.0, 9.0, 6.0, 0.35),
            r(5.5, 5.0, 3.0, 1.6),
            r(5.5, 7.2, 3.0, 1.6),
            r(5.5, 9.4, 3.0, 1.6),
        ],
        G::LegendRight => vec![
            frame(),
            Mark::Fill(6.0, 5.0, 9.0, 6.0, 0.35),
            r(17.5, 5.0, 3.0, 1.6),
            r(17.5, 7.2, 3.0, 1.6),
            r(17.5, 9.4, 3.0, 1.6),
        ],
        G::AlignStart => vec![
            r(6.0, 7.0, 7.0, 2.0),
            Mark::Line(vec![(5.5, 4.0), (5.5, 12.0)], 1.0, TINT, false),
        ],
        G::AlignCentre => vec![
            r(9.5, 7.0, 7.0, 2.0),
            Mark::Line(vec![(13.0, 4.0), (13.0, 12.0)], 1.0, TINT, false),
        ],
        G::AlignEnd => vec![
            r(13.0, 7.0, 7.0, 2.0),
            Mark::Line(vec![(20.5, 4.0), (20.5, 12.0)], 1.0, TINT, false),
        ],
        G::AlignTop => vec![
            r(12.0, 3.0, 2.0, 6.0),
            Mark::Line(vec![(9.0, 3.0), (17.0, 3.0)], 1.0, TINT, false),
        ],
        G::AlignMiddle => vec![
            r(12.0, 5.0, 2.0, 6.0),
            Mark::Line(vec![(9.0, 8.0), (17.0, 8.0)], 1.0, TINT, false),
        ],
        G::AlignFoot => vec![
            r(12.0, 7.0, 2.0, 6.0),
            Mark::Line(vec![(9.0, 13.0), (17.0, 13.0)], 1.0, TINT, false),
        ],
        G::SwatchSquare => vec![r(10.0, 5.0, 6.0, 6.0)],
        G::SwatchCircle => vec![Mark::Dot(13.0, 8.0, 3.2, true)],
        G::SwatchLine => vec![r(8.0, 7.1, 10.0, 1.8)],
        G::Muted => vec![
            r(4.0, 5.0, 4.0, 8.0),
            t(11.0, 3.0, 4.0, 10.0),
            t(18.0, 7.0, 4.0, 6.0),
        ],
        G::Faded => vec![
            r(4.0, 5.0, 4.0, 8.0),
            line(
                &[
                    (11.6, 3.6),
                    (14.4, 3.6),
                    (14.4, 12.4),
                    (11.6, 12.4),
                    (11.6, 3.6),
                ],
                1.2,
            ),
            line(
                &[
                    (18.6, 7.6),
                    (21.4, 7.6),
                    (21.4, 12.4),
                    (18.6, 12.4),
                    (18.6, 7.6),
                ],
                1.2,
            ),
        ],
        G::ValueAxis => vec![
            line(&[(5.0, 2.0), (5.0, 14.0)], 1.3),
            line(&[(3.0, 4.0), (5.0, 4.0)], 1.3),
            line(&[(3.0, 8.0), (5.0, 8.0)], 1.3),
            line(&[(3.0, 12.0), (5.0, 12.0)], 1.3),
            t(8.0, 7.0, 3.0, 7.0),
            t(13.0, 4.0, 3.0, 10.0),
            t(18.0, 9.0, 3.0, 5.0),
        ],
        G::CategoryAxis => vec![
            line(&[(3.0, 11.5), (23.0, 11.5)], 1.3),
            line(&[(7.0, 11.5), (7.0, 13.5)], 1.3),
            line(&[(13.0, 11.5), (13.0, 13.5)], 1.3),
            line(&[(19.0, 11.5), (19.0, 13.5)], 1.3),
            t(5.5, 5.5, 3.0, 5.0),
            t(11.5, 2.5, 3.0, 8.0),
            t(17.5, 6.5, 3.0, 4.0),
        ],
        // The toggles are drawn on the 16-point square centred in the grid.
        G::AxisLine(true) => vec![line(&[(10.0, 2.0), (10.0, 14.0)], 1.4)],
        G::AxisLine(false) => vec![line(&[(7.0, 11.0), (19.0, 11.0)], 1.4)],
        G::AxisTicks(true) => vec![
            line(&[(10.0, 2.0), (10.0, 14.0)], 1.4),
            line(&[(7.0, 4.0), (10.0, 4.0)], 1.4),
            line(&[(7.0, 8.0), (10.0, 8.0)], 1.4),
            line(&[(7.0, 12.0), (10.0, 12.0)], 1.4),
        ],
        G::AxisTicks(false) => vec![
            line(&[(7.0, 11.0), (19.0, 11.0)], 1.4),
            line(&[(9.0, 11.0), (9.0, 14.0)], 1.4),
            line(&[(13.0, 11.0), (13.0, 14.0)], 1.4),
            line(&[(17.0, 11.0), (17.0, 14.0)], 1.4),
        ],
        G::RoundTop => vec![line(
            &[
                (7.5, 13.5),
                (7.5, 5.0),
                (8.2, 3.2),
                (10.0, 2.5),
                (16.0, 2.5),
                (17.8, 3.2),
                (18.5, 5.0),
                (18.5, 13.5),
                (7.5, 13.5),
            ],
            1.3,
        )],
        G::RoundAll => vec![line(
            &[
                (7.5, 11.0),
                (7.5, 5.0),
                (8.2, 3.2),
                (10.0, 2.5),
                (16.0, 2.5),
                (17.8, 3.2),
                (18.5, 5.0),
                (18.5, 11.0),
                (17.8, 12.8),
                (16.0, 13.5),
                (10.0, 13.5),
                (8.2, 12.8),
                (7.5, 11.0),
            ],
            1.3,
        )],
    }
}

/// Where the grid's corner sits in `rect`, shrunk to fit and centred, and
/// its scale.
fn place(rect: Rect) -> (Pos2, f32) {
    let k = ((rect.width() - 2.0) / GRID.x)
        .min((rect.height() - 2.0) / GRID.y)
        .min(1.0);
    let origin = rect.center() - GRID * k / 2.0;
    (pos2(origin.x.round(), origin.y.round()), k)
}

/// `glyph` painted centred in `rect` in `ink`.
pub(super) fn paint(p: &egui::Painter, rect: Rect, glyph: Glyph, ink: Color32) {
    let (o, k) = place(rect);
    let at = |(x, y): (f32, f32)| o + vec2(x, y) * k;
    for m in marks(glyph) {
        match m {
            Mark::Fill(x, y, w, h, share) => {
                let box_ = Rect::from_min_max(at((x, y)), at((x + w, y + h)));
                p.rect_filled(box_, 0.0, ink.gamma_multiply(share));
            }
            Mark::Line(pts, w, share, dashed) => {
                let pts: Vec<Pos2> = pts.into_iter().map(at).collect();
                let stroke = Stroke::new(w * k, ink.gamma_multiply(share));
                match dashed {
                    true => {
                        for w in pts.windows(2) {
                            p.extend(egui::Shape::dashed_line(
                                &[w[0], w[1]],
                                stroke,
                                2.0 * k,
                                1.6 * k,
                            ));
                        }
                    }
                    false => {
                        p.add(egui::Shape::line(pts, stroke));
                    }
                }
            }
            Mark::Poly(mut pts, share) => {
                // egui fills a polygon as a fan from its first point: start it
                // where that fan covers the shape and nothing past it.
                let start = fan_start(&pts).unwrap_or(0);
                pts.rotate_left(start);
                let pts: Vec<Pos2> = pts.into_iter().map(at).collect();
                p.add(egui::Shape::convex_polygon(
                    pts,
                    ink.gamma_multiply(share),
                    Stroke::NONE,
                ));
            }
            Mark::Dot(x, y, rad, filled) => match filled {
                true => {
                    p.circle_filled(at((x, y)), rad * k, ink);
                }
                false => {
                    p.circle_stroke(at((x, y)), rad * k, Stroke::new(1.2 * k, ink));
                }
            },
            Mark::Fade(x, y, w, h) => {
                let box_ = Rect::from_min_max(at((x, y)), at((x + w, y + h)));
                let mut mesh = egui::Mesh::default();
                let (top, foot) = (ink.gamma_multiply(0.85), ink.gamma_multiply(0.12));
                mesh.colored_vertex(box_.left_top(), top);
                mesh.colored_vertex(box_.right_top(), top);
                mesh.colored_vertex(box_.right_bottom(), foot);
                mesh.colored_vertex(box_.left_bottom(), foot);
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                p.add(egui::Shape::mesh(mesh));
            }
        }
    }
}

/// `glyph` with `word` after it, the pair centred in `rect` in `ink`: a cell
/// whose picture alone would not say enough (*Muted*, the axis strip).
pub(super) fn paint_with_word(
    p: &egui::Painter,
    rect: Rect,
    glyph: Glyph,
    word: &str,
    ink: Color32,
) {
    const GAP: f32 = 3.0;
    let font = egui::FontId::proportional(crate::ui::SEGMENT_LABEL_PT);
    let galley = p.layout_no_wrap(word.to_owned(), font, ink);
    let k = ((rect.height() - 2.0) / GRID.y).min(1.0);
    let both = GRID.x * k + GAP + galley.size().x;
    let left = (rect.center().x - both / 2.0).max(rect.left());
    let picture = Rect::from_min_size(pos2(left, rect.center().y - GRID.y * k / 2.0), GRID * k);
    paint(p, picture.expand(1.0), glyph, ink);
    let at = pos2(
        picture.right() + GAP,
        rect.center().y - galley.size().y / 2.0,
    );
    p.with_clip_rect(rect.intersect(p.clip_rect()))
        .galley(at, galley, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every glyph stays inside its grid, so none spills over its cell's edge,
    /// and every polygon has a vertex a fan fill can start from.
    /// flip: a mark at x 27 → fails at "inside the grid"; the donut's wedges as
    /// annular polygons → fails at "a fan fills".
    #[test]
    fn every_glyph_stays_on_its_grid() {
        let all = [
            Glyph::Grouped,
            Glyph::Stacked,
            Glyph::Percent,
            Glyph::GroupedAcross,
            Glyph::StackedAcross,
            Glyph::PercentAcross,
            Glyph::Straight,
            Glyph::Smooth,
            Glyph::Step,
            Glyph::AreaOverlap,
            Glyph::AreaStacked,
            Glyph::AreaPercent,
            Glyph::Pie,
            Glyph::Donut,
            Glyph::WaterfallUp,
            Glyph::WaterfallAcross,
            Glyph::RadarLines,
            Glyph::RadarFilled,
            Glyph::Bars,
            Glyph::Lollipops,
            Glyph::Flat,
            Glyph::Fade,
            Glyph::OrderTable,
            Glyph::OrderDescending,
            Glyph::OrderAscending,
            Glyph::HeadCircle,
            Glyph::HeadSquare,
            Glyph::HeadDiamond,
            Glyph::HeadTriangle,
            Glyph::HeadFilled,
            Glyph::HeadHollow,
            Glyph::PointsNone,
            Glyph::PointsHollow,
            Glyph::PointsFilled,
            Glyph::StrokeSolid,
            Glyph::StrokeOutline,
            Glyph::GridNone,
            Glyph::GridSolid,
            Glyph::GridDashed,
            Glyph::AngleFlat,
            Glyph::AngleSlanted,
            Glyph::AngleUpright,
            Glyph::SideLeft,
            Glyph::SideRight,
            Glyph::SideBottom,
            Glyph::SideTop,
            Glyph::ValuesOff,
            Glyph::ValuesInside,
            Glyph::ValuesOutside,
            Glyph::ValuesEnd,
            Glyph::LegendOff,
            Glyph::LegendTop,
            Glyph::LegendBottom,
            Glyph::LegendLeft,
            Glyph::LegendRight,
            Glyph::AlignStart,
            Glyph::AlignCentre,
            Glyph::AlignEnd,
            Glyph::AlignTop,
            Glyph::AlignMiddle,
            Glyph::AlignFoot,
            Glyph::SwatchSquare,
            Glyph::SwatchCircle,
            Glyph::SwatchLine,
            Glyph::Muted,
            Glyph::Faded,
            Glyph::ValueAxis,
            Glyph::CategoryAxis,
            Glyph::AxisLine(true),
            Glyph::AxisLine(false),
            Glyph::AxisTicks(true),
            Glyph::AxisTicks(false),
            Glyph::RoundTop,
            Glyph::RoundAll,
        ];
        let mut annulus = arc((13.0, 8.0), 6.0, 0.0, 4.2);
        annulus.extend(arc((13.0, 8.0), 3.5, 4.2, 0.0));
        assert_eq!(fan_start(&annulus), None, "no fan fills an annular wedge");
        let inside = |x: f32, y: f32| (0.0..=GRID.x).contains(&x) && (0.0..=GRID.y).contains(&y);
        for g in all {
            for m in marks(g) {
                let pts: Vec<(f32, f32)> = match m {
                    Mark::Fill(x, y, w, h, _) | Mark::Fade(x, y, w, h) => {
                        vec![(x, y), (x + w, y + h)]
                    }
                    Mark::Line(p, ..) => p,
                    Mark::Poly(p, _) => {
                        assert!(fan_start(&p).is_some(), "{g:?} has a polygon a fan fills");
                        p
                    }
                    Mark::Dot(x, y, r, _) => vec![(x - r, y - r), (x + r, y + r)],
                };
                for (x, y) in pts {
                    assert!(inside(x, y), "{g:?}'s mark at {x}, {y} is inside the grid");
                }
            }
        }
    }

    /// The glyphs drawn in a segmented cell's row of words and pictures sit
    /// with their ink centred on the grid, so they line up with the words and
    /// the cell's middle.
    /// flip: the Muted glyph's bars a point lower → fails at "centred".
    #[test]
    fn strip_glyphs_sit_centred() {
        let strip = [
            Glyph::Muted,
            Glyph::Faded,
            Glyph::ValueAxis,
            Glyph::CategoryAxis,
            Glyph::AngleFlat,
            Glyph::AngleSlanted,
            Glyph::AngleUpright,
            Glyph::ValuesOff,
            Glyph::ValuesInside,
            Glyph::ValuesEnd,
        ];
        for g in strip {
            let (mut top, mut foot) = (f32::MAX, f32::MIN);
            for m in marks(g) {
                let (y0, y1) = match m {
                    Mark::Fill(_, y, _, h, _) | Mark::Fade(_, y, _, h) => (y, y + h),
                    Mark::Line(p, w, ..) => {
                        let ys = p.iter().map(|q| q.1);
                        let lo = ys.clone().fold(f32::MAX, f32::min);
                        (lo - w / 2.0, ys.fold(f32::MIN, f32::max) + w / 2.0)
                    }
                    Mark::Poly(p, _) => {
                        let ys = p.iter().map(|q| q.1);
                        (
                            ys.clone().fold(f32::MAX, f32::min),
                            ys.fold(f32::MIN, f32::max),
                        )
                    }
                    Mark::Dot(_, y, r, _) => (y - r, y + r),
                };
                top = top.min(y0);
                foot = foot.max(y1);
            }
            let mid = (top + foot) / 2.0;
            assert!(
                (mid - GRID.y / 2.0).abs() <= 0.5,
                "{g:?}'s ink is centred: its middle is at {mid}"
            );
        }
    }
}
