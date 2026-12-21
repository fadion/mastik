//! The layer verbs: placement and geometry, and a layer's own state — its name,
//! eye, lock, opacity, blend, clip, mask, element, link, note and description.

use super::*;

/// `set_point`: one anchor of a path edited as the inspector's point fields edit
/// it, read and written in the layer's own space. A coordinate left out keeps
/// its value, a handle is placed after the point moves, and one handle given
/// mirrors the other only on a smooth point. The whole path is written back
/// through `edit::rewrite_points`, which keeps a mirrored path symmetric.
pub(super) fn set_point(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::edit::Side;
    const EDITS: [&str; 7] = ["x", "y", "in_x", "in_y", "out_x", "out_y", "radius"];
    let id = a.layer(ctx.doc, "node")?;
    node(ctx, id)?;
    let (world, base) = crate::edit::path_subpaths(ctx.doc, ctx.res, id)
        .ok_or_else(|| a.invalid("node", "not a path"))?;
    let sub = a.index("subpath").unwrap_or(0);
    let count = base
        .get(sub)
        .ok_or_else(|| a.invalid("subpath", format!("the path has {} subpaths", base.len())))?
        .anchors
        .len();
    let at = a.index("point").unwrap_or(0);
    if at >= count {
        return Err(a.invalid("point", format!("subpath {sub} has {count} points")));
    }
    if EDITS.iter().all(|p| a.number(p).is_none()) {
        return Err(VerbError::Nothing(
            "Give the point a place, a handle or a radius",
        ));
    }
    let radius = a.number("radius");
    if radius.is_some_and(|r| r < 0.0) {
        return Err(a.invalid("radius", "a radius is not negative"));
    }
    if !crate::limits::affine_is_invertible(world) {
        return Err(a.invalid(
            "node",
            "the path is drawn flattened to a line, so its points cannot be placed",
        ));
    }
    let to_local = world.inverse();
    // Absent coordinates fall back to `now`, in the layer's space.
    let place = |x: &'static str, y: &'static str, now: kurbo::Point| {
        let now = to_local * now;
        (a.number(x).is_some() || a.number(y).is_some()).then(|| {
            world * kurbo::Point::new(a.number(x).unwrap_or(now.x), a.number(y).unwrap_or(now.y))
        })
    };
    let mut subpaths = base.clone();
    let an = &mut subpaths[sub].anchors[at];
    if let Some(p) = place("x", "y", an.at) {
        an.at = p;
    }
    let smooth = an.is_smooth();
    let aim_in = place("in_x", "in_y", an.arriving());
    let aim_out = place("out_x", "out_y", an.leaving());
    match (aim_in, aim_out) {
        (Some(i), Some(o)) => {
            an.back = i - an.at;
            an.out = o - an.at;
        }
        (Some(i), None) => an.pull_side(Side::Back, i, !smooth),
        (None, Some(o)) => an.pull_side(Side::Out, o, !smooth),
        (None, None) => {}
    }
    if let Some(r) = radius {
        an.radius = r;
    }
    Ok(Done::edit(crate::edit::rewrite_points(
        ctx.doc, ctx.res, id, world, &base, subpaths,
    )))
}

/// Whether `patch` writes the drawn outline of the rounded path `id` back as its
/// points, which would bake each fillet into curves and round it again.
///
/// The snapshot's `svg` is that outline, so it is the likely mistake. A patch is
/// caught by any one point the outline has only because a corner is rounded, so
/// the outline written back with an edit is caught too. Four decimal places is the
/// snapshot's precision; the tolerance sits above it.
fn bakes_rounding(ctx: &Ctx<'_>, id: NodeId, patch: &GeometryPatch) -> bool {
    const NEAR: f64 = 1e-3;
    let GeometryPatch::Path { path: written, .. } = patch else {
        return false;
    };
    let Some(
        kind @ NodeKind::Path {
            path, corner_radii, ..
        },
    ) = ctx.res.used_kind(ctx.doc, id)
    else {
        return false;
    };
    if corner_radii.iter().all(|r| *r <= 0.0) {
        return false;
    }
    let points = |p: &kurbo::BezPath, radii: &[f64]| -> Vec<kurbo::Point> {
        crate::edit::pen_anchors(p, radii)
            .iter()
            .flat_map(|s| s.anchors.iter().map(|a| a.at))
            .collect()
    };
    let near =
        |list: &[kurbo::Point], p: kurbo::Point| list.iter().any(|q| (*q - p).hypot() < NEAR);
    let anchors = points(path, corner_radii);
    let drawn = crate::geometry::local_path(kind).unwrap_or_default();
    let fillets: Vec<kurbo::Point> = points(&drawn, &[])
        .into_iter()
        .filter(|p| !near(&anchors, *p))
        .collect();
    points(written, &[]).into_iter().any(|p| near(&fillets, p))
}

