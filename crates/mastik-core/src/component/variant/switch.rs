//! Switching an instance to another variant: the in-place rewrite a switch and
//! a swap share, and the field carry it makes.

use super::*;

// ── Switching an instance to another variant ──────────────────────────────────

/// The variant of the same set an instance of `main` would switch to when
/// property `prop` takes `value` — `None` when the set has no such combination
/// (the dropdown greys it, with the reason).
pub fn switch_target(doc: &Document, main: NodeId, prop: usize, value: &str) -> Option<NodeId> {
    let set = set_of(doc, main)?;
    let mut values = doc.get(main)?.variant.clone();
    *values.get_mut(prop)? = value.to_string();
    find_variant(doc, set, &values).filter(|v| same_kind(doc, main, *v))
}

/// Whether `a` and `b` are layers of one kind — a frame and a frame, a group and
/// a group. What a switch and a swap need of their two ends (§15 D1003 (5)).
pub fn same_kind(doc: &Document, a: NodeId, b: NodeId) -> bool {
    let (Some(a), Some(b)) = (doc.get(a), doc.get(b)) else {
        return false;
    };
    std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
}

/// Whether a main of `kind` fits `set`: every variant of it but `except` is a
/// layer of that kind — **one kind per set** (§15 D1003 (5)). An empty set takes
/// either. Asked of one main at a time by the doors that put a main in a set —
/// a drop into one (`component::can_hold`, and the canvas's and the layers
/// panel's messages for it), *Create component* inside one
/// (`component::why_not_main`, `why_not_wrap`) — and by [`takes_together`] for
/// several dropped at once; never by the loader, which the ruling keeps from
/// refusing a document already made this way. *Combine as variants* makes a new
/// set and asks [`one_kind`] instead.
pub fn fits_set(doc: &Document, set: NodeId, kind: &NodeKind, except: Option<NodeId>) -> bool {
    variants(doc, set)
        .into_iter()
        .filter(|v| Some(*v) != except)
        .filter_map(|v| doc.get(v))
        .all(|v| std::mem::discriminant(&v.kind) == std::mem::discriminant(kind))
}

/// Whether `mains` are all layers of one kind — what *Combine as variants* asks
/// before it makes them a set (§15 D1003 (5)).
pub fn one_kind(doc: &Document, mains: &[NodeId]) -> bool {
    let mut kinds = mains
        .iter()
        .filter_map(|m| doc.get(*m))
        .map(|n| std::mem::discriminant(&n.kind));
    let first = kinds.next();
    kinds.all(|k| Some(k) == first)
}

/// Whether `set` takes `moving` **together**, one kind per set (§15 D1003 (5)):
/// the mains among them that are not already its children are all of one kind,
/// and that kind [`fits_set`]. Layers that are not mains, and variants moving
/// inside their own set, are not asked — staying is never refused, the rule
/// `component::can_hold` keeps.
///
/// 🚨 **The case `fits_set` cannot see**: a frame main and a group main dropped
/// together into an **empty** set each fit it alone — an empty set takes either
/// — and the drop made a set of two kinds. Asked by the doors that drop several
/// layers at once, the canvas's move and the layers panel's. `true` for a parent
/// that is not a set.
pub fn takes_together(doc: &Document, set: NodeId, moving: &[NodeId]) -> bool {
    if !is_set(doc, set) {
        return true;
    }
    let newcomers: Vec<NodeId> = moving
        .iter()
        .copied()
        .filter(|m| {
            doc.get(*m)
                .is_some_and(|n| n.component && n.parent != Some(set))
        })
        .collect();
    let Some(first) = newcomers.first().and_then(|m| doc.get(*m)) else {
        return true;
    };
    one_kind(doc, &newcomers) && fits_set(doc, set, &first.kind, None)
}

/// Whether the instance rooted at `root` can switch variants here: an instance
/// linked **straight to** a main — placed by itself, or nested inside a main —
/// which switches by relinking; or a **nested copy inside an outer instance**,
/// which switches by swapping (§15 D983 (6): the link model had no place for "the
/// counterpart of this node, but an instance of that main" until the `swap`
/// field beside `link`, of which this switch is the case restricted to one set).
pub fn can_switch(doc: &Document, root: NodeId) -> bool {
    crate::propagate::linked_to_main(doc, root) || crate::swap::can_swap(doc, root)
}

