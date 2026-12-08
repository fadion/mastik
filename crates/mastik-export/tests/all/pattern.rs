//! Pattern fills in SVG and PDF: a `<pattern>` holding the source's own
//! drawing, read back by resvg as the canvas draws it.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size, Vec2};
use mastik_core::pattern::{PatternLayout, PatternPaint};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    item::keyed_by_position,
};

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

/// A 100 × 60 rect at the origin filled with `p` of a hidden 10 × 10 blue
/// square far off at (500, 500).
fn doc(edit: impl FnOnce(&mut PatternPaint)) -> (Document, Resolved, NodeId) {
    doc_with(edit, |_| Vec::new())
}

/// [`doc`], with `more` naming further operations on the source.
fn doc_with(
    edit: impl FnOnce(&mut PatternPaint),
    more: impl FnOnce(NodeId) -> Vec<Operation>,
) -> (Document, Resolved, NodeId) {
    let mut ids = IdSource::new(5);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let (target, source) = (ids.mint(), ids.mint());
    let mut p = PatternPaint::new(source);
    edit(&mut p);
    let fill = |b: Brush| {
        keyed_by_position([Fill {
            brush: b.into(),
            visible: true,
        }])
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: target,
            parent: page,
            index: 0,
            kind: rect(100.0, 60.0),
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: source,
            parent: page,
            index: 1,
            kind: rect(10.0, 10.0),
            transform: Some(Affine::translate((500.0, 500.0))),
            name: None,
        },
        Operation::SetFills {
            id: source,
            fills: fill(Brush::Solid(Color::from_rgba8(20, 60, 230, 255))),
        },
        Operation::SetVisible {
            id: source,
            visible: false,
        },
        Operation::SetFills {
            id: target,
            fills: fill(Brush::Pattern(p)),
        },
    ]))
    .expect("the fixture builds");
    doc.apply(&Transaction(more(source)))
        .expect("the source's edits apply");
    let res = Resolved::rebuild(&doc);
    (doc, res, target)
}

/// The target alone as SVG, drawn by resvg: its alpha at a point.
fn alpha_in_svg(doc: &Document, res: &Resolved, target: NodeId) -> impl Fn(usize, usize) -> u8 {
    let svg = mastik_export::svg::svg_of(doc, res, &[target]);
    assert!(svg.contains("<pattern id=\"pat-"), "{svg}");
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default())
        .expect("the writer's SVG parses");
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height()).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let w = size.width() as usize;
    let data = pixmap.data().to_vec();
    move |x, y| data[(y * w + x) * 4 + 3]
}

/// A grid with a gap draws the hidden source in each tile and nothing between.
/// flip: `emit_node` skipping a hidden source in a pattern's body → fails at "the first tile".
#[test]
fn a_grid_pattern_is_written_as_a_pattern_of_the_source() {
    let (doc, res, target) = doc(|p| p.gap = Vec2::new(10.0, 0.0));
    let alpha = alpha_in_svg(&doc, &res, target);
    assert!(alpha(5, 5) > 240, "the first tile");
    assert_eq!(alpha(15, 5), 0, "the gap");
    assert!(alpha(25, 5) > 240, "the second tile");
}

/// Offset rows write a tile two rows tall whose second row is slid and wraps.
#[test]
fn offset_rows_slide_in_svg_too() {
    let (doc, res, target) = doc(|p| {
        p.gap = Vec2::new(10.0, 0.0);
        p.layout = PatternLayout::OffsetRows { offset: 0.5 };
    });
    let alpha = alpha_in_svg(&doc, &res, target);
    assert!(alpha(5, 5) > 240, "row one at the origin");
    assert_eq!(alpha(5, 15), 0, "row two slid off the origin");
    assert!(alpha(15, 15) > 240, "row two half a step across");
    assert!(alpha(95, 35) > 240, "row four wraps its slid tile round");
}

/// A tile is drawn whole: the next tile's shadow, cast 15 to the left, reaches
/// back into this one's cell and is drawn there; nothing is reported approximate.
/// flip: `fill_patterns` laying only the tile at the cell's origin → fails at
/// "the next tile's shadow"; not collecting the source's defs per tile (its
/// filter region left where the source sits on its page) → fails at "the tile".
#[test]
fn a_neighbours_ink_is_drawn_in_the_tile() {
    let (doc, res, target) = doc_with(
        |p| p.gap = Vec2::new(10.0, 10.0),
        |source| {
            let shadow = mastik_core::Shadow {
                offset: Vec2::new(-15.0, 0.0),
                blur: 0.0,
                spread: 0.0,
                color: Color::from_rgba8(0, 0, 0, 255),
                blend: mastik_core::BlendMode::Normal,
            };
            vec![Operation::SetEffects {
                id: source,
                effects: keyed_by_position([mastik_core::Effect::new(
                    mastik_core::EffectKind::DropShadow(shadow),
                )]),
            }]
        },
    );
    let alpha = alpha_in_svg(&doc, &res, target);
    assert!(alpha(5, 5) > 240, "the tile");
    assert!(alpha(12, 5) > 240, "the next tile's shadow");
    assert_eq!(alpha(17, 5), 0, "the gap past the shadow");
    assert_eq!(alpha(12, 15), 0, "the gap below");
    let out = mastik_export::svg::svg_of_reported(&doc, &res, &[target]);
    assert!(out.approximated.is_empty(), "{:?}", out.approximated);
}

