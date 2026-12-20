//! Component properties: their values and resets on an instance, the nested
//! instances a card shows, and defining them on a main.

use super::*;

// ── Component properties on an instance ──────────────────────────────────────

/// A component property's value on one instance.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Boolean(bool),
    Text(String),
    /// The main a swap property's copy shows (§15 D983).
    Swap(NodeId),
    /// The picture an image property's layers show.
    Image(crate::ImageId),
}

/// The properties an instance rooted at `root` offers — its main's owner's (the
/// set's, for a variant) — with their item ids.
pub fn instance_properties(doc: &Document, root: NodeId) -> Vec<Keyed<Property>> {
    let Some(main) = crate::component::main_of(doc, root) else {
        return Vec::new();
    };
    owner_of_main(doc, main)
        .and_then(|o| doc.get(o))
        .map(|o| o.props.clone())
        .unwrap_or_default()
}

/// The layers of the instance rooted at `root` that property `p` drives: each
/// node below `root` whose chain of links reaches a layer `p` is bound to, the
/// bound layers outside this instance's own variant contributing nothing.
pub fn counterparts(doc: &Document, root: NodeId, p: &Property) -> Vec<NodeId> {
    let bound: FxHashSet<NodeId> = p.bound.iter().copied().collect();
    let mut out = Vec::new();
    for id in crate::build::subtree_nodes(doc, &[root]) {
        if id == root {
            continue;
        }
        let mut at = doc.get(id).and_then(|n| n.link);
        for _ in 0..64 {
            match at {
                Some(l) if bound.contains(&l) => {
                    out.push(id);
                    break;
                }
                Some(l) => at = doc.get(l).and_then(|n| n.link),
                None => break,
            }
        }
    }
    out
}

/// A layer's value of the field a property of `kind` drives.
pub fn field_value(doc: &Document, id: NodeId, kind: PropKind) -> Option<PropValue> {
    let n = doc.get(id)?;
    match kind {
        // Shown, a bound visibility resolved: the property is a view over the
        // field as drawn (D1038 (d), §15 D1059).
        PropKind::Boolean => Some(PropValue::Boolean(doc.shown(n.id))),
        // As drawn too: a bound content's string, not its empty literal (§15
        // D1069).
        PropKind::Text => match doc.resolved_kind(n.id)?.into_owned() {
            NodeKind::Text { content, .. } => Some(PropValue::Text(content)),
            _ => None,
        },
        PropKind::Swap => crate::component::main_of(doc, id).map(PropValue::Swap),
        // A showing drives no field.
        PropKind::Nested => None,
        PropKind::Image => image_of(n).map(|(_, r)| PropValue::Image(r.id.clone())),
    }
}

/// Property `p`'s value on the instance rooted at `root` — its first
/// counterpart's — and whether it is **overridden**: any counterpart's field
/// differing from its source's, one link up, which is what a reset would undo.
pub fn property_state(doc: &Document, root: NodeId, p: &Property) -> Option<(PropValue, bool)> {
    let cps = counterparts(doc, root, p);
    let value = field_value(doc, *cps.first()?, p.kind)?;
    let overridden = cps
        .iter()
        .any(|c| !property_reset_ops(doc, *c, p.kind).is_empty());
    Some((value, overridden))
}

