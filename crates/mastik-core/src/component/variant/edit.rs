//! Making a set and editing its variants, properties, values and interaction
//! states.

use super::*;

// ── Making and editing a set ─────────────────────────────────────────────────

/// The space a variant is placed below the one it was copied from.
pub const VARIANT_GAP: f64 = 24.0;

/// The air a new set leaves around its variants on every side (§15 D998) — the
/// maintainer's number, so the set's own frame can be seen and picked.
pub const SET_PAD: f64 = 10.0;

/// *Combine as variants*: wrap `mains` in a new frame and make it a set. Names
/// written as properties (`Size=L, State=Hover`) become the set's properties
/// (`named_values`); otherwise its one property, `Property 1`, takes each main's
/// name as a value (§15 D982). Mains whose values repeat clash, which the set
/// then shows.
/// Answers the transaction and the set's id; refused unless every member is a
/// main not already in a set, all of one kind ([`one_kind`], §15 D1003 (5)), and
/// all share a parent (`build::frame`'s rule).
pub fn combine(
    doc: &Document,
    res: &crate::resolve::Resolved,
    ids: &mut IdSource,
    mains: &[NodeId],
) -> Result<(Transaction, NodeId), crate::op::OpError> {
    use crate::op::OpError;
    if mains.is_empty()
        || mains
            .iter()
            .any(|m| !doc.get(*m).is_some_and(|n| n.component) || set_of(doc, *m).is_some())
        // One kind per set (§15 D1003 (5)): a group main and a frame main made one
        // set left a switch between them relinking a group to a frame. The app
        // says why before it gets here.
        || !one_kind(doc, mains)
    {
        return Err(OpError::WrongKindForOp);
    }
    // In z-order, so the values read in the order the layers stack.
    let parent = doc.get(mains[0]).and_then(|n| n.parent);
    let mut ordered: Vec<NodeId> = parent
        .and_then(|p| doc.get(p))
        .map(|p| {
            p.children
                .iter()
                .copied()
                .filter(|c| mains.contains(c))
                .collect()
        })
        .unwrap_or_default();
    if ordered.len() != mains.len() {
        ordered = mains.to_vec();
    }
    let (mut tx, set) = crate::build::frame(doc, res, ids, &ordered)?;
    // **`SET_PAD` of air on every side** (§15 D998, the maintainer's look):
    // `build::frame` hugs its members, so a set made of one main was exactly the
    // main's box — its canvas tag sat under the main's, and the set could be
    // picked only from the layers panel. The frame grows outward and the mains
    // move in by as much, so nothing moves on the page.
    let pad = kurbo::Vec2::new(SET_PAD, SET_PAD);
    for op in &mut tx.0 {
        match op {
            Operation::CreateNode {
                id,
                kind: NodeKind::Artboard { size, .. },
                transform: Some(t),
                ..
            } if *id == set => {
                *size = kurbo::Size::new(size.width + 2.0 * SET_PAD, size.height + 2.0 * SET_PAD);
                *t = kurbo::Affine::translate(-pad) * *t;
            }
            Operation::SetTransform { id, transform } if ordered.contains(id) => {
                *transform = kurbo::Affine::translate(pad) * *transform;
            }
            _ => {}
        }
    }
    let names: Vec<String> = ordered
        .iter()
        .map(|m| doc.get(*m).map(|n| n.name.clone()).unwrap_or_default())
        .map(|n| {
            if n.trim().is_empty() {
                "Variant".to_string()
            } else {
                n
            }
        })
        .collect();
    let (props, rows, name) = match named_values(&names) {
        Some(parsed) => parsed,
        None => {
            let mut values: Vec<String> = Vec::new();
            for n in &names {
                if !values.contains(n) {
                    values.push(n.clone());
                }
            }
            let props = vec![VariantProp::new("Property 1", values)];
            let rows = names.iter().map(|n| vec![n.clone()]).collect();
            (props, rows, set_name(&names))
        }
    };
    tx.0.push(Operation::SetVariantSet {
        id: set,
        set: Some(VariantSet { props }),
    });
    for (m, values) in ordered.iter().zip(rows) {
        tx.0.push(Operation::SetVariant { id: *m, values });
    }
    tx.0.push(Operation::SetName { id: set, name });
    Ok((tx, set))
}

