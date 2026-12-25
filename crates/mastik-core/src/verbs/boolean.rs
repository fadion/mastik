//! The verbs that remake shapes as other shapes: booleans, flattening and
//! outlines, divide, blends, brushes along a path, warps and joins.

use super::*;

/// The *Apply brush* card's options from `apply_brush`'s and `set_brush`'s
/// parameters, each held to the card's range.
pub(super) fn brush_mode(a: &Args<'_>) -> Result<crate::apply_brush::Mode, VerbError> {
    use crate::apply_brush::{Art, Mode, Scatter, Stretch, Turn};
    let ranged = |name: &'static str, default: f64, lo: f64, hi: f64, says: &'static str| {
        let v = a.number(name).unwrap_or(default);
        match v.is_finite() && (lo..=hi).contains(&v) {
            true => Ok(v),
            false => Err(a.invalid(name, says)),
        }
    };
    Ok(match a.choice("mode").unwrap_or("art") {
        "scatter" => Mode::Scatter(Scatter {
            spacing: ranged("spacing", 1.2, 0.1, 10.0, "expected 0.1 to 10")?,
            size: ranged("size", 0.8, 0.01, 10.0, "expected 0.01 to 10")?,
            size_varies: ranged("size_varies", 0.3, 0.0, 1.0, "expected 0 to 1")?,
            scatter: ranged("scatter", 0.2, 0.0, 5.0, "expected 0 to 5")?,
            turn: match a.choice("turn") {
                Some("fixed") => Turn::Fixed,
                _ => Turn::Along,
            },
            seed: u32::try_from(a.index("seed").unwrap_or(1))
                .map_err(|_| a.invalid("seed", "expected 0 to 4294967295"))?,
        }),
        _ => Mode::Art(Art {
            width: ranged("width", 1.0, 0.01, 10.0, "expected 0.01 to 10")?,
            stretch: match a.choice("stretch") {
                Some("middle") => Stretch::Middle,
                _ => Stretch::Whole,
            },
            flip: a.bool("flip").unwrap_or(false),
        }),
    })
}

/// A live brush link as `get_node` reports it and `set_brush` takes it: the
/// brush as `of`, then `mode` and the mode's options, and `visible` only when
/// the brush is hidden.
pub fn brush_value(link: &crate::live_brush::BrushLink) -> Value {
    let mut map = match serde_json::to_value(link.mode) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    if let Some(kind) = map.remove("kind") {
        map.insert("mode".into(), kind);
    }
    map.insert("of".into(), Value::from(link.of.to_wire()));
    if !link.visible {
        map.insert("visible".into(), Value::Bool(false));
    }
    Value::Object(map)
}

/// Answers `boolean`.
pub(super) fn boolean(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let op = match a.choice("op") {
        Some("subtract") => BoolOp::Subtract,
        Some("intersect") => BoolOp::Intersect,
        Some("exclude") => BoolOp::Exclude,
        _ => BoolOp::Union,
    };
    let nodes = combinable(ctx, a)?;
    if nodes.iter().all(|n| *n == nodes[0]) {
        return Err(a.invalid("nodes", "a boolean combines two or more layers"));
    }
    let (tx, id) = build::boolean(ctx.doc, ctx.res, ctx.ids, &nodes, op, None)?;
    Ok(Done::made(tx, vec![id]))
}

/// Answers `flatten`.
pub(super) fn flatten(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = build::outermost(ctx.doc, &a.nodes("nodes")?);
    match nodes.as_slice() {
        [one]
            if !build::is_mirrored_path(ctx.doc, *one)
                && !matches!(node(ctx, *one)?.kind(), NodeKind::Boolean { .. }) =>
        {
            return Err(a.invalid(
                "nodes",
                format!(
                    "`{}` alone has nothing to flatten: name a boolean, a mirrored path, or \
                     several shapes to unite",
                    one.to_wire()
                ),
            ));
        }
        [_, _, ..] => {
            combinable(ctx, a)?;
        }
        _ => {}
    }
    let (tx, id) = build::flatten(ctx.doc, ctx.res, ctx.ids, &nodes)?;
    Ok(Done::made(tx, vec![id]))
}

/// Answers `outline_shape`.
pub(super) fn outline_shape(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    if !ctx
        .doc
        .get(id)
        .is_some_and(|n| build::can_outline(n.kind()))
    {
        return Err(a.invalid(
            "node",
            format!(
                "`{}` has no outline to trace: a shape, or a path with rounded corners, does",
                id.to_wire()
            ),
        ));
    }
    let (tx, id) = build::outline(ctx.doc, ctx.res, ctx.ids, id)?;
    Ok(Done::made(tx, vec![id]))
}

