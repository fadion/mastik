//! Vendoring a kit's mains into a document's vault: an insert, a paste carrying
//! them, and the swap picker's offer past the vault.

use super::*;

/// The identity of a node of `src` — a kit's published document — as a vendored
/// copy records it: its own origin when it sits in the kit's vault (a main the
/// kit vendored from a third), else the kit and its id.
pub(super) fn source_origin(src: &Document, kit: &str, version: u32, n: &Node) -> Origin {
    match (&n.origin, src.in_vault(n.id)) {
        (Some(o), true) => o.clone(),
        _ => Origin {
            kit: kit.to_string(),
            node: n.id,
            version,
            name: None,
        },
    }
}

/// Point every layer `n`'s prototype and motion name through `f`: its
/// reactions, its play's layer target, its path tracks and its scroll drive.
/// Vendoring and an update both point through here, so no kind of target is
/// pointed by one and left dangling by the other.
pub(super) fn point_layer_targets(n: &mut Node, f: &mut impl FnMut(NodeId) -> NodeId) {
    if !n.reactions.is_empty() {
        n.reactions = crate::prototype::map_layers(&n.reactions, f);
    }
    if n.play.layer_target().is_some() {
        n.play = n.play.map_layers(f);
    }
    for t in &mut n.tracks {
        t.value.property = t.value.property.map_layers(f);
    }
    n.timeline = n.timeline.map(|t| crate::motion::Timeline {
        drive: t.drive.map_layers(f),
        ..t
    });
}

/// `template` — a captured subtree, top first — without each main below the top
/// that `held` answers for, and that main's own subtree: the document already
/// holds it elsewhere, so a copy of it would put one origin on two vault mains
/// (`VaultRule::DuplicateOrigin`).
fn without_held(template: Vec<Node>, held: impl Fn(&Node) -> bool) -> Vec<Node> {
    let Some(top) = template.first().map(|n| n.id) else {
        return template;
    };
    let mut dropped: FxHashSet<NodeId> = FxHashSet::default();
    // Preorder, so a parent is decided before its children.
    for n in &template {
        let main = n.component || n.set.is_some();
        if n.id != top && (main && held(n) || n.parent.is_some_and(|p| dropped.contains(&p))) {
            dropped.insert(n.id);
        }
    }
    if dropped.is_empty() {
        return template;
    }
    template
        .into_iter()
        .filter(|n| !dropped.contains(&n.id))
        .map(|mut n| {
            n.children.retain(|c| !dropped.contains(c));
            n
        })
        .collect()
}

