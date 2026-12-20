//! Effect layers: shadow passes, blend layers, the level-of-detail and size
//! skips, folded filters and the box an effect layer is allocated from.

use super::*;

/// A box in a layer's own space holding everything its fills and strokes ink:
/// its outline's box grown by its widest stroke's reach, for a pattern's tiles.
/// Text takes its glyphs' ink too, which passes the text box under tight
/// leading, a trimmed box or an overflow.
pub(super) fn ink_cover(painted: &Painted<'_>) -> Option<Rect> {
    let shape = match (painted.kind, painted.text) {
        (NodeKind::Text { .. }, Some(layout)) => {
            (layout.ink).map_or(layout.bounds(), |ink| ink.union(layout.bounds()))
        }
        _ => match painted.path {
            Some(p) => p.bounding_box(),
            None => local_path(painted.kind)?.bounding_box(),
        },
    };
    let reach = painted
        .paint
        .strokes
        .iter()
        .filter(|s| s.visible)
        .map(|s| {
            let w = geometry::effective_sides(painted.kind, s).max_width(s.width);
            // Twice the width: an aligned stroke is laid doubled; three widths
            // more take in a marker's head.
            miter_reach(w * 2.0, s.miter_limit) + w * 3.0
        })
        .fold(0.0, f64::max);
    Some(shape.inflate(reach, reach))
}

/// One pass of a layer whose effect stack holds a blending shadow
/// ([`shadow_passes`]): the stack it is drawn with, whether only the shadows it
/// casts are kept, and the mode they composite by.
pub(super) struct FxPass {
    pub(super) effects: Vec<mastik_core::Keyed<Effect>>,
    pub(super) shadows: bool,
    blend: BlendMode,
}

/// The passes a layer is drawn in when a visible shadow of `effects` blends, or
/// `None` when the one effect layer does. Bottom to top: each drop shadow alone,
/// the last first since `effects::run` stacks a later one behind an earlier;
/// then the layer with its own appearance and no shadow; then each inner shadow
/// alone, in list order. A shadow's pass keeps the appearance effects, which
/// shape the silhouette it is cast from.
///
/// Alone, a shadow composites through its own blend layer onto what lies under
/// the layer, which the one effect buffer does not hold.
pub(super) fn shadow_passes(effects: &[mastik_core::Keyed<Effect>]) -> Option<Vec<FxPass>> {
    use mastik_core::EffectKind;
    fn shadow(e: &mastik_core::Keyed<Effect>) -> Option<&mastik_core::Shadow> {
        match &e.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s)
                if e.visible && s.color.components[3] > 0.0 =>
            {
                Some(s)
            }
            _ => None,
        }
    }
    if !effects.iter().filter_map(shadow).any(|s| s.blends()) {
        return None;
    }
    let appearance: Vec<_> = effects
        .iter()
        .filter(|e| {
            !matches!(
                e.kind,
                EffectKind::DropShadow(_) | EffectKind::InnerShadow(_)
            )
        })
        .cloned()
        .collect();
    let alone = |e: &mastik_core::Keyed<Effect>, s: &mastik_core::Shadow| {
        let mut effects = appearance.clone();
        effects.push(e.clone());
        FxPass {
            effects,
            shadows: true,
            blend: s.blend,
        }
    };
    let drop = |e: &&mastik_core::Keyed<Effect>| matches!(e.kind, EffectKind::DropShadow(_));
    let mut passes: Vec<FxPass> = effects
        .iter()
        .rev()
        .filter(drop)
        .filter_map(|e| shadow(e).map(|s| alone(e, s)))
        .collect();
    passes.push(FxPass {
        effects: appearance.clone(),
        shadows: false,
        blend: BlendMode::Normal,
    });
    passes.extend(
        effects
            .iter()
            .filter(|e| !drop(e))
            .filter_map(|e| shadow(e).map(|s| alone(e, s))),
    );
    Some(passes)
}