/// What [`rewrite`] does with the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rewrite {
    /// The variant switch of a root linked straight to a main: the root is
    /// relinked to the new main, its placement kept.
    Relink,
    /// A swap (§15 D983): the root keeps its link — its slot — and everything the
    /// slot gives it, placement, size and visibility (`swap::is_slot_field`).
    Swap,
}

/// **Switch** the instance rooted at `root` to the main `to` (§15 D982) — the
/// design's variant switch, made **in place** so every id, the selection and a
/// nested copy's own copies survive it:
///
/// - layers are matched by **name path** below the two mains, the k-th sibling of
///   a name matching the k-th, only within one kind, and only under a matched
///   parent;
/// - a matched counterpart is relinked, and each of its fields takes the new
///   main's value **where it still held the old main's** — the propagation pass's
///   own rule (`propagate::follow`), so every override carries and nothing else
///   does; a list item matches by id, else by position;
/// - a counterpart with no match goes if it still equals its source, else stays as
///   the instance's own layer (§15 D979 (b)'s rule); a layer of the new main with
///   no match is copied in at its anchor under its parent's counterpart, and not
///   at all where the instance removed that parent; one whose match the instance
///   had removed stays removed;
/// - the order follows where the instance still had the old main's.
///
/// The root's placement is its own, as always. `None` unless [`can_switch`].
///
/// **A nested copy inside an outer instance switches by swapping** (§15 D983
/// (6)): the transaction is its `SetSwap` alone, and the commit makes the same
/// rewrite this function makes for a root linked straight to a main
/// (`swap::settle`) — so the two differ in what keeps the slot, never in how the
/// layers are matched.
///
/// **Never to a main of another kind than `root`** (§15 D1003 (5)): no operation
/// turns a layer into another kind, so a Group instance relinked to a Frame
/// variant could never draw the frame's fill, size or clip. A set holds one kind
/// — its doors refuse another — and this is the second defence, for a file made
/// before that rule; a nested copy's swap already refused it
/// (`swap::can_swap_to`).
pub fn switch(doc: &Document, root: NodeId, to: NodeId, ids: &mut IdSource) -> Option<Transaction> {
    if !can_switch(doc, root) || !same_kind(doc, root, to) {
        return None;
    }
    if !crate::propagate::linked_to_main(doc, root) {
        return crate::swap::swap(doc, root, to);
    }
    let from = doc.get(root)?.link?;
    if from == to || !doc.get(to)?.component {
        return None;
    }
    rewrite(doc, root, from, to, ids, Rewrite::Relink).map(Transaction)
}

