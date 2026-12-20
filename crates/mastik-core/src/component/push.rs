//! **Push to main** (§5.3d): an instance's differences written into the main it is
//! compared with, so every instance still following the main takes them. Reset's
//! opposite, one link up: a copy pushes into its [`reset::source_of`], which is
//! the node *Reset* compares it against, and nothing past the main that holds that
//! node (its **home**). The commit's own passes carry the push on: an instance
//! still equal to the main's old value takes the new one, one with its own keeps
//! it.
//!
//! Five families, each its own menu row: property values, fields, local layers,
//! order and removals. *Push all* is the first four in one transaction; a removal
//! deletes a layer from the main and is only ever pushed on its own.

use crate::component;
use crate::document::Document;
use crate::id::{IdSource, NodeId};
use crate::item::ItemId;
use crate::op::{Operation, Transaction};
use crate::propagate;
use crate::reset::{self, source_of};
use crate::variant::PropKind;
use rustc_hash::{FxHashMap, FxHashSet};

/// Which push — the card's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// *Push all to main*: properties, fields, local layers and order.
    All,
    /// *Push properties to main*: the boolean, text, swap and image properties'
    /// fields.
    Properties,
    /// *Push fields to main*: every other overridden field.
    Fields,
    /// *Push local layers to main*.
    Layers,
    /// *Push order to main*.
    Order,
    /// *Push removals to main*: the main's layers this instance removed, deleted.
    Removals,
}

/// Why an instance cannot push at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Its main lives in a kit's vault, which only the kit changes.
    Kit,
    /// Its main is locked.
    Locked,
}

/// Why one local layer cannot be pushed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerBlocked {
    /// A local group wrapping layers linked to the main: pushing it would move
    /// the main's own children.
    WrapsLinked,
    /// It holds an instance of the main (or of one that reaches it): a component
    /// cannot contain itself.
    HoldsMain,
}

/// What each push would write for one instance — the rows' counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pushable {
    /// Property fields (a bound visibility, text or swap) that differ.
    pub properties: usize,
    /// Field units ([`reset::Override::units`]) that differ, properties apart.
    pub fields: usize,
    /// Outermost local layers that can be pushed.
    pub layers: usize,
    /// Outermost local layers [`layer_blocked`] refuses.
    pub layers_blocked: usize,
    /// Parents whose linked children are out of the main's order.
    pub order: usize,
    /// The main's layers this instance removed.
    pub removals: usize,
}

impl Pushable {
    /// Whether *Push all* would write anything.
    pub fn any(&self) -> bool {
        self.properties + self.fields + self.layers + self.order > 0
    }
}

/// The main a push from the instance at `root` writes into: the main holding the
/// node `root` is compared with. `None` outside an instance.
pub fn home(doc: &Document, root: NodeId) -> Option<NodeId> {
    main_holding(doc, source_of(doc, root))
}

/// The main holding a swapped `root`'s slot — its link, which its swap and
/// slot fields are compared with and pushed into — `None` for a root that is
/// not swapped.
fn slot_home(doc: &Document, root: NodeId) -> Option<NodeId> {
    doc.get(root)?.swap?;
    main_holding(doc, reset::slot_source_of(doc, root))
}

/// The component at or above `at`.
fn main_holding(doc: &Document, at: Option<NodeId>) -> Option<NodeId> {
    crate::component::main_at_or_above(doc, at?)
}

/// Why nothing can be pushed into `main`.
fn main_blocked(doc: &Document, main: NodeId) -> Option<Blocked> {
    if doc.in_vault(main) {
        Some(Blocked::Kit)
    } else if crate::query::is_effectively_locked(doc, main) {
        Some(Blocked::Locked)
    } else {
        None
    }
}

/// Why the instance at `root` cannot push, or `None` when it can: a swapped
/// root can while either its home or its slot's main takes a push.
pub fn blocked(doc: &Document, root: NodeId) -> Option<Blocked> {
    let main = home(doc, root)?;
    let why = main_blocked(doc, main)?;
    match slot_home(doc, root) {
        Some(slot) if main_blocked(doc, slot).is_none() => None,
        _ => Some(why),
    }
}

/// The nodes of `root`'s home main, and of its slot's main for a swapped root,
/// each that takes a push — where every push target must lie.
fn inside(doc: &Document, root: NodeId) -> FxHashSet<NodeId> {
    let mains: Vec<NodeId> = [home(doc, root), slot_home(doc, root)]
        .into_iter()
        .flatten()
        .filter(|m| main_blocked(doc, *m).is_none())
        .collect();
    crate::build::subtree_nodes(doc, &mains)
        .into_iter()
        .collect()
}

