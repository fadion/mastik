//! *Fill with content…*: realistic names, addresses, job titles, companies, text,
//! numbers and avatars for the text layers of a selection, a different value per
//! layer, drawn from the tables in `assets/content` (one file per locale, so the
//! fill works offline and a locale is added without code).
//!
//! [`plan`] reads each layer's kind from its name, then its text; groups layers
//! into records whose values agree (a row's email is built from its name); draws
//! every value from a seed, so the same seed gives the same fill; and redraws a
//! value that would overflow a fixed-width line. An avatar is vector art
//! ([`Avatar::art`]) that the caller's [`ImageSink::draw`] turns into a picture.
//!
//! This module holds the options, the plan and the records it groups; the
//! tables are [`locale`], reading a layer's kind is [`kind`], drawing a
//! record's values is [`draw`] and the avatars are [`avatar`].

mod avatar;
mod draw;
mod kind;
mod locale;

pub use avatar::*;
pub use draw::*;
pub use kind::*;
pub use locale::*;

use crate::build::{all_in_document_order, outermost};
use crate::component::main_of;
use crate::image::ImageSink;
use crate::node::{NodeKind, TextRef, TextSizing};
use crate::query::is_effectively_locked;
use crate::seed::{Rng, fnv1a};
use crate::{Document, Fill, NodeId, Operation, Transaction, item::keyed_by_position};
use kurbo::{BezPath, Circle, Rect, Shape};
use peniko::Color;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

// --- the plan -----------------------------------------------------------------

/// What a fill is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The locale's tag ([`Locale::tag`]).
    pub locale: String,
    /// One kind for every text layer, or `None` to read each from its name.
    pub content: Option<Kind>,
    /// Keep a record's values together.
    pub records: bool,
    /// How avatars are drawn, or `None` to leave avatar shapes out.
    pub avatars: Option<AvatarStyle>,
    /// A style chosen for one avatar shape, over [`Self::avatars`]'.
    pub styles: HashMap<NodeId, AvatarStyle>,
    /// The draw: the same seed gives the same values.
    pub seed: u64,
    /// A kind chosen for one layer, `None` meaning *Leave as is*, over the rest.
    pub kinds: HashMap<NodeId, Option<Kind>>,
    /// How many times each layer's value has been redrawn.
    pub redraws: HashMap<NodeId, u64>,
    /// Every email at `example.com`, which can reach no one, instead of a
    /// domain built from a company's name, which may be someone's.
    pub example_emails: bool,
    /// Every layer's values from a table, over [`Self::content`].
    pub table: Option<TableContent>,
    /// A column chosen for one layer, over the rest; a kind chosen for it in
    /// [`Self::kinds`] takes it off its column.
    pub columns: HashMap<NodeId, Cell>,
    /// The row, from 0, the first record takes.
    pub from_row: usize,
    /// Rows dealt by the seed rather than taken in order.
    pub shuffled: bool,
    /// Pictures read beside a linked table that its set does not map yet:
    /// (table, cell, picture). A shape's cell names one of these when
    /// [`crate::list::DataSet::picture`] finds nothing; the caller adds the
    /// pictures and the pairs in the fill's step.
    pub pictures: Vec<(crate::list::DataSetId, String, crate::ImageId)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            locale: "en-US".into(),
            content: None,
            records: true,
            avatars: Some(AvatarStyle::Initials),
            styles: HashMap::new(),
            seed: 0,
            kinds: HashMap::new(),
            redraws: HashMap::new(),
            example_emails: false,
            table: None,
            columns: HashMap::new(),
            from_row: 0,
            shuffled: false,
            pictures: Vec::new(),
        }
    }
}

/// A column of one of the document's tables.
pub type Cell = (crate::list::DataSetId, crate::chart::ColumnId);

/// What *Content* takes from a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableContent {
    /// A layer named like a column (ignoring case, spaces, dashes and
    /// underscores) takes it; every other layer is read by its name.
    ByColumnName(crate::list::DataSetId),
    /// Every text layer takes this column.
    Column(Cell),
}

