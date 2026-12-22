//! The write path: a registry verb committed as one undo step, and `batch`,
//! which runs several as one that lands whole or not at all.

use super::set::set;
use super::steps::seal_mcp_step;
use super::{Answer, Connection, node, revisions::stale};
use crate::session::EditorSession;
use mastik_core::NodeId;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// A registry verb, committed through the session's door as one undo step named
/// by the tool, with the style browser's *Edit* set aside for it.
pub(super) fn write(
    conn: &Connection,
    s: &mut EditorSession,
    client: &str,
    tool: &str,
    args: &Value,
) -> Result<Answer, String> {
    write_in(conn, s, client, tool, args, false)
}

/// [`write()`], where `noted` answers a call that would change nothing with that
/// as a note rather than a refusal: a batch's step, which `set` already answers
/// so, since one step's no-op would otherwise take back every step.
fn write_in(
    conn: &Connection,
    s: &mut EditorSession,
    client: &str,
    tool: &str,
    args: &Value,
    noted: bool,
) -> Result<Answer, String> {
    let verb = mastik_core::verbs::find(tool).ok_or_else(|| format!("no tool `{tool}`"))?;
    let mut args = args.clone();
    let base = args
        .as_object_mut()
        .and_then(|m| m.remove("base_rev"))
        .filter(|v| !v.is_null());
    let done = {
        let mut pictures = crate::import::foreign::Pictures;
        let mut measurer = mastik_export::contrast::Measurer::default();
        let mut ctx = mastik_core::verbs::Ctx {
            doc: &s.doc,
            res: &s.resolved,
            ids: &mut s.ids,
            images: Some(&mut pictures),
            contrast: Some(&mut measurer),
        };
        match mastik_core::verbs::call(&mut ctx, verb.name, &args) {
            Err(mastik_core::verbs::VerbError::Unchanged(why)) if noted => {
                return Ok(Answer::Json(json!({ "unchanged": true, "note": why })));
            }
            done => done.map_err(|e| e.to_string())?,
        }
    };
    mastik_core::kit::refuse_vault(&s.doc, &done.tx)?;
    if verb.name == "set_track" {
        refuse_unexported_keys(s, &done.tx)?;
    }
    if let Some(base) = base {
        let base = base.as_u64().ok_or("`base_rev` must be a `rev`")?;
        stale(conn, s, base, &done.tx)?;
    }
    // A layer that was there before is not one the call created: `make_component`
    // answers a frame it turned into a main as `main` alone.
    let created: Vec<Value> = done
        .created
        .iter()
        .filter(|id| s.doc.get(**id).is_none())
        .map(|id| json!(id.to_wire()))
        .collect();
    commit(s, client, verb.name, done.tx)?;
    // A picture's own size, which decides what aspect `fit` and `crop` keep.
    let pixels = match verb.name {
        "add_image" => done
            .made
            .as_ref()
            .and_then(|id| s.doc.image(&mastik_core::ImageId(id.clone())))
            .map(|e| [e.width, e.height]),
        _ => None,
    };
    let mut answer = json!({ "created": created });
    if let Some(made) = done.made {
        answer[made_key(verb.name)] = match verb.name {
            "define_property" => json!(property_name(s, &args, &made).unwrap_or(made)),
            _ => json!(made),
        };
    }
    if verb.name == "make_component"
        && let Some(main) = done.created.first()
    {
        answer["main"] = json!(main.to_wire());
        if let Some(instance) = done.created.get(1) {
            answer["instance"] = json!(instance.to_wire());
        }
    }
    if let Some(said) = done.said {
        answer["said"] = json!(said);
    }
    if verb.name == "insert_subtree"
        && let Some(tree) = args.get("tree")
    {
        let mut named = Map::new();
        if let Some(root) = done.created.first() {
            named_paths(&s.doc, tree, "", *root, &mut named);
        }
        // Each id once: `created` keeps the root, which a batch label names,
        // and the layers no name reaches.
        let ids: std::collections::HashSet<&Value> = named.values().collect();
        let created: Vec<Value> = done
            .created
            .iter()
            .enumerate()
            .map(|(i, id)| (i, json!(id.to_wire())))
            .filter(|(i, id)| *i == 0 || !ids.contains(id))
            .map(|(_, id)| id)
            .collect();
        answer["created"] = json!(created);
        answer["named"] = Value::Object(named);
    }
    if let Some(px) = pixels {
        answer["pixel_size"] = json!(px);
    }
    // A move keeps where the layer is drawn, so its place in the new parent is
    // new to the caller, and the next write that places it needs it.
    // Measured as `set`'s `at` places it, so a rotated or scaled parent, or a
    // plain group, answers the place `at` takes back.
    if verb.name == "reparent"
        && let Ok(Some(id)) = node(&args, "node")
        && let Some(corner) = mastik_core::edit::position_of(&s.doc, &s.resolved, id)
    {
        let r = |v: f64| (v * 10.0).round() / 10.0;
        answer = json!({ "at": [r(corner.x), r(corner.y)] });
        // A flex or grid parent places it from now on, so `at` is the layout's
        // and a move would be refused: the answer says so before one is tried.
        if mastik_core::build::is_flex_item(&s.doc, id) {
            answer["laid_out"] = json!(
                "Moved, at its place in the order; its new parent's layout places it, so `at` \
                 is where the layout put it and a later `set` of `at` is refused: reorder it \
                 with `reorder`, or pin it with `set_insets`"
            );
        }
    }
    Ok(Answer::Json(answer))
}

/// Refuse a `set_track` that writes a track code export cannot play — on a mask,
/// or a layer it draws inside one picture — as the inspector's key marks refuse
/// it. Removing a track passes.
pub(crate) fn refuse_unexported_keys(
    s: &EditorSession,
    tx: &mastik_core::Transaction,
) -> Result<(), String> {
    for op in &tx.0 {
        let mastik_core::Operation::SetTracks { id, tracks } = op else {
            continue;
        };
        let old = s.doc.get(*id).map(|n| n.tracks()).unwrap_or_default();
        let adds = tracks
            .iter()
            .any(|t| old.iter().all(|o| o.value != t.value));
        if adds && let Some(why) = mastik_export::code::motion_blocker(&s.doc, &s.resolved, *id) {
            return Err(format!("Not keyable: {why}"));
        }
    }
    Ok(())
}

/// The key a write answers what else it made under, named for what it is.
fn made_key(verb: &str) -> &'static str {
    match verb {
        "add_image" => "image",
        "add_variable" => "variable",
        "add_mode" => "mode",
        "add_collection" | "duplicate_collection" => "collection",
        "add_style" => "style",
        "define_property" => "property",
        "add_table" => "table",
        _ => "made",
    }
}

/// The undo step a table or motion verb's edit is named, as the app's own door for the
/// same act names it, and its glyph; `None` names the step by the tool.
fn step_name(
    doc: &mastik_core::Document,
    tool: &str,
    tx: &mastik_core::Transaction,
) -> Option<(String, &'static str)> {
    use crate::theme::icon;
    if let Some(name) = motion_step_name(doc, tool, tx) {
        return Some((name, icon::KEYFRAME));
    }
    let writes_table = || {
        tx.0.iter()
            .any(|op| matches!(op, mastik_core::Operation::SetDataSet { .. }))
    };
    let (name, glyph) = match tool {
        "add_table" => ("New table", icon::PLUS),
        "edit_table" | "set_table" => ("Edit table", icon::TABLE),
        "set_chart_data" if writes_table() => ("Edit table", icon::TABLE),
        "rename_table" => ("Rename table", icon::PENCIL_SIMPLE),
        "delete_table" => ("Delete table", icon::TRASH),
        "unlink_table" => ("Unlink data file", icon::LINK_BREAK),
        "make_list" => ("Make list", icon::TABLE),
        _ => return None,
    };
    Some((name.to_owned(), glyph))
}

