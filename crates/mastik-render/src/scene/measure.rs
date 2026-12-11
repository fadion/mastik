//! Measuring what a walk draws: the device ink of top-level items, and the damage
//! a preview does.

use super::*;

/// The device box of what the walk draws, never smaller: clips are not applied,
/// a stroke is grown by its widest mitre or cap, a glyph run by three ems, and an
/// effect layer counts its whole buffer box, escape and all.
pub(super) struct BoundsPainter {
    /// World → device pixels.
    pub(super) base: Affine,
    /// What [`ScenePainter::flatten_base`] answers: `base`, or inside a measure
    /// the transform of the walk that asked for it.
    pub(super) flatten: Affine,
    pub(super) ink: Option<Rect>,
}

impl BoundsPainter {
    fn add(&mut self, transform: Affine, local: Rect) {
        let device = (self.base * transform).transform_rect_bbox(local);
        self.ink = Some(self.ink.map_or(device, |r| r.union(device)));
    }
}

impl ScenePainter for BoundsPainter {
    /// A missing picture's placeholder lies inside the same path.
    fn has_image(&self, _: &mastik_core::ImageId) -> bool {
        true
    }
    fn flatten_base(&self, _: Affine) -> Affine {
        self.flatten
    }
    fn fill_path(&mut self, t: Affine, path: &BezPath, _: &Brush, _: Option<Framing>, _: ClipRule) {
        self.add(t, path.bounding_box());
    }
    fn stroke_path(&mut self, transform: Affine, path: &BezPath, stroke: &StrokePaint<'_>) {
        let reach = stroke.width / 2.0 * stroke.miter_limit.max(std::f64::consts::SQRT_2);
        self.add(transform, path.bounding_box().inflate(reach, reach));
    }
    fn draw_text(&mut self, transform: Affine, run: &TextRun<'_>) {
        let Some(first) = run.glyphs.first() else {
            return;
        };
        let at = |g: &TextGlyph| {
            Rect::new(
                f64::from(g.x),
                f64::from(g.y),
                f64::from(g.x),
                f64::from(g.y),
            )
        };
        let origins = run.glyphs.iter().fold(at(first), |r, g| r.union(at(g)));
        let em = 3.0 * f64::from(run.font_size);
        self.add(transform, origins.inflate(em, em));
    }
    fn push_layer(&mut self, _: Affine, _: Option<&BezPath>, _: ClipRule, _: f32) {}
    fn push_mask_layer(&mut self) {}
    fn push_effect_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        _: &[mastik_core::Keyed<Effect>],
    ) {
        self.add(transform, bounds);
    }
    fn pop_layer(&mut self) {}
    fn paints_backdrops(&self) -> bool {
        false
    }
    fn draws_patterns(&self) -> bool {
        false
    }
    fn backdrop_box(&mut self, transform: Affine, local: Rect) {
        self.add(transform, local);
    }
}

/// The device box of everything each of `tops` — children of `page` — draws
/// under `overrides`, beside the box of every ghost hanging off the page: the
/// damage a preview can do there. `None` when the page's children do not draw
/// independently of each other: a mask among them clips the ones after it, and a
/// preview reordering them changes which covers which.
pub fn top_level_ink(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    page: NodeId,
    tops: &[NodeId],
) -> Option<Vec<Rect>> {
    let node = doc.get(page)?;
    let masked = |c: &NodeId| doc.get(*c).is_some_and(|n| n.mask());
    if overrides.children_of(page).is_some()
        || node.children().iter().any(masked)
        || overrides.ghosts_of(page).any(|g| g.node.mask)
    {
        return None;
    }
    let world = res.world_transform(page).unwrap_or(Affine::IDENTITY);
    let items = tops
        .iter()
        .map(|id| Top::Node(*id))
        .chain(overrides.ghosts_of(page).map(|g| Top::Ghost(&g.node)));
    Some(
        items
            .filter_map(|item| ink_of(doc, res, vp, overrides, item, world))
            .collect(),
    )
}

