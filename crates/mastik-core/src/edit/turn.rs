//! Turn, place and skew: a world-space rotation of one layer or a selection, the
//! Rotation field's angle, the box corner a placement moves, and the side-drag lean.

use super::*;

/// A world-space turn of `angle` about `pivot`.
///
/// One expression so the chrome and the shapes cannot disagree: a set's frame is
/// drawn with this affine mid-rotation and every member's new world transform is
/// this affine times its old one.
pub fn turn_about(pivot: Point, angle: f64) -> Affine {
    Affine::translate(pivot.to_vec2()) * Affine::rotate(angle) * Affine::translate(-pivot.to_vec2())
}

/// Rotate a whole selection by `angle` about one shared `pivot`.
///
/// Per node this is [`rotate_node`]. `roots` must be [`build::outermost`], as for
/// [`resize_selection`].
pub fn rotate_selection(
    doc: &Document,
    res: &Resolved,
    roots: &[NodeId],
    pivot: Point,
    angle: f64,
) -> Transaction {
    let mut ops = Vec::new();
    for id in roots {
        ops.extend(rotate_node(doc, res, *id, pivot, angle).0);
    }
    Transaction(ops)
}

/// The angle in radians, clockwise on the page, that the Rotation field shows
/// for a layer of `kind` drawn through `world`: a line's or an arc's from its
/// start to its end, whose direction lives in the endpoint rather than the
/// basis; else the basis's own orientation.
pub fn shown_angle(kind: &NodeKind, world: Affine) -> f64 {
    if let NodeKind::Line { end } | NodeKind::Arc { end, .. } = kind {
        let (a, b) = (world * Point::ZERO, world * *end);
        if (b - a).hypot() > 1e-9 {
            return (b.y - a.y).atan2(b.x - a.x);
        }
    }
    Basis::of(world).orientation.angle
}

/// The left and top of `id`'s box in its parent's space: the box it is drawn
/// with (a group's is its children's) through its own used transform; a layer
/// with no box by its origin. Where a placement by `x`, `y` puts it, and what
/// a reparent answers.
pub fn box_corner(doc: &Document, res: &Resolved, id: NodeId) -> Option<Point> {
    let n = doc.get(id)?;
    let local = res.used_local(doc, id).unwrap_or(n.transform());
    Some(
        crate::query::local_box(doc, res, id)
            .map(|b| crate::geometry::transform_rect(local, b).origin())
            .unwrap_or(local * Point::ZERO),
    )
}

/// `id`'s stored transform moved so [`box_corner`] lands at `x`, `y`, keeping
/// its rotation and scale; a side not given stays where it is.
pub fn placed_at(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    x: Option<f64>,
    y: Option<f64>,
) -> Option<Affine> {
    let corner = box_corner(doc, res, id)?;
    let (x, y) = (x.unwrap_or(corner.x), y.unwrap_or(corner.y));
    Some(Affine::translate((x - corner.x, y - corner.y)) * doc.get(id)?.transform())
}

/// The edit that turns `id` to `angle` radians clockwise on the page, as
/// [`shown_angle`] measures it, about its box's centre, keeping its scale,
/// skew and mirror; `None` when it stands so already. A mirrored layer reads its
/// angle within a quarter turn either side, a half turn being the mirror on the
/// other axis, so its angle is asked modulo a half turn: setting one twice turns
/// nothing the second time.
pub fn turned_to(doc: &Document, res: &Resolved, id: NodeId, angle: f64) -> Option<Transaction> {
    let world = res.world_transform(id)?;
    let kind = doc.get(id)?.kind();
    let mut by = angle - shown_angle(kind, world);
    let line = matches!(kind, NodeKind::Line { .. } | NodeKind::Arc { .. });
    if world.determinant() < 0.0 && !line {
        by -= std::f64::consts::PI * (by / std::f64::consts::PI).round();
    }
    if by.abs() < 1e-9 {
        return None;
    }
    let centre = crate::query::local_box(doc, res, id).map_or(Point::ZERO, |b| b.center());
    let tx = rotate_node(doc, res, id, world * centre, by);
    (!tx.0.is_empty()).then_some(tx)
}

/// Rotate a single node by `angle` radians about `pivot` (world space).
///
/// The result goes through [`split_geometry_scale`]: under a skewed parent
/// `P⁻¹ · R · P` is not a rotation, and storing its scale in the transform would
/// later move the stored size. The `SCALE_NOOP` gate keeps ordinary turns from
/// adding a phantom resize to the undo stack.
pub fn rotate_node(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    pivot: Point,
    angle: f64,
) -> Transaction {
    transform_node(doc, res, id, turn_about(pivot, angle))
}

/// `id` carried by the world-space affine `by`, any scale in it written into the
/// layer's geometry as [`rotate_node`]'s is.
pub fn transform_node(doc: &Document, res: &Resolved, id: NodeId, by: Affine) -> Transaction {
    let Some(node) = doc.get(id) else {
        return Transaction(vec![]);
    };
    let Some(old_world) = res.world_transform(id) else {
        return Transaction(vec![]);
    };
    let parent_world = node
        .parent()
        .and_then(|p| res.world_transform(p))
        .unwrap_or(Affine::IDENTITY);
    let new_world = by * old_world;
    let new_local = parent_world.inverse() * new_world;
    let Some((transform, gx, gy)) = split_geometry_scale(new_local) else {
        return Transaction(vec![]);
    };
    let mut ops = Vec::new();
    if transform.as_coeffs() != res.used_local_of(node).as_coeffs() {
        ops.push(Operation::SetTransform { id, transform });
    }
    if (gx - 1.0).abs() > SCALE_NOOP || (gy - 1.0).abs() > SCALE_NOOP {
        scale_geometry(doc, res, id, gx, gy, Scaling::Geometry, &mut ops);
    }
    Transaction(ops)
}

