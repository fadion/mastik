//! Pattern fills: a paint that tiles another layer, kept live.
//!
//! A pattern names its source by id and stores nothing of it, so an edit to the
//! source repaints every fill tiling it. The tile is the source as drawn on its
//! page: its world box sets the tile's size, and its own rotation and scale ride
//! along. A source that is gone leaves the fill drawing nothing until another is
//! picked; a source hidden on its page still tiles.

use crate::document::Document;
use crate::id::NodeId;
use crate::image::Brush;
use crate::resolve::Resolved;
use kurbo::{Affine, Insets, Point, Rect, Size, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

/// The most tiles one pattern fill draws. Past it the tile is too small to read
/// at the size it is drawn, and the fill draws nothing rather than stall a frame.
pub const MAX_TILES: usize = 4096;

/// The smallest and largest tile scale.
pub const SCALE_RANGE: std::ops::RangeInclusive<f64> = 0.01..=100.0;

/// How tiles are laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternLayout {
    /// Rows and columns, every tile under the one above.
    #[default]
    Grid,
    /// Every other row slid across by `offset`, a fraction of a tile's step:
    /// `0.5` with the gap down set to half a tile is the hexagonal layout.
    OffsetRows { offset: f64 },
}

/// A fill or stroke that tiles `source`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternPaint {
    /// The layer tiled.
    pub source: NodeId,
    // Every field is written, even at its default, so a compare of two files
    // reads none as another type's skipped default; an agent may leave them out.
    #[serde(default)]
    pub layout: PatternLayout,
    /// The space between tiles, across and down, in the filled layer's units.
    #[serde(default)]
    pub gap: Vec2,
    /// The tile's size over the source's. Held to [`SCALE_RANGE`] when read, as
    /// the opacity is to `0..=1`: the operations refuse a value outside, so one
    /// kept from a file would make every undo, paste and edit of its layer fail.
    #[serde(default = "one64", deserialize_with = "scale_in_range")]
    pub scale: f64,
    /// Where the first tile's top-left corner sits, in the filled layer's space.
    #[serde(default)]
    pub origin: Point,
    /// The whole pattern's opacity, `0.0..=1.0`, as a gradient's is.
    #[serde(default = "one32", deserialize_with = "opacity_in_range")]
    pub opacity: f32,
}

fn one64() -> f64 {
    1.0
}

fn scale_in_range<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = f64::deserialize(d)?;
    Ok(v.clamp(*SCALE_RANGE.start(), *SCALE_RANGE.end()))
}

fn opacity_in_range<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(f32::deserialize(d)?.clamp(0.0, 1.0))
}
fn one32() -> f32 {
    1.0
}

impl PatternPaint {
    /// A grid of `source` at its own size, no gap, starting at the layer's origin.
    pub fn new(source: NodeId) -> Self {
        Self {
            source,
            layout: PatternLayout::Grid,
            gap: Vec2::ZERO,
            scale: 1.0,
            origin: Point::ORIGIN,
            opacity: 1.0,
        }
    }

    /// Whether every number is finite and in range (invariant 8).
    pub fn is_valid(&self) -> bool {
        let offset_ok = match self.layout {
            PatternLayout::Grid => true,
            PatternLayout::OffsetRows { offset } => offset.is_finite(),
        };
        offset_ok
            && self.gap.x.is_finite()
            && self.gap.y.is_finite()
            && self.scale.is_finite()
            && SCALE_RANGE.contains(&self.scale)
            && self.origin.x.is_finite()
            && self.origin.y.is_finite()
            && crate::limits::valid_opacity(self.opacity)
    }

    /// The step from one tile to the next, across and down, for a tile `tile` big.
    /// A gap that would make tiles overlap past each other is held to no step
    /// shorter than a hundredth of the tile.
    pub fn step(&self, tile: Size) -> Vec2 {
        Vec2::new(
            (tile.width + self.gap.x).max(tile.width * 0.01),
            (tile.height + self.gap.y).max(tile.height * 0.01),
        )
    }

    /// How far row `row` slides across, for a tile stepping `step`.
    fn row_shift(&self, row: i64, step: Vec2) -> f64 {
        match self.layout {
            PatternLayout::OffsetRows { offset } if row.rem_euclid(2) == 1 => {
                offset.rem_euclid(1.0) * step.x
            }
            _ => 0.0,
        }
    }

