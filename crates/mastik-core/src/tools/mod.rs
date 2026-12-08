//! The editing tools' algorithms, one module per tool, named as the app's canvas
//! tool that calls it. Each is re-exported at the crate root under its old path.

pub mod apply_brush;
pub mod blend;
pub mod centroid;
pub mod clean_up;
pub mod distort;
pub mod fit;
pub mod knife;
pub mod live_brush;
pub mod measure;
pub mod pixel_fit;
pub mod presets;
pub mod repeat;
pub mod shape_builder;
pub mod symmetry;
pub mod trace;
pub mod warp;
