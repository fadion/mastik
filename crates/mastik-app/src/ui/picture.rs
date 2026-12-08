//! The chrome that draws model values: strokes, eases, the flow well. This subtree is the one
//! part of `ui` that names model types (`mastik_core`); each child is re-exported from
//! [`crate::ui`].

use super::*;

mod ease;
pub use ease::*;
mod stroke;
pub use stroke::*;
mod well;
pub use well::*;
