//! Whether a first argument names a document, the one test `mastik`'s parser
//! and its console twin (`bin/mastik-cli.rs`, which includes this file by path)
//! must agree on: it decides which command lines open the window.

/// Whether a first argument is a document to open rather than a subcommand: a
/// `.mastik` name, or any file that exists. Anything else stays "unknown command",
/// so a typo of `export` is refused, not opened.
pub(crate) fn names_a_document(arg: &str) -> bool {
    let path = std::path::Path::new(arg);
    !arg.starts_with('-')
        && (path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mastik"))
            || path.is_file())
}
