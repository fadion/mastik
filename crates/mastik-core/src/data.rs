//! Tables of text cells and the document's data sets that hold them, read by
//! charts and lists alike; [`read`] reads a table from a file's text.

pub mod read;

use crate::chart::{DataLink, MAX_CELL_CHARS};
use crate::document::Document;
use crate::id::{IdSource, NodeId};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The data: named columns and rows of text cells. A column is a number column
/// while every non-empty cell in it parses as one ([`parse_number`]); the type
/// is read, never set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub columns: Vec<Column>,
    /// Each row holds one cell per column, in column order.
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
}

/// A column: its id, which the mapping and the series styles name it by, and
/// its header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub id: ColumnId,
    pub name: String,
}

/// A column's identity within its table, kept across renames and reorders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ColumnId(pub u32);

impl Table {
    /// The column `id`'s place, `None` when the table has none.
    pub fn index_of(&self, id: ColumnId) -> Option<usize> {
        self.columns.iter().position(|c| c.id == id)
    }

    /// The column `id`, `None` when the table has none.
    pub fn column(&self, id: ColumnId) -> Option<&Column> {
        self.columns.iter().find(|c| c.id == id)
    }

    /// A name no column but `except` has: `wanted`, else numbered past it
    /// (*Price 2*), since a list's fill and a re-read's remap find a column
    /// by its name, and two of one name would always find the first.
    pub fn free_column_name(&self, wanted: &str, except: Option<ColumnId>) -> String {
        let taken: FxHashSet<&str> = self
            .columns
            .iter()
            .filter(|c| Some(c.id) != except)
            .map(|c| c.name.as_str())
            .collect();
        free_among(&taken, wanted)
    }

    /// Each column named apart from those before it, a repeat numbered past
    /// (*Price*, *Price 2*): a table written by name always finds the first of
    /// two equal names.
    pub fn name_columns_apart(&mut self) {
        let mut taken: FxHashSet<String> = FxHashSet::default();
        for c in &mut self.columns {
            let free: FxHashSet<&str> = taken.iter().map(String::as_str).collect();
            c.name = free_among(&free, &c.name);
            taken.insert(c.name.clone());
        }
    }

    /// The cells of column `id`, top to bottom; empty when the table has none.
    pub fn cells(&self, id: ColumnId) -> impl Iterator<Item = &str> + '_ {
        let at = self.index_of(id);
        self.rows
            .iter()
            .filter_map(move |r| at.and_then(|i| r.get(i)).map(String::as_str))
    }

    /// Whether column `id` is a number column: at least one cell, and every
    /// non-empty cell a number.
    pub fn is_numeric(&self, id: ColumnId) -> bool {
        let mut any = false;
        for c in self.cells(id) {
            if c.trim().is_empty() {
                continue;
            }
            if parse_number(c).is_none() {
                return false;
            }
            any = true;
        }
        any
    }

    /// An id no column of this table has: past the highest, or the lowest free
    /// one when the highest is `u32::MAX`, as an agent may send.
    pub fn next_column_id(&self) -> ColumnId {
        let taken: FxHashSet<ColumnId> = self.columns.iter().map(|c| c.id).collect();
        let past = self
            .columns
            .iter()
            .map(|c| c.id.0)
            .max()
            .map_or(0, |m| m.wrapping_add(1));
        free_column_id(&taken, past)
    }

    /// This freshly read table's columns renumbered against `old`: a column
    /// whose name `old` also has takes that column's id, the rest ids `old`
    /// never used. Answers the ids kept. A re-read file numbers its columns by
    /// position, so a reordered file would otherwise move every reader onto the
    /// wrong column.
    pub fn take_ids_by_name(&mut self, old: &Table) -> FxHashSet<ColumnId> {
        let next = old.next_column_id().0.max(self.next_column_id().0);
        let mut taken: FxHashSet<ColumnId> = old.columns.iter().map(|c| c.id).collect();
        let mut kept = FxHashSet::default();
        for c in &mut self.columns {
            let same = old
                .columns
                .iter()
                .find(|o| o.name == c.name && !kept.contains(&o.id));
            c.id = match same {
                Some(o) => o.id,
                None => free_column_id(&taken, next),
            };
            taken.insert(c.id);
            kept.insert(c.id);
        }
        kept
    }
}