/// The in-place rewrite of the instance rooted at `root` from showing `from` to
/// showing `to` — [`switch()`]'s whole body, and `swap::settle`'s. `from` and `to`
/// are the sources the root's contents were and will be copies of: a variant and
/// its sibling for a switch; for a swap, any two of the slot's counterpart and
/// the mains it is swapped between. What happens to the root itself is `mode`'s.
pub(crate) fn rewrite(
    doc: &Document,
    root: NodeId,
    from: NodeId,
    to: NodeId,
    ids: &mut IdSource,
    mode: Rewrite,
) -> Option<Vec<Operation>> {
    // **What an override is measured against: the counterpart in the main `from`
    // shows, not `from`'s own node** (§15 D991). For a variant
    // switch the two are the same — `from` is a main. For a swap they are not:
    // `from` is the slot, a copy inside the outer main, and an override made *on
    // the slot* — a Button's label set to "Save" inside a Toolbar main — is a
    // value the copy shares with the slot, so measured against the slot it read
    // as no override at all and the new main's "Button" replaced it. Walked down
    // the content sources only as far as that main and no further: a variant's
    // own overrides on a nested instance inside it are the variant's design, not
    // the instance's, and must still give way to the target's.
    let old_base = Base::of(doc, from);
    let new_base = Base::of(doc, to);
    let base_of = |s: NodeId| old_base.of_node(doc, s);
    // **Matched by the shown mains' names, not the slot's**: a name set on the
    // slot inside the outer main is an override like any other (D991's point, for
    // names), and matching by it left the layer unmatched — its override dropped,
    // a stray layer kept beside the new main's, and a duplicate on the swap back.
    // For a variant switch both ends are mains, and each base is the node itself.
    //
    // **A layer the slot adds is out of the pool, on both sides** (§15 D1004
    // (1)): one the outer main put into the slot copies nothing of the main the
    // slot shows (`component::slot_adds`, D1003 (3)), so pairing it by name with
    // a target layer of the same name and kind relinked it as that layer's copy —
    // it stopped being the slot's own, its values surviving only as overrides a
    // later reset wipes. Taken out before pairing, and out of the same-name
    // counts so it shifts no shown layer's index, it is carried across below as
    // the slot's own and a same-named target layer is copied in beside it. On
    // the new side it is the swap back to the slot (`to` the slot itself), where
    // pairing an old copy with it would have made a second copy of it.
    let slot_added =
        |base: &Base, id: NodeId| mode == Rewrite::Swap && !base.shows(base.of_node(doc, id));
    let paths_old = paths_by(
        doc,
        from,
        |id| old_base.of_node(doc, id),
        |id| slot_added(&old_base, id),
    );
    let paths_new = paths_by(doc, to, |id| new_base.of_node(doc, id), |_| false);
    let by_path_new: FxHashMap<Vec<(String, usize)>, NodeId> = paths_by(
        doc,
        to,
        |id| new_base.of_node(doc, id),
        |id| slot_added(&new_base, id),
    )
    .into_iter()
    .map(|(id, p)| (p, id))
    .collect();
    // Old source → new source. **A layer matches only under a matched parent**:
    // kinds are matched node by node, so a Group "Box" and a Frame "Box" did not
    // match while the "Box/Shape" under them did — and the unmatched parent was
    // deleted or cut with the matched child inside it, refusing the commit or
    // leaving two Shapes. `paths_by` lists parents first.
    let mut matched: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    matched.insert(from, to);
    // **Between two variants of one set, a layer pairs first by its lineage
    // key**, the one its copies share across the set, so a rename on either side
    // keeps the pairing; the name path is the fallback.
    let siblings = mode == Rewrite::Relink
        && set_of(doc, from).is_some()
        && set_of(doc, from) == set_of(doc, to);
    let mut taken: FxHashSet<NodeId> = FxHashSet::default();
    for (id, p) in &paths_old {
        let parent = doc.get(*id).and_then(|n| n.parent);
        let Some(new_parent) = parent.and_then(|q| matched.get(&q)) else {
            continue;
        };
        let by_key = siblings
            .then(|| {
                let key = doc.get(*id)?.lineage();
                let found: Vec<NodeId> = doc
                    .get(*new_parent)?
                    .children
                    .iter()
                    .copied()
                    .filter(|c| doc.get(*c).is_some_and(|c| c.lineage() == key))
                    .collect();
                match found.as_slice() {
                    [one] => Some(*one),
                    _ => None,
                }
            })
            .flatten();
        // The name path never takes a layer another old sibling's key pairs with,
        // whichever of the two comes first.
        let keyed_by_sibling = |n: NodeId| {
            let (Some(key), Some(q), Some(np)) = (
                doc.get(n).map(|n| n.lineage()),
                parent.and_then(|q| doc.get(q)),
                doc.get(*new_parent),
            ) else {
                return false;
            };
            let holders = np
                .children
                .iter()
                .filter(|c| doc.get(**c).is_some_and(|c| c.lineage() == key))
                .count();
            holders == 1
                && q.children
                    .iter()
                    .any(|o| o != id && doc.get(*o).is_some_and(|o| o.lineage() == key))
        };
        let found = by_key.or_else(|| {
            by_path_new
                .get(p)
                .copied()
                .filter(|n| !(siblings && keyed_by_sibling(*n)))
        });
        if let Some(n) = found
            && same_kind(doc, *id, n)
            && taken.insert(n)
        {
            matched.insert(*id, n);
        }
    }
    let matched_new: FxHashSet<NodeId> = matched.values().copied().collect();
    // Old source → its counterpart in this instance.
    let old_sources: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &[from])
        .into_iter()
        .collect();
    // The root is `from`'s counterpart by definition: a swapped root's link names
    // its slot, which is not `from` when it is swapped away from another main.
    let mut cp: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    cp.insert(from, root);
    for id in crate::build::subtree_nodes(doc, &[root]) {
        if id == root {
            continue;
        }
        if let Some(l) = doc.get(id).and_then(|n| n.link)
            && old_sources.contains(&l)
        {
            cp.insert(l, id);
        }
    }

    // Every layer something in this instance already copies: a layer of the new
    // side one of these follows is not copied in a second time.
    let copied_here: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &[root])
        .into_iter()
        .filter_map(|id| doc.get(id).and_then(|n| n.link))
        .collect();

    let mut deletes: Vec<NodeId> = Vec::new();
    let mut cuts: Vec<NodeId> = Vec::new();
    let mut fields: Vec<Operation> = Vec::new();
    let none = FxHashSet::default();
    let mut sorted: Vec<(NodeId, NodeId)> = cp.iter().map(|(s, c)| (*s, *c)).collect();
    sorted.sort();
    for (s_old, c) in &sorted {
        match matched.get(s_old) {
            Some(s_new) => {
                if *c != root || mode == Rewrite::Relink {
                    fields.push(Operation::SetLink {
                        id: *c,
                        link: Some(*s_new),
                    });
                }
                let keep = match (*c == root, mode) {
                    (false, _) => Keep::Nothing,
                    (true, Rewrite::Relink) => Keep::Placement,
                    (true, Rewrite::Swap) => Keep::Slot,
                };
                fields.extend(carry(doc, *c, base_of(*s_old), *s_new, keep));
            }
            None => {
                // Only the topmost unmatched counterpart decides; below it, the
                // whole subtree goes with it or is kept with it.
                let parent_unmatched = doc
                    .get(*s_old)
                    .and_then(|n| n.parent)
                    .is_some_and(|p| p != from && !matched.contains_key(&p));
                if parent_unmatched {
                    continue;
                }
                // **A layer the slot itself adds carries across a swap** (§15
                // D1003 (3)): one the outer main put into the slot is no part of
                // the main the slot shows, so a swap — which replaces the linked
                // content only — keeps it where it sits among its siblings, still
                // following the slot (`component::check` admits that link). It was
                // deleted as an untouched counterpart. Out of the matching pool
                // (D1004 (1), above), every such layer reaches this arm.
                if mode == Rewrite::Swap && !old_base.shows(base_of(*s_old)) {
                    continue;
                }
                if crate::propagate::untouched(doc, *c, *s_old, &none) {
                    deletes.push(*c);
                } else {
                    for k in crate::build::subtree_nodes(doc, &[*c]) {
                        if doc
                            .get(k)
                            .and_then(|n| n.link)
                            .is_some_and(|l| old_sources.contains(&l))
                        {
                            cuts.push(k);
                        }
                    }
                }
            }
        }
    }
    // **A deletion that would take a brush a staying layer draws with is kept
    // and cut instead**, as an overridden counterpart is: an instance's path set
    // to its own copy of a layer the target lacks would be left linked to
    // nothing. A path whose link the carry rewrites names the target's brush.
    // Repeated, since a kept layer may draw with another deletion's brush.
    let rebrushed: FxHashSet<NodeId> = fields
        .iter()
        .filter_map(|op| match op {
            Operation::SetBrush { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    loop {
        let gone: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &deletes)
            .into_iter()
            .collect();
        let drawn: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &[root])
            .into_iter()
            .filter(|id| !gone.contains(id) && !rebrushed.contains(id))
            .filter_map(|id| doc.get(id).and_then(|n| n.brush).map(|l| l.of))
            .filter(|of| gone.contains(of))
            .collect();
        let (spared, kept): (Vec<NodeId>, Vec<NodeId>) = deletes.iter().partition(|d| {
            crate::build::subtree_nodes(doc, &[**d])
                .iter()
                .any(|k| drawn.contains(k))
        });
        if spared.is_empty() {
            break;
        }
        deletes = kept;
        cuts.extend(
            crate::build::subtree_nodes(doc, &spared)
                .into_iter()
                .filter(|k| {
                    doc.get(*k)
                        .and_then(|n| n.link)
                        .is_some_and(|l| old_sources.contains(&l))
                }),
        );
    }
    let deleted: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &deletes)
        .into_iter()
        .collect();

    // The new main's layers with no match, copied in under their parent's
    // counterpart — the topmost of each unmatched run, whole.
    let new_to_c: FxHashMap<NodeId, NodeId> = matched
        .iter()
        .filter_map(|(o, n)| cp.get(o).map(|c| (*n, *c)))
        .collect();
    let mut inserts: Vec<(NodeId, NodeId, Vec<Node>)> = Vec::new(); // (parent, source, nodes)
    for (s_new, _) in &paths_new {
        if matched_new.contains(s_new) || copied_here.contains(s_new) {
            continue;
        }
        let Some(parent) = doc.get(*s_new).and_then(|n| n.parent) else {
            continue;
        };
        if parent != to && !matched_new.contains(&parent) {
            continue; // under an unmatched parent: copied with it
        }
        let Some(&host) = new_to_c.get(&parent) else {
            continue; // the instance removed the parent's counterpart
        };
        let template = doc.capture_subtree(*s_new)?;
        let (mut copy, _) = crate::document::remap_subtree(&template, ids)?;
        for (k, t) in copy.iter_mut().zip(&template) {
            k.make_copy_of(t);
        }
        inserts.push((host, *s_new, copy));
    }

    // **A brush link or a pattern source names the instance's own copy of the
    // layer, as it will be after this rewrite**: the matched layers and the
    // copies inserted above. Read off the document as it stands, a layer the
    // switch copies in the same step has no copy yet, and the path would draw
    // from the variant's own.
    let mut copy_of_new: FxHashMap<NodeId, NodeId> = new_to_c
        .iter()
        .filter(|(_, c)| !deleted.contains(c))
        .map(|(n, c)| (*n, *c))
        .collect();
    for (_, s_new, copy) in &inserts {
        // `capture_subtree`'s order, which the copy keeps.
        let template = doc.subtree_ids(*s_new);
        copy_of_new.extend(template.into_iter().zip(copy.iter().map(|k| k.id)));
    }
    let at_copy = |id: NodeId| {
        copy_of_new
            .get(&id)
            .copied()
            .or_else(|| crate::propagate::counterpart(doc, root, id))
            .unwrap_or(id)
    };
    for op in &mut fields {
        match op {
            Operation::SetBrush {
                brush: Some(link), ..
            } => link.of = at_copy(link.of),
            Operation::SetFills { fills, .. } => {
                for x in fills {
                    crate::pattern::map_source(&mut x.brush, &mut { at_copy });
                }
            }
            Operation::SetStrokes { strokes, .. } => {
                for s in strokes {
                    crate::pattern::map_source(&mut s.brush, &mut { at_copy });
                }
            }
            _ => {}
        }
    }
    for (_, _, copy) in &mut inserts {
        for k in copy.iter_mut() {
            if let Some(link) = &mut k.brush {
                link.of = at_copy(link.of);
            }
            crate::pattern::map_sources(&mut k.paint, at_copy);
        }
    }

    // Each parent's final order: the survivors, the new main's order where the
    // instance still had the old main's, and the inserts at their anchors.
    let mut ops: Vec<Operation> = Vec::new();
    ops.extend(deletes.iter().map(|id| Operation::DeleteNode { id: *id }));
    ops.extend(cuts.iter().map(|id| Operation::SetLink {
        id: *id,
        link: None,
    }));
    ops.extend(fields);
    let mut hosts: Vec<(NodeId, NodeId)> = matched
        .iter()
        .filter_map(|(o, n)| cp.get(o).map(|c| (*c, *n)))
        .filter(|(c, _)| !deleted.contains(c))
        .collect();
    hosts.sort();
    for (c, s_new) in hosts {
        let Some(cn) = doc.get(c) else { continue };
        let mut kids: Vec<NodeId> = cn
            .children
            .iter()
            .copied()
            .filter(|k| !deleted.contains(k))
            .collect();
        // The root's old source is `from`, whatever its link says (a swap).
        let s_old = if c == root {
            from
        } else {
            doc.get(c).and_then(|n| n.link).unwrap_or(from)
        };
        let s_old_kids = doc
            .get(s_old)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        let s_new_kids = doc
            .get(s_new)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        let src_of = |k: NodeId| doc.get(k).and_then(|n| n.link);
        // Reorder the matched ones into the new main's order, in their slots, if
        // the instance still had the old main's.
        let linked: Vec<NodeId> = kids
            .iter()
            .filter_map(|k| src_of(*k))
            .filter(|s| s_old_kids.contains(s) && matched.contains_key(s))
            .collect();
        let old_order: Vec<NodeId> = s_old_kids
            .iter()
            .copied()
            .filter(|s| linked.contains(s))
            .collect();
        if linked == old_order {
            let new_order: Vec<NodeId> = s_new_kids
                .iter()
                .filter_map(|n| linked.iter().find(|o| matched.get(o) == Some(n)).copied())
                .collect();
            let slots: Vec<usize> = (0..kids.len())
                .filter(|&i| src_of(kids[i]).is_some_and(|s| linked.contains(&s)))
                .collect();
            let cur = kids.clone();
            for (slot, s) in slots.into_iter().zip(&new_order) {
                if let Some(k) = cur.iter().find(|k| src_of(**k) == Some(*s)) {
                    kids[slot] = *k;
                }
            }
        }
        // The inserts under this host, at their anchors among the new main's
        // siblings, through each kid's new source.
        let new_src = |k: NodeId| src_of(k).and_then(|s| matched.get(&s).copied());
        let mut placed: Vec<(NodeId, NodeId)> = kids
            .iter()
            .map(|k| (*k, new_src(*k).unwrap_or(*k)))
            .collect();
        // Appended, then put in place by the reorders below: the deletes have
        // already shortened the list, so its length is the only safe index.
        for (host, s_new_child, copy) in inserts.iter().filter(|(h, _, _)| *h == c) {
            let ids_now: Vec<NodeId> = placed.iter().map(|(k, _)| *k).collect();
            let at = crate::propagate::anchor(&s_new_kids, *s_new_child, &ids_now, |s| {
                placed.iter().find(|(_, src)| *src == s).map(|(k, _)| *k)
            });
            ops.push(Operation::InsertSubtree {
                nodes: copy.clone(),
                parent: *host,
                index: placed.len(),
            });
            placed.insert(at.min(placed.len()), (copy[0].id, *s_new_child));
        }
        let target: Vec<NodeId> = placed.iter().map(|(k, _)| *k).collect();
        let before: Vec<NodeId> = cn
            .children
            .iter()
            .copied()
            .filter(|k| !deleted.contains(k))
            .collect();
        if target != before {
            ops.extend(
                target
                    .iter()
                    .enumerate()
                    .map(|(i, id)| Operation::Reorder { id: *id, index: i }),
            );
        }
    }
    Some(ops)
}