/// The value a combined main takes for a property its name does not mention.
pub const MISSING_VALUE: &str = "Default";

/// Names written as properties — `Size=L, State=Hover`, after an optional
/// `Button/` path — read as a set: its properties in the order the names first
/// mention them, each main's values, and the set's name (the path every name
/// shares, else `Component`). `None` unless every name reads that way, so a
/// half-written set keeps `combine`'s one property of whole names.
fn named_values(names: &[String]) -> Option<(Vec<VariantProp>, Vec<Vec<String>>, String)> {
    let mut parsed: Vec<(&str, Vec<(String, String)>)> = Vec::new();
    for n in names {
        let (path, tail) = n.rsplit_once('/').unwrap_or(("", n));
        let mut pairs: Vec<(String, String)> = Vec::new();
        for piece in tail.split(',') {
            let (k, v) = piece.split_once('=')?;
            let (k, v) = (k.trim(), v.trim());
            if k.is_empty() || v.is_empty() || v.contains('=') || pairs.iter().any(|p| p.0 == k) {
                return None;
            }
            pairs.push((k.to_string(), v.to_string()));
        }
        parsed.push((path.trim(), pairs));
    }
    let mut props: Vec<VariantProp> = Vec::new();
    for (_, pairs) in &parsed {
        for (k, v) in pairs {
            match props.iter_mut().find(|p| p.name == *k) {
                Some(p) if !p.values.contains(v) => p.values.push(v.clone()),
                Some(_) => {}
                None => props.push(VariantProp::new(k.clone(), vec![v.clone()])),
            }
        }
    }
    let rows: Vec<Vec<String>> = parsed
        .iter()
        .map(|(_, pairs)| {
            props
                .iter()
                .map(|p| {
                    pairs
                        .iter()
                        .find(|(k, _)| *k == p.name)
                        .map_or_else(|| MISSING_VALUE.to_string(), |(_, v)| v.clone())
                })
                .collect()
        })
        .collect();
    for (i, p) in props.iter_mut().enumerate() {
        if rows.iter().any(|r| r[i] == MISSING_VALUE)
            && !p.values.iter().any(|v| v == MISSING_VALUE)
        {
            p.values.push(MISSING_VALUE.to_string());
        }
    }
    let path = parsed[0].0;
    let name = if !path.is_empty() && parsed.iter().all(|(p, _)| *p == path) {
        path.to_string()
    } else {
        "Component".to_string()
    };
    Some((props, rows, name))
}

/// A new set's name: the part its variants' names share before a separator, or
/// the first name when they share none.
fn set_name(names: &[String]) -> String {
    let first = names.first().cloned().unwrap_or_default();
    let mut common = first.clone();
    for n in &names[1..] {
        let len = common
            .chars()
            .zip(n.chars())
            .take_while(|(a, b)| a == b)
            .count();
        common = common.chars().take(len).collect();
    }
    let trimmed = common
        .trim_end_matches(|c: char| c == '/' || c == ',' || c == '-' || c.is_whitespace())
        .to_string();
    if names.len() > 1 && !trimmed.is_empty() && trimmed.len() < first.len() {
        trimmed
    } else {
        first
    }
}

