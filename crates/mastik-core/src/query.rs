//! Read-only queries over `Resolved` + `Document` (§5.10).
//!
//! `hit_test` narrows to R-tree candidates, then runs an EXACT geometric test
//! (point-in-path for fills, distance-to-stroke for lines, box test for text) in
//! each node's local space — never bounds-only — and returns matches
//! topmost-first, skipping nodes that are effectively hidden or locked.

use crate::document::Document;
use crate::geometry;
use crate::id::NodeId;
use crate::resolve::Resolved;
use kurbo::{Point, Rect, Shape};

/// Indexed nodes on `page` whose world bounds intersect `view`, for culling.
/// Unordered.
pub fn nodes_in_view(res: &Resolved, page: NodeId, view: Rect) -> Vec<NodeId> {
    res.candidates_intersecting(page, view)
}

/// Topmost-first nodes on `page` whose painted area contains `p` (world space),
/// skipping nodes that are hidden or locked (directly or via an ancestor). A
/// chart's part answers as its chart frame, once: a chart is picked whole. A
/// list's copy answers as its list (`list::copy_owner`); its template is a layer
/// like any other.
///
/// `slop` is a picking allowance in **world** units, and only the kinds with nothing but
/// a stroke to aim at spend it (see [`geometry::contains_local`]). It is the caller's
/// number because only the caller knows the zoom: the canvas passes a screen distance
/// divided by it, so a line is equally grabbable at 25% and at 400%, which no constant in
/// world units can be. Pass `0.0` for an exact test.
///
/// A boolean's operand is hit only where the boolean draws: a hole or an
/// overhang shows what lies beneath.
pub fn hit_test(res: &Resolved, doc: &Document, page: NodeId, p: Point, slop: f64) -> Vec<NodeId> {
    hit_test_posed(
        res,
        doc,
        page,
        &[p],
        slop,
        &|_| p,
        &|id| doc.shown(id),
        None,
    )
}

/// [`hit_test`] on a page drawn posed (Motion mode's playhead): each layer, and
/// each frame clipping it and mask cutting it, is tested at `at(id)`, the world
/// point carried to where that layer is stored, and shown when `shown(id)`.
/// `points` are where to look for candidates: the pointer and its carried places.
/// Inside `entered`, the group or boolean the person stepped into, an operand
/// is hit on its own shape, so a cutter over a hole can still be picked.
#[allow(clippy::too_many_arguments)]
pub fn hit_test_posed(
    res: &Resolved,
    doc: &Document,
    page: NodeId,
    points: &[Point],
    slop: f64,
    at: &dyn Fn(NodeId) -> Point,
    shown: &dyn Fn(NodeId) -> bool,
    entered: Option<NodeId>,
) -> Vec<NodeId> {
    // The allowance widens the candidate query too: a horizontal line's cached bounds
    // are zero-height, so a point slightly off it would never reach the exact filter.
    // Every added candidate still has to pass its own geometry.
    let mut candidates: Vec<NodeId> = points
        .iter()
        .flat_map(|p| {
            let area = Rect::new(p.x - slop, p.y - slop, p.x + slop, p.y + slop);
            res.candidates_intersecting(page, area)
        })
        .collect();
    candidates.sort();
    candidates.dedup();
    let mut hits: Vec<NodeId> = candidates
        .into_iter()
        .filter(|id| is_interactable_by(doc, *id, shown))
        .filter(|id| !masked_away_at(doc, res, *id, at))
        .filter(|id| !clipped_away_at(doc, res, *id, at))
        .filter(|id| hits_own_shape(res, doc, *id, at(*id), slop))
        .filter(|id| {
            doc.ancestors(*id)
                .filter(|a| {
                    doc.get(*a)
                        .is_some_and(|n| matches!(n.kind, crate::NodeKind::Boolean { .. }))
                })
                .all(|b| {
                    entered.is_some_and(|e| is_within(doc, e, b))
                        || hits_own_shape(res, doc, b, at(b), slop)
                })
        })
        .map(|id| crate::chart::owner(doc, id).unwrap_or(id))
        .map(|id| crate::list::copy_owner(doc, id).unwrap_or(id))
        .collect();

    // Topmost first: later paint order = larger child-index path.
    hits.sort_by_key(|id| std::cmp::Reverse(paint_path(doc, *id)));
    hits.dedup();
    hits
}

/// The key of chart `chart`'s topmost part under world point `p`: what a
/// double-click on a chart meant, which [`hit_test`] answers only as the chart.
pub fn chart_part_at(
    res: &Resolved,
    doc: &Document,
    page: NodeId,
    chart: NodeId,
    p: Point,
) -> Option<crate::chart::PartKey> {
    let area = Rect::new(p.x, p.y, p.x, p.y);
    let mut hits: Vec<NodeId> = res
        .candidates_intersecting(page, area)
        .into_iter()
        .filter(|id| crate::chart::owner(doc, *id) == Some(chart))
        // A part's frame (a series, the plot) spans the plot, so it would win
        // over the mark drawn inside it.
        .filter(|id| {
            doc.get(*id)
                .is_some_and(|n| !matches!(n.kind, crate::node::NodeKind::Artboard { .. }))
        })
        .filter(|id| hits_own_shape(res, doc, *id, p, 0.0))
        .collect();
    hits.sort_by_key(|id| std::cmp::Reverse(paint_path(doc, *id)));
    let parts = &doc.get(chart)?.chart()?.parts;
    hits.into_iter()
        .find_map(|id| parts.iter().find(|(_, n)| *n == id).map(|(k, _)| *k))
}

/// Whether world point `p` lands on `id`'s own painted area, children aside: the
/// exact half of [`hit_test`], which [`touches_loop`] shares.
fn hits_own_shape(res: &Resolved, doc: &Document, id: NodeId, p: Point, slop: f64) -> bool {
    let Some(world) = res.world_transform(id) else {
        return false;
    };
    let Some(node) = doc.get(id) else {
        return false;
    };
    let local_p = world.inverse() * p;
    if hits_brush(res, doc, id, local_p, slop) {
        return true;
    }
    // A boolean is tested against its derived outline, which only the `Resolved`
    // cache holds (`contains_local` cannot build it), and under the node's own fill
    // rule: an `Exclude` is even-odd, so a winding test would hit its holes. Its
    // stroke's outer reach and `slop` widen the target as every other shape's do.
    if let Some(path) = res.boolean_path(id) {
        let tol =
            geometry::stroke_expansion(node.kind(), &doc.resolved_paint(id, node.paint())) + slop;
        return node.fill_rule().contains(path, local_p)
            || geometry::near_outline(path, local_p, tol);
    }
    // With no outline, the failure placeholder is the target: `boolean_placeholder`
    // is `None` for a merely empty boolean, so a target exists exactly where
    // something is drawn.
    if let Some(b) = boolean_placeholder(doc, res, id) {
        return b.inflate(slop, slop).contains(local_p);
    }
    let Some(kind) = res.used_kind(doc, id) else {
        return false;
    };
    geometry::contains_local(
        node,
        &doc.resolved_paint(id, node.paint()),
        kind,
        local_p,
        res.text_layout(id),
        slop,
    )
}