/// A name as a column matches it: lowercased, without spaces, dashes or
/// underscores, as a list's fill matches a property.
pub fn column_key(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// What a layer is given.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Left as it is.
    Kept,
    Text(String),
    Avatar(Avatar),
    /// A picture an image column names, filling a shape.
    Picture(crate::ImageId),
}

/// One layer of the fill.
#[derive(Clone, Debug)]
pub struct Row {
    pub node: NodeId,
    /// Its record, an index into [`Plan::records`].
    pub record: usize,
    /// What it is filled with; `None` is *Leave as is*.
    pub kind: Option<Kind>,
    /// What its name or text says it is, which *By layer name* gives it.
    pub read: Option<Kind>,
    /// Whether it is a shape (an avatar's place) rather than text.
    pub shape: bool,
    pub value: Value,
    /// Whether the value fits its box; an overflow is kept after
    /// [`ATTEMPTS`] draws.
    pub fits: bool,
    /// The table column it takes its value from, over [`Self::kind`].
    pub column: Option<Cell>,
    /// The table row, from 0, it took its value from.
    pub table_row: Option<usize>,
}

/// A group of rows whose values agree.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The frame it is, or `None` for loose layers drawn together.
    pub root: Option<NodeId>,
}

/// The fill [`plan`] makes.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub rows: Vec<Row>,
    pub records: Vec<Record>,
    /// Text or avatar layers skipped because they are locked.
    pub locked: usize,
    /// Records reading a table that it had no row left for, left as they are:
    /// a row is never repeated.
    pub short: usize,
    /// Shapes whose image cell names no picture, left as they are.
    pub missing_pictures: usize,
}

impl Plan {
    /// The rows that change.
    pub fn changes(&self) -> usize {
        self.rows.iter().filter(|r| r.value != Value::Kept).count()
    }

    /// The rows left as they are.
    pub fn left(&self) -> usize {
        self.rows.len() - self.changes()
    }

    /// The frames that are records and have a row that changes: what *in 3
    /// rows* counts.
    pub fn filled_records(&self) -> Vec<NodeId> {
        self.records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let root = r.root?;
                self.rows
                    .iter()
                    .any(|row| row.record == i && row.value != Value::Kept)
                    .then_some(root)
            })
            .collect()
    }

    /// What a record is called in the counts: the frames' shared name when they
    /// share one word (*row*, *card*), else *record*. Singular.
    pub fn record_noun(&self, doc: &Document) -> String {
        let stems: HashSet<String> = self
            .filled_records()
            .iter()
            .filter_map(|id| doc.get(*id))
            .map(|n| stem(n.name()))
            .collect();
        match stems.into_iter().collect::<Vec<_>>().as_slice() {
            [one] if !one.is_empty() && one.chars().all(char::is_alphabetic) => one.clone(),
            _ => "record".to_string(),
        }
    }

    /// The fill as one transaction. A text takes its new content styled as its
    /// first character and paragraph were; an avatar replaces the shape's fills
    /// with one picture drawn at twice the size `res` draws the shape at, through
    /// `pictures`, dropping a photo's credit, and is left out when nothing is
    /// lent or it cannot draw.
    pub fn transaction(
        &self,
        doc: &Document,
        res: &crate::Resolved,
        mut pictures: Option<&mut (dyn ImageSink + '_)>,
    ) -> Transaction {
        let mut ops = Vec::new();
        let mut added = HashSet::new();
        for row in &self.rows {
            let Some(node) = doc.get(row.node) else {
                continue;
            };
            match (&row.value, node.kind()) {
                (
                    Value::Text(text),
                    NodeKind::Text {
                        content,
                        style,
                        spans,
                        para_spans,
                        paragraph,
                        ..
                    },
                ) => ops.push(Operation::SetText {
                    id: row.node,
                    content: text.clone(),
                    spans: spans.replaced(0, content.len(), text.len(), style),
                    para_spans: para_spans.replaced(0, content.len(), text.len(), paragraph),
                }),
                (Value::Avatar(avatar), _) => {
                    let Some(sink) = pictures.as_deref_mut() else {
                        continue;
                    };
                    let size = res
                        .used_kind_of(node)
                        .box_size()
                        .unwrap_or(kurbo::Size::new(32.0, 32.0));
                    let px = |v: f64| (v * 2.0).ceil().clamp(8.0, 2048.0);
                    let (w, h) = (px(size.width), px(size.height));
                    let Some((id, entry)) = sink.draw(w as u32, h as u32, &avatar.art(w, h)) else {
                        continue;
                    };
                    if !doc.has_image(&id) && added.insert(id.clone()) {
                        ops.push(Operation::AddImage {
                            id: id.clone(),
                            entry,
                        });
                    }
                    ops.push(Operation::SetFills {
                        id: row.node,
                        fills: keyed_by_position([Fill {
                            brush: crate::image::image_brush(id).into(),
                            visible: true,
                        }]),
                    });
                    // The photo it credited is gone, as on a replace.
                    ops.extend(crate::credit::dropped_by_replace(
                        doc,
                        row.node,
                        crate::credit::Replaced::Fills,
                    ));
                }
                (Value::Picture(id), _) => {
                    ops.push(Operation::SetFills {
                        id: row.node,
                        fills: keyed_by_position([Fill {
                            brush: crate::image::image_brush(id.clone()).into(),
                            visible: true,
                        }]),
                    });
                    ops.extend(crate::credit::dropped_by_replace(
                        doc,
                        row.node,
                        crate::credit::Replaced::Fills,
                    ));
                }
                _ => {}
            }
        }
        Transaction(ops)
    }
}