/// How far a skew may lean: a degree short of the quarter turn at which the matrix
/// stops being invertible. Clamped rather than rejected, so a wild drag pins.
pub const MAX_SKEW: f64 = std::f64::consts::FRAC_PI_2 - 0.017_453_292_519_943_295;

/// Skew step with Shift held: 15°, the same step a rotation snaps to.
const SKEW_SNAP: f64 = std::f64::consts::FRAC_PI_2 / 6.0;

/// Where a side-drag began and where its pointer is now, in one space.
///
/// One argument rather than two adjacent `Point`s, since swapping them negates the
/// lean and compiles.
#[derive(Clone, Copy, Debug)]
pub struct SideDrag {
    /// Where the press landed — the origin the lean is measured from.
    pub press: Point,
    /// Where the pointer is now.
    pub at: Point,
}

impl SideDrag {
    /// The same drag in another space, both points through one transform.
    fn mapped(self, by: Affine) -> Self {
        Self {
            press: by * self.press,
            at: by * self.at,
        }
    }
}

/// The lean a side drag implies for `box_`, as an affine in that box's own
/// space. `None` for a corner handle and for a box too thin to lean.
///
/// Skew is a side gesture only: the dragged side follows the pointer along its
/// length while the opposite side stays put. The offset is measured from `press`,
/// not the box centre, so the first frame of an off-centre drag does not jump; the
/// shear is since the press, so a second gesture starts from zero.
pub fn side_shear(
    box_: Rect,
    handle: Handle,
    drag: SideDrag,
    snap_to_steps: bool,
) -> Option<Affine> {
    let (p, press) = (drag.at, drag.press);
    // The snap lands before the clamp so its top step is a round 75°, not 89°.
    let lean = |offset: f64, span: f64| {
        (span.abs() >= MIN_EXTENT).then(|| {
            let a = (offset / span).atan();
            let a = if snap_to_steps {
                (a / SKEW_SNAP).round() * SKEW_SNAP
            } else {
                a
            };
            a.clamp(-MAX_SKEW, MAX_SKEW)
        })
    };
    let (shear, held) = match handle {
        Handle::Top => (
            build::skew_x(lean(p.x - press.x, box_.min_y() - box_.max_y())?),
            Vec2::new(0.0, box_.max_y()),
        ),
        Handle::Bottom => (
            build::skew_x(lean(p.x - press.x, box_.max_y() - box_.min_y())?),
            Vec2::new(0.0, box_.min_y()),
        ),
        Handle::Left => (
            build::skew_y(lean(p.y - press.y, box_.min_x() - box_.max_x())?),
            Vec2::new(box_.max_x(), 0.0),
        ),
        Handle::Right => (
            build::skew_y(lean(p.y - press.y, box_.max_x() - box_.min_x())?),
            Vec2::new(box_.min_x(), 0.0),
        ),
        _ => return None,
    };
    Some(Affine::translate(held) * shear * Affine::translate(-held))
}

/// Skew a single node by dragging `handle`, in the node's own frame.
///
/// `box_` is the node's local box ([`crate::query::local_box`]). The shear is in the
/// node's own space, so `new_local = old_local · shear` and a container's contents
/// follow; the split afterwards keeps any extent change in the geometry.
pub fn skew_to_handle(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    box_: Rect,
    handle: Handle,
    drag: SideDrag,
    snap_to_steps: bool,
) -> Transaction {
    let Some(node) = doc.get(id) else {
        return Transaction(vec![]);
    };
    let Some(world) = res.world_transform(id) else {
        return Transaction(vec![]);
    };
    let Some(shear) = side_shear(box_, handle, drag.mapped(world.inverse()), snap_to_steps) else {
        return Transaction(vec![]);
    };
    let Some((transform, gx, gy)) = split_geometry_scale(res.used_local_of(node) * shear) else {
        return Transaction(vec![]);
    };
    let mut ops = Vec::new();
    if transform.as_coeffs() != res.used_local_of(node).as_coeffs() {
        ops.push(Operation::SetTransform { id, transform });
    }
    if (gx - 1.0).abs() > SCALE_NOOP || (gy - 1.0).abs() > SCALE_NOOP {
        scale_geometry(doc, res, id, gx, gy, Scaling::Geometry, &mut ops);
    }
    Transaction(ops)
}

/// Apply one world-space `shear` to a whole selection.
///
/// `roots` must be [`build::outermost`], as for [`resize_selection`]. The shear comes
/// from [`side_shear`] so the chrome draws the frame with the same affine.
pub fn skew_selection(
    doc: &Document,
    res: &Resolved,
    roots: &[NodeId],
    shear: Affine,
) -> Transaction {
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
        let Some((transform, gx, gy)) =
            split_geometry_scale(parent_world.inverse() * shear * world)
        else {
            continue;
        };
        if transform.as_coeffs() != res.used_local_of(node).as_coeffs() {
            ops.push(Operation::SetTransform { id: *id, transform });
        }
        if (gx - 1.0).abs() > SCALE_NOOP || (gy - 1.0).abs() > SCALE_NOOP {
            scale_geometry(doc, res, *id, gx, gy, Scaling::Geometry, &mut ops);
        }
    }
    Transaction(ops)
}
