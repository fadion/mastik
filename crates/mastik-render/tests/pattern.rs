//! Pattern fills through the CPU backend: the source is drawn once per tile,
//! cut to the filled layer's ink, hidden or not, and a pattern reaching itself
//! stops.

use mastik_core::kurbo::{Affine, Rect, RoundedRectRadii, Size, Vec2};
use mastik_core::pattern::{PatternLayout, PatternPaint};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    keyed_by_position,
};
use mastik_render::{ImageStore, VelloCpuRenderer, Viewport};

const BLUE: Color = Color::from_rgba8(20, 60, 230, 255);

fn rect(size: (f64, f64)) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(size.0, size.1),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

fn fill(brush: Brush) -> Vec<mastik_core::Keyed<Fill>> {
    keyed_by_position([Fill {
        brush: brush.into(),
        visible: true,
    }])
}

/// A page holding a 100 × 60 rect at the origin and a 10 × 10 blue square far
/// off at (500, 500), hidden when `hidden`. Answers the document, the rect and
/// the square.
fn doc(hidden: bool) -> (Document, NodeId, NodeId) {
    let mut ids = IdSource::new(3);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let (target, source) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: target,
            parent: page,
            index: 0,
            kind: rect((100.0, 60.0)),
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: source,
            parent: page,
            index: 1,
            kind: rect((10.0, 10.0)),
            transform: Some(Affine::translate((500.0, 500.0))),
            name: None,
        },
        Operation::SetFills {
            id: source,
            fills: fill(Brush::Solid(BLUE)),
        },
        Operation::SetVisible {
            id: source,
            visible: !hidden,
        },
    ]))
    .expect("the fixture builds");
    (doc, target, source)
}

/// The target's pixels at one unit a pixel, straight RGBA.
fn render(doc: &Document) -> Vec<u8> {
    let res = Resolved::rebuild(doc);
    let vp = Viewport {
        view: Rect::new(0.0, 0.0, 100.0, 60.0),
        pixel_size: (100, 60),
    };
    VelloCpuRenderer::new()
        .render_to_rgba(doc, &res, &vp, &ImageStore::new(), doc.first_page())
        .0
}