/// The mains the push `pushed` from the instance at `root` writes into: its home,
/// then its slot's main for a swapped root, each only when an operation lands in
/// it. A swap pushed from a swapped nested copy lands in the slot's main alone,
/// not in the main the copy shows.
pub fn landed(doc: &Document, root: NodeId, pushed: &[Operation]) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    for main in [home(doc, root), slot_home(doc, root)]
        .into_iter()
        .flatten()
    {
        let within: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &[main])
            .into_iter()
            .collect();
        if !out.contains(&main) && pushed.iter().any(|op| lands_in(op, &within)) {
            out.push(main);
        }
    }
    out
}

/// Whether `op` writes into one of the nodes `within`: a layer inserted under
/// one, one deleted, or a field overwritten on one.
fn lands_in(op: &Operation, within: &FxHashSet<NodeId>) -> bool {
    match op {
        Operation::InsertSubtree { parent, .. } => within.contains(parent),
        Operation::DeleteNode { id } => within.contains(id),
        _ => op.overwrites().is_some_and(|i| within.contains(&i)),
    }
}

/// The node a field of copy `c` is pushed into: the slot (its link) for a swapped
/// copy's slot fields, else [`source_of`] — the split [`reset::overrides`] makes.
fn target_of(doc: &Document, c: NodeId, op: &Operation) -> Option<NodeId> {
    let n = doc.get(c)?;
    match n.swap.is_some() && crate::swap::is_slot_field(op) {
        true => n.link,
        false => source_of(doc, c),
    }
}

/// The kind of component property `op` (an override of `c`, its main-side
/// value) belongs to where one drives it, else `None`. A text's bindings are the
/// Text property's only where the copy differs in its content's slot alone: the
/// other slots bind the style's literals, which are fields, and are pushed with
/// them ([`split_override`] splits a copy that differs in both, and an Image
/// property's fill list).
fn property_of(
    doc: &Document,
    op: &Operation,
    c: NodeId,
    bound: &FxHashSet<(NodeId, PropKind)>,
) -> Option<PropKind> {
    let kind = match op {
        Operation::SetVisible { .. } | Operation::SetVisibleVar { .. } => PropKind::Boolean,
        Operation::SetText { .. } => PropKind::Text,
        Operation::SetTextVars { vars, .. } => {
            let mine = doc.get(c)?.text_vars();
            let content_only =
                (0..mine.len()).all(|k| k == crate::variable::TEXT_CONTENT || mine[k] == vars[k]);
            content_only.then_some(PropKind::Text)?
        }
        Operation::SetSwap { .. } => PropKind::Swap,
        _ => return None,
    };
    bound.contains(&(c, kind)).then_some(kind)
}

/// The field `reset` writes, pushed: the target's own value with **the parts
/// `reset` would change on the copy** taken from the copy — so a mark's reset
/// of one axis, written as the whole size with the other axis the copy's own,
/// pushes that axis alone. Aimed at the push target; `None` where there is no
/// target inside `home`.
fn field_push(
    doc: &Document,
    c: NodeId,
    reset: &Operation,
    home: &FxHashSet<NodeId>,
) -> Option<Operation> {
    let key = reset::field_key(reset)?;
    let target = target_of(doc, c, reset).filter(|t| home.contains(t))?;
    let of = |n: NodeId| {
        reset::state_ops(doc.get(n)?)
            .into_iter()
            .find(|o| reset::field_key(o) == Some(key))
    };
    // A brush link or a pattern source is pushed in the main's terms: the
    // instance's copy of the main's layer is pushed as the main's layer.
    let at_source = |op| propagate::op_at(doc, c, op, propagate::ref_at_source);
    let mine = reset::pushed_side(doc, c, at_source(of(c)?));
    let theirs = of(target)?;
    let (Ok(r), Ok(m), Ok(t)) = (
        serde_json::to_value(at_source(reset.retargeted(c)?)),
        serde_json::to_value(&mine),
        serde_json::to_value(theirs.retargeted(c)?),
    ) else {
        return mine.retargeted(target);
    };
    let pushed = changed_from(Some(&r), Some(&m), Some(t)).unwrap_or(m);
    match serde_json::from_value::<Operation>(pushed) {
        Ok(op) => op.retargeted(target),
        Err(_) => mine.retargeted(target),
    }
}