/// Each layer below `main` with its **name path** — the names from just below
/// `main` down to it, each with its index among same-named siblings — every
/// layer listed after its parent. Each layer is named by the node `name_of`
/// answers for it ([`rewrite`]'s bases). A layer `skip` answers true for is left
/// out with everything under it, and counts toward no sibling's index (a layer
/// the slot adds, §15 D1004 (1)).
fn paths_by(
    doc: &Document,
    main: NodeId,
    name_of: impl Fn(NodeId) -> NodeId,
    skip: impl Fn(NodeId) -> bool,
) -> Vec<(NodeId, Vec<(String, usize)>)> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, Vec<(String, usize)>)> = vec![(main, Vec::new())];
    while let Some((id, path)) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        let mut seen: FxHashMap<String, usize> = FxHashMap::default();
        for c in &n.children {
            if skip(*c) {
                continue;
            }
            let Some(cn) = doc.get(name_of(*c)).or_else(|| doc.get(*c)) else {
                continue;
            };
            let k = seen.entry(cn.name.clone()).or_default();
            let mut p = path.clone();
            p.push((cn.name.clone(), *k));
            *k += 1;
            out.push((*c, p.clone()));
            stack.push((*c, p));
        }
    }
    out
}

/// The main a source subtree shows, and how to read one of its nodes as that
/// main's own ([`rewrite`]'s *base*, §15 D991): a node's content sources walked
/// down until they land in the shown main. For a main the node itself.
struct Base {
    shown: FxHashSet<NodeId>,
}

