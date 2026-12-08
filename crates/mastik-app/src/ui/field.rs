//! The app's fields, each kind in its own file: `value` holds the numeric value fields, their
//! scrubbing, the bare `DragValue`, the slider and the limit rail.

use super::*;

mod value;
pub use value::*;
