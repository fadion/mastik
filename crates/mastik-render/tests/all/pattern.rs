//! Pattern fills through the CPU backend: the source is drawn once per tile,
//! cut to the filled layer's ink, hidden or not, and a pattern reaching itself
//! stops.

use mastik_core::kurbo::{Affine, Rect, RoundedRectRadii, Size, Vec2};
use mastik_core::pattern::{PatternLayout, PatternPaint};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    item::keyed_by_position,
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
    sized(hidden, (100.0, 60.0), (10.0, 10.0))
}

/// `doc` with the rect `target` and the square `source` in size.
fn sized(hidden: bool, target: (f64, f64), source: (f64, f64)) -> (Document, NodeId, NodeId) {
    let (target_size, source_size) = (target, source);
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
            kind: rect(target_size),
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: source,
            parent: page,
            index: 1,
            kind: rect(source_size),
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

/// A tile wholly past the filled layer's edge is still drawn when its shadow
/// reaches in: tiles step 20 from 105, so the one at 105 casts 15 to the left
/// onto 90..100, past the tile at 85.
/// flip: `Tiles::draw` passing no reach to `places` → fails at "the outside tile's shadow".
#[test]
fn a_tile_outside_the_layer_casts_its_shadow_in() {
    let (mut doc, target, source) = doc(true);
    let shadow = mastik_core::Shadow {
        offset: Vec2::new(-15.0, 0.0),
        blur: 0.0,
        spread: 0.0,
        color: Color::from_rgba8(0, 0, 0, 255),
        blend: mastik_core::BlendMode::Normal,
    };
    doc.apply(&Transaction(vec![Operation::SetEffects {
        id: source,
        effects: keyed_by_position([mastik_core::Effect::new(
            mastik_core::EffectKind::DropShadow(shadow),
        )]),
    }]))
    .expect("the shadow is set");
    let mut p = PatternPaint::new(source);
    p.gap = Vec2::new(10.0, 10.0);
    p.origin = mastik_core::kurbo::Point::new(105.0, 0.0);
    patterned(&mut doc, target, p);
    let px = render(&doc);
    assert!(is_blue(at(&px, 88, 5)), "the tile at 85");
    assert!(
        at(&px, 97, 5)[3] > 240,
        "the outside tile's shadow: {:?}",
        at(&px, 97, 5)
    );
    assert_eq!(at(&px, 97, 15)[3], 0, "the gap below");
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

/// A frame's pattern stroke with a custom side wider than the stroke's own
/// width tiles that side's whole ink, as the SVG draws it.
/// flip: `paint_frame_strokes` measuring its cover by the stroke's width →
/// fails at "the wide side's outer ink".
#[test]
fn a_frames_wide_custom_side_tiles_its_whole_ink() {
    let (mut doc, _, source) = doc(true);
    let mut ids = IdSource::new(5);
    let frame = ids.mint();
    let page = doc.first_page();
    let stroke = mastik_core::Stroke {
        brush: Brush::Pattern(PatternPaint::new(source)).into(),
        width: 1.0,
        align: mastik_core::StrokeAlign::Center,
        sides: mastik_core::StrokeSides::Custom {
            top: 30.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        },
        ..Default::default()
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: frame,
            parent: page,
            index: 2,
            kind: NodeKind::Artboard {
                size: Size::new(60.0, 20.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0, 30.0))),
            name: None,
        },
        Operation::SetStrokes {
            id: frame,
            strokes: keyed_by_position([stroke]),
        },
    ]))
    .expect("the frame");
    let px = render(&doc);
    assert!(is_blue(at(&px, 50, 28)), "fixture: the side's inner ink");
    assert!(is_blue(at(&px, 50, 18)), "the wide side's outer ink");
}

/// Type with a pattern fill draws a run with its own colour in that colour,
/// once, and the rest of its runs in the tiles.
/// flip: `with_patterns` without its own-colour pass, or handing its tiled pass
/// `RunInk::All` (the tiles then cover the run) → each fails at "the red run".
#[test]
fn a_run_with_its_own_colour_keeps_it_under_a_pattern() {
    let (mut doc, _, source) = doc(true);
    let red = Color::from_rgba8(230, 30, 30, 255);
    let style = mastik_core::TextStyle {
        font_size: 40.0,
        ..Default::default()
    };
    let mut spans = mastik_core::node::CharSpans::default();
    spans.set(0..2, mastik_core::CharAttr::Color(Some(red)), &style);
    let text = IdSource::new(4).mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: text,
            parent: doc.first_page(),
            index: 2,
            kind: NodeKind::Text {
                content: "HHHH".into(),
                style: Box::new(style),
                spans,
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((2.0, 5.0))),
            name: None,
        },
        Operation::SetFills {
            id: text,
            fills: fill(Brush::Pattern(PatternPaint::new(source))),
        },
    ]))
    .expect("the type is written");
    let px = render(&doc);
    let is_red = |p: &[u8]| p[3] > 240 && p[0] > 200 && p[2] < 60;
    let reds = px.chunks(4).filter(|p| is_red(p)).count();
    let blues = px
        .chunks(4)
        .filter(|p| is_blue([p[0], p[1], p[2], p[3]]))
        .count();
    assert!(reds > 50, "the red run: {reds} red pixels");
    assert!(blues > 50, "the other runs tile: {blues} blue pixels");
}

