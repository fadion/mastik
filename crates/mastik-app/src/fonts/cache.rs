//! The two budgets: which registered preview families to drop, and which cached
//! face files to delete off the disk.

use super::*;

/// Which of `candidates` — `(touched, bytes, family)` — to un-register, to get
/// `total` bytes back under [`PREVIEW_BYTES`] without taking the count below
/// [`PREVIEW_FLOOR`]. Oldest-drawn first.
///
/// Split out from [`FontService::trim_previews`] so the policy can be tested
/// without building a `FontService`.
pub(super) fn families_over_budget(
    mut candidates: Vec<(u64, usize, String)>,
    mut total: usize,
) -> Vec<String> {
    // `touched` leads, so the sort is LRU order; the rest only make ties
    // deterministic.
    candidates.sort_unstable();
    let mut held = candidates.len();
    let mut drop = Vec::new();
    for (_, bytes, family) in candidates {
        if total <= PREVIEW_BYTES || held <= PREVIEW_FLOOR {
            break;
        }
        total = total.saturating_sub(bytes);
        held -= 1;
        drop.push(family);
    }
    drop
}

/// Which of `candidates` — `(used, bytes, path)` — to delete, to get `total` bytes
/// back under `budget`. Least recently used first.
///
/// `budget` is a parameter so a test need not write 256 MB. Split out from
/// [`trim_font_cache`] so the policy can be tested without a real directory.
///
/// No floor, unlike [`families_over_budget`]: this runs once at startup with
/// nothing on screen, so there is nothing to thrash against.
pub(super) fn files_over_budget(
    mut candidates: Vec<(SystemTime, u64, PathBuf)>,
    mut total: u64,
    budget: u64,
) -> Vec<PathBuf> {
    // `used` leads, so the sort is LRU order; the rest only make ties
    // deterministic.
    candidates.sort_unstable();
    let mut drop = Vec::new();
    for (_, bytes, path) in candidates {
        if total <= budget {
            break;
        }
        total = total.saturating_sub(bytes);
        drop.push(path);
    }
    drop
}

/// Delete the least recently used cached faces until the directory is back under
/// [`FONT_CACHE_BYTES`].
///
/// Run once, off the startup path, which is what makes the missing floor safe (see
/// [`files_over_budget`]).
///
/// "Least recently used" rests on the mtime: [`load_face`] touches the file on a
/// cache hit, so the stamp means "last wanted". Subdirectories and unreadable
/// entries are skipped; they are not this function's to delete.
///
/// [`load_face`]: super::faces::load_face
pub(super) fn trim_font_cache(dir: &Path, budget: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let (mut total, mut candidates) = (0_u64, Vec::new());
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        // An unknown mtime sorts as the epoch, i.e. goes first (as in `is_fresh`).
        let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total += meta.len();
        candidates.push((used, meta.len(), entry.path()));
    }
    if total <= budget {
        return;
    }
    for path in files_over_budget(candidates, total, budget) {
        let _ = std::fs::remove_file(path);
    }
}

/// Stamp a cached face as used now, so [`trim_font_cache`]'s "oldest first" means
/// least recently *wanted* rather than first downloaded.
///
/// Opened for writing because `File::set_modified` needs write access on Windows;
/// `write(true)` alone does not truncate. Every failure is ignored: an untouched
/// file is evicted a little early, costing one re-download.
pub(super) fn touch(path: &Path) {
    let _ = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(SystemTime::now()));
}