impl Base {
    fn of(doc: &Document, top: NodeId) -> Self {
        let shown = crate::swap::shown_main(doc.node_map(), top).unwrap_or(top);
        Self {
            shown: crate::build::subtree_nodes(doc, &[shown])
                .into_iter()
                .collect(),
        }
    }

    /// Whether `id` is a node of the shown main.
    fn shows(&self, id: NodeId) -> bool {
        self.shown.contains(&id)
    }

    /// The node of the shown main `s` copies, or `s` itself when its chain
    /// never lands there — a layer the slot adds of its own.
    fn of_node(&self, doc: &Document, s: NodeId) -> NodeId {
        let mut at = s;
        // Bounded by the document, as `shown_main` is: the walk is as long as
        // the slot's nesting, which the shown main's own size says nothing about.
        for _ in 0..=doc.node_map().len() {
            if self.shown.contains(&at) {
                return at;
            }
            match crate::swap::content_source(doc, at) {
                Some(next) => at = next,
                None => break,
            }
        }
        s
    }
}

/// What [`carry`] leaves alone on the node it rewrites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keep {
    Nothing,
    /// A switched root's placement, its own as an instance root's always is.
    Placement,
    /// A swapped root's slot fields (`swap::is_slot_field`, §15 D983 (3)).
    Slot,
}