/// `theirs` with each part where `reset` and `mine` differ taken from `mine`, a
/// part absent (a field skipped at its default) being a value too: objects part
/// by part over every key any of the three holds, a run of plain values (a
/// transform's coefficients, a binding array's slots) one by one, anything else —
/// a keyed list, a variant switched — whole.
fn changed_from(
    reset: Option<&serde_json::Value>,
    mine: Option<&serde_json::Value>,
    theirs: Option<serde_json::Value>,
) -> Option<serde_json::Value> {
    use serde_json::Value;
    if reset == mine {
        return theirs;
    }
    match (reset, mine, theirs) {
        (Some(Value::Object(r)), Some(Value::Object(m)), Some(Value::Object(t)))
            if !crate::json_tree::variant_changed(r, m)
                && !crate::json_tree::variant_changed(r, &t) =>
        {
            let mut out = serde_json::Map::new();
            for k in crate::json_tree::union_keys(&[r, m, &t]) {
                if let Some(v) = changed_from(r.get(k), m.get(k), t.get(k).cloned()) {
                    out.insert(k.clone(), v);
                }
            }
            Some(Value::Object(out))
        }
        (Some(Value::Array(r)), Some(Value::Array(m)), Some(Value::Array(t)))
            if r.len() == m.len()
                && m.len() == t.len()
                && m.iter()
                    .chain(r)
                    .chain(&t)
                    .all(|v| !v.is_object() && !v.is_array()) =>
        {
            Some(Value::Array(
                r.iter()
                    .zip(m)
                    .zip(t)
                    .map(|((r, m), t)| if r == m { t } else { m.clone() })
                    .collect(),
            ))
        }
        _ => mine.cloned(),
    }
}

/// The swap of the swapped copy `c` pushed into its slot: the slot relinked (a
/// root linked straight to a main) or swapped (a nested copy) to show what `c`
/// shows, through the variant switch's rewrite.
fn swap_push(
    doc: &Document,
    c: NodeId,
    home: &FxHashSet<NodeId>,
    ids: &mut IdSource,
) -> Option<Vec<Operation>> {
    let n = doc.get(c)?;
    let (slot, to) = (n.link.filter(|l| home.contains(l))?, n.swap?);
    crate::variant::switch(doc, slot, to, ids).map(|tx| tx.0)
}

/// One field override of copy `c` as its push: a swap through [`swap_push`],
/// anything else through [`field_push`].
fn push_override(
    doc: &Document,
    c: NodeId,
    reset: &Operation,
    home: &FxHashSet<NodeId>,
    ids: &mut IdSource,
) -> Vec<Operation> {
    match reset {
        Operation::SetSwap { .. } => swap_push(doc, c, home, ids).unwrap_or_default(),
        _ => field_push(doc, c, reset, home).into_iter().collect(),
    }
}

/// One override of copy `c` as a push reads it: the property that drives it,
/// if any, and whether it is one side of an Image property's fill list, whose
/// push [`picture_side`] cuts to that side.
type Part = (NodeId, reset::Override, Option<PropKind>, bool);

/// Each overridden field under `root`, with the property that drives it, if
/// any: split into the property's part and the fields' where one override holds
/// both ([`split_override`]), unless `whole`, which *Push all* reads, where two
/// halves aimed at one main layer would each overwrite the other's.
fn overridden(doc: &Document, root: NodeId, whole: bool) -> Vec<Part> {
    let bound = crate::variant::property_fields(doc, root);
    reset::scope_nodes(doc, root)
        .into_iter()
        .flat_map(|c| {
            let bound = &bound;
            reset::overrides(doc, c)
                .into_iter()
                .flat_map(move |o| match whole {
                    true => {
                        let prop = property_of(doc, &o.reset, c, bound);
                        vec![(o, prop, false)]
                    }
                    false => split_override(doc, c, o, bound),
                })
                .map(move |(o, prop, pictures)| (c, o, prop, pictures))
        })
        .collect()
}