/// The children of `page` that are or hold each of `ids` or a layer tiling one
/// of them as a pattern, once each. The page itself, nodes on other pages and
/// nodes the document does not hold name none. `users` is
/// [`mastik_core::pattern::users`] of `doc`, kept by a caller asking every frame.
pub fn tops_of(
    doc: &Document,
    users: &mastik_core::pattern::Users,
    page: NodeId,
    ids: impl IntoIterator<Item = NodeId>,
) -> Vec<NodeId> {
    // A moved frame names every node under it, so the walk up is a set's work.
    let mut seen = rustc_hash::FxHashSet::default();
    let mut tops: Vec<NodeId> = Vec::new();
    // A layer tiling one of them as a pattern draws it too, wherever it lies.
    'ids: for id in mastik_core::pattern::with_users_in(doc, users, ids) {
        if !seen.insert(id) {
            continue;
        }
        let mut at = id;
        loop {
            let Some(parent) = doc.get(at).and_then(|n| n.parent()) else {
                continue 'ids;
            };
            if parent == page {
                break;
            }
            at = parent;
        }
        if at == id || seen.insert(at) {
            tops.push(at);
        }
    }
    tops
}

/// The device rectangles a frame drawn under `before` has to redraw to show
/// `after`, the document and the view standing still: what each top-level item
/// either preview touches ([`RenderOverrides::touched`]) draws under both. `None`
/// when that cannot be said ([`top_level_ink`]'s cases). `users` as [`tops_of`].
pub fn damage(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    page: NodeId,
    users: &mastik_core::pattern::Users,
    before: &RenderOverrides,
    after: &RenderOverrides,
) -> Option<Vec<Rect>> {
    // The page itself stands for its ghosts, which `top_level_ink` measures
    // whatever is named.
    let tops = tops_of(doc, users, page, before.touched().chain(after.touched()));
    let mut out = top_level_ink(doc, res, vp, before, page, &tops)?;
    out.extend(top_level_ink(doc, res, vp, after, page, &tops)?);
    Some(out)
}

