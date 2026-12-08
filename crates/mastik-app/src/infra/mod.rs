//! Plumbing that belongs to no feature: the id policy, writing a file whole,
//! where this machine's own files live, the log, work handed to a worker thread,
//! the HTTP agent, and small file-system rules the CLI commands and the app share.

pub(crate) mod atomic;
pub(crate) mod fs;
pub(crate) mod ids;
pub(crate) mod job;
pub(crate) mod logging;
pub(crate) mod machine_dir;
pub(crate) mod net;
