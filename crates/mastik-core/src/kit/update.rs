//! Bringing vendored mains up to a kit's new publish, and making one local.

use super::*;

/// What [`update()`] built: the transaction, and which vendored mains it rewrote
/// and which it made local.
#[derive(Clone, Debug)]
pub struct Update {
    /// One transaction for the whole kit — undone in one step.
    pub tx: Transaction,
    /// The vault mains rewritten to the new publish, by their id here.
    pub updated: Vec<NodeId>,
    /// The vault mains the kit no longer publishes, revealed as ordinary mains
    /// of the document (D1011 (3)). Placing them is the caller's: the vault is
    /// never resolved, so nothing here knows the document's content bounds.
    pub made_local: Vec<NodeId>,
    /// Of `updated`, the mains whose sync wrote **more than their version** —
    /// what *"Updated N components"* counts (§15 D1036 (5)): every synced main
    /// moves to the new version, so counting `updated` named untouched mains,
    /// and a version-only publish as N components changed.
    pub changed: Vec<NodeId>,
    /// The vault mains the update deleted — a variant the kit removed from a
    /// set it still publishes (§15 D982 (c), D1036 (4)). Their instances are
    /// detached by the commit, and the caller says so.
    pub removed: Vec<NodeId>,
    /// The kits' variables the update added or rewrote, and those it removed —
    /// their users detached, values kept (§15 D1064).
    pub vars_changed: Vec<crate::variable::VarId>,
    pub vars_removed: Vec<crate::variable::VarId>,
    /// The same for the kits' styles.
    pub styles_changed: Vec<crate::style::StyleId>,
    pub styles_removed: Vec<crate::style::StyleId>,
    /// Of those removed, the variables and styles whose name the publish gives
    /// another of the kit's: removed even while a held top reads them, so a
    /// review never offers holding as a way to keep them.
    pub named_over: (Vec<crate::variable::VarId>, Vec<crate::style::StyleId>),
    /// Pairs `(a, b)` of vault tops this update changes, where
    /// `a` as the update leaves it reaches into `b` — a nested instance, a swap,
    /// a bound layer. Taking `a` without `b` would point `a`'s new version at
    /// `b`'s old one, so a review that holds `b` back holds `a` too. A variant
    /// lifted out of a set, and a lone main combined into one, pair with the
    /// set both ways.
    pub needs: Vec<(NodeId, NodeId)>,
}

/// Bring every main this document vendored from `kit` up to `published`, at
/// `version` (§5.3e; §15 D1016) — **a diff plus an ordinary commit**.
///
/// Each vendored main is rewritten in place to match its node in the new
/// publish: a field that differs is set, a layer the publish added is inserted, a
/// layer it dropped is deleted, the children are put in its order, and every
/// node's origin moves to `version`. The commit's main-edit passes then carry the
/// change to the instances exactly as a hand edit of a main would — overrides
/// surviving by value comparison, instance-side structure by §5.3d's rules — so
/// nothing about instances is decided here. A main the new publish reaches and
/// this document does not hold yet is vendored first. **A main the kit no longer
/// publishes is made local**: moved out of the vault as an ordinary main, its
/// origins cleared — no instance is promoted (D1011 (3)). **A node the kit only
/// moved is moved** — a variant out of its set, a main into a set, a layer into
/// another group — never deleted and copied again (§15 D1022).
///
/// Built against a scratch document that each op is applied to as it is made,
/// so every op is read against the state the ones before it leave, and an op
/// that would change nothing is dropped.
///
/// A main made local lands on `page`, the one the update was accepted from.
pub fn update(
    doc: &Document,
    ids: &mut IdSource,
    page: NodeId,
    kit: &str,
    version: u32,
    published: &Published,
) -> Result<Update, KitError> {
    update_all(doc, ids, page, &[(kit, version, published)])
}

/// [`update()`] for several kits as **one** transaction — *Accept all*, one
/// undo step. Built on one scratch, each kit against the state the ones before
/// it leave, so the commit's propagation runs once over the whole of it.
pub fn update_all(
    doc: &Document,
    ids: &mut IdSource,
    page: NodeId,
    kits: &[(&str, u32, &Published)],
) -> Result<Update, KitError> {
    update_holding(doc, ids, page, kits, &[])
}

/// [`update_all`] with the vault tops in `held` left as they are — the kit
/// update review's unticked components. A held top is neither synced nor made
/// local, keeps its version (so its kit stays offered), and a variable or style
/// the publish removes stays while a held top reads it. The kits' variables and
/// styles are otherwise taken whole. Holding a top that another accepted top
/// needs ([`Update::needs`]) is the caller's to prevent: the accepted one would
/// reach the held one's old version, or fail as [`KitError::NeedsUpdate`].
pub fn update_holding(
    doc: &Document,
    ids: &mut IdSource,
    page: NodeId,
    kits: &[(&str, u32, &Published)],
    held: &[NodeId],
) -> Result<Update, KitError> {
    let held: FxHashSet<NodeId> = held.iter().copied().collect();
    let held = &held;
    // 🚨 **A kit carrying a third kit's newer modes waits for that kit's
    // update when both are accepted** (§15 D1064): each kit is planned against
    // what the ones before it leave, so `[A, B]` with A carrying B's new mode
    // is refused as `Modes(B)` where `[B, A]` takes. The refused kit's own
    // update is moved first, and the whole built again — the failed attempts
    // spend ids and leave gaps, nothing else.
    let mut order: Vec<(&str, u32, &Published)> = kits.to_vec();
    for _ in 0..kits.len() {
        match update_in_order(doc, ids, page, &order, held) {
            Err(KitError::Modes(k)) => match order.iter().position(|(id, _, _)| *id == k) {
                Some(at) if at > 0 => {
                    let moved = order.remove(at);
                    order.insert(0, moved);
                }
                _ => return Err(KitError::Modes(k)),
            },
            other => return other,
        }
    }
    update_in_order(doc, ids, page, &order, held)
}

/// `from`'s entries appended to `to`, each once, in the order first met.
fn push_new<T: PartialEq + Copy>(to: &mut Vec<T>, from: &[T]) {
    for x in from {
        if !to.contains(x) {
            to.push(*x);
        }
    }
}

/// What an update leaves as it is ([`update_holding`]): the held tops, every
/// node in them, and the variables and styles they read.
struct Held<'h> {
    tops: &'h FxHashSet<NodeId>,
    nodes: FxHashSet<NodeId>,
    keep: crate::kit_tokens::Kept,
}

