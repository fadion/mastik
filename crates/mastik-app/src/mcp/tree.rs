//! The MCP's document reads: the whole document, a tree, a layer or subtree,
//! children, the outline, a search, a hit test, bounds, the selection and the view.

use super::args::{index, is_page, node, page_of, required};
use super::revisions::{self, Scope, since, snapshot_of};
use super::{Answer, Connection, NARROWER, reads, within_budget};
use crate::session::EditorSession;
use mastik_core::NodeId;
use serde_json::{Value, json};
use std::collections::HashMap;

/// `get_document` with `brief`: what changed since a revision, in brief.
pub(super) fn get_document_brief(
    conn: &Connection,
    s: &EditorSession,
    args: &Value,
) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let since = index(args, "since").ok_or(
        "`brief` lists what changed since a revision: pass `since`, a `rev` you were given",
    )?;
    let answer = revisions::since_brief(conn, since, s)?;
    within_budget(
        &answer.to_string(),
        "What changed",
        "read the sections `left_out.in` names with `get_outline`",
    )?;
    json(answer)
}

/// `get_document`: the whole snapshot, or what changed `since`.
pub(super) fn get_document(
    conn: &Connection,
    s: &EditorSession,
    args: &Value,
) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let snap = snapshot_of(s);
    if let Some(since) = since(conn, args, s, Scope::Document)? {
        within_budget(&since.to_string(), "What changed", NARROWER)?;
        return json(since);
    }
    let whole = serde_json::to_value(&snap).map_err(|e| e.to_string())?;
    within_budget(&whole.to_string(), "The whole document", NARROWER)?;
    json(whole)
}

/// `get_tree`: a layer's subtree as `insert_subtree` takes it.
pub(super) fn get_tree(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let id = required(args, "id")?;
    if is_page(s, id) {
        return Err(format!(
            "`{}` is a page: `get_outline` names its layers, each a tree",
            id.to_wire()
        ));
    }
    let depth = index(args, "depth").map(|d| d as usize);
    let tree = mastik_core::verbs::tree_to(&s.doc, id, depth)
        .ok_or_else(|| format!("no layer `{}`", id.to_wire()))?;
    let answer = json!({ "tree": tree });
    within_budget(
        &answer.to_string(),
        "This tree",
        "pass a `depth`, then read each layer it cut one `get_tree` at a time",
    )?;
    json(answer)
}

/// `get_node`: a layer's snapshot entry, or its subtree's, or what changed `since`.
pub(super) fn get_node(
    conn: &Connection,
    s: &EditorSession,
    args: &Value,
) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let id = required(args, "id")?;
    if s.doc.get(id).is_none() {
        return Err(format!("no layer `{}`", id.to_wire()));
    }
    let id = id.to_wire();
    let snap = snapshot_of(s);
    let subtree = args.get("subtree").and_then(Value::as_bool) == Some(true);
    let scope = match subtree {
        true => Scope::Subtree(&id),
        false => Scope::Node(&id),
    };
    if let Some(since) = since(conn, args, s, scope)? {
        within_budget(&since.to_string(), "What changed", NARROWER)?;
        return json(since);
    }
    let by_id: HashMap<&str, &mastik_export::snapshot::NodeSnapshot> =
        snap.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let root = by_id
        .get(id.as_str())
        .ok_or_else(|| format!("no layer `{id}`"))?;
    let mut nodes = vec![*root];
    if subtree {
        let mut i = 0;
        while i < nodes.len() {
            for c in &nodes[i].children {
                if let Some(n) = by_id.get(c.as_str()) {
                    nodes.push(n);
                }
            }
            i += 1;
        }
    }
    let mut answer = json!({ "nodes": nodes });
    // Where `set`'s `at` puts it back: the layer asked for alone, since a whole
    // subtree's would cost more than it says.
    if !snap.pages.iter().any(|p| p.id == id)
        && let Some(asked) = NodeId::from_wire(&id)
    {
        answer["nodes"][0]["at"] = reads::placed_at(s, asked);
    }
    // A page's flows and prototype settings are its page entry's, read
    // with its root as `set` writes them.
    if let Some(p) = snap.pages.iter().find(|p| p.id == id)
        && let Some(root) = answer["nodes"].get_mut(0).and_then(Value::as_object_mut)
    {
        for (k, v) in [("flows", &p.flows), ("play", &p.play)] {
            if let Some(v) = v {
                root.insert(k.into(), v.clone());
            }
        }
    }
    // Below the root, a layer's page and frame are the root's or the
    // root itself: written once, on the root.
    if let Some(Value::Array(list)) = answer.get_mut("nodes")
        && let Some((root, below)) = list.split_first_mut()
    {
        let frame = root.get("artboard").cloned();
        for n in below.iter_mut().filter_map(Value::as_object_mut) {
            n.remove("page");
            if n.get("artboard") == frame.as_ref() || n.get("artboard") == root.get("id") {
                n.remove("artboard");
            }
        }
    }
    within_budget(&answer.to_string(), "This subtree", NARROWER)?;
    json(answer)
}

