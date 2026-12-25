//! Resize and scale: a handle drag on one layer, a container or a whole selection,
//! and the scaling of geometry, scalars and subtrees it bottoms out in.

use super::*;

/// The authored local box of a node, or `None` for the kinds with no such field
/// (lines, arcs, paths, groups, booleans), which scale through [`resize_geometry`] and
/// `scale_geometry` instead of a `GeometryPatch::Size`.
pub fn resizable_size(kind: &NodeKind) -> Option<Size> {
    match kind {
        NodeKind::Rect { size, .. }
        | NodeKind::Ellipse { size, .. }
        | NodeKind::Polygon { size, .. }
        | NodeKind::Star { size, .. }
        | NodeKind::Spiral { size, .. }
        | NodeKind::Artboard { size, .. }
        | NodeKind::Slice { size } => Some(*size),
        // Auto text reports a zero box and auto-height a zero height, so handles
        // still take a width drag and the height follows the content.
        NodeKind::Text { sizing, .. } => Some(match sizing {
            TextSizing::Fixed(size) => *size,
            TextSizing::AutoHeight(w) => Size::new(*w, 0.0),
            TextSizing::Auto => Size::ZERO,
        }),
        _ => None,
    }
}

/// The box a resize gesture anchors on, in the node's own local space: the box the
/// handles were drawn on (`query::local_box`). Not [`resizable_size`], whose zero
/// extent for auto text would put the opposite edge at the origin; with no cached
/// layout it falls back to it.
///
/// The origin is not always zero: a trimmed auto text box starts at `(0, trim_top)`,
/// and [`resize_to_handle`] shifts the pointer by it.
fn anchored_box(kind: &NodeKind, text: Option<&crate::TextLayout>) -> Option<Rect> {
    let size = resizable_size(kind)?;
    let (NodeKind::Text { sizing, .. }, Some(layout)) = (kind, text) else {
        return Some(Rect::from_origin_size(Point::ZERO, size));
    };
    // On a rail the sizing modes are inert; `layout.bounds()` is what the canvas draws.
    if layout.warp.is_some() {
        return Some(layout.bounds());
    }
    let size = match sizing {
        TextSizing::Fixed(s) => *s,
        TextSizing::AutoHeight(w) => Size::new(*w, layout.size.height),
        TextSizing::Auto => layout.size,
    };
    Some(Rect::from_origin_size(layout.origin.to_point(), size))
}

/// The [`TextSizing`] a resize to `new_size` leaves a text layer in.
///
/// The mode follows whether the grabbed thing owns `y` (`authors_height`): side
/// handles and the panel's `W` field with the lock off do not. An auto-width label
/// made wider becomes `AutoHeight`, given a height it becomes `Fixed`, and a `Fixed`
/// box stays fixed.
pub fn resized_text_sizing(sizing: TextSizing, new_size: Size, authors_height: bool) -> TextSizing {
    if authors_height || sizing.height_is_authored() {
        TextSizing::Fixed(new_size)
    } else {
        TextSizing::AutoHeight(new_size.width)
    }
}

/// The sizing a text gesture starts from: the mode the node stores, at the extents
/// it is drawn at (`used`).
///
/// A flex or grid container turns stretched text into a `Fixed` box
/// (`container::flexed_text`); reading that as the mode would turn a dragged
/// auto-width label into a fixed box. A stored `AutoHeight` takes the drawn width.
pub fn gesture_text_sizing(node: &crate::Node, used: TextSizing) -> TextSizing {
    let NodeKind::Text { sizing: stored, .. } = node.kind() else {
        return used;
    };
    match (*stored, used) {
        (TextSizing::Auto, _) => TextSizing::Auto,
        (TextSizing::AutoHeight(_), TextSizing::Fixed(s)) => TextSizing::AutoHeight(s.width),
        (TextSizing::AutoHeight(w), TextSizing::Auto) => TextSizing::AutoHeight(w),
        (_, used) => used,
    }
}

/// The box a resize gesture produces, in the node's own local space, split out of
/// [`resize_to_handle`] so the anchored-axis rule is testable without a `Document`.
///
/// `size` is the box being resized and `p` the pointer in the same local space.
/// Returns `(origin, size, mirrored)`; `mirrored` is per axis, since the box lands on
/// the far side of the anchor with no sign. `symmetric` is about the box's own
/// centre, not the node's transform origin.
pub(super) fn resized_box(
    size: Size,
    handle: Handle,
    p: Point,
    keep_ratio: bool,
    symmetric: bool,
) -> (Point, Size, (bool, bool)) {
    let (hold_x, hold_y) = handle.anchored(size.width, size.height);
    let centre = Point::new(size.width / 2.0, size.height / 2.0);

    // An unowned axis keeps its extent; `symmetric` doubles the distance from the centre.
    let extent = |hold: Option<f64>, at: f64, mid: f64, current: f64| match hold {
        None => current,
        Some(_) if symmetric => 2.0 * (at - mid).abs(),
        Some(held) => (at - held).abs(),
    };
    let mut w = extent(hold_x, p.x, centre.x, size.width);
    let mut h = extent(hold_y, p.y, centre.y, size.height);

    if keep_ratio && size.width > 0.0 && size.height > 0.0 {
        let ratio = size.width / size.height;
        match (hold_x.is_some(), hold_y.is_some()) {
            (true, true) => {
                if w / ratio >= h {
                    h = w / ratio;
                } else {
                    w = h * ratio;
                }
            }
            (true, false) => h = w / ratio,
            (false, true) => w = h * ratio,
            (false, false) => {}
        }
    }
    // The one-unit floor, or the side's own length where it starts under one, so the
    // floor never grows a hairline. A locked box keeps its ratio down to it, its
    // shorter side stopping there, or a drop on the anchor would leave it square.
    let floor = |side: f64| if side > 0.0 { side.min(1.0) } else { 1.0 };
    let locked = keep_ratio && size.width > 0.0 && size.height > 0.0;
    let (w, h) = match locked {
        true => {
            let short = size.width.min(size.height);
            let least = floor(short) / short;
            match w < size.width * least || h < size.height * least {
                true => (size.width * least, size.height * least),
                false => (w, h),
            }
        }
        false => (w.max(floor(size.width)), h.max(floor(size.height))),
    };

    // Symmetric centres both axes, owned or not (`keep_ratio` can drive an unowned one);
    // anchored keeps the held edge. A pointer on it, within the rounding a turned
    // layer's transform leaves, stays on the side the handle started.
    let on = |at: f64, anchor: f64| (at - anchor).abs() < MIN_EXTENT;
    let edge = |hold: Option<f64>, at: f64, mid: f64, span: f64, extent: f64| {
        if symmetric {
            return mid - extent / 2.0;
        }
        match hold {
            None => 0.0,
            Some(held) => {
                let below = match on(at, held) {
                    true => span < 2.0 * held,
                    false => at < held,
                };
                if below { held - extent } else { held }
            }
        }
    };
    // Whether the pointer went past the anchor (the centre with Alt). Not `at < held`,
    // which is right only for a high-side handle: the box extends in the direction
    // `span - 2 * held`.
    let crossed = |hold: Option<f64>, at: f64, mid: f64, span: f64| match hold {
        None => false,
        Some(held) => {
            let anchor = if symmetric { mid } else { held };
            !on(at, anchor) && (at - anchor) * (span - 2.0 * held) < 0.0
        }
    };
    (
        Point::new(
            edge(hold_x, p.x, centre.x, size.width, w),
            edge(hold_y, p.y, centre.y, size.height, h),
        ),
        Size::new(w, h),
        (
            crossed(hold_x, p.x, centre.x, size.width),
            crossed(hold_y, p.y, centre.y, size.height),
        ),
    )
}