/// The ops that set property `p` to `value` on each instance in `roots`. A text
/// set to its source's own content takes the source's spans too, so it reads as
/// no override; any other text drops its spans, which index into what it replaced.
pub fn set_property(
    doc: &Document,
    roots: &[NodeId],
    p: &Property,
    value: &PropValue,
) -> Vec<Operation> {
    let mut ops = Vec::new();
    for r in roots {
        for c in counterparts(doc, *r, p) {
            match value {
                // The swap verb's own rule: the slot's main clears the swap. A
                // shown copy carries its variant values by name (4Q).
                PropValue::Swap(main) => {
                    if let Some(tx) = swap_carrying(doc, c, *main) {
                        ops.extend(tx.0);
                    }
                }
                PropValue::Boolean(v) => {
                    // Against what it shows: a bound layer already showing `v`
                    // keeps its binding, any other is written and the commit's
                    // `keep_visible_bindings` detaches it (§15 D1059).
                    if doc.get(c).is_some() && doc.shown(c) != *v {
                        ops.push(Operation::SetVisible { id: c, visible: *v });
                    }
                }
                PropValue::Text(t) => {
                    // Against what it draws (§15 D1069): a bound copy already
                    // drawing `t` keeps its binding, and any other text written
                    // here detaches it at the commit (`keep_text_bindings`).
                    let Some(NodeKind::Text { content, .. }) =
                        doc.resolved_kind(c).map(|k| k.into_owned())
                    else {
                        continue;
                    };
                    if content == *t {
                        continue;
                    }
                    let src = crate::reset::source_of(doc, c).and_then(|s| doc.get(s));
                    // Set back to a **bound** source's string, the copy takes its
                    // binding again — what a reset would leave, so it reads as no
                    // override, as the unbound case below takes the spans.
                    if let Some(s) = src
                        && let Some(var) = s.text_vars[0]
                        && let Some(NodeKind::Text { content: drawn, .. }) =
                            doc.resolved_kind(s.id).map(|k| k.into_owned())
                        && drawn == *t
                    {
                        let mut vars = crate::TextVars::default();
                        vars[crate::variable::TEXT_CONTENT] = Some(var);
                        ops.extend(crate::build::bind_text_ops(doc, c, vars));
                        continue;
                    }
                    let op = match src.map(|s| &s.kind) {
                        Some(NodeKind::Text {
                            content: sc,
                            spans,
                            para_spans,
                            ..
                        }) if sc == t => Operation::SetText {
                            id: c,
                            content: t.clone(),
                            spans: spans.clone(),
                            para_spans: para_spans.clone(),
                        },
                        _ => Operation::SetText {
                            id: c,
                            content: t.clone(),
                            spans: Default::default(),
                            para_spans: Default::default(),
                        },
                    };
                    ops.push(op);
                }
                // The picture alone: the fill's fit, crop and the rest of the
                // list stay the copy's.
                PropValue::Image(picture) => {
                    let Some(n) = doc.get(c) else { continue };
                    let Some((i, r)) = image_of(n) else { continue };
                    if r.id == *picture {
                        continue;
                    }
                    let mut fills = n.paint.fills.clone();
                    if let crate::variable::BrushSource::Literal(crate::Brush::Image(b)) =
                        &mut fills[i].brush
                    {
                        b.image.id = picture.clone();
                    }
                    ops.push(Operation::SetFills { id: c, fills });
                }
            }
        }
    }
    ops
}

/// The ops that put a counterpart's property-driven field back to its source's.
fn property_reset_ops(doc: &Document, c: NodeId, kind: PropKind) -> Vec<Operation> {
    let own = doc.get(c).map(|n| n.text_vars()).unwrap_or_default();
    crate::reset::overrides(doc, c)
        .into_iter()
        .map(|o| o.reset)
        .filter_map(|op| match kind {
            // The visibility and its binding (§15 D1059): a copy bound apart
            // from its source shows apart with both literals `true`.
            PropKind::Boolean => matches!(
                op,
                Operation::SetVisible { .. } | Operation::SetVisibleVar { .. }
            )
            .then_some(op),
            // The content and **its** binding (§15 D1069), for the visibility's
            // reason: a copy detached from a bound source reset by its `SetText`
            // alone took the source's empty literal and drew nothing. The other
            // bindings ride in the same op and are the Type card's, so they stay
            // the copy's own.
            PropKind::Text => match op {
                Operation::SetText { .. } => Some(op),
                Operation::SetTextVars { id, vars } if vars[0] != own[0] => {
                    let mut kept = own;
                    kept[0] = vars[0];
                    Some(Operation::SetTextVars { id, vars: kept })
                }
                _ => None,
            },
            PropKind::Swap => matches!(op, Operation::SetSwap { .. }).then_some(op),
            PropKind::Nested => None,
            // The pictures alone: their items' fit and crop, and every other
            // item of the list (an overlay, a ground), are fields, which
            // *Reset fields* owns.
            PropKind::Image => match op {
                Operation::SetFills { id, fills } => {
                    let mine = doc
                        .get(c)
                        .map(|n| n.paint.fills.clone())
                        .unwrap_or_default();
                    let kept = with_pictures_of(&mine, &fills);
                    (kept != mine).then_some(Operation::SetFills { id, fills: kept })
                }
                _ => None,
            },
        })
        .collect()
}

/// `op`, a reset of an override of layer `c`, without what a `kind` property
/// bound there owns ([`property_reset_ops`]' set): `None` when all of it is the
/// property's, else the op with the property's part left as the copy has it.
/// What *Reset fields* keeps, so it leaves the properties alone.
pub fn reset_sparing_property(
    doc: &Document,
    c: NodeId,
    kind: PropKind,
    op: Operation,
) -> Option<Operation> {
    let own = || doc.get(c).map(|n| n.text_vars()).unwrap_or_default();
    match (kind, op) {
        (PropKind::Boolean, Operation::SetVisible { .. } | Operation::SetVisibleVar { .. })
        | (PropKind::Text, Operation::SetText { .. })
        | (PropKind::Swap, Operation::SetSwap { .. }) => None,
        (PropKind::Text, Operation::SetTextVars { id, mut vars }) => {
            let own = own();
            vars[0] = own[0];
            (vars != own).then_some(Operation::SetTextVars { id, vars })
        }
        // The picture is the property's; its item's fit and crop, and every
        // other item of the list (an overlay, a ground), are fields the reset
        // puts back.
        (PropKind::Image, Operation::SetFills { id, fills }) => {
            let mine = doc
                .get(c)
                .map(|n| n.paint.fills.clone())
                .unwrap_or_default();
            let fills = with_pictures_of(&fills, &mine);
            (fills != mine).then_some(Operation::SetFills { id, fills })
        }
        (_, op) => Some(op),
    }
}

