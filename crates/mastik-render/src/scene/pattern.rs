//! Pattern fills and strokes: the source painted once per tile, masked by the
//! ink it fills.

use super::*;

/// How many patterns deep a tile may hold another pattern's tiles.
const MAX_PATTERN_DEPTH: usize = 4;

/// What drawing a pattern's tiles needs of the walk: the source is painted once
/// per tile through [`paint_node`], under the map that lands it on the tile.
pub(super) struct Tiles<'a, 'w> {
    pub(super) doc: &'a Document,
    pub(super) res: &'a Resolved,
    pub(super) ov: &'a RenderOverrides,
    /// World rectangles the walk is culled to; `None` where it is not (a ghost).
    pub(super) view: Option<&'a [Rect]>,
    pub(super) base: Affine,
    pub(super) edges: &'a Edges<'a>,
    pub(super) walk: &'a Walk<'w>,
}

impl Tiles<'_, '_> {
    /// `p`'s tiles over `cover`, a box in the space `world` maps to the world,
    /// unclipped: the caller masks them with the ink they fill. Only the tiles
    /// the view can show are drawn, so a fill zoomed into draws a screenful.
    ///
    /// `MAX_TILES` bounds one fill, and a pattern inside a pattern would
    /// multiply it: a nested fill draws nothing when its tiles over its whole
    /// cover, times those of every fill it is drawn inside, pass it. Neither
    /// the view nor the order of the walk moves that count, so every copy of a
    /// nested fill draws or none does, on the canvas as in an export.
    pub(super) fn draw<P: ScenePainter>(
        &self,
        painter: &mut P,
        world: Affine,
        cover: Rect,
        p: &mastik_core::pattern::PatternPaint,
    ) {
        let (doc, res) = (self.doc, self.res);
        let Some(source_box) = mastik_core::pattern::tile_box(doc, res, p.source) else {
            return;
        };
        {
            let stack = self.walk.shared.patterns.borrow();
            if stack.iter().any(|(s, _)| *s == p.source) || stack.len() >= MAX_PATTERN_DEPTH {
                return;
            }
        }
        if !mastik_core::build::affine_is_invertible(world) {
            return;
        }
        let whole = cover;
        // The view as the page sees it: inside a tile it arrives in the tiled
        // source's own world, where that walk culls, while `world` and the
        // tiles here land on the page.
        let to_page = self.walk.tile.get();
        let page_view: Option<Vec<Rect>> = (self.view).map(|view| {
            (view.iter())
                .map(|v| to_page.transform_rect_bbox(*v))
                .collect()
        });
        let cover = match &page_view {
            Some(view) => {
                let back = world.inverse();
                match view
                    .iter()
                    .map(|v| back.transform_rect_bbox(*v))
                    .reduce(|a, b| a.union(b))
                {
                    Some(seen) => cover.intersect(seen),
                    None => return,
                }
            }
            None => cover,
        };
        if !(cover.width() > 0.0 && cover.height() > 0.0) {
            return;
        }
        // As the preview draws the source: a source being dragged carries its
        // committed box with it, so its drawing stays put in every tile.
        let parent = doc.get(p.source).and_then(|n| n.parent());
        let parent_world = parent
            .and_then(|q| self.ov.world_transform(doc, res, q))
            .unwrap_or(Affine::IDENTITY);
        // Measured on the committed box, the one the resolved ink is beside.
        let reach = mastik_core::pattern::ink_reach(res, p.source, source_box);
        let source_box = match (
            self.ov.world_transform(doc, res, p.source),
            res.world_transform(p.source),
        ) {
            (Some(now), Some(was))
                if now != was && mastik_core::build::affine_is_invertible(was) =>
            {
                (now * was.inverse()).transform_rect_bbox(source_box)
            }
            _ => source_box,
        };
        let Some(places) = p.places(source_box.size(), reach, cover) else {
            return;
        };
        let own = match self.view {
            None => places.len(),
            Some(_) => (p.places(source_box.size(), reach, whole)).map_or(usize::MAX, |w| w.len()),
        };
        let outer = self.walk.shared.patterns.borrow().last().map(|(_, n)| *n);
        let made = outer.map_or(own, |n| n.saturating_mul(own));
        if outer.is_some() && made > mastik_core::pattern::MAX_TILES {
            return;
        }
        let walk = Walk {
            origins: &[],
            open: Default::default(),
            in_shadow: Default::default(),
            in_mask: std::cell::Cell::new(self.walk.in_mask.get()),
            backdrop: None,
            shared: self.walk.shared.clone(),
            tiled: Some(p.source),
            tile: std::cell::Cell::new(Affine::IDENTITY),
        };
        let everywhere = [Rect::new(
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::INFINITY,
        )];
        self.walk
            .shared
            .patterns
            .borrow_mut()
            .push((p.source, made));
        for at in places {
            let onto = world * p.tile_map(source_box, at);
            walk.tile.set(onto);
            // The view as the source's own world sees it, so the walk culls the
            // source where it really is against what this tile shows.
            let view: Vec<Rect> = match &page_view {
                Some(view) => {
                    let back = onto.inverse();
                    view.iter().map(|v| back.transform_rect_bbox(*v)).collect()
                }
                None => everywhere.to_vec(),
            };
            paint_node(
                doc,
                res,
                self.ov,
                p.source,
                onto * parent_world,
                &view,
                self.base,
                self.edges,
                painter,
                &walk,
            );
        }
        self.walk.shared.patterns.borrow_mut().pop();
    }
}

