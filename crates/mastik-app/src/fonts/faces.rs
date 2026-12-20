//! Which files back a family — system, web and subset faces — and how one
//! face's bytes are read, fetched and decoded.

use super::*;

// ---------------------------------------------------------------------------
// Face lists
// ---------------------------------------------------------------------------

/// The system files backing `family`, the regular upright first.
///
/// Non-file sources are skipped: `load_system_fonts` only ever produces file
/// sources, and a worker thread reads bytes by path rather than borrowing the
/// database.
pub(super) fn system_faces(db: &fontdb::Database, family: &str, want: Want) -> Vec<FaceSpec> {
    let mut faces: Vec<(bool, PathBuf)> = Vec::new();
    let mut seen = HashSet::new();
    for face in db.faces() {
        if !face.families.iter().any(|(n, _)| n == family) {
            continue;
        }
        let fontdb::Source::File(path) = &face.source else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let regular = face.weight.0 == 400 && face.style == fontdb::Style::Normal;
        faces.push((regular, path.clone()));
    }
    // The regular upright leads: it is what a preview draws and what the
    // document shapes with while the rest are still arriving.
    faces.sort_by_key(|(regular, _)| !*regular);
    if want == Want::Preview {
        faces.truncate(1);
    }
    faces.truncate(MAX_FACES);
    faces
        .into_iter()
        .map(|(_, path)| FaceSpec {
            key: path.display().to_string(),
            source: FaceSource::File(path),
            variable: false,
            alias: false,
        })
        .collect()
}

/// The Fontsource files backing `entry`, the primary face first.
pub(super) fn web_faces(entry: &CatalogEntry, dir: &Path, want: Want) -> Vec<FaceSpec> {
    // A variable file is one download for every weight, and the axis rows and
    // variant list are read from its own `fvar` (§9.2 Font tab). Two files at most.
    // Registered under the catalog's name, which is what documents and the picker
    // say: a file can name itself otherwise (Nunito Sans's is "Nunito Sans 12pt").
    files_of(entry, &entry.subset, true, dir, want)
}

/// The files of one of `entry`'s other subsets, registered under its alias.
///
/// A CJK subset is a few megabytes a file and has no variable file, so it is the
/// regular and the bold alone; any other comes as the family's default does.
pub(super) fn subset_faces(entry: &CatalogEntry, subset: Subset, dir: &Path) -> Vec<FaceSpec> {
    if !subset.is_heavy() {
        return files_of(entry, subset.name(), true, dir, Want::Full);
    }
    let mut weights: Vec<u16> = [400, 700]
        .into_iter()
        .map(|w| nearest(&entry.weights, w))
        .collect();
    weights.dedup();
    weights
        .into_iter()
        .map(|w| static_face(entry, subset.name(), w, "normal", true, dir))
        .collect()
}

/// The files of `entry`'s `subset`, the primary face first.
fn files_of(
    entry: &CatalogEntry,
    subset: &str,
    alias: bool,
    dir: &Path,
    want: Want,
) -> Vec<FaceSpec> {
    if let Some(cut) = &entry.cut {
        let mut out = vec![vf_face(entry, subset, cut, "normal", alias, dir)];
        if want == Want::Full && entry.vf_italic {
            out.push(vf_face(entry, subset, cut, "italic", alias, dir));
        }
        return out;
    }

    let mut weights = entry.weights.clone();
    weights.sort_unstable();
    let styles: Vec<&str> = ["normal", "italic"]
        .into_iter()
        .filter(|s| entry.styles.iter().any(|x| x == s))
        .collect();
    let styles = if styles.is_empty() {
        vec!["normal"]
    } else {
        styles
    };
    let primary_weight = nearest(&weights, 400);
    let primary_style = if styles.contains(&"normal") {
        "normal"
    } else {
        styles[0]
    };

    let face = |weight, style| static_face(entry, subset, weight, style, alias, dir);
    let mut out = vec![face(primary_weight, primary_style)];
    if want == Want::Preview {
        return out;
    }
    for weight in &weights {
        for style in &styles {
            if (*weight, *style) != (primary_weight, primary_style) {
                out.push(face(*weight, style));
            }
        }
    }
    out.truncate(MAX_FACES);
    out
}