/// Whether `id`'s live brush draws at `local_p`, in `id`'s own space: a click on
/// the brush's ink picks the layer it brushes, never the brush.
fn hits_brush(res: &Resolved, doc: &Document, id: NodeId, local_p: Point, slop: f64) -> bool {
    let Some(ink) = res.brush_ink(id) else {
        return false;
    };
    let Some(brush) = doc
        .get(id)
        .and_then(|n| n.brush())
        .and_then(|l| doc.get(l.of))
    else {
        return false;
    };
    let paint = crate::apply_brush::carried(
        doc.resolved_paint(brush.id(), brush.paint()).into_owned(),
        ink.widths,
        ink.gradients,
    );
    let kind = crate::NodeKind::Path {
        path: ink.path.clone(),
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: crate::symmetry::PathMirror::NONE,
    };
    ink.places.iter().any(|place| {
        let scale = place.determinant().abs().sqrt().max(1e-9);
        geometry::contains_local(
            brush,
            &paint,
            &kind,
            place.inverse() * local_p,
            None,
            slop / scale,
        )
    })
}

/// Whether `id`'s shape touches the area of the closed loop `lasso` (world space,
/// read non-zero, so a figure-eight covers both lobes): what a lasso picks.
///
/// Shape is what a click hits: the fill area, a line's or open path's stroke, a
/// text box, a boolean's result, a frame's box. A group or frame also touches
/// through any shown child, and a slice never does. Masks are not consulted. The two touch when their outlines cross or
/// either holds a point of the other. `flatness` is how finely curves are
/// flattened, in world units.
pub fn touches_loop(
    res: &Resolved,
    doc: &Document,
    id: NodeId,
    lasso: &[Point],
    flatness: f64,
) -> bool {
    let (Some(&first), true) = (lasso.first(), lasso.len() >= 3) else {
        return false;
    };
    let reach = lasso
        .iter()
        .fold(Rect::from_points(first, first), |r, p| r.union_pt(*p));
    touches_within(res, doc, id, lasso, reach, flatness)
}

/// [`touches_loop`] with the loop's bounds, `reach`, worked out once for a whole
/// group.
fn touches_within(
    res: &Resolved,
    doc: &Document,
    id: NodeId,
    lasso: &[Point],
    reach: Rect,
    flatness: f64,
) -> bool {
    let Some(node) = doc.get(id) else {
        return false;
    };
    // Inclusive, since a horizontal line's bounds have no height.
    let near = res.world_bounds(id).is_some_and(|b| {
        b.x0 <= reach.x1 && b.x1 >= reach.x0 && b.y0 <= reach.y1 && b.y1 >= reach.y0
    });
    if !near {
        return false;
    }
    let outline = res
        .boolean_path(id)
        .cloned()
        .or_else(|| boolean_placeholder(doc, res, id).map(|b| b.to_path(0.1)))
        .or_else(|| {
            let kind = res.used_kind(doc, id)?;
            match kind {
                crate::NodeKind::Text { .. } => {
                    geometry::local_bounds(kind, res.text_layout(id)).map(|b| b.to_path(0.1))
                }
                _ => geometry::local_path(kind),
            }
        });
    if let (Some(outline), Some(world)) = (outline, res.world_transform(id)) {
        let inside = |p: Point| inside_loop(lasso, p);
        let mut crossed = false;
        let mut start = Point::ZERO;
        let mut last = Point::ZERO;
        kurbo::flatten(world * outline, flatness, |el| {
            if crossed {
                return;
            }
            let to = match el {
                kurbo::PathEl::MoveTo(p) => {
                    start = p;
                    last = p;
                    crossed = inside(p);
                    return;
                }
                kurbo::PathEl::LineTo(p) => p,
                kurbo::PathEl::ClosePath => start,
                // `flatten` emits only moves, lines and closes.
                _ => return,
            };
            crossed = inside(to) || crosses_loop(last, to, lasso);
            last = to;
        });
        // No crossing and no outline point inside: the loop may still lie wholly
        // within the shape.
        if crossed || hits_own_shape(res, doc, id, lasso[0], 0.0) {
            return true;
        }
    }
    node.children()
        .iter()
        .any(|c| doc.shown(*c) && touches_within(res, doc, *c, lasso, reach, flatness))
}

/// Whether world point `p` lands on what `id` paints: its own shape or a shown
/// layer inside it, minding the clips and masks over each. Unlike [`hit_test`],
/// a locked layer counts, since locking hides nothing; a slice never paints, nor
/// does a boolean's operand, which the boolean's own path stands for.
pub fn paints_at(res: &Resolved, doc: &Document, id: NodeId, p: Point) -> bool {
    let Some(page) = doc.page_of(id) else {
        return false;
    };
    if !doc.shown_through(id) {
        return false;
    }
    res.candidates_intersecting(page, Rect::new(p.x, p.y, p.x, p.y))
        .into_iter()
        .any(|c| {
            is_within(doc, c, id)
                && doc
                    .get(c)
                    .is_some_and(|n| !matches!(n.kind, crate::NodeKind::Slice { .. }))
                && doc.shown_through(c)
                && !under_boolean(doc, c, id)
                && !masked_away(doc, res, c, p)
                && !clipped_away(doc, res, c, p)
                && hits_own_shape(res, doc, c, p, 0.0)
        })
}

/// Whether `c` lies under a boolean at or below `top`: an operand, which the
/// canvas never paints.
fn under_boolean(doc: &Document, c: NodeId, top: NodeId) -> bool {
    if c == top {
        return false;
    }
    for a in doc.ancestors(c) {
        if doc
            .get(a)
            .is_some_and(|n| matches!(n.kind, crate::NodeKind::Boolean { .. }))
        {
            return true;
        }
        if a == top {
            break;
        }
    }
    false
}

