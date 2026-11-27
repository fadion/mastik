//! Pattern fills in SVG and PDF: a `<pattern>` holding the source's own
//! drawing, read back by resvg as the canvas draws it.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size, Vec2};
use mastik_core::pattern::{PatternLayout, PatternPaint};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    keyed_by_position,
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

/// The PDF, drawn from the same SVG, is written without error.
#[test]
fn a_pattern_reaches_the_pdf() {
    let (doc, res, target) = doc(|_| {});
    let pdf = mastik_export::pdf::pdf_of(&doc, &res, &[target], mastik_core::ExportText::default())
        .expect("a PDF");
    assert!(pdf.pdf.starts_with(b"%PDF"));
    assert!(pdf.approximated.is_empty(), "{:?}", pdf.approximated);
}
