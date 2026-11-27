//! Mesh gradients: colours at the crossings of curved row and column lines,
//! blended across each patch between them (Coons patches).
//!
//! The mesh lives in the unit box of the layer's paint box, as a picture's crop
//! does, so it follows the box as the layer is resized and needs no carrying.

use kurbo::{Point, Vec2};
use peniko::Color;
use serde::{Deserialize, Serialize};

/// The fewest and most lines a mesh has each way.
pub const LINES: std::ops::RangeInclusive<usize> = 2..=12;

/// One crossing of a row line and a column line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshPoint {
    /// Where it sits, in the unit box.
    pub at: Point,
    pub colour: Color,
    /// The handles toward the point above, right, below and left, as offsets
    /// from `at` in the unit box. A zero handle draws a straight edge.
    #[serde(default)]
    pub handles: [Vec2; 4],
}

/// A grid of [`MeshPoint`]s, row by row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshGradient {
    /// How many row lines run across, top to bottom.
    pub rows: usize,
    /// How many column lines run down, left to right.
    pub cols: usize,
    /// `rows * cols` points, row by row.
    pub points: Vec<MeshPoint>,
    /// Whether colours mix in Oklab (smooth) rather than sRGB.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub smooth: bool,
    /// The whole mesh's opacity, `0.0..=1.0`, as a gradient's is.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
}

fn yes() -> bool {
    true
}
fn is_yes(b: &bool) -> bool {
    *b
}
fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}

impl MeshGradient {
    /// An even `rows` × `cols` grid, each point coloured by `colour(u, v)`, its
    /// handles a third of the way to its neighbours so every edge is straight.
    pub fn grid(rows: usize, cols: usize, colour: impl Fn(f64, f64) -> Color) -> Self {
        let rows = rows.clamp(*LINES.start(), *LINES.end());
        let cols = cols.clamp(*LINES.start(), *LINES.end());
        let (du, dv) = (1.0 / (cols - 1) as f64, 1.0 / (rows - 1) as f64);
        let mut points = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                let (u, v) = (c as f64 * du, r as f64 * dv);
                let h = |on: bool, d: Vec2| if on { d / 3.0 } else { Vec2::ZERO };
                points.push(MeshPoint {
                    at: Point::new(u, v),
                    colour: colour(u, v),
                    handles: [
                        h(r > 0, Vec2::new(0.0, -dv)),
                        h(c + 1 < cols, Vec2::new(du, 0.0)),
                        h(r + 1 < rows, Vec2::new(0.0, dv)),
                        h(c > 0, Vec2::new(-du, 0.0)),
                    ],
                });
            }
        }
        Self {
            rows,
            cols,
            points,
            smooth: true,
            opacity: 1.0,
        }
    }

    /// The point at row `r`, column `c`.
    pub fn point(&self, r: usize, c: usize) -> Option<&MeshPoint> {
        (r < self.rows && c < self.cols)
            .then(|| self.points.get(r * self.cols + c))
            .flatten()
    }

    /// Whether the counts agree and every number is finite and in range
    /// (invariant 8).
    pub fn is_valid(&self) -> bool {
        LINES.contains(&self.rows)
            && LINES.contains(&self.cols)
            && self.points.len() == self.rows * self.cols
            && crate::build::valid_opacity(self.opacity)
            && self.points.iter().all(|p| {
                p.at.x.is_finite()
                    && p.at.y.is_finite()
                    && p.colour.components.iter().all(|c| c.is_finite())
                    && p.handles.iter().all(|h| h.x.is_finite() && h.y.is_finite())
            })
    }

    /// Every point's colour, row by row: what a swatch shows of the mesh.
    pub fn colours(&self) -> impl Iterator<Item = Color> + '_ {
        self.points.iter().map(|p| p.colour)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An even grid puts its corners on the unit box and its handles inward.
    #[test]
    fn an_even_grid_spans_the_unit_box() {
        let m = MeshGradient::grid(2, 3, |_, _| Color::BLACK);
        assert!(m.is_valid());
        assert_eq!(m.point(1, 2).unwrap().at, Point::new(1.0, 1.0));
        assert_eq!(m.point(0, 0).unwrap().handles[0], Vec2::ZERO);
        assert!((m.point(0, 0).unwrap().handles[1].x - 1.0 / 6.0).abs() < 1e-12);
    }

    /// A mesh whose points disagree with its counts is refused.
    #[test]
    fn a_mesh_short_of_points_is_invalid() {
        let mut m = MeshGradient::grid(2, 2, |_, _| Color::BLACK);
        m.points.pop();
        assert!(!m.is_valid());
    }
}
