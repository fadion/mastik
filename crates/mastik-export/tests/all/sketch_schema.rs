//! Every Sketch file the tests write is held to Sketch's own file-format schema
//! (`tests/schemas/README.md`), so the writer is checked against Sketch's
//! description of the format and not only against `sketch_in` reading it back.
//! Tests export through `export` here, never `mastik_export::sketch::export`.

#[path = "../../../mastik-core/tests/all/common/json_schema.rs"]
mod json_schema;

use json_schema::{Rules, Schema};
use mastik_core::{Document, Resolved};
use mastik_export::sketch::SketchExport;
use serde_json::{Map, Value};
use std::sync::LazyLock;

static SCHEMA: LazyLock<Schema> =
    LazyLock::new(|| Schema::parse(include_str!("../schemas/sketch-file-format.schema.json")));

/// `mastik_export::sketch::export`, its file held to the schema.
pub fn export(doc: &Document, res: &Resolved, name: &str) -> std::io::Result<SketchExport> {
    let out = mastik_export::sketch::export(doc, res, name)?;
    check(&out.bytes);
    Ok(out)
}

/// Panics with every way the file breaks the schema.
pub fn check(bytes: &[u8]) {
    let errs = SCHEMA.check(
        "",
        &expanded(bytes),
        Rules {
            required: true,
            closed: false,
        },
    );
    assert!(
        errs.is_empty(),
        "the Sketch file breaks Sketch's schema:\n{}",
        errs.join("\n")
    );
}

/// No test writes a Sketch file around the check: each goes through `export`.
#[test]
fn every_test_export_is_checked() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all");
    let mut stack = vec![dir];
    let mut direct = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("the tests folder reads") {
            let p = e.expect("an entry").path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs")
                && !p.ends_with("sketch_schema.rs")
                && std::fs::read_to_string(&p)
                    .expect("a test file reads")
                    .contains(concat!("mastik_export::sketch::", "export("))
            {
                direct.push(p.display().to_string());
            }
        }
    }
    assert!(
        direct.is_empty(),
        "export through sketch_schema::export: {direct:?}"
    );
}

/// The file as the schema describes it: `document`, `meta` and `user` parsed
/// into one object, each of the document's page references replaced by its page.
fn expanded(bytes: &[u8]) -> Value {
    let mut z = crate::rich::unzip(bytes).json;
    let mut take = |name: &str| {
        z.remove(name)
            .unwrap_or_else(|| panic!("the file has no {name}"))
    };
    let mut document = take("document.json");
    let (meta, user) = (take("meta.json"), take("user.json"));
    let pages = document["pages"]
        .as_array()
        .expect("the document lists its pages")
        .iter()
        .map(|r| {
            let at = r["_ref"].as_str().expect("a page reference names its file");
            take(&format!("{at}.json"))
        })
        .collect();
    document["pages"] = Value::Array(pages);
    let mut file = Map::new();
    file.insert("document".into(), document);
    file.insert("meta".into(), meta);
    file.insert("user".into(), user);
    Value::Object(file)
}