/// Resize `id` by dragging `handle` to `pointer_world`, holding the opposite
/// corner or side still.
///
/// Per §5.6 this edits *geometry*, never the transform's scale. Dragging a
/// top/left handle also translates the node, since geometry starts at the local
/// origin. `opts.keep_ratio` (Shift) locks the aspect ratio; `opts.symmetric` (Alt)
/// holds the box's centre; they compose.
pub fn resize_to_handle(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    handle: Handle,
    pointer_world: Point,
    opts: Resize,
) -> Transaction {
    let Some(node) = doc.get(id) else {
        return Transaction(vec![]);
    };
    let Some(drawn) = anchored_box(res.used_kind_of(node), res.text_layout(id)) else {
        return Transaction(vec![]);
    };
    let Some(world) = res.world_transform(id) else {
        return Transaction(vec![]);
    };
    let size = drawn.size();

    // The pointer is shifted into the drawn box's space (`resized_box` measures from
    // (0, 0)): a no-op except for a trimmed auto text node.
    let inset = drawn.origin().to_vec2();
    let (origin, new_size, mirrored) = resized_box(
        size,
        handle,
        (world.inverse() * pointer_world) - inset,
        opts.keep_ratio,
        opts.symmetric,
    );

    let geometry = match res.used_kind_of(node) {
        NodeKind::Text {
            on_path: Some(rail),
            ..
        } => railed_patch(
            res.used_kind_of(node),
            &node.text_vars(),
            rail,
            opts.scaling,
            Rect::from_origin_size(inset.to_point(), size),
            Rect::from_origin_size(inset.to_point() + origin.to_vec2(), new_size),
            handle,
        ),
        NodeKind::Text { sizing, .. } => {
            let (_, holds_y) = handle.anchored(size.width, size.height);
            GeometryPatch::TextSizing(resized_text_sizing(
                gesture_text_sizing(node, *sizing),
                new_size,
                holds_y.is_some(),
            ))
        }
        _ => GeometryPatch::Size(new_size),
    };

    let geometry_moved_itself = matches!(geometry, GeometryPatch::TextPath(_));
    // A trimmed auto text draws its new box at the same inset again, so only a
    // box that becomes fixed (drawn from (0, 0)) takes the inset into its place.
    let lands_inset = match &geometry {
        GeometryPatch::TextSizing(s) => !matches!(s, TextSizing::Fixed(_)),
        _ => false,
    };
    let shift = match lands_inset {
        true => origin.to_vec2(),
        false => origin.to_vec2() + inset,
    };
    let mut ops = vec![Operation::SetGeometry { id, geometry }];
    // The flip reflects about the new box's own centre, composed on the right (it lives
    // in the node's new local space). Not on the rail arm: its flip is `on_path_flip`.
    let mirror = |on: bool, centre: f64| -> Affine {
        if !on {
            return Affine::IDENTITY;
        }
        Affine::translate((centre, 0.0))
            * Affine::scale_non_uniform(-1.0, 1.0)
            * Affine::translate((-centre, 0.0))
    };
    let flip = if geometry_moved_itself {
        Affine::IDENTITY
    } else {
        let swap = Affine::new([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        mirror(mirrored.0, inset.x + new_size.width / 2.0)
            * (swap * mirror(mirrored.1, inset.y + new_size.height / 2.0) * swap)
    };
    let moved = shift.x.abs() > f64::EPSILON || shift.y.abs() > f64::EPSILON;
    if !geometry_moved_itself && (moved || flip != Affine::IDENTITY) {
        ops.push(Operation::SetTransform {
            id,
            transform: res.used_local_of(node) * Affine::translate(shift) * flip,
        });
    }
    let (csx, csy) = (
        ratio(size.width, new_size.width),
        ratio(size.height, new_size.height),
    );
    scale_scalars(doc, id, opts.scaling, csx, csy, &mut ops);
    scale_icon_art(doc, res, id, csx, csy, opts.scaling, &mut ops);
    Transaction(ops)
}

/// The box `rail` would give this node, through the same layout the canvas draws.
///
/// Shared by [`railed_resize`]'s correction loop and [`scale_geometry`].
fn railed_box(kind: &NodeKind, rail: &crate::kurbo::BezPath) -> Option<Rect> {
    let content = crate::TextRef::of(kind)?.content.to_owned();
    let mut parts = crate::TextParts::of(kind)?;
    parts.on_path = Some(rail.clone());
    Some(crate::text::layout(parts.as_ref(&content)).bounds())
}

/// On a rail a resize edits the rail: the patch both resize doors write
/// ([`resize_to_handle`] and [`scale_geometry`]), from the drawn box to `want`,
/// holding `hold`'s corner. Solved against the type this transaction will leave
/// ([`kind_to_solve_against`]), `bound` the node's text bindings; `drawn` stays
/// the unscaled box.
fn railed_patch(
    kind: &NodeKind,
    bound: &crate::TextVars,
    rail: &crate::kurbo::BezPath,
    scaling: Scaling,
    drawn: Rect,
    want: Rect,
    hold: Handle,
) -> GeometryPatch {
    let solve_against = kind_to_solve_against(
        kind,
        bound,
        scaling,
        ratio(drawn.width(), want.width()),
        ratio(drawn.height(), want.height()),
    );
    GeometryPatch::TextPath(Some(railed_resize(
        solve_against.as_ref().unwrap_or(kind),
        rail,
        drawn,
        want,
        hold,
    )))
}

/// The rail a resize from `drawn` to `want` leaves a text node with, both boxes in
/// the node's own local space.
///
/// A railed node's box is the ribbon the rail sweeps, not a linear function of the
/// rail, so the factor is solved: scale, measure, correct, twice. Then the rail is
/// translated so the corner `hold` holds lands exactly where `want` puts it:
/// placement is exact, extent is close.
fn railed_resize(
    kind: &NodeKind,
    rail: &crate::kurbo::BezPath,
    drawn: Rect,
    want: Rect,
    hold: Handle,
) -> crate::kurbo::BezPath {
    let measure =
        |candidate: &crate::kurbo::BezPath| -> Option<Rect> { railed_box(kind, candidate) };
    let about = drawn.origin().to_vec2();
    let scaled = |sx: f64, sy: f64| -> crate::kurbo::BezPath {
        (Affine::translate(about) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-about))
            * rail.clone()
    };

    let (mut sx, mut sy) = (
        ratio(drawn.width(), want.width()),
        ratio(drawn.height(), want.height()),
    );
    let mut out = scaled(sx, sy);
    for _ in 0..2 {
        let Some(got) = measure(&out) else { return out };
        sx *= ratio(got.width(), want.width());
        sy *= ratio(got.height(), want.height());
        out = scaled(sx, sy);
    }
    // Pin the held corner, not the origin.
    let anchor = |r: Rect| {
        let (hx, hy) = hold.anchored(r.width(), r.height());
        r.origin() + Vec2::new(hx.unwrap_or(0.0), hy.unwrap_or(0.0))
    };
    match measure(&out) {
        Some(got) => Affine::translate(anchor(want) - anchor(got)) * out,
        None => out,
    }
}

/// `after / before`, or 1 when there is no extent to have scaled.
fn ratio(before: f64, after: f64) -> f64 {
    if before.abs() < MIN_EXTENT {
        return 1.0;
    }
    after / before
}

/// Resize the single layer `id` by dragging `handle` to `pointer_world`: the routing
/// `canvas::resize_tx` applies, shared with the inspector's W/H fields:
///
/// - an authored `size` is replaced ([`resize_to_handle`]);
/// - a childless leaf or a group with a layout has its geometry scaled about the held
///   corner ([`resize_geometry`]);
/// - any other container recurses into its contents ([`resize_group`]).
pub fn resize_layer(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    handle: Handle,
    pointer_world: Point,
    opts: Resize,
) -> Transaction {
    let Some(node) = doc.get(id) else {
        return Transaction::default();
    };
    if resizable_size(node.kind()).is_some() {
        return resize_to_handle(doc, res, id, handle, pointer_world, opts);
    }
    let Some(local) = crate::query::local_box(doc, res, id) else {
        return Transaction::default();
    };
    // `resize_group` would scale a laid-out group's children instead of setting its box.
    let laid_group = matches!(node.kind(), NodeKind::Group) && node.display().is_some();
    if node.children().is_empty() || laid_group {
        resize_geometry(doc, res, id, local, handle, pointer_world, opts)
    } else {
        resize_group(doc, res, id, local, handle, pointer_world, opts)
    }
}

/// Whether a resize over `ids` has to keep its proportions: all-or-nothing, so one
/// locked member never silently constrains the others. Empty is not locked.
/// Pass the whole selection, not [`build::outermost`]'s reduction of it.
pub fn proportions_locked(doc: &Document, ids: &[NodeId]) -> bool {
    !ids.is_empty()
        && ids
            .iter()
            .all(|id| doc.get(*id).is_some_and(|n| n.proportions_locked()))
}

/// The size a locked box wants: the axis the caller drove keeps its number and the
/// other follows the aspect. `drove_x` cannot be inferred from the two sizes. A
/// zero-width box falls back to aspect 1; a zero aspect leaves the width alone. The
/// floor applies only to the derived value.
pub fn paired_size(now: Size, want: Size, drove_x: bool) -> Size {
    let aspect = if now.width > 0.0 {
        now.height / now.width
    } else {
        1.0
    };
    match (drove_x, aspect > 0.0) {
        (true, _) => Size::new(want.width, (want.width * aspect).max(1.0)),
        (false, true) => Size::new((want.height / aspect).max(1.0), want.height),
        (false, false) => Size::new(now.width, want.height),
    }
}

/// Make `id`'s box exactly `want`, holding its top-left corner — the inspector's W and H
/// fields for a shape whose extent is derived rather than authored.
///
/// A synthesized bottom-right handle drag through [`resize_layer`].
pub fn resize_box_to(doc: &Document, res: &Resolved, id: NodeId, want: Size) -> Transaction {
    let Some(local) = crate::query::local_box(doc, res, id) else {
        return Transaction::default();
    };
    let Some(world) = res.world_transform(id) else {
        return Transaction::default();
    };
    let corner = world * Point::new(local.x0 + want.width, local.y0 + want.height);
    resize_layer(
        doc,
        res,
        id,
        Handle::BottomRight,
        corner,
        // No modifier: the panel applies the proportion lock to `want` already.
        Resize::geometry(false, false),
    )
}

/// Make `id` `want` wide and high, whatever its kind: an authored size is set, a
/// text box becomes a fixed one, and any other kind is resized by its box
/// ([`resize_box_to`]).
pub fn resize_to(doc: &Document, res: &Resolved, id: NodeId, want: Size) -> Transaction {
    let Some(node) = doc.get(id) else {
        return Transaction::default();
    };
    let geometry = match node.kind() {
        // On a rail the box is inert: the drag's door edits the rail.
        NodeKind::Text {
            on_path: Some(_), ..
        } => return resize_box_to(doc, res, id, want),
        NodeKind::Text { .. } => GeometryPatch::TextSizing(TextSizing::Fixed(want)),
        k if resizable_size(k).is_some() => GeometryPatch::Size(want),
        _ => return resize_box_to(doc, res, id, want),
    };
    Transaction(vec![Operation::SetGeometry { id, geometry }])
}

/// Put one end of the line `id` at the world point `target`.
///
/// A `Line` stores only its far point; the near one is the node's origin (§5.3).
/// Moving the start is a translation-only transform edit plus a re-expressed `end`
/// so the far point stays put. Read off the committed tree, so previews never compound.
pub fn move_line_end(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    which: LineEnd,
    target: Point,
) -> Transaction {
    let Some(node) = doc.get(id) else {
        return Transaction::default();
    };
    // An arc's ends are a line's: the start the origin, the end its one point.
    let (NodeKind::Line { end } | NodeKind::Arc { end, .. }) = *res.used_kind_of(node) else {
        return Transaction::default();
    };
    let Some(world) = res.world_transform(id) else {
        return Transaction::default();
    };
    match which {
        LineEnd::End => Transaction(vec![Operation::SetGeometry {
            id,
            geometry: GeometryPatch::LineEnd(world.inverse() * target),
        }]),
        LineEnd::Start => {
            let end_world = world * end;
            let parent_world = node
                .parent()
                .and_then(|p| res.world_transform(p))
                .unwrap_or(Affine::IDENTITY);
            let local = parent_world.inverse() * target;
            let [a, b, c, d, _, _] = res.used_local_of(node).as_coeffs();
            let transform = Affine::new([a, b, c, d, local.x, local.y]);
            Transaction(vec![
                Operation::SetTransform { id, transform },
                Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::LineEnd(
                        (parent_world * transform).inverse() * end_world,
                    ),
                },
            ])
        }
    }
}