/// Whether `p` lies in the area of the closed loop `lasso`, read non-zero: what a
/// lasso holds. A loop of fewer than three points has no area.
pub fn inside_loop(lasso: &[Point], p: Point) -> bool {
    let n = lasso.len();
    if n < 3 {
        return false;
    }
    let mut w = 0;
    for i in 0..n {
        let (a, b) = (lasso[i], lasso[(i + 1) % n]);
        let side = (b - a).cross(p - a);
        if a.y <= p.y && b.y > p.y && side > 0.0 {
            w += 1;
        } else if b.y <= p.y && a.y > p.y && side < 0.0 {
            w -= 1;
        }
    }
    w != 0
}

/// Whether segment `a`–`b` crosses any edge of the closed loop `lasso`.
fn crosses_loop(a: Point, b: Point, lasso: &[Point]) -> bool {
    let n = lasso.len();
    (0..n).any(|i| segments_cross(a, b, lasso[i], lasso[(i + 1) % n]))
}

/// Whether segments `a`–`b` and `c`–`d` cross at a point inside both.
fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| (q - p).cross(r - p);
    side(c, d, a) * side(c, d, b) < 0.0 && side(a, b, c) * side(a, b, d) < 0.0
}

/// World bounds of a node, if known.
pub fn bounds(res: &Resolved, id: NodeId) -> Option<Rect> {
    res.world_bounds(id)
}

/// A node's box in its **own local space**, including containers.
///
/// `geometry::local_bounds` answers this for the drawable kinds and `None` for
/// `Group`/`Root`, whose extent is their children's. This unions those children
/// *through their own transforms*, so the result is a box that rotates with the
/// group instead of the axis-aligned world union `Resolved` caches.
///
/// A selection outline drawn from the world AABB of a rotated group would be a
/// rectangle the group does not have. No stroke expansion: this is the geometry box
/// the inspector's W/H reports and `resize_to_handle` edits.
///
/// Deliberately uncached (§15 D778): the chrome asks it a handful of times a frame,
/// but `session::preview_local_box` re-walks the children itself whenever an
/// override is live, so a cache would help only the resting frame, not a drag. A
/// cache would also be a seventh derived map for `update` to keep equal to
/// `rebuild` (§5.9 says the count of six is load-bearing). Revisit with a real
/// document of ~10k nodes under one selection, or a way to cache through the
/// preview door.
pub fn local_box(doc: &Document, res: &Resolved, id: NodeId) -> Option<Rect> {
    let node = doc.get(id)?;
    // The **used** kind and each child's **used** local (§15 D868): the box that is
    // drawn, not the one the user typed. The resize tools edit from it too (§15
    // D874), and `build::keep_insets` turns the result into insets for a pinned layer.
    if let Some(b) = geometry::local_bounds(res.used_kind(doc, id)?, res.text_layout(id)) {
        return Some(b);
    }
    // A group with a layout is the box its layout made (§15 D869), padding included.
    if let Some(s) = res.used_frame(id) {
        return Some(Rect::from_origin_size(kurbo::Point::ZERO, s));
    }
    // A boolean's box is its result's, not its consumed operands'. This sits ahead
    // of the child union rather than in `local_bounds`, which is a pure function of
    // the kind.
    if let Some(path) = res.boolean_path(id) {
        return (!path.is_empty()).then(|| path.bounding_box());
    }
    children_box(doc, res, node)
}

/// The union of `node`'s children's boxes in its own space, each masked run cut
/// to its mask and slices left out: the box a container without a layout draws.
pub(crate) fn children_box(doc: &Document, res: &Resolved, node: &crate::Node) -> Option<Rect> {
    // Masked the same way `Resolved`'s world box is, or handles and snap would
    // disagree about where a masked container ends.
    let mut mask_box: Option<Rect> = None;
    node.children()
        .iter()
        .filter_map(|c| {
            if !crate::resolve::lends_bounds(doc, *c) {
                return None;
            }
            let child = doc.get(*c)?;
            let local = res.used_local(doc, *c)?;
            let b = local_box(doc, res, *c).map(|b| geometry::transform_rect(local, b));
            if child.mask() {
                // Not `b` (§15 D460): a mask group narrows its own box with its
                // inner mask but clips with the un-narrowed union that
                // `Resolved::mask_path` builds. Local rather than shared because
                // `Resolved`'s helper is in world space.
                mask_box =
                    mask_extent_local(doc, res, *c).map(|m| geometry::transform_rect(local, m));
                // And nothing is contributed (§15 D494): a mask is a clip, not an
                // area.
                return None;
            }
            match mask_box {
                Some(m) => b
                    .map(|b| b.intersect(m))
                    .filter(|i| i.x1 >= i.x0 && i.y1 >= i.y0),
                None => b,
            }
        })
        .reduce(|a, b| a.union(b))
}

/// The box `id` clips with when it is a mask, in its own local space:
/// `resolve::mask_parts` folded over [`local_box`]. Separate from the world-space
/// fold to avoid an inverse per child. `None` for an inverted mask, as
/// `resolve::mask_extent` answers.
fn mask_extent_local(doc: &Document, res: &Resolved, id: NodeId) -> Option<Rect> {
    if doc.get(id)?.mask_inverted() && doc.get(id)?.mask() {
        return None;
    }
    match crate::resolve::mask_parts(doc, id)? {
        crate::resolve::MaskParts::Members(cs) => cs
            .into_iter()
            .filter_map(|c| {
                let local = res.used_local(doc, c)?;
                mask_extent_local(doc, res, c).map(|b| geometry::transform_rect(local, b))
            })
            .reduce(|a, b| a.union(b)),
        crate::resolve::MaskParts::Own => local_box(doc, res, id),
    }
}

/// The box a boolean draws its failure placeholder in, in its own local space, or
/// `None` for a working boolean and every other kind.
///
/// `Some` exactly when [`Resolved::boolean_failed`] is (§15 D298): operands that
/// genuinely cancel draw nothing correctly and get no cross. The box is the
/// operands' union, [`local_box`]'s fallthrough when there is no cached outline.
/// The scene walk, hit test, `Resolved`'s bounds and the SVG writer all ask it, so
/// drawing, click target and cull box are one rectangle.
pub fn boolean_placeholder(doc: &Document, res: &Resolved, id: NodeId) -> Option<Rect> {
    res.boolean_failed(id)
        .then(|| local_box(doc, res, id))
        .flatten()
}