fn vf_face(
    entry: &CatalogEntry,
    subset: &str,
    cut: &str,
    style: &str,
    alias: bool,
    dir: &Path,
) -> FaceSpec {
    // `.ttf`, not `.woff2`: the cache holds the decoded bytes so the decompress
    // happens once ever, not once per launch.
    let key = format!("{}-{}-{}-{}.vf.ttf", entry.id, subset, cut, style);
    FaceSpec {
        source: FaceSource::Web {
            url: format!(
                "{FONTSOURCE_CDN}/{}:vf@latest/{}-{}-{}.woff2",
                entry.id, subset, cut, style
            ),
            cache: dir.join(&key),
        },
        key,
        variable: true,
        alias,
    }
}

fn static_face(
    entry: &CatalogEntry,
    subset: &str,
    weight: u16,
    style: &str,
    alias: bool,
    dir: &Path,
) -> FaceSpec {
    let key = format!("{}-{}-{}-{}.ttf", entry.id, subset, weight, style);
    FaceSpec {
        source: FaceSource::Web {
            url: format!(
                "{FONTSOURCE_CDN}/{}@latest/{}-{}-{}.ttf",
                entry.id, subset, weight, style
            ),
            cache: dir.join(&key),
        },
        key,
        variable: false,
        alias,
    }
}

/// The offered weight closest to `target`, or `target` itself for a family that
/// lists none.
pub(super) fn nearest(weights: &[u16], target: u16) -> u16 {
    weights
        .iter()
        .copied()
        .min_by_key(|w| w.abs_diff(target))
        .unwrap_or(target)
}

// ---------------------------------------------------------------------------
// I/O
// ---------------------------------------------------------------------------

/// [`load_face`] with an unwind guard, which is what a worker actually calls
/// (§15 D450).
///
/// A decoder panic would otherwise leave the worker's loop: the thread is lost
/// and the job's `FontMsg::Failed` is never sent, so the family reads as loading
/// for ever. A caught unwind is exactly an `Err`, and the guard sits at the seam
/// every call goes through (§15 D239), covering `fontdb`, `std::fs::read` and the
/// next decoder. Inert under `panic = "abort"`, which is a build failure (§15 D445).
///
/// An unwind is [`FaceFailure::Decode`], not `Fetch`: the bytes are in hand by the
/// time a decoder panics, and `Decode` keeps the static-cut fallback reachable.
pub(super) fn load_one_face(agent: &ureq::Agent, spec: &FaceSpec) -> Result<Vec<u8>, FaceFailure> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_face(agent, spec)))
        .unwrap_or(Err(FaceFailure::Decode))
}

/// Read one face's bytes: from the disk cache or the local file if it is there,
/// from the CDN if it is not. Decodes woff2 and caches the result decoded.
pub(super) fn load_face(agent: &ureq::Agent, spec: &FaceSpec) -> Result<Vec<u8>, FaceFailure> {
    match &spec.source {
        // A local file that will not open is `Fetch`; one that opens and is not
        // sfnt is `Decode`, as the web arm reaches through `sfnt_from`.
        FaceSource::File(path) => match std::fs::read(path) {
            Err(_) => Err(FaceFailure::Fetch),
            Ok(b) if is_sfnt(&b) => Ok(b),
            Ok(_) => Err(FaceFailure::Decode),
        },
        FaceSource::Web { url, cache } => {
            if let Ok(bytes) = std::fs::read(cache) {
                if is_whole_sfnt(&bytes) {
                    touch(cache);
                    return Ok(bytes);
                }
                // A file cut short would be trusted, and touched fresh, on every
                // launch: drop it so the download below replaces it.
                let _ = std::fs::remove_file(cache);
            }
            let raw = download(agent, url).ok_or(FaceFailure::Fetch)?;
            let bytes = sfnt_from(raw).ok_or(FaceFailure::Decode)?;
            // Through a temporary name, so a kill or a full disk mid-write leaves no
            // half file under the cache's name.
            let part = cache.with_extension("part");
            if std::fs::write(&part, &bytes).is_ok() {
                let _ = std::fs::rename(&part, cache);
            } else {
                let _ = std::fs::remove_file(&part);
            }
            Ok(bytes)
        }
    }
}

