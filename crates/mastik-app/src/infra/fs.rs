//! File-system checks the commands make before they write.

/// Whether `out` is the existing file `input`, by canonical path: the check a
/// command makes before its `-o` replaces one of the files it reads.
pub(crate) fn same_file(out: &std::path::Path, input: &std::path::Path) -> bool {
    std::fs::canonicalize(out).ok() == std::fs::canonicalize(input).ok() && out.exists()
}