/// The field edits a switch makes to the counterpart `c`: every field of `s_new`
/// where `c` still held `s_old`'s value — `propagate::follow`, the propagation
/// pass's rule, applied as though `s_old` had become `s_new` — but what `keep`
/// keeps. `s_old` is the node an override is measured against, which for a swap
/// is the counterpart in the main the slot shows rather than the slot's own
/// (`rewrite`'s `base_of`, §15 D991).
fn carry(doc: &Document, c: NodeId, s_old: NodeId, s_new: NodeId, keep: Keep) -> Vec<Operation> {
    use crate::reset::{field_key, state_ops};
    let (Some(cn), Some(on), Some(nn)) = (doc.get(c), doc.get(s_old), doc.get(s_new)) else {
        return Vec::new();
    };
    let olds: FxHashMap<_, Operation> = state_ops(on)
        .into_iter()
        .filter_map(|op| Some((field_key(&op)?, op)))
        .collect();
    let curs: FxHashMap<_, Operation> = state_ops(cn)
        .into_iter()
        .filter_map(|op| Some((field_key(&op)?, op)))
        .collect();
    let mut out = Vec::new();
    for new in state_ops(nn) {
        let kept = match keep {
            Keep::Nothing => false,
            Keep::Placement => crate::propagate::is_placement(&new),
            Keep::Slot => crate::swap::is_slot_field(&new),
        };
        if kept {
            continue;
        }
        let Some(key) = field_key(&new) else { continue };
        let (Some(old), Some(cur)) = (olds.get(&key), curs.get(&key)) else {
            continue;
        };
        let original = cur;
        let (old, cur) = rekey_lists(&new, old, cur);
        let (old, cur) = rekey_tracks(on, nn, &new, old, cur);
        let Some(new) = new.retargeted(c) else {
            continue;
        };
        // A brush link or a pattern source compares in the variant's terms;
        // `rewrite` lands it in the copy's once it knows which of the instance's
        // layers copies which.
        use crate::propagate::{op_at, ref_at_source};
        let renamed = cur.clone();
        let cur = op_at(doc, c, cur, ref_at_source);
        match crate::propagate::follow(&new, &old, &cur, c) {
            Some(op) => out.push(op),
            // Tracks renamed to the new variant's items land even where nothing
            // else changed, so none names an item the copy no longer holds.
            None if matches!(renamed, Operation::SetTracks { .. }) && renamed != *original => {
                out.push(renamed);
            }
            None => {}
        }
    }
    out
}