/// The ops that vendor `main` — a main or a variant of `kit`'s published state —
/// into `doc`'s vault, with every kit main it reaches (§5.3e), and the id in
/// `doc` that `main`'s copy has. Nothing is vendored twice: a node `doc` already
/// holds, matched by its [`Origin::key`], is reused, whatever version it is at
/// and wherever it sits — a held main a later publish moved into an unheld set
/// stays where it is, and the set is copied without it. Bringing it up to date,
/// and moving it in, is an update's job, not an insert's.
///
/// A variant is vendored with its whole set. Every node is minted a fresh id
/// here (§15 D1010); links, swaps and bound layers that pointed across mains in
/// the kit are pointed at the copies.
pub fn vendor(
    doc: &Document,
    ids: &mut IdSource,
    kit: &str,
    version: u32,
    published: &Published,
    main: NodeId,
) -> Result<(Vec<Operation>, NodeId), KitError> {
    let (src, name) = (published.document(), published.name());
    if !crate::meta::DocumentMeta::is_wellformed_id(kit) {
        return Err(KitError::KitId);
    }
    let is_main = src.get(main).is_some_and(|n| n.component);
    let first = top_of(src, main)
        .filter(|_| is_main)
        .ok_or(KitError::NotPublished(main))?;

    let mut held = held_index(doc);
    let key = |n: &Node| source_origin(src, kit, version, n).owned_key();

    let mut copies: Vec<Vec<Node>> = Vec::new();
    let mut templates: Vec<Node> = Vec::new();
    let mut queue = vec![first];
    let mut queued: FxHashSet<NodeId> = queue.iter().copied().collect();
    while let Some(t) = queue.pop() {
        let top = src.get(t).ok_or(KitError::Incomplete(t))?;
        if find(doc, &held, &key(top)).is_some() {
            continue;
        }
        let template = src.capture_subtree(t).ok_or(KitError::Incomplete(t))?;
        let template = without_held(template, |n| find(doc, &held, &key(n)).is_some());
        for r in refs_out(&template) {
            let rt = top_of(src, r).ok_or(KitError::Incomplete(r))?;
            if queued.insert(rt) {
                queue.push(rt);
            }
        }
        let (mut copy, _) =
            crate::document::remap_subtree(&template, ids).ok_or(KitError::Incomplete(t))?;
        for (c, s) in copy.iter_mut().zip(&template) {
            c.origin = Some(source_origin(src, kit, version, s));
            held.insert(key(s), c.id);
        }
        // A path track names the published outline, which within the copy is
        // the copy's: `remap_subtree` keeps it, as a copy in one document should.
        let here: FxHashMap<NodeId, NodeId> = template
            .iter()
            .zip(&copy)
            .map(|(s, c)| (s.id, c.id))
            .collect();
        for c in &mut copy {
            for t in &mut c.tracks {
                t.value.property = t
                    .value
                    .property
                    .map_layers(&mut |l| here.get(&l).copied().unwrap_or(l));
            }
        }
        // The kit's name on the top node, for when the kit cannot be found — only
        // on a main **of this kit**: a third kit's main keeps the name it arrived
        // with, or none, rather than taking the name of the kit it came through
        // (`D1014`'s fix (c)).
        if let Some(o) = copy.first_mut().and_then(|c| c.origin.as_mut())
            && o.name.is_none()
            && o.kit == kit
        {
            o.name = name.map(str::to_string);
        }
        templates.extend(template);
        copies.push(copy);
    }

    // Point what crossed mains in the kit at the copies — `remap_subtree` left
    // every reference outside its own template as the kit's id.
    //
    // A node whose main `doc` holds at an older version, without that node — a
    // variant or a layer a later publish added — has nowhere to land: that is
    // an update owed, named as one rather than as a broken kit.
    let resolve = |r: NodeId| -> Result<NodeId, KitError> {
        let n = src.get(r).ok_or(KitError::Incomplete(r))?;
        if let Some(found) = find(doc, &held, &key(n)) {
            return Ok(found);
        }
        let top = top_of(src, r).and_then(|t| src.get(t));
        match top.and_then(|t| find(doc, &held, &key(t))) {
            Some(_) => Err(KitError::NeedsUpdate(r)),
            None => Err(KitError::Incomplete(r)),
        }
    };
    // 🚨 **A frozen copy never lands on a live node** (§15 D1036 (2)): `find`'s
    // own-kit arm answers a node of `doc` itself when the kit being vendored from
    // was built on this one — its copy then linked out of the vault, and every
    // structural edit of that main was refused for good, naming nothing. Refused
    // here, naming it.
    let into_vault = |r: NodeId| -> Result<NodeId, KitError> {
        let found = resolve(r)?;
        if doc.contains(found) && !doc.in_vault(found) {
            return Err(KitError::Circular(main_holding(doc, found)));
        }
        Ok(found)
    };
    // Dependencies first, so each insert's links already have somewhere to land
    // when the transaction is read in order — the checks run after the last op
    // either way.
    copies.reverse();
    for copy in &mut copies {
        let inside: FxHashSet<NodeId> = copy.iter().map(|n| n.id).collect();
        for n in copy.iter_mut() {
            if let Some(l) = n.link
                && !inside.contains(&l)
            {
                n.link = Some(into_vault(l)?);
            }
            if let Some(s) = n.swap
                && !inside.contains(&s)
            {
                n.swap = Some(into_vault(s)?);
            }
            for p in &mut n.props {
                for b in &mut p.value.bound {
                    if !inside.contains(b) {
                        *b = into_vault(*b)?;
                    }
                }
                // A preferred main is pointed at where the document holds it and
                // never vendored for its sake: unheld, it is passed over.
                for q in &mut p.value.preferred {
                    if !inside.contains(q)
                        && let Some(found) = src.get(*q).and_then(|m| find(doc, &held, &key(m)))
                    {
                        *q = found;
                    }
                }
            }
            // A target may dangle, so one with nowhere to land is kept as it is.
            let mut f = |t| match inside.contains(&t) {
                true => t,
                false => into_vault(t).unwrap_or(t),
            };
            point_layer_targets(n, &mut f);
        }
    }
    let shown = resolve(main)?;
    // The variables and styles the copies read, held here and the copies
    // pointed at them (§15 D1064) — a held one reused, whatever its version.
    let tokens = crate::kit_tokens::plan(
        doc,
        ids,
        &crate::kit_tokens::Source {
            vars: src.variables(),
            styles: src.styles(),
            kit: Some((kit, version, name)),
        },
        &templates,
        None,
        &crate::kit_tokens::Kept::default(),
    )?;
    let mut scripts = doc.scripts().to_vec();
    let mut script_ops = Vec::new();
    for copy in &mut copies {
        for n in copy.iter_mut() {
            tokens.apply(n);
            carry_scripts(n, src, ids, &mut scripts, &mut script_ops);
        }
    }
    let mut images: Vec<(crate::ImageId, crate::ImageEntry)> = Vec::new();
    for copy in &copies {
        for id in crate::build::image_ids_in(copy) {
            if let Some(e) = src.image(&id)
                && !images.iter().any(|(i, _)| *i == id)
            {
                images.push((id, e.clone()));
            }
        }
    }
    let mut out = crate::build::missing_image_ops(doc, &images);
    if copies.is_empty() {
        return Ok((out, shown));
    }
    out.extend(tokens.ops);
    out.extend(script_ops);
    // Opened only when something goes in — a kit inserting its own main into
    // itself vendors nothing ([`find`]) and must not leave an empty vault.
    let vault = match doc.vault() {
        Some(v) => v,
        None => {
            let v = ids.mint();
            out.push(Operation::OpenVault { id: v });
            v
        }
    };
    let base = doc.get(vault).map_or(0, |v| v.children.len());
    for (i, nodes) in copies.into_iter().enumerate() {
        out.push(Operation::InsertSubtree {
            nodes,
            parent: vault,
            index: base + i,
        });
    }
    Ok((out, shown))
}

