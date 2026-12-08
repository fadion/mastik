//! What the library's on-disk machine caches (covers, the content index) share:
//! the key a document's entry is cached under, the directory, and the sweep.

use super::ids;
use super::scan::Entry;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A cache key: the document's identity plus its file's modification time, then
/// `suffix`; also the cache file's stem.
///
/// **Both halves, and the mtime is the easy one to leave out**: keyed on the id
/// alone, a document edited on another machine and synced in would stay wrong.
///
/// **The id is checked**: the key becomes a filename, so an id holding `../`
/// would write outside the cache. A malformed id gets no key, as a document
/// with no id does.
pub(crate) fn entry_key(entry: &Entry, suffix: &str) -> Option<String> {
    let id = entry.meta.id.as_deref().filter(|id| ids::is_minted(id))?;
    Some(format!("{id}-{}{suffix}", entry.modified))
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
