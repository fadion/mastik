//! The document a new session starts on.

use super::*;
use crate::infra::ids::random_actor;

/// A fresh document: one artboard with a couple of shapes so the canvas is not
/// empty on first launch.
pub(super) fn starter_document() -> (Document, IdSource) {
    let mut ids = IdSource::new(random_actor());
    let root = ids.mint();
    let mut doc = Document::new(root);

    let artboard = ids.mint();
    let rect = ids.mint();
    let ellipse = ids.mint();
    let text = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: artboard,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(800.0, 600.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            // `None`, so it is numbered like any other frame — "Frame 1".
            name: None,
        },
        Operation::CreateNode {
            id: rect,
            parent: artboard,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(200.0, 120.0),
                corner_radii: RoundedRectRadii::from_single_radius(12.0),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((80.0, 80.0))),
            name: None,
        },
        Operation::CreateNode {
            id: ellipse,
            parent: artboard,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(160.0, 160.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: Some(Affine::translate((360.0, 220.0))),
            name: None,
        },
        Operation::CreateNode {
            id: text,
            parent: artboard,
            index: 2,
            kind: NodeKind::Text {
                content: "Mastik".into(),
                style: Box::new(TextStyle {
                    font_family: "Inter".into(),
                    font_size: 72.0,
                    weight: 700,
                    line_height: Some(Length::Em(1.2)),
                    ..Default::default()
                }),
                spans: CharSpans::default(),
                para_spans: ParaSpans::default(),
                paragraph: ParagraphStyle::default(),
                block: BlockStyle::default(),
                sizing: TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((80.0, 420.0))),
            // `None`, so it is numbered like any other text layer — "Text 1".
            name: None,
        },
    ]))
    .expect("seed starter document");

    doc.apply(&Transaction(vec![
        // The frame's white ground is a fill like the two below it. New nodes, so
        // lists built whole (`mastik_core::item::keyed_by_position`).
        Operation::SetFills {
            id: artboard,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(255, 255, 255, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetFills {
            id: rect,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(70, 130, 220, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetFills {
            id: ellipse,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(235, 110, 90, 255)).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("paint starter shapes");

    (doc, ids)
}
