//! `mastik-core`'s integration tests, one module per subject, linked as one binary.
//!
//! Each `tests/*.rs` file is its own executable, and every one is relinked by an edit
//! to this crate and launched by the suite, so the tests live here as modules
//! instead: `cargo test -p mastik-core --test all <filter>`. Run in one process,
//! they share its globals; a test that needs the process to itself, as
//! `table_read_peak`'s counting allocator does, stays a file of its own.

mod common;

mod apply_brush;
mod apply_rollback;
mod arrange_suite;
mod arrangement;
mod blend;
mod blend_shapes;
mod boolean_suite;
mod breakpoints;
mod build;
mod bulk;
mod centroid;
mod chart_clip;
mod chart_styles;
mod charts;
mod clean_up;
mod collections;
mod color_review;
mod components;
mod container;
mod content_fill;
mod credits;
mod deps_forbidden;
mod diff;
mod duplicated_attributes;
mod element;
mod figma_in;
mod find;
mod flex;
mod flex_mapping;
mod flow_vars;
mod grid;
mod grid_mapping;
mod hit_suite;
mod io;
mod items;
mod keying;
mod kit_collections;
mod kit_tokens;
mod kits;
mod knife;
mod lasso;
mod layout_styles;
mod limit_vars;
mod lists;
mod live_brush;
mod markers;
mod matching;
mod merge;
mod motion;
mod motion_path;
mod nested;
mod number_vars;
mod offset_suite;
mod ops;
mod pages;
mod paint_refs;
mod penpot_in;
mod pixel_fit_suite;
mod play_values;
mod propagate;
mod prototype;
mod push;
mod queries;
mod reset;
mod resize_suite;
mod resolve;
mod scripts;
mod shape_builder;
mod shapes;
mod simplify_suite;
mod sketch_in;
mod slices;
mod spine;
mod string_vars;
mod stroke_suite;
mod styles;
mod swap;
mod tables;
mod take;
mod text_styles;
mod tidy_suite;
mod type_vars;
mod undo_suite;
mod variables;
mod variants;
mod verbs;
mod verbs_slips;
mod warp_suite;
