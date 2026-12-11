//! The assistant's agent harnesses (`docs/design/assistant.md` §2–§4): finding a coding
//! agent's program, sealing it so it can use Mastik's MCP tools and nothing
//! else, driving its headless mode, and decoding its stream into [`Event`]s.
//!
//! Mastik holds no model and no key: the harness owns the sign-in. Every child
//! runs in a fresh run folder of its session's own, marked with
//! [`AGENT_CHILD_ENV`], with the person's other configuration set aside where
//! the harness allows it. Any skip-permissions or allow-all option is never
//! passed: a headless harness cannot ask, so its allow-list is exactly the
//! tools the chat's access level grants.
#![deny(rustdoc::broken_intra_doc_links, rustdoc::invalid_html_tags)]
#![allow(rustdoc::private_intra_doc_links)]

mod antigravity;
mod context;
mod cursor;
mod find;
mod harness;
mod process;
mod run;
mod session;
mod stream;

pub use context::Reading;
pub use find::{Found, NotFound, find, forget_probes, warm};
pub use harness::{Harness, Seal};
pub use process::process_running;
pub use run::sweep;
pub use session::{Config, Event, Refusal, Session, Turn};

/// Set to `1` on every harness child, so `mastik` can refuse to run under one.
pub const AGENT_CHILD_ENV: &str = "MASTIK_AGENT_CHILD";

/// The name Mastik's MCP server is registered under; its tools reach Claude Code
/// as `mcp__mastik__<tool>`. Antigravity's registry is the person's own, so a
/// session there registers under this name and eight hex digits.
pub const MCP_SERVER: &str = "mastik";
