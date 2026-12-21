//! `mastik-render`'s integration tests, one module per subject, linked as one binary.
//!
//! Each `tests/*.rs` file is its own executable, and every one is relinked by an edit
//! to this crate or below and launched by the suite, so the tests live here as
//! modules instead: `cargo test -p mastik-render --test all <filter>`. The
//! on-device suite is `#[ignore]`d; run it with
//! `cargo test -p mastik-render --release --test all -- --ignored --test-threads=1`,
//! one test at a time, as its timings and the adapter want.

mod backdrop;
mod blend;
mod clean_up_suite;
mod effects;
mod fx_gpu;
mod gpu_bitmap_strikes;
mod gpu_device;
mod gpu_effects;
mod gpu_regions;
mod grid_ink;
mod live_brush;
mod mesh;
mod motion_effects;
mod overrides;
mod paints_same_suite;
mod pattern;
mod perf_pan;
mod perf_suite;
mod play;
mod render;
mod seam;
mod stand_in;
mod sweep;
mod vision;
mod zoom_sweep;

/// The lock a test holds while it has a GPU device: devices made side by side hung
/// the on-device suite intermittently, and the modules that make one share this
/// process.
static ADAPTER: std::sync::Mutex<()> = std::sync::Mutex::new(());