/// The pattern a fill or stroke paints with, when it is a shown one.
fn pattern_of(brush: &mastik_core::BrushSource) -> Option<&mastik_core::pattern::PatternPaint> {
    match brush.literal() {
        Some(Brush::Pattern(p)) => Some(p),
        _ => None,
    }
}

/// The opaque ink a pattern's own fill or stroke is drawn in as its tiles' mask,
/// at the pattern's opacity.
fn pattern_mask(p: &mastik_core::pattern::PatternPaint) -> mastik_core::BrushSource {
    mastik_core::BrushSource::Literal(Brush::Solid(
        mastik_core::peniko::Color::BLACK.with_alpha(p.opacity.clamp(0.0, 1.0)),
    ))
}

/// One run of [`with_patterns`]: paint drawn as it is, or one pattern item.
enum PatternRun<'p> {
    Plain(Paint),
    Tiled(Paint, &'p mastik_core::pattern::PatternPaint),
}

/// `paint` split into what draws as it is and each visible pattern fill or
/// stroke alone, in list order (fills, then strokes).
fn pattern_runs(paint: &Paint) -> Vec<PatternRun<'_>> {
    let mut out = Vec::new();
    let mut plain = Paint::default();
    for f in &paint.fills {
        match pattern_of(&f.brush).filter(|_| f.visible) {
            Some(p) => {
                if !plain.fills.is_empty() {
                    out.push(PatternRun::Plain(std::mem::take(&mut plain)));
                }
                let mut one = f.clone();
                one.value.brush = pattern_mask(p);
                out.push(PatternRun::Tiled(
                    Paint {
                        fills: vec![one],
                        strokes: Vec::new(),
                    },
                    p,
                ));
            }
            None => plain.fills.push(f.clone()),
        }
    }
    for s in &paint.strokes {
        match pattern_of(&s.brush).filter(|_| s.visible) {
            Some(p) => {
                if !plain.fills.is_empty() || !plain.strokes.is_empty() {
                    out.push(PatternRun::Plain(std::mem::take(&mut plain)));
                }
                let mut one = s.clone();
                one.value.brush = pattern_mask(p);
                out.push(PatternRun::Tiled(
                    Paint {
                        fills: Vec::new(),
                        strokes: vec![one],
                    },
                    p,
                ));
            }
            None => plain.strokes.push(s.clone()),
        }
    }
    if !plain.fills.is_empty() || !plain.strokes.is_empty() {
        out.push(PatternRun::Plain(plain));
    }
    out
}

/// `draw` over `paint`, each visible pattern fill or stroke drawn as its tiles
/// masked by its own ink: `draw` handed that one item in an opaque solid, so
/// every stroke alignment, dash and glyph clips the tiles as it would clip a
/// colour. `cover` is a box in `world`'s space holding all the ink. On a
/// painter that draws no patterns (a measure) the item is drawn as that solid
/// alone; without `tiles` (a brushed copy) it is left out. Split, type's runs
/// with a colour of their own draw first, once, in a pass of their own
/// ([`RunInk`]); unsplit, `draw` is handed [`RunInk::All`].
pub(super) fn with_patterns<P: ScenePainter>(
    painter: &mut P,
    paint: &Paint,
    tiles: Option<&Tiles<'_, '_>>,
    world: Affine,
    cover: Rect,
    mut draw: impl FnMut(&mut P, &Paint, RunInk),
) {
    if !paint
        .fills
        .iter()
        .map(|f| &f.brush)
        .chain(paint.strokes.iter().map(|s| &s.brush))
        .any(|b| pattern_of(b).is_some())
    {
        return draw(painter, paint, RunInk::All);
    }
    let measuring = !painter.draws_patterns();
    let tiles = tiles.filter(|_| !measuring);
    let clip = cover.to_path(TOLERANCE);
    draw(painter, &Paint::default(), RunInk::Own);
    for run in pattern_runs(paint) {
        match (run, tiles) {
            (PatternRun::Plain(plain), _) => draw(painter, &plain, RunInk::Shared),
            (PatternRun::Tiled(one, _), None) if measuring => draw(painter, &one, RunInk::Shared),
            (PatternRun::Tiled(..), None) => {}
            (PatternRun::Tiled(one, p), Some(tiles)) => {
                painter.push_layer(world, Some(&clip), ClipRule::NonZero, 1.0);
                tiles.draw(painter, world, cover, p);
                painter.push_mask_layer();
                draw(painter, &one, RunInk::Shared);
                painter.pop_layer();
                painter.pop_layer();
            }
        }
    }
}
