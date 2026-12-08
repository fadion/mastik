//! The MCP's argument readers, shared by every handler: layer ids, a page by
//! its name, a poster by its frame, an `export_png` region and a run of rows.

use crate::session::EditorSession;
use mastik_core::NodeId;
use serde_json::{Value, json};

pub(super) fn node(args: &Value, name: &str) -> Result<Option<NodeId>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => NodeId::from_wire(s)
            .map(Some)
            .ok_or_else(|| format!("`{name}`: `{s}` is not a layer id")),
        Some(other) => Err(format!("`{name}`: expected a layer id, got {other}")),
    }
}

/// [`page_by_name`] for `tool`'s `args`, and for each step of a `batch` or call
/// of a `propose_edit`, its refusal naming the step.
pub(super) fn pages_by_name(s: &EditorSession, tool: &str, args: &mut Value) -> Result<(), String> {
    page_by_name(s, args, false)?;
    let (list, what) = match tool {
        "batch" => ("steps", "step"),
        "propose_edit" => ("calls", "call"),
        _ => return Ok(()),
    };
    let steps = args.get_mut(list).and_then(Value::as_array_mut);
    for (n, step) in steps.into_iter().flatten().enumerate() {
        if let Some(args) = step.get_mut("args") {
            page_by_name(s, args, true).map_err(|why| format!("{what} {}: {why}", n + 1))?;
        }
    }
    Ok(())
}

/// A `page` argument given as a page's name, as an agent reads it in the
/// preamble or a tree, written as that page's id; one no page has, or several
/// do, is refused naming the pages with their ids. An id is left as it is, and
/// so is an `@` name in a batch step or proposal call (`labels`), where it is a
/// label for an earlier step's page; a direct call substitutes no labels.
fn page_by_name(s: &EditorSession, args: &mut Value, labels: bool) -> Result<(), String> {
    let Some(Value::String(name)) = args.get("page") else {
        return Ok(());
    };
    if NodeId::from_wire(name).is_some() || labels && name.starts_with('@') {
        return Ok(());
    }
    let pages: Vec<(NodeId, &str)> = s
        .doc
        .pages()
        .iter()
        .filter_map(|p| s.doc.get(p.id).map(|n| (p.id, n.name())))
        .collect();
    let wanted = name.trim();
    let matching: Vec<NodeId> = pages
        .iter()
        .filter(|(_, n)| n.eq_ignore_ascii_case(wanted))
        .map(|(id, _)| *id)
        .collect();
    if let [one] = matching[..] {
        args["page"] = json!(one.to_wire());
        return Ok(());
    }
    let listed: Vec<String> = pages
        .iter()
        .map(|(id, n)| format!("{n} {}", id.to_wire()))
        .collect();
    let why = match matching.len() {
        0 => "is no page's name or id",
        _ => "names several pages",
    };
    Err(format!(
        "`page`: `{name}` {why}; the pages are {}",
        listed.join(", ")
    ))
}

/// Each picture in `args`, anywhere, that names its poster by `poster_frame`
/// (a frame index, as `get_node`'s `moving.frames` counts them), written as
/// the `poster` in seconds the model keeps: a moment showing that frame.
/// Refused for a still picture or a frame past the last.
pub(super) fn posters_by_frame(
    doc: &mastik_core::Document,
    args: &mut Value,
) -> Result<(), String> {
    let items: Vec<&mut Value> = match args {
        Value::Array(list) => list.iter_mut().collect(),
        Value::Object(map) => map.values_mut().collect(),
        _ => return Ok(()),
    };
    for item in items {
        posters_by_frame(doc, item)?;
    }
    let Some(map) = args.as_object_mut() else {
        return Ok(());
    };
    let Some(frame) = map.remove("poster_frame") else {
        return Ok(());
    };
    let why = |s: &str| format!("`poster_frame`: {s}");
    let n = frame
        .as_u64()
        .ok_or_else(|| why("a frame index, 0 for the first"))? as usize;
    if map.contains_key("poster") {
        return Err(why("give it or `poster` (seconds), not both"));
    }
    let id = map.get("id").and_then(Value::as_str).unwrap_or_default();
    let entry = doc
        .image(&mastik_core::ImageId(id.to_owned()))
        .ok_or_else(|| why("beside the `id` of a picture the document holds"))?;
    let bytes = entry.bytes().ok_or_else(|| why("the picture is linked"))?;
    let (frames, length) = mastik_export::media::clip::timing(bytes, entry.format)
        .ok_or_else(|| why("the picture does not move"))?;
    if n >= frames {
        return Err(why(&format!(
            "the picture has {frames} frames, 0 to {}",
            frames - 1
        )));
    }
    // A video's frames keep the source's own spacing, a GIF's each its own
    // delay: either frame's start shows it.
    let start =
        match entry.format.is_video() {
            true => mastik_export::media::clip::frame_start(bytes, n)
                .unwrap_or(length * n as f64 / frames as f64),
            false => mastik_render::images::decode_frames(bytes, entry.format)
                .map_or(0.0, |m| m.start(n)),
        };
    map.insert("poster".into(), json!(start));
    Ok(())
}