/// Where the two ends of the line or arc `id` are in world space, near end first.
pub fn line_ends_world(doc: &Document, res: &Resolved, id: NodeId) -> Option<(Point, Point)> {
    let node = doc.get(id)?;
    let (NodeKind::Line { end } | NodeKind::Arc { end, .. }) = *res.used_kind_of(node) else {
        return None;
    };
    let world = res.world_transform(id)?;
    Some((world * Point::ZERO, world * end))
}

/// Resize a leaf whose geometry is its own shape — a `Line`, an `Arc` or a `Path` — by
/// dragging `handle`.
///
/// `scale_geometry` scales about the node's origin, and a path's bounding box is
/// usually elsewhere, so the node's transform takes the correction that puts the held
/// corner back; [`split_geometry_scale`] makes a mirror land as a flip, not a negative size.
pub fn resize_geometry(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    local: Rect,
    handle: Handle,
    pointer_world: Point,
    opts: Resize,
) -> Transaction {
    let Some(world) = res.world_transform(id) else {
        return Transaction(vec![]);
    };
    let Some(node) = doc.get(id) else {
        return Transaction(vec![]);
    };
    // A circle cannot stretch, and an arc's box holds its bulge: only an even scale
    // keeps the held edge still and brings the dragged one to the pointer.
    let arc = matches!(res.used_kind_of(node), NodeKind::Arc { .. });
    let (sx, sy, anchor) = resize_factors(
        local,
        handle,
        world.inverse() * pointer_world,
        opts.keep_ratio || arc,
        opts.symmetric,
    );
    // Cannot overflow here (identity basis, capped factors); a refusal is an empty edit.
    let Some(scaled) = scaled_about(Affine::IDENTITY, anchor, sx, sy) else {
        return Transaction(Vec::new());
    };
    // A basis with no exact split refuses the edit too.
    let Some((rest, csx, csy)) = split_geometry_scale(scaled) else {
        return Transaction(Vec::new());
    };
    let mut ops = Vec::new();
    let before = res.used_local_of(node);
    let transform = before * rest;
    if transform.as_coeffs() != before.as_coeffs() {
        ops.push(Operation::SetTransform { id, transform });
    }
    scale_geometry(doc, res, id, csx, csy, opts.scaling, &mut ops);
    Transaction(ops)
}