/// A motion verb's step, as the timeline panel and the instance's *Motion* card
/// name the same edit: *Change timeline*; *Key Card x*, or *Clear keys* for a
/// track removed; one clock setting's *Change delay*, *Change motion* for
/// several, *Reset motion* for none left.
fn motion_step_name(
    doc: &mastik_core::Document,
    tool: &str,
    tx: &mastik_core::Transaction,
) -> Option<String> {
    use mastik_core::Operation;
    match tool {
        "set_timeline" => Some("Change timeline".into()),
        "set_track" => {
            let mut keyed = Vec::new();
            for op in &tx.0 {
                let Operation::SetTracks { id, tracks } = op else {
                    continue;
                };
                let old = doc.get(*id).map(|n| n.tracks()).unwrap_or_default();
                keyed.extend(
                    tracks
                        .iter()
                        .filter(|t| old.iter().all(|o| o.value != t.value))
                        .map(|t| (*id, t.property)),
                );
            }
            Some(crate::motion::step_name(doc, &keyed).unwrap_or_else(|| "Clear keys".into()))
        }
        "set_instance_motion" => {
            let (id, clock) = tx.0.iter().find_map(|op| match op {
                Operation::SetClock { id, clock } => Some((*id, *clock)),
                _ => None,
            })?;
            let old = doc.get(id).map(|n| *n.clock()).unwrap_or_default();
            if clock.is_empty() {
                return Some("Reset motion".into());
            }
            let changed: Vec<&str> = [
                (old.start != clock.start, "Change start"),
                (old.delay_ms != clock.delay_ms, "Change delay"),
                (old.repeat != clock.repeat, "Change repeat"),
                (old.direction != clock.direction, "Change direction"),
                (old.speed != clock.speed, "Change speed"),
                (old.ends != clock.ends, "Change before and after"),
            ]
            .into_iter()
            .filter_map(|(c, name)| c.then_some(name))
            .collect();
            Some(match changed.as_slice() {
                [one] => (*one).into(),
                _ => "Change motion".into(),
            })
        }
        _ => None,
    }
}

/// The name of the property `define_property` just made, whose id is `item`:
/// `set_instance_property` takes a property by its name.
fn property_name(s: &EditorSession, args: &Value, item: &str) -> Option<String> {
    let owner = mastik_core::variant::owner_above(&s.doc, node(args, "node").ok()??)?;
    let props = s.doc.get(owner)?.props();
    props
        .iter()
        .find(|p| p.id.0.to_wire() == item)
        .map(|p| p.name.clone())
}

/// Each layer of `tree` the caller named, by the `/`-joined names of it and its
/// named ancestors, with the id of `id`, the layer it made, each child matched
/// to the made layer's child at its place. Read from the document, not from the
/// order ids were minted in: a copy written without children is given its
/// main's, which the written tree does not hold, and those are named by their
/// own names, so a caller reaches an instance's label without reading it back.
fn named_paths(
    doc: &mastik_core::Document,
    tree: &Value,
    above: &str,
    id: NodeId,
    named: &mut Map<String, Value>,
) {
    let path = match tree.get("name").and_then(Value::as_str) {
        Some(name) => {
            let first = match above {
                "" => name.to_owned(),
                _ => format!("{above}/{name}"),
            };
            // A sibling of the same name is reached as `Dot#2`, and its layers under it.
            let path = (2..)
                .map(|n| format!("{first}#{n}"))
                .find(|p| !named.contains_key(p))
                .filter(|_| named.contains_key(&first))
                .unwrap_or(first);
            named.insert(path.clone(), json!(id.to_wire()));
            path
        }
        None => above.to_owned(),
    };
    let made = doc.get(id).map(|n| n.children()).unwrap_or_default();
    match tree.get("children").and_then(Value::as_array) {
        Some(written) => {
            for (child, made) in written.iter().zip(made) {
                named_paths(doc, child, &path, *made, named);
            }
        }
        // A copy given no children took its main's: named as the document names them.
        None if tree.get("copy_of").is_some() => {
            for made in made {
                let name = doc.get(*made).map(|n| n.name().to_owned());
                named_paths(
                    doc,
                    &json!({ "name": name, "copy_of": true }),
                    &path,
                    *made,
                    named,
                );
            }
        }
        None => {}
    }
}

/// `batch`: each step's verb or `set` committed in turn, each reading what the last left,
/// then joined into one undo step named `batch`. A refused step takes back the
/// steps before it, so the batch lands whole or not at all. A step names what an
/// earlier one made as `"@label"`, the label that step gave in `as`, as a core
/// script does, a layer an `insert_subtree` step named by `"@label/Path"`, its
/// path of names below the root, and the first page as `"@page"`; `base_rev`
/// holds for every step.
pub(super) fn batch(
    conn: &Connection,
    s: &mut EditorSession,
    client: &str,
    args: &Value,
) -> Result<Answer, String> {
    let Some(Value::Array(steps)) = args.get("steps") else {
        return Err("`steps` is a list of `{ tool, args, as }`".into());
    };
    if steps.is_empty() {
        return Err("`steps` is empty".into());
    }
    let base = args.get("base_rev").filter(|v| !v.is_null()).cloned();
    // `"@page"` is the first page, as in a core script; a step labelled `page` wins.
    let mut labels = HashMap::from([("page".to_owned(), s.doc.first_page().to_wire())]);
    let mut answers = Vec::new();
    let mut made = 0;
    let depth = s.history.undo_depth();
    for (i, step) in steps.iter().enumerate() {
        let tool = step.get("tool").and_then(Value::as_str).unwrap_or("?");
        let ran = batch_step(conn, s, client, step, &labels, base.as_ref());
        let (answer, pushed) = match ran {
            Ok(done) => done,
            Err(why) => {
                s.take_back_to(depth);
                // A step's own refusal may already say so; said once.
                let why = why.trim_end().trim_end_matches("Nothing was changed.");
                let why = why.trim_end().trim_end_matches('.');
                return Err(format!(
                    "step {} (`{tool}`): {why}. Nothing was changed.",
                    i + 1
                ));
            }
        };
        made += pushed;
        if let Some(label) = step.get("as").and_then(Value::as_str) {
            record_label(&mut labels, label, tool, &step["args"], &answer);
        }
        answers.push(answer);
    }
    if made > 1 {
        s.history.join_last(made);
    }
    if made > 0 {
        seal_mcp_step(s, Some("batch".into()), client, "batch", None);
    }
    Ok(Answer::Json(json!({ "steps": answers })))
}

/// Remember under `label` what a step running `tool` with `args` made, from
/// its `answer`: the first layer it created (or the main, or what its verb names
/// as made), and an `insert_subtree`'s layers by `label/Path`, the path below
/// the root. For [`batch`] and a proposal's calls alike.
pub(super) fn record_label(
    labels: &mut HashMap<String, String>,
    label: &str,
    tool: &str,
    args: &Value,
    answer: &Value,
) {
    let first = answer["created"]
        .get(0)
        .or_else(|| answer.get("main"))
        .or_else(|| answer.get(made_key(tool)))
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(first) = first {
        labels.insert(label.to_owned(), first);
    }
    let root = args["tree"]["name"].as_str();
    for (path, id) in answer
        .get("named")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let below = match root {
            Some(root) => path.strip_prefix(root).and_then(|p| p.strip_prefix('/')),
            None => Some(path.as_str()),
        };
        if let (Some(below), Some(id)) = (below, id.as_str()) {
            labels.insert(format!("{label}/{below}"), id.to_owned());
        }
    }
}

/// One step of [`batch`]: its answer and how many undo steps it committed.
fn batch_step(
    conn: &Connection,
    s: &mut EditorSession,
    client: &str,
    step: &Value,
    labels: &HashMap<String, String>,
    base: Option<&Value>,
) -> Result<(Value, usize), String> {
    if let Some(extra) = step.as_object().and_then(|m| {
        m.keys()
            .find(|k| !["tool", "args", "as"].contains(&k.as_str()))
    }) {
        return Err(format!("a step takes no `{extra}`"));
    }
    let tool = step
        .get("tool")
        .and_then(Value::as_str)
        .ok_or("a step names its `tool`")?;
    if tool != "set" && mastik_core::verbs::find(tool).is_none() {
        return Err(format!(
            "a batch runs `set` and the write tools that are verbs, and `{tool}` is neither"
        ));
    }
    let mut args = step.get("args").cloned().unwrap_or_else(|| json!({}));
    mastik_core::verbs::substitute(&mut args, labels)?;
    if let (Some(base), Some(map)) = (base, args.as_object_mut()) {
        map.insert("base_rev".into(), base.clone());
    }
    let depth = s.history.undo_depth();
    let ran = match tool {
        "set" => set(conn, s, client, &args)?,
        _ => write_in(conn, s, client, tool, &args, true)?,
    };
    let Answer::Json(answer) = ran else {
        return Err("a write answers JSON".into());
    };
    Ok((answer, s.history.undo_depth().saturating_sub(depth)))
}

