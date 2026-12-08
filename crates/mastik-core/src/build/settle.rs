//! The commit door's normalisation: the passes every edit the person makes runs
//! through between the door that asked for it and the history, in their one order,
//! and the styles and variables those passes cut where the edit wrote over them.

use super::*;
use crate::{IdSource, ItemId, VarId};

/// An edit as the commit door settled it.
#[derive(Debug)]
pub struct Settled {
    /// The edit with everything it owes: insets, ratios, flex holds, area names,
    /// the binding detaches, gradients, and what the components owe it.
    pub tx: Transaction,
    /// The layout items the edit set itself, before `keep_flex_sizes` added its
    /// holds, so a receipt can name only the ones the pass added.
    pub asked_items: Vec<NodeId>,
    /// The variables the binding passes cut where the edit wrote over a bound
    /// field, by name, sorted.
    pub cut_vars: Vec<String>,
    /// The styles the commit detached where the edit wrote over them, by name,
    /// sorted.
    pub cut_styles: Vec<String>,
}

/// Runs the commit door's passes over `tx` in their one order and reads what
/// they cut. The order matters at every step; each pass's comment says why it
/// stands where it does.
pub fn settle_edit(doc: &Document, res: &Resolved, ids: &mut IdSource, tx: Transaction) -> Settled {
    // **Every placement a tool writes is where it wants the layer drawn**, and
    // for a layer pinned by insets that has to become new insets — here, once,
    // rather than in every tool. Before the caller's no-op test, because the
    // conversion also recognises a pinned layer written back to where it is
    // drawn as changing nothing.
    let tx = keep_insets(doc, res, tx);
    // A layer holding an aspect ratio keeps its stored size to it — before
    // `keep_flex_sizes`, which must judge the sides the resize really changes:
    // a drag on the derived side's handle is a change of the other side.
    let tx = keep_ratios(doc, Some(res), tx);
    // The items this edit sets itself, so the receipt names only what
    // `keep_flex_sizes` added.
    let asked_items: Vec<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetLayoutItem { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    // A resized flex item keeps the size it was dragged to, and an in-flow item
    // its stored translation.
    let tx = keep_flex_sizes(doc, res, tx);
    // A grid's renamed or removed area is followed by the items naming it.
    let tx = keep_area_names(doc, tx);
    // Where the binding passes below start appending their detaches, so the
    // floating status can name the variables they cut.
    let asked_ops = tx.0.len();
    // A radius written over a bound corner detaches it — before `propagate`, so
    // a copy bound as its main was follows the detach as well as the radius.
    let tx = keep_corner_bindings(doc, tx);
    // A gap or a padding written over a bound slot, the same way.
    let tx = keep_spacing_bindings(doc, tx);
    // A flex direction or wrap written over its binding, which rides in the
    // layout and so is rewritten in place: the cut ones are read around it.
    let flows = flows_bound(&tx);
    let flows_from = tx.0.len();
    let tx = keep_flow_bindings(doc, tx);
    let flows_cut = flows_cut(doc, &tx, &flows, flows_from);
    // A visibility written over a bound layer.
    let tx = keep_visible_bindings(doc, tx);
    // An opacity written over a bound layer.
    let tx = keep_opacity_bindings(doc, tx);
    // A stroke's width written over its binding is rewritten in the list, not
    // appended, so the widths the pass cuts are read around it for the status.
    let widths_bound = stroke_widths_bound(&tx);
    let tx = keep_stroke_width_bindings(doc, tx);
    let widths_cut = stroke_widths_cut(doc, &tx, &widths_bound);
    // An effect's numbers, read around the pass the same way.
    let numbers_bound = effect_numbers_bound(&tx);
    let tx = keep_effect_bindings(doc, tx);
    let numbers_cut = effect_numbers_cut(doc, &tx, &numbers_bound);
    // A width or a height written over a bound axis, or made computed by the
    // edit — after `keep_flex_sizes`, whose holds are among the layout writes it
    // reads.
    let tx = keep_size_bindings(doc, Some(res), tx);
    // A size limit written over its binding, rewritten in the item, so the
    // limits the pass cuts are read around it for the status.
    let limits = limits_bound(&tx);
    let tx = keep_limit_bindings(doc, tx);
    let limits_cut = limits_cut(doc, &tx, &limits);
    // A text's content or family written over its binding — before `propagate`,
    // whose `style::settle` writes a newly applied text style's family after this
    // has detached the binding it replaces.
    let tx = keep_text_bindings(doc, tx);
    // A box-sized layer's gradients follow its stored size — after the passes
    // that write sizes of their own (a detached binding's literal). `owed` runs
    // it again for the sizes copies follow.
    let mut tx = crate::paint_box::keep_gradients(doc, tx);
    // What the components owe the edit — a swap's rewrite, a main's structure
    // and fields reaching its instances, the links and variant names settled —
    // in the one order the core tests pin (`propagate::owed`'s doc).
    let user = tx.0.len();
    crate::propagate::owed(doc, &mut tx, ids);
    let mut cut_vars = variables_detached(doc, &tx, asked_ops, user);
    for name in widths_cut
        .into_iter()
        .chain(numbers_cut)
        .chain(limits_cut)
        .chain(flows_cut)
    {
        if !cut_vars.contains(&name) {
            cut_vars.push(name);
        }
    }
    cut_vars.sort();
    let cut_styles = styles_detached(doc, &tx, user);
    Settled {
        tx,
        asked_items,
        cut_vars,
        cut_styles,
    }
}

/// The styles the commit detached where the edit wrote over them, by name.
/// Empty when the edit itself detached something — the capsule's *Detach* and
/// the `⋯` menu's are asked for, and say nothing. `user` is how many of `tx`'s
/// operations the edit wrote before `owed`.
pub fn styles_detached(doc: &Document, tx: &Transaction, user: usize) -> Vec<String> {
    use crate::style::binds_slot;
    let asked = tx.0[..user.min(tx.0.len())]
        .iter()
        .any(|op| matches!(binds_slot(op), Some((_, _, None))));
    if asked {
        return Vec::new();
    }
    // A swap's rewrite of the copy it swaps is the swap the user picked, not a
    // detach: a copy following an unstyled main now has no style to keep.
    let swapped: Vec<NodeId> = tx.0[..user.min(tx.0.len())]
        .iter()
        .filter_map(|op| match op {
            Operation::SetSwap { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let swapped = subtree_nodes(doc, &swapped);
    let mut names: Vec<String> = tx.0[user.min(tx.0.len())..]
        .iter()
        .filter_map(|op| match binds_slot(op) {
            Some((id, slot, None)) if !swapped.contains(&id) => doc.get(id)?.styles().get(slot),
            _ => None,
        })
        .filter_map(|s| doc.styles().get(s).map(|s| s.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The variables the binding passes cut where the edit wrote over a bound
/// field — a gap, a padding, a radius, a visibility, a size, a text's content or
/// family, an opacity — read off the `Set*Vars` the passes append between `from`
/// and `to` (`keep_corner_bindings` and its siblings each push rather than
/// rewrite), against the bindings the document holds. Empty when the edit itself
/// set a binding of those kinds, as [`styles_detached`]' asked-for detach is.
fn variables_detached(doc: &Document, tx: &Transaction, from: usize, to: usize) -> Vec<String> {
    // Each slot's binding before the op and after it.
    type Slots = Vec<(Option<VarId>, Option<VarId>)>;
    // A binding op's node and the slots it writes, `None` for an op of
    // another kind.
    let slots = |op: &Operation| -> Option<(NodeId, Slots)> {
        let node = |id: &NodeId| doc.get(*id);
        Some(match op {
            Operation::SetCornerVars { id, vars } => {
                let had = node(id)?.corner_vars();
                (*id, had.iter().copied().zip(vars.iter().copied()).collect())
            }
            Operation::SetSpacingVars { id, vars } => {
                let had = node(id)?.spacing_vars();
                (*id, had.iter().copied().zip(vars.iter().copied()).collect())
            }
            Operation::SetVisibleVar { id, var } => (*id, vec![(node(id)?.visible_var(), *var)]),
            Operation::SetOpacityVar { id, var } => (*id, vec![(node(id)?.opacity_var(), *var)]),
            Operation::SetSizeVars { id, vars } => {
                let had = node(id)?.size_vars();
                (*id, had.iter().copied().zip(vars.iter().copied()).collect())
            }
            Operation::SetTextVars { id, vars } => {
                let had = node(id)?.text_vars();
                (*id, had.iter().copied().zip(vars.iter().copied()).collect())
            }
            _ => return None,
        })
    };
    let (from, to) = (from.min(tx.0.len()), to.min(tx.0.len()));
    if tx.0[..from].iter().any(|op| slots(op).is_some()) {
        return Vec::new();
    }
    let table = doc.variables();
    let mut names: Vec<String> = tx.0[from..to.max(from)]
        .iter()
        .filter_map(slots)
        .flat_map(|(_, s)| s)
        .filter_map(|(had, now)| match (had, now) {
            (Some(v), None) => table.get(v).map(|x| x.name.clone()),
            _ => None,
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every stroke `tx` writes with its width bound, as (layer, stroke, variable)
/// — read before `keep_stroke_width_bindings`, which rewrites a cut binding
/// inside the list rather than appending an op.
fn stroke_widths_bound(tx: &Transaction) -> Vec<(NodeId, ItemId, VarId)> {
    tx.0.iter()
        .filter_map(|op| match op {
            Operation::SetStrokes { id, strokes } => Some((*id, strokes)),
            _ => None,
        })
        .flat_map(|(id, strokes)| {
            strokes
                .iter()
                .filter_map(move |s| s.width_var.map(|v| (id, s.id, v)))
        })
        .collect()
}

/// The variables `bound`'s strokes lost in `tx`, the pass run — each a width
/// the edit wrote over its binding, by name. A stroke the edit itself unbinds
/// never enters `bound`, so it is not said.
fn stroke_widths_cut(
    doc: &Document,
    tx: &Transaction,
    bound: &[(NodeId, ItemId, VarId)],
) -> Vec<String> {
    let table = doc.variables();
    let mut names: Vec<String> = bound
        .iter()
        .filter(|(id, item, _)| {
            tx.0.iter().any(|op| match op {
                Operation::SetStrokes { id: n, strokes } if n == id => strokes
                    .iter()
                    .any(|s| s.id == *item && s.width_var.is_none()),
                _ => false,
            })
        })
        .filter_map(|(_, _, v)| table.get(*v).map(|x| x.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every flex direction or wrap `tx` writes bound, as (layer, slot, variable) —
/// [`stroke_widths_bound`]' twin for `keep_flow_bindings`.
fn flows_bound(tx: &Transaction) -> Vec<(NodeId, usize, VarId)> {
    tx.0.iter()
        .filter_map(|op| match op {
            Operation::SetDisplay {
                id,
                display: Some(crate::container::Display::Flex(f)),
            } => Some((*id, f.flow_vars())),
            _ => None,
        })
        .flat_map(|(id, vars)| {
            vars.into_iter()
                .enumerate()
                .filter_map(move |(k, v)| v.map(|v| (id, k, v)))
        })
        .collect()
}

/// The variables `bound`'s directions and wraps lost in `tx`, the pass run —
/// [`stroke_widths_cut`]'s twin — and those the pass's own writes from op `from`
/// on cut from the stored layout.
fn flows_cut(
    doc: &Document,
    tx: &Transaction,
    bound: &[(NodeId, usize, VarId)],
    from: usize,
) -> Vec<String> {
    use crate::container::Display;
    let table = doc.variables();
    let appended = tx.0.get(from..).unwrap_or_default().iter().flat_map(|op| {
        let (id, now) = match op {
            Operation::SetDisplay {
                id,
                display: Some(Display::Flex(f)),
            } => (*id, f.flow_vars()),
            _ => return Vec::new(),
        };
        let had = match doc.get(id).and_then(|n| n.display()) {
            Some(Display::Flex(f)) => f.flow_vars(),
            _ => [None; 2],
        };
        (0..2)
            .filter(|k| now[*k].is_none())
            .filter_map(|k| had[k])
            .collect()
    });
    let mut names: Vec<String> = bound
        .iter()
        .filter(|(id, k, _)| {
            tx.0.iter().any(|op| match op {
                Operation::SetDisplay {
                    id: n,
                    display: Some(Display::Flex(f)),
                } if n == id => f.flow_vars()[*k].is_none(),
                _ => false,
            })
        })
        .map(|(_, _, v)| *v)
        .chain(appended)
        .filter_map(|v| table.get(v).map(|x| x.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every size limit `tx` writes bound, as (layer, slot, variable) —
/// [`stroke_widths_bound`]' twin for `keep_limit_bindings`.
fn limits_bound(tx: &Transaction) -> Vec<(NodeId, usize, VarId)> {
    tx.0.iter()
        .filter_map(|op| match op {
            Operation::SetLayoutItem { id, item } => Some((*id, item.limit_vars)),
            _ => None,
        })
        .flat_map(|(id, vars)| {
            vars.into_iter()
                .enumerate()
                .filter_map(move |(k, v)| v.map(|v| (id, k, v)))
        })
        .collect()
}

/// The variables `bound`'s limits lost in `tx`, the pass run —
/// [`stroke_widths_cut`]'s twin.
fn limits_cut(doc: &Document, tx: &Transaction, bound: &[(NodeId, usize, VarId)]) -> Vec<String> {
    let table = doc.variables();
    let mut names: Vec<String> = bound
        .iter()
        .filter(|(id, k, _)| {
            tx.0.iter().any(|op| match op {
                Operation::SetLayoutItem { id: n, item } if n == id => {
                    item.limit_vars[*k].is_none()
                }
                _ => false,
            })
        })
        .filter_map(|(_, _, v)| table.get(*v).map(|x| x.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every effect number `tx` writes bound, as (layer, effect, slot, variable) —
/// [`stroke_widths_bound`]' twin for `keep_effect_bindings`.
fn effect_numbers_bound(tx: &Transaction) -> Vec<(NodeId, ItemId, usize, VarId)> {
    tx.0.iter()
        .filter_map(|op| match op {
            Operation::SetEffects { id, effects } => Some((*id, effects)),
            _ => None,
        })
        .flat_map(|(id, effects)| {
            effects
                .iter()
                .flat_map(move |e| (0..4).filter_map(move |k| e.vars[k].map(|v| (id, e.id, k, v))))
        })
        .collect()
}

/// The variables `bound`'s effect numbers lost in `tx`, the pass run —
/// [`stroke_widths_cut`]'s twin.
fn effect_numbers_cut(
    doc: &Document,
    tx: &Transaction,
    bound: &[(NodeId, ItemId, usize, VarId)],
) -> Vec<String> {
    let table = doc.variables();
    let mut names: Vec<String> = bound
        .iter()
        .filter(|(id, item, slot, _)| {
            tx.0.iter().any(|op| match op {
                Operation::SetEffects { id: n, effects } if n == id => effects
                    .iter()
                    .any(|e| e.id == *item && e.vars[*slot].is_none()),
                _ => false,
            })
        })
        .filter_map(|(_, _, _, v)| table.get(*v).map(|x| x.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}
