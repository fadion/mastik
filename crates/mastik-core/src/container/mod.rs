//! Container layout (§5.3c) — build steps 2 to 4: **absolute insets**, which is
//! what this project calls constraints (§15 D871), **flex** (§15 D875) and
//! **grid** (§15 D913, D914), the engine for both of which is in `engine`
//! (`LayoutView`, `FlexTree`, `lay_out` — one taffy tree, each container laid by
//! its own `display`). The insets half is described first because it came first.
//!
//! **CSS, under CSS's names.** A child of a frame may carry `top`, `right`,
//! `bottom` and `left` insets, each in px or % of the frame, and `margin: auto`
//! on any side. Where it does, the child's **used** geometry — where it is drawn,
//! §15 D868 — is computed from the insets and the frame's size, so resizing the
//! frame moves or stretches the child. A child with no insets keeps the position
//! its transform gives it, which is the *implicit* `left`/`top`, so every document
//! written before this module is unchanged by it.
//!
//! Three rules shape the arithmetic, and one decision frames it (§15 D874 — a
//! fourth rule, the inspector's pin diagram and fields, is `panels::inspector`'s
//! business):
//!
//! - **Both insets on an axis stretch** the child between them — frame size less
//!   both insets — for every kind with a size of its own. CSS keeps a *replaced*
//!   element at its intrinsic size there, and §15 D872 made shapes replaced
//!   elements; this is the one place that ruling gives way, because pinning both
//!   edges and not stretching is not what anyone pinning both edges means. A kind
//!   that cannot stretch is over-constrained the CSS way: the end inset is ignored
//!   when placing — and stored true all the same, the position the moment the
//!   start goes (§15 D938).
//! - **`margin: auto` on an axis with both insets centres** the child (or pushes
//!   it, with one side auto) at its own size instead of stretching it — CSS's
//!   absolute-centring idiom, and the only margin value supported yet. A child
//!   bigger than the space is centred on it too, overflowing both ways — Figma's
//!   reading, where CSS 2.1 puts it at the start inset: a recorded deviation (§15
//!   D938).
//! - **Rotation, skew and flip turn about the box centre**, CSS's default
//!   `transform-origin`: layout places the unrotated box and the node's linear
//!   transform is applied around its middle.
//! - **The insets are the specified values and the used geometry is derived.**
//!   Nothing here writes to the document; [`crate::build::keep_insets`] is the one
//!   place an edit to a child's drawn placement becomes new insets.
//!
//! **What stretches** is a kind whose size is a field: `Rect`, `Ellipse`,
//! `Polygon`, `Star`, `Artboard`, and `Text` through its [`TextSizing`]. **Between
//! two insets, a path and a line stretch too** ([`inset_stretch`]): their points
//! are scaled into the used box, so the stroke keeps its width. That is insets
//! only — a flex or grid container still keeps a path's size: its `stretch` is a
//! default no one chose, and a path scaled unevenly is a distorted drawing. An arc is
//! positioned and keeps its size: scaled unevenly it is no longer an arc.
//! **A plain group or a boolean is placed by its contents** ([`place_group`],
//! [`placed_by_contents`]): its box is its children's union as specified
//! ([`atomic_box`]), and pinned on both edges it stretches them, each child
//! keeping its share of the box at any depth ([`Stretch`],
//! [`place_in_stretch`]) and stretching as a pinned layer of its kind does — so
//! a pinned icon's art follows its frame with its strokes kept, a boolean's
//! outline drawn from its stretched operands.
//!
//! The files: `insets` (absolute insets and stretch), `model` (the flex and grid
//! values the document stores), `css` (grid values as CSS text), `engine` (the
//! taffy pass), and `grid`, the unrelated layout grids a frame is lined up
//! against, re-exported at the crate root as `layout`.

mod css;
mod engine;
pub mod grid;
mod insets;
mod model;

pub use css::*;
pub use engine::*;
pub use insets::*;
pub use model::*;

use crate::geometry;
use crate::limits::clamp_coord;
use crate::node::{NodeKind, TextSizing};
use kurbo::{Affine, Point, Rect, Size, Vec2};
use serde::{Deserialize, Serialize};