/// *Add variant*: a copy of `from` (or the set's last variant) as a new main in
/// the set, below its lowest variant, taking the **first free combination**, with every
/// set property bound in the source bound in the copy too (§15 D982). The set
/// grows to hold it. Answers the transaction and the new variant.
pub fn add_variant(
    doc: &Document,
    res: &crate::resolve::Resolved,
    ids: &mut IdSource,
    set: NodeId,
    from: Option<NodeId>,
) -> Option<(Transaction, NodeId)> {
    let s = doc.get(set)?;
    let vs = s.set.clone()?;
    let source = from.or_else(|| variants(doc, set).last().copied())?;
    let template = doc.capture_subtree(source)?;
    let index = s.children.iter().position(|c| *c == source)? + 1;
    // Below the lowest variant rather than its source, so the copy covers none;
    // measured in the set's space, where the copy's offset is applied.
    let in_set = |v: NodeId| {
        let b = crate::query::local_box(doc, res, v)?;
        Some(res.used_local(doc, v)?.transform_rect_bbox(b))
    };
    let own = in_set(source)?;
    let top = own.y0;
    let lowest = variants(doc, set)
        .iter()
        .filter_map(|v| in_set(*v))
        .map(|r| r.y1)
        .fold(own.y1, f64::max);
    let (mut tx, made) = crate::build::insert_subtrees_as(
        doc,
        ids,
        &[crate::build::Placement {
            nodes: template.clone(),
            parent: set,
            index: Some(index),
        }],
        kurbo::Vec2::new(0.0, lowest - top + VARIANT_GAP),
        crate::component::MainCopy::NewMain,
    );
    let new = *made.first()?;
    let copy: Vec<NodeId> = tx
        .0
        .iter()
        .find_map(|op| match op {
            Operation::InsertSubtree { nodes, .. } => Some(nodes.iter().map(|n| n.id).collect()),
            _ => None,
        })
        .unwrap_or_default();
    let map: FxHashMap<NodeId, NodeId> = template
        .iter()
        .map(|n| n.id)
        .zip(copy.iter().copied())
        .collect();
    let taken: FxHashSet<Vec<String>> = variants(doc, set)
        .iter()
        .filter_map(|v| doc.get(*v).map(|n| n.variant.clone()))
        .collect();
    let values = first_free(&vs, &taken);
    tx.0.push(Operation::SetVariant {
        id: new,
        values: values.clone(),
    });
    tx.0.push(Operation::SetName {
        id: new,
        name: derived_name(&values),
    });
    if !s.props.is_empty() {
        let props: Vec<Keyed<Property>> = s
            .props
            .iter()
            .map(|p| {
                p.map(|p| {
                    let mut p = p.clone();
                    let more: Vec<NodeId> =
                        p.bound.iter().filter_map(|b| map.get(b).copied()).collect();
                    p.bound.extend(more);
                    p
                })
            })
            .collect();
        tx.0.push(Operation::SetProperties { id: set, props });
    }
    // Grow the set to hold the copy, where it is a frame with a size of its own,
    // with `SET_PAD` under it, the air `combine` leaves. From the size it is drawn
    // at: a set whose width is bound holds 0 there, and growing from that would
    // shrink it; an axis that need not grow is written as drawn, keeping its binding.
    let drawn = res.used_kind(doc, set).and_then(NodeKind::box_size);
    if let (NodeKind::Artboard { .. }, Some(size)) = (&s.kind, drawn.as_ref()) {
        let bottom = lowest + VARIANT_GAP + own.height();
        let right = own.x1;
        let want = kurbo::Size::new(
            size.width.max(right + SET_PAD),
            size.height.max(bottom + SET_PAD),
        );
        if want != *size {
            tx.0.push(Operation::SetGeometry {
                id: set,
                geometry: crate::op::GeometryPatch::Size(want),
            });
        }
    }
    Some((tx, new))
}

/// A variant's values set to `values` — the variant card's dropdowns. A taken
/// combination is not refused: the clash shows instead.
pub fn set_values(doc: &Document, variant: NodeId, values: Vec<String>) -> Option<Transaction> {
    let set = doc.get(set_of(doc, variant)?)?.set.clone()?;
    let fits = values.len() == set.props.len()
        && values
            .iter()
            .zip(&set.props)
            .all(|(v, p)| p.values.contains(v));
    fits.then(|| {
        Transaction(vec![Operation::SetVariant {
            id: variant,
            values,
        }])
    })
}

