//! The command line's subcommands, one module each; `main.rs` parses the first
//! argument and hands the rest to the module that owns the command.

pub(crate) mod check;
pub(crate) mod inspect;
pub(crate) mod kit;
pub(crate) mod render;
pub(crate) mod run;
