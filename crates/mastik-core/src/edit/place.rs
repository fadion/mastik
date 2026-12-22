//! Where a layer is said to be: the box its position and angle are measured from,
//! and the reads and writes of a place there. The inspector, the rulers, scripts
//! and agents all go through these, so one layer has one X.

use super::*;

/// The layer `id`'s position is measured from: its nearest ancestor with edges
/// of its own, a frame or a group with a layout. A plain group or a boolean is
/// passed over, having no origin a person can see, and so is an ancestor drawn
/// flattened, whose space cannot be read back. `None` is the page.
pub fn reference_of(doc: &Document, res: &Resolved, id: NodeId) -> Option<NodeId> {
    references(doc, res, id).next()
}

/// The nearest layer every one of `ids` can be measured from ([`reference_of`]);
/// `None`, the page, for no layers or for layers under different top frames.
pub fn shared_reference(doc: &Document, res: &Resolved, ids: &[NodeId]) -> Option<NodeId> {
    let (first, rest) = ids.split_first()?;
    references(doc, res, *first).find(|r| {
        rest.iter()
            .all(|id| references(doc, res, *id).any(|other| other == *r))
    })
}

/// Every layer `id` could be measured from, nearest first.
fn references<'a>(
    doc: &'a Document,
    res: &'a Resolved,
    id: NodeId,
) -> impl Iterator<Item = NodeId> + 'a {
    doc.self_and_ancestors(id)
        .skip(1)
        .filter(move |a| is_reference(doc, res, *a))
}

/// Whether the layers in `id` are measured from it ([`reference_of`]).
pub fn is_reference(doc: &Document, res: &Resolved, id: NodeId) -> bool {
    let edges = doc
        .get(id)
        .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
        || res.used_frame(id).is_some();
    edges
        && res
            .world_transform(id)
            .is_some_and(crate::limits::affine_is_invertible)
}

/// The space positions under `reference` are read in, as its transform into the
/// world; the identity for the page.
pub fn reference_world(res: &Resolved, reference: Option<NodeId>) -> Affine {
    reference
        .and_then(|r| res.world_transform(r))
        .unwrap_or(Affine::IDENTITY)
}

/// The left and top of a box `bx` drawn through `placed`: of the upright box
/// round it, so a turned or flipped layer reads its drawn left and top. A layer
/// with no box stands at its origin.
pub fn corner_of(placed: Affine, bx: Option<Rect>) -> Point {
    bx.map_or(placed * Point::ZERO, |b| {
        crate::geometry::transform_rect(placed, b).origin()
    })
}

/// `id`'s transform into the space its position is measured in.
pub fn placed_in_reference(doc: &Document, res: &Resolved, id: NodeId) -> Option<Affine> {
    let space = reference_world(res, reference_of(doc, res, id));
    Some(space.inverse() * res.world_transform(id)?)
}

/// `id`'s X and Y: the left and top of the box it is drawn with (a group's is its
/// children's), its stroke left out, measured from [`reference_of`].
pub fn position_of(doc: &Document, res: &Resolved, id: NodeId) -> Option<Point> {
    let placed = placed_in_reference(doc, res, id)?;
    Some(corner_of(placed, crate::query::local_box(doc, res, id)))
}

/// The left and top of `id`'s own box on the page, its stroke left out.
pub fn page_position_of(doc: &Document, res: &Resolved, id: NodeId) -> Option<Point> {
    let world = res.world_transform(id)?;
    Some(corner_of(world, crate::query::local_box(doc, res, id)))
}

/// `id`'s stored transform moved so [`position_of`] reads `x`, `y`, keeping its
/// rotation and scale; a side not given stays where it is. `None` under a
/// parent drawn flattened, where no stored place lands there.
pub fn positioned_at(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    x: Option<f64>,
    y: Option<f64>,
) -> Option<Affine> {
    let now = position_of(doc, res, id)?;
    let by = Vec2::new(x.unwrap_or(now.x) - now.x, y.unwrap_or(now.y) - now.y);
    let space = reference_world(res, reference_of(doc, res, id));
    moved_in(doc, res, id, space, by)
}

