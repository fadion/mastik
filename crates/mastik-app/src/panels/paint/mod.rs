//! The paint model as the inspector and the colour picker see it (§9.2).
//!
//! Mostly pure `Brush` in, `Brush` out, and **no document**. Both the inspector's
//! fill/stroke lists and the detached picker edit the same brushes, and the rules
//! about *how* an edit rewrites a brush that live here are what stop those two
//! drifting: switching kind preserves the stops, a linear gradient's angle is
//! stored as the two endpoints the model actually holds, and a picture's alpha is
//! read in one place ([`image_alpha`]).
//!
//! Not every rule is here, and the module is not egui-free ([`CharWrite`] holds an
//! `egui::Response`; [`PaintDrag`] and [`Slots`] carry `f32` screen spans). The hex
//! edit's rules (which alpha goes out with a typed colour, whether an unchanged
//! colour is written, whether an unrepresentable one is quantised) live with the
//! hex field; this module only offers [`with_stops`], which takes the alpha as an
//! argument.
//!
//! Gradient coordinates are in the node's **local geometry box**, which is why
//! every constructor takes `box_size`: a gradient built at the origin would sit
//! off the shape entirely.
//!
//! `brush` holds the brush algebra, `reorder` a paint list's drag order, `slot`
//! what a colour control names ([`PaintSlot`]), and `door` the app's one route
//! that reads, previews and writes a slot. A new `PaintSlot` variant touches
//! `slot` and `door` only.

mod brush;
mod door;
mod reorder;
mod slot;

pub use brush::*;
pub use reorder::*;
pub use slot::*;
