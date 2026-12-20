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

#[cfg(test)]
mod tests {
    use super::own_temp_dir;

    /// Each call makes a new, empty folder of its own, never one that was there,
    /// and a parent it cannot make a folder in is an error, not a fallback.
    /// flip: `own_temp_dir` as `create_dir_all` of a name without its random
    /// part → fails at "a new folder each time".
    #[test]
    fn each_call_makes_a_new_folder_of_its_own() {
        let parent = std::env::temp_dir();
        let a = own_temp_dir(&parent, "mastik-own-dir-test").expect("made");
        let b = own_temp_dir(&parent, "mastik-own-dir-test").expect("made");
        let fresh = |d: &std::path::Path| {
            std::fs::read_dir(d).is_ok_and(|mut entries| entries.next().is_none())
        };
        let (a_fresh, b_fresh) = (fresh(&a), fresh(&b));
        let _ = (std::fs::remove_dir(&a), std::fs::remove_dir(&b));
        assert_ne!(a, b, "a new folder each time");
        assert!(a_fresh && b_fresh, "made empty");

        let file = parent.join(format!("mastik-own-dir-file-{}", std::process::id()));
        std::fs::write(&file, b"").unwrap();
        let under_a_file = own_temp_dir(&file, "x");
        let _ = std::fs::remove_file(&file);
        assert!(under_a_file.is_err(), "no folder under a file");
    }
}