/// What [`update_in_order`]'s passes report, gathered into its [`Update`].
#[derive(Default)]
struct Tally {
    updated: Vec<NodeId>,
    made_local: Vec<NodeId>,
    changed: Vec<NodeId>,
    removed: Vec<NodeId>,
    vars_changed: Vec<crate::variable::VarId>,
    vars_removed: Vec<crate::variable::VarId>,
    styles_changed: Vec<crate::style::StyleId>,
    styles_removed: Vec<crate::style::StyleId>,
    named_over: (Vec<crate::variable::VarId>, Vec<crate::style::StyleId>),
    /// Each variant lifted out of its set, with the set: the two are held or
    /// taken together ([`Update::needs`]).
    lifted: Vec<(NodeId, NodeId)>,
    /// Each lone main the kit combined into a set the document holds, with
    /// that set: taking the set alone would copy the main in a second time.
    combined: Vec<(NodeId, NodeId)>,
}

/// [`update_all`] for `kits` in the order given.
fn update_in_order(
    doc: &Document,
    ids: &mut IdSource,
    page: NodeId,
    kits: &[(&str, u32, &Published)],
    held: &FxHashSet<NodeId>,
) -> Result<Update, KitError> {
    // Every node of a held top, and what they read: nothing in them is
    // synced, moved or forked, and the removals spare what they read.
    let held_nodes: Vec<Node> = held
        .iter()
        .filter(|t| doc.in_vault(**t))
        .flat_map(|t| doc.capture_subtree(*t).unwrap_or_default())
        .collect();
    let in_held: FxHashSet<NodeId> = held_nodes.iter().map(|n| n.id).collect();
    let keep = {
        let (vars, styles) =
            crate::kit_tokens::reached(doc.variables(), doc.styles(), held_nodes.iter());
        crate::kit_tokens::Kept {
            vars: vars.into_iter().collect(),
            styles: styles.into_iter().collect(),
        }
    };
    let Some(&(kit0, version0, published0)) = kits.first() else {
        return Ok(Update {
            tx: Transaction(Vec::new()),
            updated: Vec::new(),
            made_local: Vec::new(),
            changed: Vec::new(),
            removed: Vec::new(),
            vars_changed: Vec::new(),
            vars_removed: Vec::new(),
            styles_changed: Vec::new(),
            styles_removed: Vec::new(),
            named_over: (Vec::new(), Vec::new()),
            needs: Vec::new(),
        });
    };
    let mut b = Builder {
        scratch: doc.clone(),
        ops: Vec::new(),
        kit: kit0,
        version: version0,
        published: published0,
        at: 0,
        later: Vec::new(),
        later_reactions: Vec::new(),
        dropped: Vec::new(),
        // A held top is left as it is: a layer the kit moved out of it into a
        // synced top is copied there fresh, not taken from it.
        keep_out: held.iter().copied().filter(|t| doc.in_vault(*t)).collect(),
        tokens: Default::default(),
    };
    let h = Held {
        tops: held,
        nodes: in_held,
        keep,
    };
    let mut tally = Tally::default();
    for (at, &entry) in kits.iter().enumerate() {
        sync_kit(&mut b, ids, doc, &h, at, entry, &mut tally)?;
    }
    point_later(&mut b, kits, &mut tally.changed)?;
    point_later_reactions(&mut b, kits, &mut tally.changed)?;
    let needs = needs_of(
        &b,
        &tally.changed,
        std::mem::take(&mut tally.lifted),
        std::mem::take(&mut tally.combined),
    );
    tally
        .made_local
        .retain(|t| !only_nested(&b.scratch, *t, kits));
    let ops = close(&mut b, ids, page, &tally.made_local, kits, &h.nodes)?;
    Ok(Update {
        tx: Transaction(ops),
        updated: tally.updated,
        made_local: tally.made_local,
        changed: tally.changed,
        removed: tally.removed,
        vars_changed: tally.vars_changed,
        vars_removed: tally.vars_removed,
        styles_changed: tally.styles_changed,
        styles_removed: tally.styles_removed,
        named_over: tally.named_over,
        needs,
    })
}