/// Answers `outline_stroke`.
pub(super) fn outline_stroke(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    if !build::can_outline_stroke(ctx.doc, id) {
        return Err(VerbError::Nothing("this layer has no stroke to outline"));
    }
    let (tx, made) = build::outline_stroke(ctx.doc, ctx.res, ctx.ids, id)?;
    Ok(Done::made(tx, vec![made]))
}

/// Answers `outline_text`.
pub(super) fn outline_text(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let kind = node(ctx, id)?.kind();
    if !matches!(kind, NodeKind::Text { .. }) {
        return Err(a.invalid(
            "node",
            format!(
                "`{}` is a {}, not a text",
                id.to_wire(),
                kind.default_name().to_lowercase()
            ),
        ));
    }
    let (tx, id) = build::outline_text(ctx.doc, ctx.res, ctx.ids, id)?;
    Ok(Done::made(tx, vec![id]))
}

/// Answers `divide`.
pub(super) fn divide(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::shape_builder::{self, Refusal};
    let nodes = a.layers(ctx.doc, "nodes")?;
    let arr = shape_builder::arrange(ctx.doc, ctx.res, &nodes).map_err(|r| match r {
        Refusal::Abandoned => VerbError::Nothing("the shapes could not be cut"),
        Refusal::TooFew | Refusal::NoOverlap => {
            VerbError::Nothing("divide needs overlapping shapes, or a shape and a line across it")
        }
    })?;
    let (tx, group) = shape_builder::divide(ctx.doc, ctx.res, ctx.ids, &nodes, &arr)?;
    Ok(Done::made(tx, vec![group]))
}

/// Answers `blend_shapes`.
pub(super) fn blend_shapes(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let steps = a.index("steps").unwrap_or(5);
    if !(1..=crate::blend::MAX_STEPS).contains(&steps) {
        return Err(a.invalid("steps", "expected 1 to 200"));
    }
    let nodes = a.layers(ctx.doc, "nodes")?;
    let spine = match a.get("spine") {
        Some(_) => Some(a.layer(ctx.doc, "spine")?),
        None => crate::blend::spine_in(ctx.doc, &nodes),
    };
    let blend = crate::blend::Blend {
        steps,
        paint: a.bool("paint").unwrap_or(true),
        reverse: a.bool("reverse").unwrap_or(false),
        spine,
        turn: a.bool("turn").unwrap_or(false),
        ..crate::blend::Blend::DEFAULT
    };
    let (tx, group) = crate::blend::blend(ctx.doc, ctx.res, ctx.ids, &nodes, blend)
        .map_err(|r| VerbError::Nothing(r.says()))?;
    Ok(Done::made(tx, vec![group]))
}

/// Answers `apply_brush`.
pub(super) fn apply_brush(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::apply_brush::{self as ab, ApplyBrush};
    let mode = brush_mode(a)?;
    let how = ApplyBrush {
        path: a.layer(ctx.doc, "path")?,
        brush: a.layer(ctx.doc, "brush")?,
        mode,
        keep_path: a.bool("keep_path").unwrap_or(false),
    };
    if !a.bool("bake").unwrap_or(false) {
        if let Some(r) = crate::live_brush::refusal(ctx.doc, ctx.res, how.path, how.brush) {
            return Err(VerbError::Nothing(r.says()));
        }
        let link = crate::live_brush::BrushLink::new(how.brush, how.mode);
        return Ok(Done::edit(Transaction(vec![Operation::SetBrush {
            id: how.path,
            brush: Some(link),
        }])));
    }
    let (tx, group) =
        ab::apply(ctx.doc, ctx.res, ctx.ids, &how).map_err(|r| VerbError::Nothing(r.says()))?;
    Ok(Done::made(tx, vec![group]))
}

/// Answers `bake_brush`.
pub(super) fn bake_brush(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mut ops = Vec::new();
    let mut made = Vec::new();
    let mut nodes = a.nodes("nodes")?;
    // A layer named twice would be baked twice, deleting it twice.
    let mut seen = rustc_hash::FxHashSet::default();
    nodes.retain(|id| seen.insert(*id));
    for id in nodes {
        if ctx.doc.get(id).and_then(|n| n.brush()).is_none() {
            return Err(a.invalid("nodes", "a layer has no live brush"));
        }
        let (baked, group) = crate::live_brush::bake(ctx.doc, ctx.res, ctx.ids, id)
            .ok_or_else(|| a.invalid("nodes", "a layer has no live brush"))?;
        ops.extend(baked);
        made.extend(group);
    }
    Ok(Done::made(Transaction(ops), made))
}