/// Type whose fills are a colour under a pattern draws its underline once, in
/// its first fill's colour, as the outlined SVG does, not again in the tiles.
/// flip: `Painted::with_paint` letting every part holding a fill draw the
/// decorations → fails at "the underline is red".
#[test]
fn an_underline_under_a_pattern_takes_the_first_fill_once() {
    let (mut doc, _, source) = doc(true);
    let red = Color::from_rgba8(230, 30, 30, 255);
    let style = mastik_core::TextStyle {
        font_size: 30.0,
        underline: Some(mastik_core::typography::Decoration {
            thickness: Some(mastik_core::Length::Px(4.0)),
            ..Default::default()
        }),
        ..Default::default()
    };
    let text = IdSource::new(4).mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: text,
            parent: doc.first_page(),
            index: 2,
            kind: NodeKind::Text {
                content: "HHHH".into(),
                style: Box::new(style),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((2.0, 5.0))),
            name: None,
        },
        Operation::SetFills {
            id: text,
            fills: keyed_by_position([
                Fill {
                    brush: Brush::Solid(red).into(),
                    visible: true,
                },
                Fill {
                    brush: Brush::Pattern(PatternPaint::new(source)).into(),
                    visible: true,
                },
            ]),
        },
    ]))
    .expect("the type is written");
    let res = Resolved::rebuild(&doc);
    let band = res.text_layout(text).expect("laid out").decorations[0].band;
    let (x, y) = (band.center().x + 2.0, band.center().y + 5.0);
    let p = at(&render(&doc), x as usize, y as usize);
    assert!(
        p[3] > 240 && p[0] > 200 && p[2] < 60,
        "the underline is red: {p:?} at ({x}, {y})"
    );
}

/// Outlined type whose one stroke is a pattern draws its underline black, as
/// the outlined SVG and the same type with a solid stroke do, not in the tiles.
/// flip: `Painted::with_paint` giving the decorations to a part with no fill of
/// a layer with none → fails at "the underline is black".
#[test]
fn an_underline_on_outlined_type_with_a_pattern_stroke_is_black() {
    let (mut doc, _, source) = doc(true);
    let style = mastik_core::TextStyle {
        font_size: 30.0,
        underline: Some(mastik_core::typography::Decoration {
            thickness: Some(mastik_core::Length::Px(4.0)),
            ..Default::default()
        }),
        ..Default::default()
    };
    let text = IdSource::new(4).mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: text,
            parent: doc.first_page(),
            index: 2,
            kind: NodeKind::Text {
                content: "HHHH".into(),
                style: Box::new(style),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((2.0, 5.0))),
            name: None,
        },
        Operation::SetFills {
            id: text,
            fills: Vec::new(),
        },
        Operation::SetStrokes {
            id: text,
            strokes: keyed_by_position([mastik_core::Stroke {
                brush: Brush::Pattern(PatternPaint::new(source)).into(),
                width: 1.0,
                align: mastik_core::StrokeAlign::Center,
                ..Default::default()
            }]),
        },
    ]))
    .expect("the type is written");
    let res = Resolved::rebuild(&doc);
    let band = res.text_layout(text).expect("laid out").decorations[0].band;
    let (x, y) = (band.center().x + 2.0, band.center().y + 5.0);
    let p = at(&render(&doc), x as usize, y as usize);
    assert!(
        p[3] > 240 && p[0] < 40 && p[1] < 40 && p[2] < 40,
        "the underline is black: {p:?} at ({x}, {y})"
    );
}

