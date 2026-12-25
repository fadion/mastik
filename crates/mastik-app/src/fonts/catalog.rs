//! The Fontsource catalog: the thread that loads it from disk and the network,
//! the fetch and its parse, the disk copy, and the one HTTP agent.

use super::*;

/// Start the catalog thread and hand back the receiver it will send on: the disk
/// copy first and the network second, so the picker has the full library on the
/// frame it first opens — and offline, where the fetch never lands at all (§5.4a).
///
/// The network half is gated on the disk copy's age ([`CATALOG_MAX_AGE`]). A
/// function rather than a block in [`FontService::new`] because turning web fonts
/// on mid-session starts it too; the sender must not outlive the thread
/// (`catalog_done` reads the channel disconnecting), so only the receiver returns.
pub(super) fn spawn_catalog(
    ctx: &egui::Context,
    agent: &ureq::Agent,
    path: PathBuf,
    live: Arc<std::sync::atomic::AtomicBool>,
) -> Receiver<Vec<CatalogEntry>> {
    let (tx, rx) = channel();
    let agent = agent.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        // Freshness is asked of a copy we could actually read: a recent but corrupt
        // file has a good mtime and no catalog.
        let disk = read_catalog(&path);
        // A copy written before the subset lists were kept is stale whatever its age.
        let fresh = disk
            .as_ref()
            .is_some_and(|d| d.iter().any(|e| !e.subsets.is_empty()))
            && is_fresh(&path, CATALOG_MAX_AGE);
        if let Some(entries) = disk
            && tx.send(entries).is_ok()
        {
            ctx.request_repaint();
        }
        if fresh {
            return;
        }
        // The switch, asked immediately before the network: the disk copy above is
        // local and sent either way, but everything past here is a request (§15 D330).
        let live = || live.load(std::sync::atomic::Ordering::Relaxed);
        if !live() {
            return;
        }
        if let Some(entries) = fetch_catalog(&agent) {
            // Asked again on the way back: `fetch_catalog` blocks, and the user may
            // have turned the switch off while it was out.
            if !live() {
                return;
            }
            write_catalog(&path, &entries);
            if tx.send(entries).is_ok() {
                ctx.request_repaint();
            }
        }
    });
    rx
}

/// The one agent every request in this process goes through, with deadlines on
/// it.
///
/// `ureq::Agent::new_with_defaults()` has no timeouts at all (§15 D441), so a
/// stalled server would block a worker for the session, and with `WORKERS` at 6 a
/// bad network ends all font loading. The `.limit()` on the body bounds bytes,
/// which a stall never reaches.
pub(super) fn agent() -> ureq::Agent {
    crate::infra::net::agent(crate::infra::net::Deadlines::STANDARD, true)
}

pub(super) fn download(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    let mut resp = agent.get(url).call().ok()?;
    crate::infra::net::read_capped(resp.body_mut(), 64 * 1024 * 1024).ok()
}

/// Fetch + parse the Fontsource catalog, keeping only Google Fonts families and
/// folding in each family's variable file, where it has one.
pub(super) fn fetch_catalog(agent: &ureq::Agent) -> Option<Vec<CatalogEntry>> {
    /// Raw Fontsource list-API item.
    #[derive(serde::Deserialize)]
    struct Item {
        id: String,
        family: String,
        weights: Vec<u16>,
        styles: Vec<String>,
        #[serde(rename = "defSubset")]
        def_subset: String,
        #[serde(default)]
        subsets: Vec<String>,
        #[serde(rename = "type")]
        kind: String,
    }
    /// Raw item from the variable-fonts endpoint. The axis names are taken, and
    /// `opsz`'s default ([`axis_default`]); the ranges are read from the face's
    /// own `fvar`.
    #[derive(serde::Deserialize)]
    struct Variable {
        axes: HashMap<String, serde_json::Value>,
    }

    let list: Vec<Item> = serde_json::from_slice(&fetch(agent, FONTSOURCE_LIST)?).ok()?;
    // A missing variable list is not a failed catalog: every family still has
    // its static cuts.
    let variable: HashMap<String, Variable> = fetch(agent, FONTSOURCE_VARIABLE)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    Some(
        list.into_iter()
            .filter(|i| i.kind == "google")
            // Both fields end up in the cache filename and are the whole untrusted
            // surface. See [`is_catalog_token`].
            .filter(|i| is_catalog_token(&i.id) && is_catalog_token(&i.def_subset))
            .map(|i| {
                let axes = variable.get(&i.id).map(|v| &v.axes);
                CatalogEntry {
                    cut: axes.and_then(|a| variable_cut(a.keys().map(String::as_str))),
                    vf_italic: axes.is_some_and(|a| a.contains_key("ital")),
                    opsz: axes.and_then(|a| axis_default(a.get("opsz")?)),
                    id: i.id,
                    family: i.family,
                    weights: i.weights,
                    styles: i.styles,
                    subset: i.def_subset,
                    // Only compared against `Subset::name`, never put in a path.
                    subsets: i.subsets,
                }
            })
            .collect(),
    )
}