/// Draw a layer's `passes` through `draw`, each shadow pass in its own mode,
/// inside the layer's `blend_layer`. A layer that only isolates (Normal) has its
/// shadow passes drawn outside it: a shadow blends with what lies under its
/// layer, which an isolation group would hide. Under any other mode the layer's
/// mode composites its shadows too.
pub(super) fn draw_passes<P: ScenePainter>(
    painter: &mut P,
    blend_layer: Option<BlendMode>,
    passes: &[FxPass],
    mut draw: impl FnMut(&mut P, &FxPass),
) {
    let shadows_outside = blend_layer == Some(BlendMode::Normal);
    let mut open = false;
    for p in passes {
        let inside = !(p.shadows && shadows_outside);
        match blend_layer {
            Some(mode) if inside && !open => {
                painter.push_blend_layer(mode);
                open = true;
            }
            Some(_) if !inside && open => {
                painter.pop_layer();
                open = false;
            }
            _ => {}
        }
        if blends(p.blend) {
            painter.push_blend_layer(p.blend);
        }
        draw(painter, p);
        if blends(p.blend) {
            painter.pop_layer();
        }
    }
    if open {
        painter.pop_layer();
    }
}

/// The mode of the layer `id` composites through, or `None` when it draws
/// straight into its parent's.
///
/// A page holding anything that blends is isolated, so it blends with the page's
/// artwork and never the canvas ground, which every export lays after drawing. A
/// top-level frame holding a blended layer is isolated too, so what is inside
/// blends with the frame's content alone: the frame then looks the same on the
/// canvas as exported alone.
pub(super) fn blend_layer(
    doc: &Document,
    res: &Resolved,
    ov: &RenderOverrides,
    id: NodeId,
    kind: &NodeKind,
    blend: BlendMode,
) -> Option<BlendMode> {
    if blend.isolates(kind) {
        return Some(blend);
    }
    let parent = doc.get(id).and_then(|n| n.parent());
    let page = matches!(kind, NodeKind::Root) && parent.is_none();
    let top_frame = matches!(kind, NodeKind::Artboard { .. })
        && parent
            .and_then(|p| doc.get(p))
            .is_some_and(|p| matches!(p.kind(), NodeKind::Root));
    ((page || top_frame) && holds_blend(doc, res, ov, id)).then_some(BlendMode::Normal)
}

/// Whether a layer under `id`, ghosts included, blends with what is beneath it.
///
/// Answered from `Resolved`'s cache, and as yes whenever the preview blends
/// anything anywhere: an isolation group around artwork that does not blend
/// changes no pixel, so too many costs only a layer.
fn holds_blend(doc: &Document, res: &Resolved, ov: &RenderOverrides, id: NodeId) -> bool {
    let Some(node) = doc.get(id) else {
        return false;
    };
    ov.blends()
        || ov
            .children_of(id)
            .unwrap_or(node.children())
            .iter()
            .any(|c| res.blends_within(*c))
        || res
            .brushed()
            .chain(ov.drawn_brushes())
            .any(|(user, brush)| {
                // A live brush draws its ink in the brush's mode and shadows; the
                // preview's links count before they are committed.
                doc.get(brush)
                    .is_some_and(|b| blends(b.blend()) || shadows_blend(b.effects()))
                    && doc.ancestors(user).any(|a| a == id)
            })
}

/// Whether `g`, or a ghost under it, blends: its mode or a shadow's. A ghost
/// carrying a live brush counts as blending whatever its brush's look, which a
/// ghost does not hold: one isolation layer too many changes no pixel.
pub(crate) fn ghost_blends(g: &GhostNode) -> bool {
    blends(g.blend)
        || shadows_blend(&g.effects)
        || g.brush.is_some()
        || g.children.iter().any(ghost_blends)
}

/// Whether a visible shadow in `effects` blends.
pub(crate) fn shadows_blend(effects: &[mastik_core::Keyed<Effect>]) -> bool {
    effects.iter().any(|e| match &e.kind {
        mastik_core::EffectKind::DropShadow(s) | mastik_core::EffectKind::InnerShadow(s) => {
            e.visible && s.blends()
        }
        _ => false,
    })
}