/// Resize a **container** by dragging `handle`, scaling everything inside it.
///
/// §5.6's group-resize rule: the edit recurses into geometry rather than
/// multiplying a scale into the group's transform, so stroke widths, corner
/// radii and text sizes are unaffected. Exact at every angle:
/// [`split_geometry_scale`] puts a rotated descendant's skew in its basis.
pub fn resize_group(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    local: Rect,
    handle: Handle,
    pointer_world: Point,
    opts: Resize,
) -> Transaction {
    let Some(world) = res.world_transform(id) else {
        return Transaction(vec![]);
    };
    let (sx, sy, anchor) = resize_factors(
        local,
        handle,
        world.inverse() * pointer_world,
        opts.keep_ratio,
        opts.symmetric,
    );
    let mut ops = Vec::new();
    scale_subtree(doc, res, id, anchor, sx, sy, opts.scaling, &mut ops);
    Transaction(ops)
}

/// What a handle drag was asked for, beyond where the pointer is: the two
/// modifiers and the tool's verb.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resize {
    /// Shift, or a layer with its proportions locked: hold the box's aspect ratio.
    pub keep_ratio: bool,
    /// Alt: hold the box's own centre still rather than the opposite edge.
    pub symmetric: bool,
    /// Select's verb or Scale's.
    pub scaling: Scaling,
}

impl Resize {
    /// A §5.6 resize — geometry only, which is what every gesture but the Scale
    /// tool's asks for.
    pub fn geometry(keep_ratio: bool, symmetric: bool) -> Self {
        Self {
            keep_ratio,
            symmetric,
            scaling: Scaling::Geometry,
        }
    }
}

/// The scale factors a handle drag implies for `box_`, and the point held still
/// while they are applied, in the space `box_` and `p` are measured in.
///
/// Shared by [`resize_group`] and [`resize_selection`]. `symmetric` (Alt) holds
/// `box_`'s own centre, not the node's transform origin.
pub(super) fn resize_factors(
    box_: Rect,
    handle: Handle,
    p: Point,
    keep_ratio: bool,
    symmetric: bool,
) -> (f64, f64, Point) {
    let (hold_x, hold_y) = handle.anchored(box_.width(), box_.height());
    let hold_x = hold_x.map(|x| box_.min_x() + x);
    let hold_y = hold_y.map(|y| box_.min_y() + y);

    // Factors are the pointer's distance from the anchor over the dragged corner's
    // starting distance, both signed: an unsigned divisor would mirror the selection
    // the moment a minimum-side handle was grabbed. Dragging past the anchor mirrors,
    // which `split_geometry_scale` peels into the orientation.
    let centre = box_.center();
    let (ux, uy) = handle.unit();
    // Anchored: a whole extent from the far side. Symmetric: half from the middle.
    let signed_from_anchor = |u: f64, extent: f64| match symmetric {
        true => (u - 0.5) * extent,
        false => (2.0 * u - 1.0) * extent,
    };
    let (mut sx, mut sy) = if symmetric {
        (
            hold_x.map_or(1.0, |_| {
                scale_along(signed_from_anchor(ux, box_.width()), p.x - centre.x)
            }),
            hold_y.map_or(1.0, |_| {
                scale_along(signed_from_anchor(uy, box_.height()), p.y - centre.y)
            }),
        )
    } else {
        (
            hold_x.map_or(1.0, |hx| {
                scale_along(signed_from_anchor(ux, box_.width()), p.x - hx)
            }),
            hold_y.map_or(1.0, |hy| {
                scale_along(signed_from_anchor(uy, box_.height()), p.y - hy)
            }),
        )
    };
    if keep_ratio {
        // An axis with no extent has no factor to offer, and its stand-in of 1 must
        // not stop the other from shrinking.
        let (has_w, has_h) = (box_.width() >= MIN_EXTENT, box_.height() >= MIN_EXTENT);
        let s = match (hold_x.is_some(), hold_y.is_some()) {
            (true, true) if has_w && !has_h => sx.abs(),
            (true, true) if has_h && !has_w => sy.abs(),
            (true, true) => sx.abs().max(sy.abs()),
            (true, false) => sx.abs(),
            (false, true) => sy.abs(),
            (false, false) => 1.0,
        };
        // Each axis keeps its own sign, so a proportional drag can flip one axis only.
        sx = s.copysign(sx);
        sy = s.copysign(sy);
    }

    // `symmetric` must be asked before `hold`: `keep_ratio` can drive the unowned axis.
    let pin = |hold: Option<f64>, mid: f64, min: f64| match hold {
        _ if symmetric => mid,
        Some(held) => held,
        None => min,
    };
    let anchor = Point::new(
        pin(hold_x, centre.x, box_.min_x()),
        pin(hold_y, centre.y, box_.min_y()),
    );
    (sx, sy, anchor)
}

/// The box a whole selection is resized about: the frame it is turned by, and its
/// extent measured in that frame's own axes. [`Self::upright`] is the world-axis
/// reading the inspector's W/H fields ask for; the canvas asks for the oriented one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionBox {
    /// The transform the set is turned by — `Affine::IDENTITY` for an upright one.
    pub frame: Affine,
    /// The extent, measured in `frame`'s own axes rather than the world's.
    pub extent: Rect,
}

impl SelectionBox {
    /// A set measured on the world axes: the upright union, with an identity frame.
    pub fn upright(union: Rect) -> Self {
        Self {
            frame: Affine::IDENTITY,
            extent: union,
        }
    }
}

/// Resize a whole selection about one box drawn over all of it.
///
/// `roots` must already be [`build::outermost`], or a layer inside a selected group
/// would be scaled twice, once on its own and once by its container (§5.7a).
///
/// The factors and the anchor are computed in `sel.frame`'s space: the pointer is
/// mapped through `frame⁻¹` and each root is scaled there and mapped back, so a
/// corner lands on the pointer when the frame is turned.
pub fn resize_selection(
    doc: &Document,
    res: &Resolved,
    roots: &[NodeId],
    sel: SelectionBox,
    handle: Handle,
    pointer_world: Point,
    opts: Resize,
) -> Transaction {
    let to_frame = sel.frame.inverse();
    let (sx, sy, anchor) = resize_factors(
        sel.extent,
        handle,
        to_frame * pointer_world,
        opts.keep_ratio,
        opts.symmetric,
    );
    let mut ops = Vec::new();
    for id in roots {
        let Some(node) = doc.get(*id) else { continue };
        let Some(world) = res.world_transform(*id) else {
            continue;
        };
        let parent_world = node
            .parent()
            .and_then(|p| res.world_transform(p))
            .unwrap_or(Affine::IDENTITY);
        // Scale in the frame's space, project into the parent, and only then split;
        // splitting in world space would leave the parent's basis wrapped round the
        // result. An overflowing member is left alone and the rest still resize.
        let Some(scaled) = scaled_about(to_frame * world, anchor, sx, sy) else {
            continue;
        };
        let desired = sel.frame * scaled;
        let Some((transform, csx, csy)) = split_geometry_scale(parent_world.inverse() * desired)
        else {
            continue;
        };
        if transform.as_coeffs() != res.used_local_of(node).as_coeffs() {
            ops.push(Operation::SetTransform { id: *id, transform });
        }
        scale_geometry(doc, res, *id, csx, csy, opts.scaling, &mut ops);
        scale_icon_art(doc, res, *id, csx, csy, opts.scaling, &mut ops);
    }
    Transaction(ops)
}

