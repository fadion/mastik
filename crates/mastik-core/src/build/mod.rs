//! Composite transaction builders and the world-space projection facade
//! (§5.7 `TransactionBuilder`, §5.7a `place_at_world`).
//!
//! Each function turns a user-level intent into one `Transaction`, one undo step,
//! as a pure `(&Document, &Resolved, …) -> Transaction`, so the UI, MCP write
//! tools and the command line share one projection. The document stores local
//! transforms only; `local = parent_world⁻¹ · world` is written once, in
//! [`local_for_world`].

use crate::document::Document;
use crate::id::NodeId;
use crate::node::NodeKind;
use crate::op::{OpError, Operation, Transaction};
use crate::resolve::Resolved;
use kurbo::{Affine, Vec2};
use rustc_hash::FxHashSet;

pub use crate::limits::{
    GEOMETRY_LIMIT, affine_is_finite, affine_is_invertible, clamp_affine, clamp_coord,
    valid_opacity,
};
pub use crate::node::can_parent;

mod arrange;
mod bind;
mod clipboard;
mod layout_holds;
mod outline;
mod paint;
mod settle;
mod structure;

pub use arrange::*;
pub use bind::*;
pub use clipboard::*;
pub use layout_holds::*;
pub use outline::*;
pub use paint::*;
pub use settle::{Settled, settle_edit, styles_detached};
pub use structure::*;

/// The local transform that puts `id` at `world`, given where its parent sits:
/// the core's world→local projection. A few app and importer sites write the
/// same `parent_world.inverse() * world` by hand.
pub fn local_for_world(doc: &Document, res: &Resolved, id: NodeId, world: Affine) -> Affine {
    parent_world(doc, res, id).inverse() * world
}

/// [`local_for_world`], or `None` when `id`'s parent is drawn flattened (a
/// singular world transform), whose inverse would be `NaN`: the caller leaves
/// that one node out rather than have the op refuse its whole transaction.
pub fn try_local_for_world(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    world: Affine,
) -> Option<Affine> {
    let parent = parent_world(doc, res, id);
    affine_is_invertible(parent).then(|| parent.inverse() * world)
}

/// Where `id`'s parent sits in the world; the identity for a page's child.
fn parent_world(doc: &Document, res: &Resolved, id: NodeId) -> Affine {
    doc.get(id)
        .and_then(|n| n.parent())
        .and_then(|p| res.world_transform(p))
        .unwrap_or(Affine::IDENTITY)
}

/// Place `id` so its world transform becomes `world` (§5.7a).
pub fn place_at_world(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    world: Affine,
) -> Result<Transaction, OpError> {
    if !doc.contains(id) {
        return Err(OpError::NoSuchNode(id));
    }
    Ok(Transaction(vec![Operation::SetTransform {
        id,
        transform: local_for_world(doc, res, id, world),
    }]))
}

/// Translate every node in `ids` by `delta` in world space, skipping nodes whose
/// ancestor is also in `ids` (emitting both would move them twice).
pub fn move_by_world(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    delta: Vec2,
) -> Result<Transaction, OpError> {
    let translate = Affine::translate(delta);
    let ops = outermost(doc, ids)
        .into_iter()
        .filter_map(|id| {
            let old_world = res.world_transform(id)?;
            Some(Operation::SetTransform {
                id,
                transform: local_for_world(doc, res, id, translate * old_world),
            })
        })
        .collect();
    Ok(Transaction(ops))
}

/// Move `id` under `new_parent` at `index` without moving it on screen: the
/// local transform is re-projected through the new parent's world transform.
///
/// Plain [`Operation::Reparent`] keeps the local transform, which teleports the
/// node whenever the two parents differ.
pub fn reparent_preserving_world(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    new_parent: NodeId,
    index: usize,
) -> Result<Transaction, OpError> {
    if !doc.contains(id) {
        return Err(OpError::NoSuchNode(id));
    }
    let world = res.world_transform(id).ok_or(OpError::NoSuchNode(id))?;
    let new_parent_world = res
        .world_transform(new_parent)
        .ok_or(OpError::NoSuchNode(new_parent))?;
    Ok(Transaction(vec![
        Operation::Reparent {
            id,
            new_parent,
            index,
        },
        Operation::SetTransform {
            id,
            transform: new_parent_world.inverse() * world,
        },
    ]))
}

