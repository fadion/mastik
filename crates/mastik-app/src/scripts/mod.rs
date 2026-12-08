//! Command Mode's scripts outside a document: the library folder of `.luau`
//! files. A document's own scripts are `mastik_core::script`'s. Nothing here runs
//! a script.

pub(crate) mod folder;
pub mod library;
pub(crate) mod sources;
