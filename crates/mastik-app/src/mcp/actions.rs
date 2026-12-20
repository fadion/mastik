//! The app's own actions an agent may take that are no registry verb (§8.4,
//! Phase 4): importing design tokens, and keeping, listing and comparing the
//! document's versions. Tokens land as one undo step through the commit door; a version is
//! a file the library pins, outside history.

use super::writes::commit;
use super::{Answer, Documents};
use crate::session::EditorSession;
use mastik_mcp::queue::Call;
use serde_json::{Map, Value, json};
use std::path::Path;

/// The tools this module answers.
pub(super) const TOOLS: [&str; 4] = [
    "import_tokens",
    "list_versions",
    "compare_version",
    "save_version",
];

/// Answer `call` on the document at `path`.
pub(super) fn run(docs: &mut impl Documents, path: &Path, call: &Call) -> Result<Answer, String> {
    let args = &call.args;
    match call.tool.as_str() {
        "import_tokens" => {
            let fonts = docs.fonts();
            let s = docs.session(path).ok_or("the document closed")?;
            import_tokens(s, &call.client, args, &fonts)
        }
        "list_versions" => list_versions(docs, path),
        "compare_version" => compare_version(docs, path, args),
        "save_version" => save_version(docs, path, &call.client, args),
        tool => Err(format!("no tool `{tool}`")),
    }
}

/// A DTCG token file read into the document's variables and styles, every row
/// the app's review starts ticked applied as one undo step (removals only when
/// asked), as *Import tokens* applies them. A family its type styles bring that
/// the host's `fonts` lack is said, since text set in it draws in a fallback
/// with no other word.
fn import_tokens(
    s: &mut EditorSession,
    client: &str,
    args: &Value,
    fonts: &[String],
) -> Result<Answer, String> {
    let families = |doc: &mastik_core::Document| -> std::collections::BTreeSet<String> {
        doc.styles()
            .iter()
            .filter_map(|st| match &st.value {
                mastik_core::style::StyleValue::Text(t) => Some(t.font_family.clone()),
                _ => None,
            })
            .collect()
    };
    let before = families(&s.doc);
    let had: std::collections::HashSet<String> = s
        .doc
        .variables()
        .iter()
        .map(|v| v.id.0.to_wire())
        .chain(s.doc.styles().iter().map(|st| st.id.0.to_wire()))
        .collect();
    let text = match args.get("tokens") {
        Some(Value::String(t)) => t.clone(),
        Some(v @ Value::Object(_)) => v.to_string(),
        _ => return Err("needs `tokens`: the DTCG file's JSON".into()),
    };
    let collection = args.get("collection").and_then(Value::as_str);
    let removals = args.get("removals").and_then(Value::as_bool) == Some(true);
    let one = crate::tokens_import::one_shot(&s.doc, &mut s.ids, &text, collection, removals)?;
    let mut report = json!({
        "added": one.added,
        "changed": one.changed,
        "renamed": one.renamed,
        "removed": one.removed,
        "kit": one.kit,
        "left_out": one
            .left_out
            .iter()
            .map(|l| json!({ "token": l.path, "type": l.ty }))
            .collect::<Vec<_>>(),
    });
    if !one.ops.is_empty() {
        commit(
            s,
            client,
            "import_tokens",
            mastik_core::Transaction(one.ops),
        )?;
    }
    // What the import made, by name, so it binds without a list read. A name two
    // of them share (one path in two collections, a style and a variable) is
    // answered for each, a variable's under `Collection/name`, a style's as
    // `name (style)`, or by its slot (`name (text style)`) when two styles share
    // it, so none hides another.
    let t = s.doc.variables();
    let styles: Vec<&mastik_core::style::Style> = (s.doc.styles().iter())
        .filter(|st| !had.contains(&st.id.0.to_wire()))
        .collect();
    let made: Vec<(String, String, String)> = t
        .iter()
        .map(|v| {
            let c = t.collection_of(v.id).map_or("", |c| c.name.as_str());
            (v.name.clone(), format!("{c}/{}", v.name), v.id.0.to_wire())
        })
        .chain(styles.iter().map(|st| {
            let twin = styles.iter().any(|o| o.name == st.name && o.id != st.id);
            // The slot as `list_styles` writes it.
            let slot = format!("{:?}", st.slot()).to_lowercase();
            let style = match twin {
                true => format!("{} ({slot} style)", st.name),
                false => format!("{} (style)", st.name),
            };
            (st.name.clone(), style, st.id.0.to_wire())
        }))
        .filter(|(.., id)| !had.contains(id))
        .collect();
    let named: Map<String, Value> = made
        .iter()
        .map(|(name, qualified, id)| {
            let shared = made.iter().filter(|(n, ..)| n == name).count() > 1;
            let key = if shared { qualified } else { name };
            (key.clone(), json!(id))
        })
        .collect();
    if !named.is_empty() {
        report["named"] = Value::Object(named);
    }
    let missing: Vec<String> = families(&s.doc)
        .difference(&before)
        .filter(|f| !fonts.iter().any(|h| h.eq_ignore_ascii_case(f)))
        .map(|f| format!("`{f}`"))
        .collect();
    if !missing.is_empty() {
        report["said"] = json!(format!(
            "This host has no {}: text in it draws in a fallback; `list_fonts` answers the families there are",
            missing.join(", ")
        ));
    }
    Ok(Answer::Json(report))
}