/// A frame's name without its trailing number, lowercased: *Row 2* → *row*.
fn stem(name: &str) -> String {
    name.trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || "#-_".contains(c))
        .trim()
        .to_lowercase()
}

/// A layer the fill may write, found under the selection.
struct Target {
    node: NodeId,
    shape: bool,
    read: Option<Kind>,
    /// A text named only by its own text ([`named_like_text`]), whose kind came
    /// from that name: a label if another layer shows the same kind.
    label_like: bool,
}

fn is_container(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::Artboard { .. } | NodeKind::Group)
}

/// Whether a layer is a shape the fill lists: a box whose fill a picture can
/// replace (a frame only while empty), named as an avatar or showing a picture.
fn is_shape_target(n: &crate::Node) -> bool {
    let shape = match n.kind() {
        NodeKind::Rect { .. }
        | NodeKind::Ellipse { .. }
        | NodeKind::Polygon { .. }
        | NodeKind::Star { .. } => true,
        NodeKind::Artboard { .. } => n.children().is_empty(),
        _ => false,
    };
    shape && (is_avatar_name(n.name()) || n.paint().image_fill().is_some())
}

/// The text layers under `roots`, and the shapes named as avatars or showing a
/// picture, in reading order (each parent's children first to last), with how
/// many such layers were skipped as locked. Hidden layers, texts bound to a
/// variable and a list's copies are passed over.
fn gather(doc: &Document, roots: &[NodeId]) -> (Vec<Target>, usize) {
    let roots = all_in_document_order(doc, &outermost(doc, roots));
    let mut out = Vec::new();
    let mut locked = 0;
    for root in roots {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            // A list's copy is its template drawn per row, made again at the
            // next regeneration: the template is filled, the copies not.
            if !doc.shown(id) || crate::list::copy_owner(doc, id).is_some() {
                continue;
            }
            let target = match n.kind() {
                NodeKind::Text { content, .. }
                    if n.text_vars()[crate::variable::TEXT_CONTENT].is_none() =>
                {
                    let read = kind_of_text_layer(n.name(), content);
                    Some(Target {
                        node: id,
                        shape: false,
                        read,
                        label_like: named_like_text(n.name(), content)
                            && read.is_some()
                            && read != kind_from_text(content),
                    })
                }
                _ if is_shape_target(n) => Some(Target {
                    node: id,
                    shape: true,
                    read: is_avatar_name(n.name()).then_some(Kind::Avatar),
                    label_like: false,
                }),
                _ => None,
            };
            if let Some(t) = target {
                match is_effectively_locked(doc, id) {
                    true => locked += 1,
                    false => out.push(t),
                }
            }
            // A chart's parts are written only by its regeneration.
            if n.chart.is_none() {
                stack.extend(n.children().iter().rev());
            }
        }
    }
    (out, locked)
}