/// Override `o` of copy `c` with the property that drives it, as [`property_of`]
/// reads it, except that an override holding a property's part and fields both
/// is split, each half resetting only its own part: a text property's layer
/// binding its content and a style slot (the content's slot is the property's),
/// and an Image property's layer whose fill list differs in its picture and in
/// more ([`crate::variant::with_pictures_of`]'s part is the property's). The
/// flag marks a part of an Image property's fill list.
fn split_override(
    doc: &Document,
    c: NodeId,
    o: reset::Override,
    bound: &FxHashSet<(NodeId, PropKind)>,
) -> Vec<(reset::Override, Option<PropKind>, bool)> {
    use crate::variable::TEXT_CONTENT;
    use crate::variant::with_pictures_of;
    if let Operation::SetFills { id, fills } = &o.reset
        && bound.contains(&(c, PropKind::Image))
        && let Some(mine) = doc.get(c).map(|n| &n.paint.fills)
    {
        let picture = with_pictures_of(mine, fills);
        let rest = with_pictures_of(fills, mine);
        let property_units = fills.iter().zip(&rest).filter(|(a, b)| a != b).count();
        let half = |fills, units| reset::Override {
            reset: Operation::SetFills { id: *id, fills },
            units,
        };
        let mut out = Vec::new();
        if picture != *mine {
            out.push((
                half(picture, property_units.max(1)),
                Some(PropKind::Image),
                true,
            ));
        }
        if rest != *mine {
            let units = o.units.saturating_sub(property_units).max(1);
            out.push((half(rest, units), None, true));
        }
        return out;
    }
    if let Operation::SetTextVars { id, vars } = &o.reset
        && bound.contains(&(c, PropKind::Text))
        && let Some(mine) = doc.get(c).map(|n| n.text_vars())
        && mine[TEXT_CONTENT] != vars[TEXT_CONTENT]
        && (0..mine.len()).any(|k| k != TEXT_CONTENT && mine[k] != vars[k])
    {
        let mut content = mine;
        content[TEXT_CONTENT] = vars[TEXT_CONTENT];
        let mut style = *vars;
        style[TEXT_CONTENT] = mine[TEXT_CONTENT];
        let half = |vars, units| reset::Override {
            reset: Operation::SetTextVars { id: *id, vars },
            units,
        };
        return vec![
            (half(content, 1), Some(PropKind::Text), false),
            (half(style, o.units.saturating_sub(1).max(1)), None, false),
        ];
    }
    let prop = property_of(doc, &o.reset, c, bound);
    vec![(o, prop, false)]
}

/// `op`, a pushed `SetFills` of one side of an Image property's fill list, cut
/// to that side against its target's list: the pictures alone for the
/// property's side, everything but the pictures for the fields'.
fn picture_side(doc: &Document, op: Operation, property: bool) -> Operation {
    use crate::variant::with_pictures_of;
    let Operation::SetFills { id, fills } = op else {
        return op;
    };
    let Some(theirs) = doc.get(id).map(|n| &n.paint.fills) else {
        return Operation::SetFills { id, fills };
    };
    let fills = match property {
        true => with_pictures_of(theirs, &fills),
        false => with_pictures_of(&fills, theirs),
    };
    Operation::SetFills { id, fills }
}

/// Whether the override can be pushed at all: its target lies in `home`.
fn reaches(doc: &Document, c: NodeId, reset: &Operation, home: &FxHashSet<NodeId>) -> bool {
    match reset {
        Operation::SetSwap { .. } => doc
            .get(c)
            .and_then(|n| n.link)
            .is_some_and(|l| home.contains(&l)),
        _ => target_of(doc, c, reset).is_some_and(|t| home.contains(&t)),
    }
}

/// The outermost local layers under `root`: unlinked (or linked elsewhere)
/// layers whose parent is one of the instance's copies.
fn local_layers(doc: &Document, root: NodeId) -> (Vec<NodeId>, FxHashSet<NodeId>) {
    let scope: FxHashSet<NodeId> = reset::scope_nodes(doc, root).into_iter().collect();
    let locals = crate::build::subtree_nodes(doc, &[root])
        .into_iter()
        .filter(|id| {
            !scope.contains(id)
                && doc
                    .get(*id)
                    .and_then(|n| n.parent)
                    .is_some_and(|p| scope.contains(&p))
        })
        .collect();
    (locals, scope)
}

/// Why the local layer `layer` cannot be pushed into its parent's source, or
/// `None` when it can. Also `None` for a layer that is not local.
pub fn layer_blocked(doc: &Document, layer: NodeId) -> Option<LayerBlocked> {
    let root = component::instance_root(doc, doc.get(layer)?.parent?)?;
    let (_, scope) = local_layers(doc, root);
    layer_blocked_in(doc, layer, &scope)
}

fn layer_blocked_in(
    doc: &Document,
    layer: NodeId,
    scope: &FxHashSet<NodeId>,
) -> Option<LayerBlocked> {
    if crate::build::subtree_nodes(doc, &[layer])
        .iter()
        .any(|n| scope.contains(n))
    {
        return Some(LayerBlocked::WrapsLinked);
    }
    let src = source_of(doc, doc.get(layer)?.parent?)?;
    (!component::can_hold(doc, src, layer)).then_some(LayerBlocked::HoldsMain)
}

/// Whether `layer` is a local layer of an instance that [`push_layer`] can push.
pub fn is_local(doc: &Document, layer: NodeId) -> bool {
    let Some(root) = doc
        .get(layer)
        .and_then(|n| n.parent)
        .and_then(|p| component::instance_root(doc, p))
    else {
        return false;
    };
    local_layers(doc, root).0.contains(&layer)
}