/// Whether a fill draws a picture: what an Image property drives.
fn is_picture(f: &crate::node::Fill) -> bool {
    matches!(f.brush.literal(), Some(crate::Brush::Image(_)))
}

/// `onto` with the part of each item an Image property owns taken from the item
/// of `from` with the same id: the image alone where both draw one, as setting
/// the property writes it, so the item keeps its own fit and crop; the whole
/// item where only one of them draws a picture. Other items stay `onto`'s.
pub(crate) fn with_pictures_of(
    onto: &[Keyed<crate::node::Fill>],
    from: &[Keyed<crate::node::Fill>],
) -> Vec<Keyed<crate::node::Fill>> {
    use crate::variable::BrushSource::Literal;
    let mut out = onto.to_vec();
    for to in out.iter_mut() {
        let Some(f) = from.iter().find(|f| f.id == to.id) else {
            continue;
        };
        if let (Literal(crate::Brush::Image(t)), Literal(crate::Brush::Image(f))) =
            (&mut to.value.brush, &f.value.brush)
        {
            t.image.id = f.image.id.clone();
        } else if is_picture(&to.value) || is_picture(&f.value) {
            *to = f.clone();
        }
    }
    out
}

/// The override units of layer `c` a `kind` property bound there owns: what the
/// card counts as the property's rather than as overrides. An override part of
/// which is the property's counts that part: the content's slot, or each item
/// whose picture differs.
pub fn property_units(doc: &Document, c: NodeId, kind: PropKind) -> usize {
    crate::reset::overrides(doc, c)
        .into_iter()
        .map(
            |o| match reset_sparing_property(doc, c, kind, o.reset.clone()) {
                None => o.units,
                Some(spared) if spared == o.reset => 0,
                Some(spared) => match (&o.reset, &spared) {
                    (
                        Operation::SetFills { fills: from, .. },
                        Operation::SetFills { fills: to, .. },
                    ) => from.iter().zip(to).filter(|(a, b)| a != b).count(),
                    _ => 1,
                },
            },
        )
        .sum()
}

/// The ops that reset property `p` on each instance in `roots`.
pub fn reset_property(doc: &Document, roots: &[NodeId], p: &Property) -> Vec<Operation> {
    roots
        .iter()
        .flat_map(|r| counterparts(doc, *r, p))
        .flat_map(|c| property_reset_ops(doc, c, p.kind))
        .collect()
}

/// Every (layer, field) a property drives in the instance rooted at `root` — the
/// fields the card counts as **properties** rather than overrides — and, for
/// each nested instance the card shows ([`shown_nested`]), its swap and every
/// field its own properties drive: *"a shown row counts as a property, never an
/// override"* (§15 D988).
pub fn property_fields(doc: &Document, root: NodeId) -> FxHashSet<(NodeId, PropKind)> {
    let mut out = own_property_fields(doc, root);
    for s in shown_nested(doc, root) {
        out.insert((s.copy, PropKind::Swap));
        out.extend(own_property_fields(doc, s.copy));
    }
    out
}

/// [`property_fields`] for `root`'s own properties alone.
fn own_property_fields(doc: &Document, root: NodeId) -> FxHashSet<(NodeId, PropKind)> {
    instance_properties(doc, root)
        .iter()
        .filter(|p| p.kind != PropKind::Nested)
        .flat_map(|p| {
            counterparts(doc, root, p)
                .into_iter()
                .map(move |c| (c, p.kind))
        })
        .collect()
}

// ── Nested properties (§15 D988) ──

/// A nested instance whose own properties an instance's card shows, under a
/// sub-heading of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownNested {
    /// The copy inside the instance.
    pub copy: NodeId,
    /// The shown copies from the outermost down to `copy`: one where the
    /// instance's own main shows the slot, more where a shown copy's main shows
    /// one in turn — 4P's *"opt-in carries through each level"*, flattened.
    pub path: Vec<NodeId>,
    /// What matches this group across several instances of one owner (4S): the
    /// layers from below the instance root down to `copy`, each as its name and
    /// which sibling of that name it is. A name path, because the slots of a
    /// set's variants are different nodes — and the k-th sibling of a name, the
    /// variant switch's own matching, because an instance takes its main's name
    /// verbatim (§15 D982) and two instances of one main in a main share one
    /// until renamed.
    pub key: Vec<(String, usize)>,
}

