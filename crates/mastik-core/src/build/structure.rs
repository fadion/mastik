//! Structural verbs: grouping, masking, framing and converting containers,
//! booleans, flattening and outlining a layer into a path, and ungrouping.

use crate::document::Document;
use crate::id::{IdSource, NodeId};
use crate::node::{BlendMode, Fill, Node, NodeKind};
use crate::op::{GeometryPatch, OpError, Operation, Transaction};
use crate::resolve::Resolved;
use kurbo::{Affine, Point, RoundedRectRadii, Vec2};
use rustc_hash::FxHashSet;

use super::{
    Placement, baked, baked_size, can_parent, insert_subtrees, is_flex_item, offset_outline,
    outermost, simplify_outline, stroke_ink, subtree_nodes,
};

/// Where a new container lands among `siblings` once `members` have been
/// reparented into it: the topmost member's slot.
///
/// Counts the non-members below the topmost member. It must be `rposition`, not
/// `position`: selecting `back` and `front` of `back`/`mid`/`front` gives
/// `[mid, NEW]`.
fn container_slot(siblings: &[NodeId], members: &FxHashSet<NodeId>) -> Result<usize, OpError> {
    let top = siblings
        .iter()
        .rposition(|c| members.contains(c))
        .ok_or(OpError::MalformedSubtree)?;
    Ok(siblings[..top]
        .iter()
        .filter(|c| !members.contains(c))
        .count())
}

/// Wrap `members` in a new `Group`, preserving their world positions, relative
/// z-order, and the z-position of the topmost member.
///
/// Returns the transaction and the id minted for the group. Members must be
/// siblings; grouping across parents is rejected. The group is created with an
/// identity transform, so each member keeps its local transform, written first
/// where it is drawn ([`baked`]) so a flex or grid member does not jump.
pub fn group(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    members: &[NodeId],
) -> Result<(Transaction, NodeId), OpError> {
    if members.is_empty() {
        return Err(OpError::MalformedSubtree);
    }
    let unique: FxHashSet<NodeId> = members.iter().copied().collect();

    let mut parent = None;
    for id in &unique {
        let node = doc.get(*id).ok_or(OpError::NoSuchNode(*id))?;
        if matches!(node.kind(), NodeKind::Root) {
            return Err(OpError::WrongKindForOp);
        }
        let p = node.parent().ok_or(OpError::CannotModifyRoot)?;
        match parent {
            None => parent = Some(p),
            Some(existing) if existing != p => return Err(OpError::InvalidParent),
            _ => {}
        }
    }
    let parent = parent.expect("non-empty member set");
    let siblings = doc.get(parent).expect("checked above").children().to_vec();

    let ordered: Vec<NodeId> = siblings
        .iter()
        .copied()
        .filter(|c| unique.contains(c))
        .collect();
    let final_index = container_slot(&siblings, &unique)?;

    let group_id = ids.mint();
    let mut ops = Vec::with_capacity(ordered.len() + 2);
    // Append first (always a valid index), reorder once the members are inside.
    ops.push(Operation::CreateNode {
        id: group_id,
        parent,
        index: siblings.len(),
        kind: NodeKind::Group,
        transform: None,
        name: None,
    });
    for (i, member) in ordered.iter().enumerate() {
        ops.push(Operation::Reparent {
            id: *member,
            new_parent: group_id,
            index: i,
        });
        ops.extend(baked(doc, res, *member));
    }
    ops.push(Operation::Reorder {
        id: group_id,
        index: final_index,
    });

    Ok((Transaction(ops), group_id))
}

/// Which of `members` becomes the mask: the key if one is designated, else the
/// bottom-most member that is not a picture, else the bottom-most, among those
/// that [`can_be_mask`] when any can. `None` only when `members` is empty or names
/// nothing in the document.
///
/// A "picture" is an image-filled layer ([`crate::Paint::image_fill`]); masking
/// with it would crop everything to a rectangle. The inspector asks too, to say
/// why its control is dim.
pub fn mask_target(doc: &Document, members: &[NodeId], key: Option<NodeId>) -> Option<NodeId> {
    let unique: FxHashSet<NodeId> = members.iter().copied().collect();
    if let Some(key) = key.filter(|k| unique.contains(k)) {
        return Some(key);
    }
    // Child order is paint order; the selection's is click order.
    let parent = doc.get(*members.first()?)?.parent()?;
    let ordered: Vec<NodeId> = doc
        .get(parent)?
        .children()
        .iter()
        .copied()
        .filter(|c| unique.contains(c))
        .collect();
    let able: Vec<NodeId> = ordered
        .iter()
        .copied()
        .filter(|id| can_be_mask(doc, *id))
        .collect();
    let ordered = if able.is_empty() { ordered } else { able };
    let not_a_picture = |id: &&NodeId| {
        doc.get(**id)
            .is_some_and(|n| n.paint().image_fill().is_none())
    };
    ordered
        .iter()
        .find(not_a_picture)
        .or_else(|| ordered.first())
        .copied()
}

/// Whether `id` may take [`Operation::SetMask`]` { mask: true }`: its kind can
/// mask ([`NodeKind::can_mask`]), and nothing inside it is a frame, since a page
/// is not an outline. The same two refusals `Document::apply` makes.
pub fn can_be_mask(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| n.kind().can_mask()) && !doc.holds_a_frame(id)
}

/// *Use as mask* — make one of `members` the mask for the rest, **wrapping them
/// in a group** when there is more than one. Returns the transaction and the id to
/// select.
///
/// One member takes no group: a lone layer masks the siblings it already has
/// ([`crate::Document::governing_mask`]), and wrapping it would change which.
/// [`mask_target`] picks the mask; it moves to index 0 of the new group (a mask
/// clips what is drawn above it, so designating one is a reorder, not a flag).
pub fn mask(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    members: &[NodeId],
    key: Option<NodeId>,
) -> Result<(Transaction, NodeId), OpError> {
    let unique: FxHashSet<NodeId> = members.iter().copied().collect();
    if unique.is_empty() {
        return Err(OpError::MalformedSubtree);
    }
    let mut parent = None;
    for id in &unique {
        let node = doc.get(*id).ok_or(OpError::NoSuchNode(*id))?;
        let p = node.parent().ok_or(OpError::CannotModifyRoot)?;
        match parent {
            None => parent = Some(p),
            Some(existing) if existing != p => return Err(OpError::InvalidParent),
            _ => {}
        }
    }
    let parent = parent.expect("non-empty member set");
    // Nothing masks inside a boolean; an error rather than a silent no-op.
    if matches!(
        doc.get(parent).map(|n| n.kind()),
        Some(NodeKind::Boolean { .. })
    ) {
        return Err(OpError::WrongKindForOp);
    }
    let ordered: Vec<NodeId> = doc
        .get(parent)
        .ok_or(OpError::NoSuchNode(parent))?
        .children()
        .iter()
        .copied()
        .filter(|c| unique.contains(c))
        .collect();
    let bottom = *ordered.first().ok_or(OpError::MalformedSubtree)?;
    let chosen = mask_target(doc, members, key).ok_or(OpError::MalformedSubtree)?;
    if !doc
        .get(chosen)
        .ok_or(OpError::NoSuchNode(chosen))?
        .kind()
        .can_mask()
    {
        return Err(OpError::WrongKindForOp);
    }
    if doc.holds_a_frame(chosen) {
        return Err(OpError::ArtboardPlacement);
    }

    if unique.len() == 1 {
        // A mask leaves its container's flow, so write it where it is drawn first.
        let mut ops = baked(doc, res, chosen);
        ops.push(Operation::SetMask {
            id: chosen,
            mask: true,
        });
        return Ok((Transaction(ops), chosen));
    }

    let (Transaction(mut ops), group_id) = group(doc, res, ids, members)?;
    if chosen != bottom {
        ops.push(Operation::Reorder {
            id: chosen,
            index: 0,
        });
    }
    ops.push(Operation::SetMask {
        id: chosen,
        mask: true,
    });
    Ok((Transaction(ops), group_id))
}

/// An instance of `main` (a set's default variant, for a set) put on top of
/// `parent`, at the main's own transform, or with its laid-out box centred on the
/// world point `centre` ([`centred_on`]). Answers the edit and the instance; `None`
/// when `main` is gone.
pub fn place_instance(
    doc: &Document,
    ids: &mut IdSource,
    main: NodeId,
    parent: NodeId,
    centre: Option<Point>,
) -> Option<(Transaction, NodeId)> {
    let main = match doc.get(main)? {
        n if n.set().is_some() => crate::kit::default_variant(doc, main)?,
        _ => main,
    };
    let nodes = doc.capture_subtree(main)?;
    let (mut tx, made) = insert_subtrees(
        doc,
        ids,
        &[Placement {
            nodes,
            parent,
            index: None,
        }],
        Vec2::ZERO,
    );
    let instance = *made.first()?;
    if let Some(op) = centre.and_then(|c| centred_on(doc, &tx, instance, c)) {
        tx.0.push(op);
    }
    Some((tx, instance))
}

/// The `SetTransform` that puts `instance`, just inserted by `tx` at its main's own
/// transform, with its box centred on the world point `centre`. Measured by laying
/// out the document `tx` leaves, the one place the copy's box is known whatever the
/// main is: a vendored main is never resolved, a group's box is its children's,
/// and a frame that hugs its content stores the size it was drawn at.
pub fn centred_on(
    doc: &Document,
    tx: &Transaction,
    instance: NodeId,
    centre: Point,
) -> Option<Operation> {
    let mut scratch = doc.clone();
    scratch.apply(tx).ok()?;
    let at = scratch.get(instance)?.transform();
    let res = Resolved::rebuild(&scratch);
    let bounds = res.world_bounds(instance)?;
    // The shift is in world space; the transform is in the parent's.
    let parent = scratch.get(instance)?.parent()?;
    let into = res.world_transform(parent)?.inverse();
    let shift = into * centre - into * bounds.center();
    Some(Operation::SetTransform {
        id: instance,
        transform: Affine::translate(shift) * at,
    })
}

/// The `SetTransform` that puts the left and top of `instance`'s box (any layer
/// `tx` just inserted), at `x`, `y`, as [`crate::edit::position_of`] reads them in
/// the document `tx` leaves; an edge not given stays where it is.
pub fn cornered_at(
    doc: &Document,
    tx: &Transaction,
    instance: NodeId,
    x: Option<f64>,
    y: Option<f64>,
) -> Option<Operation> {
    let mut scratch = doc.clone();
    scratch.apply(tx).ok()?;
    let res = Resolved::rebuild(&scratch);
    Some(Operation::SetTransform {
        id: instance,
        transform: crate::edit::positioned_at(&scratch, &res, instance, x, y)?,
    })
}

/// Move `id`, which `tx` made in `parent` with its box's corner at `at` of
/// `parent`'s own coordinates, to `at` in the frame round it. Only under a plain
/// group do the two differ, and nothing is measured where they do not.
pub fn placed_past_groups(
    doc: &Document,
    res: &Resolved,
    tx: &mut Transaction,
    id: NodeId,
    parent: NodeId,
    at: Point,
) {
    if crate::edit::reference_in(doc, res, parent) != Affine::IDENTITY {
        tx.0.extend(cornered_at(doc, tx, id, Some(at.x), Some(at.y)));
    }
}

/// Why [`make_component`] made nothing.
#[derive(Debug)]
pub enum MakeError {
    /// No layers were given.
    Nothing,
    /// `component::why_not_make`'s rule.
    Not(crate::component::NotMain),
    /// The wrapping frame was refused.
    Frame(OpError),
}

/// *Create component*: one frame or group made a main where it stands, or the
/// outermost of `layers` wrapped in a new frame ([`frame`]) made the main. Answers
/// the edit and the main.
pub fn make_component(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    layers: &[NodeId],
) -> Result<(Transaction, NodeId), MakeError> {
    let layers = outermost(doc, layers);
    if layers.is_empty() {
        return Err(MakeError::Nothing);
    }
    if let Some(why) = crate::component::why_not_make(doc, &layers) {
        return Err(MakeError::Not(why));
    }
    let (mut tx, main) = match layers.as_slice() {
        [one] if crate::component::makes_in_place(doc, *one) => (Transaction(Vec::new()), *one),
        _ => frame(doc, res, ids, &layers).map_err(MakeError::Frame)?,
    };
    tx.0.push(Operation::SetComponent {
        id: main,
        component: true,
    });
    Ok((tx, main))
}