/// [`update_in_order`]'s pass for one kit, the `at`-th accepted: its tables
/// planned, its tops classified, synced or made local, what a sync dropped
/// deleted, and frames set to a mode it removed reset.
fn sync_kit<'a>(
    b: &mut Builder<'a>,
    ids: &mut IdSource,
    doc: &Document,
    h: &Held<'_>,
    at: usize,
    (kit, version, published): (&'a str, u32, &'a Published),
    tally: &mut Tally,
) -> Result<(), KitError> {
    let (held, in_held, keep) = (h.tops, &h.nodes, &h.keep);
    let Tally {
        updated,
        made_local,
        changed,
        removed,
        vars_changed,
        vars_removed,
        styles_changed,
        styles_removed,
        named_over,
        lifted,
        combined,
    } = tally;
    (b.kit, b.version, b.published, b.at) = (kit, version, published, at);
    let src = published.document();
    // 🚨 **A main the kit removed forks what it reads before the kit's
    // tables are rewritten** (§15 D1066): a variable only that main read is
    // one the new publish no longer carries, so the plan below removes it and
    // detaches its users — the main among them — and `make_local` at the end
    // would find only one mode's literals, the outcome D1066 rules out. A top
    // whose kit node the publish no longer holds at all is made local for
    // certain; the moved ones classified below fork there, by `make_local`,
    // as before.
    let gone: Vec<Node> = b
        .scratch
        .vault()
        .and_then(|v| b.scratch.get(v))
        .map(|v| v.children.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|t| !held.contains(t))
        .filter(|t| {
            b.scratch
                .get(*t)
                .and_then(|n| n.origin.as_ref())
                .is_some_and(|o| o.kit == kit && src.get(o.node).is_none())
        })
        .flat_map(|t| b.scratch.capture_subtree(t).unwrap_or_default())
        .collect();
    if !gone.is_empty() {
        let fork = crate::kit_tokens::fork(&b.scratch, ids, &gone);
        let mut ops = fork.ops.clone();
        for n in &gone {
            ops.extend(fork.rebind_ops(n, n.link.and_then(|l| b.scratch.get(l))));
        }
        for op in ops {
            b.push(op)?;
        }
    }
    // The kit's variables and styles first (§15 D1064): every one this
    // document holds rewritten to the publish, what it no longer has
    // detached and removed, what it newly reads added — so each main's sync
    // below writes bindings that already have somewhere to land.
    let tokens = crate::kit_tokens::plan(
        &b.scratch,
        ids,
        &crate::kit_tokens::Source {
            vars: src.variables(),
            styles: src.styles(),
            kit: Some((kit, version, published.name())),
        },
        src.node_map().values(),
        Some(kit),
        keep,
    )?;
    for op in tokens.ops.iter().cloned() {
        b.push(op)?;
    }
    // Once each: one kit's plan can add a variable another kit's sync
    // then rewrites, and the summary lists one row per entry.
    push_new(vars_changed, &tokens.changed_vars);
    push_new(vars_removed, &tokens.removed_vars);
    push_new(styles_changed, &tokens.changed_styles);
    push_new(styles_removed, &tokens.removed_styles);
    push_new(&mut named_over.0, &tokens.named_over_vars);
    push_new(&mut named_over.1, &tokens.named_over_styles);
    b.tokens = tokens;
    let mut tops: Vec<NodeId> = b
        .scratch
        .vault()
        .and_then(|v| b.scratch.get(v))
        .map(|v| v.children.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|t| !held.contains(t))
        .filter(|t| {
            b.scratch
                .get(*t)
                .and_then(|n| n.origin.as_ref())
                .is_some_and(|o| o.kit == kit)
        })
        .collect();
    // 🚨 **A main the kit moved between a set and the top level is moved
    // here, never deleted and vendored again** (§15 D1022). Otherwise a
    // variant taken out of its set leaves its set's sync deleting the copy —
    // every instance of it cut loose, the toast saying overrides were kept —
    // and a lone main combined into a set is made local, though still
    // published, its instances no longer following it.
    //
    // A published top held below the vault's top level — the variant taken
    // out — is lifted to it, and synced as a top.
    if let Some(v) = b.scratch.vault() {
        for &p in published.tops() {
            if let Some(h) = b.here(p)
                && !in_held.contains(&h)
                && b.scratch.get(h).and_then(|n| n.parent) != Some(v)
            {
                if let Some(set) = top_of(&b.scratch, h) {
                    lifted.push((h, set));
                }
                let index = b.scratch.get(v).map_or(0, |n| n.children.len());
                b.push(Operation::Reparent {
                    id: h,
                    new_parent: v,
                    index,
                })?;
                tops.push(h);
            }
        }
    }
    // A vault top the kit put inside another top — the main combined into a
    // set — waits for that top's sync, which moves it in ([`Builder::sync`]
    // finds a child anywhere in the vault); a top the document does not hold
    // yet is begun as an empty shell for the sync to fill.
    let mut moving: FxHashSet<NodeId> = FxHashSet::default();
    for t in tops.clone() {
        let Some(x) = b
            .scratch
            .get(t)
            .and_then(|n| n.origin.as_ref())
            .map(|o| o.node)
        else {
            continue;
        };
        if src.get(x).is_none() || src.in_vault(x) {
            continue;
        }
        if let Some(s) = top_of(src, x).filter(|s| *s != x) {
            moving.insert(t);
            if let Some(set) = b.here(s) {
                combined.push((t, set));
            } else {
                let vault = b.scratch.vault().ok_or(KitError::Incomplete(s))?;
                let end = b.scratch.get(vault).map_or(0, |v| v.children.len());
                let shell = b.insert_shell(ids, vault, end, s)?;
                tops.push(shell);
            }
        }
    }
    // A held variant the kit moved into a set the document does not hold is
    // moved the same way: the set is begun as a shell, or no sync would move
    // the variant and its old set's sync would delete it.
    if let Some(v) = b.scratch.vault() {
        let nested: Vec<(NodeId, NodeId)> = b
            .scratch
            .subtree_ids(v)
            .into_iter()
            .filter(|n| !in_held.contains(n))
            .filter_map(|n| {
                let node = b.scratch.get(n)?;
                let o = node.origin.as_ref().filter(|o| o.kit == kit)?;
                (node.component && node.parent != Some(v)).then_some((n, o.node))
            })
            .collect();
        for (n, x) in nested {
            if src.get(x).is_none() || src.in_vault(x) {
                continue;
            }
            let Some(s) = top_of(src, x).filter(|s| *s != x) else {
                continue;
            };
            let now = top_of(&b.scratch, n)
                .and_then(|t| b.scratch.get(t))
                .and_then(|t| t.origin.as_ref())
                .map(|o| o.node);
            if now != Some(s) && b.here(s).is_none() {
                let end = b.scratch.get(v).map_or(0, |n| n.children.len());
                let shell = b.insert_shell(ids, v, end, s)?;
                tops.push(shell);
            }
        }
    }
    // Every top classified before any is synced: a main the kit removed is
    // made local **whole** — kept as a copy where used — so no sync may move a
    // layer out of it, as one that ran first would (§15 D1024: a layer the kit
    // moved from a removed main into another would be taken out of the local
    // copy, and its instances lose it).
    let mut syncing: Vec<(NodeId, NodeId)> = Vec::new();
    for t in tops {
        if moving.contains(&t) {
            continue;
        }
        let Some(x) = b
            .scratch
            .get(t)
            .and_then(|n| n.origin.as_ref())
            .map(|o| o.node)
        else {
            continue;
        };
        let still = src.get(x).is_some() && top_of(src, x) == Some(x) && !src.in_vault(x);
        if still {
            syncing.push((t, x));
        } else {
            made_local.push(t);
            b.keep_out.push(t);
        }
    }
    for (t, x) in syncing {
        let from = b.ops.len();
        b.vendor_reached(ids, x)?;
        b.sync(ids, t, x)?;
        updated.push(t);
        if b.ops[from..]
            .iter()
            .any(|op| !matches!(op, Operation::SetOrigin { .. }))
        {
            changed.push(t);
        }
    }
    // What a sync dropped and no other sync moved away is gone from the
    // publish; what was moved is where its new parent's sync put it.
    // A held node stays where it is: a variant the kit lifted out of a set
    // the user takes is the set's no longer, but is not removed.
    for (n, from) in std::mem::take(&mut b.dropped) {
        if in_held.contains(&n) {
            continue;
        }
        if b.scratch.get(n).and_then(|n| n.parent) == Some(from) {
            if b.scratch.get(n).is_some_and(|n| n.component) {
                removed.push(n);
            } else if let Some(t) = top_of(&b.scratch, from)
                && !changed.contains(&t)
            {
                // A deleted layer is a change of the main that held it,
                // though it falls outside every top's sync (the record's
                // reading of `3b9cfc3`: a main losing its last layer was
                // counted unchanged, and the toast said nothing changed).
                changed.push(t);
            }
            b.push(Operation::DeleteNode { id: n })?;
        }
    }
    // A frame of the document's set to a mode the kit removed reads the
    // mapping again (§15 D1064): an instance whose main set it, and kept it
    // as an override. 🚨 **Not a copy that set it as its main did** — the
    // main is rewritten by its sync and the commit's follow carries that;
    // this write would be read as the user's and keep the copy off its main
    // (the removal's follow filter's shape). The main must still be there
    // for the follow to come from — a variant this update deletes takes its
    // copies off it, and the commit detaches them on the mode this reset is
    // for — and must have set the copy's mode before the update.
    let follows = |n: &Node| {
        let before = doc.get(n.id).map(|x| x.modes.clone());
        let main = n
            .link
            .filter(|l| b.scratch.contains(*l))
            .and_then(|l| doc.get(l))
            .map(|s| s.modes.clone());
        !b.scratch.in_vault(n.id) && main.is_some() && main == before
    };
    let mut stale: Vec<(NodeId, Vec<crate::variable::ModeId>)> = b
        .scratch
        .node_map()
        .values()
        .filter(|n| n.modes.iter().any(|m| !b.scratch.variables().has_mode(*m)))
        .filter(|n| !follows(n))
        .map(|n| {
            let kept = n
                .modes
                .iter()
                .copied()
                .filter(|m| b.scratch.variables().has_mode(*m))
                .collect();
            (n.id, kept)
        })
        .collect();
    stale.sort();
    for (id, modes) in stale {
        b.push(Operation::SetModes { id, modes })?;
    }
    Ok(())
}