/// What each push would write for the instance at `root`.
pub fn pushable(doc: &Document, root: NodeId) -> Pushable {
    let home = inside(doc, root);
    if home.is_empty() {
        return Pushable::default();
    }
    let mut out = Pushable::default();
    // One property counts once, though its text and its binding are two ops.
    let mut props: FxHashSet<(NodeId, PropKind)> = FxHashSet::default();
    for (c, o, prop, _) in overridden(doc, root, false) {
        if !reaches(doc, c, &o.reset, &home) {
            continue;
        }
        match prop {
            Some(kind) => {
                props.insert((c, kind));
            }
            None => out.fields += o.units,
        }
    }
    out.properties = props.len();
    let (locals, scope) = local_layers(doc, root);
    for l in locals {
        let parent_in = doc
            .get(l)
            .and_then(|n| n.parent)
            .and_then(|p| source_of(doc, p))
            .is_some_and(|s| home.contains(&s));
        if !parent_in {
            continue;
        }
        match layer_blocked_in(doc, l, &scope) {
            None => out.layers += 1,
            Some(_) => out.layers_blocked += 1,
        }
    }
    out.order = order_ops(doc, root, &home).len();
    out.removals = removal_ops(doc, root, &home).len();
    out
}

/// The operations push `kind` from the instance at `root` writes, with every
/// placing write's insets and every resize's item stated beside it. Empty when
/// it is [`blocked`] or there is nothing to push.
pub fn push(doc: &Document, kind: Kind, root: NodeId, ids: &mut IdSource) -> Vec<Operation> {
    if blocked(doc, root).is_some() {
        return Vec::new();
    }
    let home = inside(doc, root);
    if home.is_empty() {
        return Vec::new();
    }
    let fields = |doc: &Document, ids: &mut IdSource, props: bool, whole: bool| {
        let mut out = Vec::new();
        for (c, o, prop, pictures) in overridden(doc, root, whole) {
            if prop.is_some() == props {
                let ops = push_override(doc, c, &o.reset, &home, ids);
                out.extend(ops.into_iter().map(|op| match pictures {
                    true => picture_side(doc, op, prop.is_some()),
                    false => op,
                }));
            }
        }
        out
    };
    let ops = match kind {
        Kind::Properties => fields(doc, ids, true, false),
        Kind::Fields => fields(doc, ids, false, false),
        Kind::Layers => layer_ops(doc, root, &home, ids),
        Kind::Order => order_ops(doc, root, &home).into_iter().flatten().collect(),
        Kind::Removals => removal_ops(doc, root, &home),
        Kind::All => {
            // The layers first, then the order read on the document they leave,
            // so a pushed layer is ordered with its siblings; the fields from the
            // document as it is, which the layers do not change.
            let mut out = layer_ops(doc, root, &home, ids);
            let mut scratch = doc.clone();
            if scratch.apply_unchecked(&Transaction(out.clone())).is_ok() {
                let home_after = inside(&scratch, root);
                out.extend(order_ops(&scratch, root, &home_after).into_iter().flatten());
            }
            out.extend(fields(doc, ids, true, true));
            out.extend(fields(doc, ids, false, true));
            out
        }
    };
    stated(doc, ops)
}

/// The push of one field override each, as a card header's menu or a field's
/// mark offers it beside its reset: `resets` are reset ops aimed at copies
/// (`reset::Override::reset`), and each comes back as the copy's own value aimed
/// at its push target. Stated as [`push`] is.
pub fn fields(doc: &Document, resets: &[Operation], ids: &mut IdSource) -> Vec<Operation> {
    let mut out = Vec::new();
    for reset in resets {
        let Some(c) = reset.overwrites() else {
            continue;
        };
        let Some(root) = component::instance_root(doc, c) else {
            continue;
        };
        if blocked(doc, root).is_some() {
            continue;
        }
        let home = inside(doc, root);
        // A fill list's reset spares an Image property's picture, so its push
        // carries the fields' side alone, as *Push fields* does.
        let picture = matches!(reset, Operation::SetFills { .. })
            && crate::variant::property_fields(doc, root).contains(&(c, PropKind::Image));
        let ops = push_override(doc, c, reset, &home, ids);
        out.extend(ops.into_iter().map(|op| match picture {
            true => picture_side(doc, op, false),
            false => op,
        }));
    }
    stated(doc, out)
}

/// Whether a push writes one field of one main node twice: two copies pushing
/// into the same node, where the last would win silently. A door that pushes
/// several resets at once refuses such a push.
pub fn writes_twice(ops: &[Operation]) -> bool {
    let mut seen = FxHashSet::default();
    ops.iter()
        .filter_map(Operation::shape_key)
        .any(|key| !seen.insert(key))
}