/// The backends' mix for `mode`; both draw all sixteen. Pass through never
/// reaches a layer, and is Normal if it does.
pub(crate) fn mix(mode: BlendMode) -> mastik_core::peniko::Mix {
    use mastik_core::peniko::Mix;
    match mode {
        BlendMode::PassThrough | BlendMode::Normal => Mix::Normal,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::ColorBurn => Mix::ColorBurn,
        BlendMode::Lighten => Mix::Lighten,
        BlendMode::Screen => Mix::Screen,
        BlendMode::ColorDodge => Mix::ColorDodge,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::SoftLight => Mix::SoftLight,
        BlendMode::HardLight => Mix::HardLight,
        BlendMode::Difference => Mix::Difference,
        BlendMode::Exclusion => Mix::Exclusion,
        BlendMode::Hue => Mix::Hue,
        BlendMode::Saturation => Mix::Saturation,
        BlendMode::Color => Mix::Color,
        BlendMode::Luminosity => Mix::Luminosity,
    }
}

/// Whether `mode` mixes with what is beneath rather than covering it.
pub(crate) fn blends(mode: BlendMode) -> bool {
    !matches!(mode, BlendMode::Normal | BlendMode::PassThrough)
}

/// Whether a world `ink` box lands under half a device pixel on both axes, which
/// a level-of-detail walk skips along with everything under it.
pub(super) fn sub_pixel(ink: Rect, base: Affine) -> bool {
    let device = base.transform_rect_bbox(ink);
    device.width() < 0.5 && device.height() < 0.5
}

/// The widest ink, in device pixels, the walk hands a backend.
///
/// vello's GPU cost grows with a curve's device extent: a filled ellipse takes
/// about 4 ms at 1e10 px and 90 ms at 3e11, and at 1e12 the whole frame comes back
/// blank after most of a second. A shape within `build::GEOMETRY_LIMIT`, turned
/// (its world box up to √2 wider), at the canvas's largest zoom (256×) and up to
/// 10× display scaling stays under 3.7e9, so only a scale — the layer's own or
/// its groups' — carries a layer past it.
pub const MAX_DEVICE_EXTENT: f64 = 4e9;

/// Whether `ink` is wider or taller than [`MAX_DEVICE_EXTENT`] on the device.
pub(super) fn too_large(ink: Rect, base: Affine) -> bool {
    let device = base.transform_rect_bbox(ink);
    device.width().max(device.height()) > MAX_DEVICE_EXTENT
}

/// The size skip for a previewed layer, measured from what it draws this frame
/// rather than the committed cache: a frame's own box, a boolean's outline or a
/// leaf's parts, before effects. Ink that cannot be measured counts as too large.
/// `device` is world → the device pixels judged ([`ScenePainter::flatten_base`]).
pub(super) fn drawn_too_large(
    painted: &Painted<'_>,
    leaf: bool,
    world: Affine,
    device: Affine,
) -> bool {
    // Whether the layer has an extent at all, apart from its measured ink: the
    // ink helpers answer `None` both for nothing to draw and for an overflow.
    let (extent, ink) = match painted.kind {
        NodeKind::Artboard { .. } => {
            let local = geometry::local_bounds(painted.kind, None);
            let ink = local.and_then(|b| geometry::measurable(world.transform_rect_bbox(b)));
            (local.is_some(), ink)
        }
        NodeKind::Boolean { .. } => (
            painted.path.is_some_and(|p| !p.is_empty()),
            painted
                .path
                .and_then(|p| geometry::world_ink_of_path(p, &painted.paint, painted.kind, world)),
        ),
        _ if leaf => (
            geometry::local_bounds(painted.kind, painted.text).is_some(),
            geometry::world_ink_of_parts(painted.kind, &painted.paint, world, painted.text),
        ),
        _ => return false,
    };
    extent && ink.is_none_or(|b| too_large(b, device))
}