fn at(px: &[u8], x: usize, y: usize) -> [u8; 4] {
    let i = (y * 100 + x) * 4;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

fn is_blue(p: [u8; 4]) -> bool {
    p[3] > 240 && p[2] > 200 && p[0] < 40
}

fn patterned(doc: &mut Document, target: NodeId, p: PatternPaint) {
    doc.apply(&Transaction(vec![Operation::SetFills {
        id: target,
        fills: fill(Brush::Pattern(p)),
    }]))
    .expect("the pattern is written");
}

/// A grid with a gap across tiles the source in steps of tile and gap: ink in
/// each tile, nothing in the gap, a hidden source tiling all the same.
/// flip: the walk's visibility test ignoring `Walk::tiled` → fails at "the first tile".
#[test]
fn a_grid_tiles_the_source_with_its_gap() {
    let (mut doc, target, source) = doc(true);
    let mut p = PatternPaint::new(source);
    p.gap = Vec2::new(10.0, 0.0);
    patterned(&mut doc, target, p);
    let px = render(&doc);
    assert!(
        is_blue(at(&px, 5, 5)),
        "the first tile: {:?}",
        at(&px, 5, 5)
    );
    assert_eq!(at(&px, 15, 5)[3], 0, "the gap across is empty");
    assert!(is_blue(at(&px, 25, 5)), "the second tile");
    assert!(is_blue(at(&px, 5, 15)), "the row below, no gap down");
    assert!(is_blue(at(&px, 85, 55)), "tiles reach the far corner");
}

/// Offset rows slide every other row by half a step.
#[test]
fn offset_rows_slide_the_second_row() {
    let (mut doc, target, source) = doc(false);
    let mut p = PatternPaint::new(source);
    p.gap = Vec2::new(10.0, 0.0);
    p.layout = PatternLayout::OffsetRows { offset: 0.5 };
    patterned(&mut doc, target, p);
    let px = render(&doc);
    assert!(is_blue(at(&px, 5, 5)), "row one starts at the origin");
    assert_eq!(at(&px, 5, 15)[3], 0, "row two is slid off the origin");
    assert!(
        is_blue(at(&px, 15, 15)),
        "row two starts half a step across"
    );
}

/// Scale and origin move and size the tiles.
#[test]
fn scale_and_origin_place_the_tiles() {
    let (mut doc, target, source) = doc(true);
    let mut p = PatternPaint::new(source);
    p.scale = 2.0;
    p.gap = Vec2::new(20.0, 20.0);
    p.origin = mastik_core::kurbo::Point::new(10.0, 10.0);
    patterned(&mut doc, target, p);
    let px = render(&doc);
    assert_eq!(at(&px, 5, 5)[3], 0, "nothing before the origin's tile");
    assert!(is_blue(at(&px, 12, 12)), "the first tile at the origin");
    assert!(is_blue(at(&px, 28, 28)), "twenty units across at scale 2");
    assert_eq!(at(&px, 35, 15)[3], 0, "the gap after it");
}

/// The tiles are cut to the filled layer: nothing lands past its edge.
#[test]
fn tiles_stay_inside_the_filled_layer() {
    let (mut doc, target, source) = doc(true);
    doc.apply(&Transaction(vec![Operation::SetGeometry {
        id: target,
        geometry: mastik_core::GeometryPatch::Size(Size::new(45.0, 60.0)),
    }]))
    .expect("resized");
    patterned(&mut doc, target, PatternPaint::new(source));
    let px = render(&doc);
    assert!(is_blue(at(&px, 44, 5)), "inside the edge");
    assert_eq!(at(&px, 47, 5)[3], 0, "past the edge");
}

/// Two layers tiling each other draw once each and stop rather than recurse.
#[test]
fn patterns_tiling_each_other_stop() {
    let (mut doc, target, source) = doc(false);
    patterned(&mut doc, target, PatternPaint::new(source));
    patterned(&mut doc, source, PatternPaint::new(target));
    // Finishing at all is the assertion: an unguarded walk overflows the stack.
    let px = render(&doc);
    assert_eq!(px.len(), 100 * 60 * 4);
}

/// A pattern whose source is gone draws nothing.
#[test]
fn a_missing_source_draws_nothing() {
    let (mut doc, target, source) = doc(true);
    patterned(&mut doc, target, PatternPaint::new(source));
    doc.apply(&Transaction(vec![Operation::DeleteNode { id: source }]))
        .expect("deleted");
    let px = render(&doc);
    assert!(px.chunks(4).all(|p| p[3] == 0));
}

/// A stroke tiles the source along its own ink only: the ring is inked, the
/// inside is not.
#[test]
fn a_stroke_tiles_along_its_ink() {
    let (mut doc, target, source) = doc(true);
    let stroke = mastik_core::Stroke {
        brush: Brush::Pattern(PatternPaint::new(source)).into(),
        width: 6.0,
        ..Default::default()
    };
    doc.apply(&Transaction(vec![Operation::SetStrokes {
        id: target,
        strokes: keyed_by_position([stroke]),
    }]))
    .expect("stroked");
    let px = render(&doc);
    assert!(is_blue(at(&px, 1, 30)), "on the left edge's ring");
    assert_eq!(at(&px, 50, 30)[3], 0, "not inside");
}

/// A source being dragged keeps its drawing in place in every tile: the tile's
/// box moves with it.
/// flip: `Tiles::draw` keeping the committed box under a moved source → fails
/// at "the first tile".
#[test]
fn a_dragged_source_stays_put_in_its_tiles() {
    let (mut doc, target, source) = doc(false);
    let mut p = PatternPaint::new(source);
    p.gap = Vec2::new(10.0, 0.0);
    patterned(&mut doc, target, p);
    let res = Resolved::rebuild(&doc);
    let moved = Transaction(vec![Operation::SetTransform {
        id: source,
        transform: Affine::translate((506.0, 500.0)),
    }]);
    let ov =
        mastik_render::RenderOverrides::from_transaction(&doc, &res, &moved).expect("a preview");
    let vp = Viewport {
        view: Rect::new(0.0, 0.0, 100.0, 60.0),
        pixel_size: (100, 60),
    };
    let px = VelloCpuRenderer::new()
        .render_subtrees_with(
            &doc,
            &res,
            &vp,
            &ImageStore::new(),
            &[doc.first_page()],
            &ov,
        )
        .0;
    assert!(is_blue(at(&px, 5, 5)), "the first tile");
    assert_eq!(at(&px, 15, 5)[3], 0, "the gap stays empty");
}

/// An edit to the source damages the layers tiling it, on whatever page.
/// flip: `tops_of` walking `ids` without `pattern::with_users` → fails at "tiles it".
#[test]
fn editing_the_source_damages_the_layers_tiling_it() {
    let (mut doc, target, source) = doc(true);
    patterned(&mut doc, target, PatternPaint::new(source));
    let tops = mastik_render::scene::tops_of(&doc, doc.first_page(), [source]);
    assert!(tops.contains(&target), "tiles it: {tops:?}");
}
