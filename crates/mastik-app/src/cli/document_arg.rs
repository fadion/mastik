//! Whether a first argument names a document, the one test `mastik`'s parser
//! and its console twin (`bin/mastik-cli.rs`, which includes this file by path)
//! must agree on: it decides which command lines open the window.

/// Whether a first argument is a document to open rather than a subcommand: a
/// `.mastik` name, or any file that exists. Anything else stays "unknown command",
/// so a typo of `export` is refused, not opened. A subcommand's name is never a
/// document, even with a file of that name in the working folder.
pub(crate) fn names_a_document(arg: &str) -> bool {
    names_a_document_in(arg, std::path::Path::new(""))
}

/// [`names_a_document`] with a relative `arg` read from the folder `base`
/// rather than the working folder.
pub(crate) fn names_a_document_in(arg: &str, base: &std::path::Path) -> bool {
    let path = base.join(arg);
    !arg.starts_with('-')
        && !COMMANDS.contains(&arg)
        && (path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mastik"))
            || path.is_file())
}

/// Every first word `mastik`'s parser reads as a subcommand (`main.rs · parse`).
pub(crate) const COMMANDS: &[&str] = &[
    "help",
    "version",
    "gui",
    "serve",
    "export",
    "render",
    "diff",
    "tokens",
    "kit",
    "inspect",
    "merge",
    "check",
    "run",
    "mcp-proxy",
];