/// Downloaded bytes as sfnt — decompressing woff2 — or `None` if they are not a
/// font this app can read (§15 D450).
///
/// The woff2 decoder panics on malformed input (a 53-byte file declaring an
/// oversized table suffices; the dependency's header check is a `TODO`), and
/// `.ok()` turns an `Err` into `None` but cannot see an unwind. Extracted from
/// `load_face` so the guard sits where the panic is and a test can drive it.
///
/// [`load_one_face`] guards the whole job as well, and that is not redundant:
/// this is the decoder known to panic, that one covers everything else.
pub(super) fn sfnt_from(raw: Vec<u8>) -> Option<Vec<u8>> {
    let bytes = if woff2::decode::is_woff2(&raw) {
        // An abort is no unwind: the decoder's allocation past memory is not
        // caught below, so its sizes are weighed first.
        if !woff2_within(&raw, MAX_SFNT_BYTES) {
            return None;
        }
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            woff2::convert_woff2_to_ttf(&mut &raw[..]).ok()
        }))
        .ok()
        .flatten()?
    } else {
        raw
    };
    is_sfnt(&bytes).then_some(bytes)
}

/// The largest font a woff2 may decode to. The largest real Fontsource variable
/// file is a few MB.
const MAX_SFNT_BYTES: u64 = 64 * 1024 * 1024;