/// The list item `item` the copy `c` removed, deleted from its source's list —
/// a ghost row's *Push removal to main*. `list` is the list's reset op (any
/// value; only its kind is read). `None` where the source has no such item or
/// the instance cannot push.
pub fn item_removal(
    doc: &Document,
    c: NodeId,
    list: &Operation,
    item: ItemId,
) -> Option<Transaction> {
    let root = component::instance_root(doc, c)?;
    if blocked(doc, root).is_some() {
        return None;
    }
    let target = target_of(doc, c, list).filter(|t| inside(doc, root).contains(t))?;
    let key = reset::field_key(list)?;
    let theirs = reset::state_ops(doc.get(target)?)
        .into_iter()
        .find(|o| reset::field_key(o) == Some(key))?;
    let before = theirs.clone();
    let mut op = theirs;
    match &mut op {
        Operation::SetFills { fills, .. } => fills.retain(|f| f.id != item),
        Operation::SetStrokes { strokes, .. } => strokes.retain(|f| f.id != item),
        Operation::SetEffects { effects, .. } => effects.retain(|f| f.id != item),
        Operation::SetExports { exports, .. } => exports.retain(|f| f.id != item),
        Operation::SetReactions { reactions, .. } => reactions.retain(|f| f.id != item),
        Operation::SetTracks { tracks, .. } => tracks.retain(|f| f.id != item),
        Operation::SetLayoutGrids { grids, .. } => grids.retain(|f| f.id != item),
        _ => return None,
    }
    (op != before).then(|| Transaction(vec![op]))
}

/// The local layer `layer` pushed into the main: copied in under its parent's
/// source at the same place among its siblings, and linked to that copy in the
/// same transaction, so the commit gives it to every other instance and not to
/// this one a second time. Empty when it [`layer_blocked`] or the instance is
/// [`blocked`].
pub fn push_layer(doc: &Document, layer: NodeId, ids: &mut IdSource) -> Vec<Operation> {
    let Some(root) = doc
        .get(layer)
        .and_then(|n| n.parent)
        .and_then(|p| component::instance_root(doc, p))
    else {
        return Vec::new();
    };
    if blocked(doc, root).is_some() || !is_local(doc, layer) {
        return Vec::new();
    }
    let home = inside(doc, root);
    let (_, scope) = local_layers(doc, root);
    if layer_blocked_in(doc, layer, &scope).is_some() {
        return Vec::new();
    }
    let mut sim = FxHashMap::default();
    let mut links = FxHashMap::default();
    let ops = insert_layer(doc, layer, &home, ids, &mut sim, &mut links);
    stated(doc, ops)
}

/// Every pushable outermost local layer under `root`, as [`push_layer`] pushes
/// one, placed against each other as they land.
fn layer_ops(
    doc: &Document,
    root: NodeId,
    home: &FxHashSet<NodeId>,
    ids: &mut IdSource,
) -> Vec<Operation> {
    let (locals, scope) = local_layers(doc, root);
    let mut sim = FxHashMap::default();
    let mut links = FxHashMap::default();
    let mut out = Vec::new();
    for l in locals {
        if layer_blocked_in(doc, l, &scope).is_none() {
            out.extend(insert_layer(doc, l, home, ids, &mut sim, &mut links));
        }
    }
    out
}

/// [`push_layer`]'s body. `sim` holds each main parent's children as inserts
/// land, `links` each pushed layer's new main node, so two layers pushed under
/// one parent place against each other.
fn insert_layer(
    doc: &Document,
    layer: NodeId,
    home: &FxHashSet<NodeId>,
    ids: &mut IdSource,
    sim: &mut FxHashMap<NodeId, Vec<NodeId>>,
    links: &mut FxHashMap<NodeId, NodeId>,
) -> Vec<Operation> {
    let Some(parent) = doc.get(layer).and_then(|n| n.parent) else {
        return Vec::new();
    };
    let Some(src) = source_of(doc, parent).filter(|s| home.contains(s)) else {
        return Vec::new();
    };
    let (Some(template), Some(p)) = (doc.capture_subtree(layer), doc.get(parent)) else {
        return Vec::new();
    };
    let Some((mut copy, _)) = crate::document::remap_subtree(&template, ids) else {
        return Vec::new();
    };
    // A brush or a pattern source left out of the layer, in the instance, lands
    // as the main's layer it is a copy of.
    let at = |id| propagate::ref_at_source(doc, layer, id);
    for k in &mut copy {
        if let Some(link) = &mut k.brush {
            link.of = at(link.of);
        }
        crate::pattern::map_sources(&mut k.paint, at);
    }
    let kids = sim
        .get(&src)
        .cloned()
        .or_else(|| doc.get(src).map(|n| n.children.clone()))
        .unwrap_or_default();
    // The instance's siblings each name their main counterpart by their link, or
    // by the node a push in this same transaction gave them.
    let index = crate::propagate::anchor(&p.children, layer, &kids, |k| {
        links
            .get(&k)
            .copied()
            .or_else(|| doc.get(k).and_then(|n| n.link))
            .filter(|l| kids.contains(l))
    })
    .min(kids.len());
    links.insert(layer, copy[0].id);
    let mut placed = kids;
    placed.insert(index, copy[0].id);
    sim.insert(src, placed);
    let relinks: Vec<Operation> = template
        .iter()
        .zip(&copy)
        .map(|(t, k)| Operation::SetLink {
            id: t.id,
            link: Some(k.id),
        })
        .collect();
    let mut out = vec![Operation::InsertSubtree {
        nodes: copy,
        parent: src,
        index,
    }];
    out.extend(relinks);
    out
}