/// A list of layer ids, `None` when absent.
pub(super) fn nodes(args: &Value, name: &str) -> Result<Option<Vec<NodeId>>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|v| {
                v.as_str()
                    .and_then(NodeId::from_wire)
                    .ok_or_else(|| format!("`{name}`: `{v}` is not a layer id"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(other) => Err(format!(
            "`{name}`: expected a list of layer ids, got {other}"
        )),
    }
}

pub(super) fn required(args: &Value, name: &str) -> Result<NodeId, String> {
    node(args, name)?.ok_or_else(|| format!("needs `{name}`"))
}

pub(super) fn index(args: &Value, name: &str) -> Option<u64> {
    args.get(name).and_then(Value::as_u64)
}

/// The page `id` names or sits on; for none, the page the person is on (the
/// first in a document nobody has open).
pub(super) fn page_of(s: &EditorSession, id: Option<NodeId>) -> Result<NodeId, String> {
    match id {
        None => Ok(s.page),
        Some(id) if is_page(s, id) => Ok(id),
        Some(id) => s
            .doc
            .page_of(id)
            .ok_or_else(|| format!("no layer `{}`", id.to_wire())),
    }
}

/// The page an `export_png` `region` is a rectangle of: `id`'s when it names a
/// page, else the person's. A layer's `id` beside a `region` is refused.
pub(super) fn region_page(s: &EditorSession, id: Option<NodeId>) -> Result<NodeId, String> {
    if let Some(id) = id.filter(|id| !is_page(s, *id)) {
        return Err(format!(
            "`{}` is a layer: `region` is a rectangle of a page, so pass the page \
             or no `id`; or export the layer alone without `region`",
            id.to_wire()
        ));
    }
    page_of(s, id)
}

/// `export_png`'s `region`, `[x, y, w, h]` in page coordinates; `None` when
/// absent. One with no area is refused: it has nothing to draw.
pub(super) fn region(args: &Value) -> Result<Option<mastik_core::kurbo::Rect>, String> {
    let Some(v) = args.get("region").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let n: Vec<f64> = v
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    match n[..] {
        [x, y, w, h] if w > 0.0 && h > 0.0 => {
            Ok(Some(mastik_core::kurbo::Rect::new(x, y, x + w, y + h)))
        }
        [_, _, _, _] => Err("`region` needs a width and a height above zero".into()),
        _ => Err("`region` is [x, y, w, h]".into()),
    }
}

/// `run_exports`' `rows`, `{from, count}` from 1, as the rows from index
/// `from - 1` on; `None` when absent. The schema has checked its shape.
pub(super) fn row_range(args: &Value) -> Option<std::ops::Range<usize>> {
    let v = args.get("rows").filter(|v| !v.is_null())?;
    let at = |k: &str| v.get(k).and_then(Value::as_u64).map(|n| n as usize);
    let (from, count) = (at("from")?.max(1), at("count")?);
    Some(from - 1..from - 1 + count)
}

pub(super) fn is_page(s: &EditorSession, id: NodeId) -> bool {
    s.doc.page_ids().any(|p| p == id)
}