/// A path patch written without `corner_radii` keeps the rounded path's radii
/// while the outline has as many points, and is refused naming them when it does
/// not: the short forms read radii left out as none, which would clear them.
fn keep_radii(
    ctx: &Ctx<'_>,
    a: &Args<'_>,
    id: NodeId,
    patch: &mut GeometryPatch,
) -> Result<(), VerbError> {
    let GeometryPatch::Path {
        path: written,
        corner_radii,
        ..
    } = patch
    else {
        return Ok(());
    };
    let named = match a.get("geometry") {
        Some(Value::Object(g)) => g
            .get("Path")
            .and_then(Value::as_object)
            .is_some_and(|p| p.contains_key("corner_radii")),
        Some(Value::String(s)) => s.contains("corner_radii"),
        _ => false,
    };
    let Some(NodeKind::Path {
        path,
        corner_radii: own,
        ..
    }) = ctx.doc.get(id).map(|n| n.kind())
    else {
        return Ok(());
    };
    if named || own.iter().all(|r| *r <= 0.0) {
        return Ok(());
    }
    let count = |p: &kurbo::BezPath| -> usize {
        crate::edit::pen_anchors(p, &[])
            .iter()
            .map(|s| s.anchors.len())
            .sum()
    };
    if count(written) != count(path) {
        return Err(a.invalid(
            "geometry",
            "the path's corners are rounded and the outline has another number of points; give `corner_radii`, one per point, to say which keep their rounding",
        ));
    }
    *corner_radii = own.clone();
    Ok(())
}

/// Why layer `id`'s element and link are not its own to set, as the identity
/// card's Element row dims: a layer inside an instance takes its main's, and a
/// shape takes none.
fn element_refusal(ctx: &Ctx<'_>, a: &Args<'_>, id: NodeId) -> Result<(), VerbError> {
    let n = node(ctx, id)?;
    let main = n
        .link()
        .and_then(|_| crate::component::instance_root(ctx.doc, id))
        .and_then(|r| crate::component::main_of(ctx.doc, r))
        .and_then(|m| ctx.doc.get(m));
    if let Some(m) = main {
        let why = format!("set on the main component, “{}”", m.name());
        return Err(a.invalid("node", why));
    }
    match crate::element::kind_refusal(n.kind()) {
        Some(why) => Err(a.invalid("node", why)),
        None => Ok(()),
    }
}

/// Answers `set_transform`.
pub(super) fn set_transform(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let transform: Affine = a.model("transform")?;
    // Its turn and scale land; a move of a laid-out layer would not.
    let was = node(ctx, id)?.transform().translation();
    if transform.translation() != was
        && let Some(why) = build::laid_out_refusal(ctx.doc, id)
    {
        return Err(a.invalid("transform", why));
    }
    Ok(Done::ops(vec![Operation::SetTransform { id, transform }]))
}

/// Answers `set_pivot`.
pub(super) fn set_pivot(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    Ok(Done::ops(vec![Operation::SetPivot {
        id: a.layer(ctx.doc, "node")?,
        pivot: a.model_opt::<Pivot>("pivot")?,
    }]))
}

