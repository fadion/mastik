//! The Alt-hover measure — the distances between what is selected and what the
//! pointer is over, in either direction.
//!
//! Hold `Alt` with something selected and hover another layer, or a ruler guide,
//! and the app quotes the distances between the two on both axes. The geometry
//! is `mastik_core::measure`, which the exported player's inspect mode quotes
//! too; `canvas/overlay.rs` decides what to compare and draws what comes back, its pill's
//! air being `overlays::paint::PILL_PAD`.

pub use mastik_core::measure::*;
