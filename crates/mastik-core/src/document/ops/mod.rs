//! The operation handlers `apply_op` dispatches to, one child per table or
//! node part they write. Each returns the operation that undoes it.

mod layout;
mod pages_guides;
mod paint;
mod prototype;
mod text;
mod tree;
mod variables;