/// `wanted` when `taken` lacks it or it is empty, else numbered past it; at
/// most [`MAX_CELL_CHARS`] either way.
pub(crate) fn free_among(taken: &FxHashSet<&str>, wanted: &str) -> String {
    if wanted.is_empty() {
        return String::new();
    }
    crate::naming::free_or_numbered(taken, wanted, MAX_CELL_CHARS)
}

/// The first id from `from` up, wrapping, that `taken` does not hold. A table
/// holds at most [`MAX_COLUMNS`](crate::chart::MAX_COLUMNS), so the search is short.
fn free_column_id(taken: &FxHashSet<ColumnId>, from: u32) -> ColumnId {
    let mut id = from;
    while taken.contains(&ColumnId(id)) {
        id = id.wrapping_add(1);
    }
    ColumnId(id)
}

/// A cell read as a number: an optional sign, digits with an optional `,`
/// thousands separator in groups of three, an optional `.` fraction, and space
/// around. A decimal comma does not parse, and neither does anything that is not
/// finite. `None` for an empty cell.
pub fn parse_number(cell: &str) -> Option<f64> {
    let s = cell.trim();
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    if body.is_empty() {
        return None;
    }
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    if frac.is_some_and(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    if int.is_empty() && frac.is_none() {
        return None;
    }
    if !int.is_empty() {
        let groups: Vec<&str> = int.split(',').collect();
        let digits = |g: &str| !g.is_empty() && g.bytes().all(|b| b.is_ascii_digit());
        let ok = match groups.as_slice() {
            [one] => digits(one),
            [first, rest @ ..] => {
                digits(first) && first.len() <= 3 && rest.iter().all(|g| digits(g) && g.len() == 3)
            }
            [] => false,
        };
        if !ok {
            return None;
        }
    }
    let plain: String = s.chars().filter(|c| *c != ',').collect();
    plain.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A data set's identity in its document.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DataSetId(pub NodeId);

impl std::fmt::Debug for DataSetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "data set {:?}", self.0)
    }
}

/// Written as the node id's wire form, `"<actor-hex>:<seq>"`.
impl Serialize for DataSetId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0.to_wire())
    }
}

impl<'de> Deserialize<'de> for DataSetId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        NodeId::from_wire(&s)
            .map(DataSetId)
            .ok_or_else(|| serde::de::Error::custom(format!("bad id {s:?}")))
    }
}

impl IdSource {
    /// A fresh [`DataSetId`].
    pub fn mint_data_set(&mut self) -> DataSetId {
        DataSetId(self.mint())
    }
}

/// One table the document's lists read: its name, its rows, and the file it was
/// read from while linked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataSet {
    pub id: DataSetId,
    pub name: String,
    pub table: Table,
    /// The file the table was read from, while linked. Never carried by a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<DataLink>,
    /// The pictures the table's cells name: a cell's text (a path beside the
    /// data file) and the picture read from it into the document, filled where
    /// the file is read, since core reads no files. An image property's column
    /// fills from it, or from a cell naming a picture's id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<(String, crate::ImageId)>,
}

impl DataSet {
    /// The picture `cell` names: one read for that cell's text, else the
    /// document's picture of that id.
    pub fn picture(&self, doc: &Document, cell: &str) -> Option<crate::ImageId> {
        let cell = cell.trim();
        if let Some((_, id)) = self.pictures.iter().find(|(c, _)| c == cell) {
            return Some(id.clone());
        }
        let id = crate::ImageId(cell.to_string());
        doc.image(&id).is_some().then_some(id)
    }

    /// The image columns: each with a cell naming a picture ([`Self::picture`]).
    pub fn image_columns(&self, doc: &Document) -> Vec<ColumnId> {
        self.table
            .columns
            .iter()
            .filter(|c| {
                self.table
                    .cells(c.id)
                    .any(|cell| self.picture(doc, cell).is_some())
            })
            .map(|c| c.id)
            .collect()
    }
}

/// The charts reading data set `set`, in id order.
pub fn charts_over(doc: &Document, set: DataSetId) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = doc
        .node_map()
        .values()
        .filter(|n| n.chart().is_some_and(|c| c.data == Some(set)))
        .map(|n| n.id)
        .collect();
    out.sort();
    out
}