    /// The top-left corner of every tile, `tile` big, whose ink reaches into
    /// `cover`, in the filled layer's space, row by row: the order tiles are drawn
    /// in, so a later one overlaps an earlier. `reach` is how far the source's ink
    /// passes its box on each side, before scaling ([`ink_reach`]). `None` when
    /// that is more than [`MAX_TILES`] or the tile is empty.
    pub fn places(&self, tile: Size, reach: Insets, cover: Rect) -> Option<Vec<Point>> {
        let size = tile * self.scale;
        if !(size.width > 0.0 && size.height > 0.0) || !cover.is_finite() {
            return None;
        }
        // A tile's ink reaches the cover exactly when its box reaches the cover
        // grown by the reach on the opposite sides.
        let s = self.scale;
        let r = Insets::new(reach.x1 * s, reach.y1 * s, reach.x0 * s, reach.y0 * s);
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            return None;
        }
        let cover = cover + r;
        let step = self.step(size);
        let rel = cover - self.origin.to_vec2();
        let r0 = ((rel.y0 - size.height) / step.y).floor();
        let r1 = (rel.y1 / step.y).ceil();
        // One step more on the left takes in a slid row's first tile.
        let c0 = ((rel.x0 - size.width) / step.x).floor() - 1.0;
        let c1 = (rel.x1 / step.x).ceil();
        // Counted in `f64` before any cast: a far origin or a vanishing tile puts
        // the indices past `i64`, where the cast saturates and the sums overflow.
        const FAR: f64 = 1e15;
        let count = (r1 - r0 + 1.0) * (c1 - c0 + 1.0);
        // `contains` is false for `NaN`, which therefore places nothing too.
        let near = [r0, r1, c0, c1].iter().all(|v| (-FAR..=FAR).contains(v));
        if !near || !(1.0..=(MAX_TILES * 2) as f64).contains(&count) {
            return None;
        }
        let (r0, r1, c0, c1) = (r0 as i64, r1 as i64, c0 as i64, c1 as i64);
        let mut out = Vec::new();
        for r in r0..=r1 {
            let shift = self.row_shift(r, step);
            for c in c0..=c1 {
                let at = Point::new(
                    self.origin.x + c as f64 * step.x + shift,
                    self.origin.y + r as f64 * step.y,
                );
                let tile = Rect::from_origin_size(at, size);
                if tile.x1 > cover.x0
                    && tile.x0 < cover.x1
                    && tile.y1 > cover.y0
                    && tile.y0 < cover.y1
                {
                    out.push(at);
                }
            }
        }
        (out.len() <= MAX_TILES).then_some(out)
    }

    /// The map from the source's world space to one tile placed at `at` in the
    /// filled layer's space, for a source whose world box is `source_box`.
    pub fn tile_map(&self, source_box: Rect, at: Point) -> Affine {
        Affine::translate(at.to_vec2())
            * Affine::scale(self.scale)
            * Affine::translate(-source_box.origin().to_vec2())
    }
}

/// The box one tile of `source` covers before scaling: its world box as drawn.
/// `None` for a source the document no longer holds or one with no extent.
pub fn tile_box(doc: &Document, res: &Resolved, source: NodeId) -> Option<Rect> {
    doc.get(source)?;
    res.world_bounds(source)
        .filter(|b| b.is_finite() && b.width() > 0.0 && b.height() > 0.0)
}

/// How far `source`'s ink (a shadow, an outside stroke) passes its world box
/// `source_box` on each side, none where it stays inside. Every tile is drawn
/// whole, so a neighbour's ink can land in a tile.
pub fn ink_reach(res: &Resolved, source: NodeId, source_box: Rect) -> Insets {
    let ink = res.ink_bounds(source).unwrap_or(source_box);
    let out = ink - source_box;
    Insets::new(
        out.x0.max(0.0),
        out.y0.max(0.0),
        out.x1.max(0.0),
        out.y1.max(0.0),
    )
}

/// Why `source` cannot be tiled by a fill of `filled`, if it cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The source is the filled layer or one of its ancestors.
    PartOf,
    /// The source draws, through its own patterns, the filled layer.
    Cycle,
    /// The source is a page or the document's root.
    Page,
}

impl Refusal {
    /// Every refusal. `every_refusal_is_listed` stops a new variant compiling
    /// until it is here.
    pub const ALL: [Refusal; 3] = [Refusal::PartOf, Refusal::Cycle, Refusal::Page];

    /// What the status line says on a refused pick.
    pub fn message(self) -> &'static str {
        match self {
            Refusal::PartOf => "A pattern can't tile a layer it is part of",
            Refusal::Cycle => "A pattern can't tile a layer whose fill uses this pattern",
            Refusal::Page => "A pattern can't tile a page",
        }
    }
}

/// Why `source` cannot be the pattern of a fill on `filled`, if it cannot.
pub fn refusal(doc: &Document, filled: NodeId, source: NodeId) -> Option<Refusal> {
    let node = doc.get(source)?;
    if doc.is_page(source) || node.parent().is_none() {
        return Some(Refusal::Page);
    }
    if doc.self_and_ancestors(filled).any(|id| id == source) {
        return Some(Refusal::PartOf);
    }
    draws(doc, source, filled).then_some(Refusal::Cycle)
}