/// [`update_in_order`]'s first pass after the syncs: the references a sync
/// could not point yet, now that every main of every kit accepted is synced
/// (§15 D1022).
fn point_later<'a>(
    b: &mut Builder<'a>,
    kits: &[(&'a str, u32, &'a Published)],
    changed: &mut Vec<NodeId>,
) -> Result<(), KitError> {
    for (d, x, at) in std::mem::take(&mut b.later) {
        let (kit, version, published) = kits[at];
        (b.kit, b.version, b.published, b.at) = (kit, version, published, at);
        let n = published.document().get(x).ok_or(KitError::Incomplete(x))?;
        let (link, swap, props) = (n.link, n.swap, n.props.clone());
        let link = link.map(|l| b.resolve(l)).transpose()?;
        let swap = swap.map(|s| b.resolve(s)).transpose()?;
        let mut props = props;
        for p in &mut props {
            for bnd in &mut p.value.bound {
                *bnd = b.resolve(*bnd)?;
            }
        }
        let from = b.ops.len();
        for op in [
            Operation::SetLink { id: d, link },
            Operation::SetSwap { id: d, swap },
            Operation::SetProperties { id: d, props },
        ] {
            b.push(op)?;
        }
        // Pointed after every sync, so outside each top's count above.
        if b.ops.len() > from
            && let Some(t) = top_of(&b.scratch, d)
            && !changed.contains(&t)
        {
            changed.push(t);
        }
    }
    Ok(())
}

/// [`update_in_order`]'s second pass: the reactions, tracks and drives a sync
/// could not point yet, pointed once every sync is done.
fn point_later_reactions<'a>(
    b: &mut Builder<'a>,
    kits: &[(&'a str, u32, &'a Published)],
    changed: &mut Vec<NodeId>,
) -> Result<(), KitError> {
    for (d, _, at) in std::mem::take(&mut b.later_reactions) {
        let (kit, version, published) = kits[at];
        (b.kit, b.version, b.published, b.at) = (kit, version, published, at);
        // The synced reactions, whose variables and scripts are already the
        // document's: only the targets still naming the kit's layers move.
        let mut n = b.scratch.get(d).ok_or(KitError::Incomplete(d))?.clone();
        point_layer_targets(&mut n, &mut |t| b.here(t).unwrap_or(t));
        let Node {
            reactions,
            play,
            tracks,
            timeline,
            ..
        } = n;
        let from = b.ops.len();
        b.push(Operation::SetReactions { id: d, reactions })?;
        b.push(Operation::SetPlay { id: d, play })?;
        b.push(Operation::SetTracks { id: d, tracks })?;
        b.push(Operation::SetTimeline { id: d, timeline })?;
        if b.ops.len() > from
            && let Some(t) = top_of(&b.scratch, d)
            && !changed.contains(&t)
        {
            changed.push(t);
        }
    }
    Ok(())
}

/// [`update_in_order`]'s third pass: what each changed top reaches of another,
/// read off the synced scratch ([`Update::needs`]).
fn needs_of(
    b: &Builder<'_>,
    changed: &[NodeId],
    lifted: Vec<(NodeId, NodeId)>,
    combined: Vec<(NodeId, NodeId)>,
) -> Vec<(NodeId, NodeId)> {
    let mut needs: Vec<(NodeId, NodeId)> = Vec::new();
    for &t in changed {
        let nodes = b.scratch.capture_subtree(t).unwrap_or_default();
        for r in refs_out(&nodes) {
            if let Some(u) = top_of(&b.scratch, r)
                && u != t
                && changed.contains(&u)
                && !needs.contains(&(t, u))
            {
                needs.push((t, u));
            }
        }
    }
    // A lifted variant and the set it left need each other: the variant's row
    // sits under the set in the document, so holding either holds both.
    // A main combined into a set and that set the same, though the main's own
    // row is the set's (its sync moves it in): holding it alone would leave
    // the set's sync copying it in again.
    let lifted = lifted
        .into_iter()
        .filter(|(v, set)| changed.contains(v) && changed.contains(set));
    for (v, set) in lifted.chain(combined) {
        for pair in [(v, set), (set, v)] {
            if !needs.contains(&pair) {
                needs.push(pair);
            }
        }
    }
    needs
}

