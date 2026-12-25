//! The SVG and PDF writers, drawn by renderers that share nothing with ours.
//! Each layer of the every-kind fixture is drawn three ways: by the CPU backend;
//! by `resvg` from the SVG writer's file; and by `resvg` from the PDF writer's
//! file as `hayro-svg` reads it back. A layer must match our render within the
//! tolerance, or its export must say it is approximated: a layer that draws
//! differently without saying so fails.
//!
//! Text goes out as outlines here: live text is shaped again by whoever reads
//! the file, so its placement along a line is the reader's by design.

use crate::corpus::{Difference, visible};
use crate::report::{Pair, Report};
use mastik_core::kurbo::Rect;
use mastik_core::{Document, ExportText, NodeId, Resolved};
use mastik_export::png::{RasterOpts, raster_region};

/// One layer's three renders, straight RGBA8 of one size.
struct Renders {
    width: usize,
    ours: Vec<u8>,
    svg: Vec<u8>,
    pdf: Option<Vec<u8>>,
    svg_notes: Vec<String>,
    pdf_notes: Vec<String>,
}

/// `id`'s extent, rounded out to whole units with a unit's margin, so each
/// renderer frames the same pixels.
fn view_of(res: &Resolved, id: NodeId) -> Option<Rect> {
    let r = mastik_export::extent(res, &[id])?;
    (r.width() >= 1.0 && r.height() >= 1.0).then(|| r.expand().inflate(1.0, 1.0))
}

fn renders(doc: &Document, res: &Resolved, id: NodeId, view: Rect) -> Renders {
    let opts = RasterOpts {
        scale: 1.0,
        background: None,
        trim: false,
        pad_square: false,
    };
    let ours = raster_region(doc, res, &[id], view, &opts);
    let (w, h) = (ours.width, ours.height);
    let svg = mastik_export::svg::svg_region(doc, res, &[id], view, ExportText::Outlines);
    let pdf = mastik_export::pdf::pdf_region(doc, res, &[id], view, ExportText::Outlines)
        .expect("the converter takes our SVG");
    let pdf_svg = pdf_page_svg(&pdf.pdf);
    Renders {
        width: w as usize,
        ours: ours.rgba,
        svg: drawn(&svg.svg, w, h),
        pdf: pdf_svg.map(|s| drawn(&s, w, h)),
        svg_notes: svg.approximated,
        pdf_notes: pdf.approximated,
    }
}

/// The PDF's one page as `hayro-svg` draws it, before any of the importer's
/// clean-ups: the reading the importer starts from.
fn pdf_page_svg(pdf: &[u8]) -> Option<String> {
    use hayro_svg::hayro_syntax::Pdf;
    let pdf = Pdf::new(std::sync::Arc::new(pdf.to_vec())).ok()?;
    let page = pdf.pages().first()?;
    Some(hayro_svg::convert(
        page,
        &hayro_svg::RenderCache::new(),
        &hayro_svg::hayro_interpret::InterpreterSettings::default(),
        &hayro_svg::SvgRenderSettings::default(),
    ))
}

/// `svg` drawn by `resvg` at `w` × `h`, straight RGBA8.
fn drawn(svg: &str, w: u32, h: u32) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())
        .unwrap_or_else(|e| panic!("resvg reads the file: {e}"));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).expect("a raster");
    let size = tree.size();
    let fit =
        resvg::tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(&tree, fit, &mut pixmap.as_mut());
    pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

/// Every layer of the every-kind fixture, and each layer's name.
fn layers(doc: &Document) -> Vec<(NodeId, String)> {
    mastik_core::build::subtree_nodes(doc, &[doc.first_page()])
        .into_iter()
        .filter(|&id| id != doc.first_page())
        .filter_map(|id| doc.get(id).map(|n| (id, n.name().to_owned())))
        .collect()
}

