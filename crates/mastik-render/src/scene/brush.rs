//! Brushes as ink: framing a picture, the missing-picture placeholder, and a
//! live brush drawn in place of a layer's strokes.

use super::*;

/// How `brush` sits in the box `frame` gives: [`None`] for a solid, a gradient, or
/// an image neither the document nor the painter knows the size of; a mesh's
/// unit box stretched onto it. The intrinsic size comes from the document's
/// table, not the decode cache (§5.5a), so a picture still decoding frames at
/// its final size; only a picture no table carries yet (a retouch stand-in, a
/// placement's preview) is framed by the painter's pixels. `frame`
/// runs only for a picture: a curved path's box is a root solve per segment,
/// which every shape would otherwise pay.
pub(super) fn framing_of<P: ScenePainter>(
    doc: &Document,
    painter: &P,
    brush: &Brush,
    frame: impl FnOnce() -> Rect,
) -> Option<Framing> {
    if let Brush::Mesh(_) = brush {
        return Some(mastik_core::mesh::framing(frame()));
    }
    let Brush::Image(img) = brush else {
        return None;
    };
    let (width, height) = match doc.image(&img.image.id) {
        Some(entry) => (entry.width, entry.height),
        None => painter.held_size(&img.image.id)?,
    };
    Some(img.image.framing(frame(), width, height))
}

/// Whether `brush` is a picture this painter cannot draw. An unknown id, an unread
/// link and undecodable bytes are one state on purpose (§15 D179).
fn missing_picture<P: ScenePainter>(painter: &P, brush: &Brush) -> bool {
    match brush {
        Brush::Image(img) => !painter.has_image(&img.image.id),
        _ => false,
    }
}

/// Fill `path` with `brush`, or with the placeholder when the picture is missing.
///
/// The one place a fill becomes ink, so frames and shapes show a lost picture the
/// same way.
pub(super) fn fill_or_placeholder<P: ScenePainter>(
    painter: &mut P,
    world: Affine,
    path: &BezPath,
    brush: &Brush,
    framing: Option<Framing>,
    rule: ClipRule,
) {
    if missing_picture(painter, brush) {
        if let Brush::Image(img) = brush
            && painter.image_pending(&img.image.id)
        {
            return;
        }
        // Non-zero whatever the shape's rule: an even-odd placeholder would punch
        // holes in the one drawing meant to be unmistakably solid.
        paint_missing(painter, world, path);
        return;
    }
    clipped(painter, world, framing, |p| {
        p.fill_path(world, path, brush, framing, rule)
    });
}

/// Draw the placeholder over `path`: a grey ground, a rim and a cross.
///
/// Ink, not chrome: it goes through the artwork's own calls so exports show it
/// (the SVG writer draws it off the same `missing_placeholder`). Cut to the shape,
/// not its box.
pub(super) fn paint_missing<P: ScenePainter>(painter: &mut P, world: Affine, path: &BezPath) {
    let Some(m) = mastik_core::image::missing_placeholder(path.bounding_box()) else {
        return;
    };
    painter.fill_path(
        world,
        path,
        &Brush::Solid(m.ground),
        None,
        ClipRule::NonZero,
    );
    let ink = Brush::Solid(m.ink);
    let line = || StrokePaint {
        brush: &ink,
        framing: None,
        width: m.width,
        join: kurbo::Join::Miter,
        cap: kurbo::Cap::Butt,
        end_cap: kurbo::Cap::Butt,
        miter_limit: 4.0,
        dashes: Vec::new(),
        dash_offset: 0.0,
    };
    painter.push_layer(world, Some(path), ClipRule::NonZero, 1.0);
    painter.stroke_path(world, &m.cross, &line());
    painter.stroke_path(world, path, &line());
    painter.pop_layer();
}

/// Run `draw` with `framing`'s clip in force, if it asked for one.
///
/// Only a letterboxing [`mastik_core::ImageFit::Fit`] does: peniko has no
/// transparent extend, so the band beside the picture is cut or the sampler would
/// smear edge pixels across it. The layer wraps the one draw.
pub(super) fn clipped<P: ScenePainter>(
    painter: &mut P,
    world: Affine,
    framing: Option<Framing>,
    draw: impl FnOnce(&mut P),
) {
    match framing.and_then(|f| f.clip) {
        Some(rect) => {
            painter.push_layer(
                world,
                Some(&rect.to_path(TOLERANCE)),
                ClipRule::NonZero,
                1.0,
            );
            draw(painter);
            painter.pop_layer();
        }
        None => draw(painter),
    }
}

