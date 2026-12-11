//! Masks: the run of siblings a mask clips, cuts or composites over, and the
//! outline a shape mask clips with.

use super::*;

/// The clip a mask holds over the run of siblings after it, while that run is
/// walked. A layer nested inside the parent's (a mask has a clip per *run*, a
/// parent one for all children); it closes and reopens with the parent's layer
/// (see `RenderOverrides::escape_clip`), so it remembers the path, not just
/// whether a layer is open.
#[derive(Default)]
pub(super) struct MaskRun {
    pub(super) kind: Option<RunKind>,
    open: bool,
    /// The parent's world transform the run's layer was opened under, which a
    /// [`RunKind::Cut`] outline is erased under.
    world: Affine,
}

/// What a run is masked *by*, which is a different layer arrangement per mode.
pub(super) enum RunKind {
    /// [`MaskMode::Shape`]: the mask's outline in the **parent's** space, pushed
    /// as the layer's clip. The mask itself is never drawn.
    Clip(BezPath),
    /// An inverted [`MaskMode::Shape`]: the outline, in the parent's space,
    /// filled opaque inside [`ScenePainter::push_erase_layer`] as the run's layer
    /// closes, so the run survives everywhere but inside it. Its layer has no clip.
    Cut(BezPath),
    /// [`MaskMode::Alpha`] or [`MaskMode::Luminance`]: the mask **node**, drawn at
    /// the *end* of the run and composited over it ([`push_ink_mask`]). A node,
    /// not geometry, because what matters is the ink it lays down (fills,
    /// gradients, a photograph's alpha), which only drawing yields.
    Ink(NodeId, InkMask),
}

/// How an ink mask's drawing composites over its run.
#[derive(Clone, Copy)]
pub(super) struct InkMask {
    /// By its brightness rather than its alpha.
    luminance: bool,
    /// Erasing where it is drawn, rather than keeping only there.
    inverted: bool,
}

/// The run arrangement for a mask in `mode`: `outline` is read only by a shape
/// mask, `shown` only by an ink mask. `None` masks nothing.
pub(super) fn run_kind(
    mode: MaskMode,
    inverted: bool,
    id: NodeId,
    shown: bool,
    outline: impl FnOnce() -> Option<BezPath>,
) -> Option<RunKind> {
    match mode {
        // No geometry means no clip: the run draws unmasked, either way out.
        MaskMode::Shape if inverted => outline().map(RunKind::Cut),
        MaskMode::Shape => outline().map(RunKind::Clip),
        // An empty ink mask legitimately erases everything above it (keeps it,
        // inverted); a hidden one masks nothing.
        MaskMode::Alpha | MaskMode::Luminance => shown.then_some(RunKind::Ink(
            id,
            InkMask {
                luminance: mode == MaskMode::Luminance,
                inverted,
            },
        )),
    }
}

/// Open the layers that composite a mask's ink, and answer how many the caller
/// pops after drawing it. Inverted alpha erases by the ink's alpha
/// (`Compose::DestOut`); inverted luminance erases by an opaque cover cut down to
/// the ink's brightness, the one arrangement both backends draw alike.
#[must_use]
pub(super) fn push_ink_mask<P: ScenePainter>(painter: &mut P, ink: InkMask) -> usize {
    match (ink.luminance, ink.inverted) {
        (true, false) => painter.push_luminance_mask_layer(),
        (false, false) => painter.push_mask_layer(),
        (false, true) => painter.push_ink_erase_layer(),
        (true, true) => {
            painter.push_ink_erase_layer();
            painter.fill_cover();
            painter.push_luminance_mask_layer();
            return 2;
        }
    }
    1
}

impl MaskRun {
    /// Push the run's layer if it has one and is not already open; `world` is the
    /// **parent's**. Opacity is 1.0 in every arm on purpose (an ink mask's is
    /// already in its ink). The cut and ink arms' clip-less layer is an isolation
    /// group, so the final composite cannot reach the page behind.
    pub(super) fn reopen<P: ScenePainter>(&mut self, painter: &mut P, world: Affine) {
        if self.open {
            return;
        }
        match &self.kind {
            Some(RunKind::Clip(clip)) => {
                painter.push_layer(world, Some(clip), ClipRule::NonZero, 1.0);
                self.open = true;
            }
            Some(RunKind::Cut(..) | RunKind::Ink(..)) => {
                painter.push_layer(world, None, ClipRule::NonZero, 1.0);
                self.open = true;
            }
            None => {}
        }
        self.world = world;
    }