/// Answers `set_geometry`.
pub(super) fn set_geometry(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.node("node")?;
    let mut geometry = a.model::<GeometryPatch>("geometry")?;
    let negative = match &geometry {
        GeometryPatch::TextSizing(TextSizing::AutoHeight(w)) => *w < 0.0,
        GeometryPatch::TextSizing(TextSizing::Fixed(s)) | GeometryPatch::Size(s) => {
            s.width < 0.0 || s.height < 0.0
        }
        _ => false,
    };
    if negative {
        return Err(a.invalid("geometry", "a size is not negative"));
    }
    keep_radii(ctx, a, id, &mut geometry)?;
    let kind = node(ctx, id)?.kind();
    if matches!(
        crate::document::apply_geometry_patch(&mut kind.clone(), &geometry),
        Err(OpError::WrongKindForOp)
    ) {
        let given = serde_json::to_value(&geometry)
            .ok()
            .and_then(|v| v.as_object().and_then(|o| o.keys().next().cloned()))
            .unwrap_or_default();
        return Err(a.invalid(
            "geometry",
            format!(
                "`{}` is a {}, which takes no `{given}`",
                id.to_wire(),
                kind.default_name().to_lowercase()
            ),
        ));
    }
    if bakes_rounding(ctx, id, &geometry) {
        return Err(a.invalid(
            "geometry",
            "this is the path as drawn, its rounded corners expanded; write the points the snapshot's `subpaths` lists, or move one with `set_point`",
        ));
    }
    Ok(Done::ops(vec![Operation::SetGeometry { id, geometry }]))
}

/// Answers `set_size`.
pub(super) fn set_size(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.node("node")?;
    node(ctx, id)?;
    let want = kurbo::Size::new(
        a.number("width").unwrap_or(0.0),
        a.number("height").unwrap_or(0.0),
    );
    if want.width < 0.0 || want.height < 0.0 {
        return Err(a.invalid("width", "a size is not negative"));
    }
    Ok(Done::edit(crate::edit::resize_to(
        ctx.doc, ctx.res, id, want,
    )))
}

/// Answers `pixel_fit`.
pub(super) fn pixel_fit(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (tx, _) = crate::pixel_fit::fit(ctx.doc, ctx.res, &a.nodes("nodes")?);
    Ok(Done::edit(tx))
}

/// Answers `set_name`.
pub(super) fn set_name(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.node("node")?;
    let name = a.text("name").unwrap_or_default();
    let name = match ctx.doc.is_page(id) {
        true => page_name(a, name)?,
        false => name,
    };
    Ok(Done::ops(vec![Operation::SetName {
        id,
        name: name.to_owned(),
    }]))
}

/// Answers `set_visible`.
pub(super) fn set_visible(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let visible = a.bool("visible").unwrap_or(true);
    each(ctx.doc, a, |id| Operation::SetVisible { id, visible })
}

/// Answers `set_locked`.
pub(super) fn set_locked(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let locked = a.bool("locked").unwrap_or(false);
    each(ctx.doc, a, |id| Operation::SetLocked { id, locked })
}

/// Answers `set_opacity`.
pub(super) fn set_opacity(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let opacity = a.number("opacity").unwrap_or(1.0) as f32;
    if !crate::limits::valid_opacity(opacity) {
        return Err(a.invalid("opacity", "expected 0 to 1"));
    }
    each(ctx.doc, a, |id| Operation::SetOpacity { id, opacity })
}

/// Answers `set_blend`.
pub(super) fn set_blend(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let blend = blend_of(a.choice("blend").unwrap_or("Normal"));
    Ok(Done::edit(build::set_blend_all(
        ctx.doc,
        &a.layers(ctx.doc, "nodes")?,
        blend,
    )))
}

/// Answers `set_clip`.
pub(super) fn set_clip(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let clip = a.bool("clip").unwrap_or(true);
    each(ctx.doc, a, |id| Operation::SetClip { id, clip })
}