/// Type set tighter than its glyphs tiles them whole: a descender below the
/// text box takes the pattern too.
/// flip: `ink_cover` taking the text box alone → fails at "below the box".
#[test]
fn a_pattern_covers_glyphs_past_the_text_box() {
    let (mut doc, _, source) = doc(true);
    let style = mastik_core::TextStyle {
        font_size: 40.0,
        line_height: Some(mastik_core::Length::Em(0.6)),
        ..Default::default()
    };
    let text = IdSource::new(4).mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: text,
            parent: doc.first_page(),
            index: 2,
            kind: NodeKind::Text {
                content: "ggg".into(),
                style: Box::new(style),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((2.0, 5.0))),
            name: None,
        },
        Operation::SetFills {
            id: text,
            fills: fill(Brush::Pattern(PatternPaint::new(source))),
        },
    ]))
    .expect("the type is written");
    let res = Resolved::rebuild(&doc);
    let bottom = res.text_layout(text).expect("laid out").bounds().y1 + 5.0;
    let px = render(&doc);
    let below = (0..100)
        .flat_map(|x| ((bottom.ceil() as usize + 1)..60).map(move |y| (x, y)))
        .filter(|&(x, y)| is_blue(at(&px, x, y)))
        .count();
    assert!(below > 5, "below the box at {bottom}: {below} blue pixels");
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
/// flip: `tops_of` walking `ids` without `pattern::with_users_in` → fails at "tiles it".
#[test]
fn editing_the_source_damages_the_layers_tiling_it() {
    let (mut doc, target, source) = doc(true);
    patterned(&mut doc, target, PatternPaint::new(source));
    let users = mastik_core::pattern::users(&doc);
    let tops = mastik_render::scene::tops_of(&doc, &users, doc.first_page(), [source]);
    assert!(tops.contains(&target), "tiles it: {tops:?}");
}

/// A frame source whose fill stays out of exports tiles without that fill, its
/// content kept; with the flag off the fill tiles too.
/// flip: `paint_node` ignoring `fill_hidden_in_export` in a tile → fails at
/// "the fill is left out".
#[test]
fn a_frame_tiles_without_the_fill_its_exports_leave_out() {
    for hidden in [true, false] {
        let (mut doc, target, _) = doc(false);
        let mut ids = IdSource::new(4);
        let (frame, dot) = (ids.mint(), ids.mint());
        let page = doc.first_page();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: page,
                index: 2,
                kind: NodeKind::Artboard {
                    size: Size::new(20.0, 20.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((300.0, 300.0))),
                name: None,
            },
            Operation::SetFills {
                id: frame,
                fills: fill(Brush::Solid(Color::WHITE)),
            },
            Operation::SetFillHiddenInExport { id: frame, hidden },
            Operation::CreateNode {
                id: dot,
                parent: frame,
                index: 0,
                kind: rect((10.0, 10.0)),
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: dot,
                fills: fill(Brush::Solid(BLUE)),
            },
        ]))
        .expect("the frame");
        patterned(&mut doc, target, PatternPaint::new(frame));
        let px = render(&doc);
        assert!(is_blue(at(&px, 5, 5)), "the content tiles");
        match hidden {
            true => assert_eq!(at(&px, 15, 15)[3], 0, "the fill is left out"),
            false => assert_eq!(at(&px, 15, 15), [255, 255, 255, 255], "the fill tiles"),
        }
    }
}

/// A small source tiled large keeps its tiles under level of detail: the cut
/// measures the source as the tile draws it, not where it sits on its page.
/// flip: `paint_node_pass` measuring `sub_pixel` without the tile's map →
/// fails at "a tile at a tenth".
#[test]
fn a_small_source_tiled_large_survives_level_of_detail() {
    let (mut doc, target, source) = sized(true, (400.0, 400.0), (4.0, 4.0));
    let mut p = PatternPaint::new(source);
    p.scale = 20.0;
    patterned(&mut doc, target, p);
    let res = Resolved::rebuild(&doc);
    let vp = Viewport {
        view: Rect::new(0.0, 0.0, 400.0, 400.0),
        pixel_size: (40, 40),
    };
    let mut ov = mastik_render::RenderOverrides::default();
    ov.set_level_of_detail(true);
    let (px, w, _) = VelloCpuRenderer::new().render_subtrees_with(
        &doc,
        &res,
        &vp,
        &ImageStore::new(),
        &[doc.first_page()],
        &ov,
    );
    let i = (20 * w as usize + 20) * 4;
    let p = [px[i], px[i + 1], px[i + 2], px[i + 3]];
    assert!(is_blue(p), "a tile at a tenth: {p:?}");
}

/// Counts the fills a walk draws.
#[derive(Default)]
struct Counting {
    fills: usize,
}