/// Commit an agent's `tx` as one undo step named by `tool`, or by the app's
/// name for a table or motion verb's act, with the style browser's *Edit* set aside: an
/// agent's edit means the same whatever is open.
pub(super) fn commit(
    s: &mut EditorSession,
    client: &str,
    tool: &str,
    tx: mastik_core::Transaction,
) -> Result<(), String> {
    match step_name(&s.doc, tool, &tx) {
        Some((name, glyph)) => s.name_mcp_step_as(client, tool, &name, glyph),
        None => s.name_mcp_step(client, tool, ""),
    }
    commit_named(s, tx)
}

/// Commit `tx` under the step name already set on `s`, through the door every
/// tool's commit takes.
pub(super) fn commit_named(
    s: &mut EditorSession,
    tx: mastik_core::Transaction,
) -> Result<(), String> {
    // A list template's filled layer is written back at the next regeneration,
    // an agent's edit as surely as a person's, so the panels' refusal holds here.
    mastik_core::list::refuse_filled(&s.doc, &tx)?;
    if let Some(id) = mastik_core::list::copy_touched(&s.doc, &tx) {
        mastik_core::list::refuse_copy(&s.doc, id)?;
    }
    let held = s.style_edit.take();
    let applied = s.try_commit(tx);
    s.style_edit = held;
    applied.map_err(|e| match e {
        crate::session::CommitError::Op(e) => format!("Refused: {e}"),
        crate::session::CommitError::ReadOnly => READ_ONLY.to_owned(),
        crate::session::CommitError::InListCopy => e.to_string(),
        crate::session::CommitError::Held => {
            "The document is held while a script the person started runs; try again once it ends."
                .to_owned()
        }
    })
}