/// For tracks, `old`'s and `cur`'s renamed into `new`'s terms: each item a
/// track keys (a fill, a stroke, an effect) by the position map `rekey_lists`
/// gives those lists between variants `on` and `nn`, then each track to `new`'s
/// track of the same property and side where its own id has no match there.
fn rekey_tracks(
    on: &Node,
    nn: &Node,
    new: &Operation,
    old: Operation,
    cur: Operation,
) -> (Operation, Operation) {
    use crate::motion::{Property as P, Track};
    let Operation::SetTracks { tracks: n, .. } = new else {
        return (old, cur);
    };
    let (fills, strokes, effects) = (
        position_map(&nn.paint().fills, &on.paint().fills),
        position_map(&nn.paint().strokes, &on.paint().strokes),
        position_map(nn.effects(), on.effects()),
    );
    let item = |m: &FxHashMap<ItemId, ItemId>, i: ItemId| m.get(&i).copied().unwrap_or(i);
    let property = |p: P| match p {
        P::Fill(i) => P::Fill(item(&fills, i)),
        P::StopColor { fill, stop } => P::StopColor {
            fill: item(&fills, fill),
            stop,
        },
        P::StrokeColor(i) => P::StrokeColor(item(&strokes, i)),
        P::StrokeWidth(i) => P::StrokeWidth(item(&strokes, i)),
        P::TrimStart(i) => P::TrimStart(item(&strokes, i)),
        P::TrimEnd(i) => P::TrimEnd(item(&strokes, i)),
        P::ShadowX(i) => P::ShadowX(item(&effects, i)),
        P::ShadowY(i) => P::ShadowY(item(&effects, i)),
        P::ShadowBlur(i) => P::ShadowBlur(item(&effects, i)),
        P::ShadowSpread(i) => P::ShadowSpread(item(&effects, i)),
        P::ShadowColor(i) => P::ShadowColor(item(&effects, i)),
        P::Blur(i) => P::Blur(item(&effects, i)),
        p => p,
    };
    let renamed = |list: &[Keyed<Track>]| -> Vec<Keyed<Track>> {
        list.iter()
            .map(|t| {
                t.map(|v| Track {
                    property: property(v.property),
                    ..v.clone()
                })
            })
            .collect()
    };
    let (Operation::SetTracks { id: oi, tracks: o }, Operation::SetTracks { id: ci, tracks: c }) =
        (&old, &cur)
    else {
        return (old, cur);
    };
    let (o, c) = (renamed(o), renamed(c));
    let has = |list: &[Keyed<Track>], id: ItemId| list.iter().any(|k| k.id == id);
    let ids: FxHashMap<ItemId, ItemId> = o
        .iter()
        .filter(|t| !has(n, t.id))
        .filter_map(|t| {
            let m = n.iter().find(|m| {
                !has(&o, m.id)
                    && m.value.property.slot() == t.value.property.slot()
                    && m.value.by_parent == t.value.by_parent
            })?;
            Some((t.id, m.id))
        })
        .collect();
    let rename = |list: Vec<Keyed<Track>>| -> Vec<Keyed<Track>> {
        list.into_iter()
            .map(|k| Keyed::new(item(&ids, k.id), k.value))
            .collect()
    };
    (
        Operation::SetTracks {
            id: *oi,
            tracks: rename(o),
        },
        Operation::SetTracks {
            id: *ci,
            tracks: rename(c),
        },
    )
}