impl mastik_render::scene::ScenePainter for Counting {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        _transform: Affine,
        _path: &mastik_core::kurbo::BezPath,
        _brush: &Brush,
        _framing: Option<mastik_core::Framing>,
        _rule: mastik_render::scene::ClipRule,
    ) {
        self.fills += 1;
    }
    fn stroke_path(
        &mut self,
        _transform: Affine,
        _path: &mastik_core::kurbo::BezPath,
        _stroke: &mastik_render::scene::StrokePaint<'_>,
    ) {
    }
    fn draw_text(&mut self, _transform: Affine, _run: &mastik_render::scene::TextRun<'_>) {}
    fn push_layer(
        &mut self,
        _transform: Affine,
        _clip: Option<&mastik_core::kurbo::BezPath>,
        _rule: mastik_render::scene::ClipRule,
        _opacity: f32,
    ) {
    }
    fn push_mask_layer(&mut self) {}
    fn pop_layer(&mut self) {}
}

/// A pattern inside a pattern is bounded by the tiles the two make together,
/// so a thousand tiles of a source that tiles 900 dots of its own draw the
/// cards' masks and none of the dots, not a million.
/// flip: `Tiles::draw` without the nested budget → fails at "bounded".
#[test]
fn nested_patterns_are_bounded_together() {
    let (mut doc, target, dot) = sized(true, (1000.0, 1000.0), (1.0, 1.0));
    let mut ids = IdSource::new(4);
    let card = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: card,
            parent: doc.first_page(),
            index: 2,
            kind: rect((30.0, 30.0)),
            transform: Some(Affine::translate((800.0, 800.0))),
            name: None,
        },
        Operation::SetVisible {
            id: card,
            visible: false,
        },
    ]))
    .expect("the card");
    // The card tiles 900 dots; the target tiles about 1,100 cards.
    patterned(&mut doc, card, PatternPaint::new(dot));
    patterned(&mut doc, target, PatternPaint::new(card));
    let res = Resolved::rebuild(&doc);
    let vp = Viewport {
        view: Rect::new(0.0, 0.0, 1000.0, 1000.0),
        pixel_size: (1000, 1000),
    };
    let mut count = Counting::default();
    let ov = mastik_render::RenderOverrides::default();
    mastik_render::scene::build(&doc, &res, &vp, &ov, doc.first_page(), &mut count);
    let cap = mastik_core::pattern::MAX_TILES;
    assert!(count.fills > 900, "the cards draw: {}", count.fills);
    assert!(count.fills <= cap, "bounded: {} fills", count.fills);
}

/// A nested fill is cut by its own count, not by what the build drew before
/// it or what the view shows: two copies of a card whose dots fit the cap
/// alone but not twice draw alike, and a view of one copy draws it as the
/// whole frame does. Two copies of a smaller card both draw their dots.
///
/// flip: `Tiles::draw` counting a fill's tiles over its cover cut to the view
/// → fails at "a view of one copy alike"; mapping a tile's view back without
/// `Walk::tile` → fails at "both dotted" (the nested fill culled away).
#[test]
fn every_copy_of_a_nested_fill_draws_alike() {
    // A frame `2w` × 40 tiled by a hidden `w` × 40 card, itself tiled by a
    // hidden 1 × 1 blue dot: `w` × 40 dots a card.
    let render_at = |w: f64, view: Rect| {
        let (mut doc, frame, dot) = sized(true, (2.0 * w, 40.0), (1.0, 1.0));
        let card = IdSource::new(4).mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: card,
                parent: doc.first_page(),
                index: 2,
                kind: rect((w, 40.0)),
                transform: Some(Affine::translate((800.0, 800.0))),
                name: None,
            },
            Operation::SetVisible {
                id: card,
                visible: false,
            },
        ]))
        .expect("the card");
        patterned(&mut doc, card, PatternPaint::new(dot));
        patterned(&mut doc, frame, PatternPaint::new(card));
        let res = Resolved::rebuild(&doc);
        let vp = Viewport {
            view,
            pixel_size: (view.width() as u32, view.height() as u32),
        };
        let px = VelloCpuRenderer::new()
            .render_to_rgba(&doc, &res, &vp, &ImageStore::new(), doc.first_page())
            .0;
        let width = view.width() as usize;
        move |x: f64, y: usize| {
            let i = (y * width + (x - view.x0) as usize) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        }
    };
    // 2,560 dots a card: under the cap alone, past it for two.
    let whole = render_at(64.0, Rect::new(0.0, 0.0, 128.0, 40.0));
    assert_eq!(whole(10.0, 20), whole(100.0, 20), "both copies alike");
    let right = render_at(64.0, Rect::new(64.0, 0.0, 128.0, 40.0));
    assert_eq!(
        right(100.0, 20),
        whole(100.0, 20),
        "a view of one copy alike"
    );
    // 1,600 dots a card, 3,200 for both: under the cap, so both are dotted.
    let small = render_at(40.0, Rect::new(0.0, 0.0, 80.0, 40.0));
    assert!(
        is_blue(small(10.0, 20)) && is_blue(small(60.0, 20)),
        "both dotted"
    );
}