/// The ops that write `next` as `set`'s properties and each variant's values as
/// `remap` turns them — the one shape every edit of a set's properties takes.
fn edit_set(
    doc: &Document,
    set: NodeId,
    next: VariantSet,
    remap: impl Fn(&[String]) -> Vec<String>,
) -> Transaction {
    let mut ops = vec![Operation::SetVariantSet {
        id: set,
        set: Some(next),
    }];
    for v in variants(doc, set) {
        let cur = &doc.get(v).expect("a variant").variant;
        let values = remap(cur);
        if values != *cur {
            ops.push(Operation::SetVariant { id: v, values });
        }
    }
    Transaction(ops)
}

pub(super) fn fresh(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Rename `set`'s property `prop`, and the list fills and per-row export picks
/// naming it ([`crate::list::variant_prop_ops`]). `None` for an empty name or
/// one taken.
pub fn rename_property(
    doc: &Document,
    set: NodeId,
    prop: usize,
    name: &str,
) -> Option<Transaction> {
    let s = doc.get(set)?;
    let mut next = s.set.clone()?;
    let name = fresh(name)?;
    let clash = next
        .props
        .iter()
        .enumerate()
        .any(|(i, p)| i != prop && p.name == name)
        || s.props.iter().any(|p| p.name == name);
    if clash {
        return None;
    }
    let old = std::mem::replace(&mut next.props.get_mut(prop)?.name, name.clone());
    let mut tx = edit_set(doc, set, next, |v| v.to_vec());
    tx.0.extend(crate::list::variant_prop_ops(doc, set, &old, Some(&name)));
    Some(tx)
}

/// Rename value `value` of property `prop`, in the set and in every variant
/// holding it — each renamed by [`settle()`] in the same commit.
pub fn rename_value(
    doc: &Document,
    set: NodeId,
    prop: usize,
    value: usize,
    name: &str,
) -> Option<Transaction> {
    let mut next = doc.get(set)?.set.clone()?;
    let name = fresh(name)?;
    let p = next.props.get_mut(prop)?;
    let old = p.values.get(value)?.clone();
    if p.values
        .iter()
        .enumerate()
        .any(|(i, v)| i != value && *v == name)
    {
        return None;
    }
    p.values[value] = name.clone();
    // A renamed value keeps its tie.
    if let Some(tie) = p.states.remove(&old) {
        p.states.insert(name.clone(), tie);
    }
    Some(edit_set(doc, set, next, |v| {
        let mut v = v.to_vec();
        if v.get(prop) == Some(&old) {
            v[prop] = name.clone();
        }
        v
    }))
}

/// Add a property named `name` whose one value, `value`, every variant takes.
pub fn add_property(doc: &Document, set: NodeId, name: &str, value: &str) -> Option<Transaction> {
    let s = doc.get(set)?;
    let mut next = s.set.clone()?;
    let (name, value) = (fresh(name)?, fresh(value)?);
    if next.props.iter().any(|p| p.name == name) || s.props.iter().any(|p| p.name == name) {
        return None;
    }
    next.props.push(VariantProp::new(name, vec![value.clone()]));
    Some(edit_set(doc, set, next, |v| {
        let mut v = v.to_vec();
        v.push(value.clone());
        v
    }))
}

/// Add a value to property `prop`, last.
pub fn add_value(doc: &Document, set: NodeId, prop: usize, value: &str) -> Option<Transaction> {
    let mut next = doc.get(set)?.set.clone()?;
    let value = fresh(value)?;
    let p = next.props.get_mut(prop)?;
    if p.values.contains(&value) {
        return None;
    }
    p.values.push(value);
    Some(edit_set(doc, set, next, |v| v.to_vec()))
}

/// A name for a new value of `prop` no value already has: `Value 2`, `Value 3`…
pub fn next_value_name(set: &VariantSet, prop: usize) -> String {
    let taken = |n: &str| {
        set.props
            .get(prop)
            .is_some_and(|p| p.values.iter().any(|v| v == n))
    };
    (2..)
        .map(|k| format!("Value {k}"))
        .find(|n| !taken(n))
        .expect("an unbounded range")
}

/// A name for a new variant property that neither a variant property nor one of
/// the set's component properties (`props`) has: `Property 2`…
pub fn next_property_name(set: &VariantSet, props: &[Keyed<Property>]) -> String {
    (1..)
        .map(|k| format!("Property {k}"))
        .find(|n| !set.props.iter().any(|p| p.name == *n) && !props.iter().any(|p| p.name == *n))
        .expect("an unbounded range")
}

/// Remove property `prop` from the set and from every variant, and the list
/// fills and per-row export picks naming it. Refused for the last one: a set with no properties has no
/// way to tell its variants apart.
pub fn delete_property(doc: &Document, set: NodeId, prop: usize) -> Option<Transaction> {
    let mut next = doc.get(set)?.set.clone()?;
    if next.props.len() < 2 || prop >= next.props.len() {
        return None;
    }
    let old = next.props.remove(prop).name;
    let mut tx = edit_set(doc, set, next, |v| {
        let mut v = v.to_vec();
        if prop < v.len() {
            v.remove(prop);
        }
        v
    });
    tx.0.extend(crate::list::variant_prop_ops(doc, set, &old, None));
    Some(tx)
}

/// Move value `from` of property `prop` to position `to`.
pub fn move_value(
    doc: &Document,
    set: NodeId,
    prop: usize,
    from: usize,
    to: usize,
) -> Option<Transaction> {
    let mut next = doc.get(set)?.set.clone()?;
    let p = next.props.get_mut(prop)?;
    if from >= p.values.len() || to >= p.values.len() || from == to {
        return None;
    }
    let v = p.values.remove(from);
    p.values.insert(to, v);
    Some(edit_set(doc, set, next, |v| v.to_vec()))
}

/// The variants that hold value `value` of property `prop` — what deleting that
/// value deletes with it.
pub fn using_value(doc: &Document, set: NodeId, prop: usize, value: usize) -> Vec<NodeId> {
    let Some(name) = doc
        .get(set)
        .and_then(|s| s.set.as_ref())
        .and_then(|s| s.props.get(prop))
        .and_then(|p| p.values.get(value))
    else {
        return Vec::new();
    };
    variants(doc, set)
        .into_iter()
        .filter(|v| doc.get(*v).and_then(|n| n.variant.get(prop)) == Some(name))
        .collect()
}

/// Delete value `value` of property `prop`, and **the variants holding it with
/// it** — their instances detaching, as any main's deletion detaches them (§15
/// D979 (c), held by the maintainer, §15 D982).
/// Refused for a property's last value.
pub fn delete_value(doc: &Document, set: NodeId, prop: usize, value: usize) -> Option<Transaction> {
    let mut next = doc.get(set)?.set.clone()?;
    let p = next.props.get_mut(prop)?;
    if p.values.len() < 2 || value >= p.values.len() {
        return None;
    }
    let name = p.values.remove(value);
    p.states.remove(&name);
    let gone = using_value(doc, set, prop, value);
    let mut ops = crate::component::relink_for_delete(doc, &gone);
    ops.extend(gone.iter().map(|id| Operation::DeleteNode { id: *id }));
    ops.push(Operation::SetVariantSet {
        id: set,
        set: Some(next),
    });
    Some(Transaction(ops))
}

// ── Interaction states ───────────────────────────────────────────────────────

/// The value of the interaction-state property `prop` that stands for rest: the
/// default variant's.
pub fn rest_value(doc: &Document, set: NodeId, prop: usize) -> Option<String> {
    let d = crate::kit::default_variant(doc, set)?;
    doc.get(d)?.variant.get(prop).cloned()
}

/// Why value `value` of property `prop` cannot be tied to a state, or `None`
/// when it can: another property holds the interaction states, or the value is
/// rest's, which follows the default variant.
pub fn why_not_tie(doc: &Document, set: NodeId, prop: usize, value: usize) -> Option<String> {
    let vs = doc.get(set)?.set.as_ref()?;
    let name = vs.props.get(prop)?.values.get(value)?;
    if let Some(other) = vs.interaction().filter(|i| *i != prop) {
        return Some(format!(
            "{} holds the interaction states",
            vs.props[other].name
        ));
    }
    (rest_value(doc, set, prop).as_ref() == Some(name))
        .then(|| "Rest is the default variant's value, and follows it".to_string())
}

/// Tie value `value` of property `prop` to `state`, or to none. The first tie
/// makes the property the interaction state and ties its other values as their
/// names suggest ([`Interaction::guess`]) in the same step — never rest's, and
/// each state once; untying the last makes it a plain property again. `None`
/// when [`why_not_tie`] refuses, another value holds `state`, or nothing changes.
pub fn tie_state(
    doc: &Document,
    set: NodeId,
    prop: usize,
    value: usize,
    state: Option<Interaction>,
) -> Option<Transaction> {
    let mut next = doc.get(set)?.set.clone()?;
    if state.is_some() && why_not_tie(doc, set, prop, value).is_some() {
        return None;
    }
    let rest = rest_value(doc, set, prop);
    let p = next.props.get_mut(prop)?;
    let name = p.values.get(value)?.clone();
    if p.state_of(&name) == state {
        return None;
    }
    let first = !p.is_interaction();
    match state {
        Some(s) if p.states.iter().any(|(v, t)| *t == s && *v != name) => return None,
        Some(s) => {
            p.states.insert(name.clone(), s);
        }
        None => {
            p.states.remove(&name);
        }
    }
    if first {
        for v in &p.values {
            if *v == name || Some(v) == rest.as_ref() {
                continue;
            }
            if let Some(g) = Interaction::guess(v)
                && !p.states.values().any(|t| *t == g)
            {
                p.states.insert(v.clone(), g);
            }
        }
    }
    let mut tx = edit_set(doc, set, next, |v| v.to_vec());
    // A set first given states is a button, unless its roots already say what
    // they are or a button would not be valid HTML there.
    let roots = variants(doc, set);
    let button = crate::element::HtmlElement::Button;
    if first
        && roots
            .iter()
            .all(|r| doc.get(*r).is_some_and(|n| n.element().is_none()))
        && roots
            .iter()
            .all(|r| crate::element::refusal(doc, *r, button).is_none())
    {
        tx.0.extend(roots.into_iter().map(|id| Operation::SetElement {
            id,
            element: Some(button),
        }));
    }
    Some(tx)
}

/// What a code export writes `set`'s root as: its default variant's element,
/// which every root shares (`element::targets`).
pub fn root_element(doc: &Document, set: NodeId) -> RootElement {
    let d = crate::kit::default_variant(doc, set);
    RootElement::of(d.and_then(|d| doc.get(d)).and_then(Node::element))
}

/// A state variant of a set with an interaction state whose layers do not line up with its rest
/// variant's — the one with the same values of every other property — so a
/// code export writes it only behind the state prop: the variant, why, and the
/// layer that broke the pairing when one did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unpaired {
    pub variant: NodeId,
    pub why: String,
    pub layer: Option<NodeId>,
}