/// `n`'s reactions with each *Run script* of a script `src` holds pointed at
/// the document's own copy of it, since a kit's scripts are not the
/// document's and play runs document scripts only. The copy is a script in
/// `held` with the same name and source, else a new one, added to `held` and
/// by an op in `out`, its name numbered past any taken. A script `src` does not
/// hold is kept as it is.
pub(super) fn carry_scripts(
    n: &mut Node,
    src: &Document,
    ids: &mut IdSource,
    held: &mut Vec<crate::script::Script>,
    out: &mut Vec<Operation>,
) {
    if crate::prototype::refs(&n.reactions).1.is_empty() {
        return;
    }
    n.reactions = crate::prototype::map_refs(&n.reactions, &mut |v| v, &mut |s| {
        if held.iter().any(|h| h.id == s) {
            return s;
        }
        let Some(theirs) = src.scripts().iter().find(|x| x.id == s) else {
            return s;
        };
        if let Some(mine) = held
            .iter()
            .find(|h| h.name == theirs.name && h.source == theirs.source)
        {
            return mine.id;
        }
        let script = crate::script::Script {
            id: ids.mint_script(),
            name: crate::script::free_name(held, &theirs.name),
            source: theirs.source.clone(),
        };
        out.push(Operation::AddScript {
            script: script.clone(),
            index: held.len(),
        });
        let id = script.id;
        held.push(script);
        id
    });
}

/// Every vault node `doc` holds, by its origin's identity.
pub(super) fn held_index(doc: &Document) -> FxHashMap<(String, NodeId), NodeId> {
    let mut held = FxHashMap::default();
    if let Some(v) = doc.vault() {
        for n in doc.node_map().values() {
            if let Some(o) = &n.origin
                && n.id != v
            {
                held.insert(o.owned_key(), n.id);
            }
        }
    }
    held
}

/// The node in `doc` a vendored identity lands on: a held vault copy, or —
/// when `doc` **is** that kit — the live node itself.
///
/// The second arm is what keeps a kit from vendoring itself: a kit instance
/// pasted back into its kit, or its own main inserted from the picker, would
/// otherwise land a frozen copy of the kit's own main in its own vault, and the
/// instance would stop following the main it was made from. An origin's `node`
/// is the kit's own id ([`Origin`]), so in the kit it names the live main
/// directly.
pub(super) fn find(
    doc: &Document,
    held: &FxHashMap<(String, NodeId), NodeId>,
    key: &(String, NodeId),
) -> Option<NodeId> {
    if let Some(h) = held.get(key) {
        return Some(*h);
    }
    let (kit, node) = key;
    (doc.meta().id.as_deref() == Some(kit.as_str()) && doc.contains(*node) && !doc.in_vault(*node))
        .then_some(*node)
}

