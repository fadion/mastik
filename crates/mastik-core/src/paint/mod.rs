//! The model's paint: brushes and their colour arithmetic, patterns, noise,
//! meshes, and gradients following a layer's box. Each child but `brush` is also
//! re-exported at the crate root under its old path.

pub mod brush;
pub mod color_matrix;
pub mod mesh;
pub mod noise;
pub mod oklch;
pub mod paint_box;
pub mod pattern;