/// `id`'s stored transform moved so [`page_position_of`] reads `x`, `y`, as
/// [`positioned_at`] does in the layer's own reference.
pub fn page_positioned_at(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    x: Option<f64>,
    y: Option<f64>,
) -> Option<Affine> {
    let now = page_position_of(doc, res, id)?;
    let by = Vec2::new(x.unwrap_or(now.x) - now.x, y.unwrap_or(now.y) - now.y);
    moved_in(doc, res, id, Affine::IDENTITY, by)
}

/// `id`'s drawn transform moved by `by`, a distance in the space `space` maps
/// into the world. The drawn one, as [`build::move_by_world`] writes: a pinned
/// layer's stored place may be stale, and the commit door reads this one back
/// into its insets.
fn moved_in(doc: &Document, res: &Resolved, id: NodeId, space: Affine, by: Vec2) -> Option<Affine> {
    let node = doc.get(id)?;
    let parent = reference_world(res, node.parent());
    if !crate::limits::affine_is_invertible(parent) {
        return None;
    }
    let shift = carried(parent.inverse() * space, by);
    Some(Affine::translate(shift) * res.used_local_of(node))
}

/// The space a new layer in `parent` is positioned in, as its transform into
/// `parent`'s own coordinates: the identity for a page or a frame, and under a
/// plain group the way from the frame round it into the group.
pub fn reference_in(doc: &Document, res: &Resolved, parent: NodeId) -> Affine {
    let world = reference_world(res, Some(parent));
    if doc.is_page(parent)
        || is_reference(doc, res, parent)
        || !crate::limits::affine_is_invertible(world)
    {
        return Affine::IDENTITY;
    }
    world.inverse() * reference_world(res, reference_of(doc, res, parent))
}

/// The distance `by` carried through `map`, its translation left out.
pub fn carried(map: Affine, by: Vec2) -> Vec2 {
    map * by.to_point() - map * Point::ZERO
}

/// The angle in radians, clockwise in the space `placed` maps into, that the
/// Rotation field shows for a layer of `kind`: a line's or an arc's from its
/// start to its end, whose direction lives in the endpoint rather than the
/// basis; else the basis's own orientation.
pub fn shown_angle(kind: &NodeKind, placed: Affine) -> f64 {
    if let NodeKind::Line { end } | NodeKind::Arc { end, .. } = kind {
        let (a, b) = (placed * Point::ZERO, placed * *end);
        if (b - a).hypot() > 1e-9 {
            return (b.y - a.y).atan2(b.x - a.x);
        }
    }
    Basis::of(placed).orientation.angle
}

/// The edit that turns `id` to `angle` radians clockwise in the space its
/// position is measured in, as [`shown_angle`] measures it, about its box's
/// centre, keeping its scale, skew and mirror; `None` when it stands so already.
/// A mirrored layer reads its angle within a quarter turn either side, a half
/// turn being the mirror on the other axis, so its angle is asked modulo a half
/// turn: setting one twice turns nothing the second time.
pub fn turned_to(doc: &Document, res: &Resolved, id: NodeId, angle: f64) -> Option<Transaction> {
    let placed = placed_in_reference(doc, res, id)?;
    let kind = res.used_kind(doc, id)?;
    let mut by = angle - shown_angle(kind, placed);
    let line = matches!(kind, NodeKind::Line { .. } | NodeKind::Arc { .. });
    if placed.determinant() < 0.0 && !line {
        by -= std::f64::consts::PI * (by / std::f64::consts::PI).round();
    }
    if by.abs() < 1e-9 {
        return None;
    }
    let centre = crate::query::local_box(doc, res, id).map_or(Point::ZERO, |b| b.center());
    // Carried through the space, so a mirrored one turns the layer its own way.
    let space = reference_world(res, reference_of(doc, res, id));
    let turn = space * turn_about(placed * centre, by) * space.inverse();
    let tx = transform_node(doc, res, id, turn);
    (!tx.0.is_empty()).then_some(tx)
}
