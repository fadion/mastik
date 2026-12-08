//! The app's fields, each kind in its own file: `value` holds the numeric value fields, their
//! scrubbing, the bare `DragValue`, the slider and the limit rail; `code` the script editor's
//! code field; `text` the field ground and rows, the text fields and the search box.

use super::*;

mod value;
pub use value::*;
mod code;
pub use code::*;
mod text;
pub use text::*;
