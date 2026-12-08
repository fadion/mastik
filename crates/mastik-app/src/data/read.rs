//! A data file read and parsed on a worker: the read in flight, what it lands
//! as, and the decoding of a file's bytes as text.

use super::import_box::stat_of;
use mastik_core::NodeId;
use mastik_core::chart::table_io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A chart data file being read and parsed on a worker, and what its answer
/// is for. One at a time: a second read replaces the first, which stops
/// before its next parse and whose answer is dropped.
pub(crate) struct ChartRead {
    pub(super) job: crate::infra::job::Job<Result<Vec<Parsed>, String>>,
    pub(super) then: Then,
    pub(super) _stop: StopOnDrop,
}

/// Raises its flag when dropped: the read it belongs to was replaced or landed.
pub(super) struct StopOnDrop(pub(super) Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A file as the worker read it, under one header choice.
pub(crate) struct Parsed {
    pub(super) text: String,
    pub(crate) read: table_io::Read,
    /// Its stat as read, for the link.
    pub(crate) stat: Option<(u64, u64)>,
}

/// What a read lands as.
pub(crate) enum Then {
    /// A new list around this instance, over a data set read from `path`
    /// (`data::lists`).
    List {
        instance: NodeId,
        path: PathBuf,
        linkable: bool,
    },
    /// List `list` moved onto a new data set read from `path`.
    ListData {
        list: NodeId,
        path: PathBuf,
        linkable: bool,
    },
    /// Chart `chart` moved onto a new data set read from `path`.
    ChartData {
        chart: NodeId,
        path: PathBuf,
        linkable: bool,
    },
    /// The import box adding a new table to *Data tables*.
    Table { path: PathBuf, linkable: bool },
    /// Data set `set` read again from its linked file, under its header choice;
    /// `relink` when `path` is a file picked to replace a missing one.
    DataSet {
        set: mastik_core::list::DataSetId,
        path: String,
        relink: bool,
    },
    /// The import box for this chart; `linkable` when the file came with a path.
    Import {
        chart: NodeId,
        path: PathBuf,
        linkable: bool,
    },
    /// *Update chart data* for every chart linking `path`, read once under
    /// each header choice those charts made, in `headers`' order.
    Update {
        path: String,
        headers: Vec<Option<bool>>,
    },
    /// A new chart at this point, linked to `path` when `linkable` (a browser
    /// drop's path is only its name).
    Insert {
        at: mastik_core::kurbo::Point,
        path: PathBuf,
        linkable: bool,
    },
}

/// Where a read's bytes come from: a file, or a browser drop's bytes.
pub(crate) enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// Read `source` and parse it as `format` once per header choice in `headers`
/// (`None` guessed), a file by the tokens link's rules; `Err` says why not.
/// The stat is taken before the read, so a write landing during it leaves the
/// link reading as changed. `stop` ends it before the next parse.
pub(super) fn read_source(
    source: Source,
    format: table_io::Format,
    headers: &[Option<bool>],
    stop: &AtomicBool,
) -> Result<Vec<Parsed>, String> {
    read_source_with(source, format, headers, stop, || {})
}

/// [`read_source`] with `between` run after the stat and the read, before the
/// parse: a test's writer racing the read.
pub(super) fn read_source_with(
    source: Source,
    format: table_io::Format,
    headers: &[Option<bool>],
    stop: &AtomicBool,
    between: impl FnOnce(),
) -> Result<Vec<Parsed>, String> {
    let max = crate::data::link::MAX_READ;
    let (bytes, stat) = match source {
        Source::File(path) => {
            let stat = stat_of(&path);
            (crate::data::link::read_linked_bytes(&path, max)?, stat)
        }
        Source::Bytes(b) if b.len() as u64 > max => {
            return Err(format!("larger than {} MB", max / (1024 * 1024)));
        }
        Source::Bytes(b) => (b, None),
    };
    between();
    let text = decode(&bytes);
    drop(bytes);
    let mut out = Vec::with_capacity(headers.len());
    for header in headers {
        if stop.load(Ordering::Relaxed) {
            return Err("replaced by another read".into());
        }
        let read = table_io::read(&text, format, *header).map_err(|e| e.to_string())?;
        out.push(Parsed {
            text: text.clone(),
            read,
            stat,
        });
    }
    Ok(out)
}

/// A data file's bytes as text: UTF-8, UTF-16 by its byte-order mark, else
/// Windows-1252, the code page Excel writes *CSV (Comma delimited)* in, which
/// covers Latin-1 too.
fn decode(bytes: &[u8]) -> String {
    if let Some(text) = utf16_by_bom(bytes) {
        return text;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    /// 0x80–0x9F in Windows-1252; the five it leaves undefined pass through.
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

/// `bytes` as UTF-16 when they open with its byte-order mark, little- or
/// big-endian, as Windows PowerShell 5.1's `>` writes; `None` without one.
pub(crate) fn utf16_by_bom(bytes: &[u8]) -> Option<String> {
    let (rest, be) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (rest, false),
        [0xFE, 0xFF, rest @ ..] => (rest, true),
        _ => return None,
    };
    let units: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| match be {
            true => u16::from_be_bytes(*p),
            false => u16::from_le_bytes(*p),
        })
        .collect();
    Some(String::from_utf16_lossy(&units))
}
