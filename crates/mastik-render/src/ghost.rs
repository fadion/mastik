//! Ghosts built from layers: a captured subtree an `InsertSubtree` carries, and
//! a copy of a document layer as drawn or posed.

use crate::overrides::{GhostNode, RenderOverrides};
use mastik_core::text::TextLayout;
use mastik_core::{Document, NodeId, NodeKind, text};
use rustc_hash::FxHashMap;

/// Whether an `InsertSubtree`'s `nodes` would put a frame under a boolean or a
/// mask — `Document::apply`'s walk, asked of a subtree not yet in the document.
/// `above_ok` is the destination's own answer,
/// [`mastik_core::Document::frame_may_sit_under`].
///
/// Walked up from each frame, since the list is not yet a validated tree
/// ([`ghost_subtree`] refuses a malformed one).
pub(crate) fn frame_barred(nodes: &[mastik_core::Node], above_ok: bool) -> bool {
    let by_id: FxHashMap<NodeId, &mastik_core::Node> = nodes.iter().map(|n| (n.id(), n)).collect();
    let bars = |n: &mastik_core::Node| matches!(n.kind(), NodeKind::Boolean { .. }) || n.mask();
    nodes
        .iter()
        .filter(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
        .any(|frame| {
            let mut up = frame.parent();
            // Bounded by the list's length, so a cycle in a malformed list ends.
            for _ in 0..nodes.len() {
                match up.and_then(|p| by_id.get(&p)) {
                    Some(n) if bars(n) => return true,
                    Some(n) => up = n.parent(),
                    None => return !above_ok,
                }
            }
            false
        })
}

/// Turn a captured subtree — the node list an `InsertSubtree` carries — into a
/// ghost of it.
///
/// `None` if the list is not a single well-formed tree: no root, more than one
/// root, or a child id the list does not contain — the conditions `Document::apply`
/// rejects the op for.
///
/// Every list asked in the last [`KEPT_ROUNDS`] rounds keeps its ghost, however
/// many: an Alt-drag carries the same captured nodes, under ids minted for that
/// gesture, on every frame, one list per copy, and only each root's transform
/// beside them changes, so their text is shaped and their booleans cut once per
/// gesture rather than per pointer move, for any number of copies.
pub(crate) fn ghost_subtree(
    doc: &Document,
    res: &mastik_core::Resolved,
    nodes: &[mastik_core::Node],
) -> Option<GhostNode> {
    if let Some(kept) = KEPT.with_borrow_mut(|kept| {
        let round = kept.round;
        let hit = kept
            .lists
            .iter_mut()
            .find(|k| k.nodes.as_slice() == nodes)?;
        hit.round = round;
        Some(hit.ghost.clone())
    }) {
        return kept;
    }
    let built = build_subtree(doc, res, nodes);
    KEPT.with_borrow_mut(|kept| {
        let round = kept.round;
        kept.lists.push(KeptList {
            nodes: nodes.to_vec(),
            ghost: built.clone(),
            round,
        });
    });
    built
}

/// Starts a round of [`ghost_subtree`]'s asks, one preview's: a list no round of
/// the last [`KEPT_ROUNDS`] asked for is let go.
pub(crate) fn next_ghost_round() {
    KEPT.with_borrow_mut(|kept| {
        kept.round += 1;
        let round = kept.round;
        kept.lists.retain(|k| round - k.round < KEPT_ROUNDS);
    });
}

/// How many rounds a list [`ghost_subtree`] built is kept unasked: more than
/// one, so a frame that previews two carried transactions in turn keeps both.
const KEPT_ROUNDS: u64 = 4;

/// One captured list and its ghost, with the round that last asked for it.
struct KeptList {
    nodes: Vec<mastik_core::Node>,
    ghost: Option<GhostNode>,
    round: u64,
}

/// [`ghost_subtree`]'s lists, and the round under way.
#[derive(Default)]
struct Kept {
    lists: Vec<KeptList>,
    round: u64,
}

thread_local! {
    static KEPT: std::cell::RefCell<Kept> = std::cell::RefCell::new(Kept::default());
}

/// [`ghost_subtree`], built afresh.
fn build_subtree(
    doc: &Document,
    res: &mastik_core::Resolved,
    nodes: &[mastik_core::Node],
) -> Option<GhostNode> {
    let by_id: FxHashMap<NodeId, &mastik_core::Node> = nodes.iter().map(|n| (n.id(), n)).collect();
    // The root is the one node whose parent is outside the list.
    let mut roots = nodes
        .iter()
        .filter(|n| n.parent().is_none_or(|p| !by_id.contains_key(&p)));
    let root = roots.next()?;
    if roots.next().is_some() {
        return None;
    }
    let world = root
        .parent()
        .and_then(|p| res.world_transform(p))
        .unwrap_or_default();
    build_ghost((doc, res), root, world, &by_id, &mut FxHashMap::default())
}

/// A ghost of the document's own `root` and its subtree **as drawn**: layout's
/// boxes and places, the cached text and boolean outlines, bound values resolved,
/// so it draws as the layer does. Its ids are minted under `actor`, so no lookup
/// by id reaches the layers it copies. The root keeps its own local transform;
/// the caller places it.
pub fn ghost_as_drawn(
    doc: &Document,
    res: &mastik_core::Resolved,
    root: NodeId,
    actor: u64,
) -> Option<GhostNode> {
    ghost_posed(doc, res, root, actor, &RenderOverrides::default())
}

/// [`ghost_as_drawn`] under `pose`: each node of the subtree takes the
/// transform, kind, paint, effects, opacity, blend and visibility `pose`
/// gives it, so a copy of an animated layer stands as a timeline's playhead
/// would draw it at another time, children and all.
pub fn ghost_posed(
    doc: &Document,
    res: &mastik_core::Resolved,
    root: NodeId,
    actor: u64,
    pose: &RenderOverrides,
) -> Option<GhostNode> {
    fn walk(
        doc: &Document,
        res: &mastik_core::Resolved,
        pose: &RenderOverrides,
        id: NodeId,
        ids: &mut mastik_core::IdSource,
    ) -> Option<GhostNode> {
        let node = doc.get(id)?;
        let o = pose.get(id);
        let kind = match o.and_then(|o| o.kind.as_ref()) {
            Some(k) => k.clone(),
            None => res.used_kind_of(node).clone(),
        };
        let paint = o.and_then(|o| o.paint.as_ref()).unwrap_or(node.paint());
        let paint = mastik_core::paint_box::drawn_paint(
            doc.resolved_paint(id, paint),
            mastik_core::paint_box::paint_box(doc, node.size_vars(), node.kind()),
            &kind,
        )
        .into_owned();
        let mine = ids.mint();
        let mut children = Vec::with_capacity(node.children().len());
        for c in node.children() {
            children.extend(walk(doc, res, pose, *c, ids));
        }
        let text = match o.and_then(|o| o.text.as_ref()) {
            Some(t) => Some(t.clone()),
            None if o.is_some_and(|o| o.kind.is_some()) => shaped(&kind),
            None => res.text_layout(id).cloned().or_else(|| shaped(&kind)),
        };
        Some(GhostNode {
            id: mine,
            transform: o
                .and_then(|o| o.transform)
                .or_else(|| res.used_local(doc, id))
                .unwrap_or_else(|| node.transform()),
            text,
            // As the pose re-evaluated it, when its operands moved there.
            path: pose
                .boolean_path(id)
                .or_else(|| res.boolean_path(id))
                .cloned(),
            rule: node.fill_rule(),
            kind,
            paint,
            effects: match o.and_then(|o| o.effects.as_ref()) {
                Some(e) => doc.resolved_effects(id, e).into_owned(),
                None => doc.resolved_effects(id, node.effects()).into_owned(),
            },
            opacity: o
                .and_then(|o| o.opacity)
                .unwrap_or_else(|| doc.drawn_opacity_of(node)),
            blend: o.and_then(|o| o.blend).unwrap_or(node.blend()),
            visible: o.and_then(|o| o.visible).unwrap_or_else(|| doc.shown(id)),
            clip: node.clip(),
            mask: node.mask(),
            mask_mode: node.mask_mode(),
            mask_inverted: node.mask_inverted(),
            frame: o.and_then(|o| o.frame).or_else(|| res.used_frame(id)),
            // As the pose draws it, as `scene::drawn_brush` reads it.
            brush: match pose.brush_of(id) {
                Some(b) => b.map(|b| (b.of, b.ink.clone())),
                None => node
                    .brush()
                    .filter(|_| mastik_core::live_brush::hides_strokes(doc, id))
                    .map(|l| (l.of, res.brush_ink(id).cloned())),
            },
            children,
        })
    }
    walk(doc, res, pose, root, &mut mastik_core::IdSource::new(actor))
}

/// A captured node's kind at its drawn size: a bound width, height, content or
/// family resolved through `doc` in the default mode, [`ghost_shown`]'s reading
/// (their literals are 0 or empty).
fn ghost_kind(doc: &Document, n: &mastik_core::Node) -> NodeKind {
    let sized = doc.size_drawn_in(doc.variables(), n.id(), n.kind(), n.size_vars());
    let kind = doc.text_drawn_in(doc.variables(), n.id(), &sized, n.text_vars());
    with_corners_drawn(doc, n, kind)
}

/// `id`'s kind as specified, with every binding of its own resolved (size, text,
/// corners) and not layout's. `Document::resolved_kind` leaves the corners to
/// `Resolved`, which a preview's re-laid kind never passes through.
pub(crate) fn specified_kind(doc: &Document, id: NodeId) -> Option<NodeKind> {
    let kind = doc.resolved_kind(id)?.into_owned();
    Some(with_corners_drawn(doc, doc.get(id)?, kind))
}

/// `kind` with `n`'s bound corners read in the mode in force.
fn with_corners_drawn(doc: &Document, n: &mastik_core::Node, mut kind: NodeKind) -> NodeKind {
    if n.corner_vars().iter().any(Option::is_some)
        && let Some(corner_radii) = kind.corner_radii()
    {
        kind.set_corner_radii(doc.corners_drawn_in(
            doc.variables(),
            n.id(),
            corner_radii,
            n.corner_vars(),
        ));
    }
    kind
}

/// Whether a captured node shows: its binding resolved through `doc` in the
/// **default mode** (the ghost's id is in no frame yet, as `paint_ghost` resolves a
/// bound paint), else its literal.
fn ghost_shown(doc: &Document, n: &mastik_core::Node) -> bool {
    match n.visible_var() {
        Some(v) => match doc.resolve_var(n.id(), v) {
            Some(mastik_core::Value::Boolean(b)) => b,
            _ => n.visible(),
        },
        None => n.visible(),
    }
}

/// Builds the ghost of `node` and its subtree, under `parent_world`. `derived`
/// accumulates the boolean outlines built so far, filled children-first, so a
/// nested boolean is read from it.
fn build_ghost(
    (doc, res): (&Document, &mastik_core::Resolved),
    node: &mastik_core::Node,
    parent_world: kurbo::Affine,
    by_id: &FxHashMap<NodeId, &mastik_core::Node>,
    derived: &mut FxHashMap<NodeId, kurbo::BezPath>,
) -> Option<GhostNode> {
    let world = parent_world * node.transform();
    let mut children = Vec::with_capacity(node.children().len());
    for id in node.children() {
        children.push(build_ghost(
            (doc, res),
            by_id.get(id)?,
            world,
            by_id,
            derived,
        )?);
    }
    // Over the captured `Node`s, not the `GhostNode`s just built: a second walk over
    // the ghosts would be a second reading of what an operand contributes.
    let path = match node.kind() {
        NodeKind::Boolean { op } => {
            let result = mastik_core::boolean::evaluate_node(
                node.id(),
                *op,
                &mastik_core::boolean::Operands {
                    local_of: &|c| by_id.get(&c).map(|n| n.transform()).unwrap_or_default(),
                    kind_of: &|c| by_id.get(&c).map(|n| ghost_kind(doc, n)),
                    children_of: &|c| {
                        by_id
                            .get(&c)
                            .map(|n| n.children().to_vec())
                            .unwrap_or_default()
                    },
                    visible_of: &|c| by_id.get(&c).is_some_and(|n| ghost_shown(doc, n)),
                    nested: &|c| derived.get(&c).cloned(),
                },
            );
            if let Some(path) = &result {
                derived.insert(node.id(), path.clone());
            }
            result
        }
        _ => None,
    };
    let kind = ghost_kind(doc, node);
    // Its brush's ink along the captured outline, as the commit will build it.
    let brush = node.brush().filter(|l| l.shows_in(doc)).map(|l| {
        let me = node.id();
        let ink = mastik_core::live_brush::ink_with(
            doc,
            me,
            l,
            &|n| match n == me {
                true => Some(world),
                false => res.world_transform(n),
            },
            &|n| match n == me {
                true => mastik_core::geometry::local_path(&kind),
                false => res.local_path(doc, n),
            },
        );
        (l.of, ink.map(std::sync::Arc::new))
    });
    Some(GhostNode {
        id: node.id(),
        transform: node.transform(),
        // Shaped once here, not per frame, from the kind it draws (a bound
        // content's string); `Resolved` has never seen this node.
        text: shaped(&kind),
        kind,
        // Resolved at capture in the default mode `paint_ghost` reads a ghost in,
        // so `scene::ghost_ink`, which has no document, measures the drawn stroke width.
        paint: doc.resolved_paint(node.id(), node.paint()).into_owned(),
        // Resolved at capture like the paint: nothing downstream resolves effects.
        effects: doc.resolved_effects(node.id(), node.effects()).into_owned(),
        path,
        rule: node.fill_rule(),
        // A bound opacity resolved in the default mode, as `ghost_shown`: the id is
        // in no document, so `drawn_opacity` would answer 1 for every ghost.
        opacity: doc.opacity_drawn_in(
            doc.variables(),
            node.id(),
            node.opacity(),
            node.opacity_var(),
        ),
        blend: node.blend(),
        visible: ghost_shown(doc, node),
        clip: node.clip(),
        mask: node.mask(),
        mask_mode: node.mask_mode(),
        mask_inverted: node.mask_inverted(),
        frame: laid_frame(node, &children),
        brush,
        children,
    })
}

/// A captured group with a layout's box, which no `Resolved` has laid: its px
/// width and height where it has them, else its children's far edges grown by
/// its padding, as a hugging layout lays them from its own origin.
fn laid_frame(node: &mastik_core::Node, children: &[GhostNode]) -> Option<kurbo::Size> {
    use mastik_core::container::Dimension;
    if !matches!(node.kind(), NodeKind::Group) {
        return None;
    }
    let [_, right, bottom, _] = node.display()?.padding();
    let union = children
        .iter()
        .filter(|c| c.visible && !c.mask && !matches!(c.kind, NodeKind::Slice { .. }))
        .filter_map(|c| {
            let b =
                mastik_core::geometry::local_bounds(&c.kind, c.text.as_ref()).or_else(|| {
                    c.frame
                        .map(|s| kurbo::Rect::from_origin_size(kurbo::Point::ORIGIN, s))
                })?;
            Some(mastik_core::geometry::transform_rect(c.transform, b))
        })
        .reduce(|a, b| a.union(b))
        .unwrap_or(kurbo::Rect::ZERO);
    let side = |d: Dimension, hug: f64| match d {
        Dimension::Px(v) => v,
        _ => hug,
    };
    Some(kurbo::Size::new(
        side(node.item().width, union.x1 + right),
        side(node.item().height, union.y1 + bottom),
    ))
}

pub(crate) fn shaped(kind: &NodeKind) -> Option<TextLayout> {
    mastik_core::TextRef::of(kind).map(text::layout)
}