/// The room left between a page's layers and a main [`leave_instance`] moves
/// beside them: the width of a gutter a person leaves between screens.
pub const MAIN_GAP: f64 = 100.0;

/// What `doc` (holding the main `main`, just made inside a frame or group) needs
/// for an instance to take the main's place: an instance put where the main
/// stands, at its index, and the main moved onto its page, [`MAIN_GAP`] right of
/// every layer there with its top at its screen's; what named the main's layers
/// names the instance's copies. Answers the edit, the instance
/// and the main's new world corner; `None` when the main already sits on the page.
pub fn leave_instance(
    doc: &Document,
    ids: &mut IdSource,
    main: NodeId,
) -> Option<(Transaction, NodeId, Point)> {
    let page = doc.page_of(main)?;
    let parent = doc.get(main)?.parent()?;
    if parent == page {
        return None;
    }
    let index = doc
        .get(parent)?
        .children()
        .iter()
        .position(|c| *c == main)?;
    let (mut tx, instance) = place_instance(doc, ids, main, parent, None)?;
    let mut copies = rustc_hash::FxHashMap::default();
    for op in &mut tx.0 {
        if let Operation::InsertSubtree {
            nodes, index: at, ..
        } = op
            && nodes.first().is_some_and(|n| n.id == instance)
        {
            *at = index;
            let moved = doc.capture_subtree(main)?;
            copies.extend(moved.iter().map(|n| n.id).zip(nodes.iter().map(|n| n.id)));
        }
    }
    tx.0.extend(pointed_at_copies(doc, &copies));
    let mut after = doc.clone();
    after.apply(&tx).ok()?;
    let res = Resolved::rebuild(&after);
    let screen = std::iter::successors(Some(main), |id| after.get(*id)?.parent())
        .take_while(|id| *id != page)
        .last()?;
    let right = after
        .get(page)?
        .children()
        .iter()
        .filter_map(|id| res.world_bounds(*id))
        .map(|b| b.x1)
        .reduce(f64::max)?;
    let top = res.world_bounds(screen)?.y0;
    let at = res.world_bounds(main)?;
    let corner = Point::new(right + MAIN_GAP, top);
    let world = Affine::translate(corner - at.origin()) * res.world_transform(main)?;
    let into = res
        .world_transform(page)
        .unwrap_or(Affine::IDENTITY)
        .inverse();
    tx.0.extend(baked(&after, &res, main));
    tx.0.push(Operation::Reparent {
        id: main,
        new_parent: page,
        index: after.get(page)?.children().len(),
    });
    tx.0.push(Operation::SetTransform {
        id: main,
        transform: into * world,
    });
    Some((tx, instance, corner))
}

/// The writes that point every layer outside the moved main at the instance's
/// copies of what it named in the main (`copies`, main layer → copy): its
/// reactions, play target, path tracks and scroll drive, since the instance is what
/// stands in the screen.
fn pointed_at_copies(
    doc: &Document,
    copies: &rustc_hash::FxHashMap<NodeId, NodeId>,
) -> Vec<Operation> {
    let mut f = |id: NodeId| copies.get(&id).copied().unwrap_or(id);
    let mut ops = Vec::new();
    for id in doc.node_ids() {
        let Some(n) = doc.get(id).filter(|_| !copies.contains_key(&id)) else {
            continue;
        };
        let reactions = crate::prototype::map_layers(n.reactions(), &mut f);
        if reactions != n.reactions() {
            ops.push(Operation::SetReactions { id, reactions });
        }
        let play = n.play().map_layers(&mut f);
        if play != *n.play() {
            ops.push(Operation::SetPlay { id, play });
        }
        let tracks: Vec<_> = n
            .tracks()
            .iter()
            .cloned()
            .map(|mut t| {
                t.value.property = t.value.property.map_layers(&mut f);
                t
            })
            .collect();
        if tracks != n.tracks() {
            ops.push(Operation::SetTracks { id, tracks });
        }
        let timeline = n.timeline().map(|t| crate::motion::Timeline {
            drive: t.drive.map_layers(&mut f),
            ..*t
        });
        if timeline.as_ref() != n.timeline() {
            ops.push(Operation::SetTimeline { id, timeline });
        }
    }
    ops
}