/// Whether `t`, a vault top an update would make local, is nested by another
/// vault main and used by nothing outside the vault, while the kit that owns it
/// no longer publishes it. Such a main has no instance to reveal it for: it
/// stays in the vault as the kit's frozen copy, as the copy *Make local* leaves
/// behind for the mains nesting it would.
fn only_nested(doc: &Document, t: NodeId, kits: &[(&str, u32, &Published)]) -> bool {
    let removed = doc
        .get(t)
        .and_then(|n| n.origin.as_ref())
        .and_then(|o| {
            let (_, _, p) = kits.iter().find(|(k, _, _)| *k == o.kit)?;
            Some(p.document().get(o.node).is_none())
        })
        .unwrap_or(false);
    let Some(vault) = doc.vault().filter(|_| removed) else {
        return false;
    };
    let inside: FxHashSet<NodeId> = doc.subtree_ids(t).into_iter().collect();
    let mut nested = false;
    for n in doc.node_map().values().filter(|n| !inside.contains(&n.id)) {
        let bound = n.props.iter().flat_map(|p| p.value.bound.iter());
        if n.link
            .iter()
            .chain(&n.swap)
            .chain(bound)
            .any(|r| inside.contains(r))
        {
            if !doc.in_vault(n.id) || n.id == vault {
                return false;
            }
            nested = true;
        }
    }
    nested
}

/// [`update_in_order`]'s last pass: the mains the kits no longer publish made
/// local, and the pictures the update brings put first. Answers every op of
/// the update. Nothing in `held`, the nodes of the tops held back, is touched.
fn close<'a>(
    b: &mut Builder<'a>,
    ids: &mut IdSource,
    page: NodeId,
    made_local: &[NodeId],
    kits: &[(&'a str, u32, &'a Published)],
    held: &FxHashSet<NodeId>,
) -> Result<Vec<Operation>, KitError> {
    for op in make_local(&b.scratch, ids, page, made_local).0 {
        b.push(op)?;
    }
    // A vault node an accepted publish no longer holds — a removed main kept
    // for the vault mains nesting it ([`only_nested`]), or the copy made local
    // leaves behind for them — is the kit's frozen copy at this version, so the
    // kit is not offered again for it.
    let stale: Vec<(NodeId, Origin)> = b
        .scratch
        .vault()
        .map(|v| b.scratch.subtree_ids(v))
        .unwrap_or_default()
        .into_iter()
        .filter(|n| !held.contains(n))
        .filter_map(|n| {
            let o = b.scratch.get(n)?.origin.as_ref()?;
            let &(_, version, p) = kits.iter().find(|(k, _, _)| *k == o.kit)?;
            (o.version != version && p.document().get(o.node).is_none()).then(|| {
                let mut o = o.clone();
                o.version = version;
                (n, o)
            })
        })
        .collect();
    for (id, origin) in stale {
        b.push(Operation::SetOrigin {
            id,
            origin: Some(origin),
        })?;
    }
    // 🚨 **The pictures the update brings, first in the transaction.** Only
    // `vendor` added images, so a fill a sync set to a new picture, or a layer it
    // inserted wearing one, left the document with a reference and no bytes —
    // saved that way, and never repaired, since the next update finds the fill
    // equal. Asked of the whole vault as the scratch leaves it, against the
    // scratch, so what `vendor` already added is not added twice; an id is taken
    // from the first accepted kit's publish that holds it.
    let held = b
        .scratch
        .vault()
        .and_then(|v| b.scratch.capture_subtree(v))
        .unwrap_or_default();
    let mut images: Vec<(crate::ImageId, crate::ImageEntry)> = Vec::new();
    for id in crate::build::image_ids_in(&held) {
        if let Some(e) = kits.iter().find_map(|(_, _, p)| p.document().image(&id)) {
            images.push((id, e.clone()));
        }
    }
    let mut ops = crate::build::missing_image_ops(&b.scratch, &images);
    ops.append(&mut b.ops);
    Ok(ops)
}

/// ***Make local*** (§5.3e; §15 D1011 (3), D1016): reveal each of
/// `mains` — children of the vault — as an ordinary main of the document, last
/// on `page`, every origin in it cleared. It no longer follows its kit.
///
/// 🚨 **No instance is promoted**, which is the whole of D1011 (3): promoting one
/// would make its overrides the main's values and re-base every other instance
/// against it. Revealing the copy leaves every instance linked to the same main
/// with every override as it was — and is undone in one step. A kit main this
/// one nests stays vendored; it is still that kit's. Placing the revealed main
/// is the caller's (the vault is never resolved). A node that is not a vault
/// child is skipped.
///
/// 🚨 **And a kit main that nests this one keeps the kit's** (§15 D1036 (1)):
/// revealing *Icon* while the vault's *Card* still nests it left *Card*'s nested
/// copy linked to the now-local main — a vault node linking out, so an edit of
/// the local *Icon* reached the kit's *Card*, deleting it detached it, and the
/// next update of the kit vendored a fresh *Icon* and silently reverted *Card*'s
/// instances. So in the same transaction every revealed main a remaining vault
/// node reaches is copied back into the vault, origins kept, and those
/// references are pointed at the copy: the kit's components keep the kit's
/// version, and the revealed one is the user's own fork.
///
/// 🚨 **And the variables and styles it reads are forked with it** (§15
/// D1066): a main that no longer follows its kit
/// would otherwise go on reading the kit's variables — rewritten by every
/// update while another of the kit's mains is held, orphaned once none is.
/// The document gains its own copies (`crate::kit_tokens::fork`), every mode's
/// value kept, and the revealed nodes' own bindings point at them; a nested
/// kit instance's bindings stay the kit's.
pub fn make_local(
    doc: &Document,
    ids: &mut IdSource,
    page: NodeId,
    mains: &[NodeId],
) -> Transaction {
    make_local_report(doc, ids, page, mains).tx
}

/// What [`make_local`] did beyond its transaction — for the app's status line.
#[derive(Debug, Default)]
pub struct MadeLocal {
    pub tx: Transaction,
    /// The kits' variables and styles forked fresh, not reused (§15 D1066).
    pub forked: (usize, usize),
    /// Revealed frames set to a kit's own mode, which the forks do not read.
    pub kit_frames: Vec<NodeId>,
}

