//! mastik-render — one scene walk, two backends (§6, invariant 11).
//!
//! `gpu` (vello + wgpu) drives the interactive canvas; `cpu` (vello_cpu) is
//! deterministic and drives export, CI and headless. Both implement
//! [`scene::ScenePainter`], so the document→scene logic — culling, z-order,
//! clipping, layers, brushes, glyph runs — exists exactly once in `scene`.
//! The sRGB→backend colour conversion lives ONLY in `color` (invariant 7).
//! Nothing outside this crate references vello.
//!
//! The rustdoc gate, and why one of the three lints is allowed: see
//! `mastik_core`'s crate doc (§15 D296).
#![deny(rustdoc::broken_intra_doc_links, rustdoc::invalid_html_tags)]
#![allow(rustdoc::private_intra_doc_links)]

pub mod budget;
pub mod color;
pub mod cpu;
pub mod effects;
/// The effect passes as compute shaders — `effects` ported, not reinvented.
pub mod fx_gpu;
mod ghost;
pub mod gpu;
pub mod grid_ink;
pub mod images;
pub mod mesh;
mod outline_only;
pub mod overrides;
/// A prototype's play `Scene` drawn through the scene walk.
pub mod play;
pub mod scene;
mod tight_stroke;
pub mod video;
pub mod vision;

pub use cpu::{
    MAX_RASTER_SIDE, PlayRaster, VelloCpuRenderer, rasterize_glyph_run, rasterize_paths,
};
pub use ghost::{ghost_as_drawn, ghost_posed};
pub use gpu::VelloGpuRenderer;
pub use images::{
    ADJUSTED_BYTES, DECODED_BYTES, DecodeError, HISTOGRAM_BINS, ImageStore, PREVIEW_EDGE, Pixels,
    THUMB_BASE, ThumbKey, tone_histograms,
};
pub use overrides::{Ghost, GhostNode, NodeOverride, PreviewBrush, RenderOverrides, Viewport};
pub use scene::{ScenePainter, StrokePaint, TextRun};