/// The vault mains a copy of `subtrees` reaches — through a link, a swap or a
/// bound layer, transitively — captured whole with their origins, for the
/// clipboard to **carry** (§15 D1012, D1010's premise (d)).
///
/// A pasted kit instance then lands in another document still an instance:
/// [`adopt`] vendors what it carries there, where §15 D979 (d)'s rule alone —
/// a link whose source the target lacks is dropped — would detach it. Empty for
/// a copy that reaches no vault, which is nearly every copy.
pub fn carried(doc: &Document, subtrees: &[Vec<Node>]) -> Vec<Vec<Node>> {
    let mut out: Vec<Vec<Node>> = Vec::new();
    let mut seen: FxHashSet<NodeId> = FxHashSet::default();
    let mut pending = refs_out(subtrees.iter().flatten());
    while let Some(r) = pending.pop() {
        if !doc.in_vault(r) {
            continue;
        }
        let Some(t) = top_of(doc, r) else { continue };
        if !seen.insert(t) {
            continue;
        }
        let Some(captured) = doc.capture_subtree(t) else {
            continue;
        };
        pending.extend(refs_out(&captured));
        out.push(captured);
    }
    out
}

/// Bring carried vault mains into `doc` (§15 D1012): the ops that vendor each
/// one `doc` does not already hold, and the map from every carried id to the
/// id it has in `doc` — the held copy's, matched by [`Origin::key`], or a fresh
/// one. A held main carried inside an unheld one is reused where it is held. A
/// paste back into the document it came from maps every id to itself and emits
/// nothing.
///
/// A carried node with no origin, or whose top `doc` holds without it (another
/// version, which grew or lost a layer), is left out of the map, and whatever
/// linked to it lands detached by the ordinary rule.
///
/// 🚨 **Except a node a fresh copy reaches** (§15 D1036 (7)): a kit main carried
/// fresh that nests one `doc` holds at an older version, without the layer the
/// copy links to, was inserted into the vault with the link dangling — no
/// `settle_copy` runs on a vault insert — and the whole paste was refused as a
/// broken link. That is an update owed, [`KitError::NeedsUpdate`] naming the
/// held main, as the picker answers for the same main. And a fresh copy reaching
/// a live main of `doc` — a kit built on this one — is [`KitError::Circular`],
/// as [`vendor()`] answers (D1036 (2)).
pub fn adopt(
    doc: &Document,
    ids: &mut IdSource,
    kits: &[Vec<Node>],
) -> Result<(Vec<Operation>, FxHashMap<NodeId, NodeId>), KitError> {
    let held = held_index(doc);
    let key = |n: &Node| n.origin.as_ref().map(Origin::owned_key);
    let landed = |n: &Node| key(n).and_then(|k| find(doc, &held, &k));
    let mut map: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    let mut fresh: Vec<Vec<Node>> = Vec::new();
    for template in kits {
        let Some(top) = template.first() else {
            continue;
        };
        if landed(top).is_some() {
            for n in template {
                if let Some(h) = landed(n) {
                    map.insert(n.id, h);
                }
            }
            continue;
        }
        if template.iter().any(|n| n.origin.is_none()) {
            continue;
        }
        // 🚨 **A kit never vendors itself, by paste either** (§15 D1023): a main
        // of this very kit that is no longer here — deleted, then an instance
        // copied from a consumer pasted back — is not `landed`, and copying it in
        // would open a vault in the kit holding a copy of its own main, two frozen
        // nodes later carrying one origin key. Left out, the paste lands
        // detached, as a link to any missing source does.
        if top
            .origin
            .as_ref()
            .is_some_and(|o| doc.meta().id.as_deref() == Some(o.kit.as_str()))
        {
            continue;
        }
        // A carried node held below another top — a main the carrying document's
        // newer publish moved into this set — is reused where it is held.
        for n in template {
            if let Some(h) = landed(n) {
                map.insert(n.id, h);
            }
        }
        let template = without_held(template.clone(), |n| landed(n).is_some());
        let Some((mut copy, _)) = crate::document::remap_subtree(&template, ids) else {
            continue;
        };
        for (c, t) in copy.iter_mut().zip(&template) {
            c.origin = t.origin.clone();
            map.insert(t.id, c.id);
        }
        fresh.push(copy);
    }
    // Where each carried node's top is, for a reference the map cannot point.
    let top_of_carried: FxHashMap<NodeId, &Node> = kits
        .iter()
        .filter_map(|t| t.first().map(|top| (t, top)))
        .flat_map(|(t, top)| t.iter().map(move |n| (n.id, top)))
        .collect();
    // A carried node left out above — no origin, or this kit's own main no
    // longer here (D1023) — is a source nothing will hold: what links to it
    // lands detached, the ordinary rule. In a fresh vault copy that has to be
    // done here, as no `settle_copy` runs on a vault insert (the record's
    // reading of `adb8e1f`: the dangling link refused the paste whole).
    let mut cut: FxHashSet<NodeId> = FxHashSet::default();
    for copy in &fresh {
        for r in refs_out(copy.iter()) {
            match map.get(&r) {
                Some(&to) if doc.contains(to) && !doc.in_vault(to) => {
                    return Err(KitError::Circular(main_holding(doc, to)));
                }
                Some(_) => {}
                None => {
                    if let Some(top) = top_of_carried.get(&r) {
                        match landed(top) {
                            Some(held) => return Err(KitError::NeedsUpdate(held)),
                            None => {
                                cut.insert(r);
                            }
                        }
                    }
                }
            }
        }
    }
    for copy in &mut fresh {
        relink(copy, &map);
        for n in copy.iter_mut() {
            if n.link.is_some_and(|l| cut.contains(&l)) {
                n.link = None;
            }
            if n.swap.is_some_and(|s| cut.contains(&s)) {
                n.swap = None;
            }
            for p in &mut n.props {
                p.value.bound.retain(|b| !cut.contains(b));
            }
        }
    }
    let mut ops = Vec::new();
    if fresh.is_empty() {
        return Ok((ops, map));
    }
    let vault = match doc.vault() {
        Some(v) => v,
        None => {
            let v = ids.mint();
            ops.push(Operation::OpenVault { id: v });
            v
        }
    };
    let base = doc.get(vault).map_or(0, |v| v.children.len());
    for (i, nodes) in fresh.into_iter().enumerate() {
        ops.push(Operation::InsertSubtree {
            nodes,
            parent: vault,
            index: base + i,
        });
    }
    Ok((ops, map))
}

