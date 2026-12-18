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
    let done = each(ctx.doc, a, |id| Operation::SetLayoutItem { id, item })?;
    Ok(match frames && (auto("width") || auto("height")) {
        true => done.saying(FRAME_AUTO.into()),
        false => done,
    })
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
