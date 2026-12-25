//! What verbs of every family read their arguments and answer by.

use super::*;

/// The layer named `id`, or [`OpError::NoSuchNode`].
pub(super) fn node<'d>(ctx: &Ctx<'d>, id: NodeId) -> Result<&'d crate::node::Node, VerbError> {
    ctx.doc
        .get(id)
        .ok_or(VerbError::Refused(OpError::NoSuchNode(id)))
}

/// The layers the `nodes` argument names, each checked to exist: a bulk paint
/// write drops a missing id, which would otherwise answer as done.
pub(super) fn existing_layers(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<Vec<NodeId>, VerbError> {
    let ids = a.layers(ctx.doc, "nodes")?;
    for id in &ids {
        node(ctx, *id)?;
    }
    Ok(ids)
}

/// Refuse `ids`, the `nodes` argument, unless one parent holds them all, naming the
/// first that another holds.
pub(super) fn one_parent(ctx: &Ctx<'_>, a: &Args<'_>, ids: &[NodeId]) -> Result<(), VerbError> {
    let mut parent = None;
    for id in ids {
        let p = node(ctx, *id)?.parent();
        if *parent.get_or_insert(p) != p {
            return Err(a.invalid(
                "nodes",
                format!(
                    "`{}` has another parent than the first; name layers of one parent",
                    id.to_wire()
                ),
            ));
        }
    }
    Ok(())
}

/// The shapes the `nodes` argument names, to be combined into one: refused, naming
/// the layer, for a kind with no outline to combine or a layer of another parent.
pub(super) fn combinable(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<Vec<NodeId>, VerbError> {
    let ids = a.nodes("nodes")?;
    for id in &ids {
        let kind = node(ctx, *id)?.kind();
        if matches!(
            kind,
            NodeKind::Artboard { .. }
                | NodeKind::Root
                | NodeKind::Text { .. }
                | NodeKind::Slice { .. }
        ) {
            return Err(a.invalid(
                "nodes",
                format!(
                    "`{}` is a {}, which has no outline to combine",
                    id.to_wire(),
                    kind.default_name().to_lowercase()
                ),
            ));
        }
    }
    one_parent(ctx, a, &ids)?;
    Ok(ids)
}

/// `tx` as the verb's edit, answered unchanged as `why` when it writes nothing,
/// so an agent is never told of a write that did not land.
pub(super) fn nothing_if_empty(tx: Transaction, why: &'static str) -> Result<Done, VerbError> {
    match tx.0.is_empty() {
        true => Err(VerbError::Unchanged(why)),
        false => Ok(Done::edit(tx)),
    }
}

/// The layers the `nodes` argument names, refused when none of them reaches a
/// layer that takes paint (`build::paint_targets`): an empty group, or slices,
/// would otherwise answer as done with nothing painted.
pub(super) fn painted(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<Vec<NodeId>, VerbError> {
    let ids = existing_layers(ctx, a)?;
    match build::paint_targets(ctx.doc, &ids).is_empty() {
        true => Err(a.invalid(
            "nodes",
            "none of them takes paint: a group passes paint to the shapes inside it, and holds none",
        )),
        false => Ok(ids),
    }
}

/// One op per layer of the `nodes` argument, built by `op`; a page is refused.
pub(super) fn each(
    doc: &Document,
    args: &Args<'_>,
    op: impl Fn(NodeId) -> Operation,
) -> Result<Done, VerbError> {
    Ok(Done::ops(
        args.layers(doc, "nodes")?.into_iter().map(op).collect(),
    ))
}

/// A paint list written whole, each position keeping the item id the node's own
/// list holds there.
pub(super) fn rekeyed<T>(ctx: &mut Ctx<'_>, own: &[Keyed<T>], values: Vec<T>) -> Vec<Keyed<T>> {
    rekey_by_position(own, values, &mut PastTheEnd::default(), ctx.ids)
}