/// The PDF, drawn from the same SVG, is written without error.
#[test]
fn a_pattern_reaches_the_pdf() {
    let (doc, res, target) = doc(|_| {});
    let pdf = mastik_export::pdf::pdf_of(&doc, &res, &[target], mastik_core::ExportText::default())
        .expect("a PDF");
    assert!(pdf.pdf.starts_with(b"%PDF"));
    assert!(pdf.approximated.is_empty(), "{:?}", pdf.approximated);
}

/// The one PNG a Penpot or Sketch zip holds, decoded: its width and a pixel's
/// alpha at a point. `names` is how the writer's fill names a picture, which
/// some JSON entry must hold.
fn the_picture(zip_bytes: &[u8], names: &str) -> (u32, impl Fn(u32, u32) -> u8) {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes.to_vec())).expect("a zip");
    let (mut pngs, mut named) = (Vec::new(), false);
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut v = Vec::new();
        f.read_to_end(&mut v).unwrap();
        if f.name().ends_with(".png") {
            pngs.push(v);
        } else if f.name().ends_with(".json") {
            named |= String::from_utf8_lossy(&v).contains(names);
        }
    }
    assert_eq!(pngs.len(), 1, "one picture");
    assert!(named, "the fill names its picture");
    let img = image::load_from_memory(&pngs[0]).expect("a PNG").to_rgba8();
    (img.width(), move |x, y| img.get_pixel(x, y)[3])
}

/// Penpot and Sketch write a pattern fill as the picture of its tiles over the
/// layer, at twice its size, and report it.
/// flip: Penpot's `colour` dropping the pattern's fill after writing its
/// picture → fails at "the fill names its picture".
#[test]
fn penpot_and_sketch_write_a_pattern_as_its_picture() {
    let (doc, res, _) = doc(|p| p.gap = Vec2::new(10.0, 0.0));
    let penpot = mastik_export::penpot::export(&doc, &res, "Pattern").unwrap();
    let sketch = mastik_export::sketch::export(&doc, &res, "Pattern").unwrap();
    for (name, bytes, report, names) in [
        ("Penpot", penpot.bytes, penpot.approximated, "\"fillImage\""),
        ("Sketch", sketch.bytes, sketch.approximated, "MSImageData"),
    ] {
        assert!(
            report.iter().any(|s| s == "Pattern fills, as pictures"),
            "{name}: {report:?}"
        );
        let (w, alpha) = the_picture(&bytes, names);
        assert_eq!(w, 200, "{name}: twice the layer's width");
        assert!(alpha(10, 10) > 240, "{name}: the first tile");
        assert_eq!(alpha(30, 10), 0, "{name}: the gap");
        assert!(alpha(50, 10) > 240, "{name}: the second tile");
    }
}

