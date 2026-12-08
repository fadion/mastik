//! The rules for a file a document links to by path — a tokens file, a data
//! table, a kit: which paths may be looked at, how much of one is read, its stat
//! for a watch, and how the status line names it.

use std::path::Path;

/// A file's modification time in whole seconds and its size.
pub(crate) type Stat = Option<(u64, u64)>;

/// The most of a linked file read: far past any real one, short of a stream
/// that never ends.
pub(crate) const MAX_READ: u64 = 16 * 1024 * 1024;

/// Whether a path a document carries may be looked at: absolute, on a local
/// drive and not a device name. The document is untrusted, and on Windows even
/// a stat of `\\host\share` sends the user's credentials to that host; on Unix
/// a stat under the automount roots `/net/<host>` and `/Network` contacts the
/// host, from the UI thread.
pub(crate) fn local_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    if !path.is_absolute() {
        return false;
    }
    let mut parts = path.components();
    let local = match parts.next() {
        Some(Component::Prefix(p)) => matches!(p.kind(), Prefix::Disk(_)),
        Some(Component::RootDir) => {
            !cfg!(windows)
                && !matches!(parts.next(), Some(Component::Normal(r))
                    if r.eq_ignore_ascii_case("net") || r.eq_ignore_ascii_case("network"))
        }
        _ => false,
    };
    // `C:\any\NUL.json` is the null device on Windows.
    let device = path
        .file_stem()
        .is_some_and(|s| mastik_export::plan::is_device_name(&s.to_string_lossy()));
    local && !(cfg!(windows) && device)
}

/// The linked file's text: a regular local file of UTF-8, read to at most `cap`
/// bytes; `None` for anything else — a share, a device, a pipe, a stream with
/// no end.
pub(crate) fn read_linked(path: &Path, cap: u64) -> Option<String> {
    tokens_text(read_linked_bytes(path, cap).ok()?).ok()
}

/// A tokens file's bytes as text: UTF-16 by its byte-order mark, which Windows
/// PowerShell 5.1's `>` writes, else UTF-8. A UTF-8 mark is left for the parser.
pub(crate) fn tokens_text(bytes: Vec<u8>) -> Result<String, String> {
    match crate::chart_import::utf16_by_bom(&bytes) {
        Some(text) => Ok(text),
        None => String::from_utf8(bytes).map_err(|_| "not UTF-8 or UTF-16 text".to_string()),
    }
}

/// [`read_linked`]'s bytes, whatever their encoding, or why they could not be
/// read, in the status line's words: *not a local file*, *file not found*,
/// *access denied*, *larger than 16 MB*.
pub(crate) fn read_linked_bytes(path: &Path, cap: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let why = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => "file not found".to_string(),
        std::io::ErrorKind::PermissionDenied => "access denied".to_string(),
        _ => format!("cannot be read ({e})"),
    };
    if !local_path(path) {
        return Err("not a local file".into());
    }
    if !std::fs::metadata(path).map_err(why)?.is_file() {
        return Err("not a file".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(why)?
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(why)?;
    match bytes.len() as u64 <= cap {
        true => Ok(bytes),
        false => Err(format!("larger than {} MB", cap / (1024 * 1024))),
    }
}

/// A file's [`Stat`]; `None` when it cannot be read or is not a local file.
pub(crate) fn on_disk(path: &Path) -> Stat {
    if !local_path(path) {
        return None;
    }
    stat(path)
}

/// A file's [`Stat`], whatever its path: for a file the person chose, as the
/// library's kits are, which a share may hold. `None` when it cannot be read.
pub(crate) fn stat(path: &Path) -> Stat {
    let m = std::fs::metadata(path).ok()?;
    let modified = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some((modified, m.len()))
}

/// `tokens.json · kestrel-web/design`: the file and the two folders above it.
pub(crate) fn where_label(path: &Path) -> (String, String) {
    let name = path.file_name().map_or_else(
        || "tokens.json".to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let dirs: Vec<String> = path
        .parent()
        .into_iter()
        .flat_map(|p| p.components().rev().take(2))
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .filter(|c| !c.is_empty() && c != "\\" && c != "/")
        .collect();
    let dirs: Vec<String> = dirs.into_iter().rev().collect();
    (name, dirs.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link's path is looked at only when it is a local regular file: never a
    /// share, a device or a relative path, and a file past the cap is not read.
    /// flip: `local_path` answering `true` for a UNC prefix (on Unix, for an
    /// automount root) → fails at "a share".
    #[test]
    fn a_link_is_read_only_from_a_local_file() {
        const FILE: &str = "{ \"brand\": {} }";
        // On Unix `//host/s` is an ordinary absolute path and `\\host\s` a
        // relative one; only Windows reads either as a share.
        #[cfg(windows)]
        let shares = [
            r"\\attacker.example\s\tokens.json",
            "//attacker.example/s/tokens.json",
        ];
        #[cfg(not(windows))]
        let shares = [
            "/net/attacker.example/s/tokens.json",
            "/Network/Servers/attacker.example/tokens.json",
        ];
        for p in shares {
            assert!(!local_path(Path::new(p)), "a share: {p}");
            assert_eq!(on_disk(Path::new(p)), None, "never stat'd: {p}");
        }
        #[cfg(not(windows))]
        assert!(
            local_path(Path::new("/netstore/tokens.json")),
            "only the automount roots"
        );
        assert!(!local_path(Path::new("tokens.json")), "a relative path");
        #[cfg(windows)]
        for p in [
            r"\\?\C:\t\tokens.json",
            r"\\.\pipe\tokens",
            r"C:\t\NUL.json",
            r"C:\t\com1",
        ] {
            assert!(
                !local_path(Path::new(p)),
                "a device or a verbatim path: {p}"
            );
        }
        #[cfg(unix)]
        assert_eq!(
            read_linked(Path::new("/dev/zero"), MAX_READ),
            None,
            "a device"
        );
        let dir = std::env::temp_dir().join(format!("mastik-link-local-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tokens.json");
        std::fs::write(&path, FILE).unwrap();
        assert!(local_path(&path));
        assert_eq!(read_linked(&path, MAX_READ).as_deref(), Some(FILE));
        assert_eq!(read_linked(&path, 8), None, "past the cap");
        assert_eq!(read_linked(&dir, MAX_READ), None, "a folder");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
