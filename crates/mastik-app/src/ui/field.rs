//! The app's fields: `value` the numeric value fields, scrubbing, the bare `DragValue`, the
//! slider and the limit rail; `code` the script editor's code field; `text` the field ground and
//! rows, the text fields, the search box, inline edits, the edit frame and text drafts.

use super::*;

mod value;
pub use value::*;
mod code;
pub use code::*;
mod text;
pub use text::*;