/// Whether `id`'s live brush takes its strokes' place, and what it draws there
/// with the brush whose look it wears: the preview's answer first, then
/// `Resolved`'s.
pub(super) fn drawn_brush<'a>(
    doc: &Document,
    res: &'a Resolved,
    ov: &'a RenderOverrides,
    id: NodeId,
) -> (bool, Option<(NodeId, &'a mastik_core::apply_brush::Ink)>) {
    match ov.brush_of(id) {
        Some(Some(b)) => (true, b.ink.as_deref().map(|ink| (b.of, ink))),
        Some(None) => (false, None),
        None => {
            let hides = mastik_core::live_brush::hides_strokes(doc, id);
            let ink = res
                .brush_ink(id)
                .zip(doc.get(id).and_then(|n| n.brush()))
                .filter(|_| hides)
                .map(|(ink, l)| (l.of, ink.as_ref()));
            (hides, ink)
        }
    }
}

/// `ink` drawn in `brush`'s whole look under the brushed layer's `world`: one
/// copy per place, each with the brush's fills, strokes, effects, opacity and
/// blend, its strokes and gradients carried onto the ink.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_brush<P: ScenePainter>(
    doc: &Document,
    ov: &RenderOverrides,
    brush: NodeId,
    ink: &mastik_core::apply_brush::Ink,
    world: Affine,
    base: Affine,
    edges: &Edges<'_>,
    painter: &mut P,
) {
    let Some(node) = doc.get(brush) else { return };
    // As the walk draws the brush itself: a preview of its paint, effects,
    // opacity or blend reaches the layers it brushes too.
    let over = ov.get(brush);
    let paint = mastik_core::apply_brush::carried(
        doc.resolved_paint(
            brush,
            over.and_then(|o| o.paint.as_ref()).unwrap_or(node.paint()),
        )
        .into_owned(),
        ink.widths,
        ink.gradients,
    );
    let effects = over.and_then(|o| o.effects.as_deref());
    let mut ghost = GhostNode {
        id: brush,
        transform: Affine::IDENTITY,
        kind: NodeKind::Path {
            path: ink.path.clone(),
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: mastik_core::symmetry::PathMirror::NONE,
        },
        paint,
        effects: (doc.resolved_effects(brush, effects.unwrap_or(node.effects()))).into_owned(),
        text: None,
        path: None,
        rule: node.fill_rule(),
        opacity: (over.and_then(|o| o.opacity)).unwrap_or_else(|| doc.drawn_opacity(brush)),
        blend: over.and_then(|o| o.blend).unwrap_or(node.blend()),
        visible: true,
        clip: false,
        mask: false,
        mask_mode: mastik_core::MaskMode::default(),
        mask_inverted: false,
        frame: None,
        brush: None,
        children: Vec::new(),
    };
    for place in &ink.places {
        ghost.transform = *place;
        paint_ghost(
            doc, ov, &ghost, false, false, world, base, edges, painter, None, None,
        );
    }
}

/// The world box [`paint_brush`] inks under `world`: each copy's outline grown
/// by the brush's strokes, then by its effects, read as [`paint_brush`] reads
/// them. A brushed layer's effect buffer must hold it, since the brush draws
/// past the path's own box.
pub(super) fn brush_ink_box(
    doc: &Document,
    ov: &RenderOverrides,
    brush: NodeId,
    ink: &mastik_core::apply_brush::Ink,
    world: Affine,
) -> Option<Rect> {
    let node = doc.get(brush)?;
    let over = ov.get(brush);
    let paint = mastik_core::apply_brush::carried(
        doc.resolved_paint(
            brush,
            over.and_then(|o| o.paint.as_ref()).unwrap_or(node.paint()),
        )
        .into_owned(),
        ink.widths,
        ink.gradients,
    );
    let effects = doc.resolved_effects(
        brush,
        over.and_then(|o| o.effects.as_deref())
            .unwrap_or(node.effects()),
    );
    let local = geometry::world_ink_of_path(&ink.path, &paint, node.kind(), Affine::IDENTITY)?;
    ink.places
        .iter()
        .filter_map(|p| {
            let at = world * *p;
            geometry::measurable(mastik_core::effect::escaped_by(
                geometry::transform_rect(at, local),
                &effects,
                at,
            ))
        })
        .reduce(|a, b| a.union(b))
}
