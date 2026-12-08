//! Shared fixture for export tests: a document exercising most node kinds and
//! both fill and stroke, plus its resolved layer.
//!
//! **Not every kind**: `Polygon`, `Star` and `Boolean` are missing. The complete
//! one is `goldens::golden_document`, which is checked against `NodeKind` by an
//! exhaustive `match` so it cannot fall behind the model. This fixture stays as it
//! is on purpose: two dozen substring assertions are written against its exact
//! shape, and a golden's fixture wants to be free to grow where a shared one does
//! not.

use mastik_core::Brush;
use mastik_core::kurbo::{Affine, BezPath, Point, RoundedRectRadii, Size};
use mastik_core::peniko::Color;
use mastik_core::{
    Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Stroke, StrokeAlign,
    TextSizing, TextStyle, Transaction, item::keyed_by_position,
};

pub struct Fixture {
    pub doc: Document,
    pub res: Resolved,
    pub artboard: NodeId,
    pub rect: NodeId,
    pub text: NodeId,
}

pub fn fixture() -> Fixture {
    let mut ids = IdSource::new(0x5A5A);
    let root = ids.mint();
    let mut doc = Document::new(root);

    let artboard = ids.mint();
    let rect = ids.mint();
    let ellipse = ids.mint();
    let line = ids.mint();
    let group = ids.mint();
    let nested = ids.mint();
    let path = ids.mint();
    let text = ids.mint();

    let mut p = BezPath::new();
    p.move_to(Point::new(0.0, 0.0));
    p.line_to(Point::new(20.0, 30.0));
    p.line_to(Point::new(0.0, 30.0));
    p.close_path();

    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: artboard,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 300.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0, 10.0))),
            name: Some("Board".into()),
        },
        Operation::SetFills {
            id: artboard,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(245, 245, 245, 255)).into(),
                visible: true,
            }]),
        },
        Operation::CreateNode {
            id: rect,
            parent: artboard,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(80.0, 40.0),
                corner_radii: RoundedRectRadii::from_single_radius(6.0),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0, 20.0))),
            name: None,
        },
        Operation::CreateNode {
            id: ellipse,
            parent: artboard,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(50.0, 50.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: Some(Affine::translate((120.0, 20.0))),
            name: None,
        },
        Operation::CreateNode {
            id: line,
            parent: artboard,
            index: 2,
            kind: NodeKind::Line {
                end: Point::new(60.0, 0.0),
            },
            transform: Some(Affine::translate((20.0, 90.0))),
            name: None,
        },
        Operation::CreateNode {
            id: group,
            parent: artboard,
            index: 3,
            kind: NodeKind::Group,
            transform: Some(Affine::translate((200.0, 100.0))),
            name: None,
        },
        Operation::CreateNode {
            id: nested,
            parent: group,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(30.0, 30.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: path,
            parent: artboard,
            index: 4,
            kind: NodeKind::Path {
                path: p,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: Some(Affine::translate((120.0, 120.0))),
            name: None,
        },
        Operation::CreateNode {
            id: text,
            parent: artboard,
            index: 5,
            kind: NodeKind::Text {
                content: "Hi <there>".into(),
                style: Box::new(TextStyle {
                    font_family: "Inter".into(),
                    font_size: 16.0,
                    weight: 500,
                    italic: false,
                    line_height: Some(mastik_core::Length::Em(1.2)),
                    ..Default::default()
                }),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate((20.0, 200.0))),
            name: None,
        },
    ]))
    .expect("build fixture");

    // Give the rect a solid fill and a stroke.
    doc.apply(&Transaction(vec![
        Operation::SetFills {
            id: rect,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(60, 120, 220, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetStrokes {
            id: rect,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::BLACK).into(),
                width: 2.0,
                width_var: None,
                join: mastik_core::kurbo::Join::Round,
                cap: mastik_core::kurbo::Cap::Round,
                dashes: vec![],
                dash_offset: 0.0,
                sides: Default::default(),
                miter_limit: 4.0,
                dash_fit: false,
                align: StrokeAlign::Center,
                visible: true,
                ..Default::default()
            }]),
        },
    ]))
    .expect("paint rect");

    let res = Resolved::rebuild(&doc);
    Fixture {
        doc,
        res,
        artboard,
        rect,
        text,
    }
}

/// `fixture` with the rect's stroke aligned to one side and widened to 3, so
/// the doubled width the aligned construction emits (6) is unambiguous.
pub fn fixture_with_stroke_align(align: StrokeAlign) -> Fixture {
    let mut f = fixture();
    f.doc
        .apply(&Transaction(vec![Operation::SetStrokes {
            id: f.rect,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::BLACK).into(),
                width: 3.0,
                width_var: None,
                join: mastik_core::kurbo::Join::Round,
                cap: mastik_core::kurbo::Cap::Round,
                dashes: vec![],
                dash_offset: 0.0,
                sides: Default::default(),
                miter_limit: 4.0,
                dash_fit: false,
                align,
                visible: true,
                ..Default::default()
            }]),
        }]))
        .expect("align stroke");
    f.res = Resolved::rebuild(&f.doc);
    f
}

std::thread_local! {
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with this thread's panics kept off the panic hook, as a panic the
/// code under test catches would otherwise print. The hook is process-wide and
/// the tests run as threads of one binary, so it is installed once, wrapping the
/// default, and stays silent only for the thread inside `quietly`.
pub fn quietly<T>(f: impl FnOnce() -> T) -> T {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET.with(std::cell::Cell::get) {
                default(info);
            }
        }));
    });
    QUIET.with(|q| q.set(true));
    let out = f();
    QUIET.with(|q| q.set(false));
    out
}