/// Whether woff2 `raw` declares a font within `cap` bytes and its brotli stream
/// inflates within `cap`, counted as it inflates. `woff2-patched` sizes its
/// output from the header unchecked and inflates into an unbounded buffer, so a
/// stream of a few MB expanding to gigabytes would abort the app on every
/// launch that prefetches it. The directory is walked by the decoder's own
/// rules, and the stream weighed is the one it inflates: everything after the
/// directory. A collection (`ttcf`), a directory this cannot walk, or tables
/// whose lengths sum past `cap` answer false.
pub(super) fn woff2_within(raw: &[u8], cap: u64) -> bool {
    use std::io::Read;
    let u32_at = |at: usize| Some(u32::from_be_bytes(raw.get(at..at + 4)?.try_into().ok()?));
    let u16_at = |at: usize| Some(u16::from_be_bytes(raw.get(at..at + 2)?.try_into().ok()?));
    let header = (|| {
        let flavor = u32_at(4)?;
        let tables = u16_at(12)?;
        let total_sfnt = u32_at(16)?;
        Some((flavor, tables, total_sfnt))
    })();
    let Some((flavor, tables, total_sfnt)) = header else {
        return false;
    };
    if flavor == u32::from_be_bytes(*b"ttcf") || u64::from(total_sfnt) > cap {
        return false;
    }
    // The table directory, to find where the stream starts.
    let mut at = 48usize;
    let base128 = |at: &mut usize| -> Option<u32> {
        let mut v = 0u32;
        for i in 0..5 {
            let b = *raw.get(*at)?;
            *at += 1;
            if i == 0 && b == 0x80 {
                return None;
            }
            v = v.checked_mul(128)? | u32::from(b & 0x7f);
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    };
    // What the decoder reserves before inflating: every table's source length.
    let mut sources = 0u64;
    for _ in 0..tables {
        let Some(&flags) = raw.get(at) else {
            return false;
        };
        at += 1;
        // The tag resolved, as the decoder does: an index into the known tags
        // (`glyf` 10, `loca` 11), or spelled out after index 63.
        let index = flags & 0x3f;
        let glyf_or_loca = match index {
            0x3f => {
                let Some(tag) = raw.get(at..at + 4) else {
                    return false;
                };
                at += 4;
                tag == b"glyf" || tag == b"loca"
            }
            i => i == 10 || i == 11,
        };
        let Some(orig) = base128(&mut at) else {
            return false;
        };
        // `glyf` and `loca` carry a transform length at every version but 3,
        // every other table at every version but 0.
        let version = flags >> 6;
        let transformed = match glyf_or_loca {
            true => version != 3,
            false => version != 0,
        };
        let source = match transformed {
            true => match base128(&mut at) {
                Some(n) => n,
                None => return false,
            },
            false => orig,
        };
        sources += u64::from(source);
    }
    if sources > cap {
        return false;
    }
    let Some(stream) = raw.get(at..) else {
        return false;
    };
    let mut inflated = brotli_decompressor::Decompressor::new(stream, 64 * 1024).take(cap + 1);
    let mut sink = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        match inflated.read(&mut sink) {
            Ok(0) => return true,
            Ok(n) => {
                total += n as u64;
                if total > cap {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}

/// Cheap sanity check that bytes begin with a known sfnt signature, so a stray
/// error page never reaches the shaper.
pub(super) fn is_sfnt(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(0..4),
        Some(&[0x00, 0x01, 0x00, 0x00]) // TrueType
            | Some(b"OTTO")             // CFF/OpenType
            | Some(b"true")
            | Some(b"ttcf") // collection
    )
}

/// Whether `bytes` is sfnt and every table its directory names lies inside it.
///
/// [`is_sfnt`] reads four bytes, which a cache file cut short by a full disk or a
/// kill mid-write still has; its tables would then draw blank or not register.
pub(super) fn is_whole_sfnt(bytes: &[u8]) -> bool {
    if !is_sfnt(bytes) {
        return false;
    }
    let u32_at = |o: usize| {
        bytes
            .get(o..o + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    // A collection's header lists the offset of each font's own directory.
    let starts: Option<Vec<usize>> = if bytes.starts_with(b"ttcf") {
        let Some(n) = u32_at(8) else {
            return false;
        };
        (0..n as usize)
            .map(|i| u32_at(12 + 4 * i).map(|o| o as usize))
            .collect()
    } else {
        Some(vec![0])
    };
    let Some(starts) = starts else {
        return false;
    };
    starts.into_iter().all(|start| {
        let Some(tables) = bytes
            .get(start + 4..start + 6)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
        else {
            return false;
        };
        (0..usize::from(tables)).all(|i| {
            let record = start + 12 + 16 * i;
            match (u32_at(record + 8), u32_at(record + 12)) {
                (Some(offset), Some(len)) => {
                    u64::from(offset) + u64::from(len) <= bytes.len() as u64
                }
                _ => false,
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::woff2_within;

    /// A one-table woff2 whose directory entry is `entry`, followed by `stream`.
    fn woff2(entry: &[u8], stream: &[u8]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(b"wOF2");
        f.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // flavor
        f.extend_from_slice(&0u32.to_be_bytes()); // length
        f.extend_from_slice(&1u16.to_be_bytes()); // numTables
        f.extend_from_slice(&0u16.to_be_bytes()); // reserved
        f.extend_from_slice(&40u32.to_be_bytes()); // totalSfntSize, within every cap below
        f.extend_from_slice(&1u32.to_be_bytes()); // totalCompressedSize
        f.extend_from_slice(&[0u8; 24]); // versions, meta and private
        f.extend_from_slice(entry);
        f.extend_from_slice(stream);
        f
    }

    /// The directory is walked as the decoder walks it: a spelled-out `glyf` at
    /// version 0 carries a transform length, so a decoy empty stream (`0x06`) in
    /// that slot does not hide the stream the decoder inflates; and a declared
    /// table length past the cap is refused before the decoder reserves it.
    /// flip: `woff2_within` resolving transforms by the tag index alone → fails
    /// at "the decoder's stream".
    #[test]
    fn the_woff2_directory_is_walked_by_the_decoders_rules() {
        // One stored (uncompressed) brotli meta-block of 100 bytes, then the last.
        let mut stream = vec![0x30, 0x06, 0x10];
        stream.extend_from_slice(&[7u8; 100]);
        stream.push(0x03);
        let mut glyf = vec![0x3f];
        glyf.extend_from_slice(b"glyf");
        glyf.extend_from_slice(&[0x01, 0x06]); // origLength 1, transformLength 6
        assert!(
            !woff2_within(&woff2(&glyf, &stream), 50),
            "the decoder's stream, past the cap"
        );
        assert!(
            woff2_within(&woff2(&glyf, &stream), 1_000),
            "control: within the cap"
        );
        // An untransformed `cmap` declaring 2^28 bytes.
        let huge = [0x00, 0x81, 0x80, 0x80, 0x80, 0x00];
        assert!(
            !woff2_within(&woff2(&huge, &stream), 1_000),
            "a declared length past the cap"
        );
    }
}