/// Whether drawing `a` draws `b`: `b` is `a` or under it, or a pattern somewhere
/// in `a`'s subtree tiles a layer that draws `b`.
pub fn draws(doc: &Document, a: NodeId, b: NodeId) -> bool {
    let mut seen = FxHashSet::default();
    let mut todo = vec![a];
    while let Some(at) = todo.pop() {
        if !seen.insert(at) {
            continue;
        }
        let Some(node) = doc.get(at) else { continue };
        if at == b {
            return true;
        }
        todo.extend(node.children().iter().copied());
        todo.extend(sources_of(node));
    }
    false
}

/// The sources the fills and strokes of `node` tile.
pub fn sources_of(node: &crate::Node) -> impl Iterator<Item = NodeId> + '_ {
    let paint = node.paint();
    paint
        .fills
        .iter()
        .map(|f| &f.brush)
        .chain(paint.strokes.iter().map(|s| &s.brush))
        .filter_map(|b| match b.literal() {
            Some(Brush::Pattern(p)) => Some(p.source),
            _ => None,
        })
}

/// The pattern source `brush` tiles, rewritten by `f`; any other brush as it is.
pub(crate) fn map_source(brush: &mut crate::BrushSource, f: &mut impl FnMut(NodeId) -> NodeId) {
    if let Some(Brush::Pattern(p)) = brush.literal_mut() {
        p.source = f(p.source);
    }
}

/// Every pattern source in `paint`'s fills and strokes, rewritten by `f`.
pub(crate) fn map_sources(paint: &mut crate::node::Paint, mut f: impl FnMut(NodeId) -> NodeId) {
    let fills = paint.fills.iter_mut().map(|x| &mut x.brush);
    for b in fills.chain(paint.strokes.iter_mut().map(|s| &mut s.brush)) {
        map_source(b, &mut f);
    }
}

/// Every layer tiling each source, by source: what [`users`] returns.
pub type Users = FxHashMap<NodeId, Vec<NodeId>>;

/// Every layer tiling each source, by source. A scan of every node, so a caller
/// asking each frame of one document keeps the map ([`with_users_in`]).
pub fn users(doc: &Document) -> Users {
    let mut out: Users = FxHashMap::default();
    for id in doc.node_ids() {
        let Some(node) = doc.get(id) else { continue };
        for s in sources_of(node) {
            let users = out.entry(s).or_default();
            if users.last() != Some(&id) {
                users.push(id);
            }
        }
    }
    out
}

/// `ids` and every layer whose drawing changes when one of them does through a
/// pattern: a fill tiling one of them or an ancestor of one, and so on through
/// fills tiling those. What damage follows when a source is edited.
pub fn with_users(doc: &Document, ids: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
    with_users_in(doc, &users(doc), ids)
}

/// [`with_users`] over `users`, which must be [`users`] of `doc` as it stands.
pub fn with_users_in(
    doc: &Document,
    users: &Users,
    ids: impl IntoIterator<Item = NodeId>,
) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = ids.into_iter().collect();
    if users.is_empty() {
        return out;
    }
    let mut seen: FxHashSet<NodeId> = out.iter().copied().collect();
    let mut i = 0;
    while i < out.len() {
        for id in doc.self_and_ancestors(out[i]) {
            for u in users.get(&id).into_iter().flatten() {
                if seen.insert(*u) {
                    out.push(*u);
                }
            }
        }
        i += 1;
    }
    out
}