/// The operations that write `local` and `kind` into `node` as its own: a
/// `SetTransform` where `local` differs, and a `SetGeometry` where `kind` differs
/// and has a size to write (a shape's or frame's size, a text's sizing via
/// [`kept_text_mode`], a stretched path's points or line's end; not a group's or
/// image's).
///
/// The one spelling of "keep it where it is drawn" for every edit that takes a
/// layer out of whatever was placing it.
pub fn baked_ops(id: NodeId, node: &crate::Node, local: Affine, kind: &NodeKind) -> Vec<Operation> {
    let mut ops = Vec::new();
    if node.transform() != local {
        ops.push(Operation::SetTransform {
            id,
            transform: local,
        });
    }
    if kind != node.kind() {
        let geometry = match kind {
            NodeKind::Rect { size, .. }
            | NodeKind::Ellipse { size, .. }
            | NodeKind::Polygon { size, .. }
            | NodeKind::Star { size, .. }
            | NodeKind::Spiral { size, .. }
            | NodeKind::Artboard { size, .. }
            | NodeKind::Slice { size } => Some(crate::GeometryPatch::Size(*size)),
            NodeKind::Text { sizing, .. } => Some(crate::GeometryPatch::TextSizing(
                kept_text_mode(node, kind, *sizing),
            )),
            // A path or a line its insets stretched: the drawn points.
            NodeKind::Path {
                path, corner_radii, ..
            } => Some(crate::GeometryPatch::Path {
                path: path.clone(),
                corner_radii: corner_radii.clone(),
                mirror: None,
            }),
            NodeKind::Line { end } => Some(crate::GeometryPatch::LineEnd(*end)),
            _ => None,
        };
        if let Some(geometry) = geometry
            && !matches!((&geometry, node.kind()),
                (crate::GeometryPatch::TextSizing(s), NodeKind::Text { sizing, .. }) if s == sizing)
        {
            ops.push(Operation::SetGeometry { id, geometry });
        }
    }
    ops
}

/// The sizing to bake for a text drawn as `kind` (sizing `drawn`): its stored
/// mode, kept where that draws the same.
///
/// Baking a container-stretched label as `Fixed` would stop an auto-width label
/// growing with its words; where the drawn box is exactly as tall as its lines,
/// `AutoHeight` at the drawn width is the same picture.
fn kept_text_mode(
    node: &crate::Node,
    kind: &NodeKind,
    drawn: crate::node::TextSizing,
) -> crate::node::TextSizing {
    use crate::node::TextSizing;
    let (NodeKind::Text { sizing: stored, .. }, TextSizing::Fixed(s)) = (node.kind(), drawn) else {
        return drawn;
    };
    if matches!(stored, TextSizing::Fixed(_)) {
        return drawn;
    }
    let mut auto = kind.clone();
    if let NodeKind::Text { sizing, .. } = &mut auto {
        *sizing = TextSizing::AutoHeight(s.width);
    }
    match crate::geometry::local_bounds(&auto, None) {
        Some(b) if (b.height() - s.height).abs() < 1.0 / 128.0 => TextSizing::AutoHeight(s.width),
        _ => drawn,
    }
}

