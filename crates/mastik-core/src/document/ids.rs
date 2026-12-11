//! The ids a document holds: reserving them in a session's id source, listing
//! every minted one, and remapping a captured subtree onto fresh ids.

use super::Document;
use crate::id::{IdSource, NodeId};
use crate::node::Node;
use rustc_hash::{FxHashMap, FxHashSet};

/// Advance `ids` past every id in `doc` that shares its actor, so nothing it
/// mints afterwards can collide with a node already present.
///
/// A session that opens a document it did not create (or one saved by an
/// earlier session with the same actor) would otherwise re-mint ids the file
/// already uses, and every `CreateNode` would fail with `DuplicateId`. Call
/// this whenever a document is loaded into an existing session.
pub fn reserve_existing_ids(doc: &Document, ids: &mut IdSource) {
    let actor = ids.actor();
    let highest = minted_ids(doc)
        .filter(|id| id.actor == actor)
        .map(|id| id.seq)
        .max();
    // Saturating: a file can name the last seq, and past it there is none.
    if let Some(seq) = highest {
        ids.skip_to(seq.saturating_add(1));
    }
}

/// Every id `doc` holds that an [`IdSource`] minted: its layers', guides',
/// keyed items', variables' and modes', styles' and scripts'.
pub fn minted_ids(doc: &Document) -> impl Iterator<Item = NodeId> + '_ {
    // Item ids are minted from the same stream (`IdSource::mint_item`); the
    // positional ids a migration writes are actor 0, and `infra::ids::random_actor`
    // is an unguarded hash, so a session could draw 0.
    let items = doc.nodes.values().flat_map(|n| n.item_ids().map(|i| i.0));
    let flows = doc
        .pages
        .iter()
        .flat_map(|p| p.flows.iter().map(|k| k.id.0));
    doc.nodes
        .keys()
        .copied()
        .chain(doc.guides.iter().map(|g| g.id.0))
        .chain(items)
        .chain(flows)
        .chain(doc.variables.ids())
        .chain(doc.styles.ids())
        .chain(doc.scripts.iter().map(|s| s.id.0))
        .chain(doc.data.iter().map(|d| d.id.0))
}