/// The fills that tile one of `deleted` or a layer under one, among the layers
/// that survive the delete: how many patterns a delete leaves with no source.
pub fn orphaned(doc: &Document, deleted: &[NodeId]) -> usize {
    let mut gone: FxHashSet<NodeId> = FxHashSet::default();
    let mut todo: Vec<NodeId> = deleted.to_vec();
    while let Some(id) = todo.pop() {
        if gone.insert(id)
            && let Some(n) = doc.get(id)
        {
            todo.extend(n.children().iter().copied());
        }
    }
    doc.node_ids()
        .filter(|id| !gone.contains(id))
        .filter_map(|id| doc.get(id))
        .map(|n| sources_of(n).filter(|s| gone.contains(s)).count())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Refusal::ALL` holds every variant: the match stops a new one compiling
    /// until it is handled here.
    #[test]
    fn every_refusal_is_listed() {
        for r in [Refusal::PartOf, Refusal::Cycle, Refusal::Page] {
            match r {
                Refusal::PartOf | Refusal::Cycle | Refusal::Page => {
                    assert!(Refusal::ALL.contains(&r), "{r:?}");
                }
            }
        }
    }

    /// A grid's places cover a box edge to edge with no tile wholly outside it.
    #[test]
    fn a_grid_covers_the_box_and_nothing_past_it() {
        let p = PatternPaint::new(NodeId::NOWHERE);
        let places = p
            .places(
                Size::new(10.0, 10.0),
                Insets::ZERO,
                Rect::new(0.0, 0.0, 30.0, 20.0),
            )
            .expect("a few tiles");
        assert_eq!(places.len(), 6);
        assert!(places.contains(&Point::new(20.0, 10.0)));
    }

    /// A far origin and a vanishing tile, both valid, place nothing rather than
    /// overflowing the tile indices.
    /// flip: `places` without its `FAR` bound → fails at the far origin.
    #[test]
    fn a_far_origin_or_a_vanishing_tile_places_nothing() {
        let cover = Rect::new(-50.0, -50.0, 50.0, 50.0);
        let far = PatternPaint {
            origin: Point::new(1e300, 0.0),
            ..PatternPaint::new(NodeId::NOWHERE)
        };
        assert!(far.is_valid());
        assert_eq!(far.places(Size::new(10.0, 10.0), Insets::ZERO, cover), None);
        let p = PatternPaint::new(NodeId::NOWHERE);
        assert_eq!(
            p.places(Size::new(1e-300, 1e-300), Insets::ZERO, cover),
            None
        );
    }

    /// Offset rows slide every other row by the fraction of a step.
    #[test]
    fn offset_rows_slide_every_other_row() {
        let mut p = PatternPaint::new(NodeId::NOWHERE);
        p.layout = PatternLayout::OffsetRows { offset: 0.5 };
        p.gap = Vec2::new(2.0, 0.0);
        let places = p
            .places(
                Size::new(10.0, 10.0),
                Insets::ZERO,
                Rect::new(0.0, 0.0, 24.0, 20.0),
            )
            .expect("a few tiles");
        assert!(places.contains(&Point::new(0.0, 0.0)));
        assert!(places.contains(&Point::new(6.0, 10.0)));
        assert!(!places.contains(&Point::new(0.0, 10.0)));
    }

    /// A tile whose box is outside the cover is still placed when its ink, scaled,
    /// reaches in — on the side the ink reaches from, and only there.
    /// flip: `places` growing the cover by `reach` unmirrored → fails at the left tile.
    #[test]
    fn a_tile_whose_ink_reaches_in_is_placed() {
        let mut p = PatternPaint::new(NodeId::NOWHERE);
        p.scale = 2.0;
        // Tiles 20 wide; ink 3 (6 scaled) past the right edge only.
        let reach = Insets::new(0.0, 0.0, 3.0, 0.0);
        let cover = Rect::new(0.0, 0.0, 20.0, 20.0);
        let places = p
            .places(Size::new(10.0, 10.0), reach, cover)
            .expect("a few tiles");
        assert_eq!(places, vec![Point::new(-20.0, 0.0), Point::ORIGIN]);
        let bare = p
            .places(Size::new(10.0, 10.0), Insets::ZERO, cover)
            .expect("one tile");
        assert_eq!(bare, vec![Point::ORIGIN]);
    }

    /// A tile too small for the box is refused rather than drawn a million times.
    #[test]
    fn too_many_tiles_draw_nothing() {
        let p = PatternPaint::new(NodeId::NOWHERE);
        assert!(
            p.places(
                Size::new(1.0, 1.0),
                Insets::ZERO,
                Rect::new(0.0, 0.0, 1000.0, 1000.0)
            )
            .is_none()
        );
    }

    /// The tile map lands the source's box on the tile's place at its scale.
    #[test]
    fn the_tile_map_lands_the_source_box_on_its_place() {
        let mut p = PatternPaint::new(NodeId::NOWHERE);
        p.scale = 2.0;
        let m = p.tile_map(Rect::new(100.0, 50.0, 110.0, 60.0), Point::new(5.0, 7.0));
        assert_eq!(m * Point::new(100.0, 50.0), Point::new(5.0, 7.0));
        assert_eq!(m * Point::new(110.0, 60.0), Point::new(25.0, 27.0));
    }

    /// A pattern written with only its source, as an agent may, reads back with
    /// every other field at its default.
    #[test]
    fn a_bare_pattern_reads_with_its_defaults() {
        let p = PatternPaint::new(NodeId::NOWHERE);
        let source = serde_json::to_value(p.source).unwrap();
        let bare = serde_json::json!({ "source": source });
        let back: PatternPaint = serde_json::from_value(bare).unwrap();
        assert_eq!(back, p);
    }
}