/// The colour matrices of `stack`'s `Filters` rows when applying them to
/// `painted`'s inks draws exactly what filtering its pixels would, or `None`.
///
/// A matrix is affine, so it commutes with the convex mix of inks inside the
/// layer, and the shadows are cast from alpha it never changes. What breaks that
/// is refused: a container (its children are not its inks), a non-solid ink, a
/// layer blur, a sharpen or noise (its mixing happens before or after the filter
/// in list order, and neither a sharpen's clamp nor noise commutes with it), and
/// a clamp on any ink while the layer holds more than one colour.
pub(super) fn folded_filters(
    stack: &[mastik_core::Keyed<Effect>],
    painted: &Painted<'_>,
) -> Option<Vec<[f32; 20]>> {
    use mastik_core::EffectKind;
    let rows: Vec<[f32; 20]> = stack
        .iter()
        .filter(|e| e.visible)
        .filter_map(|e| match &e.kind {
            EffectKind::Filters(f) if !f.is_neutral() => Some(crate::effects::filter_matrix(f)),
            _ => None,
        })
        .collect();
    let blurs = stack.iter().any(|e| {
        e.visible
            && match e.kind {
                EffectKind::LayerBlur { .. } => e.kind.larger_blur().is_some_and(|r| r > 0.0),
                EffectKind::Sharpen { amount, radius } => amount > 0.0 && radius > 0.0,
                EffectKind::Noise(n) => n.has_ink(),
                _ => false,
            }
    });
    let container = matches!(
        painted.kind,
        NodeKind::Group | NodeKind::Root | NodeKind::Artboard { .. }
    );
    if rows.is_empty() || blurs || container || painted.placeholder.is_some() {
        return None;
    }
    let inks = inks_of(painted)?;
    let one_colour = inks.windows(2).all(|w| w[0].components == w[1].components);
    (one_colour || inks.iter().all(|c| !through(*c, &rows).1)).then_some(rows)
}

/// Every colour `painted` can draw in — visible fills and strokes, a text run's
/// and a decoration's own, the black of type with no ink — or `None` when one
/// is not a solid colour.
fn inks_of(painted: &Painted<'_>) -> Option<Vec<mastik_core::peniko::Color>> {
    let solid = |b: &Brush| match b {
        Brush::Solid(c) => Some(*c),
        _ => None,
    };
    let fills = painted.paint.fills.iter().filter(|f| f.visible);
    let strokes = painted.paint.strokes.iter().filter(|s| s.visible);
    let mut inks: Vec<_> = fills
        .map(|f| solid(f.brush.drawn()))
        .chain(strokes.map(|s| solid(s.brush.drawn())))
        .collect::<Option<_>>()?;
    if let NodeKind::Text { .. } = painted.kind {
        // Black where `paint_shape` falls back to it: type with no ink at all, and
        // a decoration with no colour of its own on type with no fill.
        let no_fill = !painted.paint.fills.iter().any(|f| f.visible);
        let bare_decoration = painted
            .text
            .is_some_and(|l| l.decorations.iter().any(|d| d.color.is_none()));
        if inks.is_empty() || (no_fill && bare_decoration) {
            inks.push(mastik_core::peniko::Color::BLACK);
        }
        if let Some(layout) = painted.text {
            inks.extend(layout.runs.iter().filter_map(|r| r.color));
            inks.extend(layout.decorations.iter().filter_map(|d| d.color));
        }
    }
    Some(inks)
}

/// `c` through each of `rows` in turn, clamped between them as the pixel passes
/// clamp, and whether any clamp bit.
pub(super) fn through(
    c: mastik_core::peniko::Color,
    rows: &[[f32; 20]],
) -> (mastik_core::peniko::Color, bool) {
    rows.iter().fold((c, false), |(c, clamped), m| {
        let (out, now) = crate::effects::matrix_colour(c, m);
        (out, clamped || now)
    })
}