/// The Scale tool's edits to the art of a selected icon frame `id`, which is a
/// layer and scales whole as a group does; any other selected frame takes its box
/// alone. A frame under a scaled layer is `scale_subtree`'s.
fn scale_icon_art(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    csx: f64,
    csy: f64,
    scaling: Scaling,
    ops: &mut Vec<Operation>,
) {
    if scaling == Scaling::Photographic && crate::query::is_icon_frame(doc, id) {
        scale_subtree(doc, res, id, Point::ZERO, csx, csy, scaling, ops);
    }
}

/// `t` scaled by `(sx, sy)` about `anchor`, in whatever space `t` is measured
/// in; both the origin and the basis take the scale.
fn scaled_about(t: Affine, anchor: Point, sx: f64, sy: f64) -> Option<Affine> {
    let [a, b, c, d, e, f] = t.as_coeffs();
    let out = Affine::new([
        a * sx,
        b * sy,
        c * sx,
        d * sy,
        anchor.x + (e - anchor.x) * sx,
        anchor.y + (f - anchor.y) * sy,
    ]);
    // `None` is finite operands whose product overflows (`MAX_SCALE` caps only the
    // factor); an `inf` basis turns `NaN` in `Basis::of`.
    out.as_coeffs().iter().all(|v| v.is_finite()).then_some(out)
}

/// Split the transform a node is *intended* to have into the one it may store
/// and the scale its geometry takes instead (§5.6).
///
/// The two together reproduce `local` exactly. Rotation, skew and flip stay in the
/// transform; only scale goes to the geometry.
///
/// `None` where no split reproduces `local`: a rank-1 or near-zero basis would
/// otherwise collapse a layer or zero its stroke widths, so the caller leaves that
/// member where it was. Reachable only from outside (`op_set_transform`, `svg_in`'s
/// verbatim `transform=`), since `scale_along` floors every factor.
///
/// `local` must be the node's local transform, not its world one.
pub(super) fn split_geometry_scale(local: Affine) -> Option<(Affine, f64, f64)> {
    let [_, _, _, _, e, f] = local.as_coeffs();
    let basis = Basis::exact(local)?;
    Some((
        Affine::translate((e, f)) * basis.orientation.to_affine(),
        basis.scale.x,
        basis.scale.y,
    ))
}

/// A text node's box under a container scale of `(csx, csy)`, or `None` where
/// there is no box to scale.
///
/// A scale multiplies only the extents the user authored: `Auto` has none,
/// `AutoHeight` its wrap width, `Fixed` both. The clamp keeps a zero factor from
/// authoring a zero-width wrap.
fn scaled_text_sizing(sizing: TextSizing, csx: f64, csy: f64) -> Option<TextSizing> {
    match sizing {
        TextSizing::Auto => None,
        TextSizing::AutoHeight(w) => Some(TextSizing::AutoHeight((w * csx).max(1.0))),
        TextSizing::Fixed(s) => Some(TextSizing::Fixed(Size::new(
            (s.width * csx).max(1.0),
            (s.height * csy).max(1.0),
        ))),
    }
}

/// `(csx, csy)` for a text under a photographic scale, eased so every font size
/// it holds lands inside `MIN_FONT_SIZE..=MAX_FONT_SIZE`: past the clamp the size
/// stops while its lengths and box would go on, so lines overlap or spread. A
/// bound size does not scale and sets no limit. Anything else passes as it came.
fn text_scale_room(
    kind: &NodeKind,
    bound: &crate::TextVars,
    scaling: Scaling,
    csx: f64,
    csy: f64,
) -> (f64, f64) {
    use crate::typography::{CharAttr, CharAttrKind, MAX_FONT_SIZE, MIN_FONT_SIZE};
    let NodeKind::Text {
        content,
        style,
        spans,
        ..
    } = kind
    else {
        return (csx, csy);
    };
    let Some(s) = scaling.scalar(csx, csy) else {
        return (csx, csy);
    };
    if bound[crate::variable::TEXT_SIZE].is_some() {
        return (csx, csy);
    }
    let sizes = spans
        .values_in(style, CharAttrKind::Size, 0..content.len())
        .into_iter()
        .filter_map(|a| match a {
            CharAttr::Size(v) => Some(v),
            _ => None,
        })
        .chain([style.font_size])
        .filter(|v| v.is_finite() && *v > 0.0);
    let (lo, hi) = sizes.fold((0.0f64, f64::INFINITY), |(lo, hi), v| {
        (lo.max(MIN_FONT_SIZE / v), hi.min(MAX_FONT_SIZE / v))
    });
    let room = s.max(lo).min(hi);
    if room == s || !room.is_finite() || room <= 0.0 {
        return (csx, csy);
    }
    let r = room / s;
    (csx * r, csy * r)
}