/// Answers `set_brush`.
pub(super) fn set_brush(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let Some(_) = a.get("brush") else {
        return Ok(Done::edit(Transaction(vec![Operation::SetBrush {
            id,
            brush: None,
        }])));
    };
    let brush = a.layer(ctx.doc, "brush")?;
    // Relinking a layer to the brush it has is no new link to check.
    let kept = node(ctx, id)?.brush().is_some_and(|l| l.of == brush);
    if !kept && let Some(r) = crate::live_brush::refusal(ctx.doc, ctx.res, id, brush) {
        return Err(VerbError::Nothing(r.says()));
    }
    let link = crate::live_brush::BrushLink {
        of: brush,
        mode: brush_mode(a)?,
        visible: a.bool("visible").unwrap_or(true),
    };
    Ok(Done::edit(Transaction(vec![Operation::SetBrush {
        id,
        brush: Some(link),
    }])))
}

/// Answers `remove_brush`.
pub(super) fn remove_brush(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mut ops = Vec::new();
    for id in a.nodes("nodes")? {
        if ctx.doc.get(id).and_then(|n| n.brush()).is_none() {
            return Err(a.invalid("nodes", "a layer has no live brush"));
        }
        ops.push(Operation::SetBrush { id, brush: None });
    }
    Ok(Done::edit(Transaction(ops)))
}

/// Answers `warp`.
pub(super) fn warp(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::warp::{Envelope, Preset, Warp};
    let nodes = a.layers(ctx.doc, "nodes")?;
    let bounds = crate::warp::subjects(ctx.doc, &nodes)
        .and_then(|_| {
            crate::warp::bounds(ctx.doc, ctx.res, &nodes).ok_or(crate::warp::Refusal::Nothing)
        })
        .map_err(|r| VerbError::Nothing(r.says()))?;
    let envelope = match (a.choice("preset"), a.get("corners")) {
        (Some(_), Some(_)) => {
            return Err(a.invalid("corners", "give `preset` or `corners`, not both"));
        }
        (None, None) => {
            return Err(a.invalid("preset", "give `preset` and `bend`, or `corners`"));
        }
        (None, Some(_)) => {
            let quad: [[f64; 2]; 4] = a.model("corners")?;
            if quad.iter().flatten().any(|n| !n.is_finite()) {
                return Err(a.invalid("corners", "each corner is two numbers"));
            }
            Envelope::Free(quad.map(|[x, y]| kurbo::Point::new(x, y)))
        }
        (Some(word), None) => {
            let bend = a.number("bend").unwrap_or(0.5);
            if !(-1.0..=1.0).contains(&bend) {
                return Err(a.invalid("bend", "expected -1 to 1"));
            }
            Envelope::Preset {
                preset: match word {
                    "arc" => Preset::Arc,
                    "flag" => Preset::Flag,
                    "bulge" => Preset::Bulge,
                    "wave" => Preset::Wave,
                    "rise" => Preset::Rise,
                    "squeeze" => Preset::Squeeze,
                    "fisheye" => Preset::Fisheye,
                    _ => Preset::Twist,
                },
                bend,
                vertical: a.bool("vertical").unwrap_or(false),
            }
        }
    };
    let warp = Warp { bounds, envelope };
    if warp.folds() {
        return Err(VerbError::Nothing(
            "The envelope turns over itself: bend it less, or keep the corners in their turn",
        ));
    }
    if warp.is_identity() {
        return Err(VerbError::Nothing("The envelope moves nothing"));
    }
    let (tx, _) = crate::warp::warp(ctx.doc, ctx.res, ctx.ids, &nodes, &warp)
        .map_err(|r| VerbError::Nothing(r.says()))?;
    // The paths standing in for the layers that were not paths.
    let replaced =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::CreateNode { id, .. } => Some(*id),
                Operation::InsertSubtree { nodes, .. } => nodes.first().map(|n| n.id()),
                _ => None,
            })
            .collect();
    Ok(Done::made(tx, replaced))
}

/// Answers `join_paths`.
pub(super) fn join_paths(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (keep, other) = (a.node("node")?, a.node("other")?);
    if keep == other {
        return Err(a.invalid("other", "a path cannot join itself"));
    }
    crate::edit::join_paths(ctx.doc, ctx.res, keep, other)
        .map(Done::edit)
        .map_err(VerbError::Nothing)
}