/// `paint` with every solid fill and stroke taken [`through`] `rows`.
pub(super) fn recoloured(paint: &Paint, rows: &[[f32; 20]]) -> Paint {
    let mut out = paint.clone();
    for f in out.fills.iter_mut() {
        if let Brush::Solid(c) = f.brush.drawn() {
            f.brush = Brush::Solid(through(*c, rows).0).into();
        }
    }
    for s in out.strokes.iter_mut() {
        if let Brush::Solid(c) = s.brush.drawn() {
            s.brush = Brush::Solid(through(*c, rows).0).into();
        }
    }
    out
}

/// The most `device` lengthens any local distance: its largest singular value, so
/// a length under a pixel through it is under a pixel in every direction.
pub(super) fn stretch(device: Affine) -> f64 {
    let [a, b, c, d, _, _] = device.as_coeffs();
    let sum = a * a + b * b + c * c + d * d;
    let det = a * d - b * c;
    ((sum + (sum * sum - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt()
}

/// `effects` without each shadow and layer blur whose reach is under one device
/// pixel through `device` (the node's local-to-device transform), and each texture
/// moving the edge less than that: drawn, it would
/// move the edge by less than a pixel, and it costs an offscreen buffer. `Filters`
/// and noise recolour every pixel and always stay. A shadow tucked under a translucent layer
/// is what the cut can lose.
pub(super) fn detail_effects(
    effects: std::borrow::Cow<'_, [mastik_core::Keyed<Effect>]>,
    device: Affine,
) -> std::borrow::Cow<'_, [mastik_core::Keyed<Effect>]> {
    use mastik_core::EffectKind;
    use mastik_core::effect::reach;
    let stretch = stretch(device);
    let unseen = |e: &mastik_core::Keyed<Effect>| {
        let local = match &e.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => {
                s.offset.hypot() + reach(s.blur) + s.spread.abs()
            }
            EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } => {
                reach(e.kind.larger_blur().unwrap_or(0.0))
            }
            EffectKind::Sharpen { radius, .. } => reach(*radius),
            EffectKind::Texture(t) => t.clamped().amount,
            // A rim under a pixel still reads as the glass's edge.
            EffectKind::Filters(_) | EffectKind::Noise(_) | EffectKind::Glass(_) => return false,
        };
        local * stretch < 1.0
    };
    if !effects.iter().any(unseen) {
        return effects;
    }
    std::borrow::Cow::Owned(effects.iter().filter(|e| !unseen(e)).cloned().collect())
}

/// The ink box an effect layer is allocated from, in the node's **own** space.
///
/// `Resolved` caches it in world space, and a backend allocates from `base *
/// transform * bounds`, so a world rect would apply the world transform twice.
///
/// Built from what is being *drawn*, never `Resolved::ink_bounds`, which is stale
/// for a whole drag; `assert_preview_matches_commit` holds preview and commit to
/// the same box. A container takes `drawn`, its children's world ink as the
/// preview draws them ([`drawn_children_ink`]), when the preview touches it, and
/// its cached inner ink otherwise. A frame that `spills` (clipping off) holds its
/// own parts and its children's ink both.
pub(super) fn effect_bounds(
    res: &Resolved,
    id: NodeId,
    painted: &Painted<'_>,
    world: Affine,
    effects: &[mastik_core::Keyed<mastik_core::Effect>],
    (drawn, spills): (Option<Rect>, bool),
    // The world box a live brush inks in place of the strokes ([`brush_ink_box`]).
    brush: Option<Rect>,
) -> Option<Rect> {
    // Everything the node draws, a stroke's mitres and a text's descenders
    // included. A boolean is measured from the outline it draws, the preview's
    // re-cut one mid-drag, falling back to the cache only with none.
    let own = || match (painted.kind, painted.path) {
        (NodeKind::Boolean { .. }, Some(p)) => {
            mastik_core::geometry::world_ink_of_path(p, &painted.paint, painted.kind, world)
        }
        _ => mastik_core::geometry::world_ink_of_parts(
            painted.kind,
            &painted.paint,
            world,
            painted.text,
        ),
    };
    let base = match painted.kind {
        NodeKind::Group | NodeKind::Root => drawn.or_else(|| res.inner_ink(id))?,
        _ if spills => own()
            .into_iter()
            .chain(drawn.or_else(|| res.inner_ink(id)))
            .reduce(|a, b| a.union(b))?,
        _ => own().or_else(|| res.inner_ink(id))?,
    };
    let base = brush.map_or(base, |b| base.union(b));
    let ink = mastik_core::effect::escaped_by(base, effects, world);
    Some(world.inverse().transform_rect_bbox(ink))
}