/// The geometry edits that scale what `id` is by `(csx, csy)`, measured in `id`'s own
/// axes: a leaf's size, a line's end, a path's points, or a container's contents.
///
/// Text answers first, via [`scaled_text_sizing`]: the generic path would clamp an
/// auto box's zero extent into 1×1. Auto-sized text still takes the font size under
/// [`Scaling::Photographic`] through [`scale_scalars`], before the early return.
pub(super) fn scale_geometry(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    csx: f64,
    csy: f64,
    scaling: Scaling,
    ops: &mut Vec<Operation>,
) {
    let Some(node) = doc.get(id) else { return };
    let (csx, csy) = text_scale_room(node.kind(), &node.text_vars(), scaling, csx, csy);
    scale_scalars(doc, id, scaling, csx, csy, ops);
    // On a rail a resize edits the rail through this door too ([`railed_patch`]).
    if let NodeKind::Text {
        on_path: Some(rail),
        ..
    } = res.used_kind_of(node)
        && let Some(drawn) = railed_box(res.used_kind_of(node), rail)
    {
        // Scaled about the local origin, as every other arm is: the caller has
        // already moved the transform's origin, so the box's corner moves too.
        let want = Rect::from_origin_size(
            Point::new(drawn.x0 * csx, drawn.y0 * csy),
            Size::new(drawn.width() * csx, drawn.height() * csy),
        );
        ops.push(Operation::SetGeometry {
            id,
            geometry: railed_patch(
                res.used_kind_of(node),
                &node.text_vars(),
                rail,
                scaling,
                drawn,
                want,
                Handle::BottomRight,
            ),
        });
        return;
    }
    if let NodeKind::Text { sizing, .. } = res.used_kind_of(node) {
        if let Some(sizing) = scaled_text_sizing(gesture_text_sizing(node, *sizing), csx, csy) {
            ops.push(Operation::SetGeometry {
                id,
                geometry: GeometryPatch::TextSizing(sizing),
            });
        }
        return;
    }
    match resizable_size(res.used_kind_of(node)) {
        Some(size) => {
            let new = Size::new((size.width * csx).max(1.0), (size.height * csy).max(1.0));
            ops.push(Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Size(new),
            });
        }
        // A line's or a path's gradients ride the same scale as its points, here:
        // `paint_box::keep_gradients` cannot tell a path resize from a point edit.
        None => match res.used_kind_of(node) {
            NodeKind::Line { end } => {
                ops.push(Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::LineEnd(Point::new(end.x * csx, end.y * csy)),
                });
                carry_gradients(doc, id, csx, csy, ops);
            }
            // A circle cannot stretch: the ends scale and the sweep stays, so an
            // uneven resize bends a different circle through the new ends.
            NodeKind::Arc { end, .. } => {
                ops.push(Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::LineEnd(Point::new(end.x * csx, end.y * csy)),
                });
                carry_gradients(doc, id, csx, csy, ops);
            }
            NodeKind::Path {
                path, corner_radii, ..
            } => {
                let mut scaled = path.clone();
                scaled.apply_affine(Affine::scale_non_uniform(csx, csy));
                // `scale_scalars` wrote the Scale tool's radii onto the unscaled
                // path; this op replaces that one and keeps its radii.
                let at = ops.iter().position(|op| {
                    matches!(op, Operation::SetGeometry { id: i, geometry: GeometryPatch::Path { .. } } if *i == id)
                });
                let corner_radii = match at.map(|i| ops.remove(i)) {
                    Some(Operation::SetGeometry {
                        geometry: GeometryPatch::Path { corner_radii, .. },
                        ..
                    }) => corner_radii,
                    _ => corner_radii.clone(),
                };
                ops.push(Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::Path {
                        path: scaled,
                        corner_radii,
                        mirror: None,
                    },
                });
                carry_gradients(doc, id, csx, csy, ops);
            }
            // A group with a layout is a box and a resize sets its `width`/`height`;
            // scaling its children would hand the layout bigger items. The Scale tool
            // takes the contents too.
            NodeKind::Group if node.display().is_some() => {
                if let Some(now) = res.used_frame(id) {
                    let size = Size::new((now.width * csx).max(1.0), (now.height * csy).max(1.0));
                    // The held edge decides a released stretch's alignment.
                    let to = ops.iter().rev().find_map(|op| match op {
                        Operation::SetTransform { id: i, transform } if *i == id => {
                            Some(*transform)
                        }
                        _ => None,
                    });
                    if let Some(item) = crate::build::sized_flex_item(doc, res, id, size, to) {
                        ops.push(Operation::SetLayoutItem { id, item });
                    }
                }
                if scaling == Scaling::Photographic {
                    scale_subtree(doc, res, id, Point::ZERO, csx, csy, scaling, ops);
                }
            }
            _ => scale_subtree(doc, res, id, Point::ZERO, csx, csy, scaling, ops),
        },
    }
}

/// `id`'s gradients carried by a scale of `csx` by `csy` about its origin, within
/// `ops` (`paint_box::carry_into`). Nothing for the identity.
fn carry_gradients(doc: &Document, id: NodeId, csx: f64, csy: f64, ops: &mut Vec<Operation>) {
    if (csx, csy) != (1.0, 1.0) && csx.is_finite() && csy.is_finite() {
        crate::paint_box::carry_into(doc, id, Affine::scale_non_uniform(csx, csy), ops);
    }
}

/// Text `kind` with its four scopes as a photographic scale of `s` leaves them;
/// `None` for anything but a text.
///
/// Every absolute length scales (`Length::scaled` multiplies `Px` and leaves `Em`).
/// The span lists are re-normalized against the scaled defaults, so a span with its
/// own indent does not rejoin the node's. A type number `bound` binds keeps the
/// value it came in with, as a bound stroke width's 0 stays 0: a bound size's
/// literal 0, scaled, would clamp to 1 and detach the binding. Split out of
/// [`scale_scalars`] so a rail can be solved against the type it will end up with.
fn scaled_text(kind: &NodeKind, s: f64, bound: &crate::TextVars) -> Option<NodeKind> {
    // Cloned and mutated so a new `NodeKind::Text` field travels through on its own.
    let mut out = kind.clone();
    let NodeKind::Text {
        style, paragraph, ..
    } = &mut out
    else {
        return None;
    };
    **style = style.scaled(s);
    *paragraph = paragraph.scaled(s);
    for (k, var) in bound.iter().enumerate().skip(crate::variable::TEXT_SIZE) {
        if var.is_some() {
            crate::variable::copy_text_slot(k, kind, &mut out);
        }
    }
    // The spans after the defaults they are normalized against are final.
    if let NodeKind::Text {
        style,
        spans,
        paragraph,
        para_spans,
        ..
    } = &mut out
    {
        *spans = spans.scaled(s, style);
        *para_spans = para_spans.scaled(s, paragraph);
    }
    Some(out)
}

/// The node kind [`railed_resize`] should measure against, given the scaling the
/// same gesture is about to apply: a photographic scale multiplies the type, and a
/// rail's box depends on the curve and the type, and a number `bound` binds does
/// not scale. `None` measures the kind unchanged.
fn kind_to_solve_against(
    kind: &NodeKind,
    bound: &crate::TextVars,
    scaling: Scaling,
    csx: f64,
    csy: f64,
) -> Option<NodeKind> {
    scaled_text(kind, scaling.scalar(csx, csy)?, bound)
}