/// `build::insert_subtrees` for a paste carrying kit mains (§15 D1012): adopt
/// them ([`adopt`]), point the pasted subtrees at the adopted copies, and insert
/// against the document the adoption leaves — so `component::settle_copy` finds
/// each link's source present and keeps it. One transaction, the vendoring
/// first. With nothing carried this is `insert_subtrees` exactly; what
/// [`adopt`] refuses, it refuses.
pub fn insert_carrying(
    doc: &Document,
    ids: &mut IdSource,
    kits: &[Vec<Node>],
    tokens: &crate::kit_tokens::Tokens,
    placements: &[crate::build::Placement],
    offset: kurbo::Vec2,
) -> Result<(Transaction, Vec<NodeId>), KitError> {
    let (mut ops, map) = adopt(doc, ids, kits)?;
    // And the kits' variables and styles the copy reads (§15 D1064), held here
    // first: the adopted copies and the pasted layers are pointed at them.
    let pasted = placements.iter().flat_map(|p| p.nodes.iter());
    let plan =
        crate::kit_tokens::plan_carried(doc, ids, tokens, kits.iter().flatten().chain(pasted))?;
    for op in &mut ops {
        if let Operation::InsertSubtree { nodes, .. } = op {
            nodes.iter_mut().for_each(|n| plan.apply(n));
        }
    }
    let identity = map.values().zip(map.keys()).all(|(a, b)| a == b)
        && plan.vars.iter().all(|(a, b)| a == b)
        && plan.styles.iter().all(|(a, b)| a == b)
        && plan.modes.iter().all(|(a, b)| a == b);
    if ops.is_empty() && plan.ops.is_empty() && identity {
        return Ok(crate::build::insert_subtrees(doc, ids, placements, offset));
    }
    let mut ops: Vec<Operation> = plan.ops.iter().cloned().chain(ops).collect();
    let mut scratch = doc.clone();
    if scratch.apply_unchecked(&Transaction(ops.clone())).is_err() {
        return Ok(crate::build::insert_subtrees(doc, ids, placements, offset));
    }
    let placements: Vec<crate::build::Placement> = placements
        .iter()
        .map(|p| {
            let mut nodes = p.nodes.clone();
            relink(&mut nodes, &map);
            nodes.iter_mut().for_each(|n| plan.apply(n));
            crate::build::Placement {
                nodes,
                parent: p.parent,
                index: p.index,
            }
        })
        .collect();
    let (tx, created) = crate::build::insert_subtrees(&scratch, ids, &placements, offset);
    ops.extend(tx.0);
    Ok((Transaction(ops), created))
}

