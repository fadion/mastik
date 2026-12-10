//! Native document IO (§5.11, invariant 9).
//!
//! Native format = JSON. Saves are deterministic (nodes emitted sorted by
//! `NodeId`, stable field order) so re-saving is byte-identical. Loading reads
//! `schema_version` and runs the migration chain up to current.
//!
//! ⚠️ **The version is [`CURRENT_SCHEMA_VERSION`] and this line does not repeat
//! it.** It read "JSON v1" until 2026-09-06, four bumps stale, *directly above
//! the constant that defines it* — and `architecture.md` §5.11 said "currently
//! v3" at the same moment, which is the same number written in three places and
//! wrong in two. A number a reader can get from the item eight lines down is a
//! number this comment has no business carrying.

pub mod clip;
pub mod diff;
pub mod merge;
pub mod migrate;
pub mod probe;
pub mod schema;

use crate::document::Document;

/// Current on-disk schema version, written on every save.
pub const CURRENT_SCHEMA_VERSION: u32 = 30;

/// How deep a document's tree may be nested, root at 0 (§15 D416).
///
/// **A stack bound, not a taste bound**, and the two numbers it sits between are
/// what chose it. Measured on this machine: a nested-group document overflows
/// the stack inside [`crate::Resolved::rebuild`] at **1,000** levels in a debug
/// build and at **2,000** in release — and a stack overflow is not a panic, so
/// nothing catches it, nothing reports it, and the session's unsaved work goes
/// with the process. Against that, the deepest thing anyone builds by hand is a
/// handful of nested groups. 256 is two orders under the abort and far past
/// anything legitimate, which is the shape a refusal on the load path has to
/// have: it can lock a user out of a real document, so it must be generous.
///
/// Enforced in two places, because there are two doors: check (6) of
/// `schema::verify_integrity` — plain backticks, because it is private to that
/// module and a `[link]` here is one no gate can resolve — for a `.mastik` file,
/// and
/// [`crate::svg_in`]'s element recursion for a pasted or imported SVG — which is
/// the shallower door of the two, aborting at depth 200 in a debug build, and in
/// that module's own words *"as untrusted as input gets"*.
///
/// ⚠️ **The operation layer does not enforce it**, so a document built by
/// repeated `CreateNode` can still exceed what the loader will read back — a
/// value the op layer accepts and the loader rejects — and that gap is left
/// open here: unlike the two doors above, no measured route reaches it (nothing
/// in the app nests without a user click per level).
pub const MAX_TREE_DEPTH: usize = 256;

#[derive(thiserror::Error, Debug)]
pub enum IoError {
    #[error("serde error: {0}")]
    Serde(#[from] serde_json::Error),
    /// The version the *file* claims, not a truncation of it (§15 D638). It is a
    /// `u64` because that is what `serde_json` can hold in the header and the
    /// range check has to happen before any narrowing — `8589934592` cast to
    /// `u32` is `0`, which is a version this loader migrates rather than refuses.
    #[error("unsupported schema version: {0}")]
    UnsupportedVersion(u64),
    #[error("document integrity error: {0}")]
    Integrity(String),
    /// [`save_checked`]'s refusal: the bytes would not load back.
    #[error("the document holds a value that would not reopen ({0}); undo the last change")]
    WouldNotReopen(Box<IoError>),
}

/// Whether a saved list's items are matched by id, as `diff` and `merge` read
/// one: every element an object with a string `id`, all different. An empty
/// list qualifies, so a list one side emptied still pairs by record; a repeated
/// id falls back to position, since two items would pair to one.
pub(crate) fn keyed_by_id(list: &[serde_json::Value]) -> bool {
    let mut seen = std::collections::HashSet::new();
    list.iter().all(|v| {
        v.get("id")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| seen.insert(id))
    })
}