/// The frames under `roots` that are records: each selected frame, and each
/// child of a frame whose children repeat (two or more with one main, or one
/// name and kind).
fn record_roots(doc: &Document, roots: &[NodeId]) -> HashSet<NodeId> {
    let mut out = HashSet::new();
    for &root in roots {
        let Some(n) = doc.get(root) else { continue };
        if is_container(n.kind()) {
            out.insert(root);
        }
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            let mut by_key: HashMap<String, Vec<NodeId>> = HashMap::new();
            for &c in n.children() {
                let Some(child) = doc.get(c) else { continue };
                if !is_container(child.kind()) {
                    continue;
                }
                stack.push(c);
                let key = match main_of(doc, c) {
                    Some(main) => format!("main:{main:?}"),
                    None => format!(
                        "{}:{}",
                        stem(child.name()),
                        matches!(child.kind(), NodeKind::Group)
                    ),
                };
                by_key.entry(key).or_default().push(c);
            }
            out.extend(by_key.into_values().filter(|v| v.len() >= 2).flatten());
        }
    }
    out
}

/// The nearest record frame above `id`, or `None` outside every one.
fn record_of(doc: &Document, id: NodeId, roots: &HashSet<NodeId>) -> Option<NodeId> {
    doc.ancestors(id).find(|a| roots.contains(a))
}

/// The table column layer `t` takes its value from: one chosen for it, else the
/// box's column for a text, else, by column name, the column named like the
/// layer. None when a kind was chosen for it.
fn table_column(doc: &Document, opts: &Options, t: &Target) -> Option<Cell> {
    if opts.kinds.contains_key(&t.node) {
        return None;
    }
    if let Some(c) = opts.columns.get(&t.node) {
        return Some(*c);
    }
    match opts.table? {
        TableContent::Column(c) => (!t.shape).then_some(c),
        TableContent::ByColumnName(d) => {
            let key = column_key(doc.get(t.node)?.name());
            let set = doc.data_set(d)?;
            let c = set
                .table
                .columns
                .iter()
                .find(|c| column_key(&c.name) == key)?;
            // A shape takes only a column naming pictures, the set's own or ones
            // read beside its file.
            let beside = || {
                let i = set.table.index_of(c.id)?;
                let cells: Vec<&str> = (opts.pictures.iter())
                    .filter(|(s, _, _)| *s == d)
                    .map(|(_, cell, _)| cell.as_str())
                    .collect();
                Some(set.table.rows.iter().any(|r| cells.contains(&r[i].trim())))
            };
            (!t.shape || set.image_columns(doc).contains(&c.id) || beside() == Some(true))
                .then_some((d, c.id))
        }
    }
}

/// The table rows, from 0, the records reading `data` take in turn: from
/// `opts.from_row` on, in order or dealt by the seed.
fn row_order(doc: &Document, opts: &Options, data: crate::list::DataSetId) -> Vec<usize> {
    let len = doc.data_set(data).map_or(0, |d| d.table.rows.len());
    let mut order: Vec<usize> = (opts.from_row.min(len)..len).collect();
    if opts.shuffled {
        let mut rng = Rng::new(&[opts.seed, 0x7AB1E]);
        for i in (1..order.len()).rev() {
            let j = rng.below(i as u64 + 1) as usize;
            order.swap(i, j);
        }
    }
    order
}

/// A fill's rows and records before any value is drawn, with each record's
/// seed: a hash of what it is (its frame, or its loose layers' parent or
/// layer), so a record draws the same values wherever it falls in the list.
struct Layout {
    rows: Vec<Row>,
    records: Vec<Record>,
    seeds: Vec<u64>,
    locked: usize,
}

