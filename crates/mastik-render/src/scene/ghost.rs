//! Ghosts: a preview's subtrees the document does not hold yet, drawn inline
//! without culling.

use super::*;

/// The box a ghost's progressive blur is laid on, in its own space: [`ramp_box`]'s
/// answer for a node `Resolved` has never seen, in `mastik_core::query::local_box`'s
/// order. Its geometry's box, a laid group's frame, a boolean's outline's, or the
/// union of its children's with slices and masks left out and each run a mask
/// clips cut to the mask's box (an inverted mask cuts nothing).
pub(super) fn ghost_box(ghost: &GhostNode) -> Option<Rect> {
    if let Some(b) = geometry::local_bounds(&ghost.kind, ghost.text.as_ref()) {
        return Some(b);
    }
    if let Some(size) = ghost.frame {
        return Some(Rect::from_origin_size(Point::ORIGIN, size));
    }
    if let NodeKind::Boolean { .. } = &ghost.kind {
        return ghost
            .path
            .as_ref()
            .filter(|p| !p.is_empty())
            .map(|p| p.bounding_box());
    }
    let mut mask_box: Option<Rect> = None;
    ghost
        .children
        .iter()
        .filter(|c| !matches!(c.kind, NodeKind::Slice { .. }))
        .filter_map(|c| {
            let b = ghost_box(c).map(|b| geometry::transform_rect(c.transform, b));
            if c.mask {
                mask_box = b.filter(|_| !c.mask_inverted);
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

/// The world box a ghost's own ink covers: [`effect_bounds`]'s answer for a node
/// `Resolved` has never seen. A container is its children's boxes grown by their
/// stacks, and a frame that does not clip its own parts and its children's; a
/// boolean uses `GhostNode::path`, anything else is
/// [`mastik_core::geometry::world_ink_of_parts`], with a live brush's ink
/// ([`brush_ink_box`]). Hidden or masking children contribute nothing.
fn ghost_ink(
    (doc, ov): (&Document, &RenderOverrides),
    ghost: &GhostNode,
    world: Affine,
) -> Option<Rect> {
    // A run a mask clips draws no further than the mask's box.
    let children = || {
        let mut mask_box: Option<Rect> = None;
        ghost
            .children
            .iter()
            .filter(|c| c.visible)
            .filter_map(|c| {
                let child_world = world * c.transform;
                if c.mask {
                    mask_box = ghost_box(c)
                        .filter(|_| !c.mask_inverted)
                        .map(|b| child_world.transform_rect_bbox(b));
                    return None;
                }
                let base = ghost_ink((doc, ov), c, child_world)?;
                let ink = mastik_core::effect::escaped_by(base, &c.effects, child_world);
                match mask_box {
                    Some(m) => Some(ink.intersect(m)).filter(|i| i.x1 >= i.x0 && i.y1 >= i.y0),
                    None => Some(ink),
                }
            })
            .reduce(|a, b| a.union(b))
    };
    let own = || {
        let parts = mastik_core::geometry::world_ink_of_parts(
            &ghost.kind,
            &ghost.paint,
            world,
            ghost.text.as_ref(),
        );
        let brush = match &ghost.brush {
            Some((brush, Some(ink))) => brush_ink_box(doc, ov, *brush, ink, world),
            _ => None,
        };
        parts.into_iter().chain(brush).reduce(|a, b| a.union(b))
    };
    match &ghost.kind {
        NodeKind::Group | NodeKind::Root => children(),
        NodeKind::Artboard { .. } if !ghost.clip => own()
            .into_iter()
            .chain(children())
            .reduce(|a, b| a.union(b)),
        NodeKind::Boolean { .. } => ghost.path.as_ref().and_then(|p| {
            mastik_core::geometry::world_ink_of_path(p, &ghost.paint, &ghost.kind, world)
        }),
        _ => own(),
    }
}

/// Whether a ghost is too large to draw, by [`drawn_too_large`]'s rule: a
/// frame's own box, a boolean's outline or a leaf's parts, before effects, and
/// ink that cannot be measured counts as too large. A group is never, its
/// children being asked in turn.
fn ghost_too_large(
    at: (&Document, &RenderOverrides),
    ghost: &GhostNode,
    world: Affine,
    base: Affine,
) -> bool {
    let (extent, ink) = match &ghost.kind {
        NodeKind::Group | NodeKind::Root => return false,
        NodeKind::Artboard { .. } => {
            let local = geometry::local_bounds(&ghost.kind, None);
            let ink = local.and_then(|b| geometry::measurable(world.transform_rect_bbox(b)));
            (local.is_some(), ink)
        }
        NodeKind::Boolean { .. } => (
            ghost.path.as_ref().is_some_and(|p| !p.is_empty()),
            ghost_ink(at, ghost, world),
        ),
        kind => (
            geometry::local_bounds(kind, ghost.text.as_ref()).is_some(),
            ghost_ink(at, ghost, world),
        ),
    };
    extent && ink.is_none_or(|b| too_large(b, base))
}

/// Draw a ghost subtree: [`paint_node`]'s walk with children inline and no
/// culling. `doc` supplies the image table that framing reads; `top` says the
/// ghost lands directly on a page, for [`blend_layer`]'s top-level frame;
/// `masking` that it is drawn as a mask's ink; `pass` is one of its
/// [`FxPass`]es, as for [`paint_node_pass`]; `tiles` draws its patterns, which
/// are left out without it.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_ghost<P: ScenePainter>(
    doc: &Document,
    ov: &RenderOverrides,
    ghost: &GhostNode,
    top: bool,
    masking: bool,
    parent_world: Affine,
    base: Affine,
    edges: &Edges<'_>,
    painter: &mut P,
    pass: Option<&FxPass>,
    tiles: Option<&Tiles<'_, '_>>,
) {
    if !ghost.visible {
        return;
    }
    let world = parent_world * ghost.transform;
    // A copy too large to draw is skipped, as the walk skips the layer it will
    // become; never a mask or anything inside one, whose skip would erase what
    // it masks.
    if !masking
        && !ghost.mask
        && ghost_too_large((doc, ov), ghost, world, painter.flatten_base(base))
    {
        return;
    }
    // Not in the document yet, so a bound paint reads in the default mode, but
    // for a previewed chart part, which reads in its chart's.
    let paint = doc.resolved_paint(ov.paint_owner(ghost.id), &ghost.paint);
    // A live brush draws in place of the strokes, over the fills, as on a layer.
    let paint = match ghost.brush {
        Some(_) => {
            let mut p = paint.into_owned();
            p.strokes.clear();
            std::borrow::Cow::Owned(p)
        }
        None => paint,
    };
    // Snaps as the node it will become, or the shape twitches on release; the
    // chrome ghost takes the node arm's exemption.
    let shape_world = match snappable_box(&ghost.kind).filter(|_| !ov.unsnapped(ghost.id)) {
        Some(size) => snapped_box_world(world, base, size),
        None => world,
    };
    let clip = match &ghost.kind {
        NodeKind::Artboard { .. } if ghost.clip => geometry::local_path(&ghost.kind),
        _ => None,
    };
    // The same two-layer arrangement as `paint_node`.
    let frame_stroke = matches!(ghost.kind, NodeKind::Artboard { .. })
        && ghost.paint.strokes.iter().any(|s| s.visible);
    // Measured via [`ghost_ink`], not `local_path`, which answers `None` for
    // groups, text and booleans and omits the stroke expansion.
    // A pass's own stack, in a box sized from the whole one, as in `paint_node_pass`;
    // its ramps on the ghost's box, as there.
    let own: std::borrow::Cow<'_, [mastik_core::Keyed<Effect>]> =
        match ghost.effects.iter().any(|e| e.kind.ramp().is_some()) {
            true => match ghost_box(ghost) {
                Some(b) => mastik_core::effect::ramps_on_box((&ghost.effects[..]).into(), b),
                None => (&ghost.effects[..]).into(),
            },
            false => (&ghost.effects[..]).into(),
        };
    let effects = pass.map_or(&own[..], |p| &p.effects[..]);
    let ghost_effects = crate::effects::any_ink(effects)
        .then(|| ghost_ink((doc, ov), ghost, world))
        .flatten()
        .map(|base| {
            let ink = mastik_core::effect::escaped_by(base, &own, world);
            world.inverse().transform_rect_bbox(ink)
        });
    let blend_layer = if pass.is_some() {
        None
    } else if ghost.blend.isolates(&ghost.kind) {
        Some(ghost.blend)
    } else {
        let top_frame = top && matches!(ghost.kind, NodeKind::Artboard { .. });
        (top_frame && ghost.children.iter().any(ghost_blends)).then_some(BlendMode::Normal)
    };
    if pass.is_none()
        && ghost_effects.is_some()
        && let Some(passes) = shadow_passes(&own)
    {
        draw_passes(painter, blend_layer, &passes, |painter, p| {
            paint_ghost(
                doc,
                ov,
                ghost,
                top,
                masking,
                parent_world,
                base,
                edges,
                painter,
                Some(p),
                tiles,
            );
        });
        return;
    }
    let layers = Layers {
        blend: blend_layer,
        effect: ghost_effects,
        effects,
        shadows: pass.is_some_and(|p| p.shadows),
        world,
        outer_opacity: frame_stroke && ghost.opacity < 1.0,
        opacity: ghost.opacity,
        clip,
        shape_world,
    };
    layers.push_outer(painter);
    // Opened once: nothing leaves a ghost.
    let needs_layer = layers.needs_clip();
    if needs_layer {
        layers.push_clip(painter);
    }
    paint_shape_tiled(
        doc,
        &Painted {
            kind: &ghost.kind,
            paint: std::borrow::Cow::Borrowed(&*paint),
            rule: ghost.rule.into(),
            text: ghost.text.as_ref(),
            path: ghost.path.as_ref(),
            // Never for a ghost: the original underneath carries the mark.
            placeholder: None,
            detail: None,
            stroke_device: strokes_snap(&ghost.kind, ov, ghost.id).then(|| (base * world, edges)),
            base,
            filters: Vec::new(),
            decorations: Some(RunInk::All),
            runs: RunInk::All,
        },
        shape_world,
        painter,
        tiles,
    );
    if let Some((brush, Some(ink))) = &ghost.brush {
        paint_brush(doc, ov, *brush, ink, world, base, edges, painter);
    }
    // A ghost boolean's children are its inputs too: the walk stops, as in
    // `paint_node`.
    if matches!(ghost.kind, NodeKind::Boolean { .. }) {
        if needs_layer {
            painter.pop_layer();
        }
        // `ghost_ink` reads `GhostNode::path` for a boolean, so `ghost_effects`
        // can be `Some` here and the pops are load-bearing.
        layers.pop_outer(painter);
        return;
    }
    // A ghost masks its own children; nothing leaves a ghost, so no `escape_clip`.
    let mut mask = MaskRun::default();
    let end_run = |painter: &mut P, mask: &mut MaskRun, ghost: &GhostNode| {
        if let Some((_, ink)) = mask.ink_to_composite() {
            let layers = push_ink_mask(painter, ink);
            paint_ghost(
                doc, ov, ghost, false, true, world, base, edges, painter, None, tiles,
            );
            for _ in 0..layers {
                painter.pop_layer();
            }
        }
        mask.close(painter);
    };
    // The ghost the open run is masked by; a ghost forest is not looked up by id.
    let mut alpha_ghost: Option<&GhostNode> = None;
    for child in &ghost.children {
        if child.mask {
            if let Some(g) = alpha_ghost.take() {
                end_run(painter, &mut mask, g);
            } else {
                mask.close(painter);
            }
            mask.kind = run_kind(
                child.mask_mode,
                child.mask_inverted,
                child.id,
                child.visible,
                || ghost_mask_geometry(child),
            );
            // `alpha_ghost` must stay `None` for a hidden mask, or `end_run`
            // pushes the mask layer `run_kind` declined.
            if matches!(mask.kind, Some(RunKind::Ink(..))) {
                alpha_ghost = Some(child);
            }
            continue;
        }
        mask.reopen(painter, world);
        paint_ghost(
            doc, ov, child, false, masking, world, base, edges, painter, None, tiles,
        );
    }
    if let Some(g) = alpha_ghost.take() {
        end_run(painter, &mut mask, g);
    } else {
        mask.close(painter);
    }
    if needs_layer {
        painter.pop_layer();
    }
    if frame_stroke && let Some(frame) = geometry::local_path(&ghost.kind) {
        paint_frame_strokes(
            doc,
            painter,
            shape_world,
            base,
            &ghost.kind,
            &paint,
            &frame,
            tiles,
        );
    }
    layers.pop_outer(painter);
}
