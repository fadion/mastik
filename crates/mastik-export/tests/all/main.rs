//! `mastik-export`'s integration tests, one module per subject, linked as one binary.
//!
//! Each `tests/*.rs` file is its own executable, and every one is relinked by an edit
//! to this crate or below and launched by the suite, so the tests live here as
//! modules instead: `cargo test -p mastik-export --test all <filter>`. Run in one
//! process, they share its globals; a test that needs the process to itself, as
//! `per_row_memory`'s counting allocator does, stays a file of its own.

mod common;
mod corpus;
mod report;
mod rich;

mod boolean;
mod code_charts;
mod code_components;
mod code_elements;
mod code_fidelity;
mod code_motion;
mod code_motion_path;
mod code_motion_scroll;
mod code_motion_states;
mod code_states;
mod code_text_styles;
mod contrast;
mod dtcg;
mod dtcg_collections;
mod dtcg_in;
mod fidelity;
mod figma_corpus;
mod fill_in_export;
mod flow_map;
mod goldens;
mod icon_files;
mod icon_svg;
mod independent_render;
mod insets;
mod live_brush;
mod noise_reference;
mod paint_box;
mod pattern;
mod pdf;
mod pdf_corpus;
mod pdf_in;
mod penpot;
mod per_row;
mod png;
mod prototype;
mod raster_opts;
mod sketch;
mod sketch_schema;
mod slices;
mod snapshot;
mod svg;
mod svg_motion;
mod svg_roundtrip;
mod svg_suite;
mod timelines;
mod two_walks;
mod vault;
mod video;
mod web_shell;
mod web_video;
