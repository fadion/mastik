//! The headless editing arithmetic (§9.4): resize, rotate, skew and scale, the
//! create builders, and the pen's anchors with every point edit on them. Each
//! answer is a `Transaction` or a value to build one from, taking only the
//! `Document`, `Resolved` and kurbo types, so the canvas's gestures and the verb
//! table call the same functions. Gesture state stays in the app.
//!
//! World-space projections that more than one caller needs (move, reparent, group)
//! live in [`crate::build`].

pub mod mirror;
mod types;

mod create;
mod crop;
mod pen;
mod place;
mod resize;
mod turn;

pub use create::*;
pub use crop::*;
pub use pen::*;
pub use place::*;
pub use resize::*;
pub use turn::*;
pub use types::{Handle, LineEnd, PenAnchor, PenSubpath, PointRef, Side};

use crate::Brush;
use crate::build::{self, Axis, Basis, Edge};
use crate::kurbo::{
    Affine, BezPath, CubicBez, ParamCurve, PathEl, Point, Rect, RoundedRectRadii, Size, Vec2,
};
use crate::peniko::Color;
use crate::{
    Document, Fill, GeometryPatch, ImageEntry, ImageId, NodeId, NodeKind, Operation, Resolved,
    Stroke, TextSizing, Transaction, geometry, item::keyed_by_position,
};

/// What a handle drag changes — the whole difference between Select and Scale.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scaling {
    /// The layer's geometry changes and nothing else: a 1px border, a 4px radius
    /// and 16pt type stay as they are (§5.6).
    #[default]
    Geometry,
    /// Everything scales with the box: geometry, stroke widths, corner radii and font size.
    Photographic,
}

impl Scaling {
    /// The single factor the scalars take, given the two the box was scaled by.
    ///
    /// The geometric mean `sqrt(|sx·sy|)`, exactly `s` under a uniform scale.
    /// Absolute, so a mirror never negates a width.
    fn scalar(self, csx: f64, csy: f64) -> Option<f64> {
        if self != Scaling::Photographic {
            return None;
        }
        let s = (csx.abs() * csy.abs()).sqrt();
        (s.is_finite() && (s - 1.0).abs() > SCALE_NOOP).then_some(s)
    }
}

/// Sides a fresh polygon is drawn with — a triangle, the smallest shape.
pub const POLYGON_DEFAULT_SIDES: u32 = 3;
/// Points a fresh star is drawn with, and its inner radius: five points, inner ring at
/// the golden-section radius where the spokes' edges line up straight through the middle.
pub const STAR_DEFAULT_POINTS: u32 = 5;
pub const STAR_DEFAULT_RATIO: f64 = 0.382;
/// Half turns a fresh spiral is drawn with (three and a half turns), and the most `↑`
/// reaches.
pub const SPIRAL_DEFAULT_HALF_TURNS: u32 = 7;
/// The most half turns `↑` gives a spiral being drawn.
pub const SPIRAL_MAX_HALF_TURNS: u32 = 40;
/// A drawn arc's sweep moves in steps of this many degrees up to one short of a
/// whole turn, either way round; below the first step it takes [`ARC_LEAST_DEG`]
/// and then crosses to the other side, so one drag reaches both bulges.
pub const ARC_STEP_DEG: u32 = 15;
/// The shallowest a drawn arc bulges, either way.
const ARC_LEAST_DEG: f64 = 5.0;
/// Rungs of the arc's sweep ladder ([`arc_sweep`]) on each side.
pub const ARC_SIDE_RUNGS: u32 = 360 / ARC_STEP_DEG;
/// The highest rung: one step short of a whole turn clockwise.
pub const ARC_MAX_STEPS: u32 = 2 * ARC_SIDE_RUNGS - 1;
/// A fresh arc is a quarter turn clockwise.
pub const ARC_DEFAULT_STEPS: u32 = ARC_SIDE_RUNGS + 90 / ARC_STEP_DEG;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod place_tests;

#[cfg(test)]
mod guide_scale_tests;

/// `↑`/`↓` re-counting a polygon or star mid-draw (`docs/shortcuts.md` §9).
#[cfg(test)]
mod step_sides_tests;

#[cfg(test)]
mod overflow_tests;

#[cfg(test)]
mod unrepresentable_basis_tests;

#[cfg(test)]
mod rewrite_no_op_tests;

/// `side_shear`'s four edge arms and its Shift snap and clamp, asserted as a bargain: the
/// side facing the grabbed one does not move, and the grabbed one moves by the drag.
#[cfg(test)]
mod side_shear_tests;

#[cfg(test)]
mod spiral_arc_tests;