/// [`group`]'s sibling: wrap `members` in a new **frame** ([`NodeKind::Artboard`])
/// sized to their union, preserving world positions and z-order
/// ([`container_slot`]). Returns the transaction and the frame's id.
///
/// Created at the union's corner, so every member moves back by that corner
/// (`translate(−origin) · local`, from its used transform; a flex item's size is
/// baked too, [`baked`]). A parent that cannot accept a frame (§5.3) is refused
/// with [`OpError::ArtboardPlacement`]. No background and no clip, so framing
/// changes nothing visible. [`can_frame`] is the question a menu row asks first.
pub fn frame(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    members: &[NodeId],
) -> Result<(Transaction, NodeId), OpError> {
    if members.is_empty() {
        return Err(OpError::MalformedSubtree);
    }
    let unique: FxHashSet<NodeId> = members.iter().copied().collect();

    let mut parent = None;
    for id in &unique {
        let node = doc.get(*id).ok_or(OpError::NoSuchNode(*id))?;
        if matches!(node.kind(), NodeKind::Root) {
            return Err(OpError::WrongKindForOp);
        }
        let p = node.parent().ok_or(OpError::CannotModifyRoot)?;
        match parent {
            None => parent = Some(p),
            Some(existing) if existing != p => return Err(OpError::InvalidParent),
            _ => {}
        }
    }
    let parent = parent.expect("non-empty member set");
    let parent_node = doc.get(parent).ok_or(OpError::NoSuchNode(parent))?;
    if !can_parent(
        parent_node.kind(),
        &NodeKind::Artboard {
            size: kurbo::Size::ZERO,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
    ) || !doc.frame_may_sit_under(parent)
    {
        return Err(OpError::ArtboardPlacement);
    }
    let siblings = parent_node.children().to_vec();

    let ordered: Vec<NodeId> = siblings
        .iter()
        .copied()
        .filter(|c| unique.contains(c))
        .collect();
    let final_index = container_slot(&siblings, &unique)?;

    // Each member's box through its used transform (`world_bounds` would give an
    // axis-aligned box for a rotated member).
    let union = ordered
        .iter()
        .filter_map(|id| {
            let local = crate::query::local_box(doc, res, *id)?;
            Some(crate::geometry::transform_rect(
                res.used_local(doc, *id)?,
                local,
            ))
        })
        .reduce(|a, b| a.union(b))
        .ok_or(OpError::MalformedSubtree)?;
    let origin = union.origin();
    // The floor `create_artboard` uses.
    let size = kurbo::Size::new(union.width().max(1.0), union.height().max(1.0));

    let frame_id = ids.mint();
    let mut ops = Vec::with_capacity(ordered.len() * 2 + 2);
    ops.push(Operation::CreateNode {
        id: frame_id,
        parent,
        index: siblings.len(),
        kind: NodeKind::Artboard {
            size,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(origin.to_vec2())),
        name: None,
    });
    // A new frame clips, and the union is of the members' boxes, not their ink.
    ops.push(Operation::SetClip {
        id: frame_id,
        clip: false,
    });
    for (i, member) in ordered.iter().enumerate() {
        let local = res
            .used_local(doc, *member)
            .ok_or(OpError::NoSuchNode(*member))?;
        ops.push(Operation::Reparent {
            id: *member,
            new_parent: frame_id,
            index: i,
        });
        ops.push(Operation::SetTransform {
            id: *member,
            transform: Affine::translate(-origin.to_vec2()) * local,
        });
        ops.extend(baked_size(doc, res, *member));
    }
    ops.push(Operation::Reorder {
        id: frame_id,
        index: final_index,
    });

    Ok((Transaction(ops), frame_id))
}

/// Turn the `Group` or frame `id` into the other, in its place: a new container
/// of the other kind takes its slot, name and layer settings, its children move
/// in keeping their ids and where they are drawn, and the emptied original goes.
/// Returns the transaction and the new container's id.
///
/// A group becomes a frame of its own box, with no background and no clip, as
/// [`frame`] makes one, so nothing visible changes. A frame becomes a group with
/// its fills on a rectangle under its children and its strokes on one over them,
/// so its look survives; its clip and layout go, the children kept where they were
/// laid. What [`convert_container_refusal`] names is refused.
pub fn convert_container(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    id: NodeId,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    let to_frame = match node.kind() {
        NodeKind::Group => true,
        NodeKind::Artboard { .. } => false,
        _ => return Err(OpError::WrongKindForOp),
    };
    if !can_convert_container(doc, id) {
        return Err(OpError::WrongKindForOp);
    }
    let parent = node.parent().ok_or(OpError::CannotModifyRoot)?;
    let at = doc
        .get(parent)
        .ok_or(OpError::NoSuchNode(parent))?
        .children()
        .iter()
        .position(|c| *c == id)
        .ok_or(OpError::MalformedSubtree)?;
    let local = res.used_local(doc, id).unwrap_or(node.transform());
    let children = node.children().to_vec();
    let new = ids.mint();
    let mut ops = Vec::with_capacity(children.len() * 3 + 12);

    // Where the new container sits in its parent, and what moves each child from
    // the old one's space into it.
    let (kind, transform, shift) = if to_frame {
        if !doc.frame_may_sit_under(parent) {
            return Err(OpError::ArtboardPlacement);
        }
        let union = crate::query::local_box(doc, res, id).ok_or(OpError::EmptyGeometry)?;
        let origin = union.origin().to_vec2();
        let kind = NodeKind::Artboard {
            size: kurbo::Size::new(union.width().max(1.0), union.height().max(1.0)),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        (
            kind,
            local * Affine::translate(origin),
            Affine::translate(-origin),
        )
    } else {
        (NodeKind::Group, local, Affine::IDENTITY)
    };
    // A set pivot stays where it is drawn: a point in the old box, moved into the
    // new container's space and expressed as the new kind keeps one.
    let pivot = node.pivot().and_then(|old| {
        let at =
            shift * crate::geometry::pivot_point(Some(old), crate::query::local_box(doc, res, id)?);
        let size = match &kind {
            NodeKind::Artboard { size, .. } => *size,
            _ => kurbo::Size::ZERO,
        };
        Some(crate::geometry::pivot_for(&kind, size.to_rect(), at))
    });
    ops.push(Operation::CreateNode {
        id: new,
        parent,
        index: at,
        kind,
        transform: Some(transform),
        name: Some(node.name().to_owned()),
    });
    // A new frame clips; a group never did, and an effect past the union would be cut.
    if to_frame {
        ops.push(Operation::SetClip {
            id: new,
            clip: false,
        });
    }
    // The frame's own paint on rectangles of its size: its fills under the
    // children and its strokes over them, the order a frame paints in.
    let paint = node.paint();
    let styles = node.styles();
    let backing = (!to_frame && !paint.fills.is_empty()).then(|| ids.mint());
    let border = (!to_frame && !paint.strokes.is_empty()).then(|| ids.mint());
    // One of those rectangles, with the frame's size, corners and their bindings.
    let paint_rect = |ops: &mut Vec<Operation>, at: NodeId, index: usize, name: &str| {
        let NodeKind::Artboard {
            size,
            corner_radii,
            corner_smoothing,
        } = res.used_kind(doc, id).unwrap_or(node.kind())
        else {
            return;
        };
        ops.push(Operation::CreateNode {
            id: at,
            parent: new,
            index,
            kind: NodeKind::Rect {
                size: *size,
                corner_radii: *corner_radii,
                corner_smoothing: *corner_smoothing,
            },
            transform: None,
            name: Some(name.to_owned()),
        });
        if node.corner_vars() != crate::variable::CornerVars::default() {
            ops.push(Operation::SetCornerVars {
                id: at,
                vars: node.corner_vars(),
            });
        }
        if node.size_vars() != crate::variable::SizeVars::default() {
            ops.push(Operation::SetSizeVars {
                id: at,
                vars: node.size_vars(),
            });
        }
    };
    if let Some(rect) = backing {
        paint_rect(&mut ops, rect, 0, "Background");
        ops.push(Operation::SetFills {
            id: rect,
            fills: paint.fills.clone(),
        });
        if styles.fills.is_some() {
            ops.push(Operation::SetFillStyle {
                id: rect,
                style: styles.fills,
            });
        }
    }
    let base = usize::from(backing.is_some());
    for (i, child) in children.iter().enumerate() {
        let child_local = res
            .used_local(doc, *child)
            .ok_or(OpError::NoSuchNode(*child))?;
        ops.push(Operation::Reparent {
            id: *child,
            new_parent: new,
            index: base + i,
        });
        ops.push(Operation::SetTransform {
            id: *child,
            transform: shift * child_local,
        });
        ops.extend(baked_size(doc, res, *child));
    }
    if let Some(rect) = border {
        paint_rect(&mut ops, rect, base + children.len(), "Border");
        ops.push(Operation::SetStrokes {
            id: rect,
            strokes: paint.strokes.clone(),
        });
        if styles.strokes.is_some() {
            ops.push(Operation::SetStrokeStyle {
                id: rect,
                style: styles.strokes,
            });
        }
    }
    ops.extend(carried_settings(node, new, to_frame));
    if !to_frame {
        ops.extend(handed_tracks(node, new, backing, border));
    }
    // The credit stays with the asset: on a frame's picture when it goes onto the
    // background rectangle, else on the new container.
    if let Some(credit) = &node.credit {
        let picture = backing.filter(|_| paint.image_fill().is_some());
        ops.push(Operation::SetCredit {
            id: picture.unwrap_or(new),
            credit: Some(credit.clone()),
        });
    }
    if pivot.is_some() {
        ops.push(Operation::SetPivot { id: new, pivot });
    }
    ops.extend(users_retargeted(doc, id, new));
    ops.push(Operation::DeleteNode { id });
    Ok((Transaction(ops), new))
}

/// A frame's tracks on its way to group `group`, each on the layer that now
/// holds its field: a fill's on the `backing` rectangle, a stroke's on the
/// `border`, the radius on both, the rest on the group. A width or a height
/// goes, as a group has no box to size.
fn handed_tracks(
    node: &crate::Node,
    group: NodeId,
    backing: Option<NodeId>,
    border: Option<NodeId>,
) -> Vec<Operation> {
    use crate::motion::Property as P;
    let mut on: Vec<(NodeId, Vec<crate::Keyed<crate::motion::Track>>)> = Vec::new();
    let mut put = |id: NodeId, t: &crate::Keyed<crate::motion::Track>| match on
        .iter_mut()
        .find(|(i, _)| *i == id)
    {
        Some((_, list)) => list.push(t.clone()),
        None => on.push((id, vec![t.clone()])),
    };
    for t in node.tracks() {
        match t.property {
            P::Fill(_) | P::StopColor { .. } => backing.into_iter().for_each(|b| put(b, t)),
            P::StrokeColor(_) | P::StrokeWidth(_) | P::TrimStart(_) | P::TrimEnd(_) => {
                border.into_iter().for_each(|b| put(b, t));
            }
            P::Radius => backing.into_iter().chain(border).for_each(|b| put(b, t)),
            P::Width | P::Height => {}
            _ => put(group, t),
        }
    }
    on.into_iter()
        .map(|(id, tracks)| Operation::SetTracks { id, tracks })
        .collect()
}

/// The layer settings [`convert_container`] carries from `node` onto its
/// replacement `new`: each one the new kind holds and `node` set. A frame's layout
/// stays behind on the way to a group, whose children it has already placed.
fn carried_settings(node: &crate::Node, new: NodeId, to_frame: bool) -> Vec<Operation> {
    let mut ops = Vec::new();
    let new_kind = if to_frame {
        NodeKind::Artboard {
            size: kurbo::Size::ZERO,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        }
    } else {
        NodeKind::Group
    };
    if !node.visible() {
        ops.push(Operation::SetVisible {
            id: new,
            visible: false,
        });
    }
    // A frame and a group are offered the same elements.
    if let Some(element) = node.element() {
        ops.push(Operation::SetElement {
            id: new,
            element: Some(element),
        });
    }
    if !node.href().is_empty() {
        ops.push(Operation::SetHref {
            id: new,
            href: node.href().to_string(),
        });
    }
    if let Some(var) = node.visible_var() {
        ops.push(Operation::SetVisibleVar {
            id: new,
            var: Some(var),
        });
    }
    if node.locked() {
        ops.push(Operation::SetLocked {
            id: new,
            locked: true,
        });
    }
    if node.proportions_locked() {
        ops.push(Operation::SetProportionsLocked {
            id: new,
            locked: true,
        });
    }
    if node.opacity() != 1.0 {
        ops.push(Operation::SetOpacity {
            id: new,
            opacity: node.opacity(),
        });
    }
    if let Some(var) = node.opacity_var() {
        ops.push(Operation::SetOpacityVar {
            id: new,
            var: Some(var),
        });
    }
    // Normal on a container isolates it, so only the new kind's default is left out.
    if node.blend() != crate::BlendMode::default_for(&new_kind) {
        ops.push(Operation::SetBlend {
            id: new,
            blend: node.blend(),
        });
    }
    if *node.item() != Default::default() {
        ops.push(Operation::SetLayoutItem {
            id: new,
            item: *node.item(),
        });
    }
    if *node.insets() != Default::default() {
        ops.push(Operation::SetInsets {
            id: new,
            insets: *node.insets(),
        });
    }
    if to_frame && node.display().is_some() {
        ops.push(Operation::SetDisplay {
            id: new,
            display: node.display().cloned(),
        });
        if node.spacing_vars() != crate::variable::SpacingVars::default() {
            ops.push(Operation::SetSpacingVars {
                id: new,
                vars: node.spacing_vars(),
            });
        }
        if node.styles().layout.is_some() {
            ops.push(Operation::SetLayoutStyle {
                id: new,
                style: node.styles().layout,
            });
        }
    }
    if !node.grids().is_empty() {
        ops.push(Operation::SetLayoutGrids {
            id: new,
            grids: node.grids().to_vec(),
        });
    }
    if !node.effects().is_empty() {
        ops.push(Operation::SetEffects {
            id: new,
            effects: node.effects().to_vec(),
        });
    }
    if node.styles().effects.is_some() {
        ops.push(Operation::SetEffectsStyle {
            id: new,
            style: node.styles().effects,
        });
    }
    if !node.exports().is_empty() {
        ops.push(Operation::SetExports {
            id: new,
            exports: node.exports().to_vec(),
        });
    }
    if !node.reactions().is_empty() {
        ops.push(Operation::SetReactions {
            id: new,
            reactions: node.reactions().to_vec(),
        });
    }
    if !node.play().is_empty() {
        ops.push(Operation::SetPlay {
            id: new,
            play: node.play().clone(),
        });
    }
    if to_frame && !node.tracks().is_empty() {
        ops.push(Operation::SetTracks {
            id: new,
            tracks: node.tracks().to_vec(),
        });
    }
    if node.timeline().is_some() {
        ops.push(Operation::SetTimeline {
            id: new,
            timeline: node.timeline().copied(),
        });
    }
    if !node.clock().is_empty() {
        ops.push(Operation::SetClock {
            id: new,
            clock: *node.clock(),
        });
    }
    ops.extend(carried_mask(node, new));
    ops
}

/// Whether [`convert_container`] would take `id`.
pub fn can_convert_container(doc: &Document, id: NodeId) -> bool {
    convert_container_refusal(doc, id).is_none()
}

/// Why [`convert_container`] would refuse `id`, or `None` when it would take it:
/// a group with layers in it or a frame with layers or paint, neither a component
/// set nor a main, in a main or in an instance, whose copies would lose the node
/// they link to. A group becomes a frame only where a frame may sit, and not when
/// it is a mask; a frame becomes a group only when it sets no variable mode, owns
/// no guide, and holds no mask under a border.
pub fn convert_container_refusal(doc: &Document, id: NodeId) -> Option<&'static str> {
    let n = doc.get(id)?;
    match n.kind() {
        NodeKind::Group if n.children().is_empty() => return Some("Nothing inside to frame"),
        NodeKind::Group if n.mask() => return Some("A mask cannot be a frame"),
        NodeKind::Group if !n.parent().is_some_and(|p| doc.frame_may_sit_under(p)) => {
            return Some("A frame cannot sit inside a boolean or a mask");
        }
        NodeKind::Artboard { .. }
            if n.children().is_empty()
                && n.paint().fills.is_empty()
                && n.paint().strokes.is_empty() =>
        {
            return Some("Nothing inside to group");
        }
        // A chart is a frame its description regenerates; a group could not hold it.
        NodeKind::Artboard { .. } if n.chart().is_some() => {
            return Some("A chart stays a frame: flatten it first");
        }
        // Only a frame sets a mode, and dropping it would recolour what it holds.
        NodeKind::Artboard { .. } if !n.modes().is_empty() => {
            return Some("A group cannot set a variable mode");
        }
        // A screen owns its timeline, and a group on the page owns none. A main
        // is refused below for being a main.
        NodeKind::Artboard { .. }
            if !n.component()
                && crate::keying::is_owner(doc, id)
                && (n.timeline().is_some()
                    || subtree_nodes(doc, &[id])
                        .iter()
                        .any(|x| doc.get(*x).is_some_and(|m| !m.tracks().is_empty()))) =>
        {
            return Some("A screen whose layers move stays a frame");
        }
        // A guide is scoped to a frame's box, and a group has none.
        NodeKind::Artboard { .. } if doc.guides().iter().any(|g| g.owner == id) => {
            return Some("A frame with guides stays a frame: move them first");
        }
        // The border becomes a layer above the children, and a mask among them
        // would clip it.
        NodeKind::Artboard { .. }
            if !n.paint().strokes.is_empty()
                && n.children()
                    .iter()
                    .any(|c| doc.get(*c).is_some_and(Node::mask)) =>
        {
            return Some("A bordered frame holding a mask stays a frame");
        }
        NodeKind::Group | NodeKind::Artboard { .. } => {}
        _ => return Some("Only a group or a frame converts"),
    }
    if doc
        .self_and_ancestors(id)
        .filter_map(|a| doc.get(a))
        .any(|a| a.component())
    {
        return Some("A component keeps its kind: its copies link to it");
    }
    if n.set().is_some() || crate::component::instance_root(doc, id).is_some() {
        return Some("A component keeps its kind: its copies link to it");
    }
    None
}

/// Resize the frame `id` to its children's union, keeping each child where it is
/// drawn: the frame moves to the union's corner and takes its size, and every
/// child moves back by that corner, as [`frame`] places a new one. A pinned child's
/// insets follow at commit (`keep_insets`). A slice lends no bounds, and a masked
/// run counts only as far as its mask shows it. A frame its parent's layout
/// places cannot move, so it only grows or shrinks to the union's far corner.
///
/// `None` for anything but a frame without a layout (one with a layout sizes
/// itself, through `fit-content`), a frame with nothing to measure, and a frame
/// that already fits.
pub fn fit_frame(doc: &Document, res: &Resolved, id: NodeId) -> Option<Transaction> {
    let node = doc.get(id)?;
    if !matches!(node.kind(), NodeKind::Artboard { .. })
        || node.display().is_some()
        || doc.is_page(id)
    {
        return None;
    }
    let union = crate::query::children_box(doc, res, node)?;
    // The layout owns a flowed frame's place, so its corner stays where it is.
    let union = match is_flex_item(doc, id) {
        true => kurbo::Rect::new(0.0, 0.0, union.x1, union.y1),
        false => union,
    };
    let size = kurbo::Size::new(union.width().max(1.0), union.height().max(1.0));
    let NodeKind::Artboard { size: now, .. } = res.used_kind(doc, id).unwrap_or(node.kind()) else {
        return None;
    };
    const EPS: f64 = 1e-6;
    if union.origin().to_vec2().hypot() < EPS
        && (size.width - now.width).abs() < EPS
        && (size.height - now.height).abs() < EPS
    {
        return None;
    }
    let origin = union.origin().to_vec2();
    let local = res.used_local(doc, id).unwrap_or(node.transform());
    let mut ops = vec![
        Operation::SetTransform {
            id,
            transform: local * Affine::translate(origin),
        },
        Operation::SetGeometry {
            id,
            geometry: crate::GeometryPatch::Size(size),
        },
    ];
    for child in node.children() {
        let child_local = res.used_local(doc, *child)?;
        ops.push(Operation::SetTransform {
            id: *child,
            transform: Affine::translate(-origin) * child_local,
        });
    }
    Some(Transaction(ops))
}

/// Whether [`frame`] would accept `members`, so a menu row cannot offer what the
/// verb would refuse. It does not ask whether the members' boxes resolve (that
/// needs a [`Resolved`]); [`frame`] reports that.
pub fn can_frame(doc: &Document, members: &[NodeId]) -> bool {
    let mut parent = None;
    for id in members {
        let Some(node) = doc.get(*id) else {
            return false;
        };
        // Redundant with the `let else` below (`Root` is the only parentless node).
        if matches!(node.kind(), NodeKind::Root) {
            return false;
        }
        let Some(p) = node.parent() else {
            return false;
        };
        if *parent.get_or_insert(p) != p {
            return false;
        }
    }
    let Some((parent_id, parent)) = parent.and_then(|p| Some((p, doc.get(p)?))) else {
        return false;
    };
    can_parent(
        parent.kind(),
        &NodeKind::Artboard {
            size: kurbo::Size::ZERO,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
    ) && doc.frame_may_sit_under(parent_id)
}

/// The operations that give container `id`, its children placed by hand, a flex
/// layout read from where they sit: the direction they spread along, the mean gap
/// between them, the padding a frame leaves around them and the cross alignment
/// they share, with the in-flow children reordered left to right or top to bottom.
/// `None` when `id` is not a container or already has a layout.
///
/// A flow holds one gap, so only evenly spaced children stay where they are:
/// uneven ones are re-spaced at the mean, overlapping ones laid end to end.
///
/// A group's box starts at its origin, so a group is moved to its children's
/// corner and every child back by it. No reorder when a child is a mask, which
/// masks what is above it.
pub fn flex_from_placement(doc: &Document, res: &Resolved, id: NodeId) -> Option<Vec<Operation>> {
    use crate::container::{AlignItems, Display, Flex, FlexDirection};
    let node = doc.get(id)?;
    if node.display().is_some() || !crate::container::is_container(node.kind()) {
        return None;
    }
    let view = crate::resolve::DocView(doc);
    // Each in-flow child's slot: its unrotated box where the layout would place it.
    let mut slots: Vec<(NodeId, kurbo::Rect)> = node
        .children()
        .iter()
        .filter(|c| crate::container::in_flow(&view, **c))
        .filter_map(|c| {
            let bx = crate::query::local_box(doc, res, *c)?;
            let at = crate::container::slot_of(res.used_local(doc, *c)?, bx);
            Some((*c, kurbo::Rect::from_origin_size(at, bx.size())))
        })
        .collect();
    let union = slots.iter().map(|(_, r)| *r).reduce(|a, b| a.union(b));
    let centres = |f: fn(Point) -> f64| {
        let c: Vec<f64> = slots.iter().map(|(_, r)| f(r.center())).collect();
        c.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - c.iter().copied().fold(f64::INFINITY, f64::min)
    };
    let row = slots.len() < 2 || centres(|p| p.x) >= centres(|p| p.y);
    // (start, end) along the main axis and across it.
    let main = |r: &kurbo::Rect| if row { (r.x0, r.x1) } else { (r.y0, r.y1) };
    let cross = |r: &kurbo::Rect| if row { (r.y0, r.y1) } else { (r.x0, r.x1) };
    slots.sort_by(|a, b| {
        let key = |r: &kurbo::Rect| (main(r).0, cross(r).0);
        key(&a.1)
            .partial_cmp(&key(&b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let gaps: Vec<f64> = slots
        .windows(2)
        .map(|w| main(&w[1].1).0 - main(&w[0].1).1)
        .collect();
    let gap = match gaps.len() {
        0 => 0.0,
        n => (gaps.iter().sum::<f64>() / n as f64).max(0.0).round(),
    };
    let shared = |f: &dyn Fn(&kurbo::Rect) -> f64| {
        let first = slots.first().map(|(_, r)| f(r));
        first.is_some_and(|v| slots.iter().all(|(_, r)| (f(r) - v).abs() < 0.5))
    };
    let align_items = if shared(&|r| cross(r).0) {
        AlignItems::Start
    } else if shared(&|r| (cross(r).0 + cross(r).1) / 2.0) {
        AlignItems::Center
    } else if shared(&|r| cross(r).1) {
        AlignItems::End
    } else {
        AlignItems::Start
    };
    let mut ops = Vec::new();
    // A frame's padding against the box it is laid out at, which its parent's
    // layout may have stretched past the size it stores.
    let padding = match (res.used_kind(doc, id).unwrap_or(node.kind()), union) {
        (NodeKind::Artboard { size, .. }, Some(u)) => {
            [u.y0, size.width - u.x1, size.height - u.y1, u.x0].map(|p| p.max(0.0).round())
        }
        // A group in its parent's flow is placed there whatever it stores.
        (NodeKind::Group, Some(u)) if u.origin() != Point::ZERO && !is_flex_item(doc, id) => {
            let by = u.origin().to_vec2();
            ops.push(Operation::SetTransform {
                id,
                transform: node.transform() * Affine::translate(by),
            });
            for c in node.children() {
                let Some(child) = doc.get(*c) else { continue };
                let local = res.used_local(doc, *c).unwrap_or(child.transform());
                ops.push(Operation::SetTransform {
                    id: *c,
                    transform: Affine::translate(-by) * local,
                });
            }
            [0.0; 4]
        }
        _ => [0.0; 4],
    };
    let has_mask = node
        .children()
        .iter()
        .any(|c| doc.get(*c).is_some_and(|n| n.mask()));
    if !has_mask {
        // The in-flow children take the places they held, in their new order.
        let mut order = slots.iter().map(|(c, _)| *c);
        let next: Vec<NodeId> = node
            .children()
            .iter()
            .map(|c| match slots.iter().any(|(s, _)| s == c) {
                true => order.next().unwrap_or(*c),
                false => *c,
            })
            .collect();
        if next != node.children() {
            for (index, c) in next.iter().enumerate() {
                ops.push(Operation::Reorder { id: *c, index });
            }
        }
    }
    ops.push(Operation::SetDisplay {
        id,
        display: Some(Display::Flex(Flex {
            direction: if row {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            },
            align_items,
            row_gap: if row { 0.0 } else { gap },
            column_gap: if row { gap } else { 0.0 },
            padding,
            ..Flex::default()
        })),
    });
    Some(ops)
}

/// Wrap `members` in a [`NodeKind::Boolean`] container performing `op`.
///
/// Shaped like [`group`], with three differences:
///
/// - Two members minimum: a boolean of one shape is that shape.
/// - Text is refused: it has no outline, and converting silently ([`outline_text`])
///   would take a one-way door for the user. A slice has none either, and would
///   lend the result its empty paint.
/// - The result inherits the bottom member's paint, since a fresh container has no
///   fills and would draw nothing.
///
/// `key` is the member placed at the bottom (`Subtract`'s base and the paint
/// source). `Subtract` only: the other operations fold commutatively, so
/// reordering would change the layer list and not the shape.
pub fn boolean(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    members: &[NodeId],
    op: crate::node::BoolOp,
    key: Option<NodeId>,
) -> Result<(Transaction, NodeId), OpError> {
    let unique: FxHashSet<NodeId> = members.iter().copied().collect();
    if unique.len() < 2 {
        return Err(OpError::WrongKindForOp);
    }

    let mut parent = None;
    for id in &unique {
        let node = doc.get(*id).ok_or(OpError::NoSuchNode(*id))?;
        if matches!(
            node.kind(),
            NodeKind::Artboard { .. }
                | NodeKind::Root
                | NodeKind::Text { .. }
                | NodeKind::Slice { .. }
        ) {
            return Err(OpError::WrongKindForOp);
        }
        // A group holding a frame would carry it into an operand; refuse before `apply` does.
        if doc.holds_a_frame(*id) {
            return Err(OpError::ArtboardPlacement);
        }
        let p = node.parent().ok_or(OpError::CannotModifyRoot)?;
        match parent {
            None => parent = Some(p),
            Some(existing) if existing != p => return Err(OpError::InvalidParent),
            _ => {}
        }
    }
    let parent = parent.expect("non-empty member set");
    let siblings = doc.get(parent).expect("checked above").children().to_vec();

    // Z-order is the operand order: index 0 is `Subtract`'s base.
    let mut ordered: Vec<NodeId> = siblings
        .iter()
        .copied()
        .filter(|c| unique.contains(c))
        .collect();
    if op == crate::node::BoolOp::Subtract
        && let Some(key) = key
        && let Some(at) = ordered.iter().position(|c| *c == key)
    {
        let key = ordered.remove(at);
        ordered.insert(0, key);
    }
    let final_index = container_slot(&siblings, &unique)?;

    let bool_id = ids.mint();
    let mut ops = Vec::with_capacity(ordered.len() + 4);
    ops.push(Operation::CreateNode {
        id: bool_id,
        parent,
        index: siblings.len(),
        kind: NodeKind::Boolean { op },
        transform: None,
        name: None,
    });
    // No fill rule: `Node::fill_rule` derives it from the operation.
    let base = paint_source(doc, ordered[0]).expect("checked above");
    ops.extend(carried_paint(base, bool_id));
    for (i, member) in ordered.iter().enumerate() {
        ops.push(Operation::Reparent {
            id: *member,
            new_parent: bool_id,
            index: i,
        });
        ops.extend(baked(doc, res, *member));
    }
    ops.push(Operation::Reorder {
        id: bool_id,
        index: final_index,
    });
    Ok((Transaction(ops), bool_id))
}

/// Change which operation a `Boolean` container performs, leaving its children
/// and its paint alone (a kind edit, not a rebuild, so styling survives).
pub fn set_boolean_op(
    doc: &Document,
    id: NodeId,
    op: crate::node::BoolOp,
) -> Result<Transaction, OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    match node.kind() {
        NodeKind::Boolean { op: current } if *current == op => Ok(Transaction(Vec::new())),
        NodeKind::Boolean { .. } => {
            let mut ops = vec![Operation::SetGeometry {
                id,
                geometry: crate::GeometryPatch::BoolOp(op),
            }];
            // Rename only a name we gave it ("Badge 2" stays the user's).
            if crate::naming::is_boolean_label(node.name()) {
                // The number comes across so flipping back and forth does not walk
                // it; the container is excluded from `taken` for the same reason.
                let parent = node.parent().unwrap_or(id);
                let taken = doc.child_names(parent, &[id]);
                let from = crate::naming::numbered(node.name()).map_or(1, |(_, n)| n);
                ops.push(Operation::SetName {
                    id,
                    name: crate::naming::free_name(&taken, op.label(), from),
                });
            }
            Ok(Transaction(ops))
        }
        _ => Err(OpError::WrongKindForOp),
    }
}

/// Replace a selection with the single `Path` its outlines add up to (§9.4).
///
/// The one destructive shape operation: flattening throws the operands away and
/// keeps the answer.
///
/// - One boolean: its derived outline in its own local space, keeping its
///   transform, paint, name and opacity.
/// - Two or more layers: their union in the parent's space; groups and booleans
///   contribute through [`Resolved::operand_path`].
///
/// - One mirrored path: the same outline with its mirror axes dropped.
///
/// Any other single layer is refused (that is [`outline`]). Text is refused for
/// [`boolean`]'s reason.
pub fn flatten(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    members: &[NodeId],
) -> Result<(Transaction, NodeId), OpError> {
    match outermost(doc, members).as_slice() {
        [] => Err(OpError::WrongKindForOp),
        [one] if is_mirrored_path(doc, *one) => Ok((flatten_mirror(doc, *one)?, *one)),
        [one] => flatten_boolean(doc, res, ids, *one),
        many => flatten_union(doc, res, ids, many),
    }
}

/// Whether `id` is a path mirrored across its own axes (`crate::symmetry`): what
/// [`flatten`] takes alone, besides a boolean.
pub fn is_mirrored_path(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| matches!(n.kind(), NodeKind::Path { mirror, .. } if !mirror.is_none()))
}

/// A mirrored path made plain: the same outline, its axes dropped, so point
/// editing no longer keeps it symmetric.
fn flatten_mirror(doc: &Document, id: NodeId) -> Result<Transaction, OpError> {
    let Some(NodeKind::Path {
        path, corner_radii, ..
    }) = doc.get(id).map(Node::kind)
    else {
        return Err(OpError::WrongKindForOp);
    };
    Ok(Transaction(vec![Operation::SetGeometry {
        id,
        geometry: GeometryPatch::Path {
            path: path.clone(),
            corner_radii: corner_radii.clone(),
            mirror: Some(crate::symmetry::PathMirror::NONE),
        },
    }]))
}

/// One boolean, replaced in place by its own result.
fn flatten_boolean(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    id: NodeId,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    if !matches!(node.kind(), NodeKind::Boolean { .. }) {
        return Err(OpError::WrongKindForOp);
    }
    // The `failed` mark, not this thread's counter: the cache was filled on an earlier pass.
    let path = match res.boolean_path(id).cloned() {
        Some(path) => path,
        None if res.boolean_failed(id) => return Err(OpError::BooleanAbandoned),
        None => return Err(OpError::EmptyGeometry),
    };
    replace_with_path(doc, ids, id, path)
}

/// Whether [`outline`] would produce a layer *different* from the one it replaces.
///
/// A rect, ellipse, polygon, star, line, spiral or arc has an outline that is not already a
/// `Path`; a `Path` has one only while its corner radii are still in the model.
/// Refused: a `Boolean` ([`flatten`]'s), a `Group`, an `Artboard`, and `Text`
/// ([`outline_text`], which needs the resolved layout).
pub fn can_outline(kind: &NodeKind) -> bool {
    match kind {
        NodeKind::Rect { .. }
        | NodeKind::Ellipse { .. }
        | NodeKind::Polygon { .. }
        | NodeKind::Star { .. }
        | NodeKind::Line { .. }
        | NodeKind::Spiral { .. }
        | NodeKind::Arc { .. } => true,
        // Keep `any(> 0)`: `all(<= 0)` is not its negation because `NaN` fails both.
        NodeKind::Path { corner_radii, .. } => corner_radii.iter().any(|r| *r > 0.0),
        NodeKind::Root
        | NodeKind::Group
        | NodeKind::Artboard { .. }
        | NodeKind::Text { .. }
        | NodeKind::Boolean { .. }
        | NodeKind::Slice { .. } => false,
    }
}

/// Replace one shape with the `Path` its own outline traces — *Outline shape*
/// (§9.4). A separate verb from [`flatten`]; they share only [`replace_with_path`].
///
/// Takes a [`Resolved`] for the kind the node is drawn with: a shape a container
/// stretched has a size its stored kind does not hold, and a path cannot stretch
/// afterwards. The radii are baked into the geometry, not carried (they are
/// indexed by anchor).
pub fn outline(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    id: NodeId,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    if !can_outline(node.kind()) {
        return Err(OpError::WrongKindForOp);
    }
    let kind = res.used_kind(doc, id).unwrap_or(node.kind());
    let path = crate::geometry::local_path(kind).ok_or(OpError::EmptyGeometry)?;
    replace_with_path(doc, ids, id, path)
}

/// Replace a `Text` layer with the `Path` its glyphs and decoration bands trace —
/// *Convert to path* (`docs/context-menus.md` §5.6). Text drawn in one ink is one
/// path; text whose runs or bands draw in their own colours is a group of paths,
/// one per ink, as Illustrator's *Create Outlines* leaves it.
///
/// Takes a [`Resolved`] for the shaping; `text::outline_by_ink` yields contours
/// already in local coordinates. A one-way door; undo is the way back. Nothing to
/// trace is refused with `EmptyGeometry`, since an empty `Path` would never be
/// selectable.
pub fn outline_text(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    id: NodeId,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    if !matches!(node.kind(), NodeKind::Text { .. }) {
        return Err(OpError::WrongKindForOp);
    }
    let layout = res.text_layout(id).ok_or(OpError::EmptyGeometry)?;
    let mut parts = crate::text::outline_by_ink(layout).into_iter();
    let Some((ink, path)) = parts.next() else {
        return Err(OpError::EmptyGeometry);
    };
    let (Transaction(ops), p) = replace_with_path(doc, ids, id, path)?;
    // The ink box is not the text's layout box; with several inks the pivot
    // goes to the group, which shares the text's local space too.
    let ops = with_pivot_kept(ops, p, pivot_kept(doc, res, id));
    let solid = |c: peniko::Color| {
        crate::item::keyed_by_position([Fill {
            brush: crate::Brush::Solid(c).into(),
            visible: true,
        }])
    };
    // The bottom part in its own colour takes that, not the node's fills.
    let recolour = |ops: Vec<Operation>| -> Vec<Operation> {
        let Some(c) = ink else { return ops };
        let mut ops: Vec<Operation> = ops
            .into_iter()
            .filter(|op| !matches!(op, Operation::SetFills { id, .. } | Operation::SetFillStyle { id, .. } if *id == p))
            .collect();
        ops.insert(
            1,
            Operation::SetFills {
                id: p,
                fills: solid(c),
            },
        );
        ops
    };
    let rest: Vec<(Option<peniko::Color>, kurbo::BezPath)> = parts.collect();
    if rest.is_empty() {
        // Recoloured, the path's one fill is the run's colour, which the text's
        // fill tracks never animated: they go, as on a path of a run's ink below.
        let mut ops = recolour(ops);
        if ink.is_some() {
            for op in &mut ops {
                if let Operation::SetTracks { id, tracks } = op
                    && *id == p
                {
                    tracks.retain(|t| {
                        !matches!(
                            t.property,
                            crate::motion::Property::Fill(_)
                                | crate::motion::Property::StopColor { .. }
                        )
                    });
                }
            }
        }
        return Ok((Transaction(ops), p));
    }
    // Several inks: a group in the text's place carries what is the layer's
    // (transform, opacity, effects, mask, layout place, reactions…); each path in
    // it keeps only the paint.
    let g = ids.mint();
    let paint_of_path = |op: &Operation| {
        matches!(
            op,
            Operation::SetFills { .. }
                | Operation::SetStrokes { .. }
                | Operation::SetFillStyle { .. }
                | Operation::SetStrokeStyle { .. }
                | Operation::SetFillRule { .. }
                | Operation::SetBrush { .. }
        )
    };
    let mut out = Vec::with_capacity(ops.len() + 3 * rest.len() + 2);
    let mut paths = Vec::new();
    let mut tracks = Vec::new();
    for op in recolour(ops) {
        match op {
            Operation::SetTracks {
                id: made,
                tracks: t,
            } if made == p => tracks = t,
            Operation::CreateNode {
                id: made,
                parent,
                index,
                kind,
                transform,
                name,
            } if made == p => {
                out.push(Operation::CreateNode {
                    id: g,
                    parent,
                    index,
                    kind: NodeKind::Group,
                    transform,
                    name: name.clone(),
                });
                paths.push(Operation::CreateNode {
                    id: p,
                    parent: g,
                    index: 0,
                    kind,
                    transform: None,
                    name,
                });
            }
            Operation::Reorder { id: made, index } if made == p => {
                out.push(Operation::Reorder { id: g, index });
            }
            op if op.overwrites() == Some(p) && !paint_of_path(&op) => {
                out.push(op.retargeted(g).unwrap_or(op));
            }
            op if op.overwrites() == Some(p) => paths.push(op),
            op => out.push(op),
        }
    }
    // The paths painted in the node's own fills, which its fill tracks name.
    let mut in_node_fills: Vec<NodeId> = ink.is_none().then_some(p).into_iter().collect();
    let mut all_paths = vec![p];
    for (i, (c, path)) in rest.into_iter().enumerate() {
        let q = ids.mint();
        all_paths.push(q);
        if c.is_none() {
            in_node_fills.push(q);
        }
        paths.push(Operation::CreateNode {
            id: q,
            parent: g,
            index: i + 1,
            kind: NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: Some(node.name().to_string()),
        });
        let fills = match c {
            Some(c) => solid(c),
            None => node.paint().fills.clone(),
        };
        paths.push(Operation::SetFills { id: q, fills });
        if c.is_none() && node.styles().fills.is_some() {
            paths.push(Operation::SetFillStyle {
                id: q,
                style: node.styles().fills,
            });
        }
        if !node.paint().strokes.is_empty() {
            paths.push(Operation::SetStrokes {
                id: q,
                strokes: node.paint().strokes.clone(),
            });
        }
        if node.styles().strokes.is_some() {
            paths.push(Operation::SetStrokeStyle {
                id: q,
                style: node.styles().strokes,
            });
        }
        if node.fill_rule() != crate::node::FillRule::default() {
            paths.push(Operation::SetFillRule {
                id: q,
                rule: node.fill_rule(),
            });
        }
    }
    // A fill's track goes to each path in the node's fills, a stroke's to every
    // path (each carries the strokes); the rest is the layer's, on the group.
    let (mut on_group, mut on_fills, mut on_strokes) = (Vec::new(), Vec::new(), Vec::new());
    for t in tracks {
        use crate::motion::Property as P;
        match t.property {
            P::Fill(_) | P::StopColor { .. } => on_fills.push(t),
            P::StrokeColor(_) | P::StrokeWidth(_) | P::TrimStart(_) | P::TrimEnd(_) => {
                on_strokes.push(t);
            }
            _ => on_group.push(t),
        }
    }
    if !on_group.is_empty() {
        out.push(Operation::SetTracks {
            id: g,
            tracks: on_group,
        });
    }
    for q in all_paths {
        let tracks: Vec<_> = on_strokes
            .iter()
            .chain(on_fills.iter().filter(|_| in_node_fills.contains(&q)))
            .cloned()
            .collect();
        if !tracks.is_empty() {
            paths.push(Operation::SetTracks { id: q, tracks });
        }
    }
    // The paths right after the group is made, before anything that reads it.
    out.splice(1..1, paths);
    Ok((Transaction(out), g))
}

/// The outline the `Path` node `id` draws — its corner radii applied — or the error
/// the path operations below refuse with.
fn drawn_path(doc: &Document, id: NodeId) -> Result<kurbo::BezPath, OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    if !matches!(node.kind(), NodeKind::Path { .. }) {
        return Err(OpError::WrongKindForOp);
    }
    crate::geometry::local_path(node.kind())
        .filter(|p| !p.elements().is_empty())
        .ok_or(OpError::EmptyGeometry)
}

/// Write `path` into `id` with no corner radii: both operations below bake the radii
/// into the curves, since the new anchors are not the ones the radii were on.
fn reshaped(id: NodeId, path: kurbo::BezPath) -> Transaction {
    Transaction(vec![Operation::SetGeometry {
        id,
        geometry: GeometryPatch::Path {
            path,
            corner_radii: Vec::new(),
            mirror: None,
        },
    }])
}

/// *Simplify*: the path `id` draws, refitted with as few curves as stay within
/// [`SIMPLIFY_ACCURACY`](super::SIMPLIFY_ACCURACY) of it, keeping turns sharper than
/// [`SIMPLIFY_CORNER_DEG`](super::SIMPLIFY_CORNER_DEG) as
/// corners. Empty when the refit has no fewer segments than the path already has.
pub fn simplify_path(doc: &Document, id: NodeId) -> Result<Transaction, OpError> {
    let fitted = simplify_outline(&drawn_path(doc, id)?);
    let NodeKind::Path { path: stored, .. } = doc.get(id).map(Node::kind).expect("checked") else {
        unreachable!("drawn_path checked the kind");
    };
    if fitted.segments().count() >= stored.segments().count() {
        return Ok(Transaction::default());
    }
    Ok(reshaped(id, fitted))
}

/// *Offset path* on the path `id` draws, read with the node's fill rule, as
/// [`offset_outline`] offsets it.
pub fn offset_path(doc: &Document, id: NodeId, distance: f64) -> Result<Transaction, OpError> {
    let path = drawn_path(doc, id)?;
    if distance == 0.0 {
        return Ok(Transaction::default());
    }
    let rule = doc.get(id).map(Node::fill_rule).unwrap_or_default();
    Ok(reshaped(id, offset_outline(&path, distance, rule)?))
}

/// Whether *Outline stroke* has something to turn into a shape: a shape, path or
/// boolean with a visible stroke no live brush hides. A frame (whose children would
/// be lost), a group and text are refused, and so is a mask that would be grouped.
pub fn can_outline_stroke(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| {
        // A live brush drawing in the strokes' place hides them: the ink on screen
        // is the brush's, which *Bake brush* outlines.
        let strokes = if crate::live_brush::hides_strokes(doc, id) {
            0
        } else {
            n.paint().strokes.iter().filter(|s| s.visible).count()
        };
        let grouped = strokes > 1 || n.paint().fills.iter().any(|f| f.visible);
        !matches!(
            n.kind(),
            NodeKind::Root | NodeKind::Group | NodeKind::Artboard { .. } | NodeKind::Text { .. }
        ) && strokes > 0
            // Grouped, a mask would mask its own stroke paths and stop masking
            // the siblings above it.
            && !(n.mask() && grouped)
    })
}

/// *Outline stroke*: each visible stroke of `id` becomes a `Path` filled with that
/// stroke's paint, its ink as drawn — width, alignment, sides, caps, joins and
/// dashes ([`stroke_ink`]).
///
/// A layer with no visible fill and one stroke is replaced by that path, which
/// keeps everything about the layer but its geometry and paint. Otherwise the
/// layer, stripped of its strokes, and the stroke paths above it go into a new group
/// in its slot; the group takes the layer's effects, visibility and opacity, bound
/// or not, which composite over both. A layer with no visible fill is not kept.
/// Returns the transaction and the layer to select.
pub fn outline_stroke(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    id: NodeId,
) -> Result<(Transaction, NodeId), OpError> {
    if !can_outline_stroke(doc, id) {
        return Err(OpError::WrongKindForOp);
    }
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    let kind = res.used_kind(doc, id).unwrap_or(node.kind());
    let shape = res.local_path(doc, id).ok_or(OpError::EmptyGeometry)?;
    let drawn = doc.resolved_paint(id, node.paint());
    let mut inks: Vec<(kurbo::BezPath, crate::BrushSource, crate::ItemId)> = Vec::new();
    for (s, d) in node.paint().strokes.iter().zip(&drawn.strokes) {
        match stroke_ink(kind, &shape, &d.value, node.fill_rule()) {
            _ if !s.visible => {}
            Some(ink) => inks.push((ink, s.value.brush.clone(), s.id)),
            // A stroke with a width that leaves no ink is refused rather than
            // removed from the layer with nothing in its place.
            None if d.value.width > 0.0 => return Err(OpError::EmptyGeometry),
            None => {}
        }
    }
    if inks.is_empty() {
        return Err(OpError::EmptyGeometry);
    }
    let filled = |brush: crate::BrushSource| {
        crate::item::keyed_by_position([Fill {
            brush,
            visible: true,
        }])
    };
    let has_fill = node.paint().fills.iter().any(|f| f.visible);
    if !has_fill && inks.len() == 1 {
        let (ink, brush, stroke) = inks.into_iter().next().expect("one ink");
        let (Transaction(ops), made) = replace_with_path(doc, ids, id, ink)?;
        let mut tx = Transaction(with_pivot_kept(ops, made, pivot_kept(doc, res, id)));
        // The fills and strokes are repainted below, so their style links go: the
        // commit would otherwise write the styles' lists back over the ink.
        tx.0.retain(|op| {
            !matches!(op, Operation::SetFillStyle { id, .. }
                | Operation::SetStrokeStyle { id, .. } if *id == made)
        });
        // And so do the tracks naming them: the stroke's colour becomes the
        // path's fill's.
        for op in &mut tx.0 {
            if let Operation::SetTracks { id, tracks } = op
                && *id == made
            {
                *tracks = tracks
                    .iter()
                    .filter_map(|t| stroke_track_as_fill(t, stroke).or_else(|| kept_by_ink(t)))
                    .collect();
            }
        }
        tx.0.push(Operation::SetFills {
            id: made,
            fills: filled(brush),
        });
        tx.0.push(Operation::SetStrokes {
            id: made,
            strokes: Vec::new(),
        });
        if node.fill_rule() != crate::node::FillRule::NonZero {
            tx.0.push(Operation::SetFillRule {
                id: made,
                rule: crate::node::FillRule::NonZero,
            });
        }
        return Ok((tx, made));
    }

    if node.mask() {
        return Err(OpError::WrongKindForOp);
    }
    let (mut tx, g) = group(doc, res, ids, &[id])?;
    let local = res.used_local(doc, id).unwrap_or(node.transform());
    // The paths share the layer's transform and local space, so a turn or scale
    // track handed to them turns about the layer's pivot, not their own ink's centre.
    let pivot = pivot_kept(doc, res, id);
    let mut paths = Vec::with_capacity(inks.len());
    for (i, (ink, brush, stroke)) in inks.into_iter().enumerate() {
        let made = ids.mint();
        paths.push((stroke, made));
        tx.0.push(Operation::CreateNode {
            id: made,
            parent: g,
            index: i + 1,
            kind: NodeKind::Path {
                path: ink,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            transform: Some(local),
            name: Some(format!("{} stroke", node.name())),
        });
        tx.0.push(Operation::SetFills {
            id: made,
            fills: filled(brush),
        });
        if pivot.is_some() {
            tx.0.push(Operation::SetPivot { id: made, pivot });
        }
    }
    tx.0.push(Operation::SetName {
        id: g,
        name: node.name().to_string(),
    });
    if !node.effects().is_empty() {
        tx.0.push(Operation::SetEffects {
            id: g,
            effects: node.effects().to_vec(),
        });
        tx.0.push(Operation::SetEffects {
            id,
            effects: Vec::new(),
        });
    }
    // Visibility and opacity composite over the stroke paths too, so they move
    // to the group, a binding with its literal.
    if !node.visible() || node.visible_var().is_some() {
        tx.0.push(Operation::SetVisible {
            id: g,
            visible: node.visible(),
        });
        if let Some(var) = node.visible_var() {
            tx.0.push(Operation::SetVisibleVar {
                id: g,
                var: Some(var),
            });
            tx.0.push(Operation::SetVisibleVar { id, var: None });
        }
        tx.0.push(Operation::SetVisible { id, visible: true });
    }
    if node.opacity_var().is_some() || node.opacity() != 1.0 {
        tx.0.push(Operation::SetOpacity {
            id: g,
            opacity: node.opacity(),
        });
        if let Some(var) = node.opacity_var() {
            tx.0.push(Operation::SetOpacityVar {
                id: g,
                var: Some(var),
            });
            tx.0.push(Operation::SetOpacityVar { id, var: None });
        }
        tx.0.push(Operation::SetOpacity { id, opacity: 1.0 });
    }
    // So does the blend mode: the group, set to it, isolates the two parts and
    // blends them as one layer.
    if node.blend() != crate::BlendMode::Normal {
        tx.0.push(Operation::SetBlend {
            id: g,
            blend: node.blend(),
        });
        tx.0.push(Operation::SetBlend {
            id,
            blend: crate::BlendMode::Normal,
        });
    }
    tx.0.extend(outlined_tracks(node, g, &paths, has_fill));
    if has_fill {
        tx.0.push(Operation::SetStrokes {
            id,
            strokes: Vec::new(),
        });
    } else {
        // The stroke paths are the same asset, so the group takes the credit.
        tx.0.extend(carried_credit(doc, &[id], g));
        tx.0.push(Operation::DeleteNode { id });
    }
    Ok((tx, g))
}

/// The tracks of `node`, outlined into group `group` holding it (when it
/// `stays`, for its fills) and one path per stroke in `paths`, each on the layer
/// that now holds its field: what composites the whole (opacity, visibility, the
/// effects) on the group, the move on the layer and every path, a stroke's colour
/// on its path's fill, the rest on the layer. A stroke's width or trim goes, its
/// ink baked.
fn outlined_tracks(
    node: &crate::Node,
    group: NodeId,
    paths: &[(crate::ItemId, NodeId)],
    stays: bool,
) -> Vec<Operation> {
    use crate::motion::Property as P;
    if node.tracks().is_empty() {
        return Vec::new();
    }
    let (mut on_layer, mut on_group) = (Vec::new(), Vec::new());
    let mut on_paths = vec![Vec::new(); paths.len()];
    for t in node.tracks() {
        match t.property {
            P::X | P::Y | P::Rotation | P::ScaleX | P::ScaleY => {
                on_layer.push(t.clone());
                on_paths.iter_mut().for_each(|p| p.push(t.clone()));
            }
            P::Opacity
            | P::Visible
            | P::ShadowX(_)
            | P::ShadowY(_)
            | P::ShadowBlur(_)
            | P::ShadowSpread(_)
            | P::ShadowColor(_)
            | P::Blur(_) => on_group.push(t.clone()),
            P::StrokeColor(s) => {
                if let Some(i) = paths.iter().position(|(stroke, _)| *stroke == s)
                    && let Some(fill) = stroke_track_as_fill(t, s)
                {
                    on_paths[i].push(fill);
                }
            }
            P::StrokeWidth(_) | P::TrimStart(_) | P::TrimEnd(_) => {}
            _ => on_layer.push(t.clone()),
        }
    }
    let mut ops = Vec::new();
    if stays {
        ops.push(Operation::SetTracks {
            id: node.id(),
            tracks: on_layer,
        });
    }
    for (id, tracks) in std::iter::once(group)
        .chain(paths.iter().map(|(_, p)| *p))
        .zip(std::iter::once(on_group).chain(on_paths))
    {
        if !tracks.is_empty() {
            ops.push(Operation::SetTracks { id, tracks });
        }
    }
    ops
}

/// A track of stroke `stroke`'s colour, as the track of the one fill of the path
/// it was outlined into; `None` for any other track.
fn stroke_track_as_fill(
    t: &crate::Keyed<crate::motion::Track>,
    stroke: crate::ItemId,
) -> Option<crate::Keyed<crate::motion::Track>> {
    match t.property {
        crate::motion::Property::StrokeColor(s) if s == stroke => {
            let mut t = t.clone();
            t.value.property = crate::motion::Property::Fill(crate::ItemId::positional(0));
            Some(t)
        }
        _ => None,
    }
}

/// A track of a layer replaced by its stroke's ink, if the ink still has its
/// field: not a stroke's, whose ink is baked, nor a fill's, which the ink's own
/// fill replaces.
fn kept_by_ink(
    t: &crate::Keyed<crate::motion::Track>,
) -> Option<crate::Keyed<crate::motion::Track>> {
    use crate::motion::Property as P;
    match t.property {
        P::StrokeColor(_)
        | P::StrokeWidth(_)
        | P::TrimStart(_)
        | P::TrimEnd(_)
        | P::Fill(_)
        | P::StopColor { .. } => None,
        _ => Some(t.clone()),
    }
}

/// The pivot a layer replaced by its ink keeps, written in its local space,
/// when a turn or scale track would read it: an unset or normalized pivot is a
/// point of the layer's box, and read again against the smaller ink box it
/// would turn the result about another point. `None` with no such track.
fn pivot_kept(doc: &Document, res: &Resolved, id: NodeId) -> Option<crate::node::Pivot> {
    let node = doc.get(id)?;
    let turns = node.tracks().iter().any(|t| {
        use crate::motion::Property as P;
        matches!(t.property, P::Rotation | P::ScaleX | P::ScaleY)
    });
    turns.then(|| {
        let layer_box = crate::query::local_box(doc, res, id).unwrap_or(kurbo::Rect::ZERO);
        crate::node::Pivot::Local(crate::geometry::pivot_point(node.pivot(), layer_box))
    })
}

/// `ops`, a [`replace_with_path`] of a layer by its ink as `made`, with the
/// layer's pivot written as [`pivot_kept`] gives it.
fn with_pivot_kept(
    mut ops: Vec<Operation>,
    made: NodeId,
    pivot: Option<crate::node::Pivot>,
) -> Vec<Operation> {
    if pivot.is_some() {
        ops.retain(|op| !matches!(op, Operation::SetPivot { id, .. } if *id == made));
        ops.push(Operation::SetPivot { id: made, pivot });
    }
    ops
}

/// Whether [`outline_text`] would produce anything. Empty or all-space content
/// shapes to no contours, though an underline under spaces draws a band, so this
/// asks `text::outline_with_decorations`, not the kind.
pub fn can_outline_text(res: &Resolved, id: NodeId) -> bool {
    res.text_layout(id).is_some_and(|l| {
        !crate::text::outline_with_decorations(l)
            .elements()
            .is_empty()
    })
}

/// Whether `id` is **artwork** a rail may be made of, asked by both rail doors
/// ([`text_on_new_path`], `query::outline_at`). Not a page (consuming it orphans
/// its guides), a boolean's operand (consuming it guts the boolean) or a mask
/// (consuming it unmasks what it hid).
pub fn is_rail_artwork(doc: &Document, id: NodeId) -> bool {
    let Some(node) = doc.get(id) else {
        return false;
    };
    if node.mask() || matches!(node.kind(), NodeKind::Artboard { .. } | NodeKind::Root) {
        return false;
    }
    !doc.ancestors(id)
        .filter_map(|c| doc.get(c))
        .any(|c| matches!(c.kind(), NodeKind::Boolean { .. }))
}

/// Make a **new, empty** text node set along `path`, consuming it — the Text
/// tool's click on an outline. *Detach from path* is the way back.
///
/// The new node takes the path's own transform, so the rail needs no rebasing, and
/// the consumed layer's slot, so typing does not reorder the drawing.
pub fn text_on_new_path(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    path: NodeId,
    parts: &crate::text::TextParts,
    at_world: Point,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(path).ok_or(OpError::NoSuchNode(path))?;
    // Refused here as well as at the pick: MCP and the command line arrive directly.
    if !is_rail_artwork(doc, path) {
        return Err(OpError::WrongKindForOp);
    }
    let rail = crate::geometry::local_path(res.used_kind(doc, path).unwrap_or(node.kind()))
        .ok_or(OpError::EmptyGeometry)?;
    if rail.elements().is_empty() {
        return Err(OpError::EmptyGeometry);
    }
    // The world transform, not `node.transform()`, which is wrong inside a frame.
    let local = res
        .world_transform(path)
        .ok_or(OpError::NoSuchNode(path))?
        .inverse()
        * at_world;
    let offset = crate::text::PathWarp::bare(&rail)
        .filter(|w| w.length() > 0.0)
        .map_or(0.0, |w| w.nearest(local).0 / w.length());
    let parent = node.parent().ok_or(OpError::CannotModifyRoot)?;
    let siblings = doc
        .get(parent)
        .ok_or(OpError::NoSuchNode(parent))?
        .children();
    let at = siblings
        .iter()
        .position(|c| *c == path)
        .ok_or(OpError::MalformedSubtree)?;

    let id = ids.mint();
    Ok((
        Transaction(vec![
            Operation::CreateNode {
                id,
                parent,
                index: siblings.len(),
                kind: NodeKind::Text {
                    content: String::new(),
                    style: Box::new(parts.style.clone()),
                    spans: parts.spans.clone(),
                    para_spans: parts.para_spans.clone(),
                    paragraph: parts.paragraph.clone(),
                    block: parts.block,
                    // `Auto`: a stored wrap width would resurface on detach.
                    sizing: crate::node::TextSizing::Auto,
                    on_path: Some(Box::new(rail)),
                    on_path_flip: false,
                    on_path_offset: offset,
                },
                // Where the path is drawn: a pinned one's stored place is stale
                // once its parent resized, and the text carries no insets.
                transform: Some(res.used_local(doc, path).unwrap_or(node.transform())),
                name: None,
            },
            Operation::DeleteNode { id: path },
            Operation::Reorder { id, index: at },
        ]),
        id,
    ))
}

/// Take a text node off its rail, leaving the rail behind as a `Path` layer —
/// *Detach from path*.
///
/// Makes [`text_on_new_path`] a two-way door. The path carries the text node's
/// transform where it is drawn (the rail was stored in that space), sits above
/// the text and has no paint: the layer that carried it was deleted.
pub fn detach_text_path(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    id: NodeId,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    let NodeKind::Text { on_path, .. } = node.kind() else {
        return Err(OpError::WrongKindForOp);
    };
    let rail = on_path.as_deref().cloned().ok_or(OpError::WrongKindForOp)?;
    let parent = node.parent().ok_or(OpError::CannotModifyRoot)?;
    let siblings = doc
        .get(parent)
        .ok_or(OpError::NoSuchNode(parent))?
        .children();
    let at = siblings
        .iter()
        .position(|c| *c == id)
        .ok_or(OpError::MalformedSubtree)?;
    let new = ids.mint();
    let tx = Transaction(vec![
        Operation::CreateNode {
            id: new,
            parent,
            index: siblings.len(),
            kind: NodeKind::Path {
                path: rail,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            transform: Some(res.used_local(doc, id).unwrap_or(node.transform())),
            name: None,
        },
        Operation::Reorder {
            id: new,
            index: at + 1,
        },
        Operation::SetGeometry {
            id,
            geometry: GeometryPatch::TextPath(None),
        },
    ]);
    Ok((tx, new))
}

/// The body [`flatten`]'s single-boolean arm, [`outline`], [`outline_text`] and the
/// shape builder share: `id` becomes a `Path` holding `path`, in `id`'s own slot,
/// carrying everything about the layer that is not its geometry (one list, not four).
pub(crate) fn replace_with_path(
    doc: &Document,
    ids: &mut IdSource,
    id: NodeId,
    path: kurbo::BezPath,
) -> Result<(Transaction, NodeId), OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    let parent = node.parent().ok_or(OpError::CannotModifyRoot)?;
    let siblings = doc
        .get(parent)
        .ok_or(OpError::NoSuchNode(parent))?
        .children();
    let at = siblings
        .iter()
        .position(|c| *c == id)
        .ok_or(OpError::MalformedSubtree)?;

    let new = ids.mint();
    let mut ops = vec![Operation::CreateNode {
        id: new,
        parent,
        index: siblings.len(),
        kind: NodeKind::Path {
            path,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: crate::symmetry::PathMirror::NONE,
        },
        transform: Some(node.transform()),
        name: Some(node.name().to_string()),
    }];
    ops.extend(carried_look(doc, id, new));
    if !doc.shown(id) {
        ops.push(Operation::SetVisible {
            id: new,
            visible: false,
        });
    }
    if let Some(pivot) = node.pivot() {
        ops.push(Operation::SetPivot {
            id: new,
            pivot: Some(pivot),
        });
    }
    if let Some(var) = node.visible_var() {
        ops.push(Operation::SetVisibleVar {
            id: new,
            var: Some(var),
        });
    }
    // A mask, with its mode: dropping it would release the mask as a side effect.
    ops.extend(carried_mask(node, new));
    // The style links, so a later edit to a style still reaches the path.
    let styles = node.styles();
    if styles.fills.is_some() {
        ops.push(Operation::SetFillStyle {
            id: new,
            style: styles.fills,
        });
    }
    if styles.strokes.is_some() {
        ops.push(Operation::SetStrokeStyle {
            id: new,
            style: styles.strokes,
        });
    }
    if styles.effects.is_some() {
        ops.push(Operation::SetEffectsStyle {
            id: new,
            style: styles.effects,
        });
    }
    if !node.exports().is_empty() {
        ops.push(Operation::SetExports {
            id: new,
            exports: node.exports().to_vec(),
        });
    }
    if !node.reactions().is_empty() {
        ops.push(Operation::SetReactions {
            id: new,
            reactions: node.reactions().to_vec(),
        });
    }
    if !node.href().is_empty() {
        ops.push(Operation::SetHref {
            id: new,
            href: node.href().to_string(),
        });
    }
    if !node.play().is_empty() {
        ops.push(Operation::SetPlay {
            id: new,
            play: node.play().clone(),
        });
    }
    // The path keeps the shape's fills and their ids, so its fill tracks still
    // name them.
    if !node.tracks().is_empty() {
        ops.push(Operation::SetTracks {
            id: new,
            tracks: node.tracks().to_vec(),
        });
    }
    // `Node::fill_rule` derives even-odd for an `Exclude` from the operation, which
    // would die with the container and fill in every hole; carry the effective rule.
    if node.fill_rule() != crate::node::FillRule::default() {
        ops.push(Operation::SetFillRule {
            id: new,
            rule: node.fill_rule(),
        });
    }
    // Its place in a layout; `display` does not come across (a path holds no children).
    if node.insets().is_authored() {
        ops.push(Operation::SetInsets {
            id: new,
            insets: *node.insets(),
        });
    }
    if *node.item() != crate::container::LayoutItem::default() {
        ops.push(Operation::SetLayoutItem {
            id: new,
            item: *node.item(),
        });
    }
    // The path is the same asset, so it owes the same credit: the layer's own, or
    // a flattened boolean's operands'.
    ops.extend(carried_credit(doc, &[id], new));
    // Its own live brush, and every layer it is the brush of, retargeted, so the
    // users keep following it rather than being baked by the delete.
    if node.brush().is_some() {
        ops.push(Operation::SetBrush {
            id: new,
            brush: node.brush(),
        });
    }
    ops.extend(users_retargeted(doc, id, new));
    // Not carried: *Lock* (it would refuse the tidying that follows) and the
    // proportion lock (a path has no authored box).
    ops.push(Operation::DeleteNode { id });
    ops.push(Operation::Reorder { id: new, index: at });
    Ok((Transaction(ops), new))
}

/// Every layer that names `id` as its live brush or as a pattern's source, made
/// to name `new`: what a builder replacing `id` by a fresh layer writes, so the
/// users keep following it rather than drawing nothing once `id` is deleted.
fn users_retargeted(doc: &Document, id: NodeId, new: NodeId) -> Vec<Operation> {
    let mut ops = Vec::new();
    for user in doc.nodes_iter() {
        if let Some(link) = user.brush().filter(|l| l.of == id)
            && user.id() != id
        {
            ops.push(Operation::SetBrush {
                id: user.id(),
                brush: Some(crate::live_brush::BrushLink { of: new, ..link }),
            });
        }
    }
    let tiles_it = |b: &crate::BrushSource| matches!(b.literal(), Some(crate::Brush::Pattern(p)) if p.source == id);
    let mut to_new = |s: NodeId| if s == id { new } else { s };
    for user in doc.nodes_iter().filter(|u| u.id() != id) {
        let paint = user.paint();
        if paint.fills.iter().any(|f| tiles_it(&f.brush)) {
            let mut fills = paint.fills.clone();
            for f in &mut fills {
                crate::pattern::map_source(&mut f.brush, &mut to_new);
            }
            ops.push(Operation::SetFills {
                id: user.id(),
                fills,
            });
        }
        if paint.strokes.iter().any(|s| tiles_it(&s.brush)) {
            let mut strokes = paint.strokes.clone();
            for s in &mut strokes {
                crate::pattern::map_source(&mut s.brush, &mut to_new);
            }
            ops.push(Operation::SetStrokes {
                id: user.id(),
                strokes,
            });
        }
    }
    ops
}

/// Several layers, replaced by the union of their outlines.
fn flatten_union(
    doc: &Document,
    res: &Resolved,
    ids: &mut IdSource,
    members: &[NodeId],
) -> Result<(Transaction, NodeId), OpError> {
    // The same admission test as `boolean`.
    let mut parent = None;
    for id in members {
        let node = doc.get(*id).ok_or(OpError::NoSuchNode(*id))?;
        if matches!(
            node.kind(),
            NodeKind::Artboard { .. }
                | NodeKind::Root
                | NodeKind::Text { .. }
                | NodeKind::Slice { .. }
        ) {
            return Err(OpError::WrongKindForOp);
        }
        // Nothing else stops it here: deleting the members would orphan the
        // frame's guides into a file that fails to load.
        if doc.holds_a_frame(*id) {
            return Err(OpError::ArtboardPlacement);
        }
        let p = node.parent().ok_or(OpError::CannotModifyRoot)?;
        match parent {
            None => parent = Some(p),
            Some(existing) if existing != p => return Err(OpError::InvalidParent),
            _ => {}
        }
    }
    let parent = parent.expect("non-empty member set");
    let siblings = doc.get(parent).expect("parent of a live node").children();
    let set: FxHashSet<NodeId> = members.iter().copied().collect();
    let ordered: Vec<NodeId> = siblings
        .iter()
        .copied()
        .filter(|c| set.contains(c))
        .collect();
    let final_index = container_slot(siblings, &set)?;

    let outlines: Vec<kurbo::BezPath> = ordered
        .iter()
        .filter_map(|m| res.operand_path(doc, *m))
        .collect();
    // `None` is either shapes that cancel out (`EmptyGeometry`) or a union
    // flo_curves unwound out of (`BooleanAbandoned`); only `boolean::failures`
    // separates them. A builder evaluates outside the commit-time bracket.
    let before = crate::boolean::failures();
    let path = match crate::boolean::evaluate(crate::node::BoolOp::Union, &outlines) {
        Some(path) => path,
        None if crate::boolean::failures() != before => return Err(OpError::BooleanAbandoned),
        None => return Err(OpError::EmptyGeometry),
    };

    let new = ids.mint();
    let kind = NodeKind::Path {
        path,
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: crate::symmetry::PathMirror::NONE,
    };
    // Named here: the create precedes the deletes, so the operands would still count.
    let name = crate::naming::free_name(&doc.child_names(parent, &ordered), kind.default_name(), 1);
    let mut ops = vec![Operation::CreateNode {
        id: new,
        parent,
        index: siblings.len(),
        kind,
        transform: None,
        name: Some(name),
    }];
    let base = paint_source(doc, ordered[0]).expect("checked above");
    ops.extend(carried_paint(base, new));
    // An icon's parts flattened are still the icon: the first credit among them
    // goes on the union, the one a CC BY set's licence asks to keep.
    ops.extend(carried_credit(doc, &ordered, new));
    for member in &ordered {
        ops.push(Operation::DeleteNode { id: *member });
    }
    ops.push(Operation::Reorder {
        id: new,
        index: final_index,
    });
    Ok((Transaction(ops), new))
}

/// The first credit among `consumed` and everything inside them, set on `new`: what
/// an edit that replaces layers with a new one and deletes them owes, since the new
/// layer is still the credited asset.
pub(crate) fn carried_credit(
    doc: &Document,
    consumed: &[NodeId],
    new: NodeId,
) -> Option<Operation> {
    let listed = crate::credit::credits_in(doc, consumed)
        .into_iter()
        .next()?;
    Some(Operation::SetCredit {
        id: new,
        credit: Some(Box::new(listed.credit)),
    })
}

/// `node`'s mask flag, mode and inversion, set on `new`, which draws in its place.
pub(crate) fn carried_mask(node: &Node, new: NodeId) -> Vec<Operation> {
    let mut ops = Vec::new();
    if node.mask() {
        ops.push(Operation::SetMask {
            id: new,
            mask: true,
        });
        if node.mask_mode() != Default::default() {
            ops.push(Operation::SetMaskMode {
                id: new,
                mode: node.mask_mode(),
            });
        }
        if node.mask_inverted() {
            ops.push(Operation::SetMaskInverted {
                id: new,
                inverted: true,
            });
        }
    }
    ops
}

/// How layer `from` looks, for a new layer `to` that draws in its place: its paint,
/// opacity, blend and effects. Opacity is written resolved, since the new layer is
/// unbound.
pub(crate) fn carried_look(doc: &Document, from: NodeId, to: NodeId) -> Vec<Operation> {
    let Some(node) = doc.get(from) else {
        return Vec::new();
    };
    let mut ops = carried_paint(node, to);
    let opacity = doc.drawn_opacity(from);
    if opacity != 1.0 {
        ops.push(Operation::SetOpacity { id: to, opacity });
    }
    let blend = node.blend();
    if !matches!(
        blend,
        crate::BlendMode::Normal | crate::BlendMode::PassThrough
    ) {
        ops.push(Operation::SetBlend { id: to, blend });
    }
    if !node.effects().is_empty() {
        ops.push(Operation::SetEffects {
            id: to,
            effects: node.effects().to_vec(),
        });
    }
    ops
}

/// The layer a result built on `base` takes its paint from: `base` itself, or,
/// for a group, which has no paint of its own, the bottom-most painted layer in
/// it. A group with nothing painted answers itself.
fn paint_source(doc: &Document, base: NodeId) -> Option<&Node> {
    fn painted(doc: &Document, id: NodeId) -> Option<&Node> {
        let n = doc.get(id)?;
        if !matches!(n.kind(), NodeKind::Group) {
            let p = n.paint();
            return (!p.fills.is_empty() || !p.strokes.is_empty()).then_some(n);
        }
        n.children().iter().find_map(|c| painted(doc, *c))
    }
    painted(doc, base).or_else(|| doc.get(base))
}

/// The paint a node built out of others inherits from the one it stands in for; a
/// fresh node has no fills and would draw nothing.
fn carried_paint(from: &Node, to: NodeId) -> Vec<Operation> {
    let mut ops = Vec::new();
    if !from.paint().fills.is_empty() {
        ops.push(Operation::SetFills {
            id: to,
            fills: from.paint().fills.clone(),
        });
    }
    if !from.paint().strokes.is_empty() {
        ops.push(Operation::SetStrokes {
            id: to,
            strokes: from.paint().strokes.clone(),
        });
    }
    ops
}

/// Whether [`ungroup`] dissolves `id`: a group, a boolean, or a nested frame
/// that draws and holds nothing of its own, so releasing its children loses
/// nothing — no fill, stroke, effect, clip, layout, grid, guide, mode, export,
/// interaction, motion or component part, at full opacity, passing its children's
/// blending through (what
/// *Frame* makes around layers, or a trace replacing a picture in a layout).
pub fn ungroups(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.get(id) else {
        return false;
    };
    match n.kind() {
        NodeKind::Group | NodeKind::Boolean { .. } => true,
        NodeKind::Artboard { .. } => {
            !crate::query::is_page_frame(doc, id)
                && n.paint.fills.is_empty()
                && n.paint.strokes.is_empty()
                && n.effects().is_empty()
                && !n.clip()
                && n.display().is_none()
                && n.grids().is_empty()
                && !n.component()
                && n.link().is_none()
                && n.modes().is_empty()
                && n.queries().is_empty()
                && n.exports().is_empty()
                && n.reactions().is_empty()
                && *n.play() == crate::prototype::LayerPlay::default()
                && n.tracks().is_empty()
                && n.timeline().is_none()
                && n.styles() == crate::style::StyleRefs::default()
                && n.opacity() == 1.0
                && n.opacity_var().is_none()
                && n.blend() == crate::node::BlendMode::PassThrough
                && !doc.guides().iter().any(|g| g.owner == id)
        }
        _ => false,
    }
}

/// Dissolve a `Group` or a `Boolean`, or a frame [`ungroups`] lets go, splicing
/// its children into the container's parent at its own z-position and folding
/// its transform into each child so nothing moves. Its opacity and blend go to
/// the children ([`lent_to_child`]).
///
/// A boolean releases through here too; its own fill and stroke vanish and each
/// operand's own paint comes back.
///
/// A hidden container's children are hidden. One holding a mask is refused
/// ([`OpError::MaskWouldSpill`]) where the mask would reach layers it never
/// masked: any above the container, or all of them under a mask of the parent's.
///
/// Folded from where things are drawn: the container's used transform into each
/// child's, and each child's used size written as its own ([`baked`]). For a
/// layout group neither stored number is a place.
pub fn ungroup(doc: &Document, res: &Resolved, id: NodeId) -> Result<Transaction, OpError> {
    let node = doc.get(id).ok_or(OpError::NoSuchNode(id))?;
    if !ungroups(doc, id) {
        return Err(OpError::WrongKindForOp);
    }
    let parent = node.parent().ok_or(OpError::CannotModifyRoot)?;
    let group_transform = res.used_local(doc, id).unwrap_or(node.transform());
    let children = node.children().to_vec();
    let at = doc
        .get(parent)
        .expect("parent of a live node")
        .children()
        .iter()
        .position(|c| *c == id)
        .ok_or(OpError::MalformedSubtree)?;
    // A mask masks the siblings above it, so one spliced into the parent would
    // reach layers the group kept it from; a boolean parent masks nothing.
    let spills = !matches!(
        doc.get(parent).map(Node::kind),
        Some(NodeKind::Boolean { .. })
    ) && children.iter().any(|c| doc.get(*c).is_some_and(Node::mask))
        && (doc.get(parent).is_some_and(|p| p.children().len() > at + 1)
            || doc.governing_mask(id).is_some());
    if spills {
        return Err(OpError::MaskWouldSpill);
    }

    let mut ops = Vec::with_capacity(children.len() * 2 + 1);
    for (i, child) in children.iter().enumerate() {
        // A hidden group's children stay hidden.
        if !node.visible() {
            ops.push(Operation::SetVisible {
                id: *child,
                visible: false,
            });
        }
        let child_local = res
            .used_local(doc, *child)
            .ok_or(OpError::NoSuchNode(*child))?;
        ops.push(Operation::SetTransform {
            id: *child,
            transform: group_transform * child_local,
        });
        ops.extend(lent_to_child(doc, node, *child));
        ops.extend(baked_size(doc, res, *child));
        ops.push(Operation::Reparent {
            id: *child,
            new_parent: parent,
            index: at + i,
        });
        // An ungrouped icon's parts each keep its credit; a child's own wins. A
        // frame among them was put there by hand, so what it holds takes the credit
        // and the frame stays a frame ([`crate::query::is_icon_frame`]).
        if let Some(credit) = &node.credit
            && let Some(c) = doc.get(*child)
            && c.credit.is_none()
        {
            let owing = match c.kind() {
                NodeKind::Artboard { .. } => c.children(),
                _ => std::slice::from_ref(child),
            };
            ops.extend(
                owing
                    .iter()
                    .filter(|x| doc.get(**x).is_some_and(|n| n.credit.is_none()))
                    .map(|x| Operation::SetCredit {
                        id: *x,
                        credit: Some(credit.clone()),
                    }),
            );
        }
    }
    ops.push(Operation::DeleteNode { id });
    Ok(Transaction(ops))
}

/// What `group` lends `child` of its look as [`ungroup`] lets it go. Its opacity
/// multiplies the child's; a fully opaque, unbound child under a bound group is
/// bound to the same variable, and otherwise the product is written and the
/// child's own binding dropped. A child whose opacity is keyed, or whose own mode
/// reads another number, takes the product: a binding would flatten the keys, or
/// draw that number. Its blend goes to a child still on its kind's
/// default; one with a blend of its own keeps it. A mask takes nothing: the layers
/// it masks carry the look, and an ink mask's own opacity would dim them again.
/// Overlapping children differ from the group's flattened composite, which no
/// per-layer value can match.
fn lent_to_child(doc: &Document, group: &Node, child: NodeId) -> Vec<Operation> {
    let Some(c) = doc.get(child).filter(|c| !c.mask()) else {
        return Vec::new();
    };
    let mut ops = Vec::new();
    let g = doc.drawn_opacity_of(group);
    let own = doc.drawn_opacity_of(c);
    // Asked before the group's value: a variable at 100% here may be less in
    // another mode.
    let binds = group.opacity_var().filter(|var| {
        own >= 1.0
            && c.opacity_var().is_none()
            && !c
                .tracks()
                .iter()
                .any(|t| t.property == crate::motion::Property::Opacity)
            && doc.opacity_drawn_in(doc.variables(), child, 1.0, Some(*var)) == g
    });
    if let Some(var) = binds {
        ops.extend(super::bind_opacity_ops(doc, child, var));
    } else if g < 1.0 {
        if c.opacity_var().is_some() {
            ops.push(Operation::SetOpacityVar {
                id: child,
                var: None,
            });
        }
        ops.push(Operation::SetOpacity {
            id: child,
            opacity: own * g,
        });
    }
    let blend = group.blend();
    let lends = !matches!(blend, BlendMode::PassThrough | BlendMode::Normal);
    if lends && c.blend() == BlendMode::default_for(c.kind()) {
        ops.push(Operation::SetBlend { id: child, blend });
    }
    ops
}

/// Dissolve several containers as **one** transaction, in the order given.
///
/// One undo step; a failure partway leaves nothing behind.
///
/// Built against a document advanced as it goes, not index arithmetic: the splice
/// moves later siblings, and a container nested in an earlier one has a new parent
/// and transform by its turn. Each id must be a live `Group` or `Boolean`, else
/// [`ungroup`]'s error comes back with no ops built.
pub fn ungroup_all(doc: &Document, res: &Resolved, ids: &[NodeId]) -> Result<Transaction, OpError> {
    if let [only] = ids {
        return ungroup(doc, res, *only);
    }
    // The derived layer advances too: `res` for the first container, then one
    // rebuild and an incremental update per step.
    let mut advanced = doc.clone();
    let mut resolved: Option<Resolved> = None;
    let mut ops = Vec::new();
    for id in ids {
        let tx = ungroup(&advanced, resolved.as_ref().unwrap_or(res), *id)?;
        let outcome = advanced.apply(&tx)?;
        match &mut resolved {
            Some(r) => r.update(&advanced, &outcome.dirty),
            None => resolved = Some(Resolved::rebuild(&advanced)),
        }
        ops.extend(tx.0);
    }
    Ok(Transaction(ops))
}
