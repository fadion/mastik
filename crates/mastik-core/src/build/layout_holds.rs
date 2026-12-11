//! What a layout holds through an edit: flex and grid items keeping the size
//! they were resized to, drops and drags that reorder or re-place an item in its
//! container, stretched items kept stretched, and pinned layers' insets.

use crate::document::Document;
use crate::id::NodeId;
use crate::node::NodeKind;
use crate::op::{Operation, Transaction};
use crate::resolve::Resolved;
use kurbo::{Affine, Point, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{baked_ops, keep_size_bindings, keep_text_bindings};

/// `tx` with each resized flex item's properties set so the size it was resized
/// to holds ("set width and stop growth").
///
/// A resize changing an in-flow item's main-axis size also writes `flex-grow: 0`,
/// `flex-shrink: 0` and `flex-basis: auto`; one changing the cross size of an item
/// drawn stretched ([`stretched_across`]) writes `align-self: start`, or `end` when
/// it held the cross end edge. A kind the layout never sizes holds nothing, and a
/// layer whose item properties the transaction sets itself is left alone. A size on
/// a `%` or `fit-content` axis is set back to `auto`.
///
/// The item half is [`flex_holds`], which the gesture preview applies too; this
/// adds [`kept_flow_translations`], which the preview must not, and which can empty
/// a transaction. Run beside [`keep_insets`].
pub fn keep_flex_sizes(doc: &Document, res: &Resolved, tx: Transaction) -> Transaction {
    let holds = flex_holds(doc, res, &tx);
    let mut out = kept_flow_translations(doc, tx);
    out.0.extend(holds);
    out
}

/// The `SetLayoutItem`s that make `tx`'s resizes hold — [`keep_flex_sizes`]' rules
/// for growth, `align-self` and size keywords, and in a grid both self-alignments
/// ([`grid_resize_held`]), and nothing else — in id order.
///
/// Split out so the gesture preview (`RenderOverrides`' `flex_relayout`) applies
/// them, or a stretched item dragged shorter is stretched back every frame. The
/// preview must not take [`kept_flow_translations`] too: that drops a move's
/// translation, and a move is what the preview draws.
pub fn flex_holds(doc: &Document, res: &Resolved, tx: &Transaction) -> Vec<Operation> {
    use crate::container::{self, Display, LayoutView};
    let view = crate::resolve::DocView(doc);
    let explicit: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetLayoutItem { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let mut items: FxHashMap<NodeId, crate::container::LayoutItem> = FxHashMap::default();
    for op in &tx.0 {
        let Operation::SetGeometry { id, geometry } = op else {
            continue;
        };
        // Never a vault node, which a kit update writes exactly as published.
        if !geometry.resizes() || explicit.contains(id) || doc.in_vault(*id) {
            continue;
        }
        let Some(used) = res.used_kind(doc, *id) else {
            continue;
        };
        let Some(now) = crate::geometry::local_bounds(used, None) else {
            continue;
        };
        let Some(then) = geometry
            .applied_to(used)
            .and_then(|k| crate::geometry::local_bounds(&k, None))
        else {
            continue;
        };
        let item = *items.entry(*id).or_insert_with(|| view.item(*id));
        let mut item = sized_in_px(item, now.size(), then.size());
        if container::parent_lays_out(&view, *id)
            && container::in_flow(&view, *id)
            && let Some(display) = view.parent(*id).and_then(|p| view.display(p))
        {
            // Where the box was and where the tool wants it, in the parent's space.
            let was = res.used_local(doc, *id).unwrap_or(Affine::IDENTITY);
            let to = written_transform(tx, *id).unwrap_or(was);
            let edges = resized_edges((was, now), (to, then));
            item = match &*display {
                // A path is not stretched, so there is no size to take back.
                Display::Flex(_) if !container::can_stretch(used) => item,
                Display::Flex(flex) => {
                    let from_start = resized_from_cross_start(flex, edges);
                    let stretched = stretched_across(flex, &view.item(*id), used, false);
                    held(flex, item, now.size(), then.size(), from_start, stretched)
                }
                Display::Grid(grid) => grid_resize_held(
                    grid,
                    item,
                    container::is_replaced(&view, *id),
                    (now.size(), then.size()),
                    (edges[0].0, edges[1].0),
                ),
            };
        }
        items.insert(*id, item);
    }
    let mut ids: Vec<(NodeId, crate::container::LayoutItem)> = items
        .into_iter()
        .filter(|(id, item)| doc.get(*id).is_some_and(|n| n.item() != item))
        .collect();
    ids.sort_by_key(|(id, _)| *id);
    ids.into_iter()
        .map(|(id, item)| Operation::SetLayoutItem { id, item })
        .collect()
}

/// The last transform `tx` writes for `id`, if it writes one.
fn written_transform(tx: &Transaction, id: NodeId) -> Option<Affine> {
    tx.0.iter().rev().find_map(|op| match op {
        Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
        _ => None,
    })
}

/// Whether a resize of an item laid out by `flex` kept its cross-axis end edge and
/// moved its start (a row's item dragged by its top), read off `edges`,
/// [`resized_edges`]' physical answer, through the flow.
///
/// Decides between `align-self: flex-start` and `flex-end` when a resize releases a
/// stretch, so the item does not jump to the other side of its line. `wrap-reverse`
/// swaps cross-start and cross-end. Every other resize answers `false`.
fn resized_from_cross_start(flex: &crate::container::Flex, edges: [(bool, bool); 2]) -> bool {
    let [across, down] = edges;
    let (low_moved, high_moved) = if flex.direction.is_row() {
        down
    } else {
        across
    };
    match flex.wrap {
        crate::container::FlexWrap::WrapReverse => high_moved,
        _ => low_moved,
    }
}

/// For each physical axis (across, then down), whether a resize moved the box's
/// low edge and held its high one (left or top dragged), and whether it did the
/// reverse. `was` and `now` are the box in its own space with the placing local
/// transform. About the centre both answers are `false`.
///
/// Flex reads one axis through its flow ([`resized_from_cross_start`]); grid reads
/// both, physically, having no reversal.
fn resized_edges(was: (Affine, kurbo::Rect), now: (Affine, kurbo::Rect)) -> [(bool, bool); 2] {
    let a = was.0.transform_rect_bbox(was.1);
    let b = now.0.transform_rect_bbox(now.1);
    // "Held" means to within rounding: the anchor goes through a product of transforms.
    let held = |p: f64, q: f64| (p - q).abs() < 1e-6;
    let axis = |lo: (f64, f64), hi: (f64, f64)| {
        (
            held(hi.0, hi.1) && !held(lo.0, lo.1),
            held(lo.0, lo.1) && !held(hi.0, hi.1),
        )
    };
    [
        axis((a.x0, b.x0), (a.x1, b.x1)),
        axis((a.y0, b.y0), (a.y1, b.y1)),
    ]
}

/// `item` with a released stretch aligned on whichever axes a resize from `from`
/// to `to` changed, in a container laid out by `grid`, [`held`]'s for grid: a
/// stretch that would undo the resize becomes `start`, or `end` when the resize
/// moved the axis's low edge and held its high one (`low_moved`, across then down).
///
/// "Stretched" is the resolved alignment (the item's own, else the container's);
/// under `normal` a box stretches and a replaced item does not.
fn grid_resize_held(
    grid: &crate::container::Grid,
    mut item: crate::container::LayoutItem,
    replaced: bool,
    (from, to): (kurbo::Size, kurbo::Size),
    low_moved: (bool, bool),
) -> crate::container::LayoutItem {
    use crate::container::AlignItems;
    let release = |own: &mut Option<AlignItems>, items: Option<AlignItems>, low: bool| {
        let stretched = match own.or(items) {
            Some(a) => a == AlignItems::Stretch,
            None => !replaced,
        };
        if stretched {
            *own = Some(if low {
                AlignItems::End
            } else {
                AlignItems::Start
            });
        }
    };
    if (from.width - to.width).abs() > 1e-9 {
        release(&mut item.justify_self, grid.justify_items, low_moved.0);
    }
    if (from.height - to.height).abs() > 1e-9 {
        release(&mut item.align_self, grid.align_items, low_moved.1);
    }
    item
}

/// `tx` with every `SetTransform` on an in-flow flex item keeping the item's
/// stored translation: its new rotation, skew and flip taken, its position not. A
/// grid item too, since [`is_flex_item`] answers for any layout.
///
/// Tools write where they want a layer drawn, and for an in-flow item that is not
/// where it is drawn: a left- or top-handle resize or a pivot rotation composes on
/// the item's used transform (its slot), so the write would land the item at the
/// slot's translation once the layout is taken away. Kept here, once, rather than
/// in every tool.
///
/// Not when the same transaction takes the item out of the flow (a reparent,
/// delete, insets, hiding, making it a mask, or its parent's layout changing):
/// then the transform is where it will be drawn, and it stands.
fn kept_flow_translations(doc: &Document, tx: Transaction) -> Transaction {
    let leaves: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::Reparent { id, .. }
                | Operation::DeleteNode { id }
                | Operation::SetInsets { id, .. }
                | Operation::SetVisible { id, .. }
                | Operation::SetMask { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let relaid: FxHashSet<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::SetDisplay { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    // A write left changing nothing is dropped rather than kept as a no-op step.
    let ops =
        tx.0.into_iter()
            .filter_map(|op| match op {
                // Never a vault node: a kit update's translation is the kit's.
                Operation::SetTransform { id, transform }
                    if is_flex_item(doc, id)
                        && !doc.in_vault(id)
                        && !leaves.contains(&id)
                        && !doc
                            .get(id)
                            .and_then(|n| n.parent())
                            .is_some_and(|p| relaid.contains(&p)) =>
                {
                    let stored = doc.get(id).map_or(transform, |n| n.transform());
                    let kept = transform.with_translation(stored.translation());
                    (kept.as_coeffs() != stored.as_coeffs()).then_some(Operation::SetTransform {
                        id,
                        transform: kept,
                    })
                }
                op => Some(op),
            })
            .collect();
    Transaction(ops)
}

/// `item` with `width` and `height` back at `auto` on whichever axes a resize from
/// `from` to `to` changed — [`keep_flex_sizes`]' px rule, for a kind whose stored
/// size is its CSS size, so `auto` is the size the resize wrote.
fn sized_in_px(
    mut item: crate::container::LayoutItem,
    from: kurbo::Size,
    to: kurbo::Size,
) -> crate::container::LayoutItem {
    use crate::container::Dimension;
    if (from.width - to.width).abs() > 1e-9 {
        item.width = Dimension::Auto;
    }
    if (from.height - to.height).abs() > 1e-9 {
        item.height = Dimension::Auto;
    }
    item
}

/// Whether a flex item with `item` and `kind` is drawn stretched across its line:
/// the question [`held`] asks before releasing a stretch.
///
/// The keyword is not enough: CSS stretches only an item whose cross size is
/// `auto`, and a frame's `auto` is its stored size, definite and never stretched.
/// A kind with no size to stretch ([`crate::container::can_stretch`]) is never
/// stretched, and a group is only when it has a layout of its own.
pub(super) fn stretched_across(
    flex: &crate::container::Flex,
    item: &crate::container::LayoutItem,
    kind: &NodeKind,
    laid: bool,
) -> bool {
    use crate::container::{AlignItems, Dimension};
    let across = if flex.direction.is_row() {
        item.height
    } else {
        item.width
    };
    item.align_self.unwrap_or(flex.align_items) == AlignItems::Stretch
        && across == Dimension::Auto
        && match kind {
            NodeKind::Artboard { .. } => false,
            NodeKind::Group => laid,
            k => crate::container::can_stretch(k),
        }
}

/// `item` with growth stopped on whichever axes a resize from `from` to `to`
/// changed, in a container laid out by `flex` — [`keep_flex_sizes`]' rule, spelled
/// once for it and for [`sized_flex_item`]. A released stretch aligns to the end
/// when `from_start` ([`resized_from_cross_start`]) and to the start otherwise;
/// `stretched` is whether there was one to release ([`stretched_across`], asked
/// before the resize).
///
/// A main-axis resize clears `flex-basis` too: the basis decides the main size
/// before growth does. A px `min-` or `max-` is kept and clamps the resize.
fn held(
    flex: &crate::container::Flex,
    mut item: crate::container::LayoutItem,
    from: kurbo::Size,
    to: kurbo::Size,
    from_start: bool,
    stretched: bool,
) -> crate::container::LayoutItem {
    use crate::container::{AlignItems, Dimension};
    let dw = (from.width - to.width).abs() > 1e-9;
    let dh = (from.height - to.height).abs() > 1e-9;
    let (main_changed, cross_changed) = if flex.direction.is_row() {
        (dw, dh)
    } else {
        (dh, dw)
    };
    if main_changed {
        item.grow = 0.0;
        item.shrink = 0.0;
        item.basis = Dimension::Auto;
    }
    if cross_changed && stretched {
        item.align_self = Some(match from_start {
            true => AlignItems::End,
            false => AlignItems::Start,
        });
    }
    item
}

/// The flex-item properties that make a **group with a layout** `size` — the
/// resize of a box that has no size field of its own.
///
/// Its box is `width`/`height` on its [`crate::container::LayoutItem`], `auto`
/// until set. A resize writes them in px, each only if changed, and stops its
/// growth here because [`keep_flex_sizes`] leaves a transaction's own
/// `SetLayoutItem` alone. `to` is the local transform the same edit writes, if
/// any; it tells a released stretch which edge to keep. `None` when `id` is not a
/// group with a layout, or nothing changes.
pub fn sized_flex_item(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    size: kurbo::Size,
    to: Option<Affine>,
) -> Option<crate::container::LayoutItem> {
    use crate::container::{self, Dimension, Display, LayoutView};
    let node = doc.get(id)?;
    if !matches!(node.kind(), NodeKind::Group) || node.display().is_none() {
        return None;
    }
    let mut item = *node.item();
    // Only the axes the resize changed, so a side handle on a group that hugs its
    // height keeps it hugging. With no box to compare against, both.
    let now = res.used_frame(id);
    let changed = |was: Option<f64>, to: f64| was.is_none_or(|w| (w - to).abs() > 1e-9);
    if changed(now.map(|n| n.width), size.width) {
        item.width = Dimension::Px(size.width);
    }
    if changed(now.map(|n| n.height), size.height) {
        item.height = Dimension::Px(size.height);
    }
    let view = crate::resolve::DocView(doc);
    if container::parent_lays_out(&view, id)
        && container::in_flow(&view, id)
        && let Some(display) = node.parent().and_then(|p| view.display(p))
        && let Some(now) = now
    {
        let was = res.used_local(doc, id).unwrap_or(Affine::IDENTITY);
        let edges = resized_edges(
            (was, kurbo::Rect::from_origin_size(kurbo::Point::ZERO, now)),
            (
                to.unwrap_or(was),
                kurbo::Rect::from_origin_size(kurbo::Point::ZERO, size),
            ),
        );
        item = match &*display {
            Display::Flex(flex) => held(
                flex,
                item,
                now,
                size,
                resized_from_cross_start(flex, edges),
                stretched_across(flex, node.item(), node.kind(), true),
            ),
            // A group with a layout is a box, never replaced.
            Display::Grid(grid) => {
                grid_resize_held(grid, item, false, (now, size), (edges[0].0, edges[1].0))
            }
        };
    }
    (item != *node.item()).then_some(item)
}

/// The `Reorder` that dragging the flex item `id` by the world-space `delta`
/// asks for — where in its container's flow its centre now falls.
///
/// A drag inside a flex container is a reorder, not a move: an in-flow item is
/// placed by its container, so a dropped translation is undone by the next layout
/// pass. The dragged box's centre is read against every other in-flow sibling's
/// used box in reading order, by laid line then along it ([`flow_index`]).
/// `row-reverse` and `column-reverse` read the main axis backwards; `wrap-reverse`
/// needs nothing of its own.
///
/// The result is an index into the child list with `id` taken out, which is what
/// `Reorder` means. `None` when `id` is not an in-flow flex item, or would land
/// where it is.
pub fn flex_reorder(doc: &Document, res: &Resolved, id: NodeId, delta: Vec2) -> Option<Operation> {
    if !is_flex_item(doc, id) {
        return None;
    }
    let parent = doc.get(id)?.parent()?;
    let others: Vec<NodeId> = doc
        .get(parent)?
        .children()
        .iter()
        .copied()
        .filter(|c| *c != id)
        .collect();
    let at = res.world_bounds(id)?.center() + delta;
    let (index, place) = flow_index(doc, res, parent, &others, at)?;
    // Where it lands in the flow, not the child list, decides whether it moved, or
    // a pinned sibling after the item would make a nudge reorder.
    let view = crate::resolve::DocView(doc);
    let was = others
        .iter()
        .take(doc.get(parent)?.children().iter().position(|c| *c == id)?)
        .filter(|c| crate::container::in_flow(&view, **c))
        .count();
    (place != was).then_some(Operation::Reorder { id, index })
}

/// [`flex_reorder`] for several items of one flex container dragged together: they
/// move as a block to where the block's centre (the union of their drawn boxes)
/// falls, keeping their order. `None` unless every one of `ids` is an in-flow item
/// of the same container; otherwise the `Reorder`s that turn the child list into
/// the new one, empty when the block lands where it is.
///
/// The ops are derived by walking the target order and moving whatever is out of
/// place into it; placing each dragged item at its final index in turn is wrong.
pub fn flex_reorder_many(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    delta: Vec2,
) -> Option<Vec<Operation>> {
    let first = *ids.first()?;
    let parent = doc.get(first)?.parent()?;
    if ids
        .iter()
        .any(|id| !is_flex_item(doc, *id) || doc.get(*id).and_then(|n| n.parent()) != Some(parent))
    {
        return None;
    }
    let children = doc.get(parent)?.children().to_vec();
    let block: Vec<NodeId> = children
        .iter()
        .copied()
        .filter(|c| ids.contains(c))
        .collect();
    let others: Vec<NodeId> = children
        .iter()
        .copied()
        .filter(|c| !ids.contains(c))
        .collect();
    let at = ids
        .iter()
        .filter_map(|id| res.world_bounds(*id))
        .reduce(|a, b| a.union(b))?
        .center()
        + delta;
    let (index, _) = flow_index(doc, res, parent, &others, at)?;
    let mut target = others;
    for (k, id) in block.iter().enumerate() {
        target.insert(index + k, *id);
    }
    // The flow order unchanged is no reorder, whatever the child list says: an
    // out-of-flow sibling between members would be pulled out.
    let view = crate::resolve::DocView(doc);
    let flow = |list: &[NodeId]| -> Vec<NodeId> {
        list.iter()
            .copied()
            .filter(|c| crate::container::in_flow(&view, *c))
            .collect()
    };
    if flow(&target) == flow(&children) {
        return Some(Vec::new());
    }
    let mut now = children;
    let mut ops = Vec::new();
    for (i, id) in target.iter().enumerate() {
        if now[i] != *id {
            let from = now.iter().position(|c| c == id)?;
            now.remove(from);
            now.insert(i, *id);
            ops.push(Operation::Reorder { id: *id, index: i });
        }
    }
    Some(ops)
}

/// Where in `parent`'s child list — `others`, the list with the dragged taken
/// out — a dragged box whose centre is at world `at` lands: [`flex_reorder`]'s
/// reading-order rule, shared with [`flex_reorder_many`]. Answers the child-list
/// index and the place in the flow (in-flow siblings before it), which says
/// whether anything moved.
///
/// The lines are the laid lines, read off the flow: a new line starts where an
/// in-flow sibling's main-axis start runs back behind the end of the one before it,
/// and a line's cross extent is the union of its items'. A `nowrap` row is one
/// line, and `wrap-reverse` needs no arm. The dragged centre's line is the one
/// whose band holds it, else the nearest; it lands after every earlier line and
/// among that line's items by main-axis centre. Asking each sibling's own cross
/// extent instead misreads items of different heights as different lines.
fn flow_index(
    doc: &Document,
    res: &Resolved,
    parent: NodeId,
    others: &[NodeId],
    at: Point,
) -> Option<(usize, usize)> {
    use crate::container::{self, Display, FlexDirection};
    let view = crate::resolve::DocView(doc);
    // A grid's drop writes lines rather than reordering.
    let Display::Flex(flex) = doc.get(parent)?.display()? else {
        return None;
    };
    // A flattened container has no place to read the pointer in.
    let to_parent = res
        .world_transform(parent)
        .filter(|t| crate::limits::affine_is_invertible(*t))?
        .inverse();
    let at = to_parent * at;
    let reversed = matches!(
        flex.direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );
    let row = flex.direction.is_row();
    let (at_main, at_cross) = main_cross(flex.direction, at);
    // Each in-flow sibling's index in `others`, main extent and centre, cross extent.
    type Span = (f64, f64);
    let items: Vec<(usize, Span, f64, Span)> = (0..others.len())
        .filter(|i| container::in_flow(&view, others[*i]))
        .filter_map(|i| {
            let s = others[i];
            // The slot, not the drawn box: an item turns about its slot's centre,
            // and a turned item's bounds overhanging its neighbours' would split
            // its line.
            let bx = crate::query::local_box(doc, res, s)
                .zip(res.used_local(doc, s))
                .map(|(b, t)| {
                    let centre = crate::geometry::transform_rect(t, b).center();
                    kurbo::Rect::from_center_size(centre, b.size())
                })?;
            let (main, cross) = if row {
                ((bx.x0, bx.x1), (bx.y0, bx.y1))
            } else {
                ((bx.y0, bx.y1), (bx.x0, bx.x1))
            };
            Some((i, main, (main.0 + main.1) / 2.0, cross))
        })
        .collect();
    // The lines, as runs of `items`: a new one where the main axis runs back.
    let mut lines: Vec<(usize, usize, (f64, f64))> = Vec::new();
    for (k, (_, main, _, cross)) in items.iter().enumerate() {
        let wraps = k > 0
            && {
                let prev = items[k - 1].1;
                if reversed {
                    main.1 > prev.0 + 1e-6
                } else {
                    main.0 < prev.1 - 1e-6
                }
            }
            && flex.wrap != container::FlexWrap::NoWrap;
        match lines.last_mut() {
            Some((_, end, band)) if !wraps => {
                *end = k + 1;
                *band = (band.0.min(cross.0), band.1.max(cross.1));
            }
            _ => lines.push((k, k + 1, *cross)),
        }
    }
    // The line whose band holds the centre, else the nearest.
    let distance = |band: (f64, f64)| (band.0 - at_cross).max(at_cross - band.1).max(0.0);
    let before = match lines
        .iter()
        .min_by(|a, b| distance(a.2).total_cmp(&distance(b.2)))
    {
        Some(&(start, end, _)) => {
            start
                + items[start..end]
                    .iter()
                    .filter(|(_, _, centre, _)| {
                        if reversed {
                            *centre > at_main
                        } else {
                            *centre < at_main
                        }
                    })
                    .count()
        }
        None => 0,
    };
    let index = match items.get(before) {
        Some((i, ..)) => *i,
        None => items.last().map_or(0, |(i, ..)| i + 1),
    };
    Some((index, before))
}

/// The operation dragging the laid-out item `id` by the world-space `delta`
/// commits, **whatever its container's layout** — a flex item's `Reorder`
/// ([`flex_reorder`]), a grid item's new lines ([`grid_drop`]). `None` where it
/// lands where it was, or `id` is not an item of either. The app's one door, so a
/// drag need not know which layout it is in.
pub fn layout_drop(doc: &Document, res: &Resolved, id: NodeId, delta: Vec2) -> Option<Operation> {
    use crate::container::Display;
    match doc.get(doc.get(id)?.parent()?)?.display()? {
        Display::Flex(_) => flex_reorder(doc, res, id, delta),
        Display::Grid(_) => grid_drop(doc, res, id, delta),
    }
}

/// The committed document's grid container `id` as its pass lays it: its tracks
/// and items' areas ([`crate::container::laid_grid`]). The public door, for tests;
/// the canvas reads the preview's (`RenderOverrides::laid_grid`), and a drop lays
/// through the committed geometry ([`drop_grid`]). Laid through the stored
/// document, so a grid pinned in a parent drawn at another size is laid at the
/// stored size.
pub fn laid_grid(doc: &Document, id: NodeId) -> Option<crate::container::LaidGrid> {
    crate::container::laid_grid(&crate::resolve::DocView(doc), id)
}

/// The grid container `id` as a drop into it is aimed against: laid through the
/// committed geometry, so a pinned grid is laid at the width it is drawn at.
/// [`grid_drop_many`]'s grid and the one the canvas draws under a moved item, so
/// the cell drawn under the pointer is the cell the drop writes.
pub fn drop_grid(doc: &Document, res: &Resolved, id: NodeId) -> Option<crate::container::LaidGrid> {
    crate::container::laid_grid(&crate::resolve::CommittedView { doc, res }, id)
}

/// The `SetLayoutItem` that dragging the grid item `id` by the world-space
/// `delta` commits: explicit lines for the cell its centre is dropped on (every
/// drop writes lines, so an auto-placed item becomes explicitly placed).
///
/// The drag moves the item's area by as many tracks as its centre crossed on each
/// axis, read against the laid tracks ([`crate::container::laid_grid`]), so an item
/// spanning two columns keeps both. The span keeps the author's spelling: an end
/// given as a line moves with the start, a span stays a span, and a one-track area
/// is `start / auto`. A drop lands its whole area on tracks the grid already has;
/// an area in a leading implicit track keeps the negative line that names it
/// ([`grid_drop_many`]).
///
/// `None` when the centre stays in its tracks on both axes, or `id` is not an
/// in-flow item of a grid.
pub fn grid_drop(doc: &Document, res: &Resolved, id: NodeId, delta: Vec2) -> Option<Operation> {
    grid_drop_many(doc, res, &[id], delta)?.into_iter().next()
}

/// [`grid_drop`] for several items of one grid, dragged as a block: every item's
/// area moves by the same number of tracks, read off the centre of the block's
/// union box, so the arrangement is kept. A block pushed towards either end stops
/// there whole, so a two-wide item dropped on the last column lands on the last two
/// instead of hanging into an implicit track that `fr` sizes to nothing.
///
/// `Some` of no operations when the centre stays in its tracks; `None` when the
/// items are not all in-flow items of one grid. A block of one is [`grid_drop`].
pub fn grid_drop_many(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    delta: Vec2,
) -> Option<Vec<Operation>> {
    use crate::container::{self, GridLines, GridPlacement};
    let parent = doc.get(*ids.first()?)?.parent()?;
    if ids
        .iter()
        .any(|id| !is_flex_item(doc, *id) || doc.get(*id).and_then(|n| n.parent()) != Some(parent))
    {
        return None;
    }
    let grid = drop_grid(doc, res, parent)?;
    let areas: Vec<(NodeId, [i32; 4])> = ids
        .iter()
        .map(|id| Some((*id, grid.areas.iter().find(|(n, _)| n == id)?.1)))
        .collect::<Option<_>>()?;
    let to_parent = res.world_transform(parent)?.inverse();
    let centre = ids
        .iter()
        .filter_map(|id| res.world_bounds(*id))
        .reduce(|a, b| a.union(b))?
        .center();
    let (was, now) = (to_parent * centre, to_parent * (centre + delta));
    let shift = |tracks: &container::LaidTracks, a: f64, b: f64| -> Option<i32> {
        Some(tracks.index_at(b)? as i32 - tracks.index_at(a)? as i32)
    };
    // Stopped whole at either end of the laid tracks.
    let room = |by: i32, tracks: &container::LaidTracks, axis: usize| {
        let first = areas.iter().map(|(_, a)| a[axis]).min().unwrap_or(1);
        let last = areas.iter().map(|(_, a)| a[axis + 1]).max().unwrap_or(1);
        let end = tracks.line_of(tracks.spans.len().saturating_sub(1)) + 1;
        if by < 0 {
            by.max((tracks.line_of(0) - first).min(0))
        } else {
            by.min((end - last).max(0))
        }
    };
    let dc = room(shift(&grid.columns, was.x, now.x)?, &grid.columns, 0);
    let dr = room(shift(&grid.rows, was.y, now.y)?, &grid.rows, 2);
    if dc == 0 && dr == 0 {
        return Some(Vec::new());
    }
    // A line before the explicit grid's first has no positive number, so it is
    // written as the negative one (`p − (explicit + 2)`); clamping to 1 would move
    // an item on an axis the drag had not touched.
    let line = |n: i32, tracks: &container::LaidTracks| {
        let n = if n >= 1 {
            n
        } else {
            n - (i32::from(tracks.explicit) + 2)
        };
        GridPlacement::Line(n.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16)
    };
    let placed = |lines: GridLines, start: i32, end: i32, by: i32, tracks| -> GridLines {
        let span = (end - start).max(1);
        let to = start + by;
        GridLines {
            start: line(to, tracks),
            end: match lines.end {
                GridPlacement::Line(_) => line(to + span, tracks),
                _ if span > 1 => GridPlacement::Span(span as u16),
                _ => GridPlacement::Auto,
            },
        }
    };
    areas
        .into_iter()
        .map(|(id, area)| {
            let mut item = *doc.get(id)?.item();
            // An item placed by a named area is moved off it onto lines, both
            // ends written: the area's lines are what it was drawn by.
            if item.grid_area.take().is_some() {
                let line = |n: i32| GridPlacement::Line(n as i16);
                item.grid_column = GridLines {
                    start: line(area[0]),
                    end: line(area[1]),
                };
                item.grid_row = GridLines {
                    start: line(area[2]),
                    end: line(area[3]),
                };
            }
            item.grid_column = placed(item.grid_column, area[0], area[1], dc, &grid.columns);
            item.grid_row = placed(item.grid_row, area[2], area[3], dr, &grid.rows);
            Some(Operation::SetLayoutItem { id, item })
        })
        .collect()
}

/// [`layout_drop`] for several items — a flex block's reorder
/// ([`flex_reorder_many`]) or a grid block's lines ([`grid_drop_many`]). `None`
/// when they are not all in-flow items of one container.
pub fn layout_drop_many(
    doc: &Document,
    res: &Resolved,
    ids: &[NodeId],
    delta: Vec2,
) -> Option<Vec<Operation>> {
    use crate::container::Display;
    match doc.get(doc.get(*ids.first()?)?.parent()?)?.display()? {
        Display::Flex(_) => flex_reorder_many(doc, res, ids, delta),
        Display::Grid(_) => grid_drop_many(doc, res, ids, delta),
    }
}

/// Whether `id` is an item in its container's flow: its parent lays it out and it
/// is not pinned, hidden or a mask. Public for the app's drag, which has to know a
/// reorder from a move.
///
/// True of a grid item too; the name is flex's because flex came first. A grid's
/// drop writes lines, and [`flex_reorder`] answers nothing there.
pub fn is_flex_item(doc: &Document, id: NodeId) -> bool {
    let view = crate::resolve::DocView(doc);
    crate::container::parent_lays_out(&view, id) && crate::container::in_flow(&view, id)
}

/// Why `id` cannot be moved: its container lays it out, so the commit door would
/// drop the move (`kept_flow_translations`) and the call read as done. `None`
/// for a layer with a place of its own. Every door that moves a layer asks.
pub fn laid_out_refusal(doc: &Document, id: NodeId) -> Option<String> {
    is_flex_item(doc, id).then(|| {
        format!(
            "`{}` is placed by its container's layout, so a move cannot place it: reorder it \
             with `reorder`, or pin it to the frame's sides with `set_insets`, which takes it \
             out of the layout",
            id.to_wire()
        )
    })
}

/// `p`'s main- and cross-axis coordinates under `direction`.
fn main_cross(direction: crate::container::FlexDirection, p: Point) -> (f64, f64) {
    if direction.is_row() {
        (p.x, p.y)
    } else {
        (p.y, p.x)
    }
}

/// The box a group with a layout is laid out to in `doc`: its own layout pass, run
/// from its chain root so a group that is itself an item gets the size its
/// container gives it. `keep_insets`' measure of a laid group after an edit, where
/// `Resolved::used_frame` answers for the document before it.
///
/// Its own pass when the chain root's does not reach it: a laid group inside a
/// plain group that is a flex item, or one hidden or made a mask, is a layout root
/// of its own ([`crate::container::is_layout_root`]).
fn laid_group_box(doc: &Document, group: NodeId) -> Option<kurbo::Size> {
    use crate::container::{chain_root, is_layout_root, lay_out};
    let view = crate::resolve::DocView(doc);
    let find = |root| {
        lay_out(&view, root)
            .into_iter()
            .find(|l| l.id == group)
            .map(|l| l.size)
    };
    find(chain_root(&view, group))
        .or_else(|| is_layout_root(&view, group).then(|| find(group)).flatten())
}

/// `tx` with every edit inside a pinned plain group read as "draw it here"
/// (`container::Stretch`): a layer the edit moves or resizes is written back
/// in the group's specified space ([`crate::container::unstretched`]), and
/// each plain group above it up to the pinned one is placed again so that its
/// new union is drawn where the old map put it — the pinned group by new
/// insets, a group inside it by a new transform. So is every group whose union
/// the edit changes otherwise: a layer deleted, hidden, masked, retyped, made,
/// pasted, or dragged in or out. A pinned group moved whole takes new insets.
/// Every other layer passes through.
///
/// An axis-aligned map is fixed by any two boxes it takes onto each other, so
/// placing the new union where the old map puts it draws every layer inside
/// exactly where it was.
fn keep_stretched(doc: &Document, res: &Resolved, tx: Transaction) -> Transaction {
    use crate::container::{Stretch, placed_by_contents};
    use kurbo::Rect;
    let pinned_group = |id: NodeId| {
        doc.get(id)
            .is_some_and(|n| placed_by_contents(n.kind(), n.display()) && n.insets().is_authored())
    };
    // Where a layer the edit reparents now sits: it is inside the groups it
    // lands in, not those it left.
    let landed: FxHashMap<NodeId, NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::Reparent { id, new_parent, .. } => Some((*id, *new_parent)),
                _ => None,
            })
            .collect();
    // The plain groups and booleans from `at` up, innermost first, up to the
    // outermost pinned one.
    let chain_from = |at: Option<NodeId>| -> Vec<NodeId> {
        let mut out: Vec<NodeId> = at
            .into_iter()
            .flat_map(|a| doc.self_and_ancestors(a))
            .filter_map(|p| doc.get(p))
            .take_while(|p| placed_by_contents(p.kind(), p.display()))
            .map(|p| p.id())
            .collect();
        match out.iter().rposition(|g| pinned_group(*g)) {
            Some(i) => {
                out.truncate(i + 1);
                out
            }
            None => Vec::new(),
        }
    };
    // The groups `id` sits in, after the edit.
    let chain = |id: NodeId| -> Vec<NodeId> {
        let parent = landed
            .get(&id)
            .copied()
            .or_else(|| doc.get(id).and_then(|n| n.parent()));
        chain_from(parent)
    };
    // The groups whose union the edit changes without moving a layer: a layer
    // deleted, hidden, masked, retyped, made, pasted or dragged in or out. Each
    // is placed again below, so nothing already drawn in it moves.
    let mut reunited: Vec<NodeId> = Vec::new();
    for op in &tx.0 {
        match op {
            Operation::DeleteNode { id }
            | Operation::SetVisible { id, .. }
            | Operation::SetVisibleVar { id, .. }
            | Operation::SetMask { id, .. }
            | Operation::SetText { id, .. }
            | Operation::SetTextStyle { id, .. } => {
                reunited.extend(chain_from(doc.get(*id).and_then(|n| n.parent())));
            }
            Operation::CreateNode { parent, .. } | Operation::InsertSubtree { parent, .. } => {
                reunited.extend(chain_from(Some(*parent)));
            }
            Operation::Reparent { id, new_parent, .. } => {
                reunited.extend(chain_from(doc.get(*id).and_then(|n| n.parent())));
                reunited.extend(chain_from(Some(*new_parent)));
            }
            _ => {}
        }
    }
    reunited.retain(|g| doc.get(*g).is_some() && !doc.in_vault(*g));
    let mut moved: FxHashMap<NodeId, (Option<Affine>, bool)> = FxHashMap::default();
    // Groups whose insets the edit sets itself: it writes what it means inside
    // them (the Position card, baking a stretched group's contents as it re-pins).
    let mut explicit: FxHashSet<NodeId> = FxHashSet::default();
    let relinked = relinked(&tx);
    for op in &tx.0 {
        match op {
            Operation::SetTransform { id, transform } if !relinked.contains(id) => {
                moved.entry(*id).or_insert((None, false)).0 = Some(*transform);
            }
            Operation::SetGeometry { id, geometry }
                if geometry.resizes() && !relinked.contains(id) =>
            {
                moved.entry(*id).or_insert((None, false)).1 = true;
            }
            Operation::SetInsets { id, .. } => {
                explicit.insert(*id);
            }
            _ => {}
        }
    }
    reunited.retain(|g| !explicit.contains(g));
    let inside: Vec<NodeId> = {
        let mut v: Vec<NodeId> = moved
            .keys()
            .copied()
            .filter(|id| {
                let c = chain(*id);
                !c.is_empty() && !c.iter().any(|g| explicit.contains(g)) && !doc.in_vault(*id)
            })
            .collect();
        v.sort();
        v
    };
    let whole: Vec<NodeId> = {
        let mut v: Vec<NodeId> = moved
            .iter()
            .filter(|(id, (to, _))| {
                to.is_some()
                    && pinned_group(**id)
                    && !explicit.contains(*id)
                    && chain(**id).is_empty()
            })
            .map(|(id, _)| *id)
            .collect();
        v.sort();
        v
    };
    if inside.is_empty() && whole.is_empty() && reunited.is_empty() {
        return tx;
    }
    let mut after = doc.clone();
    if after.apply_unchecked(&tx).is_err() {
        return tx;
    }
    let identity = |c: Rect| Stretch { from: c, to: c };
    let map = |s: &Stretch, r: Rect| {
        let (sx, sy) = (
            if s.from.width() > 0.0 {
                s.to.width() / s.from.width()
            } else {
                1.0
            },
            if s.from.height() > 0.0 {
                s.to.height() / s.from.height()
            } else {
                1.0
            },
        );
        let at = |x: f64, y: f64| {
            kurbo::Point::new(
                s.to.x0 + (x - s.from.x0) * sx,
                s.to.y0 + (y - s.from.y0) * sy,
            )
        };
        Rect::from_points(at(r.x0, r.y0), at(r.x1, r.y1))
    };
    let mut out = tx;
    let edit_len = out.0.len();
    // Each edited layer, written back in its group's specified space.
    let mut groups: Vec<NodeId> = reunited;
    for id in inside {
        let Some(node) = after.get(id) else { continue };
        let Some(parent) = node.parent() else {
            continue;
        };
        let (to, geometry_changed) = moved[&id];
        groups.extend(chain(id));
        let Some(s) = res.used_stretch(parent) else {
            continue;
        };
        let local = to
            .or_else(|| res.used_local(doc, id))
            .unwrap_or(node.transform());
        let kind = if geometry_changed {
            after
                .resolved_kind(id)
                .map_or_else(|| node.kind().clone(), std::borrow::Cow::into_owned)
        } else {
            res.used_kind(doc, id)
                .cloned()
                .unwrap_or_else(|| node.kind().clone())
        };
        let contents = placed_by_contents(node.kind(), node.display())
            .then(|| res.used_stretch(id).map(|st| st.to))
            .flatten();
        let Some((stored, back)) = crate::container::unstretched(&s, local, &kind, contents) else {
            continue;
        };
        // On an axis the group is squeezed to nothing, the map back has no
        // share to read: the layer keeps its stored place there, or a nudge
        // would store its collapsed one and lose its share for good.
        let stored = {
            let flat = |to: f64, from: f64| to <= crate::container::FLAT_EXTENT && from > to;
            let was = doc.get(id).map_or(stored, |n| n.transform()).as_coeffs();
            let mut c = stored.as_coeffs();
            if flat(s.to.width(), s.from.width()) {
                c[4] = was[4];
            }
            if flat(s.to.height(), s.from.height()) {
                c[5] = was[5];
            }
            Affine::new(c)
        };
        // A move alone keeps the stored kind: the stretched one read back is it,
        // up to float noise.
        let back = if geometry_changed {
            back.unwrap_or(kind)
        } else {
            node.kind().clone()
        };
        out.0.extend(baked_ops(id, node, stored, &back));
    }
    // Each group above, innermost first, placed again by its new union.
    groups.sort_by_key(|g| std::cmp::Reverse(depth_of(doc, *g)));
    groups.dedup();
    // `after` already holds the edit; only what was baked above goes on it —
    // the edit applied twice would refuse a second delete.
    let mut settled = after;
    if settled
        .apply_unchecked(&Transaction(out.0[edit_len..].to_vec()))
        .is_err()
    {
        return out;
    }
    for g in groups.into_iter().chain(whole) {
        let Some(node) = settled.get(g) else { continue };
        let view = crate::resolve::DocView(&settled);
        let Some(union) = crate::container::atomic_box(&view, g, node.kind()) else {
            continue;
        };
        let was = res.used_stretch(g).unwrap_or_else(|| identity(union));
        let drawn = map(&was, union);
        // The group's local as drawn, shifted so its new union's origin lands on
        // the old map's image of it.
        let used = moved
            .get(&g)
            .and_then(|m| m.0)
            .or_else(|| res.used_local(doc, g))
            .unwrap_or(node.transform());
        let local = used * Affine::translate(drawn.origin() - union.origin());
        let boxed = Rect::from_origin_size(union.origin(), drawn.size());
        if node.insets().is_authored() {
            let Some(parent) = node.parent().and_then(|p| settled.get(p)) else {
                continue;
            };
            let frame = match res.used_kind(doc, parent.id()).unwrap_or(parent.kind()) {
                NodeKind::Artboard { size, .. } => *size,
                NodeKind::Group => match res.used_frame(parent.id()) {
                    Some(size) => size,
                    None => continue,
                },
                _ => continue,
            };
            let insets = crate::container::inverse_group(node.insets(), frame, local, boxed);
            if insets != *node.insets() {
                out.0.push(Operation::SetInsets { id: g, insets });
            }
        } else if let Some(s) = node.parent().and_then(|p| res.used_stretch(p))
            && let Some((stored, _)) =
                crate::container::unstretched(&s, local, node.kind(), Some(boxed))
            && stored != node.transform()
        {
            // The group above measures this one where it now stands.
            let op = Operation::SetTransform {
                id: g,
                transform: stored,
            };
            if settled
                .apply_unchecked(&Transaction(vec![op.clone()]))
                .is_err()
            {
                return out;
            }
            out.0.push(op);
        }
    }
    out
}

/// The layers `tx` links to a new source: a variant switch's or a kit update's
/// copies. The transforms and sizes written for them are the new source's own,
/// in its specified space, so the layout passes never read them as "draw it here".
fn relinked(tx: &Transaction) -> FxHashSet<NodeId> {
    tx.0.iter()
        .filter_map(|op| match op {
            Operation::SetLink { id, link: Some(_) } => Some(*id),
            _ => None,
        })
        .collect()
}

/// How many ancestors `id` has.
fn depth_of(doc: &Document, id: NodeId) -> usize {
    doc.ancestors(id).count()
}

/// `tx` with the insets of every **pinned** layer it moves or resizes rewritten,
/// so the layer stays where the edit put it.
///
/// The one place an edit to a pinned layer becomes an edit of its insets. Tools
/// compute in used geometry and write ordinary `SetTransform` and `SetGeometry`;
/// for a pinned layer the insets decide where it is drawn, so each such write is
/// read as "draw it here" and the `SetInsets` that does is appended, each inset in
/// its own unit (`container::inverse`). The tool's ops stay. Every other layer
/// passes through. Run where commits enter, once; previews do not need it.
///
/// What the layer is placed against is judged after the transaction: a `Reparent`
/// into a frame pins it against the new frame, and an `InsertSubtree` copy is
/// re-pinned where the edit placed it. The frame's size is its used size when the
/// edit leaves it alone, else its size after the edit (the Scale tool's case). A
/// layer whose insets the transaction sets itself is left alone, and so is one it
/// relinks (`relinked`).
pub fn keep_insets(doc: &Document, res: &Resolved, tx: Transaction) -> Transaction {
    let tx = keep_stretched(doc, res, tx);
    // The placement each node is given, whether it was resized, and the nodes
    // whose insets are set outright.
    let mut placed: FxHashMap<NodeId, (Option<Affine>, bool)> = FxHashMap::default();
    let mut explicit: FxHashSet<NodeId> = relinked(&tx);
    for op in &tx.0 {
        match op {
            Operation::SetTransform { id, transform } => {
                placed.entry(*id).or_insert((None, false)).0 = Some(*transform);
            }
            // A corner radius is no resize: it would re-pin a stretched layer at its stored size.
            Operation::SetGeometry { id, geometry } if geometry.resizes() => {
                placed.entry(*id).or_insert((None, false)).1 = true;
            }
            Operation::SetInsets { id, .. } => {
                explicit.insert(*id);
            }
            _ => {}
        }
    }
    // The cheap refusal first: a document with no insets never pays for the scratch copy.
    let carries = |id: NodeId| {
        doc.get(id).is_some_and(|n| n.insets().is_authored())
            || tx.0.iter().any(|op| match op {
                Operation::InsertSubtree { nodes, .. } => nodes
                    .iter()
                    .any(|n| n.id() == id && n.insets().is_authored()),
                _ => false,
            })
    };
    if !placed
        .keys()
        .any(|id| !explicit.contains(id) && carries(*id))
    {
        return tx;
    }
    // The document as the edit leaves it, with the size- and text-binding passes
    // applied (they run later; a text's size is its string's). A transaction the
    // model refuses is returned as it came, for the commit to refuse.
    let mut after = doc.clone();
    let kept = keep_text_bindings(doc, keep_size_bindings(doc, Some(res), tx.clone()));
    if after.apply_unchecked(&kept).is_err() {
        return tx;
    }
    let mut ids: Vec<(NodeId, (Option<Affine>, bool))> = placed.into_iter().collect();
    ids.sort_by_key(|(id, _)| *id);
    let resized: FxHashSet<NodeId> = ids.iter().filter(|(_, p)| p.1).map(|(id, _)| *id).collect();
    let mut unmoved: FxHashSet<NodeId> = FxHashSet::default();
    let mut out = tx;
    for (id, (to, geometry_changed)) in ids {
        // Never a vault node: it is never resolved, so the stale stored transform
        // would re-pin it from the wrong place.
        if explicit.contains(&id) || after.in_vault(id) {
            continue;
        }
        let Some(node) = after.get(id) else { continue };
        if !node.insets().is_authored() || !crate::container::takes_insets(node.kind()) {
            continue;
        }
        let Some(parent) = node.parent().and_then(|p| after.get(p)) else {
            continue;
        };
        let parent_kind = if resized.contains(&parent.id()) {
            after
                .resolved_kind(parent.id())
                .map_or_else(|| parent.kind().clone(), std::borrow::Cow::into_owned)
        } else {
            res.used_kind(doc, parent.id())
                .unwrap_or(parent.kind())
                .clone()
        };
        // A group with a layout pins too, against the laid box the edit leaves, not
        // the committed one (the Scale tool resizes a laid group and moves a pinned
        // child in one edit): `laid_group_box` over `after`.
        let frame = match parent_kind {
            NodeKind::Artboard { size, .. } => size,
            NodeKind::Group if parent.display().is_some() => {
                match laid_group_box(&after, parent.id()) {
                    Some(size) => size,
                    None => continue,
                }
            }
            _ => continue,
        };
        // The transform and size the edit wrote, else those drawn now.
        let local = to
            .or_else(|| res.used_local(doc, id))
            .unwrap_or(node.transform());
        let kind = if geometry_changed {
            after
                .resolved_kind(id)
                .map_or_else(|| node.kind().clone(), std::borrow::Cow::into_owned)
        } else {
            res.used_kind(doc, id)
                .cloned()
                .unwrap_or_else(|| node.kind().clone())
        };
        let Some(bx) = crate::geometry::local_bounds(&kind, None) else {
            continue;
        };
        // Which axes stretch is the stored kind's, as `place` reads it: a used
        // kind its insets squeezed flat would read a path as flat, and rewrite
        // an end inset it never set.
        let insets = crate::container::inverse(node.insets(), frame, local, bx, node.kind());
        if insets != *node.insets() {
            out.0.push(Operation::SetInsets { id, insets });
        } else if !geometry_changed
            && let (Some(to), Some(now)) = (to, res.used_local(doc, id))
            && to
                .as_coeffs()
                .iter()
                .zip(now.as_coeffs())
                .all(|(a, b)| (a - b).abs() < 1e-9)
        {
            // A handle pressed and released without moving writes the used placement,
            // which for a pinned layer is not its stored transform; drop it as a no-op.
            unmoved.insert(id);
        }
    }
    if !unmoved.is_empty() {
        out.0
            .retain(|op| !matches!(op, Operation::SetTransform { id, .. } if unmoved.contains(id)));
    }
    out
}