/// An export of a layer tiling a frame strips that frame's fill when its
/// exports leave it out, though the frame is not among the exported roots.
/// flip: `strip_fills` not following `pattern::sources_of` → fails at "the
/// source's fill".
#[test]
fn an_export_strips_the_fill_of_a_frame_it_tiles() {
    let (mut doc, _, target) = doc(|_| {});
    let mut ids = IdSource::new(6);
    let frame = ids.mint();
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
            transform: None,
            name: None,
        },
        Operation::SetFills {
            id: frame,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::WHITE).into(),
                visible: true,
            }]),
        },
        Operation::SetFillHiddenInExport {
            id: frame,
            hidden: true,
        },
        Operation::SetFills {
            id: target,
            fills: keyed_by_position([Fill {
                brush: Brush::Pattern(PatternPaint::new(frame)).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("the frame");
    let ops = mastik_export::plan::strip_fills(&doc, &[target]);
    assert!(
        ops.iter().any(
            |op| matches!(op, Operation::SetFills { id, fills } if *id == frame && fills.is_empty())
        ),
        "the source's fill: {ops:?}"
    );
}

/// `svg` drawn by resvg: each pixel's RGBA at a point.
fn drawn(svg: &str) -> impl Fn(usize, usize) -> [u8; 4] {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())
        .expect("the writer's SVG parses");
    let size = tree.size().to_int_size();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height()).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let w = size.width() as usize;
    let data = pixmap.data().to_vec();
    move |x, y| {
        let i = (y * w + x) * 4;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    }
}

/// A pattern's opacity fades every tile, as a gradient's does.
/// flip: `paint_attr`'s pattern arm without its opacity → fails at "half".
#[test]
fn a_patterns_opacity_fades_its_tiles() {
    let (doc, res, target) = doc(|p| {
        p.gap = Vec2::new(10.0, 0.0);
        p.opacity = 0.5;
    });
    let alpha = alpha_in_svg(&doc, &res, target);
    let a = alpha(5, 5);
    assert!((118..=138).contains(&a), "half: {a}");
    assert_eq!(alpha(15, 5), 0, "the gap");
}

/// A scaled pattern from an origin off the corner lays tiles twice the
/// source's size, starting there and stepping by the scaled tile and gap.
#[test]
fn a_scaled_pattern_starts_at_its_origin() {
    let (doc, res, target) = doc(|p| {
        p.gap = Vec2::new(10.0, 0.0);
        p.scale = 2.0;
        p.origin = mastik_core::kurbo::Point::new(5.0, 5.0);
    });
    let alpha = alpha_in_svg(&doc, &res, target);
    assert_eq!(alpha(2, 10), 0, "the gap before the origin");
    assert!(alpha(7, 10) > 240, "the first tile from the origin");
    assert!(alpha(23, 10) > 240, "twice the source's width");
    assert_eq!(alpha(30, 10), 0, "the gap after it");
    assert!(alpha(37, 10) > 240, "the next tile, a scaled step on");
}

/// The fixture's pattern paint, read back off its target.
fn the_pattern(doc: &Document, target: NodeId) -> PatternPaint {
    match doc.get(target).unwrap().paint().fills[0].brush.literal() {
        Some(Brush::Pattern(p)) => p.clone(),
        _ => panic!("the fixture's pattern"),
    }
}

/// A pattern on a stroke tiles the stroke's ink only.
#[test]
fn a_pattern_on_a_stroke_tiles_its_ink() {
    let (mut doc, _, target) = doc(|_| {});
    let p = the_pattern(&doc, target);
    doc.apply(&Transaction(vec![
        Operation::SetFills {
            id: target,
            fills: keyed_by_position([]),
        },
        Operation::SetStrokes {
            id: target,
            strokes: keyed_by_position([mastik_core::Stroke {
                brush: Brush::Pattern(p).into(),
                width: 8.0,
                align: mastik_core::StrokeAlign::Inside,
                ..mastik_core::Stroke::default()
            }]),
        },
    ]))
    .expect("the stroke");
    let res = Resolved::rebuild(&doc);
    let alpha = alpha_in_svg(&doc, &res, target);
    assert!(alpha(2, 30) > 240, "the ring");
    assert_eq!(alpha(50, 30), 0, "inside the ring");
}

/// A pattern whose source is gone writes no pattern and names none.
#[test]
fn a_gone_source_writes_no_pattern() {
    let (mut doc, _, target) = doc(|_| {});
    let p = the_pattern(&doc, target);
    doc.apply(&Transaction(vec![Operation::DeleteNode { id: p.source }]))
        .expect("the source goes");
    let res = Resolved::rebuild(&doc);
    let svg = mastik_export::svg::svg_of(&doc, &res, &[target]);
    assert!(!svg.contains("<pattern id=\"pat-"), "{svg}");
    assert!(!svg.contains("url(#pat-"), "{svg}");
}

/// Two sources tiling each other, under a layer tiling one of them, write no
/// `url(#pat-…)` naming a pattern the file lacks, and stop where the canvas
/// stops: the second source, drawn inside the first's tile, tiles nothing.
/// flip: re-collecting a body with only its own source in `tiling` → fails at
/// "the cycle stops". `fill_patterns` running one round stays green: under its
/// chain no body here reserves a def, so the later rounds are a guard no
/// fixture reaches.
#[test]
fn patterns_tiling_each_other_leave_no_dangling_reference() {
    let (mut doc, _, target) = doc(|_| {});
    let a = the_pattern(&doc, target).source;
    let b = IdSource::new(6).mint();
    let tiling = |source: NodeId| {
        keyed_by_position([Fill {
            brush: Brush::Pattern(PatternPaint::new(source)).into(),
            visible: true,
        }])
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: b,
            parent: doc.first_page(),
            index: 2,
            kind: rect(4.0, 4.0),
            transform: Some(Affine::translate((300.0, 300.0))),
            name: None,
        },
        Operation::SetFills {
            id: b,
            fills: tiling(a),
        },
        Operation::SetFills {
            id: a,
            fills: tiling(b),
        },
    ]))
    .expect("the cycle builds");
    let res = Resolved::rebuild(&doc);
    let svg = mastik_export::svg::svg_of(&doc, &res, &[target]);
    let named: Vec<&str> = svg
        .split("url(#")
        .skip(1)
        .filter_map(|s| s.split(')').next())
        .filter(|id| id.starts_with("pat-"))
        .collect();
    assert!(!named.is_empty(), "the fixture tiles: {svg}");
    let b_pattern = format!("pat-{}", b.to_wire().replace(':', "_"));
    assert!(!svg.contains(&b_pattern), "the cycle stops: {svg}");
    for id in named {
        assert!(
            svg.contains(&format!("<pattern id=\"{id}\"")),
            "every pattern named is written: {id} in {svg}"
        );
    }
}