/// `list_children`: a layer's children, or the pages, each with its kind.
pub(super) fn list_children(
    conn: &Connection,
    s: &EditorSession,
    args: &Value,
) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let id = node(args, "id")?;
    if let Some(id) = id
        && s.doc.get(id).is_none()
    {
        return Err(format!("no layer `{}`", id.to_wire()));
    }
    let snap = snapshot_of(s);
    let wire = id.map(NodeId::to_wire);
    // Answered in its own rows: whole when any of them, or the parent's
    // order of them, moved.
    let moved = match since(conn, args, s, Scope::Children(wire.as_deref()))? {
        Some(v) if v.get("unchanged").is_some() => return json(v),
        Some(v) => v.get("since").cloned(),
        None => None,
    };
    let rows = |children: Vec<Value>| match &moved {
        Some(since) => json!({ "since": since, "children": children }),
        None => json!({ "children": children }),
    };
    let Some(id) = wire else {
        let pages: Vec<Value> = snap
            .pages
            .iter()
            .map(|p| json!({ "id": p.id, "name": p.name, "kind": "page" }))
            .collect();
        return json(rows(pages));
    };
    let by_id: HashMap<&str, &mastik_export::snapshot::NodeSnapshot> =
        snap.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let parent = by_id
        .get(id.as_str())
        .ok_or_else(|| format!("no layer `{id}`"))?;
    let children: Vec<Value> = parent
        .children
        .iter()
        .filter_map(|c| by_id.get(c.as_str()))
        .map(|n| json!({ "id": n.id, "name": n.name, "kind": n.kind }))
        .collect();
    json(rows(children))
}

/// `get_outline`, within the answer budget.
pub(super) fn get_outline(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let answer = outline_of(s, args)?;
    within_budget(
        &answer.to_string(),
        "This outline",
        "pass a smaller `depth` or `limit`, or outline one layer with `id`",
    )?;
    json(answer)
}

/// `find_nodes`: the layers whose name or text holds `query`, each with its
/// path of names, its box and whether it is selected.
pub(super) fn find_nodes(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or("needs `query`")?
        .to_lowercase();
    let page = node(args, "page")?.map(NodeId::to_wire);
    let limit = index(args, "limit").unwrap_or(50) as usize;
    let snap = snapshot_of(s);
    let by_id: HashMap<&str, &mastik_export::snapshot::NodeSnapshot> =
        snap.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut found = Vec::new();
    let mut more = false;
    for n in &snap.nodes {
        if page.as_ref().is_some_and(|p| *p != n.page) || n.id == n.page {
            continue;
        }
        let text = match &n.geometry {
            mastik_export::snapshot::Geometry::Text { content, .. } => content.as_str(),
            _ => "",
        };
        if !(n.name.to_lowercase().contains(&query) || text.to_lowercase().contains(&query)) {
            continue;
        }
        if found.len() == limit {
            more = true;
            break;
        }
        let mut path = Vec::new();
        let mut up = n.parent.as_deref();
        while let Some(p) = up.and_then(|p| by_id.get(p)) {
            path.push(p.name.clone());
            up = p.parent.as_deref();
        }
        path.reverse();
        let mut entry = json!({ "id": n.id, "name": n.name, "kind": n.kind, "path": path });
        if let Some(id) = NodeId::from_wire(&n.id) {
            entry["box"] = reads::bounds_box(s, id);
            entry["at"] = reads::placed_at(s, id);
            if s.selection
                .ids()
                .iter()
                .any(|sel| reads::within(&s.doc, *sel, id))
            {
                entry["selected"] = json!(true);
            }
        }
        found.push(entry);
    }
    json(json!({ "nodes": found, "more": more }))
}