/// Why nothing an agent asks changes a document the person is comparing.
pub(super) const READ_ONLY: &str = "The document is read-only while the person compares versions.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::Engine;
    use crate::mcp::tests::{One, call, ok, open, rect};

    /// Under a plain group a layer is placed, and its place read, in the frame
    /// round the group: by every verb that takes `x` and `y`, by `set`'s `at`, and
    /// by `get_node`, `find_nodes` and `get_bounds`.
    ///
    /// flip: `create_text` or `insert_chart` without `place_past_groups`,
    /// `import_svg` without `reference_in` → fails at "made by" that verb.
    #[test]
    fn a_layer_in_a_plain_group_is_placed_in_its_frame() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let mut run = |tool: &str, args: Value| {
            let out = call(&mut engine, &mut docs, 1, tool, args);
            ok(&out).clone()
        };
        let size = |w: f64, h: f64| json!({ "size": { "width": w, "height": h } });
        let tree = json!({ "kind": { "Artboard": size(400.0, 400.0) }, "children": [
            { "kind": "Group", "name": "Holder", "transform": [1, 0, 0, 1, 70, 90],
              "children": [{ "kind": { "Rect": size(10.0, 10.0) } }] },
        ] });
        let args = json!({ "parent": page, "tree": tree, "x": 1000, "y": 500 });
        let made = run("insert_subtree", args);
        let group = made["named"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(path, _)| path.ends_with("Holder"))
            .map(|(_, id)| id.clone())
            .expect("the group");

        let rect = json!({ "Rect": size(20.0, 10.0) });
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'>\
                   <rect width='20' height='10'/></svg>";
        let mut last = Value::Null;
        for (tool, more) in [
            ("create_node", json!({ "kind": rect })),
            ("create_text", json!({ "text": "Hi" })),
            (
                "insert_subtree",
                json!({ "tree": { "kind": { "Rect": size(20.0, 10.0) } } }),
            ),
            ("import_svg", json!({ "svg": svg })),
            ("insert_chart", json!({ "kind": "bar" })),
        ] {
            let mut args = more;
            args["parent"] = group.clone();
            args["x"] = json!(16);
            args["y"] = json!(24);
            let id = run(tool, args)["created"][0].clone();
            let node = run("get_node", json!({ "id": id }));
            assert_eq!(node["nodes"][0]["at"], json!([16, 24]), "made by {tool}");
            last = id;
        }
        run(
            "set",
            json!({ "nodes": [last], "props": { "at": [30, 40] } }),
        );
        run(
            "set",
            json!({ "nodes": [last], "props": { "name": "Moved" } }),
        );
        let bounds = run("get_bounds", json!({ "id": last }));
        assert_eq!(bounds["at"], json!([30, 40]), "read by get_bounds");
        assert_eq!(bounds["bounds"][0], json!(1030.0), "on the page");
        let found = run("find_nodes", json!({ "query": "Moved" }));
        assert_eq!(found["nodes"][0]["at"], json!([30, 40]), "read by find");
    }

    /// `reparent` answers where the moved layer now sits in its new parent,
    /// its box's left and top there, since the move kept it where it was drawn.
    ///
    /// flip: the `reparent` arm of `write` reading the box against the old
    /// parent → fails at `[50, 70]`, answering `[150, 170]`.
    #[test]
    fn reparent_answers_the_place_in_the_new_parent() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let mut insert = |kind: Value, x: f64, y: f64| {
            let args = json!({ "parent": page, "tree": { "kind": kind }, "x": x, "y": y });
            let out = call(&mut engine, &mut docs, 1, "insert_subtree", args);
            ok(&out)["created"][0].as_str().unwrap().to_owned()
        };
        let frame = insert(
            json!({ "Artboard": { "size": { "width": 200, "height": 200 } } }),
            100.0,
            100.0,
        );
        let dot = insert(
            json!({ "Rect": { "size": { "width": 10, "height": 10 } } }),
            150.0,
            170.0,
        );
        let turned = insert(
            json!({ "Artboard": { "size": { "width": 200, "height": 200 } } }),
            400.0,
            100.0,
        );
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "reparent",
            json!({ "node": dot, "parent": frame }),
        );
        assert_eq!(ok(&out)["at"], json!([50.0, 70.0]), "{:?}", out.structured);

        // Under a turned parent the answer is in the parent's own space: set
        // back as `at`, it moves nothing.
        // flip: the `reparent` arm measuring world box less parent origin →
        // fails at "moves nothing".
        let turn = json!({ "nodes": [turned], "props": { "rotation": 90 } });
        ok(&call(&mut engine, &mut docs, 1, "set", turn));
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "reparent",
            json!({ "node": dot, "parent": turned }),
        );
        let at = ok(&out)["at"].clone();
        let id = NodeId::from_wire(&dot).unwrap();
        let before = docs.session.doc.get(id).unwrap().transform();
        let place = json!({ "nodes": [dot], "props": { "at": at } });
        ok(&call(&mut engine, &mut docs, 1, "set", place));
        let after = docs.session.doc.get(id).unwrap().transform();
        let moved = (after.translation() - before.translation()).hypot();
        assert!(moved < 0.06, "moves nothing: {moved}");

        // Into a flex frame the answer says its layout places the layer, and
        // into a free one it says nothing of layout.
        // flip: the `reparent` arm never adding `laid_out` → fails at "laid out".
        assert!(ok(&out).get("laid_out").is_none(), "a free frame");
        let flex = json!({ "nodes": [frame], "display": { "Flex": {} } });
        ok(&call(&mut engine, &mut docs, 1, "set_display", flex));
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "reparent",
            json!({ "node": dot, "parent": frame }),
        );
        assert!(
            ok(&out)["laid_out"]
                .as_str()
                .is_some_and(|s| s.contains("layout places it")),
            "laid out: {:?}",
            out.structured
        );
    }

    /// A batch that inserts a frame into a flex parent and reparents a layer
    /// into it keeps the layer where it was drawn: each step's commit lays out
    /// before the next step reads the frame's box.
    ///
    /// flip: `reparent_preserving_world` reading the new parent's stored
    /// transform → fails at "kept where drawn".
    #[test]
    fn reparent_in_a_batch_into_a_frame_a_flex_just_placed() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let mut insert = |kind: Value, x: f64, y: f64| {
            let args = json!({ "parent": page, "tree": { "kind": kind }, "x": x, "y": y });
            let out = call(&mut engine, &mut docs, 1, "insert_subtree", args);
            ok(&out)["created"][0].as_str().unwrap().to_owned()
        };
        let row = insert(
            json!({ "Artboard": { "size": { "width": 400, "height": 200 } } }),
            0.0,
            0.0,
        );
        let dot = insert(
            json!({ "Rect": { "size": { "width": 10, "height": 10 } } }),
            600.0,
            300.0,
        );
        let flex = json!({ "nodes": [row], "display": { "Flex": {} } });
        ok(&call(&mut engine, &mut docs, 1, "set_display", flex));
        let id = NodeId::from_wire(&dot).unwrap();
        let world = |docs: &One| docs.session.resolved.world_transform(id).unwrap();
        let before = world(&docs);
        let steps = json!([
            { "tool": "insert_subtree", "as": "f", "args": {
                "parent": row,
                "tree": { "kind": { "Artboard": { "size": { "width": 100, "height": 100 } } },
                          "transform": [1, 0, 0, 1, 300, 120] },
            } },
            { "tool": "reparent", "args": { "node": dot, "parent": "@f" } },
        ]);
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": steps }),
        );
        let answers = ok(&out).clone();
        let f = NodeId::from_wire(answers["steps"][0]["created"][0].as_str().unwrap()).unwrap();
        let laid = docs
            .session
            .resolved
            .world_transform(f)
            .unwrap()
            .translation();
        let stored = docs.session.doc.get(f).unwrap().transform().translation();
        assert!((laid - stored).hypot() > 100.0, "the flex moved the frame");
        let moved = (world(&docs).translation() - before.translation()).hypot();
        assert!(moved < 0.06, "kept where drawn: moved {moved}, {answers}");
        assert_eq!(
            answers["steps"][1]["at"],
            json!([600.0, 300.0]),
            "{answers}"
        );
    }

    /// A batch step that would change nothing is answered as unchanged, as
    /// `set` answers one, and the steps around it land; a call of its own that
    /// changes nothing is still refused.
    ///
    /// flip: `batch_step` calling `write` → the batch is refused, failing at its `ok`.
    #[test]
    fn a_batch_step_changing_nothing_is_noted() {
        use crate::mcp::tests::screen;
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = screen(&mut engine, &mut docs, 1, "Screen");
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "create_node",
            json!({ "parent": s, "kind": kind, "name": "Card" }),
        );
        let card = ok(&out)["created"][0].clone();
        let fade = json!({ "node": card, "property": "Opacity",
                           "keys": [{ "ms": 0, "value": 0 }, { "ms": 400, "value": 1 }] });
        ok(&call(&mut engine, &mut docs, 1, "set_track", fade.clone()));
        let steps = json!([
            { "tool": "set_track", "args": fade },
            { "tool": "set", "args": { "nodes": [card], "props": { "name": "Tile" } } },
        ]);
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": steps }),
        );
        let answers = ok(&out).clone();
        assert_eq!(
            answers["steps"][0]["unchanged"], true,
            "the batch lands: {answers}"
        );
        let id = NodeId::from_wire(card.as_str().unwrap()).unwrap();
        assert_eq!(docs.session.doc.get(id).unwrap().name(), "Tile");
        let alone = call(&mut engine, &mut docs, 1, "set_track", fade);
        assert!(alone.is_error, "refused on its own");
    }

    /// A batch step its verb refuses takes the whole batch back, even when the
    /// refusal changes nothing: only a step already so is noted.
    ///
    /// flip: `write_in` noting `VerbError::Nothing` too → fails at "refused".
    #[test]
    fn a_batch_step_refused_takes_the_batch_back() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let steps = json!([
            { "tool": "create_node", "as": "card",
              "args": { "parent": page, "kind": kind, "name": "Card" } },
            { "tool": "make_component", "args": { "nodes": ["@card"], "leave_instance": true } },
        ]);
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": steps }),
        );
        assert!(out.is_error, "refused");
        let doc = &docs.session.doc;
        let page = doc.get(doc.first_page()).unwrap();
        let card =
            (page.children().iter()).any(|c| doc.get(*c).is_some_and(|n| n.name() == "Card"));
        assert!(!card, "the first step taken back");
    }

    /// `make_component` with `leave_instance` answers the instance beside the
    /// main, and a keyed layer's keys then play on its screen through it.
    ///
    /// flip: the answer's `instance` arm removed → fails at "answers the instance".
    #[test]
    fn make_component_leaving_an_instance_answers_it_and_plays_its_keys() {
        use crate::mcp::tests::screen;
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = screen(&mut engine, &mut docs, 1, "Screen");
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "create_node",
            json!({ "parent": s, "kind": kind, "name": "Card" }),
        );
        let card = ok(&out)["created"][0].clone();
        let fade = json!({ "node": card, "property": "Opacity",
                           "keys": [{ "ms": 0, "value": 0 }, { "ms": 400, "value": 1 }] });
        ok(&call(&mut engine, &mut docs, 1, "set_track", fade));
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "make_component",
            json!({ "nodes": [card], "leave_instance": true }),
        );
        let made = ok(&out).clone();
        let instance = made["instance"].clone();
        assert!(instance.is_string(), "answers the instance: {made}");
        assert!(
            made["created"]
                .to_string()
                .contains(instance.as_str().unwrap())
        );
        let read = ok(&call(&mut engine, &mut docs, 1, "get_motion", json!({}))).clone();
        assert_eq!(read["instances"][0]["on"]["name"], "Screen", "{read}");
        assert!(
            !read["notes"]
                .to_string()
                .contains("plays only through its instances"),
            "{read}"
        );
    }

    /// `bytes` in base64, as `add_image` takes a file.
    fn base64(bytes: &[u8]) -> String {
        const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for i in 0..4 {
                match i <= chunk.len() {
                    true => out.push(ABC[(n >> (18 - 6 * i)) as usize & 63] as char),
                    false => out.push('='),
                }
            }
        }
        out
    }

    /// `trace_image` renders the picture through the host and places a *Trace*
    /// group just above it, the picture kept.
    ///
    /// flip: `Pictures` without its `shoot` → fails at the call's `ok`.
    #[test]
    fn trace_image_traces_a_picture_through_the_host() {
        let mut picture = image::RgbaImage::from_pixel(24, 24, image::Rgba([255, 255, 255, 255]));
        for x in 6..18 {
            for y in 6..18 {
                picture.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        let mut png = Vec::new();
        picture
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "add_image",
            json!({ "bytes": base64(&png) }),
        );
        let image = ok(&out)["image"].as_str().unwrap().to_owned();
        let page = docs.session.doc.first_page().to_wire();
        let example = mastik_core::verbs::example("[Fill]").unwrap();
        let example = example
            .as_array()
            .unwrap()
            .iter()
            .map(Value::to_string)
            .find(|f| f.contains("<add_image's id>"))
            .expect("the example shows an image fill");
        let fill: Value =
            serde_json::from_str(&example.replace("<add_image's id>", &image)).unwrap();
        let tree = json!({ "kind": { "Rect": { "size": { "width": 96, "height": 96 } } },
            "name": "Logo", "fills": [fill] });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": tree }),
        );
        let logo = ok(&out)["created"][0].as_str().unwrap().to_owned();
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "trace_image",
            json!({ "node": logo }),
        );
        let group = ok(&out)["created"][0].as_str().unwrap().to_owned();
        let s = &docs.session;
        let g = s.doc.get(NodeId::from_wire(&group).unwrap()).unwrap();
        assert_eq!(g.name(), mastik_core::trace::GROUP_NAME);
        assert!(!g.children().is_empty(), "paths traced");
        assert!(
            s.doc.get(NodeId::from_wire(&logo).unwrap()).is_some(),
            "kept"
        );
    }

    /// `add_image` answers the picture's own size beside its id.
    ///
    /// flip: `write` leaving out `pixel_size` → fails at the size.
    #[test]
    fn add_image_answers_the_pictures_pixel_size() {
        let mut png = Vec::new();
        image::RgbaImage::new(3, 2)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let args = json!({ "bytes": base64(&png) });
        let out = call(&mut engine, &mut docs, 1, "add_image", args);
        assert!(ok(&out)["image"].is_string());
        assert_eq!(ok(&out)["pixel_size"], json!([3, 2]), "the size");
    }

    /// A batch step names a layer an earlier `insert_subtree` step made by
    /// `@label/Path`, its path of names below the root.
    ///
    /// flip: `batch` not labelling `named` → fails at the batch's `ok`, as no
    /// earlier step is called `card/Title`.
    #[test]
    fn a_batch_names_a_subtrees_layer_by_its_path() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let tree = json!({ "name": "Card", "kind": { "Group": null }, "children": [
            { "name": "Title", "kind": kind },
        ]});
        let insert = json!({ "tool": "insert_subtree", "as": "card",
            "args": { "parent": page, "tree": tree } });
        let rename = json!({ "tool": "set_name",
            "args": { "node": "@card/Title", "name": "Heading" } });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": [insert, rename] }),
        );
        let title = ok(&out)["steps"][0]["named"]["Card/Title"]
            .as_str()
            .unwrap()
            .to_owned();
        let n = docs.session.doc.get(NodeId::from_wire(&title).unwrap());
        assert_eq!(n.unwrap().name(), "Heading");
    }

    /// A layer named after a copy written without children is answered by its
    /// own id, though the copy was given its main's children.
    ///
    /// flip: `named_paths` pairing the written tree with ids in the order they
    /// were minted → fails at "the layer after the copy".
    #[test]
    fn insert_subtree_names_the_layers_after_a_copy() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let main = json!({ "name": "Tile", "kind": { "Group": null }, "component": true,
            "children": [{ "kind": kind }, { "kind": kind }] });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": main }),
        );
        let main = ok(&out)["named"]["Tile"].clone();
        let tree = json!({ "name": "Row", "kind": { "Group": null }, "children": [
            { "copy_of": main },
            { "name": "After", "kind": kind },
        ]});
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": tree }),
        );
        let answer = ok(&out).clone();
        let after = answer["named"]["Row/After"].as_str().unwrap();
        let after = NodeId::from_wire(after).unwrap();
        assert_eq!(
            docs.session.doc.get(after).unwrap().name(),
            "After",
            "the layer after the copy: {answer}"
        );
    }

    /// Two siblings of one name are both answered in `named`, the second as
    /// `Dot#2`.
    /// flip: `named_paths` keeping the first of a repeated path → fails at "the
    /// second dot".
    #[test]
    fn insert_subtree_names_a_repeated_sibling() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let tree = json!({ "name": "Dots", "kind": { "Group": null }, "children": [
            { "name": "Dot", "kind": kind }, { "name": "Dot", "kind": kind },
        ]});
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": tree }),
        );
        let answer = ok(&out).clone();
        let (one, two) = (&answer["named"]["Dots/Dot"], &answer["named"]["Dots/Dot#2"]);
        assert!(
            one.is_string() && two.is_string() && one != two,
            "the second dot: {answer}"
        );
    }

    /// The layers a copy written without children takes from its main are
    /// answered under the copy's path by their own names.
    ///
    /// flip: `named_paths` without its arm for a copy given no children → fails at
    /// "the copy's label".
    #[test]
    fn insert_subtree_names_what_a_copy_took_from_its_main() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let main = json!({ "name": "Tile", "kind": { "Group": null }, "component": true,
            "children": [{ "name": "Label", "kind": kind }] });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": main }),
        );
        let main_label = ok(&out)["named"]["Tile/Label"].clone();
        let main = ok(&out)["named"]["Tile"].clone();
        let tree = json!({ "name": "Row", "kind": { "Group": null }, "children": [
            { "copy_of": main, "name": "First" },
        ]});
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": tree }),
        );
        let answer = ok(&out).clone();
        let label = answer["named"]["Row/First/Label"]
            .as_str()
            .unwrap_or_else(|| panic!("the copy's label: {answer}"));
        let label = docs
            .session
            .doc
            .get(NodeId::from_wire(label).unwrap())
            .unwrap();
        assert_eq!(
            label.link().map(|l| l.to_wire()),
            main_label.as_str().map(str::to_owned),
            "a copy of the main's label"
        );
    }

    /// `insert_subtree` answers each named layer by its path of names, an unnamed
    /// layer between them taking its id but no entry, and `created` holds the root
    /// and the unnamed layers, so each id is said once.
    #[test]
    fn insert_subtree_answers_each_named_layer_by_path() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let tree = json!({ "name": "Hero", "kind": { "Group": null }, "children": [
            { "kind": kind },
            { "name": "Title", "kind": kind },
        ]});
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "insert_subtree",
            json!({ "parent": page, "tree": tree }),
        );
        let answer = ok(&out).clone();
        let created = &answer["created"];
        assert_eq!(answer["named"]["Hero"], created[0], "{answer}");
        assert_eq!(answer["named"].as_object().map(Map::len), Some(2));
        let title = answer["named"]["Hero/Title"].as_str().unwrap();
        let title = NodeId::from_wire(title).unwrap();
        assert_eq!(docs.session.doc.get(title).unwrap().name(), "Title");
        assert_eq!(
            created.as_array().map(Vec::len),
            Some(2),
            "the root and the unnamed layer: {answer}"
        );
        assert!(
            !created
                .as_array()
                .unwrap()
                .contains(&json!(title.to_wire())),
            "each id once"
        );
    }

    /// A batch lands as one undo step named `batch`, a later step naming what an
    /// earlier one made by its label; a refused step leaves the document, the undo
    /// stack and the redo stack as they were.
    ///
    /// flip: `batch` not taking back the steps before a refusal → fails at
    /// "nothing of a refused batch stays".
    #[test]
    fn a_batch_is_one_step_and_lands_whole_or_not_at_all() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let make = json!({ "tool": "create_node", "as": "card",
            "args": { "parent": page, "kind": kind, "name": "Card" } });
        let name = json!({ "tool": "set_name", "args": { "node": "@card", "name": "Hero" } });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": [make, name] }),
        );
        let card = ok(&out)["steps"][0]["created"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let id = NodeId::from_wire(&card).unwrap();
        let s = &docs.session;
        assert_eq!(s.doc.get(id).unwrap().name(), "Hero");
        assert_eq!(s.history.undo_depth(), 1, "one step");
        assert_eq!(s.history.done().last().unwrap().note.label, "batch");

        // The person undoes it, so there is a step to redo.
        assert!(docs.session.undo());
        let layers = docs.session.doc.len();
        let bad = json!({ "tool": "set_name", "args": { "node": "@nobody", "name": "X" } });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": [make, bad] }),
        );
        assert!(out.is_error);
        let s = &docs.session;
        assert_eq!(s.doc.len(), layers, "nothing of a refused batch stays");
        assert_eq!(s.history.undo_depth(), 0);
        // flip: `answer` not giving back the redo it held → fails here.
        assert_eq!(s.history.redo_depth(), 1, "the person's redo is kept");
        assert!(docs.session.redo(), "and still redoes");
        assert_eq!(docs.session.doc.get(id).unwrap().name(), "Hero");
    }

    /// A batch step can be `set`, naming an earlier step's layer by its label, and
    /// the batch is still one step; a `set` refused there takes back the steps
    /// before it.
    ///
    /// flip: `batch_step` refusing a tool that is no verb, as it did `set` → fails
    /// at the first batch's `ok`.
    #[test]
    fn a_batch_runs_set_as_a_step() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let make = json!({ "tool": "create_node", "as": "card",
            "args": { "parent": page, "kind": kind, "name": "Card" } });
        let set = json!({ "tool": "set",
            "args": { "nodes": ["@card"], "props": { "name": "Hero", "opacity": 0.5 } } });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": [make, set] }),
        );
        let card = ok(&out)["steps"][0]["created"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let s = &docs.session;
        let n = s.doc.get(NodeId::from_wire(&card).unwrap()).unwrap();
        assert_eq!((n.name(), n.opacity()), ("Hero", 0.5));
        assert_eq!(s.history.undo_depth(), 1, "one step");
        assert_eq!(s.history.done().last().unwrap().note.label, "batch");

        let layers = docs.session.doc.len();
        let bad = json!({ "tool": "set",
            "args": { "nodes": ["@card"], "props": { "name": "X", "colour": "#fff" } } });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "batch",
            json!({ "steps": [make, bad] }),
        );
        assert!(out.is_error);
        let s = &docs.session;
        assert_eq!(s.doc.len(), layers, "nothing of a refused batch stays");
        assert_eq!(s.history.undo_depth(), 1);
    }

    /// A refused `batch` or `set` that took back the steps it made leaves `rev`
    /// where it was, for the caller and for another client, with no `changed`.
    ///
    /// flip: `handle` without its `rewind` → fails at "the batch's rev".
    #[test]
    fn a_refused_write_leaves_rev_where_it_was() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        open(&mut engine, &mut docs, 2);
        let id = rect(&mut engine, &mut docs, 1, "Card");
        let look = |e: &mut Engine, d: &mut One, conn| {
            let out = call(e, d, conn, "get_selection", json!({}));
            ok(&out).clone()
        };
        let seen = look(&mut engine, &mut docs, 2);
        let rev = look(&mut engine, &mut docs, 1)["rev"].clone();
        let renamed = json!({ "tool": "set_name", "args": { "node": id, "name": "Hero" } });
        let bad = json!({ "tool": "set_name", "args": { "node": "@nobody", "name": "X" } });
        let args = json!({ "steps": [renamed, bad] });
        let out = call(&mut engine, &mut docs, 1, "batch", args);
        assert!(out.is_error, "the fixture's batch is refused");
        assert_eq!(docs.session.history.undo_depth(), 1, "after a step it made");
        assert_eq!(json!(docs.session.revision()), rev, "the batch's rev");
        let props = json!({ "name": "Hero", "opacity": "loud" });
        let out = call(
            &mut engine,
            &mut docs,
            1,
            "set",
            json!({ "nodes": [id], "props": props }),
        );
        assert!(out.is_error, "the fixture's set is refused");
        assert_eq!(json!(docs.session.revision()), rev, "the set's rev");
        let mine = look(&mut engine, &mut docs, 1);
        assert_eq!((&mine["rev"], mine.get("changed")), (&rev, None));
        let theirs = look(&mut engine, &mut docs, 2);
        assert_eq!(theirs["rev"], seen["rev"]);
        assert!(theirs.get("changed").is_none(), "{theirs}");
    }

    /// An agent's write leaves the style browser's *Edit* as it found it.
    #[test]
    fn a_write_leaves_the_style_edit_open() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let style: mastik_core::style::StyleId = serde_json::from_value(json!("1:1")).unwrap();
        docs.session.style_edit = Some(style);
        rect(&mut engine, &mut docs, 1, "Chip");
        assert_eq!(docs.session.style_edit, Some(style));
    }

    /// The motion verbs write back what `get_node`'s `motion` reads, edited, and
    /// each step takes the name the timeline panel or the *Motion* card gives
    /// the same edit.
    ///
    /// flip: `motion_step_name` answering `None` for `set_track` → fails at
    /// "Key Card opacity", the step named `set_track`.
    #[test]
    fn the_motion_verbs_write_back_what_get_node_reads() {
        use crate::mcp::tests::screen;
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = screen(&mut engine, &mut docs, 1, "Screen");
        let main = screen(&mut engine, &mut docs, 1, "Button");
        let mut ok_call = |docs: &mut One, tool: &str, args: Value| {
            let out = call(&mut engine, docs, 1, tool, args);
            ok(&out).clone()
        };
        let step = |docs: &One| {
            docs.session
                .history
                .done()
                .last()
                .unwrap()
                .note
                .label
                .clone()
        };
        let motion =
            |ok_call: &mut dyn FnMut(&mut One, &str, Value) -> Value, docs: &mut One, id: &str| {
                ok_call(docs, "get_node", json!({ "id": id }))["nodes"][0]["motion"].clone()
            };

        let card = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": s, "kind": mastik_core::verbs::example("NodeKind").unwrap(), "name": "Card" }),
        )["created"][0]
            .clone();
        ok_call(
            &mut docs,
            "set_fills",
            json!({ "nodes": [card], "fills": ["#c80000"] }),
        );

        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": s, "timeline": { "length_ms": 1500, "repeat": "Forever" } }),
        );
        assert_eq!(step(&docs), "Change timeline");
        let mut read = motion(&mut ok_call, &mut docs, s.as_str())["timeline"].clone();
        assert_eq!(read, json!({ "length_ms": 1500, "repeat": "Forever" }));
        read["length_ms"] = json!(2000);
        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": s, "timeline": read }),
        );
        let again = motion(&mut ok_call, &mut docs, s.as_str())["timeline"].clone();
        assert_eq!(again, read, "written back as read");

        let card_id = card.as_str().unwrap();
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": card, "property": "Opacity", "keys": [
                { "ms": 0, "value": 1 }, { "ms": 500, "value": 0.4 },
            ] }),
        );
        assert_eq!(step(&docs), "Key Card opacity");
        let mut track = motion(&mut ok_call, &mut docs, card_id)["tracks"][0].clone();
        track["keys"][1]["value"] = json!({ "Number": 0.6 });
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": card, "property": track["property"], "keys": track["keys"] }),
        );
        let again = motion(&mut ok_call, &mut docs, card_id)["tracks"][0].clone();
        assert_eq!(again, track, "written back as read, its id kept");

        let fill =
            ok_call(&mut docs, "get_node", json!({ "id": card }))["nodes"][0]["fills"][0]["id"]
                .clone();
        let colour = json!({ "Fill": fill });
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": card, "property": colour, "keys": [
                { "ms": 0, "value": "#c80000" }, { "ms": 300, "value": "#2040ff" },
            ] }),
        );
        assert_eq!(step(&docs), "Key Card fill");
        let tracks = motion(&mut ok_call, &mut docs, card_id)["tracks"].clone();
        assert_eq!(tracks[1]["property"], colour, "the fill by its item id");
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": card, "property": colour, "keys": null }),
        );
        assert_eq!(step(&docs), "Clear keys");

        ok_call(&mut docs, "make_component", json!({ "nodes": [main] }));
        let inst = ok_call(
            &mut docs,
            "create_instance",
            json!({ "main": main, "parent": s }),
        )["created"][0]
            .clone();
        let inst_id = inst.as_str().unwrap();
        ok_call(
            &mut docs,
            "set_instance_motion",
            json!({ "node": inst, "clock": { "delay_ms": 300 } }),
        );
        assert_eq!(step(&docs), "Change delay");
        let mut clock = motion(&mut ok_call, &mut docs, inst_id)["clock"].clone();
        assert_eq!(clock, json!({ "delay_ms": 300 }));
        clock["speed"] = json!(2.0);
        clock["repeat"] = json!("Hold");
        ok_call(
            &mut docs,
            "set_instance_motion",
            json!({ "node": inst, "clock": clock }),
        );
        assert_eq!(step(&docs), "Change motion");
        let again = motion(&mut ok_call, &mut docs, inst_id)["clock"].clone();
        assert_eq!(again, clock, "written back as read");
        ok_call(
            &mut docs,
            "set_instance_motion",
            json!({ "node": inst, "clock": null }),
        );
        assert_eq!(step(&docs), "Reset motion");
    }

    /// A motion verb's refusal reaches the agent as an error in the verb's own
    /// words: `keyable`'s reason and the door's check.
    ///
    /// flip: `set_track` taking the owner without asking `keyable` → fails at
    /// "set_track refused", the loose layer keyed.
    #[test]
    fn a_motion_refusal_is_reported() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let loose = rect(&mut engine, &mut docs, 1, "Loose");
        let refused = |engine: &mut Engine, docs: &mut One, tool: &str, args: Value| {
            let out = call(engine, docs, 1, tool, args);
            assert!(out.is_error, "{tool} refused: {:?}", out.structured);
            format!("{:?}", out.content)
        };
        let why = refused(
            &mut engine,
            &mut docs,
            "set_track",
            json!({ "node": loose, "property": "X", "keys": [{ "ms": 0, "value": 0 }] }),
        );
        assert!(
            why.contains("Not keyable: only layers in a top-level frame or a main component"),
            "{why}"
        );
        let why = refused(
            &mut engine,
            &mut docs,
            "set_timeline",
            json!({ "node": loose, "timeline": { "length_ms": 0 } }),
        );
        assert!(why.contains("only layers in a top-level frame"), "{why}");
        let s = crate::mcp::tests::screen(&mut engine, &mut docs, 1, "Screen");
        let why = refused(
            &mut engine,
            &mut docs,
            "set_timeline",
            json!({ "node": s, "timeline": { "length_ms": 0 } }),
        );
        assert!(why.contains("from 1 ms to 10 minutes"), "{why}");
        let why = refused(
            &mut engine,
            &mut docs,
            "set_instance_motion",
            json!({ "node": s, "clock": { "speed": 2 } }),
        );
        assert!(why.contains("not an instance"), "{why}");
    }

    /// Keying a layer code export draws inside one picture (a mask's sibling) is
    /// refused with export's reason by every door an agent has: `set_track`, a
    /// `batch` step and `run_script`; nothing is committed.
    ///
    /// flip: `write` without its `refuse_unexported_keys` call → fails at
    /// "set_track refused"; `SessionHost::verb` without it → fails at
    /// "run_script refused".
    #[test]
    fn keying_a_layer_inside_one_picture_is_refused_at_every_door() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::{NodeKind, Operation, Transaction};
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = crate::mcp::tests::screen(&mut engine, &mut docs, 1, "Screen");
        let screen = NodeId::from_wire(s.as_str()).unwrap();
        let ids = &mut docs.session.ids;
        let (holder, mask, dot) = (ids.mint(), ids.mint(), ids.mint());
        let node = |id, parent, index, w: f64, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, w),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0, 20.0))),
            name: Some(name.into()),
        };
        let mut make = vec![
            Operation::CreateNode {
                id: holder,
                parent: screen,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(60.0, 60.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Logo".into()),
            },
            node(mask, holder, 0, 40.0, "Mask"),
            node(dot, holder, 1, 10.0, "Dot"),
        ];
        make.push(Operation::SetMask {
            id: mask,
            mask: true,
        });
        assert!(docs.session.commit(Transaction(make)));
        let depth = docs.session.history.undo_depth();
        let dot = dot.to_wire();
        let keys = json!([{ "ms": 0, "value": 0 }, { "ms": 400, "value": 1 }]);
        let refused = |engine: &mut Engine, docs: &mut One, tool: &str, args: Value| {
            let out = call(engine, docs, 1, tool, args);
            assert!(out.is_error, "{tool} refused: {:?}", out.structured);
            let why = format!("{:?}", out.content);
            assert!(why.contains("Not keyable: "), "{tool}: {why}");
        };
        let track = json!({ "node": dot, "property": "Opacity", "keys": keys });
        refused(&mut engine, &mut docs, "set_track", track.clone());
        let step = json!({ "steps": [{ "tool": "set_track", "args": track }] });
        refused(&mut engine, &mut docs, "batch", step);
        let source = format!(
            "set_track{{node = \"{dot}\", property = \"Opacity\", \
             keys = {{{{ms = 0, value = 0}}, {{ms = 400, value = 1}}}}}}"
        );
        refused(
            &mut engine,
            &mut docs,
            "run_script",
            json!({ "source": source }),
        );
        assert_eq!(
            docs.session.history.undo_depth(),
            depth,
            "nothing committed"
        );
    }

    /// `get_motion` says each timeline, track and instance clock in words,
    /// samples the tracks at the times asked, notes a key past the length, a
    /// moving main with no instance and a clock a view drive does not read, and
    /// `id` narrows it to an instance's main.
    ///
    /// flip: `track_notes` without its past-the-length note → fails at "the late
    /// key".
    #[test]
    fn get_motion_says_the_timelines_tracks_and_clocks() {
        use crate::mcp::tests::screen;
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = screen(&mut engine, &mut docs, 1, "Screen");
        let spinner = screen(&mut engine, &mut docs, 1, "Spinner");
        let mut ok_call = |docs: &mut One, tool: &str, args: Value| {
            let out = call(&mut engine, docs, 1, tool, args);
            ok(&out).clone()
        };
        let kind = mastik_core::verbs::example("NodeKind").unwrap();
        let card = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": s, "kind": kind, "name": "Card" }),
        )["created"][0]
            .clone();
        let dot = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": spinner, "kind": kind, "name": "Dot" }),
        )["created"][0]
            .clone();
        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": s, "timeline": { "length_ms": 1000 } }),
        );
        let key = |docs: &mut One,
                   ok_call: &mut dyn FnMut(&mut One, &str, Value) -> Value,
                   node: &Value,
                   property: &str,
                   keys: Value| {
            ok_call(
                docs,
                "set_track",
                json!({ "node": node, "property": property, "keys": keys }),
            );
        };
        key(
            &mut docs,
            &mut ok_call,
            &card,
            "X",
            json!([
                { "ms": 0, "value": -40 }, { "ms": 400, "value": 0 },
            ]),
        );
        key(
            &mut docs,
            &mut ok_call,
            &card,
            "Opacity",
            json!([
                { "ms": 0, "value": 0 }, { "ms": 400, "value": 1, "ease": "Linear" },
                { "ms": 1200, "value": 1 },
            ]),
        );
        key(
            &mut docs,
            &mut ok_call,
            &dot,
            "Rotation",
            json!([
                { "ms": 0, "value": 0, "ease": "Linear" }, { "ms": 1000, "value": 360 },
            ]),
        );
        ok_call(&mut docs, "make_component", json!({ "nodes": [spinner] }));
        let inst = ok_call(
            &mut docs,
            "create_instance",
            json!({ "main": spinner, "parent": s }),
        )["created"][0]
            .clone();
        ok_call(
            &mut docs,
            "set_instance_motion",
            json!({ "node": inst, "clock": { "delay_ms": 100, "repeat": "Forever" } }),
        );

        let read = ok_call(&mut docs, "get_motion", json!({ "at": [0, 400] }));
        let screen = &read["timelines"][0];
        assert_eq!(screen["name"], "Screen", "{read}");
        assert_eq!(screen["kind"], "screen");
        assert!(
            screen["says"]
                .as_str()
                .unwrap()
                .starts_with("1000 ms, once"),
            "{read}"
        );
        let card_row = &screen["layers"][0];
        assert_eq!(card_row["name"], "Card");
        // The offset is re-zeroed at the design time, 0 ms, as `set_track` settles it.
        assert_eq!(
            card_row["tracks"][0]["says"], "0 px at 0 ms, ease out to 40 px at 400 ms",
            "{read}"
        );
        assert_eq!(
            card_row["tracks"][0]["property"], "X",
            "as set_track takes it"
        );
        assert_eq!(
            card_row["tracks"][1]["says"],
            "0% at 0 ms, ease out to 100% at 400 ms, held until 1200 ms",
            "a stretch where nothing changes is held"
        );
        assert_eq!(screen["at"][0]["layers"][0]["values"]["opacity"], "0%");
        assert_eq!(screen["at"][1]["layers"][0]["values"]["opacity"], "100%");
        assert_eq!(screen["at"][1]["layers"][0]["values"]["x"], "40 px");
        let notes = read["notes"].to_string();
        assert!(
            notes.contains("1200 ms is past the timeline's 1000 ms"),
            "the late key: {notes}"
        );
        let main = &read["timelines"][1];
        assert_eq!(main["name"], "Spinner");
        assert_eq!(main["kind"], "component");
        assert!(
            main["says"].as_str().unwrap().contains("the default"),
            "{read}"
        );
        let instance = &read["instances"][0];
        assert_eq!(instance["main"]["name"], "Spinner", "{read}");
        assert_eq!(instance["on"]["name"], "Screen");
        assert_eq!(
            instance["says"],
            "plays “Spinner” (1000 ms), forever, 100 ms late, after the transition"
        );
        // Narrowed to the screen, the instance playing on it is still named.
        // flip: `motion::read` building `moving` from the narrowed groups → fails here.
        let narrowed = ok_call(&mut docs, "get_motion", json!({ "id": s }));
        assert_eq!(
            narrowed["instances"][0]["main"]["name"], "Spinner",
            "{narrowed}"
        );

        // A moving main with no instance plays nowhere, which the read says.
        let badge = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": s, "kind": kind, "name": "Badge" }),
        )["created"][0]
            .clone();
        ok_call(&mut docs, "make_component", json!({ "nodes": [badge] }));
        key(
            &mut docs,
            &mut ok_call,
            &badge,
            "Opacity",
            json!([
                { "ms": 0, "value": 0 }, { "ms": 300, "value": 1 },
            ]),
        );
        let alone = ok_call(&mut docs, "get_motion", json!({}))["notes"].to_string();
        assert!(
            alone.contains("moves, but a main's timeline plays only through its instances"),
            "plays nowhere: {alone}"
        );

        // Under a view drive the clock is not read, which the read says.
        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": spinner, "timeline": { "drive": { "view": "enter" } } }),
        );
        let viewed = ok_call(&mut docs, "get_motion", json!({}));
        let instance = &viewed["instances"][0];
        assert!(
            instance["says"]
                .as_str()
                .unwrap()
                .contains("through the view: as it enters"),
            "{instance}"
        );
        assert!(
            viewed["notes"].to_string().contains("clock is not read"),
            "the delay does nothing: {}",
            viewed["notes"]
        );

        let only = ok_call(&mut docs, "get_motion", json!({ "id": inst }));
        let names: Vec<&Value> = only["timelines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| &t["name"])
            .collect();
        assert_eq!(names, [&json!("Spinner")], "the instance's main: {only}");

        // Over time again, alternating forever: 1500 ms in is 500 ms on the way back.
        // flip: `on_timeline` returning `ms` as given → fails at "the way back".
        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": spinner, "timeline": {
                "drive": null, "repeat": "Forever", "direction": "Alternate",
            } }),
        );
        let looped = ok_call(
            &mut docs,
            "get_motion",
            json!({ "id": spinner, "at": [1500] }),
        );
        let sample = &looped["timelines"][0]["at"][0];
        assert_eq!(sample["on_timeline_ms"], 500.0, "the way back: {sample}");
        assert_eq!(
            sample["layers"][0]["values"]["rotation"], "180°",
            "{sample}"
        );

        // A key carrying a layer out of the main that clips it is noted.
        // flip: `clipped` answering `None` → fails at "outside the main".
        key(
            &mut docs,
            &mut ok_call,
            &dot,
            "X",
            json!([{ "ms": 0, "value": 0 }, { "ms": 500, "value": 5000 }]),
        );
        let notes = ok_call(&mut docs, "get_motion", json!({}))["notes"].to_string();
        assert!(
            notes.contains("outside “Spinner”"),
            "outside the main: {notes}"
        );
    }

    /// Moving a main's design time leaves an instance following its tracks:
    /// the copy takes the main's settled field and keeps the main's keys, never
    /// an override of them.
    ///
    /// flip: `propagate::owed` settling the follows with `keying::settle` →
    /// fails at "still follows".
    #[test]
    fn a_main_design_time_moved_keeps_its_instances_following() {
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let page = docs.session.doc.first_page().to_wire();
        let mut ok_call = |docs: &mut One, tool: &str, args: Value| {
            let out = call(&mut engine, docs, 1, tool, args);
            ok(&out).clone()
        };
        let kind = json!({ "Artboard": { "size": { "width": 148, "height": 44 } } });
        let main = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": page, "kind": kind, "name": "Wave" }),
        )["created"][0]
            .clone();
        ok_call(&mut docs, "make_component", json!({ "nodes": [main] }));
        let dot = ok_call(
            &mut docs,
            "insert_subtree",
            json!({ "parent": main, "tree": { "name": "Dot",
                    "kind": { "Ellipse": { "size": { "width": 8, "height": 8 } } } } }),
        )["created"][0]
            .clone();
        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": main, "timeline": { "length_ms": 4000, "design_ms": 4000 } }),
        );
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": dot, "property": "Opacity", "keys": [
                { "ms": 0, "value": 1 }, { "ms": 3600, "value": 1 }, { "ms": 4000, "value": 0 },
            ] }),
        );
        ok_call(
            &mut docs,
            "create_instance",
            json!({ "main": main, "parent": page, "x": 400 }),
        );
        ok_call(
            &mut docs,
            "set_timeline",
            json!({ "node": main, "timeline": { "design_ms": 3600 } }),
        );
        let read = ok_call(&mut docs, "get_motion", json!({}));
        let instance = &read["instances"][0];
        assert!(
            instance.get("layers").is_none(),
            "still follows: {instance}"
        );
    }

    /// `get_motion` notes a main's root moving or scaling an instance past a frame
    /// that clips that use, and names the pivot a layer's rotation or scale turns about.
    ///
    /// flip: `read` without its instance pass over `clipped` → fails at "outside
    /// the grid".
    #[test]
    fn get_motion_notes_a_use_clipped_and_names_the_pivot() {
        use crate::mcp::tests::screen;
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = screen(&mut engine, &mut docs, 1, "Screen");
        let page = docs.session.doc.first_page().to_wire();
        let mut ok_call = |docs: &mut One, tool: &str, args: Value| {
            let out = call(&mut engine, docs, 1, tool, args);
            ok(&out).clone()
        };
        let frame = |w: u32, h: u32| json!({ "Artboard": { "size": { "width": w, "height": h } } });
        let grid = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": s, "kind": frame(200, 100), "name": "Grid" }),
        )["created"][0]
            .clone();
        ok_call(
            &mut docs,
            "set_clip",
            json!({ "nodes": [grid], "clip": true }),
        );
        let tile = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": page, "kind": frame(50, 50), "name": "Tile", "x": 600 }),
        )["created"][0]
            .clone();
        ok_call(&mut docs, "make_component", json!({ "nodes": [tile] }));
        ok_call(
            &mut docs,
            "create_instance",
            json!({ "main": tile, "parent": grid, "x": 0, "y": 50 }),
        );
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": tile, "property": "Y", "keys": [
                { "ms": 0, "value": 0 }, { "ms": 400, "value": 40 },
            ] }),
        );
        let notes = ok_call(&mut docs, "get_motion", json!({}))["notes"].to_string();
        assert!(
            notes.contains("outside “Grid”"),
            "outside the grid: {notes}"
        );

        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": tile, "property": "ScaleY", "keys": [
                { "ms": 0, "value": 1 }, { "ms": 400, "value": 0.3 },
            ] }),
        );
        let row = |docs: &mut One, ok_call: &mut dyn FnMut(&mut One, &str, Value) -> Value| {
            let read = ok_call(docs, "get_motion", json!({ "id": tile }));
            read["timelines"][0]["layers"][0]["pivot"].clone()
        };
        assert_eq!(row(&mut docs, &mut ok_call), "its centre");
        ok_call(
            &mut docs,
            "set_pivot",
            json!({ "node": tile, "pivot": { "Normalized": { "x": 0.5, "y": 1 } } }),
        );
        assert_eq!(
            row(&mut docs, &mut ok_call),
            "50% across and 100% down its box"
        );

        // A pulse grows a use flush with the grid's edge past it, about its pivot.
        // flip: `clipped` without its scale growth → fails at "the pulse".
        let pill = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": page, "kind": frame(50, 50), "name": "Pill", "x": 800 }),
        )["created"][0]
            .clone();
        ok_call(&mut docs, "make_component", json!({ "nodes": [pill] }));
        ok_call(
            &mut docs,
            "create_instance",
            json!({ "main": pill, "parent": grid, "x": 150, "y": 0 }),
        );
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": pill, "property": "ScaleX", "keys": [
                { "ms": 0, "value": 1 }, { "ms": 200, "value": 1.2 }, { "ms": 400, "value": 1 },
            ] }),
        );
        let notes = ok_call(&mut docs, "get_motion", json!({}))["notes"].to_string();
        assert!(
            notes.contains("“Pill” moves up to 5 px"),
            "the pulse: {notes}"
        );
    }

    /// `export_svg` of a layer that moves says the SVG is still and how to get
    /// one that plays; a still layer's answer says nothing of motion.
    ///
    /// flip: `export_svg` never adding `motion` → fails at "says it is still".
    #[test]
    fn export_svg_says_when_what_it_drew_moves() {
        use crate::mcp::tests::screen;
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let s = screen(&mut engine, &mut docs, 1, "Screen");
        let still = screen(&mut engine, &mut docs, 1, "Still");
        let mut ok_call = |docs: &mut One, tool: &str, args: Value| {
            let out = call(&mut engine, docs, 1, tool, args);
            ok(&out).clone()
        };
        let card = ok_call(
            &mut docs,
            "create_node",
            json!({ "parent": s, "kind": mastik_core::verbs::example("NodeKind").unwrap(), "name": "Card" }),
        )["created"][0]
            .clone();
        ok_call(
            &mut docs,
            "set_track",
            json!({ "node": card, "property": "Opacity", "keys": [
                { "ms": 0, "value": 0 }, { "ms": 400, "value": 1 },
            ] }),
        );
        let moving = ok_call(&mut docs, "export_svg", json!({ "id": s }));
        assert!(
            moving["motion"]
                .as_str()
                .is_some_and(|m| m.contains("Animated")),
            "says it is still: {}",
            moving["motion"]
        );
        let still = ok_call(&mut docs, "export_svg", json!({ "id": still }));
        assert!(still.get("motion").is_none(), "{}", still["motion"]);
    }
}
