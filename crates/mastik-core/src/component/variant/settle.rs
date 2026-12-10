//! The commit-time pass that keeps variants, their names and their sets'
//! properties within the rules.

use super::*;

// ── The commit-time pass ─────────────────────────────────────────────────────

/// What a transaction owes the variant and property rules, so that no door —
/// a drag into a set, a delete, a duplicate, an undo-free paste — has to know
/// about them. `component::settle_links`' shape: the transaction is applied to a
/// scratch copy and the tree it leaves is asked:
///
/// - **every variant fits its set**: a main that arrived in a set keeps the values
///   it brought where they still fit, takes the property's first value where one
///   does not, and takes the **first free combination** when it brought none; a
///   node that left its set, or stopped being a main, drops its values;
/// - **every root holds the set's one element**: a root that joined takes the
///   roots' already there, else the default variant's;
/// - **every variant carries its derived name** ([`derived_name`]) — written here,
///   before the propagation pass, so instances still holding the old name follow;
/// - **properties sit on an owner**: a variant's move to its set, merged by name
///   and kind; a node that is no longer a main or a set loses them;
/// - **every binding still fits**: a bound layer deleted, moved out of the
///   owner's mains, or bound twice for one field is unbound;
/// - **a set's showing covers every variant**: the nested instance at a shown
///   slot's name path in each variant is bound, so a main that joins the set by
///   any door is bound as [`set_shown`] would have bound it.
///
/// Empty for a document with no set, variant or property and a transaction that
/// makes none.
///
/// `src` is for the merge alone: a variant's property pushed onto its set under
/// an id the set already holds is re-keyed. *Duplicate as component* copies a
/// main's properties with their ids (D980's copy rule), so combining the two
/// after the copy's property was renamed pushed both under one id, and every edit
/// by id of the second then hit the first.
pub fn settle(doc: &Document, tx: &Transaction, src: &mut IdSource) -> Vec<Operation> {
    let makes = tx.0.iter().any(|op| {
        matches!(
            op,
            Operation::SetVariantSet { .. }
                | Operation::SetVariant { .. }
                | Operation::SetProperties { .. }
        )
    });
    // **Only an edit that can break a rule pays for the scratch copy** — the
    // clone is this pass's whole cost and the commit runs it on every edit: the
    // tree changing shape, a main made or unmade, a variant renamed by hand, a
    // layer renamed inside a set that shows a slot (its name path may now be shown) — or
    // a link moved, since a swap or nested binding fits only a node linked to a
    // main (`kind_fits`): a detach of a bound or shown slot was refused at the
    // commit.
    let can_break = makes
        || tx.0.iter().any(|op| match op {
            Operation::CreateNode { .. }
            | Operation::DeleteNode { .. }
            | Operation::InsertSubtree { .. }
            | Operation::Reparent { .. }
            | Operation::SetComponent { .. }
            | Operation::SetLink { .. }
            | Operation::SetSwap { .. } => true,
            Operation::SetName { id, .. } => {
                doc.get(*id).is_some_and(|n| !n.variant.is_empty()) || in_shown_set(doc, *id)
            }
            // An Image binding fits only a layer with a visible image fill, so
            // an edit to its fills may leave the binding to prune.
            Operation::SetFills { id, .. } => image_bound(doc, *id),
            _ => false,
        });
    let relevant = |n: &Node| n.set.is_some() || !n.variant.is_empty() || !n.props.is_empty();
    // A pasted variant carries its values in its `InsertSubtree`: asked of the
    // document before the paste alone, the gate skipped the pass in a document
    // with no set, and `check` refused the paste.
    let inserts = tx.0.iter().any(|op| match op {
        Operation::InsertSubtree { nodes, .. } => nodes.iter().any(relevant),
        _ => false,
    });
    if !can_break || (!makes && !inserts && !doc.node_map().values().any(relevant)) {
        return Vec::new();
    }
    let mut scratch = doc.clone();
    if scratch.apply_unchecked(tx).is_err() {
        return Vec::new(); // `apply` will refuse it with the reason
    }
    // **A set with a property of no values is `apply`'s to refuse** — read here,
    // its first value panicked the commit before `apply` could answer
    // (invariant 8).
    if scratch
        .node_map()
        .values()
        .filter_map(|n| n.set.as_ref())
        .any(|s| s.props.iter().any(|p| p.values.is_empty()))
    {
        return Vec::new();
    }
    let mut ops = Vec::new();
    let mut ids: Vec<NodeId> = scratch.node_map().keys().copied().collect();
    ids.sort();

    // Values: off a node that is not a variant; fitted onto one that is.
    let mut props_moved: FxHashMap<NodeId, Vec<Keyed<Property>>> = FxHashMap::default();
    for &id in &ids {
        let n = scratch.get(id).expect("listed");
        let set = n
            .parent
            .and_then(|p| scratch.get(p))
            .filter(|p| n.component && p.set.is_some());
        match set {
            None if !n.variant.is_empty() => ops.push(Operation::SetVariant {
                id,
                values: Vec::new(),
            }),
            None => {}
            Some(_) if !n.props.is_empty() => {
                props_moved.insert(id, n.props.clone());
            }
            Some(_) => {}
        }
        if !n.props.is_empty() && !n.component && n.set.is_none() {
            ops.push(Operation::SetProperties {
                id,
                props: Vec::new(),
            });
        }
    }
    let mut sets: Vec<NodeId> = ids
        .iter()
        .copied()
        .filter(|id| scratch.get(*id).is_some_and(|n| n.set.is_some()))
        .collect();
    sets.sort();
    for &s in &sets {
        let set = scratch.get(s).and_then(|n| n.set.clone()).expect("a set");
        let vs = variants(&scratch, s);
        let fits = |v: &[String]| {
            v.len() == set.props.len()
                && v.iter().zip(&set.props).all(|(x, p)| p.values.contains(x))
        };
        let mut taken: FxHashSet<Vec<String>> = vs
            .iter()
            .filter_map(|v| scratch.get(*v).map(|n| n.variant.clone()))
            .filter(|v| fits(v))
            .collect();
        for &v in &vs {
            let cur = scratch.get(v).expect("a variant").variant.clone();
            let next = if fits(&cur) {
                cur.clone()
            } else if cur.len() == set.props.len() {
                cur.iter()
                    .zip(&set.props)
                    .map(|(x, p)| {
                        if p.values.contains(x) {
                            x.clone()
                        } else {
                            p.values[0].clone()
                        }
                    })
                    .collect()
            } else {
                let free = first_free(&set, &taken);
                taken.insert(free.clone());
                free
            };
            if next != cur {
                ops.push(Operation::SetVariant {
                    id: v,
                    values: next.clone(),
                });
            }
            let name = derived_name(&next);
            if scratch.get(v).is_some_and(|n| n.name != name) {
                ops.push(Operation::SetName { id: v, name });
            }
        }
        // A set has one element on all its roots: a root that joined takes the
        // element of the roots already there, else the default variant's.
        let before = match doc.get(s).is_some_and(|n| n.set.is_some()) {
            true => variants(doc, s),
            false => Vec::new(),
        };
        let source = vs
            .iter()
            .copied()
            .find(|v| before.contains(v))
            .or_else(|| crate::kit::default_variant(&scratch, s));
        if let Some(element) = source.and_then(|v| scratch.get(v)).map(|n| n.element) {
            for &v in &vs {
                if scratch.get(v).is_some_and(|n| n.element != element) {
                    ops.push(Operation::SetElement { id: v, element });
                }
            }
        }
        // A variant's properties are its set's: merged by name and kind.
        let mut props = scratch.get(s).expect("a set").props.clone();
        let mut grew = false;
        for v in vs {
            let Some(moved) = props_moved.remove(&v) else {
                continue;
            };
            ops.push(Operation::SetProperties {
                id: v,
                props: Vec::new(),
            });
            for mut p in moved {
                match props
                    .iter_mut()
                    .find(|q| q.kind == p.kind && (q.name == p.name || p.kind == PropKind::Nested))
                {
                    Some(q) => q.bound.extend(p.bound.iter().copied()),
                    None => {
                        // An id the set already holds — another variant's copy of
                        // this property, renamed — is re-keyed.
                        if props.iter().any(|q| q.id == p.id) {
                            p.id = src.mint_item();
                        }
                        props.push(p);
                    }
                }
                grew = true;
            }
        }
        if grew {
            ops.push(Operation::SetProperties { id: s, props });
        }
    }
    // Apply what is decided so far, and prune the bindings on the result.
    if scratch.apply_unchecked(&Transaction(ops.clone())).is_err() {
        return ops;
    }
    let owed: FxHashMap<NodeId, Vec<NodeId>> = sets
        .iter()
        .filter_map(|&s| {
            let showing = scratch
                .get(s)?
                .props
                .iter()
                .find(|p| p.kind == PropKind::Nested)?;
            let more = owed_slots(&scratch, s, &showing.bound);
            (!more.is_empty()).then_some((s, more))
        })
        .collect();
    let nodes = scratch.node_map();
    for &id in &ids {
        let Some(n) = nodes.get(&id) else { continue };
        if n.props.is_empty() {
            continue;
        }
        let reserved: Vec<String> = n
            .set
            .iter()
            .flat_map(|s| s.props.iter().map(|p| p.name.clone()))
            .collect();
        let mut fields: FxHashSet<(NodeId, PropKind)> = FxHashSet::default();
        let mut names: FxHashSet<String> = FxHashSet::default();
        let mut next: Vec<Keyed<Property>> = Vec::new();
        for p in n.props.iter() {
            let mut p = p.clone();
            let kind = p.kind;
            if kind == PropKind::Nested {
                p.bound.extend(owed.get(&id).into_iter().flatten().copied());
            }
            p.bound.retain(|b| {
                nodes
                    .get(b)
                    .is_some_and(|bn| binding_fits(nodes, id, bn) && kind_fits(nodes, kind, bn))
                    && fields.insert((*b, kind))
            });
            // The showing is nameless and merges by kind alone: one per owner.
            if kind == PropKind::Nested {
                match next.iter_mut().find(|q| q.kind == PropKind::Nested) {
                    Some(q) => q.bound.extend(p.bound.iter().copied()),
                    None => {
                        p.name = String::new();
                        next.push(p);
                    }
                }
                continue;
            }
            // A merge can bring a name in twice, or onto a variant property's.
            let mut name = p.name.clone();
            let mut k = 2;
            while name.trim().is_empty() || reserved.contains(&name) || names.contains(&name) {
                name = format!("{} {k}", p.name.trim());
                k += 1;
            }
            names.insert(name.clone());
            p.name = name;
            next.push(p);
        }
        // A showing with nothing left to show goes, as `set_shown` takes it away
        // with its last slot — or a main with no other property would keep a
        // disabled *Reset properties* for it (§15 D988).
        next.retain(|q| !(q.kind == PropKind::Nested && q.bound.is_empty()));
        if next != n.props {
            ops.push(Operation::SetProperties { id, props: next });
        }
    }
    ops
}

/// The first combination of `set`'s values, in reading order, that `taken` does
/// not hold — or the first combination of all when every one is taken.
pub fn first_free(set: &VariantSet, taken: &FxHashSet<Vec<String>>) -> Vec<String> {
    let mut at = vec![0usize; set.props.len()];
    let first: Vec<String> = set.props.iter().map(|p| p.values[0].clone()).collect();
    loop {
        let combo: Vec<String> = at
            .iter()
            .zip(&set.props)
            .map(|(i, p)| p.values[*i].clone())
            .collect();
        if !taken.contains(&combo) {
            return combo;
        }
        // Odometer, the last property turning fastest.
        let mut k = set.props.len();
        loop {
            if k == 0 {
                return first;
            }
            k -= 1;
            at[k] += 1;
            if at[k] < set.props[k].values.len() {
                break;
            }
            at[k] = 0;
        }
    }
}
