//! What the readers of other tools' files share (`sketch_in`, `penpot_in`,
//! `figma_in`, `prototype_in`): where entries come from, how what did not map
//! is counted, each row naming its part, and the JSON readings they need — by
//! key, by path, and by Penpot's two spellings of a key.

pub mod figma_in;
mod keyed_archive;
pub mod penpot_in;
pub mod penpot_v1;
mod prototype_in;
pub mod sketch_in;

use crate::image::ImageFormat;
use crate::node::Fill;
use crate::peniko::Color;
use crate::typography::{CharAttrKind, TextStyle};
use serde_json::Value;
use std::collections::BTreeMap;

/// Where a file's entries are read from: the zip, in the app.
pub trait Archive {
    /// The bytes of the entry at `name`, or `None` when there is no such entry.
    fn entry(&mut self, name: &str) -> Option<Vec<u8>>;

    /// Every entry's name, for a format whose index does not list its own
    /// folders. Empty unless the archive can say.
    fn names(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// One kind of thing that did not come in as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmapped {
    pub what: &'static str,
    /// How many, with its noun where a bare number would not say of what.
    pub count: String,
    pub how: &'static str,
    /// What the row is about, so an import that leaves that part out can drop it.
    pub part: Part,
    /// What `count` counts in, a plural or empty, so a part of it can be recounted
    /// ([`count_text`]).
    pub unit: &'static str,
    /// The pages a layer row was counted on, each with its count, so an import
    /// that leaves pages out can recount it; empty for a row about the whole file.
    pub pages: Vec<(crate::NodeId, usize)>,
}

/// `n` things in `unit` (a plural, or empty for a bare number), as a report
/// row's count reads.
pub fn count_text(unit: &str, n: usize) -> String {
    match (unit, n) {
        ("", _) => n.to_string(),
        // Every unit is a plural in `s`; one of it drops the `s`.
        (unit, 1) => format!("1 {}", unit.strip_suffix('s').unwrap_or(unit)),
        (unit, n) => format!("{n} {unit}"),
    }
}

/// The part of a document a report row is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Layers,
    Components,
    Pictures,
    Styles,
    Variables,
}

/// Another tool's file read into a document.
pub struct Read {
    pub doc: crate::Document,
    /// The file's own name, which the copy is filed under; empty for a Sketch
    /// file, which does not carry one.
    pub name: String,
    /// What did not come in as it was, one row per kind, in a stable order.
    pub report: Vec<Unmapped>,
    /// Every font family the text asks for, with how many runs ask for it, so the
    /// caller can say which are not installed.
    pub families: BTreeMap<String, usize>,
}

/// One kind of report row: what it counts, in `unit` (a plural, or empty),
/// `how` it came in, and the part it is about.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    pub(crate) what: &'static str,
    pub(crate) unit: &'static str,
    pub(crate) how: &'static str,
    pub(crate) part: Part,
}

/// A report row's counts by the page each was met on.
type PageCounts = Vec<(crate::NodeId, usize)>;

/// What did not map, counted by kind as a reader meets it.
#[derive(Default)]
pub(crate) struct Tally {
    /// Each kind's total, its row, and its counts by page ([`Unmapped::pages`]).
    rows: BTreeMap<&'static str, (usize, Row, PageCounts)>,
    /// The page a reader is building, which a layer row counted now is on; set
    /// around each page's walk and cleared after the last.
    pub(crate) page: Option<crate::NodeId>,
}

impl Tally {
    /// Count `n` more of `row`, a layer row on [`Self::page`].
    pub(crate) fn count(&mut self, row: Row, n: usize) {
        let (total, _, pages) = self.rows.entry(row.what).or_insert((0, row, Vec::new()));
        *total += n;
        if let Some(page) = self.page.filter(|_| row.part == Part::Layers) {
            match pages.iter_mut().find(|(p, _)| *p == page) {
                Some((_, k)) => *k += n,
                None => pages.push((page, n)),
            }
        }
    }

    /// One row per kind, in a stable order.
    pub(crate) fn into_report(self) -> Vec<Unmapped> {
        self.rows
            .into_values()
            .map(|(n, row, pages)| Unmapped {
                what: row.what,
                count: count_text(row.unit, n),
                how: row.how,
                part: row.part,
                unit: row.unit,
                // A row counted partly outside any page is about the whole file.
                pages: match pages.iter().map(|(_, k)| k).sum::<usize>() == n {
                    true => pages,
                    false => Vec::new(),
                },
            })
            .collect()
    }
}

/// The report rows for a repeated style name and a repeated colour-variable
/// name, apart so an import that leaves styles or variables out drops its own.
const STYLE_NAMES_TWICE: Row = Row {
    what: "Style names used twice",
    unit: "",
    how: "Numbered apart",
    part: Part::Styles,
};
const COLOUR_NAMES_TWICE: Row = Row {
    what: "Colour names used twice",
    unit: "",
    how: "Numbered apart",
    part: Part::Variables,
};

