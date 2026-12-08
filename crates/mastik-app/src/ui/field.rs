//! The app's fields, each kind in its own file: `value` holds the numeric value fields, their
//! scrubbing, the bare `DragValue`, the slider and the limit rail; `code` the script editor's
//! code field.

use super::*;

mod value;
pub use value::*;
mod code;
pub use code::*;