/// The edits that make a scale photographic: stroke widths, corner radii, font
/// size and effect lengths by the geometric mean of the two factors
/// ([`Scaling::scalar`]), and a frame's guides by the axis factor. Nothing under
/// [`Scaling::Geometry`] (§5.6).
///
/// A corner radius is scaled from the stored radius, since `local_path` clamps.
fn scale_scalars(
    doc: &Document,
    id: NodeId,
    scaling: Scaling,
    csx: f64,
    csy: f64,
    ops: &mut Vec<Operation>,
) {
    // Ahead of the `scalar` guard: a non-uniform scale with mean 1 must still move
    // guides and layout.
    if scaling == Scaling::Photographic {
        ops.extend(scaled_guides(doc, id, csx, csy));
        ops.extend(scaled_layout(doc, id, csx, csy));
    }

    let Some(s) = scaling.scalar(csx, csy) else {
        return;
    };
    let Some(node) = doc.get(id) else { return };

    let strokes = node.paint().strokes.clone();
    if !strokes.is_empty() {
        let strokes = strokes
            .into_iter()
            .map(|mut stroke| {
                stroke.width *= s;
                // The offset reduced to its phase first, which draws the same,
                // so a large finite one cannot overflow to `inf`, which never
                // reopens. An odd-length list is drawn doubled, so its period is
                // twice its sum.
                let sum: f64 = stroke.dashes.iter().sum();
                let period = match stroke.dashes.len() % 2 {
                    1 => sum * 2.0,
                    _ => sum,
                };
                if period > 0.0 && period.is_finite() {
                    stroke.dash_offset = stroke.dash_offset.rem_euclid(period);
                }
                for d in &mut stroke.dashes {
                    *d *= s;
                }
                let scaled = stroke.dash_offset * s;
                if scaled.is_finite() {
                    stroke.dash_offset = scaled;
                }
                // A side of 0 stays 0.
                if let crate::StrokeSides::Custom {
                    top,
                    right,
                    bottom,
                    left,
                } = &mut stroke.sides
                {
                    for w in [top, right, bottom, left] {
                        *w *= s;
                    }
                }
                stroke
            })
            .collect();
        ops.push(Operation::SetStrokes { id, strokes });
    }

    // An effect's lengths are absolute as a stroke's are: a shadow's offset by the
    // axis factors, its blur and spread and the blurs' radii by the mean, a grain by
    // the axes. A bound number's literal is 0 and stays 0.
    if !node.effects().is_empty() {
        let mut effects = node.effects().to_vec();
        for e in &mut effects {
            scale_effect(&mut e.kind, csx.abs(), csy.abs(), s);
        }
        ops.push(Operation::SetEffects { id, effects });
    }

    match node.kind() {
        NodeKind::Rect { corner_radii, .. } | NodeKind::Artboard { corner_radii, .. } => {
            let r = *corner_radii;
            if !crate::geometry::is_square_cornered(&r) {
                ops.push(Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::CornerRadii(RoundedRectRadii::new(
                        r.top_left * s,
                        r.top_right * s,
                        r.bottom_right * s,
                        r.bottom_left * s,
                    )),
                });
            }
        }
        NodeKind::Polygon { corner_radius, .. } | NodeKind::Star { corner_radius, .. }
            if *corner_radius > 0.0 =>
        {
            ops.push(Operation::SetGeometry {
                id,
                geometry: GeometryPatch::CornerRadius(corner_radius * s),
            });
        }
        // A path's per-anchor radii are absolute lengths like a rect's four:
        // the Scale tool multiplies them and a resize leaves them alone.
        NodeKind::Path {
            path, corner_radii, ..
        } if corner_radii.iter().any(|r| *r > 0.0) => {
            ops.push(Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Path {
                    path: path.clone(),
                    corner_radii: corner_radii.iter().map(|r| r * s).collect(),
                    mirror: None,
                },
            });
        }
        // Both style ops pass `spans: None`; the scaled lists arrive in the span ops.
        NodeKind::Text { .. } => {
            let Some(NodeKind::Text {
                style,
                spans,
                para_spans,
                paragraph,
                ..
            }) = scaled_text(node.kind(), s, &node.text_vars())
            else {
                return;
            };
            ops.push(Operation::SetTextStyle {
                id,
                style: *style,
                spans: None,
            });
            ops.push(Operation::SetTextSpans { id, spans });
            ops.push(Operation::SetParagraphStyle {
                id,
                paragraph,
                spans: None,
            });
            ops.push(Operation::SetParagraphSpans {
                id,
                spans: para_spans,
            });
        }
        _ => {}
    }
}

/// `kind`'s lengths multiplied by a scale of `sx` by `sy` whose mean is `s`; a
/// sharpen's amount and a filter's numbers are no lengths.
pub(crate) fn scale_effect(kind: &mut crate::effect::EffectKind, sx: f64, sy: f64, s: f64) {
    use crate::effect::EffectKind as K;
    match kind {
        K::DropShadow(sh) | K::InnerShadow(sh) => {
            sh.offset.x *= sx;
            sh.offset.y *= sy;
            sh.blur *= s;
            sh.spread *= s;
        }
        // A ramp's ends are on the normalised box, which scales with the layer.
        K::LayerBlur { radius, ramp } | K::BackgroundBlur { radius, ramp } => {
            *radius *= s;
            if let Some(r) = ramp {
                r.end *= s;
            }
        }
        K::Sharpen { radius, .. } => {
            *radius *= s;
        }
        K::Noise(n) => {
            let range = crate::noise::NOISE_SIZE_RANGE;
            n.size = [
                (n.size[0] * sx).clamp(*range.start(), *range.end()),
                (n.size[1] * sy).clamp(*range.start(), *range.end()),
            ];
        }
        K::Texture(t) => {
            let range = crate::noise::NOISE_SIZE_RANGE;
            t.size = [
                (t.size[0] * sx).clamp(*range.start(), *range.end()),
                (t.size[1] * sy).clamp(*range.start(), *range.end()),
            ];
            let range = crate::noise::TEXTURE_AMOUNT_RANGE;
            t.amount = (t.amount * s).clamp(*range.start(), *range.end());
        }
        K::Glass(g) => {
            g.blur *= s;
            g.depth *= s;
            g.rim.width *= s;
        }
        K::Filters(_) => {}
    }
}

/// A frame's own guides, multiplied by the scale — the Scale tool only.
///
/// A guide's offset is an absolute length, so a resize leaves it (kept even when it
/// outgrows a shrunk frame) and the Scale tool scales it by the axis factor, not
/// the geometric mean, so it stays on the feature it was placed against.
fn scaled_guides(doc: &Document, id: NodeId, csx: f64, csy: f64) -> Vec<Operation> {
    let mut ops: Vec<Operation> = doc
        .guides_owned_by(id)
        .filter_map(|g| {
            let factor = match g.axis {
                crate::GuideAxis::Vertical => csx,
                crate::GuideAxis::Horizontal => csy,
            };
            let position = g.position * factor;
            // An op that changes nothing is a step the user has to undo past.
            (position != g.position).then_some((g.id, position))
        })
        .map(|(id, position)| Operation::SetGuidePosition { id, position })
        .collect();
    // Deterministic order, as `build::guides_of`.
    ops.sort_by_key(|op| match op {
        Operation::SetGuidePosition { id, .. } => *id,
        _ => unreachable!("only positions are produced here"),
    });
    ops
}

/// A container's padding and gaps under the Scale tool, each by its own axis's
/// factor, and a grid's px tracks with them (columns by `csx`, rows by `csy`). A `%`
/// or `fr` track is a share and scales itself.
pub(super) fn scaled_layout(doc: &Document, id: NodeId, csx: f64, csy: f64) -> Option<Operation> {
    use crate::container::{Display, Track, TrackBreadth, TrackSize};
    let was = doc.get(id)?.display()?;
    let pad =
        |[top, right, bottom, left]: [f64; 4]| [top * csy, right * csx, bottom * csy, left * csx];
    let breadth = |b: TrackBreadth, k: f64| match b {
        TrackBreadth::Px(v) => TrackBreadth::Px(v * k),
        other => other,
    };
    let size = |s: TrackSize, k: f64| match s {
        TrackSize::Breadth(b) => TrackSize::Breadth(breadth(b, k)),
        TrackSize::MinMax { min, max } => TrackSize::MinMax {
            min: breadth(min, k),
            max: breadth(max, k),
        },
    };
    let tracks = |ts: &[Track], k: f64| -> Vec<Track> {
        ts.iter()
            .map(|t| match t {
                Track::Size(s) => Track::Size(size(*s, k)),
                Track::Repeat { repeat, tracks } => Track::Repeat {
                    repeat: *repeat,
                    tracks: tracks.iter().map(|s| size(*s, k)).collect(),
                },
            })
            .collect()
    };
    let scaled = match was {
        Display::Flex(f) => {
            let mut s = *f;
            s.column_gap *= csx;
            s.row_gap *= csy;
            s.padding = pad(f.padding);
            Display::Flex(s)
        }
        Display::Grid(g) => {
            let mut s = g.clone();
            s.column_gap *= csx;
            s.row_gap *= csy;
            s.padding = pad(g.padding);
            s.columns = tracks(&g.columns, csx);
            s.rows = tracks(&g.rows, csy);
            Display::Grid(s)
        }
    };
    (&scaled != was).then_some(Operation::SetDisplay {
        id,
        display: Some(scaled),
    })
}