fn layout(doc: &Document, roots: &[NodeId], opts: &Options) -> Layout {
    let (targets, locked) = gather(doc, roots);
    let label_like: HashSet<NodeId> = targets
        .iter()
        .filter(|t| t.label_like)
        .map(|t| t.node)
        .collect();
    // Each layer's kind: the one chosen for it, else the box's, else its own; a
    // table column over any of them but a kind chosen for the layer.
    let mut rows: Vec<Row> = targets
        .into_iter()
        .map(|t| (table_column(doc, opts, &t), t))
        .filter(|(column, t)| !t.shape || opts.avatars.is_some() || column.is_some())
        .map(|(column, t)| {
            let kind = match opts.kinds.get(&t.node) {
                _ if column.is_some() => None,
                Some(chosen) => *chosen,
                None if t.shape => t.read,
                None => opts.content.filter(|k| k.is_text()).or(t.read),
            };
            Row {
                node: t.node,
                record: 0,
                kind,
                read: t.read,
                shape: t.shape,
                value: Value::Kept,
                fits: true,
                column,
                table_row: None,
            }
        })
        .collect();
    let frames = match opts.records {
        true => record_roots(doc, roots),
        false => HashSet::new(),
    };
    let parent = |id: NodeId| doc.get(id).and_then(|n| n.parent());

    // A layer named only by its text is a label, read as nothing, where another
    // layer shows the same kind beside it (a field's label over its value) or in
    // a record inside its own (a table's header over its rows).
    let within = |inner: NodeId, outer: Option<NodeId>| {
        let Some(outer) = outer else { return true };
        doc.ancestors(inner).any(|a| a == outer)
    };
    let labels: HashSet<NodeId> = rows
        .iter()
        .filter(|a| label_like.contains(&a.node))
        .filter(|a| {
            let own = record_of(doc, a.node, &frames);
            rows.iter().any(|b| {
                let beside = parent(b.node) == parent(a.node) && !label_like.contains(&b.node);
                let below = record_of(doc, b.node, &frames)
                    .is_some_and(|theirs| Some(theirs) != own && within(theirs, own));
                b.node != a.node && b.read == a.read && (beside || below)
            })
        })
        .map(|a| a.node)
        .collect();
    for row in rows.iter_mut().filter(|r| labels.contains(&r.node)) {
        row.read = None;
        if !opts.kinds.contains_key(&row.node) && opts.content.is_none() {
            row.kind = None;
        }
    }

    // Records: a frame's layers draw together; loose layers under one parent
    // draw together unless two of them want the same kind, when each is its own.
    let mut records: Vec<Record> = Vec::new();
    let mut seeds: Vec<u64> = Vec::new();
    let mut index: HashMap<(Option<NodeId>, Option<NodeId>), usize> = HashMap::new();
    let mut repeated: HashSet<Option<NodeId>> = HashSet::new();
    if opts.records {
        let mut seen: HashSet<(Option<NodeId>, Kind)> = HashSet::new();
        for r in rows
            .iter()
            .filter(|r| record_of(doc, r.node, &frames).is_none())
        {
            if let Some(k) = r.kind
                && !seen.insert((parent(r.node), k))
            {
                repeated.insert(parent(r.node));
            }
        }
    }
    for row in &mut rows {
        let key = match record_of(doc, row.node, &frames) {
            Some(frame) => (Some(frame), None),
            None if opts.records && !repeated.contains(&parent(row.node)) => {
                (None, parent(row.node))
            }
            None => (None, Some(row.node)),
        };
        row.record = *index.entry(key).or_insert_with(|| {
            records.push(Record { root: key.0 });
            seeds.push(fnv1a(&format!("{key:?}")));
            records.len() - 1
        });
    }
    Layout {
        rows,
        records,
        seeds,
        locked,
    }
}

/// What [`plan`] draws a record with, beside the record itself.
struct Draw<'a> {
    doc: &'a Document,
    /// What a text is measured as: the kind it is drawn at, grown by a layout
    /// or sized by a variable, not the one the document stores.
    res: &'a crate::Resolved,
    opts: &'a Options,
    locale: &'a Locale,
    /// The domain the fill's emails share when a record names no company.
    shared: &'a str,
    /// The full name the record's table row gives its person, over the drawn one.
    name: Option<&'a str>,
}

/// One record's values, by row index, and the list entries they took.
struct RecordDraw {
    values: Vec<(usize, Value, bool)>,
    picks: Picks,
}