/// Answers `set_mask`.
pub(super) fn set_mask(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mask = a.bool("mask").unwrap_or(true);
    let inverted = a.bool("inverted");
    if inverted.is_some() && !mask {
        return Err(a.invalid("inverted", "only a mask is inverted"));
    }
    let mode = match a.choice("mode") {
        Some(_) if !mask => return Err(a.invalid("mode", "only a mask has a mode")),
        Some(word) => Some(
            MASK_MODES
                .iter()
                .position(|w| *w == word)
                .map_or(crate::node::MaskMode::Shape, |i| {
                    crate::node::MaskMode::ALL[i]
                }),
        ),
        None => None,
    };
    let mut ops = Vec::new();
    for id in a.layers(ctx.doc, "nodes")? {
        let n = node(ctx, id)?;
        if mask && !build::can_be_mask(ctx.doc, id) {
            let why = match n.kind().can_mask() {
                false => format!(
                    "is a {}, which cannot be a mask",
                    n.kind().default_name().to_lowercase()
                ),
                true => "holds a frame, which cannot sit inside a mask".to_owned(),
            };
            return Err(a.invalid("nodes", format!("`{}` {why}", id.to_wire())));
        }
        // A mask leaves its container's flow, so it is written where it
        // is drawn first, as *Use as mask* does (`build::mask`).
        if mask && !n.mask() {
            ops.extend(build::baked(ctx.doc, ctx.res, id));
        }
        ops.push(Operation::SetMask { id, mask });
        if let Some(mode) = mode
            && node(ctx, id)?.mask_mode() != mode
        {
            ops.push(Operation::SetMaskMode { id, mode });
        }
        if let Some(inverted) = inverted
            && node(ctx, id)?.mask_inverted() != inverted
        {
            ops.push(Operation::SetMaskInverted { id, inverted });
        }
    }
    Ok(Done::ops(ops))
}

/// Answers `set_element`.
pub(super) fn set_element(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::element::{self, HtmlElement};
    let id = a.layer(ctx.doc, "node")?;
    let n = node(ctx, id)?;
    element_refusal(ctx, a, id)?;
    let element = match a.choice("element") {
        None => None,
        Some(tag) => {
            let offered = element::offered(n.kind()).unwrap_or(&[]);
            let e = offered
                .iter()
                .copied()
                .find(|e| e.tag() == tag)
                .ok_or_else(|| {
                    let tags: Vec<&str> = offered.iter().map(|e| e.tag()).collect();
                    a.invalid("element", format!("it takes {}", tags.join(", ")))
                })?;
            if let Some(why) = element::targets(ctx.doc, id)
                .iter()
                .find_map(|t| element::refusal(ctx.doc, *t, e))
            {
                return Err(a.invalid("element", why));
            }
            Some::<HtmlElement>(e)
        }
    };
    Ok(Done::ops(element::set_ops(ctx.doc, id, element)))
}

/// Answers `set_link`.
pub(super) fn set_link(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    if node(ctx, id)?.element() != Some(crate::element::HtmlElement::Link) {
        return Err(a.invalid(
            "node",
            "only a layer written as a link takes an address: set its element to `a` first",
        ));
    }
    element_refusal(ctx, a, id)?;
    let href = a.text("href").unwrap_or_default().trim();
    if !crate::element::is_href(href) {
        return Err(a.invalid("href", "not an address a link can take"));
    }
    if node(ctx, id)?.href() == href {
        return Ok(Done::default());
    }
    Ok(Done::ops(vec![Operation::SetHref {
        id,
        href: href.to_owned(),
    }]))
}

/// Answers `set_note`.
pub(super) fn set_note(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let text = a.text("text").unwrap_or_default().trim().to_owned();
    if node(ctx, id)?.note() == text {
        return Ok(Done::default());
    }
    Ok(Done::ops(vec![Operation::SetNote { id, text }]))
}