/// A source with a shadow, drawn beside a layer tiling it inside a frame off
/// the origin, keeps its own filter's region where it is drawn.
/// flip: `collect_defs` writing the source's filter while collecting it for
/// the layer tiling it → fails at "the source in its place".
#[test]
fn a_source_beside_its_tiler_keeps_its_effect() {
    let mut ids = IdSource::new(7);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let (frame, tiler, source) = (ids.mint(), ids.mint(), ids.mint());
    let fill = |b: Brush| {
        keyed_by_position([Fill {
            brush: b.into(),
            visible: true,
        }])
    };
    let shadow = mastik_core::Shadow {
        offset: Vec2::new(4.0, 0.0),
        blur: 0.0,
        spread: 0.0,
        color: Color::from_rgba8(0, 0, 0, 255),
        blend: mastik_core::BlendMode::Normal,
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 50.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((400.0, 200.0))),
            name: None,
        },
        Operation::CreateNode {
            id: tiler,
            parent: frame,
            index: 0,
            kind: rect(20.0, 20.0),
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: source,
            parent: frame,
            index: 1,
            kind: rect(10.0, 10.0),
            transform: Some(Affine::translate((60.0, 10.0))),
            name: None,
        },
        Operation::SetFills {
            id: source,
            fills: fill(Brush::Solid(Color::from_rgba8(20, 60, 230, 255))),
        },
        Operation::SetEffects {
            id: source,
            effects: keyed_by_position([mastik_core::Effect::new(
                mastik_core::EffectKind::DropShadow(shadow),
            )]),
        },
        Operation::SetFills {
            id: tiler,
            fills: fill(Brush::Pattern(PatternPaint::new(source))),
        },
    ]))
    .expect("the fixture builds");
    let res = Resolved::rebuild(&doc);
    let view = mastik_core::kurbo::Rect::new(400.0, 200.0, 500.0, 250.0);
    let out =
        mastik_export::svg::svg_region(&doc, &res, &[frame], view, mastik_core::ExportText::Live);
    let at = drawn(&out.svg);
    let [_, _, b, a] = at(65, 15);
    assert!(
        a > 240 && b > 200,
        "the source in its place: {:?}",
        at(65, 15)
    );
    assert!(at(72, 15)[3] > 240, "its shadow beside it");
    assert!(at(5, 5)[3] > 240, "the tiler's tile");
}

/// A mesh on a stroke pads past the shape's box as the canvas does: the
/// stroke's outer half on the left is the left edge's colour, not the right's.
/// flip: `collect_defs`'s mesh arm framing the box without the stroke's pad →
/// fails at "red past the left edge".
#[test]
fn a_mesh_stroke_pads_past_the_box() {
    use mastik_core::mesh::MeshGradient;
    let mut ids = IdSource::new(8);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let shape = ids.mint();
    let mut mesh = MeshGradient::grid(2, 2, |u, _| match u > 0.5 {
        false => Color::from_rgb8(255, 0, 0),
        true => Color::from_rgb8(0, 0, 255),
    });
    mesh.smooth = false;
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: shape,
            parent: page,
            index: 0,
            kind: rect(100.0, 100.0),
            transform: Some(Affine::translate((20.0, 20.0))),
            name: None,
        },
        Operation::SetStrokes {
            id: shape,
            strokes: keyed_by_position([mastik_core::Stroke {
                brush: Brush::Mesh(mesh).into(),
                width: 8.0,
                align: mastik_core::StrokeAlign::Outside,
                ..mastik_core::Stroke::default()
            }]),
        },
    ]))
    .expect("the fixture builds");
    let res = Resolved::rebuild(&doc);
    let view = mastik_core::kurbo::Rect::new(0.0, 0.0, 140.0, 140.0);
    let out =
        mastik_export::svg::svg_region(&doc, &res, &[shape], view, mastik_core::ExportText::Live);
    let at = drawn(&out.svg);
    let left = at(16, 70);
    assert!(left[3] > 240, "the stroke is inked: {left:?}");
    assert!(
        left[0] > 150 && left[2] < 100,
        "red past the left edge: {left:?}"
    );
    let right = at(124, 70);
    assert!(
        right[2] > 150 && right[0] < 100,
        "blue past the right: {right:?}"
    );
}