/// The nested instances whose properties the card of the instance rooted at
/// `root` shows (§15 D988): the copies of every slot its main's owner shows, in
/// layers order, each followed by the ones its own main shows, and so on down.
/// Empty for a node that is not an instance or shows nothing.
pub fn shown_nested(doc: &Document, root: NodeId) -> Vec<ShownNested> {
    let mut out = Vec::new();
    shown_below(doc, root, root, &[], &mut out);
    out
}

fn shown_below(
    doc: &Document,
    top: NodeId,
    root: NodeId,
    path: &[NodeId],
    out: &mut Vec<ShownNested>,
) {
    // A showing that reached itself would recurse for ever; the depth of the
    // tree bounds an honest one.
    if path.len() > 32 {
        return;
    }
    let Some(showing) = instance_properties(doc, root)
        .into_iter()
        .find(|p| p.kind == PropKind::Nested)
    else {
        return;
    };
    for copy in counterparts(doc, root, &showing) {
        let mut at = path.to_vec();
        at.push(copy);
        out.push(ShownNested {
            copy,
            path: at.clone(),
            key: name_path(doc, top, copy),
        });
        shown_below(doc, top, copy, &at, out);
    }
}

/// The layers from below `top` down to `id`, `id`'s included, each as its name
/// and which sibling of that name it is. Empty where `id` is not below `top`.
fn name_path(doc: &Document, top: NodeId, id: NodeId) -> Vec<(String, usize)> {
    let mut steps = Vec::new();
    for n in doc.self_and_ancestors(id).filter_map(|a| doc.get(a)) {
        if n.id == top {
            steps.reverse();
            return steps;
        }
        let k = n
            .parent
            .and_then(|p| doc.get(p))
            .map(|p| {
                p.children
                    .iter()
                    .take_while(|c| **c != n.id)
                    .filter(|c| doc.get(**c).is_some_and(|c| c.name == n.name))
                    .count()
            })
            .unwrap_or(0);
        steps.push((n.name.clone(), k));
    }
    Vec::new()
}

/// The layer below `top` at `path` — [`name_path`]'s inverse, the k-th sibling
/// of each name.
fn at_name_path(doc: &Document, top: NodeId, path: &[(String, usize)]) -> Option<NodeId> {
    let mut at = top;
    for (name, k) in path {
        at = doc
            .get(at)?
            .children
            .iter()
            .copied()
            .filter(|c| doc.get(*c).is_some_and(|c| c.name == *name))
            .nth(*k)?;
    }
    Some(at)
}

/// The main at or above `id`: the variant a slot sits in.
fn main_above(doc: &Document, id: NodeId) -> Option<NodeId> {
    crate::component::main_at_or_above(doc, id)
}

/// Whether `id` sits in a variant of a set that shows a slot: a rename there can
/// move a nested instance onto a shown name path.
pub(super) fn in_shown_set(doc: &Document, id: NodeId) -> bool {
    main_above(doc, id)
        .and_then(|v| doc.get(v)?.parent)
        .and_then(|s| doc.get(s))
        .is_some_and(|s| s.set.is_some() && s.props.iter().any(|p| p.kind == PropKind::Nested))
}

/// Whether an Image property of a main or set at or above `id` is bound to it.
pub(super) fn image_bound(doc: &Document, id: NodeId) -> bool {
    doc.self_and_ancestors(id)
        .filter_map(|a| doc.get(a))
        .any(|n| {
            n.props
                .iter()
                .any(|p| p.kind == PropKind::Image && p.bound.contains(&id))
        })
}

/// The nested instance at `path` in each of `set`'s variants, where there is one.
fn slots_at(doc: &Document, set: NodeId, path: &[(String, usize)]) -> Vec<NodeId> {
    variants(doc, set)
        .into_iter()
        .filter_map(|v| at_name_path(doc, v, path))
        .filter(|s| {
            doc.get(*s)
                .and_then(|n| n.link)
                .and_then(|l| doc.get(l))
                .is_some_and(|l| l.component)
        })
        .collect()
}