/// **A document for drawing only**: `doc` with each of `nodes` moved to the top
/// of the first page, last, with its own transform — where an insert of it
/// lands, with no ancestor's transform or layout, and a vault main among them
/// resolved like any other (the picker's tiles and drag picture, and code export
/// writing a kit's mains as components). A node already there stays put. The
/// page's own mode is cleared, so the nodes read the default mode, as the vault
/// they come from does.
///
/// 🚨 **Not a document anything may keep**: the move is applied unchecked, and
/// a vault node on a page breaks the vault's rules. That is nothing to a
/// reader that only draws, which is all this is for.
pub fn as_placed(doc: &Document, nodes: &[NodeId]) -> Document {
    let mut scratch = doc.clone();
    let root = doc.first_page();
    let end = doc.get(root).map_or(0, |r| r.children.len());
    let mut ops: Vec<Operation> = nodes
        .iter()
        .filter(|n| doc.get(**n).is_some_and(|x| x.parent != Some(root)))
        .enumerate()
        .map(|(i, n)| Operation::Reparent {
            id: *n,
            new_parent: root,
            index: end + i,
        })
        .collect();
    if doc.get(root).is_some_and(|r| !r.modes().is_empty()) {
        ops.push(Operation::SetModes {
            id: root,
            modes: Vec::new(),
        });
    }
    if !ops.is_empty() {
        let _ = scratch.apply_unchecked(&Transaction(ops));
    }
    scratch
}

/// Point every link, swap, bound layer and preferred main in `nodes` that `map`
/// knows at its new id — [`adopt`]'s map applied to a pasted subtree, before it is inserted.
pub fn relink(nodes: &mut [Node], map: &FxHashMap<NodeId, NodeId>) {
    let to = |id: &mut NodeId| {
        if let Some(n) = map.get(id) {
            *id = *n;
        }
    };
    for n in nodes {
        if let Some(l) = &mut n.link {
            to(l);
        }
        if let Some(s) = &mut n.swap {
            to(s);
        }
        for p in &mut n.props {
            p.value.bound.iter_mut().for_each(to);
            p.value.preferred.iter_mut().for_each(to);
        }
    }
}

/// The variant a set inserts when it is inserted whole (§5.3e's *a set is listed
/// once and inserts its default variant*): **the one placed first in reading
/// order** — topmost, then leftmost, by its position in the set — which is where
/// the eye starts on a grid of variants and the cell Figma treats as the default
/// too. Ties go to the earlier child. `None` for a set with no variant.
///
/// The build's ruling (§15 D1012): §5.3d defines no default, and storing one
/// would be a field and a control for a question reading order already answers.
pub fn default_variant(doc: &Document, set: NodeId) -> Option<NodeId> {
    let s = doc.get(set)?;
    s.children
        .iter()
        .filter_map(|c| doc.get(*c))
        .filter(|n| n.component)
        .min_by(|a, b| {
            let (pa, pb) = (a.transform.translation(), b.transform.translation());
            pa.y.total_cmp(&pb.y).then(pa.x.total_cmp(&pb.x))
        })
        .map(|n| n.id)
}