/// [`make_local`], with what it forked.
pub fn make_local_report(
    doc: &Document,
    ids: &mut IdSource,
    page: NodeId,
    mains: &[NodeId],
) -> MadeLocal {
    let mut ops = Vec::new();
    let Some(vault) = doc.vault() else {
        return MadeLocal::default();
    };
    let root = page;
    let mains: Vec<NodeId> = mains
        .iter()
        .copied()
        .filter(|m| doc.get(*m).and_then(|n| n.parent) == Some(vault))
        .collect();
    let revealed: FxHashSet<NodeId> = mains
        .iter()
        .flat_map(|m| doc.capture_subtree(*m).unwrap_or_default())
        .map(|n| n.id)
        .collect();
    // The revealed mains the rest of the vault reaches — and, through their
    // copies, the ones those reach — copied back in under fresh ids.
    let staying: Vec<Node> = doc
        .capture_subtree(vault)
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n.id != vault && !revealed.contains(&n.id))
        .collect();
    let mut map: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    let mut fresh: Vec<Vec<Node>> = Vec::new();
    let mut pending: Vec<NodeId> = refs_out(&staying)
        .into_iter()
        .filter(|r| revealed.contains(r))
        .collect();
    while let Some(r) = pending.pop() {
        let Some(t) = top_of(doc, r) else { continue };
        if map.contains_key(&t) {
            continue;
        }
        let template = doc.capture_subtree(t).unwrap_or_default();
        let Some((mut copy, _)) = crate::document::remap_subtree(&template, ids) else {
            continue;
        };
        for (c, s) in copy.iter_mut().zip(&template) {
            c.origin = s.origin.clone();
            map.insert(s.id, c.id);
        }
        pending.extend(
            refs_out(&template)
                .into_iter()
                .filter(|r| revealed.contains(r)),
        );
        fresh.push(copy);
    }
    let base = doc.get(vault).map_or(0, |v| v.children.len());
    for (i, mut copy) in fresh.into_iter().enumerate() {
        relink(&mut copy, &map);
        ops.push(Operation::InsertSubtree {
            nodes: copy,
            parent: vault,
            index: base + i,
        });
    }
    for n in &staying {
        let mut moved = n.clone();
        relink(std::slice::from_mut(&mut moved), &map);
        if moved.link != n.link {
            ops.push(Operation::SetLink {
                id: n.id,
                link: moved.link,
            });
        }
        if moved.swap != n.swap {
            ops.push(Operation::SetSwap {
                id: n.id,
                swap: moved.swap,
            });
        }
        if moved.props != n.props {
            ops.push(Operation::SetProperties {
                id: n.id,
                props: moved.props,
            });
        }
    }
    // The forks, and the revealed nodes' own bindings pointed at them.
    let shown: Vec<Node> = mains
        .iter()
        .flat_map(|m| doc.capture_subtree(*m).unwrap_or_default())
        .collect();
    let fork = crate::kit_tokens::fork(doc, ids, &shown);
    ops.extend(fork.ops.iter().cloned());
    for n in &shown {
        ops.extend(fork.rebind_ops(n, n.link.and_then(|l| doc.get(l))));
    }
    let end = doc.get(root).map_or(0, |r| r.children.len());
    for (i, m) in mains.iter().enumerate() {
        for n in doc.capture_subtree(*m).unwrap_or_default() {
            ops.push(Operation::SetOrigin {
                id: n.id,
                origin: None,
            });
        }
        ops.push(Operation::Reparent {
            id: *m,
            new_parent: root,
            index: end + i,
        });
    }
    MadeLocal {
        tx: Transaction(ops),
        forked: fork.made,
        kit_frames: fork.kit_frames,
    }
}

/// [`update()`]'s state: the scratch document every op is applied to as it is
/// made, and the ops so far.
struct Builder<'a> {
    scratch: Document,
    ops: Vec<Operation>,
    kit: &'a str,
    version: u32,
    published: &'a Published,
    /// Which of [`update_all`]'s kits `kit`, `version` and `published` are.
    at: usize,
    /// 🚨 **The references a sync could not point yet** (§15 D1022): a node of
    /// the scratch, the published node it was built from, and its kit's index.
    /// A layer added to a main reaches the scratch only when that main is
    /// synced, so a main that nests it — synced first by vault order, which a
    /// paste or a later vendoring can leave either way round, or a variant
    /// nesting a later sibling — has nothing to link its new layer's copy to.
    /// The update would fail there as `Incomplete`, on every accept, for good.
    /// Such a link, swap or binding is written empty and recorded here, and
    /// [`update_all`] points it once every main of every kit accepted is synced.
    /// The ops between apply unchecked, so nothing sees the gap; the commit's
    /// checks see the end.
    later: Vec<(NodeId, NodeId, usize)>,
    /// A node whose reactions name a published layer the scratch did not hold
    /// yet when it was synced, as `later` keeps one: pointed again once every
    /// sync is done, a target with still no copy kept as it is, since targets
    /// may dangle.
    later_reactions: Vec<(NodeId, NodeId, usize)>,
    /// A child a sync found its published parent no longer holding, though the
    /// publish still has it elsewhere, and the parent it was dropped from: deleted
    /// once the kit's tops are synced unless another sync moved it away (§15
    /// D1022). Deleted at once, a move between parents was a delete and a fresh
    /// copy, its instances cut loose.
    dropped: Vec<(NodeId, NodeId)>,
    /// The vault tops being made local, and those held back
    /// ([`update_holding`]): nothing is moved out of them (§15 D1024).
    keep_out: Vec<NodeId>,
    /// Where the current kit's variables, modes and styles landed in the scratch
    /// (§15 D1064) — every published node a sync writes is pointed through it.
    tokens: crate::kit_tokens::Plan,
}