/// The rows more than one reader counts.
pub(crate) const PICTURES_UNREAD: Row = Row {
    what: "Pictures",
    unit: "",
    how: "Could not be read",
    part: Part::Pictures,
};
pub(crate) const UNKNOWN_LAYERS: Row = Row {
    what: "Layers of an unknown kind",
    unit: "",
    how: "Left out",
    part: Part::Layers,
};
/// A frame under a boolean or a mask, which the model refuses
/// (`Document::frame_may_sit_under`); placing it would fail the whole read.
pub(crate) const FRAMES_UNDER_BARS: Row = Row {
    what: "Frames inside booleans or masks",
    unit: "",
    how: "Left out",
    part: Part::Layers,
};
pub(crate) const EXPORT_FORMATS: Row = Row {
    what: "Export formats Mastik lacks",
    unit: "",
    how: "Left out",
    part: Part::Layers,
};
pub(crate) const EXPORT_NAMES: Row = Row {
    what: "Export names without their scale",
    unit: "",
    how: "Given its marker",
    part: Part::Layers,
};
pub(crate) const MAIN_MISSING: Row = Row {
    what: "Instances whose main is not in the file",
    unit: "",
    how: "Kept as plain layers",
    part: Part::Components,
};
pub(crate) const MAIN_UNMATCHED: Row = Row {
    what: "Instances that did not match their main",
    unit: "",
    how: "Kept as plain layers",
    part: Part::Components,
};

/// The names given out so far, per kind of name. Other tools let two styles or
/// two colours share a name, which a document refuses, so a repeat is numbered
/// apart: the second "Shadow" becomes "Shadow 2".
pub(crate) struct Names<K>(rustc_hash::FxHashSet<(K, String)>);

impl<K> Default for Names<K> {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl<K: Copy + Eq + std::hash::Hash> Names<K> {
    /// `name`, or the first free numbering of it, among `kind`'s; `blank` stands
    /// in for an empty one, "Colour" for a colour variable's and "Style" for a
    /// style's. Counts each renaming on `tally`, in the row that `blank` names.
    pub(crate) fn unique(&mut self, kind: K, name: &str, blank: &str, tally: &mut Tally) -> String {
        let stem = if name.trim().is_empty() { blank } else { name };
        let mut out = stem.to_owned();
        let mut n = 1;
        while !self.0.insert((kind, out.clone())) {
            n += 1;
            out = format!("{stem} {n}");
        }
        if n > 1 {
            let row = if blank == "Colour" {
                COLOUR_NAMES_TWICE
            } else {
                STYLE_NAMES_TWICE
            };
            tally.count(row, 1);
        }
        out
    }
}

/// A picture's format by its first bytes.
pub(crate) fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF8") {
        Some(ImageFormat::Gif)
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else {
        None
    }
}

/// A picture's `bytes`, read from the file, placed through the host's `images`
/// and added to the document once: an `AddImage` joins `ops` unless `doc` or
/// `ops` already holds that picture. `None` for bytes that are no picture.
pub(crate) fn land_picture(
    doc: &crate::Document,
    images: &mut dyn crate::image::ImageSink,
    ops: &mut Vec<crate::Operation>,
    bytes: Vec<u8>,
) -> Option<crate::image::ImageId> {
    let format = sniff(&bytes)?;
    let (id, entry) = images.place(bytes, format)?;
    let added = |op: &crate::Operation| matches!(op, crate::Operation::AddImage { id: added, .. } if *added == id);
    if !doc.has_image(&id) && !ops.iter().any(added) {
        ops.push(crate::Operation::AddImage {
            id: id.clone(),
            entry,
        });
    }
    Some(id)
}

/// Apply a reader's `ops` to the document it builds, with what the editor's
/// commit owes them (`propagate::owed`); nothing for none.
pub(crate) fn commit(
    doc: &mut crate::Document,
    ids: &mut crate::IdSource,
    ops: Vec<crate::Operation>,
) -> Result<(), crate::OpError> {
    if ops.is_empty() {
        return Ok(());
    }
    let mut ops = ops;
    // Every effect a reader built is held to the model's caps, as the loader
    // holds a file's: past them `Document::apply` refuses, and the import is
    // one transaction, so one wild blur would refuse the whole file.
    for op in &mut ops {
        let effects = match op {
            crate::Operation::SetEffects { effects, .. } => effects,
            crate::Operation::AddStyle {
                style:
                    crate::style::Style {
                        value: crate::style::StyleValue::Effects(effects),
                        ..
                    },
            } => effects,
            _ => continue,
        };
        for e in effects {
            crate::effect::clamp_blur(&mut e.value);
        }
    }
    let mut tx = crate::Transaction(ops);
    crate::propagate::owed(doc, &mut tx, ids);
    doc.apply(&tx).map(|_| ())
}

/// What every reader builds with: the document, where ids, entries and pictures
/// come from, the ops not yet applied, and what the report and the font check
/// are counted into. A reader's builder holds one beside its own maps.
pub(crate) struct Session<'a> {
    pub(crate) doc: crate::Document,
    pub(crate) ids: &'a mut crate::IdSource,
    pub(crate) archive: &'a mut dyn Archive,
    pub(crate) images: &'a mut dyn crate::image::ImageSink,
    pub(crate) ops: Vec<crate::Operation>,
    /// Picture key → its id, `None` for one that would not read.
    pub(crate) pictures: rustc_hash::FxHashMap<String, Option<crate::image::ImageId>>,
    pub(crate) tally: Tally,
    pub(crate) families: BTreeMap<String, usize>,
}