/// The fill of the layers under `roots` that `opts` asks for. Read-only: the
/// edit is [`Plan::transaction`].
///
/// Every record is drawn first as if nothing were redrawn, each passing over
/// the names, cities, jobs and lines the records before it took. A record with
/// a redrawn row is then drawn again, passing over every other record's values,
/// so a redraw changes its own record and no other. A value is fitted to the
/// box `res` draws its text in.
pub fn plan(doc: &Document, res: &crate::Resolved, roots: &[NodeId], opts: &Options) -> Plan {
    let Some(locale) = locale_for(&opts.locale).or_else(|| locales().first()) else {
        return Plan::default();
    };
    let Layout {
        mut rows,
        records,
        seeds,
        locked,
    } = layout(doc, roots, opts);
    let shared = Firm::draw(locale, &mut Rng::new(&[opts.seed, 0xF1]), &Taken::new());
    let d = Draw {
        doc,
        res,
        opts,
        locale,
        shared: &shared.domain,
        name: None,
    };
    let members: Vec<Vec<usize>> = (0..records.len())
        .map(|r| (0..rows.len()).filter(|i| rows[*i].record == r).collect())
        .collect();
    let short = take_table_rows(doc, opts, &mut rows, &members);
    let names: Vec<Option<String>> = members.iter().map(|m| table_name(doc, &rows, m)).collect();
    let mut taken = Taken::new();
    let mut draws: Vec<RecordDraw> = Vec::with_capacity(records.len());
    for r in 0..records.len() {
        let d = Draw {
            name: names[r].as_deref(),
            ..d
        };
        let draw = draw_record(&d, &rows, &members[r], seeds[r], false, &taken);
        add_picks(&mut taken, &draw.picks);
        draws.push(draw);
    }
    let redrawn = |r: usize| {
        members[r]
            .iter()
            .any(|i| opts.redraws.get(&rows[*i].node).is_some_and(|n| *n > 0))
    };
    let mut again = Picks::new();
    for r in (0..records.len()).filter(|r| redrawn(*r)) {
        let mut others = Taken::new();
        for (o, draw) in draws.iter().enumerate() {
            if o != r {
                add_picks(&mut others, &draw.picks);
            }
        }
        add_picks(&mut others, &again);
        let d = Draw {
            name: names[r].as_deref(),
            ..d
        };
        let draw = draw_record(&d, &rows, &members[r], seeds[r], true, &others);
        again.extend(draw.picks.iter().cloned());
        draws[r] = draw;
    }
    for draw in draws {
        for (i, value, ok) in draw.values {
            rows[i].value = value;
            rows[i].fits = ok;
        }
    }
    let missing_pictures = table_values(doc, res, &opts.pictures, &mut rows);
    Plan {
        rows,
        records,
        locked,
        short,
        missing_pictures,
    }
}

/// Each row reading a table given the table row it takes: with records, the
/// next row for each record reading the table, so a card's cells agree; else
/// each layer of a column the next row of that column. Answers how many records
/// (or layers) found no row left, which are left as they are.
fn take_table_rows(
    doc: &Document,
    opts: &Options,
    rows: &mut [Row],
    members: &[Vec<usize>],
) -> usize {
    let mut orders: HashMap<crate::list::DataSetId, Vec<usize>> = HashMap::new();
    let mut order = |d| {
        orders
            .entry(d)
            .or_insert_with(|| row_order(doc, opts, d))
            .clone()
    };
    let mut short = 0;
    if opts.records {
        let mut next: HashMap<crate::list::DataSetId, usize> = HashMap::new();
        for m in members {
            let mut sets: Vec<crate::list::DataSetId> = Vec::new();
            for i in m {
                if let Some((d, _)) = rows[*i].column
                    && !sets.contains(&d)
                {
                    sets.push(d);
                }
            }
            let mut left = false;
            for d in sets {
                let k = next.entry(d).or_default();
                let at = order(d).get(*k).copied();
                *k += 1;
                match at {
                    Some(r) => {
                        for i in m {
                            if rows[*i].column.is_some_and(|c| c.0 == d) {
                                rows[*i].table_row = Some(r);
                            }
                        }
                    }
                    None => left = true,
                }
            }
            short += usize::from(left);
        }
    } else {
        let mut next: HashMap<Cell, usize> = HashMap::new();
        for row in rows.iter_mut() {
            let Some(c) = row.column else { continue };
            let k = next.entry(c).or_default();
            row.table_row = order(c.0).get(*k).copied();
            *k += 1;
            short += usize::from(row.table_row.is_none());
        }
    }
    short
}