/// The slots `set`'s showing owes beyond `bound`, as [`set_shown`] binds them by
/// name path: a variant that shows fewer slots of one name than another variant
/// does is owed the slots at the other's shown paths, the first variant's first,
/// until it shows as many. A main that joins the set, or a nested instance added
/// or renamed onto a shown path, is bound by this at the commit. Counting by name
/// rather than binding every shown path is what keeps a reorder of same-named
/// slots from showing the ones nobody picked.
pub(super) fn owed_slots(doc: &Document, set: NodeId, bound: &[NodeId]) -> Vec<NodeId> {
    let order = variants(doc, set);
    // Each bound slot's variant and name path, in variant order.
    let mut placed: Vec<(usize, Vec<(String, usize)>)> = Vec::new();
    for &b in bound {
        // A slot that has left the set is the pruning's, not a path to follow.
        let Some(v) = main_above(doc, b).and_then(|v| order.iter().position(|o| *o == v)) else {
            continue;
        };
        let path = name_path(doc, order[v], b);
        if !path.is_empty() {
            placed.push((v, path));
        }
    }
    placed.sort_by_key(|(v, _)| *v);
    let names = |p: &[(String, usize)]| p.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    let mut keys: Vec<Vec<String>> = Vec::new();
    for (_, p) in &placed {
        let k = names(p);
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let linked_to_main = |s: &NodeId| {
        doc.get(*s)
            .and_then(|n| n.link)
            .and_then(|l| doc.get(l))
            .is_some_and(|l| l.component)
    };
    let mut out = Vec::new();
    for key in &keys {
        let of_key: Vec<&(usize, Vec<(String, usize)>)> =
            placed.iter().filter(|(_, p)| names(p) == *key).collect();
        let count = |v: usize| of_key.iter().filter(|(u, _)| *u == v).count();
        let need = (0..order.len()).map(count).max().unwrap_or(0);
        for (w, &variant) in order.iter().enumerate() {
            let mut owed = need - count(w);
            for (_, path) in &of_key {
                if owed == 0 {
                    break;
                }
                let Some(s) = at_name_path(doc, variant, path).filter(linked_to_main) else {
                    continue;
                };
                if !bound.contains(&s) && !out.contains(&s) {
                    out.push(s);
                    owed -= 1;
                }
            }
        }
    }
    out
}

/// Whether `copy` is a **shown** nested copy: some node on its chain of links is
/// a slot its owner shows. What gates the carry by property name (4Q's *"limited
/// to shown rows"*).
pub fn is_shown(doc: &Document, copy: NodeId) -> bool {
    let mut at = doc.get(copy).and_then(|n| n.link);
    for _ in 0..64 {
        let Some(s) = at else { return false };
        if slot_is_shown(doc, s) {
            return true;
        }
        at = doc.get(s).and_then(|n| n.link);
    }
    false
}

/// Whether `slot` — a nested instance inside a main — is one its owner shows.
pub fn slot_is_shown(doc: &Document, slot: NodeId) -> bool {
    owner_above(doc, slot)
        .and_then(|o| doc.get(o))
        .is_some_and(|o| {
            o.props
                .iter()
                .any(|p| p.kind == PropKind::Nested && p.bound.contains(&slot))
        })
}

/// The nested instances inside `owner`'s main — its first variant's, for a set —
/// that a showing could take: every layer linked straight to a main and not
/// itself inside such a layer, in layers order, each with whether it is shown.
pub fn nested_slots(doc: &Document, owner: NodeId) -> Vec<(NodeId, bool)> {
    let main = match doc.get(owner) {
        Some(o) if o.set.is_some() => match variants(doc, owner).first() {
            Some(v) => *v,
            None => return Vec::new(),
        },
        Some(_) => owner,
        None => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc
        .get(main)
        .map(|m| m.children.iter().rev().copied().collect())
        .unwrap_or_default();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        if n.link.and_then(|l| doc.get(l)).is_some_and(|l| l.component) {
            out.push((id, slot_is_shown(doc, id)));
            continue;
        }
        stack.extend(n.children.iter().rev().copied());
    }
    out
}

/// Show or stop showing the slot `slot` on its owner's instances — and, in
/// a set, the slot at the same name path in **every** variant, so the switch
/// means what its caption says, *"appears on every Button"*: a showing per
/// variant would make a set's instances disagree about a slot they all hold. The owner's one `PropKind::Nested` is made on the first showing
/// and goes with the last. `None` for a slot outside a main or a change that
/// changes nothing.
pub fn set_shown(
    doc: &Document,
    ids: &mut IdSource,
    slot: NodeId,
    on: bool,
) -> Option<Transaction> {
    let owner = owner_above(doc, slot)?;
    let o = doc.get(owner)?;
    let slots: Vec<NodeId> = match o.set {
        Some(_) => slots_at(doc, owner, &name_path(doc, main_above(doc, slot)?, slot)),
        None => vec![slot],
    };
    let mut props = o.props.clone();
    let at = props.iter().position(|p| p.kind == PropKind::Nested);
    match (at, on) {
        (Some(i), true) => {
            let bound = &mut props[i].value.bound;
            let before = bound.len();
            for s in slots {
                if !bound.contains(&s) {
                    bound.push(s);
                }
            }
            if bound.len() == before {
                return None;
            }
        }
        (Some(i), false) => {
            let bound = &mut props[i].value.bound;
            let before = bound.len();
            bound.retain(|b| !slots.contains(b));
            if bound.len() == before {
                return None;
            }
            if bound.is_empty() {
                props.remove(i);
            }
        }
        (None, true) => props.push(Keyed::new(
            ids.mint_item(),
            Property {
                name: String::new(),
                kind: PropKind::Nested,
                bound: slots,
                filter: String::new(),
                preferred: Vec::new(),
            },
        )),
        (None, false) => return None,
    }
    Some(Transaction(vec![Operation::SetProperties {
        id: owner,
        props,
    }]))
}

/// The main a **shown** copy should swap to when `to` is picked for it (4Q): the
/// variant of `to`'s set holding, for each variant property it shares **by
/// name** with the set the copy shows now, the value the copy shows now — so
/// *Icon → Check* keeps *Weight: Bold* — with `to`'s own value wherever a name
/// is not shared, or the value is not one `to`'s set offers. `to` itself for a
/// copy that is not shown, or a main in no set, or a combination the set lacks.
pub fn carried_target(doc: &Document, copy: NodeId, to: NodeId) -> NodeId {
    if !is_shown(doc, copy) {
        return to;
    }
    let (Some(from), Some(to_set)) = (crate::component::main_of(doc, copy), set_of(doc, to)) else {
        return to;
    };
    let Some(from_set) = set_of(doc, from) else {
        return to;
    };
    if from_set == to_set {
        return to;
    }
    let (Some(fs), Some(ts)) = (
        doc.get(from_set).and_then(|s| s.set.clone()),
        doc.get(to_set).and_then(|s| s.set.clone()),
    ) else {
        return to;
    };
    let from_values = doc.get(from).map(|n| n.variant.clone()).unwrap_or_default();
    let Some(mut want) = doc.get(to).map(|n| n.variant.clone()) else {
        return to;
    };
    for (ti, tp) in ts.props.iter().enumerate() {
        let carried = fs
            .props
            .iter()
            .position(|fp| fp.name == tp.name)
            .and_then(|fi| from_values.get(fi))
            .filter(|v| tp.values.contains(v));
        if let (Some(v), Some(slot)) = (carried, want.get_mut(ti)) {
            *slot = v.clone();
        }
    }
    find_variant(doc, to_set, &want).unwrap_or(to)
}

/// [`crate::swap::swap`] with the carry by property name a shown copy takes
/// ([`carried_target`]).
pub fn swap_carrying(doc: &Document, copy: NodeId, to: NodeId) -> Option<Transaction> {
    crate::swap::swap(doc, copy, carried_target(doc, copy, to))
}

/// A nested copy's variant property `prop` against its **slot's**: the value the
/// slot's own main holds for the property of that name, and whether the copy
/// shows another (§15 D988's departure, 4N: a nested copy's variant switch is a
/// swap, so an override, and its dropdown draws the dot). `None` for a root that
/// cannot swap — a root linked straight to a main switches by relinking, and
/// *"a variant choice is never an override"* there (§15 D982) — or a slot whose
/// main has no property of that name.
pub fn nested_variant_state(doc: &Document, copy: NodeId, prop: usize) -> Option<(String, bool)> {
    if !crate::swap::can_swap(doc, copy) {
        return None;
    }
    let shown = crate::component::main_of(doc, copy)?;
    let name = doc
        .get(set_of(doc, shown)?)?
        .set
        .as_ref()?
        .props
        .get(prop)?
        .name
        .clone();
    let current = doc.get(shown)?.variant.get(prop)?.clone();
    let slot = crate::swap::slot_main(doc, copy)?;
    let slot_set = doc.get(set_of(doc, slot)?)?.set.clone()?;
    let at = slot_set.props.iter().position(|p| p.name == name)?;
    let source = doc.get(slot)?.variant.get(at)?.clone();
    let differs = current != source;
    Some((source, differs))
}

/// The reset of [`nested_variant_state`]'s mark: the copy switched, **within the
/// set it shows now**, to the slot's value for that property — the other values,
/// and an outer swap to another set, kept. A swap back to the slot's own main
/// clears the swap (`swap::swap`'s rule). `None` where there is nothing to reset
/// or no such variant.
pub fn nested_variant_reset(doc: &Document, copy: NodeId, prop: usize) -> Option<Transaction> {
    let (source, differs) = nested_variant_state(doc, copy, prop)?;
    if !differs {
        return None;
    }
    let shown = crate::component::main_of(doc, copy)?;
    let to = switch_target(doc, shown, prop, &source)?;
    crate::swap::swap(doc, copy, to)
}

/// Whether the shown copy `s` is hidden in the instance rooted at `root`, and by
/// what (4R): `None` while it and every layer above it, up to `root`, are
/// visible; else the name of the first **Boolean** property — `root`'s, or a
/// shown copy's on the way down — that drives the visibility of the layer that
/// hides it, or an empty name where none does.
pub fn hidden_by(doc: &Document, root: NodeId, s: &ShownNested) -> Option<String> {
    let mut hider = None;
    for n in doc.self_and_ancestors(s.copy).filter_map(|a| doc.get(a)) {
        if n.id == root {
            break;
        }
        if !doc.shown(n.id) {
            hider = Some(n.id);
        }
    }
    let hider = hider?;
    let roots = std::iter::once(root).chain(s.path.iter().copied());
    for r in roots {
        for p in instance_properties(doc, r) {
            if p.kind == PropKind::Boolean && counterparts(doc, r, &p).contains(&hider) {
                return Some(p.name.clone());
            }
        }
    }
    Some(String::new())
}

/// Every property reset of the instance rooted at `root` — its own properties'
/// and each shown copy's, with each shown copy's swap (which carries its variant
/// rows) — what *Reset properties* writes (4N: *"Reset properties includes
/// it"*). Each op once.
pub fn reset_all_properties(doc: &Document, root: NodeId) -> Vec<Operation> {
    let mut ops: Vec<Operation> = Vec::new();
    let push = |op: Operation, ops: &mut Vec<Operation>| {
        if !ops.contains(&op) {
            ops.push(op);
        }
    };
    for p in instance_properties(doc, root) {
        for op in reset_property(doc, &[root], &p) {
            push(op, &mut ops);
        }
    }
    for s in shown_nested(doc, root) {
        if doc.get(s.copy).is_some_and(|n| n.swap.is_some()) {
            push(
                Operation::SetSwap {
                    id: s.copy,
                    swap: None,
                },
                &mut ops,
            );
        }
        for p in instance_properties(doc, s.copy) {
            for op in reset_property(doc, &[s.copy], &p) {
                push(op, &mut ops);
            }
        }
    }
    ops
}

/// How many of the instance rooted at `root`'s **shown rows** differ from the
/// main (4N's count): each shown copy's swap once — its swap row and its
/// variant rows are one field — unless an outer swap property already counts
/// it, and each of its own properties that differs.
pub fn shown_rows_overridden(doc: &Document, root: NodeId) -> usize {
    let shown = shown_nested(doc, root);
    let mut bound_swaps: FxHashSet<NodeId> = FxHashSet::default();
    for r in std::iter::once(root).chain(shown.iter().map(|s| s.copy)) {
        for p in instance_properties(doc, r) {
            if p.kind == PropKind::Swap {
                bound_swaps.extend(counterparts(doc, r, &p));
            }
        }
    }
    let mut n = 0;
    for s in &shown {
        if !bound_swaps.contains(&s.copy) && doc.get(s.copy).is_some_and(|c| c.swap.is_some()) {
            n += 1;
        }
        n += instance_properties(doc, s.copy)
            .iter()
            .filter(|p| property_state(doc, s.copy, p).is_some_and(|(_, o)| o))
            .count();
    }
    n
}

// ── Defining properties on a main ────────────────────────────────────────────

/// Which property a layer inside a main is bound to, for one kind ([`rebind`]).
#[derive(Clone, Copy, Debug)]
pub enum Bind {
    None,
    /// The property with this item id.
    To(ItemId),
    /// A new property, made under this item id.
    New(ItemId),
}

/// An owner's properties with `node` bound, for `kind`, as `pick` says. The layer
/// comes off **every** property of the kind first, so it is never bound twice for
/// one field (which [`settle()`] would prune silently, losing the new binding); a
/// new property is named for the layer — `Show {layer}`, `{layer} text`, the
/// layer's name — made fresh among the others and `reserved`, and a swap property
/// takes `filter`.
pub fn rebind(
    props: &[Keyed<Property>],
    reserved: &[String],
    kind: PropKind,
    node: NodeId,
    pick: Bind,
    layer: &str,
    filter: &str,
) -> Vec<Keyed<Property>> {
    let mut next: Vec<Keyed<Property>> = props.to_vec();
    for p in next.iter_mut().filter(|p| p.kind == kind) {
        p.value.bound.retain(|b| *b != node);
    }
    match pick {
        Bind::None => {}
        Bind::To(id) => {
            if let Some(p) = next.iter_mut().find(|p| p.id == id && p.kind == kind) {
                p.value.bound.push(node);
            }
        }
        Bind::New(item) => {
            let name = fresh_name(
                &next,
                reserved,
                &match kind {
                    PropKind::Boolean => format!("Show {layer}"),
                    PropKind::Text => format!("{layer} text"),
                    PropKind::Image => format!("{layer} picture"),
                    PropKind::Swap | PropKind::Nested => layer.to_string(),
                },
            );
            next.push(Keyed::new(
                item,
                Property {
                    name,
                    kind,
                    bound: vec![node],
                    filter: match kind {
                        PropKind::Swap => filter.to_string(),
                        PropKind::Boolean | PropKind::Text | PropKind::Nested | PropKind::Image => {
                            String::new()
                        }
                    },
                    preferred: Vec::new(),
                },
            ));
        }
    }
    next
}

/// The names a component property of `owner` may not take: its set's variant
/// properties' ([`check`]'s rule).
pub fn reserved_names(doc: &Document, owner: NodeId) -> Vec<String> {
    doc.get(owner)
        .and_then(|o| o.set.as_ref())
        .map(|s| s.props.iter().map(|p| p.name.clone()).collect())
        .unwrap_or_default()
}

/// `base`, or `base 2`, `base 3`… — the first no property has and `reserved`
/// ([`reserved_names`]) does not hold.
pub fn fresh_name(props: &[Keyed<Property>], reserved: &[String], base: &str) -> String {
    let taken = |n: &str| props.iter().any(|p| p.name == n) || reserved.iter().any(|r| r == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|k| format!("{base} {k}"))
        .find(|n| !taken(n))
        .expect("an unbounded range")
}

/// [`set_property`], with each bound layer the change touches detached from its
/// variable first, in the same edit, so the detach is the one asked for: a
/// visibility bound and about to show otherwise, a content bound and about to
/// read another text.
pub fn set_property_detaching(
    doc: &Document,
    roots: &[NodeId],
    p: &Property,
    value: &PropValue,
) -> Vec<Operation> {
    let counterparts = roots.iter().flat_map(|r| counterparts(doc, *r, p));
    let mut ops: Vec<Operation> = match value {
        PropValue::Boolean(next) => counterparts
            .filter(|c| {
                doc.get(*c).is_some_and(|n| n.visible_var().is_some()) && doc.shown(*c) != *next
            })
            .flat_map(|c| crate::build::detach_visible_ops(doc, c))
            .collect(),
        PropValue::Text(t) => counterparts
            .filter(|c| {
                doc.get(*c)
                    .is_some_and(|n| n.text_vars()[crate::variable::TEXT_CONTENT].is_some())
                    && !matches!(
                        doc.resolved_kind(*c).as_deref(),
                        Some(NodeKind::Text { content, .. }) if content == t
                    )
            })
            .flat_map(|c| {
                let mut which = [false; 7];
                which[crate::variable::TEXT_CONTENT] = true;
                crate::build::detach_text_ops(doc, c, which)
            })
            .collect(),
        // Neither a swap nor a picture has a binding to cut.
        PropValue::Swap(_) | PropValue::Image(_) => Vec::new(),
    };
    ops.extend(set_property(doc, roots, p, value));
    ops
}

/// Add a property to `owner` — a main or a set — bound to `bound`. `None` for a
/// name that is empty or taken.
///
/// A **swap** property's filter starts as the suggestion §15 D983 (5) makes —
/// the name of the main its first bound layer shows, less its last segment
/// (`swap::suggested_filter`) — for the user to edit.
pub fn define(
    doc: &Document,
    ids: &mut IdSource,
    owner: NodeId,
    name: &str,
    kind: PropKind,
    bound: Vec<NodeId>,
) -> Option<(Transaction, ItemId)> {
    let o = doc.get(owner)?;
    let name = fresh(name)?;
    let reserved = o.set.iter().flat_map(|s| s.props.iter().map(|p| &p.name));
    if o.props.iter().any(|p| p.name == name) || reserved.into_iter().any(|r| *r == name) {
        return None;
    }
    let filter = match kind {
        PropKind::Swap => bound
            .first()
            .and_then(|b| crate::component::main_of(doc, *b))
            .and_then(|m| doc.get(m))
            .map(|m| crate::swap::suggested_filter(&m.name))
            .unwrap_or_default(),
        PropKind::Boolean | PropKind::Text | PropKind::Nested | PropKind::Image => String::new(),
    };
    let item = ids.mint_item();
    let mut props = o.props.clone();
    props.push(Keyed::new(
        item,
        Property {
            name,
            kind,
            bound,
            filter,
            preferred: Vec::new(),
        },
    ));
    Some((
        Transaction(vec![Operation::SetProperties { id: owner, props }]),
        item,
    ))
}

/// `owner`'s properties with the one item `item` rewritten by `f`, or removed
/// when `f` answers `None`.
pub fn edit_property(
    doc: &Document,
    owner: NodeId,
    item: ItemId,
    f: impl FnOnce(&Property) -> Option<Property>,
) -> Option<Transaction> {
    let o = doc.get(owner)?;
    let at = o.props.iter().position(|p| p.id == item)?;
    let mut props = o.props.clone();
    match f(&props[at]) {
        Some(p) => props[at] = Keyed::new(item, p),
        None => {
            props.remove(at);
        }
    }
    Some(Transaction(vec![Operation::SetProperties {
        id: owner,
        props,
    }]))
}

/// The property of `owner` that drives `node`'s field of `kind`, if one does.
pub fn bound_to(
    doc: &Document,
    owner: NodeId,
    node: NodeId,
    kind: PropKind,
) -> Option<Keyed<Property>> {
    doc.get(owner)?
        .props
        .iter()
        .find(|p| p.kind == kind && p.bound.contains(&node))
        .cloned()
}