/// One `Reorder` run per main parent whose children the instance orders
/// otherwise: the linked children's sources take the instance's order in the
/// slots they hold, the main's children the instance removed keeping theirs.
fn order_ops(doc: &Document, root: NodeId, home: &FxHashSet<NodeId>) -> Vec<Vec<Operation>> {
    let mut out = Vec::new();
    for p in reset::scope_nodes(doc, root) {
        if reset::order_target(doc, p).is_none() {
            continue;
        }
        let (Some(s), Some(pn)) = (source_of(doc, p).filter(|s| home.contains(s)), doc.get(p))
        else {
            continue;
        };
        let Some(theirs) = doc.get(s).map(|n| n.children.clone()) else {
            continue;
        };
        let ours: Vec<NodeId> = pn
            .children
            .iter()
            .filter_map(|k| doc.get(*k).and_then(|n| n.link))
            .filter(|l| theirs.contains(l))
            .collect();
        let slots: Vec<usize> = (0..theirs.len())
            .filter(|&i| ours.contains(&theirs[i]))
            .collect();
        let mut target = theirs.clone();
        for (slot, id) in slots.into_iter().zip(ours) {
            target[slot] = id;
        }
        if target != theirs {
            out.push(
                target
                    .into_iter()
                    .enumerate()
                    .map(|(index, id)| Operation::Reorder { id, index })
                    .collect(),
            );
        }
    }
    out
}

/// A `DeleteNode` for each of the main's layers the instance at `root` removed.
fn removal_ops(doc: &Document, root: NodeId, home: &FxHashSet<NodeId>) -> Vec<Operation> {
    let mut seen = FxHashSet::default();
    reset::missing(doc, &reset::scope_nodes(doc, root))
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| home.contains(c) && seen.insert(*c))
        .map(|id| Operation::DeleteNode { id })
        .collect()
}

/// `ops` with the placement stated: every `SetTransform`, or `SetGeometry` that
/// resizes, on a main node with no `SetInsets` beside it takes that node's own
/// insets, and every resize its own item, so the commit door does not read the
/// push as a hand's move (`keep_insets`) or resize (`flex_holds`). A copy whose
/// insets or item differ pushes them as fields of their own.
fn stated(doc: &Document, mut ops: Vec<Operation>) -> Vec<Operation> {
    let named = |ops: &[Operation], id: NodeId, insets: bool| {
        ops.iter().any(|o| match o {
            Operation::SetInsets { id: i, .. } => insets && *i == id,
            Operation::SetLayoutItem { id: i, .. } => !insets && *i == id,
            _ => false,
        })
    };
    let mut extra: Vec<Operation> = Vec::new();
    for op in &ops {
        let (id, resizes) = match op {
            Operation::SetTransform { id, .. } => (*id, false),
            Operation::SetGeometry { id, geometry } if geometry.resizes() => (*id, true),
            _ => continue,
        };
        let Some(n) = doc.get(id) else { continue };
        if !named(&ops, id, true) && !named(&extra, id, true) {
            extra.push(Operation::SetInsets {
                id,
                insets: *n.insets(),
            });
        }
        if resizes && !named(&ops, id, false) && !named(&extra, id, false) {
            extra.push(Operation::SetLayoutItem {
                id,
                item: *n.item(),
            });
        }
    }
    ops.extend(extra);
    ops
}

/// What a commit of a push did to the main's other instances, for its toast and
/// a row's tooltip: how many took it, and how many kept a value of their own
/// (or, for a removal, kept the layer, unlinked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub follow: usize,
    pub kept: usize,
}