/// Where `id`'s transforms pivot, in world space.
///
/// The composition of [`local_box`], the node's own [`crate::Pivot`] and its world
/// transform, so core's gestures ([`crate::build::flip`]) and the app ask the same
/// question of the committed tree. The app's canvas reads the same three factors
/// from the preview layer to track a gesture in flight.
pub fn pivot_world(doc: &Document, res: &Resolved, id: NodeId) -> Option<Point> {
    let node = doc.get(id)?;
    let local = local_box(doc, res, id)?;
    Some(res.world_transform(id)? * geometry::pivot_point(node.pivot(), local))
}

/// The unbroken run of group-like ancestors above `id` — groups, booleans and
/// the frames between them — **outermost first**, stopping below `inside` when
/// given.
///
/// This is what "clicking a grouped layer selects the group" needs: the hit test
/// finds a leaf and the picker decides how far up to hand the selection. The run
/// stops at the first ancestor that is neither a group, a boolean nor a frame.
///
/// A frame inside another frame or a group is a rung, as a group is: a card frame
/// in a row is part of the row, so a click on its text selects the outermost such
/// rung and each double-click steps one level in. Only a frame sitting on its
/// page ([`is_page_frame`]) is dropped, which keeps a page frame's contents
/// directly clickable.
///
/// An instance root is a rung of its own whatever its kind (§15 D981 (b)), an
/// exception to §15 D22 only for instance roots.
///
/// `inside` is the group the user has stepped into: it and everything above are
/// not candidates. An `inside` not on the chain leaves the result unchanged, which
/// tells the caller the click landed outside and the isolation should end.
pub fn group_chain(doc: &Document, id: NodeId, inside: Option<NodeId>) -> Vec<NodeId> {
    // Asked of the container the user stepped into, nothing above it is a
    // candidate; a stepped-into frame is clicked on its background (§15 D876), and
    // the walk from its parent would otherwise hand back the row it sits in.
    if Some(id) == inside {
        return Vec::new();
    }
    let mut chain = Vec::new();
    let mut cursor = doc.get(id).and_then(|n| n.parent());
    let mut reached_inside = false;
    while let Some(c) = cursor {
        if Some(c) == inside {
            reached_inside = true;
            break;
        }
        let Some(node) = doc.get(c) else { break };
        if !steps_into(node.kind()) && !is_frame(node.kind()) {
            break;
        }
        chain.push(c);
        cursor = node.parent();
    }
    // A page frame is not a rung, unless the walk stopped at `inside` (everything
    // below it is inside a group). An instance root picks like a group (§15 D981
    // (b)) and is kept.
    let nodes = doc.node_map();
    if !reached_inside
        && let Some(&last) = chain.last()
        && is_page_frame(doc, last)
        && !doc
            .get(last)
            .is_some_and(|n| crate::component::is_instance_root(nodes, n))
    {
        chain.pop();
    }
    chain.reverse();
    chain
}

fn is_frame(kind: &crate::node::NodeKind) -> bool {
    matches!(kind, crate::node::NodeKind::Artboard { .. })
}

/// Whether `id` is a frame sitting directly on its page: a page container, which
/// wears a name tag and is picked by it or its edge, where a frame inside another
/// frame or a group is picked as a group is. Never an icon's frame
/// ([`is_icon_frame`]).
pub fn is_page_frame(doc: &Document, id: NodeId) -> bool {
    is_top_frame(doc, id) && !is_icon_frame(doc, id)
}

/// Whether `id` is any frame sitting directly on its page, an icon's included: what
/// owns a timeline, which a layer moved onto the page still plays on.
pub fn is_top_frame(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| is_frame(n.kind()) && n.parent().is_some_and(|p| doc.is_page(p)))
}

/// Whether `id` is the size box an inserted icon came in: a frame carrying the
/// icon's credit and holding its art alone. A layer, not a container: it picks as a
/// group wherever it sits, and nothing drawn, dropped or pasted lands in it. Made a
/// main or placed as an instance, it is a component like any other.
///
/// The credit alone does not say so: it follows the art through *Detach* and
/// *Ungroup* onto frames a person built, which stay frames.
pub fn is_icon_frame(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| {
        is_frame(n.kind())
            && n.credit()
                .is_some_and(|c| c.kind == crate::credit::CreditKind::Icon)
            && !n.component()
            && !crate::component::is_instance_root(doc.node_map(), n)
            && matches!(n.children(), [art] if doc.get(*art).is_some_and(|a| {
                !is_frame(a.kind()) && !matches!(a.kind(), crate::node::NodeKind::Text { .. })
            }))
    })
}

/// The kinds [`group_chain`] walks through: the containers a click resolves upward
/// past.
///
/// A boolean behaves as a group: its operands are not drawn (`scene::paint_node`),
/// so a click on one means the boolean; double-clicking still steps inside to edit
/// an operand. A named function so `node`'s matrix can assert the sets it divides
/// `NodeKind` into (§15 D668).
pub(crate) fn steps_into(kind: &crate::node::NodeKind) -> bool {
    matches!(
        kind,
        crate::node::NodeKind::Group | crate::node::NodeKind::Boolean { .. }
    )
}

/// Whether `id` is locked, or sits anywhere inside something that is.
///
/// A locked group locks its contents. Every refusal that protects a layer from
/// being changed asks this, not [`crate::Node::locked`], which answers only about
/// the node's own flag. Locked alone, deliberately: a hidden layer is still
/// editable, since hiding says "do not draw" and locking says "do not change".
///
/// The lock control and its label must read [`crate::Node::locked`] instead:
/// `ToggleLocked` writes the node's own flag, so a row reading this would offer
/// *Unlock* on a layer whose own flag is clear and appear to do nothing.
pub fn is_effectively_locked(doc: &Document, id: NodeId) -> bool {
    // A node not in the document cannot be edited either; `false` would be a
    // licence, not a refusal.
    doc.self_and_ancestors(id)
        .any(|c| doc.get(c).is_none_or(|n| n.locked()))
}

/// Whether `ancestor` is on `id`'s parent chain (or is `id` itself).
pub fn is_within(doc: &Document, id: NodeId, ancestor: NodeId) -> bool {
    doc.self_and_ancestors(id).any(|c| c == ancestor)
}

