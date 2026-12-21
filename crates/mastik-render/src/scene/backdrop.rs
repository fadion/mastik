//! Background blurs and glass: the backdrop repainted behind a layer, and a
//! glass's rim.

use super::*;

/// Device units per world unit on [`drawn_children_ink`]'s grid: fine enough
/// that a snapped box is within a ten-thousandth of a unit of its exact place.
pub(super) const MEASURE_GRID: f64 = 10_000.0;

/// The outline a background blur shows through, in the node's own space: its
/// shape, a boolean's result, type's glyphs, a group's children's outlines
/// united as a mask's are. `None` when there is no area to show it in.
pub(super) fn backdrop_shape(
    doc: &Document,
    res: &Resolved,
    ov: &RenderOverrides,
    id: NodeId,
    painted: &Painted<'_>,
) -> Option<BezPath> {
    let path = match painted.kind {
        NodeKind::Text { .. } => mastik_core::text::outline(painted.text?),
        NodeKind::Group | NodeKind::Root => {
            let node = doc.get(id)?;
            let inner: Vec<BezPath> = ov
                .children_of(id)
                .unwrap_or(node.children())
                .iter()
                .filter(|c| !doc.get(**c).is_some_and(|n| n.mask()))
                .filter_map(|c| mask_geometry(doc, res, ov, *c))
                .chain(
                    ov.landing_ghosts_of(id)
                        .filter(|g| !g.node.mask)
                        .filter_map(|g| ghost_mask_geometry(&g.node)),
                )
                .collect();
            mastik_core::boolean::evaluate(mastik_core::BoolOp::Union, &inner)?
        }
        kind => painted
            .path
            .cloned()
            .or_else(|| geometry::local_path(kind))?,
    };
    (!path.elements().is_empty()).then_some(path)
}

/// The box a progressive blur's ramp of node `id` is laid on, in its own space:
/// its geometry's box as drawn, or for a container the box its children make,
/// under the preview when `previewed` (it or something under it is patched).
pub(super) fn ramp_box(
    (doc, res, ov): (&Document, &Resolved, &RenderOverrides),
    id: NodeId,
    painted: &Painted<'_>,
    previewed: bool,
) -> Option<Rect> {
    if let Some(b) = geometry::local_bounds(painted.kind, painted.text) {
        return Some(b);
    }
    match previewed {
        true => previewed_box((doc, res, ov), id, painted.path),
        false => mastik_core::query::local_box(doc, res, id),
    }
}

/// `mastik_core::query::local_box` under the preview, in its order: a laid
/// group's frame, a boolean's outline (`path`, as drawn), else the union of
/// its children's boxes at their previewed places, the copies landing in it
/// among them. A container holding a mask answers the committed box, whose
/// masked runs this does not cut.
fn previewed_box(
    (doc, res, ov): (&Document, &Resolved, &RenderOverrides),
    id: NodeId,
    path: Option<&BezPath>,
) -> Option<Rect> {
    let node = doc.get(id)?;
    let over = ov.get(id);
    if let Some(size) = over.and_then(|o| o.frame).or_else(|| res.used_frame(id)) {
        return Some(Rect::from_origin_size(Point::ORIGIN, size));
    }
    if let NodeKind::Boolean { .. } = node.kind() {
        let path = path
            .or_else(|| ov.boolean_path(id))
            .or_else(|| res.boolean_path(id));
        return path.filter(|p| !p.is_empty()).map(|p| p.bounding_box());
    }
    let children = ov.children_of(id).unwrap_or(node.children());
    if children
        .iter()
        .any(|c| doc.get(*c).is_some_and(|n| n.mask()))
    {
        return mastik_core::query::local_box(doc, res, id);
    }
    let child_box = |c: NodeId| -> Option<Rect> {
        let n = doc.get(c)?;
        if matches!(n.kind(), NodeKind::Slice { .. }) {
            return None;
        }
        let o = ov.get(c);
        let local = o
            .and_then(|o| o.transform)
            .or_else(|| res.used_local(doc, c))?;
        let kind = o
            .and_then(|o| o.kind.as_ref())
            .or_else(|| res.used_kind(doc, c))?;
        let text = o
            .and_then(|o| o.text.as_ref())
            .or_else(|| res.text_layout(c));
        let b = geometry::local_bounds(kind, text)
            .or_else(|| previewed_box((doc, res, ov), c, None))?;
        Some(geometry::transform_rect(local, b))
    };
    children
        .iter()
        .filter_map(|c| child_box(*c))
        .chain(
            ov.landing_ghosts_of(id)
                .filter(|g| !g.node.mask)
                .filter_map(|g| {
                    super::ghost::ghost_box(&g.node)
                        .map(|b| geometry::transform_rect(g.node.transform, b))
                }),
        )
        .reduce(|a, b| a.union(b))
}