/// The library entry of the document at `path`, refused for a file the library
/// does not list or one with no id to keep versions under.
fn entry(docs: &mut impl Documents, path: &Path) -> Result<crate::library::scan::Entry, String> {
    let library = docs.library().ok_or(super::kits::NO_LIBRARY)?;
    library
        .entry_at(path)
        .filter(|e| {
            e.meta
                .id
                .as_deref()
                .is_some_and(crate::library::ids::is_minted)
        })
        .cloned()
        .ok_or_else(|| "Versions are kept only for documents in the library.".into())
}

/// The document's pinned versions, newest first: when, and the name given.
fn list_versions(docs: &mut impl Documents, path: &Path) -> Result<Answer, String> {
    let entry = entry(docs, path)?;
    let root = docs.library().ok_or(super::kits::NO_LIBRARY)?.root.clone();
    let id = entry.meta.id.as_deref().unwrap_or_default();
    let versions: Vec<Value> = crate::library::store::versions(&root, id)
        .iter()
        .map(|v| {
            json!({
                "at": crate::versions::stamp_of(v),
                "name": crate::library::store::version_label(v),
            })
        })
        .collect();
    Ok(Answer::Json(json!({ "versions": versions })))
}

/// What changed between a kept version and the document now, as *Compare with
/// now* reads it (`versions::compare::read`, the version first, a chart's
/// regenerated parts folded into the chart): pages, layers with
/// each value before and after, and what belongs to no page. The version is
/// named by its `at` or its name.
fn compare_version(docs: &mut impl Documents, path: &Path, args: &Value) -> Result<Answer, String> {
    let entry = entry(docs, path)?;
    let root = docs.library().ok_or(super::kits::NO_LIBRARY)?.root.clone();
    let id = entry.meta.id.as_deref().unwrap_or_default();
    let versions = crate::library::store::versions(&root, id);
    let wanted = args.get("version").ok_or("needs `version`")?;
    let matches: Vec<&std::path::PathBuf> = versions
        .iter()
        .filter(|v| match wanted {
            Value::Number(n) => n.as_u64() == crate::versions::stamp_of(v),
            Value::String(name) => {
                crate::library::store::version_label(v).as_deref() == Some(name.as_str())
                    || crate::versions::stamp_of(v).map(|s| s.to_string()) == Some(name.clone())
            }
            _ => false,
        })
        .collect();
    let version = match matches.as_slice() {
        [one] => *one,
        [] => {
            return Err(format!(
                "No kept version is {wanted}; `list_versions` names them."
            ));
        }
        _ => {
            return Err(format!(
                "Several versions are called {wanted}: name one by its `at`."
            ));
        }
    };
    let bytes = std::fs::read(version).map_err(|e| format!("The version cannot be read: {e}"))?;
    let then =
        mastik_core::io::load(&bytes).map_err(|e| format!("The version cannot be loaded: {e}"))?;
    let s = docs.session(path).ok_or("the document closed")?;
    let d = crate::versions::compare::read(&then, &s.doc);
    let answer = json!({
        "version": {
            "at": crate::versions::stamp_of(version),
            "name": crate::library::store::version_label(version),
        },
        "same": d.is_empty(),
        "pages": d.pages,
        "document": d.document,
    });
    super::within_budget(
        &answer.to_string(),
        "This comparison",
        "compare against a later version, which differs less",
    )?;
    Ok(Answer::Json(answer))
}

/// Save the document and pin the file as a version, named when a name is given:
/// a point the person can return to from *Version history*. Outside undo.
fn save_version(
    docs: &mut impl Documents,
    path: &Path,
    client: &str,
    args: &Value,
) -> Result<Answer, String> {
    // Refused before the save: a loose file is not written for a version it
    // cannot keep.
    entry(docs, path)?;
    docs.save(path)?;
    let entry = entry(docs, path)?;
    let root = docs.library().ok_or(super::kits::NO_LIBRARY)?.root.clone();
    let pinned = crate::library::store::pin_version(&root, &entry)
        .map_err(|e| format!("The version was not kept: {e}"))?;
    // `entry` checked the id `pin_version` answers `None` without.
    let Some(version) = pinned else {
        return Err("The version was not kept.".into());
    };
    let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
    if !name.trim().is_empty() {
        crate::library::store::set_version_label(&version, name)
            .map_err(|e| format!("The version was kept, but not its name: {e}"))?;
    }
    let said = match name.trim() {
        "" => "Saved a version".to_string(),
        n => format!("Saved version “{n}”"),
    };
    docs.tell(format!("{said}{}", super::kits::by(client)));
    Ok(Answer::Json(json!({
        "at": crate::versions::stamp_of(&version),
        "name": crate::library::store::version_label(&version),
    })))
}

