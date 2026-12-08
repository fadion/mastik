//! What the canvas paints over the document for its own handles and readouts:
//! the paint every feature that draws there shares, and the handle sets that edit
//! a gradient, a mesh, a stroke's widths, a shape's parameters and spacing on the
//! canvas, with the curvature combs.

pub(crate) mod combs;
pub(crate) mod gradient;
pub(crate) mod loose_spacing;
pub(crate) mod mesh_handles;
pub(crate) mod paint;
pub(crate) mod shape_handles;
pub(crate) mod spacing;
pub(crate) mod width_handles;