/// Below this a box has no extent to scale from and the factor is meaningless.
pub(super) const MIN_EXTENT: f64 = 1e-6;
/// How far a scale factor has to be from 1 to be worth an operation. Not
/// `f64::EPSILON`: factors come out of a square root and land a few ulps off 1.
pub(super) const SCALE_NOOP: f64 = 1e-9;
/// Cap on a single resize step. It bounds the factor, not the basis it multiplies;
/// [`scaled_about`] guards the product.
pub(super) const MAX_SCALE: f64 = 1e4;

/// The factor that takes `current` to `wanted`, sign included.
///
/// The sign is the flip: clamping it to `MIN_EXTENT` would collapse the shape and
/// regrow it on the same side. The magnitude is clamped at both ends. A factor
/// under the floor is no flip: its sign is rounding, a drop on the anchor itself.
pub(super) fn scale_along(current: f64, wanted: f64) -> f64 {
    if current.abs() < MIN_EXTENT {
        return 1.0;
    }
    let factor = wanted / current;
    let size = factor.abs().clamp(MIN_EXTENT, MAX_SCALE);
    if factor <= -MIN_EXTENT { -size } else { size }
}

/// Scale everything under `id` by `(sx, sy)` about `anchor`, expressed in the
/// space `id`'s children live in. Each child's base is its used transform.
#[allow(clippy::too_many_arguments)]
fn scale_subtree(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    anchor: Point,
    sx: f64,
    sy: f64,
    scaling: Scaling,
    ops: &mut Vec<Operation>,
) {
    let Some(node) = doc.get(id) else { return };
    for child_id in node.children() {
        let Some(child) = doc.get(*child_id) else {
            continue;
        };
        // A list's copy is remade from its template, which this scales; the
        // commit door refuses an edit in one.
        if crate::list::copy_owner(doc, *child_id).is_some() {
            continue;
        }
        let t = res.used_local_of(child);

        // Scale bodily, then split; the factors handed down are the child's own-axes
        // ones. An overflowing child is skipped, as in `resize_selection`.
        let Some(scaled) = scaled_about(t, anchor, sx, sy) else {
            continue;
        };
        let Some((transform, csx, csy)) = split_geometry_scale(scaled) else {
            continue;
        };
        if transform.as_coeffs() != t.as_coeffs() {
            ops.push(Operation::SetTransform {
                id: *child_id,
                transform,
            });
        }
        scale_geometry(doc, res, *child_id, csx, csy, scaling, ops);
        // The Scale tool scales a frame's contents as well as its box; here rather
        // than in `scale_geometry`, so a selected frame behaves the same alone or beside others.
        if scaling == Scaling::Photographic
            && matches!(res.used_kind_of(child), NodeKind::Artboard { .. })
        {
            scale_subtree(doc, res, *child_id, Point::ZERO, csx, csy, scaling, ops);
        }
    }
}

/// The edits that move every scale in `id`'s subtree out of the transforms and
/// into geometry, as the Scale tool would draw it, so the tree keeps §5.6's
/// scale-free transforms: what an imported SVG's `viewBox` fit and `transform=`
/// scales need, or layout measures the layer at its unscaled size. A node whose
/// transform has no exact split (rank-1) is left as it is.
pub fn baked_scale(doc: &Document, res: &Resolved, id: NodeId) -> Vec<Operation> {
    let mut ops = Vec::new();
    bake_scale_into(doc, res, id, &mut ops);
    ops
}

fn bake_scale_into(doc: &Document, res: &Resolved, id: NodeId, ops: &mut Vec<Operation>) {
    let Some(node) = doc.get(id) else { return };
    let t = node.transform();
    if let Some((transform, sx, sy)) = split_geometry_scale(t)
        && ((sx - 1.0).abs() > SCALE_NOOP || (sy - 1.0).abs() > SCALE_NOOP)
    {
        ops.push(Operation::SetTransform { id, transform });
        // Down through groups too: `scale_subtree` splits each child's own scale
        // out with the one handed down, so nothing below needs a second pass.
        scale_geometry(doc, res, id, sx, sy, Scaling::Photographic, ops);
        if matches!(node.kind(), NodeKind::Artboard { .. }) {
            scale_subtree(
                doc,
                res,
                id,
                Point::ZERO,
                sx,
                sy,
                Scaling::Photographic,
                ops,
            );
        }
        return;
    }
    for child in node.children() {
        bake_scale_into(doc, res, *child, ops);
    }
}

#[cfg(test)]
mod scale_effect_tests {
    use super::scale_effect;
    use crate::effect::{BlurRamp, EffectKind, Shadow};

    /// A shadow's offset scales per axis and its blur by the mean; a ramp's end
    /// and a sharpen's radius by the mean; a grain per axis, held to its range.
    /// flip: `scale_effect` swapping `sx` and `sy` on a shadow's offset → fails
    /// at the offset.
    #[test]
    fn effects_scale_with_the_layer() {
        let (sx, sy) = (2.0, 1.0);
        let s = f64::sqrt(sx * sy);
        let mut shadow = EffectKind::DropShadow(Shadow {
            offset: kurbo::Vec2::new(4.0, 2.0),
            blur: 6.0,
            ..Shadow::default()
        });
        scale_effect(&mut shadow, sx, sy, s);
        let EffectKind::DropShadow(sh) = shadow else {
            unreachable!()
        };
        assert_eq!(sh.offset, kurbo::Vec2::new(8.0, 2.0), "the offset");
        assert!((sh.blur - 6.0 * s).abs() < 1e-9, "the blur");

        let mut blur = EffectKind::LayerBlur {
            radius: 4.0,
            ramp: Some(BlurRamp {
                end: 10.0,
                from: kurbo::Point::ZERO,
                to: kurbo::Point::new(0.0, 1.0),
                ease: Default::default(),
            }),
        };
        scale_effect(&mut blur, sx, sy, s);
        let EffectKind::LayerBlur { radius, ramp } = blur else {
            unreachable!()
        };
        assert!((radius - 4.0 * s).abs() < 1e-9);
        assert!(
            (ramp.unwrap().end - 10.0 * s).abs() < 1e-9,
            "the ramp's end"
        );

        let mut sharpen = EffectKind::Sharpen {
            amount: 0.6,
            radius: 1.5,
        };
        scale_effect(&mut sharpen, sx, sy, s);
        assert_eq!(
            sharpen,
            EffectKind::Sharpen {
                amount: 0.6,
                radius: 1.5 * s
            },
            "the amount is no length"
        );

        let mut noise = EffectKind::Noise(crate::noise::Noise {
            size: [30.0, 3.0],
            ..Default::default()
        });
        scale_effect(&mut noise, sx, sy, s);
        let EffectKind::Noise(n) = noise else {
            unreachable!()
        };
        assert_eq!(n.size, [50.0, 3.0], "per axis, held to the range");
    }
}