/// [`Outcome`] of the push `pushed` from the instance at `root`, read from the
/// document before the commit and the one after it, over the instances of the
/// mains it [`landed`] in.
pub fn outcome(before: &Document, after: &Document, root: NodeId, pushed: &[Operation]) -> Outcome {
    let mains = landed(before, root, pushed);
    if mains.is_empty() {
        return Outcome::default();
    }
    let within: FxHashSet<NodeId> = crate::build::subtree_nodes(before, &mains)
        .into_iter()
        .collect();
    // The whole instance the push came from, not only `root`: pushed from a
    // nested copy, the instance holding it now matches the main, and is no
    // other instance following.
    let outer = component::outermost_instance_root(after, root).unwrap_or(root);
    let ours: FxHashSet<NodeId> = crate::build::subtree_nodes(after, &[outer])
        .into_iter()
        .collect();
    // The main nodes written, each with the fields written on it; the layers
    // added; the layers deleted.
    let mut written: FxHashMap<NodeId, Vec<Operation>> = FxHashMap::default();
    let mut added: Vec<NodeId> = Vec::new();
    let mut deleted: Vec<NodeId> = Vec::new();
    for op in pushed {
        match op {
            Operation::InsertSubtree { nodes, parent, .. } if within.contains(parent) => {
                added.extend(nodes.first().map(|n| n.id));
            }
            Operation::DeleteNode { id } if within.contains(id) => deleted.push(*id),
            _ => {
                if let Some(id) = op.overwrites().filter(|i| within.contains(i))
                    && reset::field_key(op).is_some()
                {
                    written.entry(id).or_default().push(op.clone());
                }
            }
        }
    }
    let others: Vec<NodeId> = component::instances_by_main(after)
        .into_values()
        .flatten()
        .filter(|r| !ours.contains(r) && mains.iter().any(|m| reaches_main(after, *r, *m)))
        .collect();
    let mut out = Outcome::default();
    for r in others {
        let nodes = crate::build::subtree_nodes(after, &[r]);
        let mut follows = false;
        let mut keeps = false;
        for n in &nodes {
            if added.iter().any(|a| links_to(after, *n, *a)) {
                follows = true;
            }
            for (t, ops) in &written {
                if !links_to(after, *n, *t) {
                    continue;
                }
                let (Some(mine), Some(main_node)) = (after.get(*n), after.get(*t)) else {
                    continue;
                };
                let mine = reset::state_ops(mine);
                let theirs = reset::state_ops(main_node);
                for op in ops {
                    let key = reset::field_key(op);
                    let a = mine.iter().find(|o| reset::field_key(o) == key);
                    let b = theirs
                        .iter()
                        .find(|o| reset::field_key(o) == key)
                        .and_then(|o| o.retargeted(*n))
                        .map(|o| propagate::op_at(after, *n, o, propagate::ref_at_copy));
                    match a == b.as_ref() {
                        true => follows = true,
                        false => keeps = true,
                    }
                }
            }
        }
        if !deleted.is_empty() {
            let before_nodes = crate::build::subtree_nodes(before, &[r]);
            for n in before_nodes {
                if deleted.iter().any(|d| links_to(before, n, *d)) {
                    match after.get(n).is_some() {
                        true => keeps = true,
                        false => follows = true,
                    }
                }
            }
        }
        if keeps {
            out.kept += 1;
        } else if follows {
            out.follow += 1;
        }
    }
    out
}

/// [`outcome`] ahead of the commit: `ops` committed on a scratch document through
/// the passes a commit runs (`propagate::owed`). For a row's tooltip. The ids
/// the passes mint are a throwaway actor's, `actor` turned so they cannot meet
/// the session's.
pub fn predicted(doc: &Document, root: NodeId, ops: &[Operation], actor: u64) -> Outcome {
    let mut ids = IdSource::new(actor ^ 0x9E37_79B9_7F4A_7C15);
    let mut tx = Transaction(ops.to_vec());
    crate::propagate::owed(doc, &mut tx, &mut ids);
    let mut after = doc.clone();
    if after.apply_unchecked(&tx).is_err() {
        return Outcome::default();
    }
    outcome(doc, &after, root, ops)
}

/// Whether `id`'s chain of links passes through `target`.
fn links_to(doc: &Document, id: NodeId, target: NodeId) -> bool {
    let mut at = doc.get(id).and_then(|n| n.link);
    for _ in 0..64 {
        match at {
            Some(a) if a == target => return true,
            Some(a) => at = doc.get(a).and_then(|n| n.link),
            None => return false,
        }
    }
    false
}

/// Whether the instance root `r`'s chain of links reaches `main`.
fn reaches_main(doc: &Document, r: NodeId, main: NodeId) -> bool {
    links_to(doc, r, main)
}