/// When a box joins the row of boxes [`reading_order`] is gathering, measured
/// against the row's first box. Two rules on purpose: frames on a page sit a
/// few units out of line and are read by their tops, while siblings inside a
/// frame are read by their centres. Batch rename's bands, which also lift out
/// holders and spanners, are a third reading kept in the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rows {
    /// Its top is above the first box's middle: Present's and the contrast
    /// check's frames. Ties on the top are read left to right first.
    TopAboveMiddle,
    /// Its centre lies within the first box's height: Pick's and the arrows'
    /// siblings. Ties on the top keep their given order.
    CentreWithin,
}

/// `boxes` as the eye reads them on a canvas: rows top to bottom by `rule`,
/// each left to right.
pub fn reading_order<T>(mut boxes: Vec<(T, Rect)>, rule: Rows) -> Vec<T> {
    match rule {
        Rows::TopAboveMiddle => {
            boxes.sort_by(|a, b| a.1.y0.total_cmp(&b.1.y0).then(a.1.x0.total_cmp(&b.1.x0)))
        }
        Rows::CentreWithin => boxes.sort_by(|a, b| a.1.y0.total_cmp(&b.1.y0)),
    }
    let mut rows: Vec<Vec<(T, Rect)>> = Vec::new();
    for (t, b) in boxes {
        let joins = |first: Rect| match rule {
            Rows::TopAboveMiddle => b.y0 < first.center().y,
            Rows::CentreWithin => (first.y0..=first.y1).contains(&b.center().y),
        };
        match rows.last_mut() {
            Some(row) if joins(row[0].1) => row.push((t, b)),
            _ => rows.push(vec![(t, b)]),
        }
    }
    rows.into_iter()
        .flat_map(|mut row| {
            row.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
            row.into_iter().map(|(t, _)| t)
        })
        .collect()
}

/// What encloses a layer above it: a boolean, a main component, an instance
/// (an ancestor linked to a main). The tools that add, move or bake layers
/// refuse inside some of these, each stating its own policy over this one walk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Enclosure {
    pub boolean: bool,
    pub main: bool,
    pub instance: bool,
}

/// What encloses `id` among its ancestors (itself not included).
pub fn enclosure(doc: &Document, id: NodeId) -> Enclosure {
    let mut e = Enclosure::default();
    for n in doc.ancestors(id).filter_map(|a| doc.get(a)) {
        e.boolean |= matches!(n.kind(), crate::NodeKind::Boolean { .. });
        e.main |= n.component();
        e.instance |= n.link().is_some();
    }
    e
}

/// Whether a click at `p` (world) falls outside what masking leaves of `id`.
///
/// Two readings of one fact: a mask is never hit (it paints nothing; the layers
/// panel and a marquee still reach it through bounds), and masked content is hit
/// only inside its mask — outside it, under an inverted one. Every ancestor is
/// asked, since a mask two levels up clips this layer just as surely.
fn masked_away(doc: &Document, res: &Resolved, id: NodeId, p: Point) -> bool {
    masked_away_at(doc, res, id, &|_| p)
}

/// [`masked_away`] with each mask asked at `at(mask)`.
fn masked_away_at(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    at: &dyn Fn(NodeId) -> Point,
) -> bool {
    let mut cursor = id;
    loop {
        let Some(node) = doc.get(cursor) else {
            return false;
        };
        if node.mask() {
            return true;
        }
        let Some(parent) = node.parent() else {
            return false;
        };
        // The mask's outline is in its parent's space: invert the parent's world
        // transform, never the mask's, which would apply its local twice. A mask
        // with no geometry falls through to the next ancestor, since `None` means
        // "masks nothing" and must not stop the runs above being asked.
        if let Some(mask) = doc.governing_mask(cursor)
            && let Some(pw) = res.world_transform(parent)
            && let Some(path) = res.mask_path(doc, mask)
            && path.contains(pw.inverse() * at(mask))
                == doc.get(mask).is_some_and(|m| m.mask_inverted())
        {
            return true;
        }
        cursor = parent;
    }
}

/// Whether a click at `p` (world) falls outside a frame that clips `id`: a
/// clipping frame shows its content only inside its own box, so what it cuts away
/// is never hit. Every ancestor is asked, as [`masked_away`] asks them.
fn clipped_away(doc: &Document, res: &Resolved, id: NodeId, p: Point) -> bool {
    clipped_away_at(doc, res, id, &|_| p)
}

/// [`clipped_away`] with each clipping frame asked at `at(frame)`.
fn clipped_away_at(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    at: &dyn Fn(NodeId) -> Point,
) -> bool {
    doc.ancestors(id).any(|a| {
        doc.get(a).is_some_and(|node| {
            node.clip() && node.kind().clips_children() && !inside_clip(doc, res, a, at(a))
        })
    })
}

/// Whether the world point `p` is inside the clip frame `id` draws: its own
/// outline, rounded corners and all, without its stroke, as the scene walk
/// clips to it.
fn inside_clip(doc: &Document, res: &Resolved, id: NodeId, p: Point) -> bool {
    let (Some(world), Some(kind)) = (res.world_transform(id), res.used_kind(doc, id)) else {
        return false;
    };
    geometry::local_path(kind).is_some_and(|path| path.contains(world.inverse() * p))
}

/// The world box the frames clipping `id` leave it, as an axis-aligned box: the
/// intersection of every clipping ancestor's own box. `None` when no frame
/// clips it. A marquee reads a layer's bounds cut to it, so it never takes a
/// layer only where a frame hides it.
pub fn clip_box(doc: &Document, res: &Resolved, id: NodeId) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for a in doc.ancestors(id) {
        let node = doc.get(a)?;
        if node.clip()
            && node.kind().clips_children()
            && let (Some(w), Some(b)) = (res.world_transform(a), local_box(doc, res, a))
        {
            let own = w.transform_rect_bbox(b);
            out = Some(out.map_or(own, |o| o.intersect(own)));
        }
    }
    out
}