/// Answers `set_description`.
pub(super) fn set_description(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::op::Described;
    let of = match (a.get("node"), a.get("style"), a.get("variable")) {
        (Some(_), None, None) => Described::Node(component_owner(ctx, a)?),
        (None, Some(_), None) => Described::Style(own_style(ctx, a)?.id),
        (None, None, Some(_)) => Described::Variable(own_variable(ctx, a)?),
        _ => {
            return Err(a.invalid("node", "give one of `node`, `style` and `variable`"));
        }
    };
    let text = a.text("text").unwrap_or_default().trim().to_owned();
    let now = match of {
        Described::Node(id) => node(ctx, id)?.description(),
        Described::Style(id) => ctx
            .doc
            .styles()
            .get(id)
            .map_or("", |s| s.description.as_str()),
        Described::Variable(id) => ctx
            .doc
            .variables()
            .get(id)
            .map_or("", |v| v.description.as_str()),
    };
    if now == text {
        return Ok(Done::default());
    }
    Ok(Done::ops(vec![Operation::SetDescription { of, text }]))
}

/// Answers `set_doc_link`.
pub(super) fn set_doc_link(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = component_owner(ctx, a)?;
    let url = crate::node::web_link(a.text("url").unwrap_or_default())
        .map_err(|why| a.invalid("url", why))?;
    if node(ctx, id)?.doc_link() == url {
        return Ok(Done::default());
    }
    Ok(Done::ops(vec![Operation::SetDocLink { id, url }]))
}

/// Answers `convert_container`.
pub(super) fn convert_container(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    if !matches!(
        node(ctx, id)?.kind(),
        NodeKind::Group | NodeKind::Artboard { .. }
    ) {
        return Err(a.invalid("node", "neither a group nor a frame"));
    }
    if let Some(why) = build::convert_container_refusal(ctx.doc, id) {
        return Err(a.invalid("node", why));
    }
    let (tx, new) = build::convert_container(ctx.doc, ctx.res, ctx.ids, id)?;
    Ok(Done::made(tx, vec![new]))
}

/// Answers `fit_to_content`.
pub(super) fn fit_to_content(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let n = node(ctx, id)?;
    build::fit_frame(ctx.doc, ctx.res, id)
        .map(Done::edit)
        .ok_or_else(|| {
            let why = match n.kind() {
                NodeKind::Group => "a group always fits its content",
                NodeKind::Artboard { .. } if n.display().is_some() => {
                    "a frame with a layout sizes itself: give its width and height fit-content with `set_layout_item`"
                }
                NodeKind::Artboard { .. } if n.children().is_empty() => {
                    "nothing inside to fit to"
                }
                NodeKind::Artboard { .. } => "already fits its content",
                _ => "only a frame fits its content",
            };
            a.invalid("node", why)
        })
}

/// Answers `replace_font`.
pub(super) fn replace_font(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (from, to) = (
        a.text("from").unwrap_or_default().trim(),
        a.text("to").unwrap_or_default().trim(),
    );
    if to.is_empty() {
        return Err(a.invalid("to", "a family needs a name"));
    }
    // A replacement within one family would still drop every match's
    // axis and feature settings, which go with the old typeface.
    if from.to_lowercase() == to.to_lowercase() {
        return Err(a.invalid("to", "it is the family replaced"));
    }
    let tx = crate::families::replace_family(ctx.doc, from, to);
    if tx.0.is_empty() {
        return Err(VerbError::Nothing(
            "nothing of the document's own sets that family: no layer, run, text style, chart or variable, though a kit's may",
        ));
    }
    // Each op is one place the family was set.
    let mut counts = [0usize; 4];
    for op in &tx.0 {
        match op {
            Operation::SetStyleValue { .. } => counts[0] += 1,
            Operation::SetTextStyle { .. } | Operation::SetTextSpans { .. } => counts[1] += 1,
            Operation::SetChart { .. } => counts[2] += 1,
            Operation::SetVariableCell { .. } => counts[3] += 1,
            _ => {}
        }
    }
    let said = ["text style", "text", "chart", "variable cell"]
        .iter()
        .zip(counts)
        .filter(|(_, n)| *n > 0)
        .map(|(what, n)| format!("{n} {what}{}", if n == 1 { "" } else { "s" }))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Done::edit(tx).saying(format!("Now in `{to}`: {said}")))
}
