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
    own_temp_dir_in(parent, stem, crate::infra::ids::random_actor)
}

/// [`own_temp_dir`] with its random parts drawn from `names`, so a test can
/// choose a name that is already taken.
fn own_temp_dir_in(
    parent: &std::path::Path,
    stem: &str,
    mut names: impl FnMut() -> u64,
) -> Result<std::path::PathBuf, String> {
    let mut last = None;
    for _ in 0..8 {
        let dir = parent.join(format!("{stem}-{}-{:016x}", std::process::id(), names()));
        match create_private_dir(&dir) {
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

/// `mkdir`, not `mkdir -p`, owner-only where the platform has modes: on a shared
/// `/tmp` the default mode lets every account read what is written inside.
/// Windows folders inherit the profile's ACL, which other accounts are not in.
fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir(path)
    }
}

#[cfg(test)]
mod tests {
    use super::{own_temp_dir, own_temp_dir_in};

    /// A name already taken is passed over, its folder left as it was; eight
    /// taken names are an error.
    /// flip: `create_private_dir` as `create_dir_all` → fails at "the next name".
    #[test]
    fn a_folder_that_was_there_is_never_used() {
        let parent =
            std::env::temp_dir().join(format!("mastik-own-dir-taken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&parent).unwrap();
        let name = |n: u64| parent.join(format!("s-{}-{n:016x}", std::process::id()));
        std::fs::create_dir(name(1)).unwrap();
        std::fs::write(name(1).join("planted"), b"x").unwrap();
        let mut next = [1u64, 2].into_iter();
        let made = own_temp_dir_in(&parent, "s", || next.next().unwrap_or(3));
        let all_taken = own_temp_dir_in(&parent, "s", || 1);
        let planted = std::fs::read(name(1).join("planted")).ok();
        let _ = std::fs::remove_dir_all(&parent);
        assert_eq!(made.ok(), Some(name(2)), "the next name");
        assert_eq!(
            planted.as_deref(),
            Some(&b"x"[..]),
            "the planted folder untouched"
        );
        assert!(all_taken.is_err(), "eight taken names are an error");
    }

    /// The folder is the owner's alone on a platform with modes.
    #[cfg(unix)]
    #[test]
    fn the_folder_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = own_temp_dir(&std::env::temp_dir(), "mastik-own-dir-mode").expect("made");
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        let _ = std::fs::remove_dir(&dir);
        assert_eq!(mode & 0o777, 0o700);
    }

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