/// The node on `page` whose outline passes within `slop` of `p`, nearest first:
/// the query behind the Text tool's *type along this path* affordance (§15 D408).
///
/// [`hit_test`]'s complement: that asks what the pointer is over, this asks what it
/// is on the edge of, the only way a rail can be picked. At a shape's middle
/// `hit_test` reports the shape and this reports nothing. Nearest wins, not
/// topmost, since two outlines can both be within tolerance and the one being
/// traced is meant.
///
/// Excluded: text (its outline must not shadow *edit that text*), frames (a frame's
/// edge is a boundary, not a curve), booleans (a limitation: their outline lives in
/// `Resolved`, not [`geometry::local_path`], which `build::text_on_new_path` also
/// reads; this is the only door onto a rail, §15 D409), and a boolean's operands
/// (§15 D453; a `Subtract`'s subtrahend has an edge on the result's silhouette),
/// enforced by ancestry in the loop below. What governs is a node's role, not its
/// kind (§15 D456): a mask is never picked and masked content only inside its
/// mask, [`masked_away`]'s question as in [`hit_test`]. The two doors deliberately
/// differ on a boolean's operands, which `hit_test` resolves through `group_chain`.
///
/// `slop` is in world units, the caller's number for [`hit_test`]'s reason.
pub fn outline_at(
    res: &Resolved,
    doc: &Document,
    page: NodeId,
    p: Point,
    slop: f64,
) -> Option<NodeId> {
    use crate::node::NodeKind;
    use kurbo::ParamCurveNearest;

    /// How exactly the nearest point on a segment is solved. Loose on purpose: the
    /// answer is thresholded against a band several units wide, and this runs every
    /// frame the tool is in hand.
    const ACCURACY: f64 = 0.1;

    let area = Rect::new(p.x - slop, p.y - slop, p.x + slop, p.y + slop);
    let mut best: Option<(NodeId, f64)> = None;
    for id in res.candidates_intersecting(page, area) {
        if !is_effectively_interactable(doc, id) {
            continue;
        }
        let Some(node) = doc.get(id) else { continue };
        // Text has no outline to type along; the roles that may not become a rail
        // are `text_on_new_path`'s question, not [`is_effectively_interactable`]'s,
        // which must let a boolean's operand through to `group_chain`.
        if matches!(node.kind(), NodeKind::Text { .. }) || !crate::build::is_rail_artwork(doc, id) {
            continue;
        }
        // Nor is ink a mask has clipped away (§15 D456). Behind the cheap
        // rejections on purpose: `mask_path` is the most expensive question here.
        if masked_away(doc, res, id, p) {
            continue;
        }
        let (Some(path), Some(world)) = (
            res.used_kind(doc, id).and_then(geometry::local_path),
            res.world_transform(id),
        ) else {
            continue;
        };
        let mut in_world = path;
        in_world.apply_affine(world);
        // A segment is rejected by its own box before it is solved (§15 D507):
        // `PathSeg::nearest` is a quintic root-find per cubic, and the work scales
        // with segments, not the nodes the candidate query bounds. The box is the
        // control hull, which contains the curve, so only segments that were going
        // to lose are rejected. The benchmark is on
        // `a_many_segment_outline_answers_the_same_with_the_segment_reject`.
        let mut d2 = f64::INFINITY;
        // The squared distance a segment has to beat: the band to begin with,
        // then the nearest found so far.
        let mut cap = slop * slop;
        for seg in in_world.segments() {
            // The control hull, not `PathSeg::bounding_box()`, whose per-axis
            // root-find gives back half of what the reject is worth.
            let b = seg_hull(&seg);
            // Squared distance from `p` to the box, zero inside it. Written out
            // because `inflate(…).contains(p)` is half-open and would reject a
            // segment lying exactly on the tolerance.
            let dx = (b.x0 - p.x).max(p.x - b.x1).max(0.0);
            let dy = (b.y0 - p.y).max(p.y - b.y1).max(0.0);
            if dx * dx + dy * dy > cap {
                continue;
            }
            let n = seg.nearest(p, ACCURACY).distance_sq;
            if n < d2 {
                d2 = n;
                cap = n;
            }
        }
        if d2 <= slop * slop && best.is_none_or(|(_, b)| d2 < b) {
            best = Some((id, d2));
        }
    }
    best.map(|(id, _)| id)
}

/// The box of a segment's control points, a conservative bound on the curve.
///
/// A Bézier lies inside its control points' hull, so a reject on this box never
/// changes the answer; too generous only costs a wasted solve. It is four min/max
/// pairs, where `PathSeg::bounding_box()` solves the derivative's roots per axis.
fn seg_hull(seg: &kurbo::PathSeg) -> Rect {
    use kurbo::PathSeg;
    let pts: &[Point] = match seg {
        PathSeg::Line(l) => &[l.p0, l.p1],
        PathSeg::Quad(q) => &[q.p0, q.p1, q.p2],
        PathSeg::Cubic(c) => &[c.p0, c.p1, c.p2, c.p3],
    };
    let (mut x0, mut y0) = (f64::INFINITY, f64::INFINITY);
    let (mut x1, mut y1) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for q in pts {
        x0 = x0.min(q.x);
        y0 = y0.min(q.y);
        x1 = x1.max(q.x);
        y1 = y1.max(q.y);
    }
    Rect::new(x0, y0, x1, y1)
}

/// A node is interactable only if it and every ancestor are visible and none is
/// locked (Figma: hidden/locked layers don't receive canvas clicks).
///
/// The lock half is [`is_effectively_locked`] rather than a second walk: two
/// spellings of one rule is how §15 D266 happened, and a weaker lock reading
/// always looks like it works.
fn is_effectively_interactable(doc: &Document, id: NodeId) -> bool {
    is_interactable_by(doc, id, &|c| doc.shown(c))
}

/// [`is_effectively_interactable`] with each layer shown when `shown(layer)`.
fn is_interactable_by(doc: &Document, id: NodeId, shown: &dyn Fn(NodeId) -> bool) -> bool {
    if is_effectively_locked(doc, id) {
        return false;
    }
    doc.self_and_ancestors(id)
        .all(|c| doc.contains(c) && shown(c))
}