/// Rects filled by ramps whose stops change colour and opacity together, which SVG
/// mixes apart and the canvas premultiplied: fading out, fading in part, and
/// transparent in the middle, one of them radial.
fn ramp_document() -> (Document, Resolved) {
    use mastik_core::peniko::{Color, Gradient};
    use mastik_core::{Brush, Fill, IdSource, NodeKind, Operation, Transaction};
    let mut ids = IdSource::new(0xFADE);
    let mut doc = Document::new(ids.mint());
    let page = doc.first_page();
    let at = |r, g, b, a| Color::from_rgba8(r, g, b, a);
    let across = || Gradient::new_linear((0.0, 0.0), (80.0, 0.0));
    let ramps = [
        (
            "Fades out",
            across().with_stops([at(255, 0, 0, 255), at(0, 0, 255, 0)]),
        ),
        (
            "Fades in part",
            across().with_stops([at(255, 0, 0, 255), at(0, 255, 0, 60)]),
        ),
        (
            "Clear in the middle",
            Gradient::new_radial((40.0, 30.0), 40.0).with_stops([
                at(255, 0, 0, 255),
                at(0, 0, 0, 0),
                at(0, 0, 255, 255),
            ]),
        ),
    ];
    let mut ops = Vec::new();
    for (index, (name, ramp)) in ramps.into_iter().enumerate() {
        let id = ids.mint();
        ops.push(Operation::CreateNode {
            id,
            parent: page,
            index,
            kind: NodeKind::Rect {
                size: (80.0, 60.0).into(),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some(name.to_owned()),
        });
        ops.push(Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([Fill {
                brush: Brush::Gradient(ramp.into()).into(),
                visible: true,
            }]),
        });
    }
    doc.apply(&Transaction(ops)).expect("the ramps apply");
    let res = Resolved::rebuild(&doc);
    (doc, res)
}

/// Every layer of the every-kind fixture and of [`ramp_document`] draws in `resvg`
/// from our SVG, and from our PDF as `hayro-svg` reads it, as the CPU backend draws
/// it, unless the export reports it approximated. A layer with any note is excused
/// whole, so a fault in a noted layer's other features goes unseen here.
/// flip: the SVG writer's ellipse with `rx` and `ry` swapped → fails at "drawn
/// differently without a note", the ellipse's SVG and PDF.
/// flip: `ramp_of` without `straight_stops` → fails there at all three ramps.
#[test]
fn every_layer_draws_alike_or_says_it_does_not() {
    let documents = [crate::goldens::golden_document(), ramp_document()];
    let mut report = Report::new("independent-render");
    let mut silent = Vec::new();
    let mut checked = 0;
    let all = documents
        .iter()
        .flat_map(|(doc, res)| layers(doc).into_iter().map(move |l| (doc, res, l)));
    for (doc, res, (id, name)) in all {
        let Some(view) = view_of(res, id) else {
            continue;
        };
        let r = renders(doc, res, id, view);
        assert_eq!(
            r.ours.len(),
            r.svg.len(),
            "{name}: one frame for every renderer"
        );
        let differs = |d: Difference| {
            let [visible, faint] = [d.visible, d.faint].map(|s| s * 100.0);
            format!("differs on {visible:.1}% of pixels, {faint:.1}% faintly")
        };
        let svg = Difference::between(&r.ours, &r.svg, r.width);
        if !svg.passes() && r.svg_notes.is_empty() {
            let why = format!("SVG {}", differs(svg));
            let pair = Pair::of(&r.ours, &r.svg, r.width);
            report.add(&name, &why, &pair, visible);
            silent.push(format!("{name}: {why}"));
        }
        match &r.pdf {
            Some(pdf) => {
                let pdf_differs = Difference::between(&r.ours, pdf, r.width);
                if !pdf_differs.passes() && r.pdf_notes.is_empty() {
                    let why = format!("PDF {}", differs(pdf_differs));
                    let pair = Pair::of(&r.ours, pdf, r.width);
                    report.add(&name, &why, &pair, visible);
                    silent.push(format!("{name}: {why}"));
                }
            }
            None => silent.push(format!("{name}: hayro cannot read the PDF")),
        }
        checked += 1;
    }
    assert!(checked > 20, "the fixture's layers were reached: {checked}");
    let pictures = report.finish();
    assert!(
        silent.is_empty(),
        "drawn differently without a note:\n{}{pictures}",
        silent.join("\n")
    );
}