/// Serialize to native JSON bytes.
///
/// Deterministic (invariant 9): nodes are emitted sorted by id and every field
/// has a fixed order, so saving the same document twice yields identical bytes.
/// Pretty-printed for git-friendly diffs.
pub fn save(doc: &Document) -> Result<Vec<u8>, IoError> {
    let dto = schema::DocumentDto::from_document(doc);
    let mut bytes = serde_json::to_vec_pretty(&dto)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// [`save`], refusing bytes that [`load`] refuses. A write over a document's
/// only copy goes through this, so a state the loader cannot read (a non-finite
/// number serialised as `null`, a tree past the depth bound) fails the save and
/// leaves the last loadable file in place.
pub fn save_checked(doc: &Document) -> Result<Vec<u8>, IoError> {
    let bytes = save(doc)?;
    load(&bytes).map_err(|e| IoError::WouldNotReopen(Box::new(e)))?;
    Ok(bytes)
}

/// The pictures in `doc`'s table that nothing can draw, sorted: no layer on any
/// page (hidden, locked, a main, the vault), no override, style or other value
/// names them. Undo alone keeps such a picture in the table.
///
/// A reference is any string in the saved form equal to the picture's id, as the
/// merge reads one: ids are content hashes, so nothing else collides with one.
/// The published copy keeps a table of its own and is not read.
pub fn unused_images(doc: &Document) -> Vec<crate::ImageId> {
    if doc.image_count() == 0 {
        return Vec::new();
    }
    let mut dto = schema::DocumentDto::from_document_with(doc, false);
    dto.published = None;
    let Ok(value) = serde_json::to_value(&dto) else {
        return Vec::new();
    };
    let mut named = std::collections::HashSet::new();
    strings_in(&value, &mut named);
    let mut out: Vec<crate::ImageId> = doc
        .images()
        .filter(|(id, _)| !named.contains(id.0.as_str()))
        .map(|(id, _)| id.clone())
        .collect();
    out.sort();
    out
}

/// The data sets nothing else in `doc` names: no list, chart, reaction or
/// expression holds the set's id. A script finds tables by name, so a document
/// holding a script answers none. Like [`unused_images`] it reads every string
/// in the saved form, so it errs toward keeping a set.
pub fn unread_data_sets(doc: &Document) -> Vec<crate::list::DataSetId> {
    if doc.data_sets().is_empty() || !doc.scripts().is_empty() {
        return Vec::new();
    }
    let mut dto = schema::DocumentDto::from_document_with(doc, false);
    dto.published = None;
    dto.data = Vec::new();
    let Ok(value) = serde_json::to_value(&dto) else {
        return Vec::new();
    };
    let mut named = std::collections::HashSet::new();
    strings_in(&value, &mut named);
    // An expression writes a table inside its text, as `{1:77:rows}`.
    let names = |s: &str, wire: &str| {
        s == wire
            || s.match_indices(&format!("{wire}:"))
                .any(|(i, _)| !s[..i].ends_with(|c: char| c.is_ascii_digit()))
    };
    doc.data_sets()
        .iter()
        .map(|s| s.id)
        .filter(|id| {
            let wire = id.0.to_wire();
            !named.iter().any(|s| names(s, &wire))
        })
        .collect()
}

fn strings_in<'v>(v: &'v serde_json::Value, out: &mut std::collections::HashSet<&'v str>) {
    match v {
        serde_json::Value::String(s) => {
            out.insert(s);
        }
        serde_json::Value::Array(l) => l.iter().for_each(|x| strings_in(x, out)),
        serde_json::Value::Object(m) => m.values().for_each(|x| strings_in(x, out)),
        _ => {}
    }
}

/// Parse native bytes: read `schema_version`, migrate to current, then build
/// and verify the document.
///
/// A current file is deserialized straight into its types, without the
/// `Value` tree the migrations need, which is most of the time a large file
/// takes. Anything that path does not take — an older or newer version, or a
/// file it cannot read (a duplicate key, which a `Value` resolves to the last)
/// — goes through [`load_migrating`], whose answer stands.
pub fn load(bytes: &[u8]) -> Result<Document, IoError> {
    if let Ok(dto) = serde_json::from_slice::<schema::DocumentDto>(bytes)
        && dto.schema_version == CURRENT_SCHEMA_VERSION
    {
        return dto.into_document();
    }
    load_migrating(bytes)
}

/// [`load`] through the migration chain whatever the file's version: parsed
/// into a `serde_json::Value`, migrated, then deserialized.
pub fn load_migrating(bytes: &[u8]) -> Result<Document, IoError> {
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    let migrated = migrate::migrate(value)?;
    let dto: schema::DocumentDto = serde_json::from_value(migrated)?;
    dto.into_document()
}