impl Builder<'_> {
    /// [`Self::here`], or why not: a node whose main the scratch holds without
    /// it is an update owed — a third kit's main held at another version —
    /// named as one, as `vendor` names it, rather than as a broken kit.
    fn resolve(&self, r: NodeId) -> Result<NodeId, KitError> {
        if let Some(h) = self.here(r) {
            // A kit built on this document reaching one of its live mains
            // (§15 D1036 (2)) — `vendor`'s refusal, for an update.
            if !self.scratch.in_vault(h) {
                return Err(KitError::Circular(main_holding(&self.scratch, h)));
            }
            return Ok(h);
        }
        let src = self.published.document();
        let held = top_of(src, r).and_then(|t| self.here(t)).is_some();
        Err(if held {
            KitError::NeedsUpdate(r)
        } else {
            KitError::Incomplete(r)
        })
    }

    /// Point `n`'s outside references at the scratch where they can be, and
    /// clear the rest — answering whether any was cleared, to be pointed later
    /// (`later`). `inside` is what needs no pointing: the subtree being
    /// inserted, already remapped.
    ///
    /// Only a vault node is pointed at here: a live node of the document — a
    /// kit built on this one — is deferred, and [`Self::resolve`] refuses it
    /// once every sync is done (§15 D1036 (2)).
    fn point_or_defer(&self, n: &mut Node, inside: &FxHashSet<NodeId>) -> bool {
        let frozen = |x: NodeId| self.here(x).filter(|h| self.scratch.in_vault(*h));
        let mut deferred = false;
        if let Some(l) = n.link
            && !inside.contains(&l)
        {
            n.link = frozen(l);
            deferred |= n.link.is_none();
        }
        if let Some(s) = n.swap
            && !inside.contains(&s)
        {
            n.swap = frozen(s);
            deferred |= n.swap.is_none();
        }
        for p in &mut n.props {
            let before = p.value.bound.len();
            p.value.bound = p
                .value
                .bound
                .iter()
                .filter_map(|b| {
                    if inside.contains(b) {
                        Some(*b)
                    } else {
                        frozen(*b)
                    }
                })
                .collect();
            deferred |= p.value.bound.len() != before;
            // Pointed where held, never deferred: an unheld preferred main is
            // passed over.
            for q in &mut p.value.preferred {
                if !inside.contains(q)
                    && let Some(h) = self.here(*q)
                {
                    *q = h;
                }
            }
        }
        deferred
    }

    /// Whether `a` is `n` or above it in the scratch.
    fn is_ancestor(&self, a: NodeId, n: NodeId) -> bool {
        self.scratch.self_and_ancestors(n).any(|x| x == a)
    }

    /// Published node `s` as an **empty** child of `parent` at `index` — its own
    /// fields, no children — for [`Self::sync`] to fill, moving in the copies the
    /// document already holds of what is under it (§15 D1022, D1024): a set the
    /// kit combined a held lone main into, at the vault's top, or a group made
    /// around held layers. A whole copy would have minted those a second time.
    /// Answers the shell's id.
    fn insert_shell(
        &mut self,
        ids: &mut IdSource,
        parent: NodeId,
        index: usize,
        s: NodeId,
    ) -> Result<NodeId, KitError> {
        let src = self.published.document();
        let mut top = src.get(s).ok_or(KitError::Incomplete(s))?.clone();
        top.children.clear();
        self.tokens.apply(&mut top);
        let template = vec![top];
        let (mut copy, root) =
            crate::document::remap_subtree(&template, ids).ok_or(KitError::Incomplete(s))?;
        copy[0].origin = Some(source_origin(src, self.kit, self.version, &template[0]));
        let inside: FxHashSet<NodeId> = [root].into_iter().collect();
        if self.point_or_defer(&mut copy[0], &inside) {
            self.later.push((root, s, self.at));
        }
        self.push(Operation::InsertSubtree {
            nodes: copy,
            parent,
            index,
        })?;
        Ok(root)
    }

    /// Apply `op` to the scratch and keep it — unless it would change nothing.
    fn push(&mut self, op: Operation) -> Result<(), KitError> {
        if op.changes_nothing(&self.scratch) {
            return Ok(());
        }
        let at = op.overwrites().unwrap_or_else(|| self.scratch.first_page());
        self.scratch
            .apply_unchecked(&Transaction(vec![op.clone()]))
            .map_err(|_| KitError::Incomplete(at))?;
        self.ops.push(op);
        Ok(())
    }

    /// The scratch's node for a node of the published state, by identity.
    fn here(&self, x: NodeId) -> Option<NodeId> {
        let src = self.published.document();
        let o = source_origin(src, self.kit, self.version, src.get(x)?);
        find(&self.scratch, &held_index(&self.scratch), &o.owned_key())
    }

    /// Vendor every main published `x` reaches that the scratch does not hold —
    /// a nested instance of a main this document has never used.
    fn vendor_reached(&mut self, ids: &mut IdSource, x: NodeId) -> Result<(), KitError> {
        let src = self.published.document();
        let captured = src.capture_subtree(x).ok_or(KitError::Incomplete(x))?;
        for r in refs_out(&captured) {
            let rt = top_of(src, r).ok_or(KitError::Incomplete(r))?;
            if self.here(rt).is_some() {
                continue;
            }
            // `vendor` takes a main; a set is vendored through any variant of it.
            let main = if src.get(rt).is_some_and(|n| n.component) {
                rt
            } else {
                src.get(rt)
                    .and_then(|n| {
                        n.children
                            .iter()
                            .copied()
                            .find(|c| src.get(*c).is_some_and(|c| c.component))
                    })
                    .ok_or(KitError::Incomplete(rt))?
            };
            let (ops, _) = vendor(
                &self.scratch,
                ids,
                self.kit,
                self.version,
                self.published,
                main,
            )?;
            for op in ops {
                self.push(op)?;
            }
        }
        Ok(())
    }

    /// Rewrite the scratch's node `d` to match the published node `x`, children
    /// first, then its own fields.
    fn sync(&mut self, ids: &mut IdSource, d: NodeId, x: NodeId) -> Result<(), KitError> {
        let src = self.published.document();
        let pn = src.get(x).ok_or(KitError::Incomplete(x))?.clone();
        let dn = self.scratch.get(d).ok_or(KitError::Incomplete(d))?.clone();

        // Children: match by identity, delete the dropped, insert the new, order.
        // A published child's identity is its `source_origin`, as `here` reads
        // it: a node the kit itself took from another kit keeps that kit's key.
        let key_of = |n: &Node| n.origin.as_ref().map(Origin::owned_key);
        let published: Vec<Option<(String, NodeId)>> = pn
            .children
            .iter()
            .map(|c| {
                let n = src.get(*c)?;
                Some(source_origin(src, self.kit, self.version, n).owned_key())
            })
            .collect();
        let mut placed: Vec<NodeId> = Vec::with_capacity(pn.children.len());
        for dc in &dn.children {
            let key = self.scratch.get(*dc).and_then(key_of);
            if key.is_some_and(|k| published.contains(&Some(k))) {
                continue;
            }
            // **Every dropped child waits** (`dropped`): one still published
            // under another parent may be moved there by that parent's sync, and
            // one gone may still hold layers that were moved out of it — a group
            // the kit ungrouped, whose layers its parent's sync lifts out (§15
            // D1024; deleted here at once, it would take them with it, and the
            // instances keep the old ones detached beside fresh copies).
            self.dropped.push((*dc, d));
        }
        for (i, pc) in pn.children.iter().enumerate() {
            let mut held = self
                .scratch
                .get(d)
                .map(|n| n.children.clone())
                .unwrap_or_default()
                .into_iter()
                .find(|c| {
                    published[i].is_some() && self.scratch.get(*c).and_then(key_of) == published[i]
                });
            // **Not here but held elsewhere is a move** (§15 D1022): a main the
            // kit combined into this set, a layer it moved into this group. Never
            // one of `d`'s own ancestors, which would make a cycle.
            if held.is_none()
                && let Some(h) = self.here(*pc)
                && h != d
                && !self.is_ancestor(h, d)
                && !self.keep_out.iter().any(|t| self.is_ancestor(*t, h))
            {
                let index = i.min(self.scratch.get(d).map_or(0, |n| n.children.len()));
                self.push(Operation::Reparent {
                    id: h,
                    new_parent: d,
                    index,
                })?;
                held = Some(h);
            }
            // A layer whose kind changed between publishes cannot be rewritten
            // field by field — no operation turns a rectangle into an ellipse —
            // so it is replaced.
            let same_kind = |c: NodeId| {
                let (Some(a), Some(b)) = (self.scratch.get(c), src.get(*pc)) else {
                    return false;
                };
                std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
            };
            let at = match held {
                Some(c) if same_kind(c) => {
                    self.sync(ids, c, *pc)?;
                    c
                }
                Some(c) => {
                    self.push(Operation::DeleteNode { id: c })?;
                    self.insert_new(ids, d, i, *pc)?
                }
                None => self.insert_new(ids, d, i, *pc)?,
            };
            placed.push(at);
        }
        for (i, c) in placed.iter().enumerate() {
            self.push(Operation::Reorder { id: *c, index: i })?;
        }

        // Then the node's own fields — after its children, which a component
        // property's bound layers may be among.
        let mut want = pn.clone();
        want.id = d;
        self.tokens.apply(&mut want);
        // Reactions, a path track and a scroll drive name the kit's layers: each
        // pointed at the scratch's copy, and one whose copy a later sync makes
        // pointed again once all are done.
        let mut owed = false;
        let mut f = |t| {
            self.here(t).unwrap_or_else(|| {
                owed |= src.get(t).is_some();
                t
            })
        };
        point_layer_targets(&mut want, &mut f);
        let timeline = want.timeline;
        if owed {
            self.later_reactions.push((d, x, self.at));
        }
        let mut scripts = self.scratch.scripts().to_vec();
        let mut adds = Vec::new();
        carry_scripts(&mut want, src, ids, &mut scripts, &mut adds);
        for op in adds {
            self.push(op)?;
        }
        // 🚨 **Only the fields this kind carries** (§15 D1024): `state_ops`
        // writes every field, and `changes_nothing` never calls paint on a kind
        // that takes none a no-op, so a group's `SetFills` would be applied,
        // refused as `WrongKindForOp`, and fail every update of a kit main
        // holding a group. What `apply` refuses by kind is skipped.
        for op in crate::reset::state_ops(&want) {
            if op.changes_nothing(&self.scratch) {
                continue;
            }
            match self.scratch.apply_unchecked(&Transaction(vec![op.clone()])) {
                Ok(_) => self.ops.push(op),
                Err(crate::OpError::WrongKindForOp) => {}
                Err(_) => return Err(KitError::Incomplete(d)),
            }
        }
        let mut pointed = pn.clone();
        if self.point_or_defer(&mut pointed, &FxHashSet::default()) {
            self.later.push((d, x, self.at));
        }
        let (link, swap, props) = (pointed.link, pointed.swap, pointed.props);
        // A top carries the kit's name (`Origin::name`): this kit's tops take the
        // name it publishes now — a rename is what `Changes::renamed` lets
        // through, and it must arrive — and a third kit's top keeps the one it
        // arrived with. Below the top, none.
        let base = source_origin(src, self.kit, self.version, &pn);
        let is_top = self.scratch.get(d).and_then(|n| n.parent) == self.scratch.vault();
        let name = match (is_top, base.kit == self.kit) {
            (true, true) => self
                .published
                .name()
                .map(str::to_string)
                .or_else(|| dn.origin.as_ref().and_then(|o| o.name.clone())),
            (true, false) => dn.origin.as_ref().and_then(|o| o.name.clone()),
            (false, _) => None,
        };
        let origin = Some(Origin { name, ..base });
        for op in [
            Operation::SetLocked {
                id: d,
                locked: pn.locked,
            },
            Operation::SetProportionsLocked {
                id: d,
                locked: pn.proportions_locked,
            },
            Operation::SetComponent {
                id: d,
                component: pn.component,
            },
            Operation::SetLink { id: d, link },
            Operation::SetSwap { id: d, swap },
            Operation::SetVariantSet {
                id: d,
                set: pn.set.clone(),
            },
            Operation::SetVariant {
                id: d,
                values: pn.variant.clone(),
            },
            Operation::SetProperties { id: d, props },
            // A main's timeline, which `state_ops` leaves out as no override.
            Operation::SetTimeline { id: d, timeline },
            Operation::SetOrigin { id: d, origin },
        ] {
            self.push(op)?;
        }
        Ok(())
    }

    /// Insert published `x` as a new child of the scratch's `parent` at `index`
    /// and fill it by [`Self::sync`]. Answers the new node's id.
    ///
    /// 🚨 **A shell and a sync, never the published subtree copied whole** (§15
    /// D1024): a node new to the publish may hold layers the document already
    /// has — a group or a frame the kit made around existing layers (*Group
    /// selection*, *Frame selection*) — and a whole copy would mint them a second
    /// time while the held ones are dropped, so every instance keeps its
    /// overridden layer detached beside a fresh one. The sync moves a held layer
    /// in and copies only what is new.
    fn insert_new(
        &mut self,
        ids: &mut IdSource,
        parent: NodeId,
        index: usize,
        x: NodeId,
    ) -> Result<NodeId, KitError> {
        let index = index.min(self.scratch.get(parent).map_or(0, |p| p.children.len()));
        let shell = self.insert_shell(ids, parent, index, x)?;
        self.sync(ids, shell, x)?;
        Ok(shell)
    }
}