/// Child-index path from the root to `id`. Lexicographic ordering of these
/// paths matches paint order (later = on top).
pub fn paint_path(doc: &Document, id: NodeId) -> Vec<usize> {
    let mut path = Vec::new();
    let mut current = id;
    while let Some(node) = doc.get(current) {
        let Some(parent_id) = node.parent() else {
            break;
        };
        let parent = doc.get(parent_id).expect("parent exists");
        let index = parent
            .children()
            .iter()
            .position(|c| *c == current)
            .expect("node listed in parent");
        path.push(index);
        current = parent_id;
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    //! `group_chain` and `reading_order` tests; `hit_test` and `local_box` are exercised through other
    //! suites.

    use super::*;
    use crate::IdSource;
    use crate::node::{BoolOp, NodeKind};
    use crate::op::{Operation, Transaction};
    use kurbo::{Affine, Size};

    /// A short box beside a tall one, its top below the tall one's middle but its
    /// centre within its height: a row of its own by the tops, the same row by
    /// the centres.
    /// flip: `Rows::CentreWithin` joining by the top → fails at "by the centres".
    #[test]
    fn the_two_row_rules_read_a_short_box_beside_a_tall_one_apart() {
        let tall = ("tall", Rect::new(0.0, 0.0, 100.0, 100.0));
        let short = ("short", Rect::new(-50.0, 60.0, -10.0, 70.0));
        assert_eq!(
            reading_order(vec![tall, short], Rows::TopAboveMiddle),
            ["tall", "short"],
            "by the tops"
        );
        assert_eq!(
            reading_order(vec![tall, short], Rows::CentreWithin),
            ["short", "tall"],
            "by the centres"
        );
    }

    fn create(doc: &mut Document, id: NodeId, parent: NodeId, kind: NodeKind) {
        let index = doc.get(parent).map_or(0, |n| n.children().len());
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(Affine::IDENTITY),
            name: None,
        }]))
        .expect("the fixture builds");
    }

    fn leaf() -> NodeKind {
        NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        }
    }

    fn frame() -> NodeKind {
        NodeKind::Artboard {
            size: Size::new(800.0, 600.0),
            corner_radii: kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        }
    }

    /// Root → Artboard → outer `Group` → inner `Group` → a rect, plus a second
    /// artboard's rect well away from all of it.
    struct Nest {
        doc: Document,
        board: NodeId,
        outer: NodeId,
        inner: NodeId,
        rect: NodeId,
        elsewhere: NodeId,
    }

    fn nest() -> Nest {
        let mut ids = IdSource::new(0xC0FFEE);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        let outer = ids.mint();
        let inner = ids.mint();
        let rect = ids.mint();
        let other_board = ids.mint();
        let elsewhere = ids.mint();
        create(&mut doc, board, root, frame());
        create(&mut doc, outer, board, NodeKind::Group);
        create(&mut doc, inner, outer, NodeKind::Group);
        create(&mut doc, rect, inner, leaf());
        create(&mut doc, other_board, root, frame());
        create(&mut doc, elsewhere, other_board, leaf());
        Nest {
            doc,
            board,
            outer,
            inner,
            rect,
            elsewhere,
        }
    }

    /// The chain is outermost first and stops below the frame. The order matters
    /// because `canvas::pick_from_chain` reads the slice positionally. The stop is
    /// asserted by the chain's whole value, since "the frame is absent" would pass a
    /// chain that stopped one group early.
    #[test]
    fn a_group_chain_is_outermost_first_and_stops_below_the_frame() {
        let n = nest();
        assert_eq!(
            group_chain(&n.doc, n.rect, None),
            vec![n.outer, n.inner],
            "outermost first, and the artboard is not a candidate"
        );
        assert_eq!(
            group_chain(&n.doc, n.inner, None),
            vec![n.outer],
            "asked of the inner group, the run is just what is above it"
        );
        assert!(
            group_chain(&n.doc, n.elsewhere, None).is_empty(),
            "a layer sitting straight on a frame has no chain at all"
        );
        assert!(
            group_chain(&n.doc, n.board, None).is_empty(),
            "and neither does the frame"
        );
    }

    /// A frame inside a group is a rung of the chain and a frame outside every
    /// group is not (§15 D876): Root → frame → row `Group` → card frame → text.
    ///
    /// The first assertion pins the plain click, the second stepping into the row
    /// (trimming there would pop the card and skip a level).
    ///
    /// flip: the frame arm dropped from the walk's continue condition → fails at
    /// the first assertion (`[]` against `[row, card]`); the trailing-frame trim
    /// removed → fails there too (`[board, row, card]`); the `id == inside` early
    /// return flipped → fails at the last assertion (`[row]`).
    #[test]
    fn a_frame_inside_a_group_is_a_rung_and_a_page_is_not() {
        let mut ids = IdSource::new(0xCA4D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        let row = ids.mint();
        let card = ids.mint();
        let text = ids.mint();
        create(&mut doc, board, root, frame());
        create(&mut doc, row, board, NodeKind::Group);
        create(&mut doc, card, row, frame());
        create(&mut doc, text, card, leaf());

        assert_eq!(
            group_chain(&doc, text, None),
            vec![row, card],
            "the row, then the card; the page is not a rung"
        );
        assert_eq!(
            group_chain(&doc, text, Some(row)),
            vec![card],
            "stepped into the row, the card is the next level"
        );
        assert!(
            group_chain(&doc, text, Some(card)).is_empty(),
            "stepped into the card, the click picks the text itself"
        );
        assert_eq!(
            group_chain(&doc, card, None),
            vec![row],
            "and a click on the card's own body selects the row"
        );
        assert!(
            group_chain(&doc, card, Some(card)).is_empty(),
            "stepped into the card, a click on its body is the card"
        );
    }

    /// A frame inside a frame is a rung with no group around it: page frame →
    /// section frame → card frame → text picks the section, then the card.
    /// flip: trim every trailing frame, not the page frame alone → fails at the
    /// first assertion (`[]`).
    #[test]
    fn a_frame_inside_a_frame_picks_as_a_group() {
        let mut ids = IdSource::new(0xF4F4);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (board, section, card, text) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        create(&mut doc, board, root, frame());
        create(&mut doc, section, board, frame());
        create(&mut doc, card, section, frame());
        create(&mut doc, text, card, leaf());
        assert_eq!(group_chain(&doc, text, None), vec![section, card]);
        assert_eq!(group_chain(&doc, text, Some(section)), vec![card]);
        assert!(is_page_frame(&doc, board) && !is_page_frame(&doc, section));
    }

    /// A boolean behaves as a group for a click: otherwise the click selects an
    /// operand, which `scene::paint_node` never draws.
    ///
    /// flip: `| NodeKind::Boolean { .. }` deleted from `steps_into` → fails at "a
    /// click on an operand means the boolean" (`[]` against the boolean's id).
    #[test]
    fn a_boolean_is_a_group_as_far_as_a_click_is_concerned() {
        let mut ids = IdSource::new(0xB001);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let board = ids.mint();
        let boolean = ids.mint();
        let operand = ids.mint();
        let other = ids.mint();
        create(&mut doc, board, root, frame());
        create(
            &mut doc,
            boolean,
            board,
            NodeKind::Boolean {
                op: BoolOp::Subtract,
            },
        );
        create(&mut doc, operand, boolean, leaf());
        create(&mut doc, other, boolean, leaf());

        assert_eq!(
            group_chain(&doc, operand, None),
            vec![boolean],
            "a click on an operand means the boolean"
        );
        assert_eq!(
            group_chain(&doc, other, None),
            vec![boolean],
            "and so does a click on the one being subtracted"
        );
    }

    /// A boolean paints its result, not its operands: an Intersect of two offset
    /// rects paints where both lie and not where only one does.
    /// flip: `paints_at` without `under_boolean` → fails at "one operand alone".
    #[test]
    fn a_boolean_paints_its_result_not_its_operands() {
        let mut ids = IdSource::new(0xB002);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let page = doc.first_page();
        let (boolean, a, b) = (ids.mint(), ids.mint(), ids.mint());
        create(
            &mut doc,
            boolean,
            page,
            NodeKind::Boolean {
                op: BoolOp::Intersect,
            },
        );
        create(&mut doc, a, boolean, leaf());
        create(&mut doc, b, boolean, leaf());
        doc.apply(&Transaction(vec![Operation::SetTransform {
            id: b,
            transform: Affine::translate((5.0, 0.0)),
        }]))
        .expect("moves");
        let res = Resolved::settled(&mut doc);
        assert!(
            paints_at(&res, &doc, boolean, Point::new(7.0, 5.0)),
            "where both lie"
        );
        assert!(
            !paints_at(&res, &doc, boolean, Point::new(2.0, 5.0)),
            "one operand alone"
        );
        // Picking sees what is drawn too: an overhang is no hit, unless the
        // boolean was stepped into, where each operand is a layer of its own.
        // flip: `hit_test_posed` without its boolean-ancestor filter → fails at
        // "nothing drawn in the overhang".
        let at = |p: Point, entered| {
            hit_test_posed(&res, &doc, page, &[p], 0.0, &|_| p, &|_| true, entered)
        };
        assert!(
            at(Point::new(2.0, 5.0), None).is_empty(),
            "nothing drawn in the overhang"
        );
        assert!(
            at(Point::new(7.0, 5.0), None).contains(&boolean),
            "where it draws"
        );
        assert!(
            at(Point::new(2.0, 5.0), Some(boolean)).contains(&a),
            "stepped in, an operand on its own shape"
        );
        // The boolean's edge keeps the allowance every shape has: the slop, and
        // its stroke's outer half. (11, 5) lies 1 past the result's edge at x 10.
        // flip: `hits_own_shape`'s boolean arm without `near_outline` → fails at
        // "within the slop".
        let near = Point::new(11.0, 5.0);
        let with_slop = hit_test_posed(&res, &doc, page, &[near], 3.0, &|_| near, &|_| true, None);
        assert!(with_slop.contains(&boolean), "within the slop");
        doc.apply(&Transaction(vec![Operation::SetStrokes {
            id: boolean,
            strokes: crate::item::keyed_by_position([crate::Stroke {
                width: 4.0,
                ..Default::default()
            }]),
        }]))
        .expect("strokes");
        let res = Resolved::settled(&mut doc);
        let on_stroke = hit_test_posed(&res, &doc, page, &[near], 0.0, &|_| near, &|_| true, None);
        assert!(on_stroke.contains(&boolean), "on the stroke's outer half");
    }

    /// Isolation excludes the group stepped into, and leaves the chain unchanged
    /// when the click landed elsewhere, which `canvas::pick_for_click` reads to end
    /// isolation. The two cases fall to different mutations.
    ///
    /// flip: the `inside` break moved below the push → fails at "the group you
    /// stepped into is not a candidate" (`[outer, inner]` against `[inner]`); the
    /// unrelated-`inside` assertion stays green.
    #[test]
    fn stepping_into_a_group_takes_it_and_everything_above_it_off_the_chain() {
        let n = nest();
        assert_eq!(
            group_chain(&n.doc, n.rect, Some(n.outer)),
            vec![n.inner],
            "the group you stepped into is not a candidate, nor is anything above it"
        );
        assert!(
            group_chain(&n.doc, n.rect, Some(n.inner)).is_empty(),
            "stepped all the way in, the click picks the leaf itself"
        );
        assert_eq!(
            group_chain(&n.doc, n.rect, Some(n.elsewhere)),
            group_chain(&n.doc, n.rect, None),
            "an `inside` that is not on the chain leaves it unchanged, which is \
             how the caller knows the click landed outside the isolation"
        );
    }

    /// A point over a chart's bars and its ground hits the chart frame, once, and
    /// none of its parts.
    /// flip: the `chart::owner` map in `hit_test` removed → fails at "the chart, once".
    #[test]
    fn a_chart_is_hit_whole() {
        let mut ids = IdSource::new(0xC4A7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let page = doc.first_page();
        let chart = ids.mint();
        let tx = crate::edit::create_chart(
            chart,
            page,
            0,
            Affine::IDENTITY,
            kurbo::Point::ZERO,
            kurbo::Point::new(480.0, 280.0),
            Some(peniko::Color::WHITE),
            crate::chart::Chart::sample(crate::chart::ChartKind::Column),
        );
        doc.apply(&tx).expect("the chart builds");
        let res = Resolved::settled(&mut doc);
        let parts = doc.get(chart).map_or(0, |n| n.children().len());
        assert!(parts > 0, "settle generated the parts");
        // Low in the plot, where the first category's columns stand on the baseline.
        let mut over_marks = 0;
        for x in (40..440).step_by(4) {
            let p = kurbo::Point::new(f64::from(x), 230.0);
            let hits = hit_test(&res, &doc, page, p, 0.0);
            assert_eq!(hits, vec![chart], "the chart, once, at {p:?}");
            over_marks += usize::from(
                res.candidates_intersecting(page, Rect::from_center_size(p, (1.0, 1.0)))
                    .iter()
                    .any(|id| crate::chart::owner(&doc, *id) == Some(chart)),
            );
        }
        assert!(over_marks > 0, "the probe crossed the chart's parts");
    }
}