/// `damage` (device boxes on `page`) with what it changes through a background
/// blur or a glass added: a change behind one shows in it as far as it reads
/// ([`mastik_core::effect::backdrop_reach`]), past the box of the change itself. Followed through glass behind
/// glass, one glass further each round, and given up once the boxes cover half
/// the canvas, past which the canvas draws whole.
///
/// The glass is found through `Resolved::glass_within`, so a page with none walks
/// nothing, and among what the preview patches.
pub fn spread_through_backdrops(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    page: NodeId,
    damage: Vec<Rect>,
) -> Vec<Rect> {
    let base = device_base(vp);
    let mut candidates: Vec<NodeId> = overrides
        .patched()
        .filter(|id| overrides.get(*id).is_some_and(|o| o.effects.is_some()))
        .collect();
    let mut stack = vec![page];
    while let Some(id) = stack.pop() {
        if !res.glass_within(id) {
            continue;
        }
        candidates.push(id);
        if let Some(node) = doc.get(id) {
            stack.extend(node.children().iter().copied());
        }
    }
    candidates.sort_unstable();
    candidates.dedup();
    let glass: Vec<(Rect, f64)> = candidates
        .into_iter()
        .filter_map(|id| {
            // A mask and all under one draw no backdrop (`paint_node_pass`).
            for at in doc.self_and_ancestors(id) {
                let n = doc.get(at)?;
                if n.mask() {
                    return None;
                }
            }
            let node = doc.get(id)?;
            let stack = overrides
                .get(id)
                .and_then(|o| o.effects.as_deref())
                .unwrap_or(node.effects());
            let reach = mastik_core::effect::backdrop_reach(&doc.resolved_effects(id, stack))?;
            let world = res.world_transform(id)?;
            let ink = base.transform_rect_bbox(res.ink_bounds(id)?);
            Some((ink, reach * stretch(base * world)))
        })
        .collect();
    let canvas = Rect::new(
        0.0,
        0.0,
        f64::from(vp.pixel_size.0),
        f64::from(vp.pixel_size.1),
    );
    let on_canvas = |boxes: &[Rect]| -> f64 {
        boxes
            .iter()
            .map(|b| b.intersect(canvas))
            .filter(|b| b.width() > 0.0 && b.height() > 0.0)
            .map(|b| b.area())
            .sum()
    };
    let mut out = damage.clone();
    let mut frontier = damage;
    for _ in 0..glass.len() {
        if on_canvas(&out) * 2.0 > canvas.area() {
            break;
        }
        let mut next = Vec::new();
        for d in &frontier {
            for (ink, reach) in &glass {
                let hit = d.inflate(*reach, *reach).intersect(*ink);
                if hit.width() > 0.0
                    && hit.height() > 0.0
                    && !out.iter().chain(&next).any(|o| o.contains_rect(hit))
                {
                    next.push(hit);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        out.extend_from_slice(&next);
        frontier = next;
    }
    out
}

/// The device box of what `overrides` changes about `page`'s drawing: each
/// top-level item it touches and each ghost, as drawn under it. Empty for a
/// preview that touches nothing; `None` in [`top_level_ink`]'s cases. `users` as
/// [`tops_of`].
pub fn preview_ink(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    page: NodeId,
    users: &mastik_core::pattern::Users,
) -> Option<Vec<Rect>> {
    let tops = tops_of(doc, users, page, overrides.touched());
    top_level_ink(doc, res, vp, overrides, page, &tops)
}

/// The device box `world` covers through `vp`.
pub fn device_box(vp: &Viewport, world: Rect) -> Rect {
    device_base(vp).transform_rect_bbox(world)
}

/// One thing a page draws among its children.
#[derive(Clone, Copy)]
pub(super) enum Top<'a> {
    Node(NodeId),
    Ghost(&'a GhostNode),
}

/// [`BoundsPainter`]'s box for `item`, walked as [`walk`] walks it — through
/// outline mode's painter when that is on.
pub(super) fn ink_of(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    ov: &RenderOverrides,
    item: Top<'_>,
    page_world: Affine,
) -> Option<Rect> {
    fn draw<P: ScenePainter>(
        doc: &Document,
        res: &Resolved,
        ov: &RenderOverrides,
        item: Top<'_>,
        (world, view, base): (Affine, &[Rect], Affine),
        painter: &mut P,
    ) {
        let edges = Edges::none();
        let walk = Walk::new(&[]);
        match item {
            Top::Node(id) => {
                paint_node(doc, res, ov, id, world, view, base, &edges, painter, &walk)
            }
            Top::Ghost(g) => paint_ghost(
                doc, ov, g, true, false, world, base, &edges, painter, None, None,
            ),
        }
    }
    // A clipping frame this preview leaves as committed holds whatever changes
    // inside it in its own box. Where its committed ink already covers that
    // box (a frame with a fill), the ink answers without a walk of what it
    // holds, and no walk would answer less. A frame with effects, which may read
    // its contents, and anything escaping a clip are walked.
    if let Top::Node(id) = item
        && let Some(n) = doc.get(id)
        && matches!(n.kind(), NodeKind::Artboard { .. })
        && n.clip()
        && n.effects().is_empty()
        && ov.get(id).is_none()
        && !ov.any_escapes_clip()
        && ov.outline().is_none()
        && doc.shown(id)
        && let (Some(ink), Some(own)) = (res.ink_bounds(id), res.world_bounds(id))
        && ink.union(own) == ink
    {
        return Some(device_box(vp, ink).inflate(1.0, 1.0));
    }
    let base = device_base(vp);
    let at = (page_world, &[vp.view][..], base);
    let mut bounds = BoundsPainter {
        base,
        flatten: base,
        ink: None,
    };
    match ov.outline() {
        Some(ink) => {
            let mut outline = OutlinePainter {
                inner: &mut bounds,
                ink: Brush::Solid(ink),
                base,
                erasing: Vec::new(),
            };
            draw(doc, res, ov, item, at, &mut outline);
        }
        None => draw(doc, res, ov, item, at, &mut bounds),
    }
    bounds.ink
}