#[cfg(test)]
mod tests {
    use super::super::serve::Headless;
    use super::super::{Documents, Engine};
    use mastik_mcp::queue::Call;
    use mastik_mcp::wire::Output;
    use serde_json::{Value, json};

    fn send(engine: &mut Engine, docs: &mut Headless, tool: &str, args: Value) -> Output {
        let (reply, _answer) = std::sync::mpsc::sync_channel(1);
        engine.handle(docs, Call::new(1, None, tool, args, reply))
    }

    /// `save_version` keeps a named version a library document lists after it;
    /// a document outside the library is refused.
    ///
    /// flip: `save_version` skipping `set_version_label` → fails at the name.
    #[test]
    fn a_saved_version_is_listed_with_its_name() {
        let root = crate::kits::picker::tests::temp_root("mcp-versions");
        let mut engine = Engine::default();
        let mut docs = Headless::new(Some(root.clone()));
        let out = send(
            &mut engine,
            &mut docs,
            "create_document",
            json!({ "name": "Site" }),
        );
        let path = out.structured.unwrap()["path"].as_str().unwrap().to_owned();
        assert!(
            !send(
                &mut engine,
                &mut docs,
                "use_document",
                json!({ "document": path })
            )
            .is_error
        );
        let saved = send(
            &mut engine,
            &mut docs,
            "save_version",
            json!({ "name": "Before the redesign" }),
        );
        assert!(!saved.is_error, "{:?}", saved.content);
        let listed = send(&mut engine, &mut docs, "list_versions", json!({}));
        let versions = listed.structured.unwrap()["versions"].clone();
        assert_eq!(versions.as_array().map(Vec::len), Some(1), "{versions}");
        assert_eq!(versions[0]["name"], "Before the redesign");

        let loose =
            std::env::temp_dir().join(format!("mastik-loose-{}.mastik", std::process::id()));
        crate::library::store::write_document(
            &loose,
            &mastik_core::Document::new(mastik_core::IdSource::new(1).mint()),
        )
        .unwrap();
        let mut docs_loose = Headless::new(Some(root.clone()));
        assert!(docs_loose.open(&loose.display().to_string()).is_ok());
        let mut engine = Engine::default();
        send(
            &mut engine,
            &mut docs_loose,
            "use_document",
            json!({ "document": loose }),
        );
        assert!(send(&mut engine, &mut docs_loose, "save_version", json!({})).is_error);
        let _ = std::fs::remove_file(&loose);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `compare_version` answers what changed since a kept version, named by its
    /// name or its `at`: a layer made after it is added, and a version kept of
    /// the document as it is reads the same.
    ///
    /// flip: `compare_version` diffing the document against itself → fails at
    /// `same` after the layer is added.
    #[test]
    fn compare_version_answers_what_changed_since() {
        let root = crate::kits::picker::tests::temp_root("mcp-compare");
        let mut engine = Engine::default();
        let mut docs = Headless::new(Some(root.clone()));
        let out = send(
            &mut engine,
            &mut docs,
            "create_document",
            json!({ "name": "Site" }),
        );
        let path = out.structured.unwrap()["path"].as_str().unwrap().to_owned();
        send(
            &mut engine,
            &mut docs,
            "use_document",
            json!({ "document": path }),
        );
        let saved = send(
            &mut engine,
            &mut docs,
            "save_version",
            json!({ "name": "Empty" }),
        );
        let at = saved.structured.unwrap()["at"].clone();
        let same = send(
            &mut engine,
            &mut docs,
            "compare_version",
            json!({ "version": at }),
        );
        assert_eq!(same.structured.as_ref().unwrap()["same"], true, "{same:?}");

        let page = docs
            .session(std::path::Path::new(&path))
            .unwrap()
            .doc
            .first_page()
            .to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let args = json!({ "parent": page, "kind": kind, "name": "Hero" });
        assert!(!send(&mut engine, &mut docs, "create_node", args).is_error);
        let out = send(
            &mut engine,
            &mut docs,
            "compare_version",
            json!({ "version": "Empty" }),
        );
        let report = out.structured.unwrap();
        assert_eq!(report["same"], false);
        let layers = &report["pages"][0]["layers"];
        assert!(
            layers.to_string().contains("Hero") && layers.to_string().contains("added"),
            "the added layer: {report}"
        );
        let missing = send(
            &mut engine,
            &mut docs,
            "compare_version",
            json!({ "version": "Nope" }),
        );
        assert!(missing.is_error);
        let _ = std::fs::remove_dir_all(&root);
    }
}