/// The operations that make `id` **store where it is drawn**, for a door that
/// takes it out of its layout or takes that layout away, so the edit moves nothing
/// on screen (§9's rule for structural edits). Empty for a layer already stored
/// where it is drawn.
///
/// The used transform and kind ([`baked_ops`]); and, for a container with a layout
/// of its own, the size its parent's pass gave it on an axis where its own pass
/// would give another (a hugging frame becomes `auto`; a layout group takes the
/// drawn size in px).
pub fn baked(doc: &Document, res: &Resolved, id: NodeId) -> Vec<Operation> {
    use crate::container::Dimension;
    let Some(node) = doc.get(id) else {
        return Vec::new();
    };
    let local = res.used_local(doc, id).unwrap_or(node.transform());
    let kind = res.used_kind(doc, id).unwrap_or(node.kind());
    let mut ops = baked_ops(id, node, local, kind);
    if node.display().is_none() || !is_flex_item(doc, id) {
        return ops;
    }
    let drawn = match kind {
        NodeKind::Artboard { size, .. } => Some(*size),
        NodeKind::Group => res.used_frame(id),
        _ => None,
    };
    let view = crate::resolve::DocView(doc);
    let own = crate::container::lay_out(&view, id)
        .into_iter()
        .find(|l| l.id == id)
        .map(|l| l.size);
    if let (Some(drawn), Some(own)) = (drawn, own) {
        let near = |a: f64, b: f64| (a - b).abs() < 1.0 / 128.0;
        let mut item = *node.item();
        for (dim, d, o) in [
            (&mut item.width, drawn.width, own.width),
            (&mut item.height, drawn.height, own.height),
        ] {
            if near(d, o) {
                continue;
            }
            *dim = match kind {
                NodeKind::Artboard { .. } => Dimension::Auto,
                _ => Dimension::Px(d),
            };
        }
        if item != *node.item() {
            ops.push(Operation::SetLayoutItem { id, item });
        }
    }
    ops
}

/// [`baked`] without its `SetTransform` — for a door that writes the layer's new
/// transform itself, from the drawn one ([`frame`], [`ungroup`]).
fn baked_size(doc: &Document, res: &Resolved, id: NodeId) -> impl Iterator<Item = Operation> {
    baked(doc, res, id)
        .into_iter()
        .filter(|op| !matches!(op, Operation::SetTransform { .. }))
}

/// Take `id`'s layout away keeping every child where it is drawn: each child's
/// used transform and size written back ([`baked`], pinned children too, as their
/// box goes with the layout), and a frame hugging its children keeping the size
/// it hugged to, its `fit-content` made `auto`. Empty when `id` has no layout.
pub fn remove_layout_ops(doc: &Document, res: &Resolved, id: NodeId) -> Vec<Operation> {
    use crate::container::Dimension;
    let Some(node) = doc.get(id).filter(|n| n.display().is_some()) else {
        return Vec::new();
    };
    let mut ops: Vec<Operation> = node
        .children()
        .iter()
        .flat_map(|c| baked(doc, res, *c))
        .collect();
    if let Some(kind @ NodeKind::Artboard { .. }) = res.used_kind(doc, id) {
        ops.extend(
            baked_ops(id, node, node.transform(), kind)
                .into_iter()
                .filter(|op| matches!(op, Operation::SetGeometry { .. })),
        );
        let mut item = *node.item();
        for d in [&mut item.width, &mut item.height] {
            if *d == Dimension::FitContent {
                *d = Dimension::Auto;
            }
        }
        if item != *node.item() {
            ops.push(Operation::SetLayoutItem { id, item });
        }
    }
    ops.push(Operation::SetDisplay { id, display: None });
    ops
}

/// The members of `ids` that have no ancestor in `ids`, in input order and
/// de-duplicated, so an edit is not applied twice to a node its ancestor carries.
pub fn outermost(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let set: FxHashSet<NodeId> = ids.iter().copied().collect();
    let mut seen = FxHashSet::default();
    ids.iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .filter(|id| doc.contains(*id))
        .filter(|id| !doc.ancestors(*id).any(|p| set.contains(&p)))
        .collect()
}