/// A closed outline and the transform it is drawn under.
#[derive(Clone, Copy)]
pub(super) struct Outline<'a> {
    pub(super) at: Affine,
    pub(super) path: &'a BezPath,
    pub(super) rule: ClipRule,
}

/// Draw what lies behind node `id` inside its outline, through the background
/// blurs and glasses of `effects` (which read as far as `reach` past it, any
/// ramp already laid on the node's box), replacing what is already there at the
/// node's `opacity`.
///
/// With no glass, the background blurs are one blur ([`backdrop_chain`]); a
/// glass's layer carries the outline as well, which its bend is measured from,
/// and a second glass works on what the first one left.
///
/// What lies behind is everything the walk drew before the node inside the
/// nearest enclosing container that draws into a layer of its own (CSS's
/// backdrop root), or since the walk began when none does, repainted into an
/// effect buffer blurred as a layer blur is. The outline is erased at the
/// opacity and the blurred copy added into the hole at the same opacity, which
/// is the mix `(1 − o)·under + o·blurred` at any coverage. Drawn over instead,
/// the erased pixels would be faded a second time. Where a clip layer sits
/// between that container and the node, the erase reaches only into the clip
/// layer, and a translucent backdrop lets what is under it through. The canvas's
/// ground ([`ScenePainter::ground`]) is part of a backdrop read from the walk's
/// start. Under a clipping frame the backdrop ends at its edge and is mirrored
/// past it ([`clip_box`]). A layer met inside a repaint draws without its own
/// backdrop, which bounds the cost at one repaint per layer and mirror.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_backdrop<P: ScenePainter>(
    (doc, res, ov): (&Document, &Resolved, &RenderOverrides),
    id: NodeId,
    shape: Outline<'_>,
    (effects, reach): (&[mastik_core::Keyed<Effect>], f64),
    opacity: f32,
    base: Affine,
    edges: &Edges<'_>,
    painter: &mut P,
    walk: &Walk<'_>,
) {
    // What the blur reads: the outline's box grown by the blur's reach.
    let local = shape.path.bounding_box().inflate(reach, reach);
    // The repaint culls to that box in the world, a little wider so an edge's
    // antialiasing is not cut.
    let device = (base * shape.at)
        .transform_rect_bbox(local)
        .inflate(2.0, 2.0);
    let world = base.inverse().transform_rect_bbox(device);

    painter.push_erase_layer();
    painter.fill_path(
        shape.at,
        shape.path,
        &Brush::Solid(mastik_core::peniko::Color::BLACK.with_alpha(opacity)),
        None,
        shape.rule,
    );
    painter.pop_layer();

    painter.push_add_layer();
    painter.push_layer(shape.at, Some(shape.path), shape.rule, opacity);
    let chain = backdrop_chain(effects);
    match mastik_core::effect::glasses(effects).next() {
        Some(_) => painter.push_glass_layer(
            shape.at,
            local,
            &chain,
            crate::effects::GlassPart::Backdrop,
            shape.path,
            shape.rule,
        ),
        None => painter.push_effect_layer(shape.at, local, &chain),
    }
    let root = walk
        .open
        .borrow()
        .iter()
        .rev()
        .find(|o| o.isolates)
        .copied();
    if root.is_none()
        && let Some(ground) = painter.ground()
    {
        let rect = world.to_path(TOLERANCE);
        let ink = Brush::Solid(ground);
        painter.fill_path(Affine::IDENTITY, &rect, &ink, None, ClipRule::NonZero);
    }
    // What lies behind, moved by `mirror` (a world transform) and culled to
    // `cull` before it: the repaint from the backdrop root.
    let repaint_through = |painter: &mut P, mirror: Affine, cull: Rect| {
        let repaint = Walk {
            origins: walk.origins,
            open: Default::default(),
            in_shadow: Default::default(),
            in_mask: Default::default(),
            backdrop: Some(Backdrop {
                upto: id,
                bare: root.map(|o| o.id),
                reached: std::cell::Cell::new(false),
            }),
            shared: walk.shared.clone(),
            tiled: walk.tiled,
            tile: std::cell::Cell::new(walk.tile.get()),
        };
        let cull = [cull];
        match root {
            Some(o) => paint_node(
                doc,
                res,
                ov,
                o.id,
                mirror * o.parent_world,
                &cull,
                base,
                edges,
                painter,
                &repaint,
            ),
            None => {
                for origin in walk.origins {
                    if repaint.stopped() {
                        break;
                    }
                    let outer = doc
                        .get(*origin)
                        .and_then(|n| n.parent())
                        .and_then(|p| res.world_transform(p))
                        .unwrap_or(Affine::IDENTITY);
                    paint_node(
                        doc,
                        res,
                        ov,
                        *origin,
                        mirror * outer,
                        &cull,
                        base,
                        edges,
                        painter,
                        &repaint,
                    );
                }
            }
        }
    };
    match clip_box(doc, res, ov, base, walk) {
        // The glass is clipped by a frame: what lies behind ends at the frame's
        // edge, and past it the blur reads the frame's content mirrored about the
        // edge, as a browser's backdrop filter does. Read through the edge, it
        // would blur in what lies outside the frame — the ground on the canvas,
        // nothing in an export.
        Some(edge) => {
            let to_world = |r: Rect| base.inverse().transform_rect_bbox(r);
            painter.push_layer(
                Affine::IDENTITY,
                Some(&to_world(edge).to_path(TOLERANCE)),
                ClipRule::NonZero,
                1.0,
            );
            repaint_through(painter, Affine::IDENTITY, world);
            painter.pop_layer();
            let spans = |lo: f64, hi: f64, e0: f64, e1: f64| {
                [(-1, lo, e0), (0, e0, e1), (1, e1, hi)].map(|(side, a, b)| (side, a, b.min(hi)))
            };
            for (sx, x0, x1) in spans(device.x0, device.x1, edge.x0, edge.x1) {
                for (sy, y0, y1) in spans(device.y0, device.y1, edge.y0, edge.y1) {
                    let cell = Rect::new(x0.max(device.x0), y0.max(device.y0), x1, y1);
                    if (sx, sy) == (0, 0) || cell.width() <= 0.0 || cell.height() <= 0.0 {
                        continue;
                    }
                    // The device reflection about the edge the cell lies past.
                    let flip = |side: i32, lo: f64, hi: f64| match side {
                        -1 => (-1.0, 2.0 * lo),
                        1 => (-1.0, 2.0 * hi),
                        _ => (1.0, 0.0),
                    };
                    let ((ax, bx), (ay, by)) =
                        (flip(sx, edge.x0, edge.x1), flip(sy, edge.y0, edge.y1));
                    let reflect = Affine::new([ax, 0.0, 0.0, ay, bx, by]);
                    let mirror = base.inverse() * reflect * base;
                    painter.push_layer(
                        Affine::IDENTITY,
                        Some(&to_world(cell).to_path(TOLERANCE)),
                        ClipRule::NonZero,
                        1.0,
                    );
                    repaint_through(painter, mirror, to_world(reflect.transform_rect_bbox(cell)));
                    painter.pop_layer();
                }
            }
        }
        None => repaint_through(painter, Affine::IDENTITY, world),
    }
    painter.pop_layer();
    painter.pop_layer();
    painter.pop_layer();
}

