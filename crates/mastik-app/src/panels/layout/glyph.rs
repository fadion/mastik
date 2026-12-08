//! The layout pictures: each `display`, justification and alignment drawn as
//! marks on a 16-unit grid, turned with the container's direction and wrap.

use super::*;

/// One of the layout pictures, drawn on a 16-unit grid rather than taken from the
/// icon font, which has nothing for a justification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Glyph {
    /// `display: none` — three squares scattered, children keeping their own places.
    /// **Never an eye**: `none` must not read as hidden.
    DisplayNone,
    DisplayFlex,
    DisplayGrid,
    Justify(JustifyContent),
    Align(AlignItems),
    Content(AlignContent),
}

/// One stroke of a [`Glyph`], in grid units: a filled bar, or an edge line (the
/// container's side the items are pushed against). `a` is the opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mark {
    Bar {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        a: f32,
    },
    Edge {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        a: f32,
        dashed: bool,
    },
}

impl Mark {
    /// Mirrored across the grid's diagonal — a row's picture turned into a column's.
    fn transposed(self) -> Mark {
        match self {
            Mark::Bar { x, y, w, h, a } => Mark::Bar {
                x: y,
                y: x,
                w: h,
                h: w,
                a,
            },
            Mark::Edge {
                x1,
                y1,
                x2,
                y2,
                a,
                dashed,
            } => Mark::Edge {
                x1: y1,
                y1: x1,
                x2: y2,
                y2: x2,
                a,
                dashed,
            },
        }
    }

    fn flipped(self, fx: bool, fy: bool) -> Mark {
        let f = |v: f32, on: bool| if on { 16.0 - v } else { v };
        match self {
            Mark::Bar { x, y, w, h, a } => Mark::Bar {
                x: if fx { 16.0 - x - w } else { x },
                y: if fy { 16.0 - y - h } else { y },
                w,
                h,
                a,
            },
            Mark::Edge {
                x1,
                y1,
                x2,
                y2,
                a,
                dashed,
            } => Mark::Edge {
                x1: f(x1, fx),
                y1: f(y1, fy),
                x2: f(x2, fx),
                y2: f(y2, fy),
                a,
                dashed,
            },
        }
    }
}

const fn bar(x: f32, y: f32, w: f32, h: f32) -> Mark {
    Mark::Bar { x, y, w, h, a: 1.0 }
}

const fn edge(x1: f32, y1: f32, x2: f32, y2: f32, a: f32) -> Mark {
    Mark::Edge {
        x1,
        y1,
        x2,
        y2,
        a,
        dashed: false,
    }
}

/// The container's four sides.
const fn left(a: f32) -> Mark {
    edge(1.5, 2.0, 1.5, 14.0, a)
}
const fn right(a: f32) -> Mark {
    edge(14.5, 2.0, 14.5, 14.0, a)
}
const fn top(a: f32) -> Mark {
    edge(2.0, 1.5, 14.0, 1.5, a)
}
const fn bottom(a: f32) -> Mark {
    edge(2.0, 14.5, 14.0, 14.5, a)
}

/// A justification drawn along the x axis — a row's main axis.
fn justify_marks(j: JustifyContent) -> Vec<Mark> {
    use JustifyContent as J;
    match j {
        J::Start => vec![left(1.0), bar(3.5, 5.0, 3.0, 6.0), bar(8.0, 5.0, 3.0, 6.0)],
        J::End => vec![right(1.0), bar(5.0, 5.0, 3.0, 6.0), bar(9.5, 5.0, 3.0, 6.0)],
        J::Center => vec![
            left(0.3),
            right(0.3),
            bar(4.25, 5.0, 3.0, 6.0),
            bar(8.75, 5.0, 3.0, 6.0),
        ],
        J::SpaceBetween => vec![
            left(0.3),
            right(0.3),
            bar(2.5, 5.0, 2.0, 6.0),
            bar(7.0, 5.0, 2.0, 6.0),
            bar(11.5, 5.0, 2.0, 6.0),
        ],
        J::SpaceAround => vec![
            left(0.3),
            right(0.3),
            bar(3.25, 5.0, 2.0, 6.0),
            bar(7.0, 5.0, 2.0, 6.0),
            bar(10.75, 5.0, 2.0, 6.0),
        ],
        J::SpaceEvenly => vec![
            left(0.3),
            right(0.3),
            bar(4.0, 5.0, 2.0, 6.0),
            bar(7.0, 5.0, 2.0, 6.0),
            bar(10.0, 5.0, 2.0, 6.0),
        ],
    }
}