/// `old`'s item ids that have no match in `new`, each to `new`'s item at the
/// same place whose own id is not in `old`: two variants made apart share no
/// item ids, and matching by position is what a switch means.
fn position_map<T>(new: &[Keyed<T>], old: &[Keyed<T>]) -> FxHashMap<ItemId, ItemId> {
    let has = |list: &[Keyed<T>], id: ItemId| list.iter().any(|k| k.id == id);
    old.iter()
        .enumerate()
        .filter(|(i, o)| !has(new, o.id) && new.get(*i).is_some_and(|n| !has(old, n.id)))
        .map(|(i, o)| (o.id, new[i].id))
        .collect()
}

/// For a keyed list, `old`'s and `cur`'s items renamed to `new`'s ids **by
/// position** where an old id has no match in `new` — two variants made apart
/// share no item ids, and matching their fills by position is what a switch
/// means. Anything else passes through.
fn rekey_lists(new: &Operation, old: &Operation, cur: &Operation) -> (Operation, Operation) {
    use Operation as O;
    fn apply<T: Clone>(list: &[Keyed<T>], map: &FxHashMap<ItemId, ItemId>) -> Vec<Keyed<T>> {
        list.iter()
            .map(|k| Keyed::new(map.get(&k.id).copied().unwrap_or(k.id), k.value.clone()))
            .collect()
    }
    macro_rules! lists {
        ($($v:ident { $f:ident }),*) => {
            match (new, old, cur) {
                $((O::$v { $f: n, .. }, O::$v { id: oi, $f: o }, O::$v { id: ci, $f: c }) => {
                    let m = position_map(n, o);
                    (O::$v { id: *oi, $f: apply(o, &m) }, O::$v { id: *ci, $f: apply(c, &m) })
                })*
                _ => (old.clone(), cur.clone()),
            }
        };
    }
    lists!(
        SetFills { fills },
        SetStrokes { strokes },
        SetEffects { effects },
        SetExports { exports },
        SetReactions { reactions },
        SetLayoutGrids { grids }
    )
}