/// The full name a record's table row gives it: the cell of a column named
/// like a full name, or read by its layer as one, so the invented values beside
/// it (an email, a username) are made from it.
fn table_name(doc: &Document, rows: &[Row], members: &[usize]) -> Option<String> {
    members.iter().find_map(|i| {
        let row = &rows[*i];
        let ((d, c), r) = (row.column?, row.table_row?);
        let set = doc.data_set(d)?;
        let column = set.table.column(c)?;
        let named = kind_from_name(&column.name) == Some(Kind::FullName)
            || column_key(&column.name) == "name"
            || row.read == Some(Kind::FullName);
        let cell = set.table.rows.get(r)?.get(set.table.index_of(c)?)?.trim();
        (named && !cell.is_empty() && !cell.contains('@')).then(|| cell.to_string())
    })
}

/// Each row with a table row given its cell: a text the cell as it is, a shape
/// the picture it names, the set's or one of `beside` ([`Options::pictures`]).
/// Answers how many shapes' cells named no picture.
fn table_values(
    doc: &Document,
    res: &crate::Resolved,
    beside: &[(crate::list::DataSetId, String, crate::ImageId)],
    rows: &mut [Row],
) -> usize {
    let mut missing = 0;
    for row in rows.iter_mut() {
        let (Some((d, c)), Some(r)) = (row.column, row.table_row) else {
            continue;
        };
        let Some(set) = doc.data_set(d) else { continue };
        let Some(cell) = set
            .table
            .index_of(c)
            .and_then(|i| set.table.rows.get(r)?.get(i))
            .map(|c| c.trim().to_string())
        else {
            continue;
        };
        if row.shape {
            let read = || {
                beside
                    .iter()
                    .find(|(s, c, _)| *s == d && *c == cell)
                    .map(|p| p.2.clone())
            };
            match set.picture(doc, &cell).or_else(read) {
                Some(id) => row.value = Value::Picture(id),
                None => missing += usize::from(!cell.is_empty()),
            }
            continue;
        }
        if let Some(n) = doc.get(row.node) {
            let kind = res.used_kind_of(n);
            row.fits = fits(kind, room(kind), &cell);
        }
        row.value = Value::Text(cell);
    }
    missing
}

/// The rows and records [`plan`] would make, with no value drawn: a row that
/// would change holds an empty text. For counts of a choice not taken, which a
/// whole plan's text measuring would make dear.
pub fn outline(doc: &Document, roots: &[NodeId], opts: &Options) -> Plan {
    let Layout {
        mut rows,
        records,
        locked,
        ..
    } = layout(doc, roots, opts);
    let members: Vec<Vec<usize>> = (0..records.len())
        .map(|r| (0..rows.len()).filter(|i| rows[*i].record == r).collect())
        .collect();
    let short = take_table_rows(doc, opts, &mut rows, &members);
    for row in &mut rows {
        let table = row.column.is_some() && row.table_row.is_some();
        if table || row.kind.is_some_and(|k| k.is_text() != row.shape) {
            row.value = Value::Text(String::new());
        }
    }
    Plan {
        rows,
        records,
        locked,
        short,
        missing_pictures: 0,
    }
}

/// The locale the text layers under `roots` that set a Language agree on, or
/// `None` when they disagree, one names a locale not shipped, or none sets one.
pub fn agreed_locale(doc: &Document, roots: &[NodeId]) -> Option<&'static Locale> {
    let (targets, _) = gather(doc, roots);
    let mut agreed: Option<&'static Locale> = None;
    for t in targets.iter().filter(|t| !t.shape) {
        let NodeKind::Text { style, .. } = doc.get(t.node)?.kind() else {
            continue;
        };
        // A text without a Language says nothing; one in a locale not shipped
        // disagrees with every shipped one.
        let Some(tag) = style.locale.as_deref() else {
            continue;
        };
        let l = locale_for(tag)?;
        if agreed.is_some_and(|a| a.tag != l.tag) {
            return None;
        }
        agreed = Some(l);
    }
    agreed
}