/// Every mark of `g`, drawn for a `row` that does not wrap in reverse.
/// [`Orient`] turns them from there.
pub(super) fn marks(g: Glyph) -> Vec<Mark> {
    use AlignItems as A;
    match g {
        Glyph::DisplayNone => vec![
            bar(2.0, 2.5, 4.5, 4.5),
            bar(9.5, 4.5, 4.5, 4.5),
            bar(4.5, 10.0, 4.0, 4.0),
        ],
        Glyph::DisplayFlex => vec![
            bar(2.0, 4.0, 3.3, 8.0),
            bar(6.35, 4.0, 3.3, 8.0),
            bar(10.7, 4.0, 3.3, 8.0),
        ],
        Glyph::DisplayGrid => vec![
            bar(2.5, 2.5, 4.5, 4.5),
            bar(9.0, 2.5, 4.5, 4.5),
            bar(2.5, 9.0, 4.5, 4.5),
            bar(9.0, 9.0, 4.5, 4.5),
        ],
        Glyph::Justify(j) => justify_marks(j),
        Glyph::Align(a) => match a {
            A::Stretch => vec![
                top(1.0),
                bottom(1.0),
                bar(4.0, 3.0, 3.0, 10.0),
                bar(9.0, 3.0, 3.0, 10.0),
            ],
            A::Start => vec![top(1.0), bar(4.0, 3.0, 3.0, 5.0), bar(9.0, 3.0, 3.0, 8.0)],
            A::End => vec![
                bottom(1.0),
                bar(4.0, 8.0, 3.0, 5.0),
                bar(9.0, 5.0, 3.0, 8.0),
            ],
            A::Center => vec![
                top(0.3),
                bottom(0.3),
                bar(4.0, 5.5, 3.0, 5.0),
                bar(9.0, 4.0, 3.0, 8.0),
            ],
            A::Baseline => vec![
                Mark::Edge {
                    x1: 1.5,
                    y1: 8.5,
                    x2: 14.5,
                    y2: 8.5,
                    a: 0.8,
                    dashed: true,
                },
                bar(4.0, 5.0, 3.0, 6.0),
                bar(9.0, 3.0, 3.0, 9.0),
            ],
        },
        // `align-content` reuses the justifications on the cross axis; `stretch` is
        // the one drawn for itself.
        Glyph::Content(AlignContent::Stretch) => vec![
            top(1.0),
            bottom(1.0),
            bar(3.0, 3.0, 10.0, 4.25),
            bar(3.0, 8.75, 10.0, 4.25),
        ],
        Glyph::Content(c) => justify_marks(content_as_justify(c))
            .into_iter()
            .map(Mark::transposed)
            .collect(),
    }
}

/// The justification an `align-content` value draws as. `Stretch` has its own
/// picture and never asks.
fn content_as_justify(c: AlignContent) -> JustifyContent {
    match c {
        AlignContent::Start | AlignContent::Stretch => JustifyContent::Start,
        AlignContent::End => JustifyContent::End,
        AlignContent::Center => JustifyContent::Center,
        AlignContent::SpaceBetween => JustifyContent::SpaceBetween,
        AlignContent::SpaceAround => JustifyContent::SpaceAround,
        AlignContent::SpaceEvenly => JustifyContent::SpaceEvenly,
    }
}

/// How a [`Glyph`] is turned to match its container: through the diagonal for a
/// column, and mirrored along whichever axis runs backwards.
///
/// ⚠️ **Not a rotation**: one that takes a row's justify-start wall (left) to a
/// column's (top) takes align-start's wall from the top to the *right*, where a
/// column's cross start is on the left. The diagonal takes both where they belong.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Orient {
    pub(super) transpose: bool,
    pub(super) flip_x: bool,
    pub(super) flip_y: bool,
}

impl Orient {
    /// `g` as `flex` lays it out: a column transposes everything, a reversed
    /// direction mirrors the justifications along the main axis, and `wrap-reverse`
    /// mirrors the cross axis — where CSS swaps cross-start and cross-end, so
    /// `align-items: flex-start` really does sit at the bottom of a row.
    pub(crate) fn of(g: Glyph, flex: &Flex) -> Orient {
        let row = flex.direction.is_row();
        let (main_flip, cross_flip) = match g {
            Glyph::Justify(_) => (
                matches!(
                    flex.direction,
                    FlexDirection::RowReverse | FlexDirection::ColumnReverse
                ),
                false,
            ),
            Glyph::Align(_) | Glyph::Content(_) => (false, flex.wrap == FlexWrap::WrapReverse),
            _ => return Orient::default(),
        };
        let (flip_x, flip_y) = if row {
            (main_flip, cross_flip)
        } else {
            (cross_flip, main_flip)
        };
        Orient {
            transpose: !row,
            flip_x,
            flip_y,
        }
    }

    pub(super) fn apply(self, m: Mark) -> Mark {
        let m = if self.transpose { m.transposed() } else { m };
        m.flipped(self.flip_x, self.flip_y)
    }
}

/// Paint `g` centred on `center`, `size` points square, in `ink`.
pub(crate) fn paint_glyph(
    p: &egui::Painter,
    center: egui::Pos2,
    size: f32,
    g: Glyph,
    orient: Orient,
    ink: egui::Color32,
) {
    let s = size / 16.0;
    let o = center - egui::vec2(size, size) / 2.0;
    let at = |x: f32, y: f32| o + egui::vec2(x * s, y * s);
    for m in marks(g) {
        match orient.apply(m) {
            Mark::Bar { x, y, w, h, a } => {
                p.rect_filled(
                    egui::Rect::from_min_size(at(x, y), egui::vec2(w * s, h * s)),
                    egui::CornerRadius::same(1),
                    ink.gamma_multiply(a),
                );
            }
            Mark::Edge {
                x1,
                y1,
                x2,
                y2,
                a,
                dashed,
            } => {
                let stroke = egui::Stroke::new(1.2 * s, ink.gamma_multiply(a));
                let (from, to) = (at(x1, y1), at(x2, y2));
                if dashed {
                    let length = from.distance(to);
                    let dir = (to - from) / length.max(1e-3);
                    let (on, off) = (1.4 * s, 1.6 * s);
                    let mut t = 0.0;
                    while t < length {
                        let end = (t + on).min(length);
                        p.line_segment([from + dir * t, from + dir * end], stroke);
                        t += on + off;
                    }
                } else {
                    p.line_segment([from, to], stroke);
                }
            }
        }
    }
}