/// The passes a layer's backdrop buffer runs, in list order: each run of
/// background blurs as one layer blur of their composed radius and ramp (blurs
/// in turn convolve, [`mastik_core::effect::backdrop_blur`]) and each glass as
/// itself. With no glass this is the single blur a background blur draws.
///
/// Beside a glass, a progressive run is drawn even at its larger radius: the
/// glass's passes (`effects::run_glass`, `fx_gpu`'s glass item) blur evenly.
fn backdrop_chain(effects: &[mastik_core::Keyed<Effect>]) -> Vec<mastik_core::Keyed<Effect>> {
    use mastik_core::EffectKind;
    let glassy = mastik_core::effect::glasses(effects).next().is_some();
    let mut out = Vec::new();
    let mut run = Vec::new();
    let flush = |run: &mut Vec<mastik_core::Keyed<Effect>>, out: &mut Vec<Effect>| {
        if let Some((radius, ramp)) = mastik_core::effect::backdrop_blur(run) {
            let kind = match (glassy, ramp) {
                (true, Some(r)) => EffectKind::LayerBlur {
                    radius: radius.max(r.end),
                    ramp: None,
                },
                _ => EffectKind::LayerBlur { radius, ramp },
            };
            out.push(Effect::new(kind));
        }
        run.clear();
    };
    for e in effects.iter().filter(|e| e.visible) {
        match &e.kind {
            EffectKind::BackgroundBlur { .. } => run.push(e.clone()),
            EffectKind::Glass(g) => {
                flush(&mut run, &mut out);
                out.push(Effect::new(EffectKind::Glass(g.clone())));
            }
            _ => {}
        }
    }
    flush(&mut run, &mut out);
    mastik_core::item::keyed_by_position(out)
}