impl<'a> Session<'a> {
    /// A session building a new document whose first page is `first`.
    pub(crate) fn new(
        first: crate::NodeId,
        ids: &'a mut crate::IdSource,
        archive: &'a mut dyn Archive,
        images: &'a mut dyn crate::image::ImageSink,
    ) -> Self {
        Self {
            doc: crate::Document::new(first),
            ids,
            archive,
            images,
            ops: Vec::new(),
            pictures: Default::default(),
            tally: Tally::default(),
            families: BTreeMap::new(),
        }
    }

    pub(crate) fn push(&mut self, op: crate::Operation) {
        self.ops.push(op);
    }

    pub(crate) fn count(&mut self, row: Row, n: usize) {
        self.tally.count(row, n);
    }

    /// Apply `ops` with what the editor's commit owes them.
    pub(crate) fn commit(&mut self, ops: Vec<crate::Operation>) -> Result<(), crate::OpError> {
        commit(&mut self.doc, self.ids, ops)
    }

    /// The picture under `key`, read once: `bytes` finds it in the archive the
    /// first time the key is asked for, and its answer is kept. `None` for an
    /// empty key.
    pub(crate) fn picture(
        &mut self,
        key: &str,
        bytes: impl FnOnce(&mut dyn Archive) -> Option<Vec<u8>>,
    ) -> Option<crate::image::ImageId> {
        if key.is_empty() {
            return None;
        }
        if let Some(known) = self.pictures.get(key) {
            return known.clone();
        }
        let id = bytes(&mut *self.archive)
            .and_then(|bytes| land_picture(&self.doc, self.images, &mut self.ops, bytes));
        self.pictures.insert(key.to_owned(), id.clone());
        id
    }

    /// A layer's export settings onto `id`, unless it has none.
    pub(crate) fn push_exports(
        &mut self,
        id: crate::NodeId,
        exports: Vec<crate::export::ExportSpec>,
    ) {
        if !exports.is_empty() {
            self.push(crate::Operation::SetExports {
                id,
                exports: crate::item::keyed_by_position(exports),
            });
        }
    }

    /// The finished document, with `name` (empty when the file has none) and
    /// what the session counted.
    pub(crate) fn into_read(self, name: String) -> Read {
        Read {
            doc: self.doc,
            name,
            report: self.tally.into_report(),
            families: self.families,
        }
    }
}

/// A map from a UTF-16 offset, which Sketch's runs and Figma's overrides count
/// in, to a byte offset into `s`.
pub(crate) fn utf16_to_bytes(s: &str) -> impl Fn(usize) -> usize + use<> {
    let mut table = Vec::with_capacity(s.len() + 1);
    for (byte, c) in s.char_indices() {
        for _ in 0..c.len_utf16() {
            table.push(byte);
        }
    }
    table.push(s.len());
    move |u| table.get(u).copied().unwrap_or(*table.last().unwrap_or(&0))
}

/// A visible fill of `c`.
pub(crate) fn solid(c: Color) -> Fill {
    Fill {
        brush: crate::Brush::Solid(c).into(),
        visible: true,
    }
}

/// `style` with every attribute put through [`TextStyle::set`], so a default
/// read from a file holds the canonical lengths and the size range a span over
/// it holds, and equals that span where the file meant the same value.
pub(crate) fn canonical_style(style: TextStyle) -> TextStyle {
    let mut out = style.clone();
    for kind in CharAttrKind::ALL {
        out.set(style.get(kind));
    }
    out
}

pub(crate) fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

pub(crate) fn b_of(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The value at `path`, one key per level down.
pub(crate) fn at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.get(k))
}

pub(crate) fn num_at(v: &Value, path: &[&str]) -> f64 {
    at(v, path).and_then(Value::as_f64).unwrap_or(0.0)
}

pub(crate) fn str_at<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    at(v, path).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn arr_at<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    at(v, path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The value under `camel`, else under `kebab`: Penpot writes a key either way.
pub(crate) fn either<'a>(v: &'a Value, camel: &str, kebab: &str) -> Option<&'a Value> {
    v.get(camel).or_else(|| v.get(kebab))
}

/// [`either`]'s value as a string, empty when it is none.
pub(crate) fn either_str<'a>(v: &'a Value, camel: &str, kebab: &str) -> &'a str {
    either(v, camel, kebab)
        .and_then(Value::as_str)
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row reports the part it was counted with, whatever its words say.
    #[test]
    fn a_row_keeps_the_part_it_was_given() {
        let mut tally = Tally::default();
        let row = Row {
            what: "Component pictures",
            unit: "",
            how: "Left out",
            part: Part::Styles,
        };
        tally.count(row, 2);
        let report = tally.into_report();
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].what, "Component pictures");
        assert_eq!(report[0].count, "2");
        assert_eq!(report[0].part, Part::Styles);
    }
}