    /// The mask node to composite over this run before its layer is popped, and
    /// how, or `None` for a shape run or one that never opened. Split from
    /// [`Self::close`] because drawing it needs `paint_node`'s context.
    pub(super) fn ink_to_composite(&self) -> Option<(NodeId, InkMask)> {
        match self.kind {
            Some(RunKind::Ink(id, ink)) if self.open => Some((id, ink)),
            _ => None,
        }
    }

    /// Pop the run's layer if it is open, first erasing an inverted shape mask's
    /// outline from it. Idempotent. A run the parent's clip splits is cut once
    /// per segment, each its own layer.
    pub(super) fn close<P: ScenePainter>(&mut self, painter: &mut P) {
        if self.open {
            if let Some(RunKind::Cut(outline)) = &self.kind {
                painter.push_erase_layer();
                let opaque = Brush::Solid(mastik_core::peniko::Color::BLACK);
                painter.fill_path(self.world, outline, &opaque, None, ClipRule::NonZero);
                painter.pop_layer();
            }
            painter.pop_layer();
            self.open = false;
        }
    }
}

/// Whether `id` is drawn, once a live preview has had its say.
///
/// Every mask mode asks this: hiding an ink mask must reveal what it masks, not
/// erase it.
pub(super) fn visible(ov: &RenderOverrides, doc: &Document, id: NodeId) -> bool {
    ov.get(id)
        .and_then(|o| o.visible)
        .unwrap_or_else(|| doc.shown(id))
}

/// The outline a mask node clips with, in its **parent's** space, read through the
/// overrides. The mirror of [`mastik_core::Resolved::mask_path`], arm for arm, with
/// `Painted`'s precedence so the two agree when nothing is in flight
/// (`assert_preview_matches_commit`).
pub(super) fn mask_geometry(
    doc: &Document,
    res: &Resolved,
    ov: &RenderOverrides,
    id: NodeId,
) -> Option<BezPath> {
    let node = doc.get(id)?;
    let over = ov.get(id);
    if !visible(ov, doc, id) {
        return None;
    }
    let kind = over
        .and_then(|o| o.kind.as_ref())
        .or_else(|| res.used_kind(doc, id))
        .unwrap_or(node.kind());
    let local = over
        .and_then(|o| o.transform)
        .or_else(|| res.used_local(doc, id))
        .unwrap_or_else(|| node.transform());
    let own = match kind {
        NodeKind::Boolean { .. } => ov
            .boolean_path(id)
            .or_else(|| res.boolean_path(id))
            .cloned(),
        NodeKind::Text { .. } => over
            .and_then(|o| o.text.as_ref())
            .or_else(|| res.text_layout(id))
            .map(mastik_core::text::outline)
            .filter(|p| !p.elements().is_empty()),
        NodeKind::Group | NodeKind::Root => {
            let inner: Vec<BezPath> = node
                .children()
                .iter()
                .filter(|c| !doc.get(**c).is_some_and(|n| n.mask()))
                .filter_map(|c| mask_geometry(doc, res, ov, *c))
                .chain(
                    ov.landing_ghosts_of(id)
                        .filter(|g| !g.node.mask)
                        .filter_map(|g| ghost_mask_geometry(&g.node)),
                )
                .collect();
            mastik_core::boolean::evaluate(mastik_core::BoolOp::Union, &inner)
        }
        kind => geometry::local_path(kind),
    }?;
    Some(local * own)
}

/// [`mask_geometry`] for a ghost, which carries its derived geometry.
pub(super) fn ghost_mask_geometry(ghost: &GhostNode) -> Option<BezPath> {
    if !ghost.visible {
        return None;
    }
    let own = match &ghost.kind {
        NodeKind::Boolean { .. } => ghost.path.clone(),
        NodeKind::Text { .. } => ghost
            .text
            .as_ref()
            .map(mastik_core::text::outline)
            .filter(|p| !p.elements().is_empty()),
        NodeKind::Group | NodeKind::Root => {
            let inner: Vec<BezPath> = ghost
                .children
                .iter()
                .filter(|c| !c.mask)
                .filter_map(ghost_mask_geometry)
                .collect();
            mastik_core::boolean::evaluate(mastik_core::BoolOp::Union, &inner)
        }
        kind => geometry::local_path(kind),
    }?;
    Some(ghost.transform * own)
}