/// Each visible glass's rim of `effects` over what the layer drew, inside
/// `shape`, at `opacity`: one glass layer apiece, holding only the rim.
pub(super) fn paint_rims<P: ScenePainter>(
    painter: &mut P,
    effects: &[mastik_core::Keyed<Effect>],
    shape: Outline<'_>,
    opacity: f32,
) {
    let rims: Vec<_> = mastik_core::effect::glasses(effects)
        .filter(|g| g.has_rim())
        .collect();
    if rims.is_empty() {
        return;
    }
    if opacity < 1.0 {
        painter.push_layer(shape.at, None, ClipRule::NonZero, opacity);
    }
    for g in rims {
        // The rim lands inside the outline; the box is grown by what its blur
        // reads, so the edge's antialiasing is not cut.
        let pad = mastik_core::effect::reach(g.rim.width) + 1.0;
        let local = shape.path.bounding_box().inflate(pad, pad);
        let one = mastik_core::item::keyed_by_position([Effect::new(
            mastik_core::EffectKind::Glass(g.clone()),
        )]);
        painter.push_glass_layer(
            shape.at,
            local,
            &one,
            crate::effects::GlassPart::Rim,
            shape.path,
            shape.rule,
        );
        painter.pop_layer();
    }
    if opacity < 1.0 {
        painter.pop_layer();
    }
}

/// The device box of the clipping frame nearest the glass the walk is at, when
/// it is axis-aligned on the device: what [`paint_backdrop`] reads the backdrop
/// within. `None` with no clipping frame above it, or a turned one. A rounded
/// frame's box still holds its corners, where the read takes what lies outside
/// the frame: a mirror about an arc is no affine map.
fn clip_box(
    doc: &Document,
    res: &Resolved,
    ov: &RenderOverrides,
    base: Affine,
    walk: &Walk<'_>,
) -> Option<Rect> {
    let open = walk.open.borrow();
    let o = open.iter().rev().find(|o| {
        doc.get(o.id)
            .is_some_and(|n| n.clip() && matches!(n.kind(), NodeKind::Artboard { .. }))
    })?;
    let node = doc.get(o.id)?;
    // The frame's box as the walk clips it, a previewed resize included.
    let over = ov.get(o.id);
    let size = snappable_box(
        over.and_then(|v| v.kind.as_ref())
            .unwrap_or_else(|| res.used_kind_of(node)),
    )?;
    let local = over
        .and_then(|v| v.transform)
        .unwrap_or_else(|| res.used_local_of(node));
    let world = o.parent_world * local;
    let device = match ov.unsnapped(o.id) {
        true => base * world,
        false => base * snapped_box_world(world, base, size),
    };
    let [_, b, c, _, _, _] = device.as_coeffs();
    (b.abs() < 1e-9 && c.abs() < 1e-9)
        .then(|| device.transform_rect_bbox(Rect::from_origin_size(Point::ORIGIN, size)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beside a glass a progressive background blur enters the chain even, at
    /// its larger radius, since the glass's passes read a blur's radius alone;
    /// without one the ramp is kept.
    ///
    /// flip: `backdrop_chain` keeping the ramp beside a glass → fails at "even".
    #[test]
    fn a_ramp_beside_a_glass_is_blurred_at_its_larger_radius() {
        use mastik_core::EffectKind;
        let ramped = Effect::new(EffectKind::BackgroundBlur {
            radius: 4.0,
            ramp: Some(mastik_core::BlurRamp::down(20.0)),
        });
        let glass = Effect::new(EffectKind::Glass(mastik_core::Glass::default()));
        let chain = backdrop_chain(&mastik_core::item::keyed_by_position([
            ramped.clone(),
            glass,
        ]));
        assert_eq!(
            chain[0].kind,
            EffectKind::LayerBlur {
                radius: 20.0,
                ramp: None
            },
            "even"
        );
        let alone = backdrop_chain(&mastik_core::item::keyed_by_position([ramped]));
        assert!(alone[0].kind.is_progressive(), "{:?}", alone[0].kind);
    }
}