/// [`outermost`], re-ordered into the order the document paints them — bottom of
/// the stack first.
///
/// SVG has no z-index, so an export of a selection must be painted in document
/// order, not pick order. `outermost` does not sort because bulk edit paths want
/// the caller's order. See [`all_in_document_order`].
pub fn in_document_order(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    all_in_document_order(doc, &outermost(doc, ids))
}

/// Whether *Export all* (and `mastik export --all`) takes `id`: it carries export
/// settings and is not a hidden slice, by its own eye or an ancestor's. A hidden
/// slice is one switched off; any other hidden layer still exports, its settings
/// being a deliberate instruction.
pub fn exported_in_bulk(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| {
        !n.exports().is_empty()
            && !(matches!(n.kind(), NodeKind::Slice { .. }) && !doc.shown_through(id))
    })
}

/// Every layer at or under `roots` that [`exported_in_bulk`] takes, in no
/// particular order.
fn bulk_exports(
    doc: &Document,
    roots: impl IntoIterator<Item = NodeId>,
) -> impl Iterator<Item = NodeId> {
    let mut stack: Vec<NodeId> = roots.into_iter().collect();
    std::iter::from_fn(move || {
        while let Some(id) = stack.pop() {
            let Some(node) = doc.get(id) else { continue };
            stack.extend(node.children().iter().copied());
            if exported_in_bulk(doc, id) {
                return Some(id);
            }
        }
        None
    })
}

/// Every layer at or under `roots` set to export, in document order: what
/// *Export all*, `mastik export` and an agent's `run_exports` write, over
/// [`Document::gathered_pages`] or one page. A nested layer's spec is kept, being
/// deliberate ([`all_in_document_order`]).
pub fn exportable_layers(doc: &Document, roots: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
    let found: Vec<NodeId> = bulk_exports(doc, roots).collect();
    all_in_document_order(doc, &found)
}

/// Whether [`exportable_layers`] of `roots` would hold anything, stopping at the
/// first.
pub fn exports_any(doc: &Document, roots: impl IntoIterator<Item = NodeId>) -> bool {
    bulk_exports(doc, roots).next().is_some()
}

/// `ids` in document order, keeping a member that sits inside another.
///
/// [`in_document_order`] without its `outermost` filter, which is wrong for the
/// layers carrying export settings: a spec on a nested layer is deliberate.
pub fn all_in_document_order(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let want: FxHashSet<NodeId> = ids.iter().copied().collect();
    let mut out = Vec::with_capacity(want.len());
    // Pages in their order, each one's tree before the next.
    let mut stack: Vec<NodeId> = doc.page_ids().collect();
    stack.reverse();
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get(id) else { continue };
        if want.contains(&id) {
            out.push(id);
        }
        stack.extend(node.children().iter().rev().copied());
    }
    out
}

/// Every node in the subtrees rooted at `ids`, each visited exactly once, in a
/// deterministic pre-order.
///
/// The apply-once rule (§5.7a) for properties: members are reduced to the
/// outermost, then each subtree is walked in full.
///
/// Document order, roots included: an operation list must replay identically on
/// another replica (§12), so it cannot depend on hash or pick order.
pub fn subtree_nodes(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    // Roots are sorted only when there is more than one: that walks the whole
    // document, and several panels call this every frame.
    let roots = outermost(doc, ids);
    let roots = if roots.len() > 1 {
        all_in_document_order(doc, &roots)
    } else {
        roots
    };
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = roots.into_iter().rev().collect();
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get(id) else { continue };
        out.push(id);
        stack.extend(node.children().iter().rev().copied());
    }
    out
}

/// [`subtree_nodes`] without a chart's parts, which only its regeneration
/// writes: the nodes a bulk edit over a selection may write, so one crossing a
/// chart is not refused whole (`chart::guard`). A chart frame itself stays in.
pub fn writable_nodes(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    subtree_nodes(doc, ids)
        .into_iter()
        .filter(|id| crate::chart::owner(doc, *id).is_none())
        .collect()
}
