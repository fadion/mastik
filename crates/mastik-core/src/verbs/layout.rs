//! The layout verbs: a frame's flex or grid, a layer's item properties and
//! insets, and layout grids.

use super::*;

/// Answers `set_display`. Taking a layout away keeps every child where it is
/// drawn, as the panel's *Remove layout* does (`build::remove_layout_ops`).
pub(super) fn set_display(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let display = a.model_opt::<Display>("display")?;
    if display.is_none() {
        let ops = a
            .layers(ctx.doc, "nodes")?
            .into_iter()
            .flat_map(|id| crate::build::remove_layout_ops(ctx.doc, ctx.res, id))
            .collect();
        return Ok(Done::ops(ops));
    }
    each(ctx.doc, a, |id| Operation::SetDisplay {
        id,
        display: display.clone(),
    })
}

/// Answers `set_layout_item`.
pub(super) fn set_layout_item(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let item = a.model::<LayoutItem>("item")?;
    // A frame's `Auto` is its stored size, as CSS sizes a replaced element; agents
    // write it meaning hug, which is `FitContent`.
    let auto = |side: &str| {
        a.get("item")
            .and_then(|i| i.get(side))
            .and_then(Value::as_str)
            .is_some_and(|w| w.eq_ignore_ascii_case("auto"))
    };
    let frames = a.nodes("nodes").unwrap_or_default().into_iter().any(|id| {
        ctx.doc
            .get(id)
            .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
    });
    // A patch over each layer's own: `{"shrink": 0}` keeps its hug, its size
    // and its bound limits, which a whole item written in its place would reset.
    let written = written_fields::<LayoutItem>(a.get("item"));
    let given = serde_json::to_value(item).unwrap_or_default();
    let doc = ctx.doc;
    let done = each(doc, a, |id| {
        let own = doc.get(id).map(|n| *n.item()).unwrap_or_default();
        let item = patched(own, &given, &written).unwrap_or(item);
        Operation::SetLayoutItem { id, item }
    })?;
    Ok(match frames && (auto("width") || auto("height")) {
        true => done.saying(FRAME_AUTO.into()),
        false => done,
    })
}

/// The fields of `T` the object `v` writes, a key matched in any case and
/// spelling `settle` puts right; none for anything but an object (or its JSON
/// text).
fn written_fields<T: serde::de::DeserializeOwned>(v: Option<&Value>) -> Vec<&'static str> {
    let parsed;
    let v = match v {
        Some(Value::String(s)) => {
            parsed = serde_json::from_str::<Value>(s.trim()).unwrap_or_default();
            &parsed
        }
        Some(v) => v,
        None => return Vec::new(),
    };
    let Some(map) = v.as_object() else {
        return Vec::new();
    };
    let fields = super::model::struct_fields::<T>().unwrap_or_default();
    fields
        .iter()
        .copied()
        .filter(|f| {
            map.keys()
                .any(|k| super::model::plain(k) == super::model::plain(f))
        })
        .collect()
}

/// `own` with each field of `written` taken from `given`, a serialized model
/// that leaves a default field out, which resets that field.
fn patched<T: serde::Serialize + serde::de::DeserializeOwned>(
    own: T,
    given: &Value,
    written: &[&str],
) -> Option<T> {
    let mut v = serde_json::to_value(own).ok()?;
    let map = v.as_object_mut()?;
    for f in written {
        match given.get(*f) {
            Some(value) => map.insert((*f).to_owned(), value.clone()),
            None => map.remove(*f),
        };
    }
    serde_json::from_value(v).ok()
}

/// What a frame's item written `Auto` is said to mean, by `set_layout_item` and
/// a tree alike.
pub(super) const FRAME_AUTO: &str = "A frame's `Auto` width or height is its stored size, which \
     it keeps; a frame hugs its content by `FitContent`";

/// Answers `set_insets`.
pub(super) fn set_insets(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let insets = a.model::<Insets>("insets")?;
    each(ctx.doc, a, |id| Operation::SetInsets { id, insets })
}

/// Answers `set_layout_grids`.
pub(super) fn set_layout_grids(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let grids = a.model::<Vec<crate::container::grid::LayoutGrid>>("grids")?;
    let mut ops = Vec::new();
    let mut fresh = PastTheEnd::default();
    for id in existing_layers(ctx, a)? {
        let n = node(ctx, id)?;
        if !matches!(n.kind(), NodeKind::Artboard { .. }) {
            return Err(a.invalid("nodes", "a layout grid is a frame's"));
        }
        let own = n.grids().to_vec();
        let grids = rekey_by_position(&own, grids.clone(), &mut fresh, ctx.ids);
        ops.push(Operation::SetLayoutGrids { id, grids });
    }
    Ok(Done::ops(ops))
}
