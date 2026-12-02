//! `mastik-app`'s integration tests, one module per subject, linked as one binary:
//! `cargo test -p mastik-app --test all <filter>`. A new subject is a module here
//! rather than a `tests/*.rs` file, which would be one more executable to link and
//! launch.

mod text_scale;
