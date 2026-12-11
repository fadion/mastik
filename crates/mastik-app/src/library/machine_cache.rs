//! What the library's on-disk machine caches (covers, the content index) share:
//! the key a document's entry is cached under, the directory, and the sweep.

use super::ids;
use super::scan::Entry;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A cache key: the document's identity plus its file's modification time (to
/// the nanosecond) and size, then `suffix`; also the cache file's stem.
///
/// **Both halves, and the mtime is the easy one to leave out**: keyed on the id
/// alone, a document edited on another machine and synced in would stay wrong.
/// Whole seconds are not enough either: two writes in one second would share the
/// first one's entry. The stamp holds no `-`, which `cover::base_of` splits on.
///
/// **The id is checked**: the key becomes a filename, so an id holding `../`
/// would write outside the cache. A malformed id gets no key, as a document
/// with no id does.
pub(crate) fn entry_key(entry: &Entry, suffix: &str) -> Option<String> {
    let id = entry.meta.id.as_deref().filter(|id| ids::is_minted(id))?;
    Some(format!(
        "{id}-{}{:09}z{}{suffix}",
        entry.modified, entry.modified_nanos, entry.size
    ))
}

/// The cache directory `name` under the machine directory.
///
/// **`None` under `cfg(test)`, a seam rather than a skipped path**: otherwise
/// the suite would write into, and a sweep delete from, the developer's real
/// cache. A test that wants the disk names its own directory.
pub(crate) fn dir(name: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(crate::infra::machine_dir::root()?.join(name))
}

/// Delete the `ext` files in `dir` whose stem's key — `base` of the stem — is
/// no live document's `key`, so a superseded entry of a document still here
/// goes too.
///
/// **An empty `live` sweeps nothing**: an unlistable root scans as no
/// documents, and the directory is shared by every library on the machine. A
/// stem that is not UTF-8 is no key a cache wrote, and is left.
pub(crate) fn sweep(
    dir: &Path,
    ext: &str,
    live: &[Entry],
    key: impl Fn(&Entry) -> Option<String>,
    base: impl Fn(&str) -> &str,
) {
    if live.is_empty() {
        return;
    }
    let keep: HashSet<String> = live.iter().filter_map(key).collect();
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    for file in files.flatten() {
        let path = file.path();
        if path.extension().and_then(|e| e.to_str()) != Some(ext) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !keep.contains(base(stem)) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two writes of one document in one second are two keys, by their
    /// sub-second time or their size, and the key keeps one `-` before `suffix`.
    /// flip: `entry_key` formatting only the whole seconds → fails at "a later
    /// write in the same second".
    #[test]
    fn two_writes_in_one_second_key_apart() {
        let entry = Entry {
            path: "/lib/doc.mastik".into(),
            stem: "doc".into(),
            meta: mastik_core::meta::DocumentMeta {
                id: Some(super::ids::mint()),
                ..Default::default()
            },
            modified: 1_700_000_000,
            modified_nanos: 100_000_000,
            size: 40,
            unread: false,
        };
        let later = Entry {
            modified_nanos: 700_000_000,
            ..entry.clone()
        };
        let longer = Entry {
            size: 41,
            ..entry.clone()
        };
        let key = entry_key(&entry, "").unwrap();
        assert_ne!(
            Some(&key),
            entry_key(&later, "").as_ref(),
            "a later write in the same second"
        );
        assert_ne!(
            Some(&key),
            entry_key(&longer, "").as_ref(),
            "a write of other length"
        );
        assert_eq!(key.matches('-').count(), 1, "{key}");
    }
}