/// An axis's default as the variable-fonts endpoint writes it: `"default": "14"`.
pub(super) fn axis_default(axis: &serde_json::Value) -> Option<f64> {
    let default = axis.get("default")?;
    let number = default.as_f64();
    let number = number.or_else(|| default.as_str()?.parse().ok());
    number.filter(|n| n.is_finite())
}

/// Which variable file a family with these axes publishes.
///
/// Fontsource names the file after the axis set it carries (probed against the CDN):
///
/// - `wght` — exists exactly when the family has a weight axis.
/// - `standard` — every axis except `ital`, published only when there is
///   something besides weight (Roboto's `wght`+`wdth`). Preferred over `wght`.
/// - `full` — the fallback for a family with no weight axis at all.
pub(super) fn variable_cut<'a>(axes: impl Iterator<Item = &'a str>) -> Option<String> {
    let axes: Vec<&str> = axes.collect();
    if axes.is_empty() {
        return None;
    }
    let has_weight = axes.contains(&"wght");
    let others = axes.iter().any(|a| *a != "wght" && *a != "ital");
    Some(
        match (has_weight, others) {
            (false, _) => "full",
            (true, true) => "standard",
            (true, false) => "wght",
        }
        .to_string(),
    )
}

fn fetch(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    download(agent, url)
}

/// Whether `path` was written less than `max_age` ago.
///
/// Every uncertain answer (missing file, unreadable mtime, a stamp in the future)
/// is "not fresh": an unneeded refresh costs two requests, a wrongly skipped one
/// a catalog that never updates.
pub(super) fn is_fresh(path: &Path, max_age: std::time::Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < max_age))
}

pub(super) fn read_catalog(path: &Path) -> Option<Vec<CatalogEntry>> {
    let bytes = std::fs::read(path).ok()?;
    let entries: Vec<CatalogEntry> = serde_json::from_slice(&bytes).ok()?;
    // Filtered here as well as at `fetch_catalog`, because the catalog is persisted:
    // one hostile response would otherwise keep working on every later launch.
    let entries: Vec<CatalogEntry> = entries
        .into_iter()
        .filter(|e| is_catalog_token(&e.id) && is_catalog_token(&e.subset))
        .collect();
    (!entries.is_empty()).then_some(entries)
}

/// Whether a value out of the Fontsource catalog is safe to put in a **filename**.
///
/// The id is used as a URL segment and as a local cache path (`dir.join(&key)`),
/// so an id like `"../../AppData/…"` would write a font file outside the cache
/// directory, and an absolute one discards the base. Rejected at the parse rather
/// than sanitised at the join; `[a-z0-9-]` is the shape Fontsource publishes. It
/// needs a hostile API (TLS is verified), so it is a silent filter, not an error.
pub(super) fn is_catalog_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn write_catalog(path: &Path, entries: &[CatalogEntry]) {
    if let Ok(bytes) = serde_json::to_vec(entries) {
        let _ = std::fs::write(path, bytes);
    }
}
