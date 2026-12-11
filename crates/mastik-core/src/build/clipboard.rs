//! Paste, duplicate and delete: placing captured subtrees, naming the copies,
//! carrying their pictures, slicing a selection and replacing a picture fill.

use crate::document::Document;
use crate::id::{IdSource, NodeId};
use crate::image::Brush;
use crate::node::{Node, NodeKind};
use crate::op::{Operation, Transaction};
use crate::resolve::Resolved;
use kurbo::{Affine, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{outermost, subtree_nodes};

/// Where one captured subtree should land when pasted or duplicated.
pub struct Placement {
    /// A subtree captured with [`Document::capture_subtree`]; its ids are
    /// remapped before insertion, so the same template can be placed repeatedly.
    pub nodes: Vec<Node>,
    pub parent: NodeId,
    /// `None` appends.
    pub index: Option<usize>,
}

/// Insert several captured subtrees as **one** transaction, each offset by
/// `offset` in its parent's space. Returns the transaction and the new root ids
/// in placement order.
///
/// Each index is advanced past the earlier inserts that landed at or below it, not
/// by a flat count: copies land above their originals, so two layers copied
/// top-down arrive as index 2 then 1 and indices need not ascend.
///
/// A copy of a main lands as an instance of it, and every copy's links are settled
/// for where it lands (`component::settle_copy`). An instance keeps its main's
/// names, so copy numbering is skipped for one.
pub fn insert_subtrees(
    doc: &Document,
    ids: &mut IdSource,
    placements: &[Placement],
    offset: Vec2,
) -> (Transaction, Vec<NodeId>) {
    insert_subtrees_as(
        doc,
        ids,
        placements,
        offset,
        crate::component::MainCopy::Instance,
    )
}

/// [`insert_subtrees`], saying how a copy of a main lands;
/// [`crate::component::MainCopy::NewMain`] is *Duplicate as component*.
pub fn insert_subtrees_as(
    doc: &Document,
    ids: &mut IdSource,
    placements: &[Placement],
    offset: Vec2,
    mains: crate::component::MainCopy,
) -> (Transaction, Vec<NodeId>) {
    let mut added: FxHashMap<NodeId, Vec<usize>> = FxHashMap::default();
    let mut ops = Vec::with_capacity(placements.len() * 2);
    let mut created = Vec::with_capacity(placements.len());
    let mut names = CopyNames::default();
    // Every copied layer's new id, by round: a placement that repeats a source
    // layer already placed starts a new round (*Paste to replace* over several
    // targets places the clipboard once per target), so a copy's references
    // follow the copies of its own round, not the last one made.
    let mut copied: Vec<FxHashMap<NodeId, NodeId>> = vec![FxHashMap::default()];
    // The round of each `InsertSubtree`, by its index in `ops`.
    let mut round_of: FxHashMap<usize, usize> = FxHashMap::default();

    for placement in placements {
        let Some((mut nodes, new_root)) = crate::document::remap_subtree(&placement.nodes, ids)
        else {
            continue;
        };
        let instance = crate::component::settle_copy(doc, &placement.nodes, &mut nodes, mains);
        if placement
            .nodes
            .iter()
            .any(|s| copied.last().is_some_and(|m| m.contains_key(&s.id)))
        {
            copied.push(FxHashMap::default());
        }
        if let Some(round) = copied.last_mut() {
            round.extend(
                placement
                    .nodes
                    .iter()
                    .zip(&nodes)
                    .map(|(s, c)| (s.id, c.id)),
            );
        }
        // A variant copied into its own set — *Add variant*, *Duplicate as
        // component* — keeps each layer's key, so its layers pair with their source's.
        let template_root = placement.nodes.iter().find(|n| {
            n.parent
                .is_none_or(|p| !placement.nodes.iter().any(|m| m.id == p))
        });
        if mains == crate::component::MainCopy::NewMain
            && crate::variant::is_set(doc, placement.parent)
            && template_root.is_some_and(|r| r.component && r.parent == Some(placement.parent))
        {
            for (copy, source) in nodes.iter_mut().zip(&placement.nodes) {
                if copy.id != new_root {
                    copy.lineage = Some(source.lineage());
                }
            }
        }
        let Some(root) = nodes.iter().find(|n| n.id() == new_root) else {
            continue;
        };
        let (base, was_called) = (root.transform(), root.name().to_string());
        let base_index = placement.index.unwrap_or_else(|| {
            doc.get(placement.parent)
                .map(|n| n.children().len())
                .unwrap_or(0)
        });
        let done = added.entry(placement.parent).or_default();
        let shift = done.iter().filter(|i| **i <= base_index).count();
        round_of.insert(ops.len(), copied.len() - 1);
        ops.push(Operation::InsertSubtree {
            nodes,
            parent: placement.parent,
            index: base_index + shift,
        });
        done.push(base_index);
        ops.push(Operation::SetTransform {
            id: new_root,
            transform: Affine::translate(offset) * base,
        });
        if !instance {
            ops.extend(names.rename(doc, placement.parent, new_root, &was_called));
        }
        created.push(new_root);
    }
    // `remap_subtree` sees one template at a time; a reaction, a live brush link or
    // a pattern source in one copy naming a layer copied in another (frame A
    // navigating to frame B, a path and its brush duplicated as two layers) follows
    // the copy too. Not on a linked layer: its references name its main's layers,
    // and its link is remapped only within its own template.
    for (at, op) in ops.iter_mut().enumerate() {
        if let Operation::InsertSubtree { nodes, .. } = op {
            let round = round_of.get(&at).and_then(|r| copied.get(*r));
            for n in nodes.iter_mut().filter(|n| n.link.is_none()) {
                let mut f = |id| round.and_then(|m| m.get(&id)).copied().unwrap_or(id);
                if !n.reactions.is_empty() {
                    n.reactions = crate::prototype::map_layers(&n.reactions, &mut f);
                }
                if n.play.layer_target().is_some() {
                    n.play = n.play.map_layers(&mut f);
                }
                if let Some(link) = &mut n.brush {
                    link.of = f(link.of);
                }
                crate::pattern::map_sources(&mut n.paint, &mut f);
            }
        }
    }

    (Transaction(ops), created)
}

/// Where a duplicate of each outermost layer of `ids` lands: a copy of its subtree,
/// one step above it in its own parent. Pages and missing ids place nothing.
pub fn duplicate_placements(doc: &Document, ids: &[NodeId]) -> Vec<Placement> {
    outermost(doc, ids)
        .into_iter()
        .filter_map(|id| {
            let nodes = doc.capture_subtree(id)?;
            let parent = doc.get(id)?.parent()?;
            let index = doc
                .get(parent)?
                .children()
                .iter()
                .position(|c| *c == id)
                .map(|i| i + 1);
            Some(Placement {
                nodes,
                parent,
                index,
            })
        })
        .collect()
}

/// Duplicate the outermost layers of `ids` as one transaction, each copy one step
/// above its original and offset by `offset` in its parent's space. Answers the
/// copies in order, as [`insert_subtrees`] does.
pub fn duplicate(
    doc: &Document,
    ids: &mut IdSource,
    nodes: &[NodeId],
    offset: Vec2,
) -> (Transaction, Vec<NodeId>) {
    insert_subtrees(doc, ids, &duplicate_placements(doc, nodes), offset)
}

/// The names a paste or duplicate has already handed out, per destination parent.
///
/// Several copies in one transaction have to remember each other: the document
/// has not seen the earlier ones, so three pasted "Rectangle 2"s would all become
/// "Rectangle 3". Per parent, because numbering is.
#[derive(Default)]
pub struct CopyNames(FxHashMap<NodeId, Vec<String>>);

impl CopyNames {
    /// The `SetName` a copy of a layer called `was_called` needs to join `parent`,
    /// or nothing when it keeps the name it has.
    ///
    /// Only the root is renamed; a duplicated group's children keep their names.
    pub fn rename(
        &mut self,
        doc: &Document,
        parent: NodeId,
        root: NodeId,
        was_called: &str,
    ) -> Option<Operation> {
        let mine = self.0.entry(parent).or_default();
        let mut taken = doc.child_names(parent, &[]);
        taken.extend(mine.iter().map(String::as_str));
        let name = crate::naming::copy_name(&taken, was_called)?;
        mine.push(name.clone());
        Some(Operation::SetName { id: root, name })
    }
}

/// Every image `nodes` reference, once each and in sorted order.
///
/// An [`ImageId`](crate::ImageId) is a key into the document's table, so the
/// pictures must be taken while the source document is open (at copy time for a
/// clipboard). Hidden fills count; ids are content hashes, so nothing is remapped.
pub fn image_ids_in(nodes: &[Node]) -> Vec<crate::ImageId> {
    let mut out: Vec<crate::ImageId> = nodes
        .iter()
        .flat_map(|n| {
            let paint = n.paint();
            let fills = paint.fills.iter().map(|f| &f.brush);
            let strokes = paint.strokes.iter().map(|s| &s.brush);
            fills.chain(strokes)
        })
        // A bound paint is a solid of its variable's colour, never a picture.
        .filter_map(|brush| match brush.literal() {
            Some(Brush::Image(b)) => Some(b.image.id.clone()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The `AddImage` ops `doc` needs before it can show `held`.
///
/// Only what is missing, so pasting back into the source produces nothing. The ops
/// go first in the inserting transaction, so the inverse removes the table entry
/// after the layers using it.
pub fn missing_image_ops(
    doc: &Document,
    held: &[(crate::ImageId, crate::ImageEntry)],
) -> Vec<Operation> {
    held.iter()
        .filter(|(id, _)| !doc.has_image(id))
        .map(|(id, entry)| Operation::AddImage {
            id: id.clone(),
            entry: entry.clone(),
        })
        .collect()
}

/// *Slice selection*: a new slice `id` fitted to the world bounds of `ids`, rounded
/// out to whole units, with one PNG 1× export spec. It goes just above the topmost
/// of them in their nearest common container, a boolean's operands counting as
/// the boolean, and takes the name of a lone layer. `None` with nothing to fit.
pub fn slice_selection(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    id: NodeId,
) -> Option<Transaction> {
    let bounds = ids
        .iter()
        .filter_map(|i| res.world_bounds(*i))
        .reduce(|a, b| a.union(b))?;
    let world = kurbo::Rect::new(
        bounds.x0.floor(),
        bounds.y0.floor(),
        bounds.x1.ceil(),
        bounds.y1.ceil(),
    );
    let above = |n: NodeId| -> Vec<NodeId> { doc.ancestors(n).collect() };
    let mut parent = above(ids[0])
        .into_iter()
        .find(|a| ids.iter().all(|i| above(*i).contains(a)))?;
    // A slice under a boolean would be one of its operands, and one under a turned
    // or skewed container would export the box of its turned box; one under a
    // flattened container could not be placed in it at all.
    let square = |p: NodeId| {
        let t = res.world_transform(p).unwrap_or(Affine::IDENTITY);
        let [_, b, c, ..] = t.as_coeffs();
        b.abs() < 1e-9 && c.abs() < 1e-9 && crate::limits::affine_is_invertible(t)
    };
    while matches!(doc.get(parent)?.kind(), NodeKind::Boolean { .. }) || !square(parent) {
        parent = doc.get(parent)?.parent()?;
    }
    let siblings = doc.get(parent)?.children();
    let index = ids
        .iter()
        .filter_map(|i| {
            let mut at = *i;
            while doc.get(at)?.parent()? != parent {
                at = doc.get(at)?.parent()?;
            }
            siblings.iter().position(|s| *s == at)
        })
        .max()?
        + 1;
    let inv = res
        .world_transform(parent)
        .unwrap_or(Affine::IDENTITY)
        .inverse();
    let local = crate::geometry::transform_rect(inv, world);
    let name = match ids {
        [one] => doc.get(*one).map(|n| n.name().to_string()),
        _ => None,
    };
    Some(Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Slice {
                size: kurbo::Size::new(local.width().max(1.0), local.height().max(1.0)),
            },
            transform: Some(Affine::translate(local.origin().to_vec2())),
            name,
        },
        Operation::SetExports {
            id,
            exports: crate::item::keyed_by_position([crate::ExportSpec::new(
                crate::ExportFormat::Png,
                crate::ExportScale::Times(1.0),
            )]),
        },
    ]))
}

/// The `RemoveGuide` operations that must accompany deleting the subtrees rooted
/// at `ids` — every guide scoped to a frame inside them.
///
/// These go ahead of the `DeleteNode`s: the inverse reverses the order, so the
/// frame is back before its guide is re-added (`Document::check_guide_owner`); the
/// other order makes the undo fail. Sorted by id for determinism.
pub fn guides_of(doc: &Document, ids: &[NodeId]) -> Vec<Operation> {
    let doomed: FxHashSet<NodeId> = subtree_nodes(doc, ids).into_iter().collect();
    let mut guides: Vec<_> = doc
        .guides()
        .iter()
        .filter(|g| doomed.contains(&g.owner))
        .map(|g| g.id)
        .collect();
    guides.sort();
    guides
        .into_iter()
        .map(|id| Operation::RemoveGuide { id })
        .collect()
}

/// Delete the subtrees rooted at `ids`, outermost only: their frames' guides first
/// ([`guides_of`]), then the layers, then the relinks that detach the instances of a
/// deleted main (`component::relink_for_delete`), without which the commit is refused.
pub fn delete(doc: &Document, ids: &[NodeId]) -> Transaction {
    let ids = outermost(doc, ids);
    let mut ops = guides_of(doc, &ids);
    ops.extend(ids.iter().map(|id| Operation::DeleteNode { id: *id }));
    ops.extend(crate::component::relink_for_delete(doc, &ids));
    Transaction(ops)
}

/// The picture `image` put into fill `index` of `id`: a picture fill keeps how it was
/// framed and changes only which picture it shows, its poster back at the first
/// frame and, for a video, which takes none, its adjustments dropped; any other
/// fill (a bound one detached) becomes a picture at the defaults. `entry` is the
/// table entry to add first, for a picture the document does not hold yet.
/// `None` when the fill is not there.
pub fn replace_image_fill(
    doc: &Document,
    id: NodeId,
    index: usize,
    image: &crate::ImageId,
    entry: Option<crate::ImageEntry>,
) -> Option<Transaction> {
    let video = (entry.as_ref().map(|e| e.format))
        .or_else(|| doc.image(image).map(|e| e.format))
        .is_some_and(crate::ImageFormat::is_video);
    let mut fills = doc.get(id)?.paint().fills.clone();
    let fill = fills.get_mut(index)?;
    fill.brush = match fill.brush.literal() {
        Some(Brush::Image(b)) => {
            let mut b = b.clone();
            b.image.id = image.clone();
            b.image.poster = 0.0;
            if video {
                b.image.adjust = crate::ImageAdjust::NEUTRAL;
            }
            Brush::Image(b)
        }
        _ => crate::image::image_brush(image.clone()),
    }
    .into();
    let mut ops = Vec::new();
    if let Some(entry) = entry.filter(|_| !doc.has_image(image)) {
        ops.push(Operation::AddImage {
            id: image.clone(),
            entry,
        });
    }
    ops.push(Operation::SetFills { id, fills });
    ops.extend(crate::credit::dropped_by_replace(
        doc,
        id,
        crate::credit::Replaced::Fill(index),
    ));
    Some(Transaction(ops))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture dropped onto a picture fill keeps the framing, puts the poster
    /// back at the first frame, and, a video taking none, drops adjustments.
    ///
    /// flip: `replace_image_fill` not resetting `poster` → fails at "poster".
    #[test]
    fn a_replaced_picture_starts_at_its_first_frame() {
        let mut ids = crate::IdSource::new(4);
        let mut doc = Document::new(ids.mint());
        let page = doc.first_page();
        let rect = ids.mint();
        let old = crate::ImageRef {
            poster: 1.5,
            fit: crate::ImageFit::Fit,
            adjust: crate::ImageAdjust {
                exposure: 0.4,
                ..crate::ImageAdjust::NEUTRAL
            },
            ..crate::ImageRef::new(crate::ImageId("old".into()))
        };
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: rect,
                parent: page,
                index: 0,
                kind: crate::NodeKind::Rect {
                    size: kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: rect,
                fills: crate::item::keyed_by_position([crate::Fill {
                    brush: Brush::Image(crate::ImageBrush {
                        image: old,
                        sampler: Default::default(),
                    })
                    .into(),
                    visible: true,
                }]),
            },
        ]))
        .unwrap();
        let shown = |doc: &Document| match doc.get(rect).unwrap().paint().fills[0].brush.literal() {
            Some(Brush::Image(b)) => b.image.clone(),
            _ => panic!("a picture fill"),
        };
        let entry = |format| crate::ImageEntry {
            source: crate::ImageSource::Embedded(vec![1].into()),
            format,
            width: 1,
            height: 1,
        };
        let still = crate::ImageId("still".into());
        let tx = replace_image_fill(&doc, rect, 0, &still, Some(entry(crate::ImageFormat::Png)));
        let mut a = doc.clone();
        a.apply(&tx.unwrap()).unwrap();
        let r = shown(&a);
        assert_eq!((r.fit, r.poster), (crate::ImageFit::Fit, 0.0), "poster");
        assert_eq!(r.adjust.exposure, 0.4, "a still keeps its adjustments");
        let video = crate::ImageId("video".into());
        let tx = replace_image_fill(&doc, rect, 0, &video, Some(entry(crate::ImageFormat::Mp4)));
        doc.apply(&tx.unwrap()).unwrap();
        assert!(
            shown(&doc).adjust.pipeline().is_none(),
            "a video takes none"
        );
    }
}