/// One kit insert as a single transaction (§5.3e): vendor `main` — a published
/// main, a variant, or a set, which inserts its [`default_variant`] — and place
/// an instance of it as the last child of `parent`, at the main's own transform.
/// Returns the transaction and the instance's id.
///
/// Placing it is the caller's: the vault is never resolved, so the main's
/// bounds are not known here, and the app centres the instance once the
/// transaction has been laid out.
pub fn insert(
    doc: &Document,
    ids: &mut IdSource,
    kit: &str,
    version: u32,
    published: &Published,
    main: NodeId,
    parent: NodeId,
) -> Result<(Transaction, NodeId), KitError> {
    let src = published.document();
    let main = match src.get(main) {
        Some(n) if n.set.is_some() => {
            default_variant(src, main).ok_or(KitError::NotPublished(main))?
        }
        Some(_) => main,
        None => return Err(KitError::NotPublished(main)),
    };
    // The instance is built against the document the vendoring leaves, which
    // holds the main to copy.
    let (mut ops, scratch, shown) = vendored(doc, ids, kit, version, published, main)?;
    let template = scratch
        .capture_subtree(shown)
        .ok_or(KitError::Incomplete(main))?;
    let (tx, created) = crate::build::insert_subtrees_as(
        &scratch,
        ids,
        &[crate::build::Placement {
            nodes: template,
            parent,
            index: None,
        }],
        Default::default(),
        crate::component::MainCopy::Instance,
    );
    let instance = *created.first().ok_or(KitError::Incomplete(main))?;
    ops.extend(tx.0);
    Ok((Transaction(ops), instance))
}

/// [`vendor()`], and the document its ops leave — what a verb that goes on to use
/// the vendored main builds the rest of its transaction against: [`insert`]'s
/// instance, or a swap to a kit main the document has never used (§15 D1019).
/// The vault is never resolved, so the scratch is the only place the copy can be
/// read before the commit.
pub fn vendored(
    doc: &Document,
    ids: &mut IdSource,
    kit: &str,
    version: u32,
    published: &Published,
    main: NodeId,
) -> Result<(Vec<Operation>, Document, NodeId), KitError> {
    let (ops, shown) = vendor(doc, ids, kit, version, published, main)?;
    let mut scratch = doc.clone();
    scratch
        .apply_unchecked(&Transaction(ops.clone()))
        .map_err(|_| KitError::Incomplete(main))?;
    Ok((ops, scratch, shown))
}

/// The mains of kit `kit`'s published state that a swap at `root` could show and
/// `doc` **does not hold yet** — the swap picker's offer past the vault (§15
/// D1019): a pick is vendored at the swap, through [`vendored`], and swapped to
/// in the same transaction. What `doc` already holds of the kit is
/// `swap::options`' to list, as any main of `doc`'s own.
///
/// The same rules as `swap::options`: `root` must take a swap, a main of the
/// **same kind** only, `filter` a prefix of the name and `search` anywhere in it,
/// both without case; sorted by name, then id. A main the kit itself vendored
/// from a third kit — its published vault — is not offered: it is that kit's,
/// and the third kit lists it. ⚠️ **No cycle check here**, unlike
/// `swap::can_swap_to`: a kit main reaches only kit mains, never one of `doc`'s
/// own, so it cannot hold the main `root` sits in. It can hold a kit main an
/// instance around `root` shows; the swap verb's own check runs on the scratch
/// [`vendored`] leaves, so such an offer is refused there rather than committed.
pub fn swap_offers(
    doc: &Document,
    kit: &str,
    published: &Published,
    root: NodeId,
    filter: &str,
    search: &str,
) -> Vec<NodeId> {
    let Some(r) = doc.get(root) else {
        return Vec::new();
    };
    if !crate::swap::can_swap(doc, root) {
        return Vec::new();
    }
    let src = published.document();
    let filter = filter.trim().to_lowercase();
    let search = search.trim().to_lowercase();
    let held = held_index(doc);
    let mut out: Vec<&Node> = src
        .node_map()
        .values()
        .filter(|n| n.component && !src.in_vault(n.id))
        .filter(|n| std::mem::discriminant(&n.kind) == std::mem::discriminant(&r.kind))
        .filter(|n| {
            let name = n.name.to_lowercase();
            name.starts_with(&filter) && name.contains(&search)
        })
        .filter(|n| find(doc, &held, &(kit.to_string(), n.id)).is_none())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    out.into_iter().map(|n| n.id).collect()
}