/// Clone a captured subtree with fresh ids minted from `ids`, rewriting every
/// `id`/`parent`/`children` reference so the result is ready for
/// [`Operation::InsertSubtree`](crate::op::Operation::InsertSubtree). Returns `(nodes, new_root_id)`, or `None` if the
/// template is empty, malformed (a child id missing from the set), or lacks a
/// single root. The root keeps its original external `parent` link; the insert
/// op retargets it to the destination the caller chooses.
pub fn remap_subtree(template: &[Node], ids: &mut IdSource) -> Option<(Vec<Node>, NodeId)> {
    if template.is_empty() {
        return None;
    }
    let set: FxHashSet<NodeId> = template.iter().map(|n| n.id).collect();
    let map: FxHashMap<NodeId, NodeId> = template.iter().map(|n| (n.id, ids.mint())).collect();
    // A lineage key naming no copied layer — its layer deleted, or left behind —
    // that several copied layers share stays shared, under a fresh key.
    let mut outside: Vec<NodeId> = template
        .iter()
        .filter_map(|n| n.lineage.filter(|k| !map.contains_key(k)))
        .collect();
    outside.sort_unstable();
    let shared: FxHashMap<NodeId, NodeId> = outside
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() > 1)
        .map(|run| (run[0], ids.mint()))
        .collect();

    let mut new_root = None;
    let mut out = Vec::with_capacity(template.len());
    for n in template {
        let new_id = map[&n.id];
        let is_root = n.parent.is_none_or(|p| !set.contains(&p));
        let new_parent = if is_root {
            if new_root.is_some() {
                return None; // more than one root — malformed
            }
            new_root = Some(new_id);
            n.parent // external parent; InsertSubtree overwrites it
        } else {
            Some(map[&n.parent.unwrap()])
        };
        let mut new_children = Vec::with_capacity(n.children.len());
        for c in &n.children {
            new_children.push(*map.get(c)?);
        }
        out.push(Node {
            id: new_id,
            parent: new_parent,
            children: new_children,
            kind: n.kind.clone(),
            transform: n.transform,
            name: n.name.clone(),
            visible: n.visible,
            locked: n.locked,
            proportions_locked: n.proportions_locked,
            opacity: n.opacity,
            blend: n.blend,
            clip: n.clip,
            fill_hidden_in_export: n.fill_hidden_in_export,
            // A copy of a mask is a mask; the duplicate starts a second run at the
            // index it was inserted at.
            mask: n.mask,
            mask_mode: n.mask_mode,
            mask_inverted: n.mask_inverted,
            fill_rule: n.fill_rule,
            // A pattern's source copied along is the copy's source, as a brush's
            // is; one left behind stays named.
            paint: {
                let mut paint = n.paint.clone();
                crate::pattern::map_sources(&mut paint, |s| map.get(&s).copied().unwrap_or(s));
                paint
            },
            pivot: n.pivot,
            // A copy exports the way its original did; the two then name the same
            // files, which `plan` does not overwrite silently.
            exports: n.exports.clone(),
            effects: n.effects.clone(),
            // The grid is measured against the copy's size (`crate::container::grid::tracks`
            // stores nothing), so a resized duplicate re-flows its own tracks.
            grids: n.grids.clone(),
            // A copy placed elsewhere is re-pinned by the `SetTransform` that
            // places it (`build::keep_insets`); what carries over is which edges
            // are pinned and in what unit.
            insets: n.insets,
            display: n.display.clone(),
            item: n.item,
            // A copy of a main is a main, and a copy of a linked node keeps its
            // link (§15 D978) — **remapped when it points inside this template**,
            // so a copied main and a copied instance stay linked to each other
            // (§5.3d). Whether a copy of a main should be an instance instead is
            // the verb's decision.
            component: n.component,
            link: n.link.map(|l| map.get(&l).copied().unwrap_or(l)),
            // A swap is remapped only when the main came along — the link's rule
            // (§15 D983).
            swap: n.swap.map(|s| map.get(&s).copied().unwrap_or(s)),
            // Remapped with a whole set, so its variants still share keys; a key
            // naming a layer outside the template that no other copy shares is
            // dropped, so a copy within one variant gets a fresh key.
            // `build::insert_subtrees_as` writes a variant copied into its set.
            lineage: n
                .lineage
                .and_then(|k| map.get(&k).or_else(|| shared.get(&k)).copied()),
            // A copied set is a set and a copied variant keeps its values (§15
            // D982); a property's bound layers are remapped with the ids, and one
            // bound outside the template is kept for `variant::settle` to unbind
            // where it lands.
            set: n.set.clone(),
            variant: n.variant.clone(),
            props: n
                .props
                .iter()
                .map(|p| {
                    p.map(|p| crate::variant::Property {
                        bound: p
                            .bound
                            .iter()
                            .map(|b| map.get(b).copied().unwrap_or(*b))
                            .collect(),
                        // The swap's rule: remapped when the main came along.
                        preferred: p
                            .preferred
                            .iter()
                            .map(|m| map.get(m).copied().unwrap_or(*m))
                            .collect(),
                        ..p.clone()
                    })
                })
                .collect(),
            description: n.description.clone(),
            doc_link: n.doc_link.clone(),
            note: n.note.clone(),
            // An asset's credit travels with every copy of it.
            credit: n.credit.clone(),
            // Its parts are the copied children, so their keys follow the new
            // ids; a part not copied is dropped, and the next settle makes it.
            chart: n.chart.as_ref().map(|c| {
                let mut c = c.clone();
                // A new frame's parts are minted by a new actor, which has
                // spent nothing: a copied count (a forged one included) would
                // only push its seqs toward the end of the range.
                c.minted = 0;
                c.parts = c
                    .parts
                    .iter()
                    .filter_map(|(k, id)| map.get(id).map(|to| (*k, *to)))
                    .collect();
                c
            }),
            // Its copies are copied children too; one not copied is dropped, and
            // the next regeneration makes it again.
            list: n.list.as_ref().map(|l| {
                let mut l = l.clone();
                l.copies = l
                    .copies
                    .iter()
                    .filter_map(|id| map.get(id).copied())
                    .collect();
                l
            }),
            // What the layer is in code travels with it, as its name does.
            element: n.element,
            href: n.href.clone(),
            // A target inside the copied set follows the copy; one outside keeps its id.
            reactions: crate::prototype::map_layers(&n.reactions, &mut |id| {
                map.get(&id).copied().unwrap_or(id)
            }),
            play: n
                .play
                .map_layers(&mut |id| map.get(&id).copied().unwrap_or(id)),
            // Duplicate and paste carry motion: a track names its own layer's
            // items, whose ids a copy keeps, or a path layer, never remapped
            // since its shape, not its place, is what the copy travels.
            tracks: n.tracks.clone(),
            // A scroller copied along is the copy's; one outside keeps its id.
            timeline: n.timeline.map(|t| crate::motion::Timeline {
                drive: t
                    .drive
                    .map_layers(&mut |id| map.get(&id).copied().unwrap_or(id)),
                ..t
            }),
            clock: n.clock,
            // A copy of a detached layer was detached from the same main.
            detached_from: n.detached_from,
            // A brush copied along is the copy's brush; one left behind stays
            // linked, and a paste where it is not bakes the layer instead.
            brush: n.brush.map(|l| crate::live_brush::BrushLink {
                of: map.get(&l.of).copied().unwrap_or(l.of),
                ..l
            }),
            // **Never carried** (§15 D1012): a copy of a vendored node does not live
            // in the vault, and `kit::check` refuses an origin outside it. The kit
            // verbs write the origin after minting their copies here.
            origin: None,
            // Bindings are ids into the document's table, not the template, so
            // nothing is remapped (§5.3f).
            modes: n.modes.clone(),
            queries: n.queries.clone(),
            corner_vars: n.corner_vars,
            spacing_vars: n.spacing_vars,
            visible_var: n.visible_var,
            size_vars: n.size_vars,
            text_vars: n.text_vars,
            opacity_var: n.opacity_var,
            styles: n.styles,
        });
    }
    Some((out, new_root?))
}