/// Every state variant of `set` that does not pair with its rest. Layers pair
/// under a paired parent by lineage key, either side's, else by name path; one
/// only a side draws is a show or a hide, and one drawn as another kind of layer
/// is a swap, rest's hidden and the state's shown. What fails is other text or
/// another order.
pub fn unpaired_states(doc: &Document, set: NodeId) -> Vec<Unpaired> {
    let Some(vs) = doc.get(set).and_then(|s| s.set.as_ref()) else {
        return Vec::new();
    };
    let Some(at) = vs.interaction() else {
        return Vec::new();
    };
    let Some(rest) = rest_value(doc, set, at) else {
        return Vec::new();
    };
    let p = &vs.props[at];
    let mut out = Vec::new();
    for v in variants(doc, set) {
        let Some(values) = doc.get(v).map(|n| n.variant.clone()) else {
            continue;
        };
        let Some(value) = values.get(at).filter(|x| **x != rest) else {
            continue;
        };
        if p.state_of(value).is_none() {
            continue;
        }
        let mut at_rest = values.clone();
        at_rest[at] = rest.clone();
        let failed = match find_variant(doc, set, &at_rest) {
            None => Some((
                format!("no variant is {} to pair with", derived_name(&at_rest)),
                None,
            )),
            Some(r) => line_up(doc, r, v).err(),
        };
        if let Some((why, layer)) = failed {
            out.push(Unpaired {
                variant: v,
                why,
                layer,
            });
        }
    }
    out
}