/// `hit_test`: the layers under a point of a page, topmost first.
pub(super) fn hit_test(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let x = args.get("x").and_then(Value::as_f64).ok_or("needs `x`")?;
    let y = args.get("y").and_then(Value::as_f64).ok_or("needs `y`")?;
    let page = page_of(s, node(args, "page")?)?;
    let hits = mastik_core::query::hit_test(&s.resolved, &s.doc, page, (x, y).into(), 0.0);
    json(json!({ "ids": hits.iter().map(|h| h.to_wire()).collect::<Vec<_>>() }))
}

/// `get_bounds`: a layer's world bounds, and its place in the frame round it.
pub(super) fn get_bounds(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let id = required(args, "id")?;
    let r = s
        .resolved
        .world_bounds(id)
        .ok_or_else(|| format!("`{}` has no bounds", id.to_wire()))?;
    json(json!({
        "bounds": [r.x0, r.y0, r.width(), r.height()],
        "at": reads::placed_at(s, id),
    }))
}

/// `get_selection`: the person's selection.
pub(super) fn get_selection(s: &EditorSession) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    json(json!({
        "ids": s.selection.ids().iter().map(|i| i.to_wire()).collect::<Vec<_>>()
    }))
}

/// `set_selection`: select layers of the page the person is on.
pub(super) fn set_selection(s: &mut EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let ids = args
        .get("ids")
        .and_then(Value::as_array)
        .ok_or("needs `ids`")?
        .iter()
        .map(|v| {
            v.as_str()
                .and_then(NodeId::from_wire)
                .filter(|id| s.doc.get(*id).is_some())
                .ok_or_else(|| format!("`{v}` is no layer"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // As a person can select: layers of the page shown, never the page
    // itself or a kit's vendored component. The page is not switched,
    // which would move the person's view.
    if let Some(id) = ids
        .iter()
        .find(|id| **id == s.page || s.doc.page_of(**id) != Some(s.page))
    {
        return Err(format!(
            "`{}` is not a layer of the page the person is on (`{}`); a selection \
             never spans pages",
            id.to_wire(),
            s.page.to_wire()
        ));
    }
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<NodeId> = ids.into_iter().filter(|id| seen.insert(*id)).collect();
    s.selection.set(ids);
    json(json!({}))
}

/// `get_outline`'s answer: the layers below `id`, else the current page, to
/// `depth` levels (2) and `limit` rows (200).
pub(super) fn outline_of(s: &EditorSession, args: &Value) -> Result<Value, String> {
    let root = match node(args, "id")? {
        Some(id) if s.doc.get(id).is_none() => {
            return Err(format!("no layer `{}`", id.to_wire()));
        }
        Some(id) => id,
        None => s.page,
    };
    let depth = index(args, "depth").unwrap_or(2);
    let limit = index(args, "limit").unwrap_or(200) as usize;
    Ok(reads::outline(s, root, depth, limit))
}

/// What the person sees of the document: the page they are on, the camera's
/// centre and zoom, and, while it is the tab in front (`canvas`), the world
/// rectangle the canvas shows.
pub(super) fn view(s: &EditorSession, canvas: Option<(u32, u32)>) -> Value {
    let name = s.doc.get(s.page).map(|p| p.name().to_owned());
    let c = s.camera;
    let mut answer = json!({
        "page": { "id": s.page.to_wire(), "name": name },
        "center": [c.center.x, c.center.y],
        "zoom": c.zoom,
        "in_front": canvas.is_some(),
    });
    if let Some(px) = canvas {
        let r = c.viewport(px).view;
        answer["visible"] = json!([r.x0, r.y0, r.width(), r.height()]);
    }
    answer
}
