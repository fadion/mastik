//! File-system checks the commands make before they write.

/// Whether `out` is the existing file `input`, by canonical path: the check a
/// command makes before its `-o` replaces one of the files it reads.
pub(crate) fn same_file(out: &std::path::Path, input: &std::path::Path) -> bool {
    std::fs::canonicalize(out).ok() == std::fs::canonicalize(input).ok() && out.exists()
}

/// A folder of this run's own under `parent`, named from `stem`, this process
/// and a random part, created exclusively: a shared temp folder is one another
/// user could have made first, to read or rewrite what is written there.
pub(crate) fn own_temp_dir(
    parent: &std::path::Path,
    stem: &str,
) -> Result<std::path::PathBuf, String> {
    let mut last = None;
    for _ in 0..8 {
        let dir = parent.join(format!(
            "{stem}-{}-{:016x}",
            std::process::id(),
            crate::infra::ids::random_actor()
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(dir),
            Err(e) => return Err(format!("cannot make {}: {e}", dir.display())),
        }
    }
    Err(format!(
        "cannot make a folder of its own in {}: {} is taken",
        parent.display(),
        last.map_or_else(String::new, |d| d.display().to_string())
    ))
}