/// Whether the children of `s` line up with those of `r`, recursively, or why
/// not and at which of `s`'s layers.
fn line_up(doc: &Document, r: NodeId, s: NodeId) -> Result<(), (String, Option<NodeId>)> {
    let (Some(rn), Some(sn)) = (doc.get(r), doc.get(s)) else {
        return Ok(());
    };
    let named = |n: &Node| match n.name.is_empty() {
        true => n.kind.default_name().to_lowercase(),
        false => format!("“{}”", n.name),
    };
    // Each child's step in the name path, in one pass over its siblings.
    let steps = |parent: &Node| -> Vec<(NodeId, (String, usize))> {
        let mut seen: FxHashMap<&str, usize> = FxHashMap::default();
        parent
            .children
            .iter()
            .filter_map(|c| {
                let n = doc.get(*c)?;
                let k = seen.entry(n.name.as_str()).or_default();
                *k += 1;
                Some((*c, (n.name.clone(), *k - 1)))
            })
            .collect()
    };
    let place: FxHashMap<NodeId, usize> = rn
        .children
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, i))
        .collect();
    let mut by_key: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
    let mut by_step: FxHashMap<(String, usize), NodeId> = FxHashMap::default();
    for (x, step) in steps(rn) {
        if let Some(n) = doc.get(x) {
            by_key.entry(n.lineage()).or_default().push(x);
        }
        by_step.insert(step, x);
    }
    let mut last: Option<(usize, NodeId)> = None;
    for (c, step) in steps(sn) {
        let Some(cn) = doc.get(c) else { continue };
        let x = match by_key.get(&cn.lineage()).map(Vec::as_slice) {
            Some([one]) => *one,
            Some(_) => continue,
            None => match by_step.get(&step) {
                Some(x) => *x,
                None => continue,
            },
        };
        // Another kind is a swap: rest's layer hidden, the state's shown.
        if !same_kind(doc, x, c) {
            continue;
        }
        let i = place[&x];
        if drawn_text(doc.get(x).expect("found")) != drawn_text(cn) {
            return Err((format!("the text of {} differs", named(cn)), Some(c)));
        }
        if let Some((before, b)) = last
            && i < before
        {
            let moved = doc.get(b).map(named).unwrap_or_default();
            return Err((format!("{moved} moves before {}", named(cn)), Some(b)));
        }
        line_up(doc, x, c)?;
        last = Some((i, c));
    }
    Ok(())
}

/// [`drawn_text`]'s answer: the bound variable, the cased content, and each
/// run with whether it is styled apart.
type DrawnText = (
    Option<crate::variable::VarId>,
    String,
    Vec<(std::ops::Range<usize>, bool)>,
);

/// What a code export writes a text layer's content as, which two states must
/// share to pair: the variable it is bound to, the content as cased, and its
/// runs, each marked by whether it is styled apart from the layer, since such a
/// run is an element of its own. `None` for a layer that is no text.
fn drawn_text(n: &Node) -> Option<DrawnText> {
    let NodeKind::Text {
        content,
        style,
        spans,
        ..
    } = &n.kind
    else {
        return None;
    };
    let runs = spans.runs(style, content.len());
    let cased = crate::text::cased_text(content, &runs).unwrap_or_else(|| content.clone());
    let cuts = runs.into_iter().map(|(r, s)| (r, s != **style)).collect();
    Some((n.text_vars()[crate::variable::TEXT_CONTENT], cased, cuts))
}