/// The world box of what a container's children draw under `world`, the
/// preview's patches, order and ghosts included, measured by walking them with
/// [`BoundsPainter`] as [`ink_of`] walks a top-level item. `None` when they draw
/// nothing in `view`.
///
/// Walked on a grid of its own, [`MEASURE_GRID`] device units to a world unit,
/// not the view's: boxes snap to whole device pixels, and on the view's grid the
/// measure would be off by up to half a screen pixel from the exact ink the
/// commit's cache holds. Strokes the walk flattens itself are flattened through
/// `flatten`, the asking walk's own, since on the grid a tight stroke's union
/// would cost a hundred times what it does on screen. Kept in `walk`'s
/// [`Shared`], since the measure walk meets every nested container's measure
/// again.
pub(super) fn drawn_children_ink(
    (doc, res, ov): (&Document, &Resolved, &RenderOverrides),
    node: &mastik_core::Node,
    id: NodeId,
    (world, flatten): (Affine, Affine),
    view: &[Rect],
    walk: &Walk<'_>,
) -> Option<Rect> {
    let key: MeasureKey = (
        id,
        [world, flatten].map(|a| a.as_coeffs().map(f64::to_bits)),
        view.iter()
            .map(|r| [r.x0, r.y0, r.x1, r.y1].map(f64::to_bits))
            .collect(),
    );
    if let Some(known) = walk.shared.drawn.borrow().get(&key) {
        return *known;
    }
    #[cfg(test)]
    super::tests::MEASURES.with(|m| m.set(m.get() + 1));
    let base = Affine::scale(MEASURE_GRID);
    let mut bounds = BoundsPainter {
        base,
        flatten,
        ink: None,
    };
    let (edges, measure) = (Edges::none(), walk.measuring());
    for child in ov.children_of(id).unwrap_or(node.children()) {
        if doc.get(*child).is_some_and(|n| n.mask()) {
            continue;
        }
        paint_node(
            doc,
            res,
            ov,
            *child,
            world,
            view,
            base,
            &edges,
            &mut bounds,
            &measure,
        );
    }
    for ghost in ov.ghosts_of(id).filter(|g| !g.node.mask) {
        paint_ghost(
            doc,
            ov,
            &ghost.node,
            false,
            false,
            world,
            base,
            &edges,
            &mut bounds,
            None,
            None,
        );
    }
    let drawn = bounds.ink.map(|d| base.inverse().transform_rect_bbox(d));
    walk.shared.drawn.borrow_mut().insert(key, drawn);
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The level-of-detail cut drops a shadow reaching under a device pixel and
    /// keeps a `Filters` row, which recolours every pixel at any zoom.
    ///
    /// flip: `detail_effects` treating `Filters` as reach 0 → fails at "kept".
    #[test]
    fn the_detail_cut_keeps_filters_and_drops_a_sub_pixel_shadow() {
        let dim = Effect::new(mastik_core::EffectKind::Filters(mastik_core::Filters {
            brightness: 0.5,
            ..Default::default()
        }));
        let shadow = Effect::new(mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
            offset: kurbo::Vec2::new(0.0, 4.0),
            blur: 0.0,
            spread: 0.0,
            color: mastik_core::peniko::Color::BLACK,
            blend: BlendMode::Normal,
        }));
        let stack = mastik_core::item::keyed_by_position([dim, shadow]);
        let cut = detail_effects(std::borrow::Cow::Owned(stack), Affine::scale(0.2));
        assert_eq!(cut.len(), 1, "the 0.8 px shadow is cut");
        assert!(
            matches!(cut[0].kind, mastik_core::EffectKind::Filters(_)),
            "kept"
        );
    }
}
