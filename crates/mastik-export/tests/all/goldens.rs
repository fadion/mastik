//! Golden files (§11): one fixture document of every kind, its SVG and its JSON
//! snapshot, plus the charts' pages, a page of SVG-writer details the fixture
//! lacks and a prototype-and-data document's snapshot,
//! compared byte for byte against files checked into `tests/goldens/`; and the
//! fixture's PNG, compared within a tolerance.
//!
//! Other export tests assert on substrings and measurements, which catch a wrong
//! value and miss a changed one; a golden notices the gradient that stopped being
//! emitted or the field that left the snapshot schema.
//!
//! The PNG is not byte-compared because the CPU backend's stroke edges move by a
//! step or two with the SIMD level (so with the architecture) and the `vello_cpu`
//! version; one file serves every architecture.
//!
//! When one fails, the diff is the review. Regenerate with
//! `MASTIK_UPDATE_GOLDENS=1 cargo test -p mastik-export --test all goldens::`, then
//! read what moved before committing it.

use crate::report::{Pair, Report};
use crate::rich;
use std::collections::BTreeSet;
use std::path::PathBuf;

use mastik_core::Brush;
use mastik_core::kurbo::{Affine, BezPath, Cap, Join, Point, RoundedRectRadii, Size};
use mastik_core::peniko::{Color, Gradient};
use mastik_core::{
    BoolOp, Document, Fill, IdSource, NodeKind, Operation, Resolved, Stroke, StrokeAlign,
    TextSizing, TextStyle, Transaction, item::keyed_by_position,
};
use mastik_export::snapshot::snapshot;
use mastik_export::svg::svg;

/// Every `NodeKind` the model has, one name per variant, read off `kind_name`'s
/// arms (`arm_names`) so the arm the compiler forces for a new variant also grows
/// what the fixture must hold. The names are this file's own, not the snapshot's
/// (which writes `boolean-subtract`): the projection is under test.
fn every_kind() -> BTreeSet<&'static str> {
    arm_names("kind_name")
}

/// The names a `*_name` function's `match` gives, read out of this file's own
/// source, since nothing at run time can enumerate a `match`'s arms. It takes every
/// `=> "…"` up to the function's first column-zero `}`; the scanner spells that
/// pattern with a backslash so it cannot read itself.
fn arm_names(function: &str) -> BTreeSet<&'static str> {
    const SRC: &str = include_str!("goldens.rs");
    let start = SRC
        .find(&format!("fn {function}("))
        .unwrap_or_else(|| panic!("`{function}` is in this file"));
    let body = &SRC[start..];
    // `"\n}"` and not `"\n}\n"`: under `core.autocrlf=true` lines end in `\r\n`.
    let end = body
        .find("\n}")
        .expect("and ends at a closing brace in column 0");
    body[..end]
        .split("=> \"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .collect()
}

/// Every `EffectKind` the model has, one name per variant, read off
/// `effect_name`'s arms as `every_kind` is off `kind_name`'s. The effect stack and
/// pivot are `skip_serializing_if`-elided, so the goldens only watch them while
/// the fixture carries them.
fn every_effect() -> BTreeSet<&'static str> {
    arm_names("effect_name")
}

fn effect_name(k: &mastik_core::EffectKind) -> &'static str {
    use mastik_core::EffectKind as E;
    match k {
        E::DropShadow(_) => "drop-shadow",
        E::InnerShadow(_) => "inner-shadow",
        E::LayerBlur { .. } => "layer-blur",
        E::Sharpen { .. } => "sharpen",
        E::Noise(_) => "noise",
        E::Texture(_) => "texture",
        E::BackgroundBlur { .. } => "background-blur",
        E::Glass(_) => "glass",
        E::Filters(_) => "filters",
    }
}

/// Every `Brush` kind, one name per variant, read off `paint_name`'s arms as
/// `every_effect` is off `effect_name`'s.
fn every_paint() -> BTreeSet<&'static str> {
    arm_names("paint_name")
}

fn paint_name(b: &Brush) -> &'static str {
    match b {
        Brush::Solid(_) => "solid",
        Brush::Gradient(_) => "gradient",
        Brush::Image(_) => "image",
        Brush::Pattern(_) => "pattern",
        Brush::Mesh(_) => "mesh",
    }
}

fn kind_name(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Root => "root",
        NodeKind::Artboard { .. } => "artboard",
        NodeKind::Group => "group",
        NodeKind::Rect { .. } => "rect",
        NodeKind::Ellipse { .. } => "ellipse",
        NodeKind::Polygon { .. } => "polygon",
        NodeKind::Star { .. } => "star",
        NodeKind::Line { .. } => "line",
        NodeKind::Spiral { .. } => "spiral",
        NodeKind::Arc { .. } => "arc",
        NodeKind::Path { .. } => "path",
        NodeKind::Boolean { .. } => "boolean",
        NodeKind::Text { .. } => "text",
        NodeKind::Slice { .. } => "slice",
    }
}

/// The document both goldens are taken from: one artboard holding one node of
/// every kind, painted so the writers have something to say about each. It is not
/// `common::fixture()`, whose substring assertions would have to move with it.
/// Everything is fixed — id seed, geometry, colours, and the bundled `Inter` — so
/// the output does not depend on the machine.
pub(crate) fn golden_document() -> (Document, Resolved) {
    let mut ids = IdSource::new(0x601D);
    let root = ids.mint();
    let mut doc = Document::new(root);

    let artboard = ids.mint();
    let rect = ids.mint();
    let ellipse = ids.mint();
    let polygon = ids.mint();
    let star = ids.mint();
    let line = ids.mint();
    let path = ids.mint();
    let group = ids.mint();
    let nested = ids.mint();
    let boolean = ids.mint();
    let operand_a = ids.mint();
    let operand_b = ids.mint();
    let text = ids.mint();

    let mut outline = BezPath::new();
    outline.move_to(Point::new(0.0, 0.0));
    outline.line_to(Point::new(40.0, 12.0));
    outline.line_to(Point::new(24.0, 44.0));
    outline.close_path();

    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: artboard,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 320.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0, 10.0))),
            name: Some("Board".into()),
        },
        Operation::SetFills {
            id: artboard,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(250, 250, 252, 255)).into(),
                visible: true,
            }]),
        },
        Operation::CreateNode {
            id: rect,
            parent: artboard,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(90.0, 50.0),
                corner_radii: RoundedRectRadii::new(8.0, 4.0, 0.0, 12.0),
                corner_smoothing: 0.6,
            },
            transform: Some(Affine::translate((20.0, 20.0))),
            name: Some("Rounded".into()),
        },
        Operation::CreateNode {
            id: ellipse,
            parent: artboard,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(70.0, 45.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: Some(Affine::translate((140.0, 20.0))),
            name: None,
        },
        Operation::CreateNode {
            id: polygon,
            parent: artboard,
            index: 2,
            kind: NodeKind::Polygon {
                size: Size::new(60.0, 60.0),
                sides: 6,
                corner_radius: 6.0,
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((240.0, 20.0))),
            name: None,
        },
        Operation::CreateNode {
            id: star,
            parent: artboard,
            index: 3,
            kind: NodeKind::Star {
                size: Size::new(60.0, 60.0),
                points: 5,
                inner_ratio: 0.382,
                corner_radius: 4.0,
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((310.0, 20.0))),
            name: None,
        },
        Operation::CreateNode {
            id: line,
            parent: artboard,
            index: 4,
            kind: NodeKind::Line {
                end: Point::new(120.0, 30.0),
            },
            transform: Some(Affine::translate((20.0, 100.0))),
            name: None,
        },
        Operation::CreateNode {
            id: path,
            parent: artboard,
            index: 5,
            kind: NodeKind::Path {
                path: outline,
                corner_radii: vec![6.0, 0.0, 3.0],
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: Some(Affine::translate((160.0, 100.0))),
            name: Some("Triangle".into()),
        },
        // A group with a transform and a child, so group opacity has somewhere to
        // be wrong (on a `<g>` it fades the pair together).
        Operation::CreateNode {
            id: group,
            parent: artboard,
            index: 6,
            kind: NodeKind::Group,
            transform: Some(Affine::translate((240.0, 100.0))),
            name: Some("Pair".into()),
        },
        Operation::CreateNode {
            id: nested,
            parent: group,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(40.0, 40.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        // A boolean writes its result, never its operands.
        Operation::CreateNode {
            id: boolean,
            parent: artboard,
            index: 7,
            kind: NodeKind::Boolean {
                op: BoolOp::Subtract,
            },
            transform: Some(Affine::translate((20.0, 170.0))),
            name: Some("Notched".into()),
        },
        Operation::CreateNode {
            id: operand_a,
            parent: boolean,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(80.0, 60.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: operand_b,
            parent: boolean,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(50.0, 50.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: Some(Affine::translate((55.0, 20.0))),
            name: None,
        },
        Operation::CreateNode {
            id: text,
            parent: artboard,
            index: 8,
            kind: NodeKind::Text {
                content: "Golden & <escaped>".into(),
                style: Box::new(TextStyle {
                    font_family: "Inter".into(),
                    font_size: 18.0,
                    weight: 500,
                    italic: false,
                    line_height: Some(mastik_core::Length::Em(1.25)),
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
            transform: Some(Affine::translate((160.0, 250.0))),
            name: None,
        },
    ]))
    .expect("build the golden fixture");

    doc.apply(&Transaction(vec![
        // A solid fill and a dashed, round-joined stroke.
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
                brush: Brush::Solid(Color::from_rgba8(20, 30, 60, 255)).into(),
                width: 2.5,
                width_var: None,
                join: Join::Round,
                cap: Cap::Round,
                dashes: vec![6.0, 3.0],
                dash_offset: 1.0,
                sides: Default::default(),
                miter_limit: 4.0,
                dash_fit: false,
                align: StrokeAlign::Center,
                visible: true,
                ..Default::default()
            }]),
        },
        // A gradient, so the `<defs>` block and the stop list are covered.
        Operation::SetFills {
            id: ellipse,
            fills: keyed_by_position([Fill {
                brush: Brush::Gradient(
                    Gradient::new_linear(Point::new(0.0, 0.0), Point::new(70.0, 45.0))
                        .with_stops([
                            (0.0_f32, Color::from_rgba8(255, 96, 0, 255)),
                            (0.5_f32, Color::from_rgba8(255, 200, 40, 255)),
                            (1.0_f32, Color::from_rgba8(0, 90, 200, 255)),
                        ])
                        .into(),
                )
                .into(),
                visible: true,
            }]),
        },
        Operation::SetFills {
            id: polygon,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(30, 160, 110, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetFills {
            id: star,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(220, 60, 90, 255)).into(),
                visible: true,
            }]),
        },
        // Centred, because `geometry::stroke_align_applies` is false for a `Line`;
        // the outside stroke that exercises `align_clip` is on the polygon below.
        Operation::SetStrokes {
            id: line,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgba8(90, 90, 100, 255)).into(),
                width: 3.0,
                width_var: None,
                join: Join::Miter,
                cap: Cap::Butt,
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
        // An outside stroke on a closed shape: a `<clipPath>` plus a doubled width.
        Operation::SetStrokes {
            id: polygon,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgba8(10, 70, 50, 255)).into(),
                width: 3.0,
                width_var: None,
                join: Join::Miter,
                cap: Cap::Butt,
                dashes: vec![],
                dash_offset: 0.0,
                sides: Default::default(),
                miter_limit: 4.0,
                dash_fit: false,
                align: StrokeAlign::Outside,
                visible: true,
                ..Default::default()
            }]),
        },
        Operation::SetFills {
            id: path,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(140, 100, 220, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetFills {
            id: nested,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(40, 40, 45, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetFills {
            id: operand_a,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(15, 130, 190, 255)).into(),
                visible: true,
            }]),
        },
        // On the boolean itself: an operand's fill is not inherited by the result,
        // and an unpainted boolean draws nothing.
        Operation::SetFills {
            id: boolean,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(15, 130, 190, 255)).into(),
                visible: true,
            }]),
        },
        Operation::SetOpacity {
            id: group,
            opacity: 0.6,
        },
        // Every effect kind on one node, so `effects` reaches the JSON golden
        // and a `<filter>` the SVG one; presence in the output is the point, and
        // one node keeps the diff readable. Every number is a literal so no default
        // can move the golden.
        Operation::SetEffects {
            id: rect,
            effects: keyed_by_position([
                mastik_core::Effect::new(mastik_core::EffectKind::DropShadow(
                    mastik_core::Shadow {
                        offset: mastik_core::kurbo::Vec2::new(3.0, 4.0),
                        blur: 6.0,
                        spread: 1.0,
                        color: Color::from_rgba8(0, 0, 0, 90),
                        blend: mastik_core::BlendMode::Normal,
                    },
                )),
                mastik_core::Effect::new(mastik_core::EffectKind::InnerShadow(
                    mastik_core::Shadow {
                        offset: mastik_core::kurbo::Vec2::new(-2.0, -1.0),
                        blur: 4.0,
                        spread: 0.0,
                        color: Color::from_rgba8(20, 20, 40, 120),
                        blend: mastik_core::BlendMode::Normal,
                    },
                )),
                mastik_core::Effect::new(mastik_core::EffectKind::layer_blur(2.0)),
                mastik_core::Effect::new(mastik_core::EffectKind::Sharpen {
                    amount: 0.6,
                    radius: 1.5,
                }),
                mastik_core::Effect::new(mastik_core::EffectKind::Noise(mastik_core::Noise {
                    density: 0.5,
                    seed: 7,
                    ..mastik_core::Noise::default()
                })),
                mastik_core::Effect::new(mastik_core::EffectKind::Texture(mastik_core::Texture {
                    amount: 1.5,
                    ..mastik_core::Texture::default()
                })),
                mastik_core::Effect::new(mastik_core::EffectKind::background_blur(5.0)),
                mastik_core::Effect::new(mastik_core::EffectKind::Glass(mastik_core::Glass {
                    blur: 6.0,
                    dispersion: 0.2,
                    ..mastik_core::Glass::default()
                })),
                mastik_core::Effect::new(mastik_core::EffectKind::Filters(mastik_core::Filters {
                    brightness: 1.1,
                    contrast: 0.9,
                    saturation: 1.2,
                    hue: 15.0,
                })),
            ]),
        },
        // A pivot on a different node, `Normalized` rather than `Local` because the
        // snapshot derives it against the node's box, which is where it can be wrong.
        Operation::SetPivot {
            id: ellipse,
            pivot: Some(mastik_core::Pivot::Normalized(
                mastik_core::kurbo::Vec2::new(0.25, 0.75),
            )),
        },
    ]))
    .expect("paint the golden fixture");

    // A second page, a draft with a mode of its own, holding a frame: the
    // snapshot's `pages` and each node's `page` are watched past the first.
    let (mode, second, frame) = (ids.mint_mode(), ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: mastik_core::variable::Mode {
                id: mode,
                name: "Dark".into(),
            },
            index: 0,
            cells: vec![],
        },
        Operation::AddPage {
            id: second,
            index: 1,
            name: "Drafts".into(),
            ground: Some(Color::from_rgb8(30, 30, 34)),
            draft: true,
            modes: vec![mode],
            flows: Vec::new(),
            play: Default::default(),
        },
        Operation::CreateNode {
            id: frame,
            parent: second,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(120.0, 80.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Sketch".into()),
        },
    ]))
    .expect("the second page");

    // A slice over part of the board: in the snapshot, absent from the SVG.
    let slice = ids.mint();
    doc.apply(&Transaction(vec![Operation::CreateNode {
        id: slice,
        parent: artboard,
        index: 0,
        kind: NodeKind::Slice {
            size: Size::new(60.0, 40.0),
        },
        transform: Some(Affine::translate((10.0, 10.0))),
        name: Some("Crop".into()),
    }]))
    .expect("the slice");

    // Blend modes, arcs and a rounded clip: a Multiply leaf in a group set to an
    // explicit Normal (not the group's Pass-through default), a ring sector and a
    // wedge, and a clipping frame with corners whose child runs past them.
    let (ring, wedge, card, inside) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
    let (spiral, open_arc) = (ids.mint(), ids.mint());
    let ink = |id| Operation::SetStrokes {
        id,
        strokes: keyed_by_position([Stroke {
            brush: Brush::Solid(Color::from_rgba8(60, 60, 70, 255)).into(),
            width: 2.0,
            ..Default::default()
        }]),
    };
    let solid = |id, rgb: [u8; 3]| Operation::SetFills {
        id,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255)).into(),
            visible: true,
        }]),
    };
    let arc = |start, sweep, ratio| NodeKind::Ellipse {
        size: Size::new(50.0, 50.0),
        arc: mastik_core::EllipseArc {
            start,
            sweep,
            ratio,
        },
    };
    doc.apply(&Transaction(vec![
        Operation::SetBlend {
            id: group,
            blend: mastik_core::BlendMode::Normal,
        },
        Operation::SetBlend {
            id: nested,
            blend: mastik_core::BlendMode::Multiply,
        },
        Operation::CreateNode {
            id: ring,
            parent: artboard,
            index: 9,
            kind: arc(30.0, 270.0, 0.5),
            transform: Some(Affine::translate((330.0, 240.0))),
            name: Some("Ring".into()),
        },
        solid(ring, [200, 140, 30]),
        Operation::CreateNode {
            id: wedge,
            parent: artboard,
            index: 10,
            kind: arc(0.0, 270.0, 0.0),
            transform: Some(Affine::translate((310.0, 100.0))),
            name: Some("Wedge".into()),
        },
        solid(wedge, [90, 60, 160]),
        Operation::CreateNode {
            id: card,
            parent: artboard,
            index: 11,
            kind: NodeKind::Artboard {
                size: Size::new(70.0, 55.0),
                corner_radii: RoundedRectRadii::from_single_radius(12.0),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((140.0, 170.0))),
            name: Some("Card".into()),
        },
        solid(card, [235, 235, 240]),
        Operation::CreateNode {
            id: inside,
            parent: card,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(50.0, 40.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((40.0, 30.0))),
            name: None,
        },
        solid(inside, [230, 90, 40]),
        // The open kinds, stroked as their tools draw them.
        Operation::CreateNode {
            id: spiral,
            parent: artboard,
            index: 12,
            kind: NodeKind::Spiral {
                size: Size::new(60.0, 56.0),
                turns: 2.5,
            },
            transform: Some(Affine::translate((20.0, 240.0))),
            name: None,
        },
        ink(spiral),
        Operation::CreateNode {
            id: open_arc,
            parent: artboard,
            index: 13,
            kind: NodeKind::Arc {
                end: Point::new(70.0, 0.0),
                sweep: -120.0,
            },
            transform: Some(Affine::translate((100.0, 280.0))),
            name: None,
        },
        ink(open_arc),
    ]))
    .expect("blends, arcs, a rounded clip and the open kinds");

    // A head on the line's end, and a reflected ramp mixed in Oklab under an
    // inverted shape mask: the writers' marker, dense-stop and knock-out paths.
    let (knockout, hole, ramp) = (ids.mint(), ids.mint(), ids.mint());
    let mut reflected = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(20.0, 0.0))
        .with_stops([
            (0.0_f32, Color::from_rgba8(230, 40, 40, 255)),
            (1.0_f32, Color::from_rgba8(40, 60, 230, 255)),
        ]);
    reflected.extend = mastik_core::peniko::Extend::Reflect;
    reflected.interpolation_cs = mastik_core::peniko::color::ColorSpaceTag::Oklab;
    doc.apply(&Transaction(vec![
        Operation::SetStrokes {
            id: line,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgba8(90, 90, 100, 255)).into(),
                width: 3.0,
                end: mastik_core::Marker::Arrow,
                ..Default::default()
            }]),
        },
        Operation::CreateNode {
            id: knockout,
            parent: artboard,
            index: 14,
            kind: NodeKind::Group,
            transform: Some(Affine::translate((240.0, 175.0))),
            name: Some("Knockout".into()),
        },
        Operation::CreateNode {
            id: hole,
            parent: knockout,
            index: 0,
            kind: NodeKind::Ellipse {
                size: Size::new(30.0, 30.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: Some(Affine::translate((15.0, 10.0))),
            name: Some("Hole".into()),
        },
        Operation::SetMask {
            id: hole,
            mask: true,
        },
        Operation::SetMaskInverted {
            id: hole,
            inverted: true,
        },
        Operation::CreateNode {
            id: ramp,
            parent: knockout,
            index: 1,
            kind: NodeKind::Rect {
                size: Size::new(60.0, 50.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Ramp".into()),
        },
        Operation::SetFills {
            id: ramp,
            fills: keyed_by_position([Fill {
                brush: Brush::Gradient(reflected.into()).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("a head, an inverted mask and an Oklab ramp");

    // The paints and strokes a writer draws its own way: a pattern of a dot,
    // a mesh, an adjusted picture, a progressive layer blur, a stroke with a
    // width profile and two caps, and a path brushed with the dot.
    let [dot, tiled, meshed, pictured, frosted, profiled, brushed] = [(); 7].map(|_| ids.mint());
    let box_at =
        |id, index, (x, y): (f64, f64), (w, h): (f64, f64), name: &str| Operation::CreateNode {
            id,
            parent: artboard,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, h),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((x, y))),
            name: Some(name.into()),
        };
    let fill = |brush: Brush| {
        keyed_by_position([Fill {
            brush: brush.into(),
            visible: true,
        }])
    };
    let mut pattern = mastik_core::pattern::PatternPaint::new(dot);
    pattern.gap = mastik_core::kurbo::Vec2::new(2.0, 2.0);
    let mesh = mastik_core::mesh::MeshGradient::grid(2, 2, |u, v| match (u > 0.5, v > 0.5) {
        (false, false) => Color::from_rgba8(230, 40, 40, 255),
        (true, false) => Color::from_rgba8(40, 60, 230, 255),
        (false, true) => Color::from_rgba8(40, 200, 90, 255),
        (true, true) => Color::WHITE,
    });
    let picture = mastik_core::ImageId("golden-picture".into());
    let png = mastik_export::png::encode_rgba8(
        &[
            200, 120, 40, 255, 40, 120, 200, 255, 120, 200, 40, 255, 250, 250, 250, 255,
        ],
        2,
        2,
    );
    let mut adjusted = mastik_core::ImageRef::new(picture.clone());
    adjusted.adjust.curves[0].insert([0.5, 0.7]);
    adjusted.adjust.set_balance(
        mastik_core::BalanceTone::Shadows,
        mastik_core::BalanceAxis::CyanRed,
        0.4,
    );
    let mut line_path = BezPath::new();
    line_path.move_to((0.0, 0.0));
    line_path.curve_to((30.0, -12.0), (60.0, 12.0), (90.0, 0.0));
    let path_at = |id, index, x: f64, name: &str| Operation::CreateNode {
        id,
        parent: artboard,
        index,
        kind: NodeKind::Path {
            path: line_path.clone(),
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        },
        transform: Some(Affine::translate((x, 300.0))),
        name: Some(name.into()),
    };
    doc.apply(&Transaction(vec![
        Operation::AddImage {
            id: picture.clone(),
            entry: mastik_core::ImageEntry {
                source: mastik_core::ImageSource::Embedded(png.into()),
                format: mastik_core::ImageFormat::Png,
                width: 2,
                height: 2,
            },
        },
        box_at(dot, 15, (8.0, 286.0), (4.0, 4.0), "Dot"),
        Operation::SetFills {
            id: dot,
            fills: fill(Brush::Solid(Color::from_rgba8(230, 40, 40, 255))),
        },
        box_at(tiled, 16, (20.0, 280.0), (40.0, 24.0), "Tiled"),
        Operation::SetFills {
            id: tiled,
            fills: fill(Brush::Pattern(pattern)),
        },
        box_at(meshed, 17, (70.0, 280.0), (40.0, 24.0), "Meshed"),
        Operation::SetFills {
            id: meshed,
            fills: fill(Brush::Mesh(mesh)),
        },
        box_at(pictured, 18, (120.0, 280.0), (40.0, 24.0), "Pictured"),
        Operation::SetFills {
            id: pictured,
            fills: fill(Brush::Image(mastik_core::ImageBrush {
                image: adjusted,
                sampler: Default::default(),
            })),
        },
        box_at(frosted, 19, (170.0, 280.0), (40.0, 24.0), "Frosted"),
        Operation::SetFills {
            id: frosted,
            fills: fill(Brush::Solid(Color::from_rgba8(40, 60, 230, 255))),
        },
        Operation::SetEffects {
            id: frosted,
            effects: keyed_by_position([mastik_core::Effect::new(
                mastik_core::EffectKind::LayerBlur {
                    radius: 0.0,
                    ramp: Some(mastik_core::BlurRamp::down(6.0)),
                },
            )]),
        },
        path_at(profiled, 20, 220.0, "Profiled"),
        Operation::SetStrokes {
            id: profiled,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgba8(60, 60, 80, 255)).into(),
                width: 6.0,
                cap: mastik_core::kurbo::Cap::Butt,
                end_cap: Some(mastik_core::kurbo::Cap::Round),
                profile: Some(mastik_core::profile::Preset::TaperStart.profile()),
                ..Default::default()
            }]),
        },
        path_at(brushed, 21, 310.0, "Brushed"),
        Operation::SetStrokes {
            id: brushed,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetBrush {
            id: brushed,
            brush: Some(mastik_core::live_brush::BrushLink::new(
                dot,
                mastik_core::apply_brush::Mode::Scatter(mastik_core::apply_brush::Scatter {
                    size_varies: 0.0,
                    scatter: 0.0,
                    ..mastik_core::apply_brush::Scatter::DEFAULT
                }),
            )),
        },
    ]))
    .expect("a pattern, a mesh, an adjusted picture, a ramp, a profile and a brush");

    let res = Resolved::rebuild(&doc);
    (doc, res)
}

const UPDATE_ENV: &str = "MASTIK_UPDATE_GOLDENS";

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(name)
}

fn regenerate_hint() -> String {
    format!("{UPDATE_ENV}=1 cargo test -p mastik-export --test all goldens::")
}

/// Compare `actual` against the golden `name`, or rewrite it when
/// `MASTIK_UPDATE_GOLDENS=1`.
///
/// The failure message carries the first differing lines from both sides and the
/// line and byte counts. Written with `\n` and read untranslated; `.gitattributes`
/// marks this directory `-text` so `core.autocrlf=true` cannot fail the test.
fn check_golden(name: &str, actual: &str) {
    let path = golden_path(name);

    if std::env::var(UPDATE_ENV).is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().expect("goldens dir")).expect("create goldens dir");
        std::fs::write(&path, actual).expect("write golden");
        eprintln!("wrote {}", path.display());
        return;
    }

    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read the golden {}: {e}\n\
             If it has never been generated, run:\n  {}",
            path.display(),
            regenerate_hint()
        )
    });
    if expected == actual {
        return;
    }

    let want: Vec<&str> = expected.lines().collect();
    let got: Vec<&str> = actual.lines().collect();
    let at = want
        .iter()
        .zip(got.iter())
        .position(|(a, b)| a != b)
        .unwrap_or(want.len().min(got.len()));

    let window = |lines: &[&str]| -> String {
        let from = at.saturating_sub(2);
        let to = (at + 3).min(lines.len());
        lines[from..to]
            .iter()
            .enumerate()
            .map(|(i, l)| format!("    {:>4} | {l}\n", from + i + 1))
            .collect()
    };

    panic!(
        "{name} no longer matches its golden.\n\
         \n  golden: {} lines, {} bytes\
         \n  actual: {} lines, {} bytes\
         \n  first difference at line {}\
         \n\n  golden:\n{}\n  actual:\n{}\n\
         If the change is intended, regenerate with\n  {}\n\
         and read the diff before committing it — that diff is the review.\n",
        want.len(),
        expected.len(),
        got.len(),
        actual.len(),
        at + 1,
        window(&want),
        window(&got),
        regenerate_hint()
    );
}

/// The fixture still holds one node of every kind; a golden that lost a kind
/// would go on matching itself.
#[test]
fn the_fixture_holds_one_node_of_every_kind() {
    let (doc, _) = golden_document();

    // Walked from the root, not read off the snapshot, which is under test.
    fn walk(doc: &Document, id: mastik_core::NodeId, out: &mut BTreeSet<&'static str>) {
        let Some(node) = doc.get(id) else { return };
        out.insert(kind_name(node.kind()));
        for child in node.children() {
            walk(doc, *child, out);
        }
    }
    let mut present = BTreeSet::new();
    walk(&doc, doc.first_page(), &mut present);
    let expected = every_kind();
    // At least, not exactly: an exact count would be hand-kept.
    assert!(
        expected.len() >= 11,
        "the fixture: the scan read `kind_name`'s arms, got {expected:?}"
    );

    let missing: Vec<&&str> = expected.difference(&present).collect();
    assert!(
        missing.is_empty(),
        "the golden fixture no longer covers every NodeKind — missing {missing:?}. \
         Add a node of each to `golden_document`, then regenerate: {}",
        regenerate_hint()
    );
    assert_eq!(
        present, expected,
        "`kind_name` and the fixture disagree about what kinds exist"
    );
}

/// The fixture, every layer that can masking and blending, saves and reloads
/// unchanged: the loader's per-kind gates (`into_node`) keep each field on every
/// kind that takes it.
/// flip: `into_node` dropping a Star's mask → fails at "reloads unchanged".
#[test]
fn every_kind_survives_a_save_and_reload() {
    let (mut doc, _) = golden_document();
    let ids: Vec<mastik_core::NodeId> =
        mastik_core::build::subtree_nodes(&doc, &[doc.first_page()]);
    let mut masked = BTreeSet::new();
    for id in ids {
        let Some(kind) = doc.get(id).map(|n| n.kind().clone()) else {
            continue;
        };
        if kind.can_mask()
            && doc
                .apply(&Transaction(vec![Operation::SetMask { id, mask: true }]))
                .is_ok()
        {
            masked.insert(kind_name(&kind));
        }
        if mastik_core::BlendMode::Multiply.allowed_on(&kind) {
            let _ = doc.apply(&Transaction(vec![Operation::SetBlend {
                id,
                blend: mastik_core::BlendMode::Multiply,
            }]));
        }
    }
    assert!(
        masked.contains("star"),
        "the fixture: a masking star, {masked:?}"
    );
    let bytes = mastik_core::io::save(&doc).expect("saves");
    let back = mastik_core::io::load(&bytes).expect("loads");
    assert!(
        mastik_core::io::save(&back).expect("saves again") == bytes,
        "reloads unchanged"
    );
}

/// The fixture paints with every `Brush` kind, on a fill or a stroke, so a
/// change to how any of them is written moves a golden.
/// flip: the fixture without its mesh fill → fails at the `assert_eq`.
#[test]
fn the_fixture_paints_with_every_brush_kind() {
    let (doc, _) = golden_document();
    let mut present = BTreeSet::new();
    for id in mastik_core::build::subtree_nodes(&doc, &[doc.first_page()]) {
        let Some(node) = doc.get(id) else { continue };
        let paint = node.paint();
        let brushes =
            (paint.fills.iter().map(|f| &f.brush)).chain(paint.strokes.iter().map(|s| &s.brush));
        for b in brushes.filter_map(|b| b.literal()) {
            present.insert(paint_name(b));
        }
    }
    let expected = every_paint();
    assert!(
        expected.len() >= 5,
        "the scan read `paint_name`: {expected:?}"
    );
    assert_eq!(
        present,
        expected,
        "the golden fixture no longer paints with every Brush kind. Add one to \
         `golden_document`, then regenerate: {}",
        regenerate_hint()
    );
}

/// The fixture holds one node of every effect kind and a pivot, the fields the
/// goldens only watch while the fixture carries them. The expected set is read off
/// the model's `effect_name` arms, not the snapshot, which is under test.
///
/// flip: a guarded arm `E::Filters(_) if false => "halftone"` in `effect_name` →
/// fails at "the golden fixture no longer covers every EffectKind".
///
/// Not covered by either golden: `<radialGradient>` and `<textPath>`. The SVG
/// filter emits the blur and colour matrix
/// first and casts both shadows off that result (§6.4), which is why the stack's
/// list order is not the markup order. A pivot changes no SVG, since the writer
/// never sees it.
#[test]
fn the_fixture_holds_one_node_of_every_effect_kind() {
    let (doc, _) = golden_document();

    fn walk(doc: &Document, id: mastik_core::NodeId, out: &mut BTreeSet<&'static str>) {
        let Some(node) = doc.get(id) else { return };
        for e in node.effects() {
            out.insert(effect_name(&e.kind));
        }
        for child in node.children() {
            walk(doc, *child, out);
        }
    }
    let mut present = BTreeSet::new();
    walk(&doc, doc.first_page(), &mut present);
    let expected = every_effect();
    // At least, not exactly: an exact count would be hand-kept.
    assert!(
        expected.len() >= 4,
        "the fixture: the scan read `effect_name`'s arms, got {expected:?}"
    );

    assert_eq!(
        present,
        expected,
        "the golden fixture no longer covers every EffectKind. Add one of each to \
         `golden_document`, then regenerate: {}",
        regenerate_hint()
    );

    // A pivot too: the same claim, that the fixture reaches the watched states.
    fn any_pivot(doc: &Document, id: mastik_core::NodeId) -> bool {
        let Some(node) = doc.get(id) else {
            return false;
        };
        node.pivot().is_some() || node.children().iter().any(|c| any_pivot(doc, *c))
    }
    assert!(
        any_pivot(&doc, doc.first_page()),
        "no node carries a pivot, so `NodeSnapshot::pivot` is unwatched: {}",
        regenerate_hint()
    );

    // And the keys that are written only when not zero, and a page past the first.
    let geometry = |id| doc.get(id).map(|n| n.kind().clone());
    let kids: Vec<_> = doc
        .get(doc.first_page())
        .and_then(|p| p.children().first().copied())
        .and_then(|frame| doc.get(frame))
        .map(|f| f.children().to_vec())
        .unwrap_or_default();
    let watched = |pick: &dyn Fn(&NodeKind) -> bool| {
        kids.iter()
            .any(|id| geometry(*id).is_some_and(|k| pick(&k)))
    };
    assert!(
        watched(
            &|k| matches!(k, NodeKind::Rect { corner_smoothing, .. } if *corner_smoothing > 0.0)
        ) && watched(
            &|k| matches!(k, NodeKind::Polygon { corner_radius, .. } if *corner_radius > 0.0)
        ) && watched(
            &|k| matches!(k, NodeKind::Star { corner_radius, .. } if *corner_radius > 0.0)
        ),
        "corner smoothing or a polygon's or star's radius is zero everywhere: {}",
        regenerate_hint()
    );
    let pages = doc.pages();
    assert!(
        pages.len() > 1
            && pages.iter().any(|p| p.draft)
            && pages
                .iter()
                .any(|p| doc.get(p.id).is_some_and(|n| !n.modes().is_empty())),
        "no second, draft or moded page, so `pages` is watched for one: {}",
        regenerate_hint()
    );
}

/// SVG output, byte for byte.
#[test]
fn svg_matches_its_golden() {
    let (doc, res) = golden_document();
    check_golden("every-kind.svg", &svg(&doc, &res, doc.first_page(), None));
}

/// What the SVG writer puts in a run's `style` and around a shape the
/// every-kind fixture has none of, byte for byte: a decorated run with an
/// OpenType feature (the decoration and the feature merged into one `style`), a
/// family that is not a run of identifiers (quoted), an unfilled rect whose
/// stroke is trimmed (its cut `<path>`) and a text painted with a missing picture
/// (no fill written).
#[test]
fn svg_writer_details_match_their_golden() {
    use mastik_core::typography::{Decoration, FeatureSetting, LineStyle, Tag};
    let mut ids = IdSource::new(0x5D7);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let (board, decorated, quoted, cut, missing) =
        (ids.mint(), ids.mint(), ids.mint(), ids.mint(), ids.mint());
    let text = |content: &str, style: TextStyle| NodeKind::Text {
        content: content.into(),
        style: Box::new(style),
        spans: Default::default(),
        para_spans: Default::default(),
        paragraph: Default::default(),
        block: Default::default(),
        sizing: TextSizing::Auto,
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    };
    let inter = TextStyle {
        font_family: "Inter".into(),
        font_size: 16.0,
        weight: 400,
        ..Default::default()
    };
    let create = |id, index, kind, x: f64, y: f64| Operation::CreateNode {
        id,
        parent: board,
        index,
        kind,
        transform: Some(Affine::translate((x, y))),
        name: None,
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(240.0, 200.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Board".into()),
        },
        create(
            decorated,
            0,
            text(
                "Underlined",
                TextStyle {
                    underline: Some(Decoration {
                        thickness: Some(mastik_core::Length::Px(2.0)),
                        offset: Some(mastik_core::Length::Px(3.0)),
                        style: LineStyle::Wavy,
                        color: Some(Color::from_rgb8(200, 30, 60)),
                        ..Default::default()
                    }),
                    features: vec![FeatureSetting {
                        tag: Tag::parse("smcp").unwrap(),
                        value: 1,
                    }],
                    ..inter.clone()
                },
            ),
            10.0,
            10.0,
        ),
        create(
            quoted,
            1,
            text(
                "Quoted family",
                TextStyle {
                    font_family: "Source Sans 3".into(),
                    ..inter.clone()
                },
            ),
            10.0,
            50.0,
        ),
        create(
            cut,
            2,
            NodeKind::Rect {
                size: Size::new(80.0, 40.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            10.0,
            90.0,
        ),
        create(missing, 3, text("No picture", inter), 10.0, 150.0),
        Operation::SetStrokes {
            id: cut,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgb8(20, 30, 60)).into(),
                width: 2.0,
                trim: mastik_core::node::Trim {
                    start: 0.1,
                    end: 0.6,
                },
                visible: true,
                ..Default::default()
            }]),
        },
        Operation::SetFills {
            id: missing,
            fills: keyed_by_position([Fill {
                brush: mastik_core::image::image_brush(mastik_core::ImageId("gone".into())).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("the fixture");
    let res = Resolved::rebuild(&doc);
    check_golden("svg-writer.svg", &svg(&doc, &res, doc.first_page(), None));
}

/// The most a premultiplied channel may move against the raster golden. The CPU
/// backend's SIMD level and `vello_cpu` version move stroke edges by 1 or 2
/// steps and nothing else; a moved or recoloured shape moves far more.
const RASTER_MAX_DELTA: u8 = 2;

/// The most pixels that may differ at all, as a fraction of the raster: stroke
/// noise touches a few dozen pixels of the fixture, a real change a whole shape.
const RASTER_MAX_DIFFERING: f64 = 0.001;

/// `rgba` (straight alpha, as a PNG holds it) premultiplied, so a near-transparent
/// edge pixel cannot turn a 1-step coverage difference into a 9-step colour one.
fn premultiplied(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u16::from(p[3]);
            let m = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
            [m(p[0]), m(p[1]), m(p[2]), p[3]]
        })
        .collect()
}

/// How far `actual` is from `golden`, both straight-alpha RGBA8 of one size:
/// the pixels differing at all, the worst premultiplied channel delta, where the
/// worst one is, and the box around every differing pixel.
struct RasterDiff {
    differing: usize,
    worst: u8,
    worst_at: (usize, usize),
    bounds: Option<(usize, usize, usize, usize)>,
}

fn raster_diff(golden: &[u8], actual: &[u8], width: usize) -> RasterDiff {
    let (g, a) = (premultiplied(golden), premultiplied(actual));
    let mut diff = RasterDiff {
        differing: 0,
        worst: 0,
        worst_at: (0, 0),
        bounds: None,
    };
    let (g, a) = (g.as_chunks::<4>().0, a.as_chunks::<4>().0);
    for (i, (pg, pa)) in g.iter().zip(a).enumerate() {
        let delta = pg
            .iter()
            .zip(pa)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        if delta == 0 {
            continue;
        }
        let (x, y) = (i % width, i / width);
        diff.differing += 1;
        if delta > diff.worst {
            (diff.worst, diff.worst_at) = (delta, (x, y));
        }
        diff.bounds = Some(match diff.bounds {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    }
    diff
}

/// PNG output, within [`RASTER_MAX_DELTA`] and [`RASTER_MAX_DIFFERING`] of the
/// golden rather than byte for byte: the raster's stroke edges vary with the CPU's
/// SIMD level and the `vello_cpu` version. One file serves every architecture.
///
/// `MASTIK_UPDATE_GOLDENS=1` rewrites the file only when the render is outside
/// the tolerance, so regenerating the text goldens on another machine leaves it
/// alone. A failure writes a page of the pictures (`report`).
#[test]
fn png_is_within_tolerance_of_its_golden() {
    let name = "every-kind.png";
    let mut report = Report::new("png-golden");
    let (doc, res) = golden_document();
    let raster = mastik_export::png::raster_of(
        &doc,
        &res,
        &[doc.first_page()],
        &mastik_export::png::RasterOpts::default(),
    )
    .expect("the page has bounds");
    let encoded = mastik_export::png::encode_rgba8(&raster.rgba, raster.width, raster.height);
    let path = golden_path(name);
    let update = std::env::var(UPDATE_ENV).is_ok_and(|v| v == "1");

    let golden = match std::fs::read(&path) {
        Ok(bytes) => Some(
            image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .expect("the golden is a PNG")
                .to_rgba8(),
        ),
        Err(_) if update => None,
        Err(e) => panic!(
            "cannot read the golden {}: {e}\n\
             If it has never been generated, run:\n  {}",
            path.display(),
            regenerate_hint()
        ),
    };
    let verdict = golden.as_ref().map(|g| {
        if g.dimensions() != (raster.width, raster.height) {
            return Err(format!(
                "the golden is {}×{} and the render {}×{}",
                g.width(),
                g.height(),
                raster.width,
                raster.height
            ));
        }
        let diff = raster_diff(g.as_raw(), &raster.rgba, raster.width as usize);
        let allowed = (RASTER_MAX_DIFFERING * f64::from(raster.width * raster.height)) as usize;
        match diff.worst <= RASTER_MAX_DELTA && diff.differing <= allowed {
            true => Ok(diff.differing),
            false => Err(format!(
                "{} pixels differ (at most {allowed} may), inside {:?} as (x0, y0, x1, y1); \
                 the worst premultiplied channel moved {} (at most {RASTER_MAX_DELTA} may), at {:?}",
                diff.differing, diff.bounds, diff.worst, diff.worst_at
            )),
        }
    });

    match verdict {
        Some(Ok(differing)) => {
            if update {
                eprintln!("{name}: within tolerance ({differing} differing pixels), kept");
            }
        }
        _ if update => {
            std::fs::write(&path, &encoded).expect("write golden");
            eprintln!("wrote {}", path.display());
        }
        Some(Err(why)) => {
            let pair = Pair {
                expected: golden.expect("a verdict has a golden"),
                actual: image::RgbaImage::from_raw(raster.width, raster.height, raster.rgba)
                    .expect("whole rows"),
            };
            report.add(name, &why, &pair, |g, a, _| {
                let (g, a) = (premultiplied(g), premultiplied(a));
                let pixels = g.as_chunks::<4>().0.iter().zip(a.as_chunks::<4>().0);
                pixels.map(|(g, a)| g != a).collect()
            });
            panic!(
                "{name} is no longer within tolerance of its golden: {why}.{}\n\
                 If the change is intended, regenerate with\n  {}\n\
                 and compare the two images before committing it.\n",
                report.finish(),
                regenerate_hint()
            );
        }
        None => unreachable!("a missing golden panicked above unless updating"),
    }
}

/// A page holding `charts`, each a frame of its size, one under the other, and
/// settled as a load settles them.
fn chart_page(charts: Vec<(mastik_core::chart::Chart, f64, f64)>) -> (Document, Resolved) {
    let mut ids = IdSource::new(0xC7);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let mut ops = Vec::new();
    let mut y = 0.0;
    for (i, (chart, w, h)) in charts.into_iter().enumerate() {
        let id = ids.mint();
        ops.push(Operation::CreateNode {
            id,
            parent: page,
            index: i,
            kind: NodeKind::Artboard {
                size: Size::new(w, h),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((0.0, y))),
            name: Some(format!("Chart {}", i + 1)),
        });
        // On white, as a chart is made.
        ops.push(Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: Brush::Solid(Color::WHITE).into(),
                visible: true,
            }]),
        });
        ops.push(Operation::SetChart {
            id,
            chart: Some(Box::new(chart)),
        });
        y += h + 40.0;
    }
    doc.apply(&Transaction(ops)).unwrap();
    let res = Resolved::settled(&mut doc);
    assert!(mastik_core::chart::stale(&doc, &res).is_empty(), "settled");
    (doc, res)
}

/// Three series over six months, Costs missing in March and Profit negative
/// there, as a chart of `kind`.
fn sample_chart(kind: mastik_core::chart::ChartKind) -> mastik_core::chart::Chart {
    use mastik_core::chart::{Chart, Column, ColumnId, Mapping, Table};
    let col = |id, name: &str| Column {
        id: ColumnId(id),
        name: name.into(),
    };
    let rows = [
        ["Jan", "42", "30", "12"],
        ["Feb", "48", "32", "16"],
        ["Mar", "45", "", "-11"],
        ["Apr", "56", "36", "20"],
        ["May", "61", "38", "23"],
        ["Jun", "68", "41", "27"],
    ];
    Chart {
        kind,
        table: Table {
            columns: vec![
                col(0, "Month"),
                col(1, "Revenue"),
                col(2, "Costs"),
                col(3, "Profit"),
            ],
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        },
        mapping: Mapping {
            category: Some(ColumnId(0)),
            series: vec![ColumnId(1), ColumnId(2), ColumnId(3)],
            ..Mapping::default()
        },
        series: vec![],
        nodes: vec![],
        options: Default::default(),
        source: None,
        data: None,
        parts: vec![],
        generated: None,
        grounded: None,
        minted: 0,
        highlight: Default::default(),
        references: Vec::new(),
    }
}

/// Line and area charts through the SVG writer: straight lines with hollow
/// points broken at the gap, a smooth one with value labels, a step one
/// connecting the gap, and overlapping, stacked and 100% areas.
#[test]
fn line_and_area_charts_match_their_golden() {
    use mastik_core::chart::{ChartKind, Curve, PointStyle, Stacking, ValuePosition};
    let mut straight = sample_chart(ChartKind::Line);
    straight.options.lines.points = PointStyle::Hollow;
    let mut smooth = straight.clone();
    smooth.options.lines.curve = Curve::Smooth;
    smooth.options.values.position = ValuePosition::Outside;
    let mut step = sample_chart(ChartKind::Line);
    step.options.lines.curve = Curve::Step;
    step.options.lines.connect_gaps = true;
    let area = sample_chart(ChartKind::Area);
    let mut stacked = sample_chart(ChartKind::Area);
    stacked.options.lines.area_stacking = Stacking::Stacked;
    let mut percent = stacked.clone();
    percent.options.lines.area_stacking = Stacking::Percent;
    percent.options.lines.curve = Curve::Smooth;
    let (doc, res) = chart_page(vec![
        (straight, 480.0, 280.0),
        (smooth, 480.0, 280.0),
        (step, 320.0, 200.0),
        (area, 480.0, 280.0),
        (stacked, 480.0, 280.0),
        (percent, 320.0, 200.0),
    ]);
    check_golden("charts-lines.svg", &svg(&doc, &res, doc.first_page(), None));
}

/// Sankeys through the SVG writer: eight flows over four columns, relaxed and
/// justified, and the same table in table order with values in the labels and
/// flows in their target's colour.
#[test]
fn sankey_charts_match_their_golden() {
    use mastik_core::chart::{ChartKind, ColumnId, FlowColour, Mapping, NodeLabels};
    let mut relaxed = sample_chart(ChartKind::Sankey);
    relaxed.table.rows = [
        ["Search", "Signup", "1200"],
        ["Social", "Signup", "600"],
        ["Direct", "Signup", "400"],
        ["Search", "Bounce", "800"],
        ["Signup", "Trial", "1500"],
        ["Signup", "Leave", "700"],
        ["Trial", "Paid", "900"],
        ["Trial", "Churn", "600"],
    ]
    .iter()
    .map(|r| {
        let mut row: Vec<String> = r.iter().map(|s| s.to_string()).collect();
        row.push(String::new());
        row
    })
    .collect();
    relaxed.mapping = Mapping {
        from: Some(ColumnId(0)),
        to: Some(ColumnId(1)),
        value: Some(ColumnId(2)),
        ..Mapping::default()
    };
    let mut table = relaxed.clone();
    table.options.flows.relax = false;
    table.options.flows.labels = NodeLabels::NameAndValue;
    table.options.flows.colour = FlowColour::Target;
    let (doc, res) = chart_page(vec![(relaxed, 560.0, 300.0), (table, 560.0, 300.0)]);
    check_golden(
        "charts-sankey.svg",
        &svg(&doc, &res, doc.first_page(), None),
    );
}

/// Scatters through the SVG writer: two Y series over a numeric X, and the
/// first split by a group column into bubbles sized by a third, drawn as
/// diamonds with vertical gridlines; a row whose X is not a number is left out.
#[test]
fn scatter_charts_match_their_golden() {
    use mastik_core::chart::{ChartKind, ColumnId, PointShape};
    let mut plain = sample_chart(ChartKind::Scatter);
    plain.table.rows = (0..24)
        .map(|i| {
            let x = 150.0 + (i as f64 * 37.0) % 50.0;
            let y = x * 0.6 - 40.0 + (i as f64 * 13.0) % 17.0;
            vec![
                format!("{x}"),
                format!("{y:.1}"),
                format!("{}", 10 + i % 7 * 9),
                ["North", "South", "East"][i % 3].to_string(),
            ]
        })
        .collect();
    plain
        .table
        .rows
        .push(vec!["n/a".into(), "1".into(), "2".into(), "North".into()]);
    plain.mapping.series = vec![ColumnId(1), ColumnId(2)];
    let mut bubble = plain.clone();
    bubble.mapping.series = vec![ColumnId(1)];
    bubble.mapping.size = Some(ColumnId(2));
    bubble.mapping.group = Some(ColumnId(3));
    bubble.options.points.shape = PointShape::Diamond;
    bubble.options.category_axis.grid.show = true;
    let left_out = mastik_core::chart::generate(&plain, Size::new(480.0, 280.0), "Inter")
        .unwrap()
        .left_out;
    assert_eq!(left_out.len(), 1, "the row whose X is n/a: {left_out:?}");
    let (doc, res) = chart_page(vec![(plain, 480.0, 280.0), (bubble, 480.0, 280.0)]);
    check_golden(
        "charts-scatter.svg",
        &svg(&doc, &res, doc.first_page(), None),
    );
}

/// The axis and mark options through the SVG writer: a column chart with both
/// axis titles, tick marks, its value axis line and a dashed grid; a bar chart
/// with the same, its category axis on the right; a line chart whose series
/// wear their own point shapes; a scatter with titles and a series' own shape
/// over the chart's; a rounded, padded donut; and a Sankey with gradient flows.
#[test]
fn chart_options_match_their_golden() {
    use mastik_core::chart::{
        AxisSide, Chart, ChartKind, ColumnId, Dash, FlowColour, PointShape, PointStyle, SeriesStyle,
    };
    let dressed = |kind| {
        let mut c = sample_chart(kind);
        let o = &mut c.options;
        o.value_axis.title = "Amount".into();
        o.category_axis.title = "Month".into();
        o.value_axis.ticks = true;
        o.category_axis.ticks = true;
        o.value_axis.line = true;
        o.value_axis.grid.dashed = true;
        c
    };
    let columns = dressed(ChartKind::Column);
    let mut bars = dressed(ChartKind::Bar);
    bars.options.category_axis.side = AxisSide::End;
    // A series in its palette colour, wearing `point`.
    let style = |col: u32, point| {
        let [r, g, b] = mastik_core::chart::palette(Default::default(), false)[col as usize - 1];
        SeriesStyle {
            column: ColumnId(col),
            fill: Some(mastik_core::variable::BrushSource::Literal(Brush::Solid(
                Color::from_rgb8(r, g, b),
            ))),
            visible: true,
            dash: Dash::Solid,
            point,
        }
    };
    let mut lines = sample_chart(ChartKind::Line);
    lines.options.lines.points = PointStyle::Filled;
    lines.options.lines.point_size = 8.0;
    lines.options.value_axis.grid.dashed = true;
    lines.series = vec![
        style(1, Some(PointShape::Square)),
        style(2, Some(PointShape::Triangle)),
        style(3, None),
    ];
    let mut scatter = Chart::sample(ChartKind::Scatter);
    scatter.options.value_axis.title = "Score".into();
    scatter.options.category_axis.title = "Hours".into();
    scatter.options.points.shape = PointShape::Square;
    scatter.series = vec![style(1, None), style(2, Some(PointShape::Diamond))];
    let mut donut = sample_chart(ChartKind::Pie);
    donut.options.slices.donut = true;
    donut.options.slices.pad_angle = 2.0;
    donut.options.slices.radius = 4.0;
    let mut sankey = Chart::sample(ChartKind::Sankey);
    sankey.options.flows.colour = FlowColour::Gradient;
    let (doc, res) = chart_page(vec![
        (columns, 480.0, 280.0),
        (bars, 480.0, 280.0),
        (lines, 480.0, 280.0),
        (scatter, 480.0, 280.0),
        (donut, 320.0, 240.0),
        (sankey, 560.0, 300.0),
    ]);
    check_golden(
        "charts-options.svg",
        &svg(&doc, &res, doc.first_page(), None),
    );
}

/// Pies through the SVG writer: a pie with its values inside (March's negative
/// left out), a sorted, padded donut with *Other* and its shares outside on
/// leader lines, and a one-row donut drawn as a progress ring.
#[test]
fn pie_charts_match_their_golden() {
    use mastik_core::chart::{ChartKind, LegendPosition, PieLabel, ValuePosition};
    let mut pie = sample_chart(ChartKind::Pie);
    pie.mapping.series = vec![mastik_core::chart::ColumnId(3)];
    pie.options.values.position = ValuePosition::Inside;
    let mut donut = sample_chart(ChartKind::Pie);
    donut.options.slices.donut = true;
    donut.options.slices.order = mastik_core::chart::Order::Descending;
    donut.options.slices.pad_angle = 1.5;
    donut.options.slices.group_below = Some(15.0);
    donut.options.values.position = ValuePosition::Inside;
    donut.options.values.pie = PieLabel::Percent;
    donut.options.values.pie_outside = true;
    donut.options.legend.position = LegendPosition::Right;
    let mut ring = sample_chart(ChartKind::Pie);
    ring.table.rows.truncate(1);
    ring.options.slices.donut = true;
    ring.options.slices.hole = 80.0;
    ring.options.legend.position = LegendPosition::Off;
    let left_out = mastik_core::chart::generate(&pie, Size::new(480.0, 280.0), "Inter")
        .unwrap()
        .left_out;
    assert_eq!(left_out.len(), 1, "March's negative: {left_out:?}");
    let (doc, res) = chart_page(vec![
        (pie, 480.0, 280.0),
        (donut, 480.0, 280.0),
        (ring, 160.0, 160.0),
    ]);
    check_golden("charts-pies.svg", &svg(&doc, &res, doc.first_page(), None));
}

/// The kinds and parts the pages above do not draw, through the SVG writer: a
/// filled radar, a waterfall with a running and a final total, connected
/// lollipops, a column chart with an average line and a band, a line chart
/// with one series highlighted and the others faded, and a faded area.
/// flip: `generate` drawing no band → fails at the golden.
#[test]
fn new_chart_kinds_and_parts_match_their_golden() {
    use mastik_core::chart::{
        At, BarShape, Chart, ChartKind, Highlighted, Others, RefAxis, RefKind, Reference, Stat,
    };
    let mut radar = sample_chart(ChartKind::Radar);
    radar.options.radar.filled = true;
    let waterfall = Chart::sample(ChartKind::Waterfall);
    let mut lollipops = sample_chart(ChartKind::Column);
    lollipops.options.bars.shape = BarShape::Lollipops;
    lollipops.options.bars.connect = true;
    let mut referenced = sample_chart(ChartKind::Column);
    referenced.references = vec![
        Reference {
            id: 1,
            at: At::Stat {
                stat: Stat::Average,
                of: None,
            },
            label: "Average".into(),
            ..Default::default()
        },
        Reference {
            id: 2,
            kind: RefKind::Band,
            axis: RefAxis::Category,
            at: At::Category("Feb".into()),
            to: At::Category("Apr".into()),
            ..Default::default()
        },
    ];
    let mut highlighted = sample_chart(ChartKind::Line);
    highlighted.highlight.target = Highlighted::Series(vec!["Revenue".into()]);
    highlighted.highlight.others = Others::Faded;
    let mut faded = sample_chart(ChartKind::Area);
    faded.options.fade.on = true;
    faded.options.fade.to = 20.0;
    let (doc, res) = chart_page(vec![
        (radar, 320.0, 320.0),
        (waterfall, 480.0, 280.0),
        (lollipops, 480.0, 280.0),
        (referenced, 480.0, 280.0),
        (highlighted, 480.0, 280.0),
        (faded, 480.0, 280.0),
    ]);
    let out = svg(&doc, &res, doc.first_page(), None);
    check_golden("charts-new-kinds.svg", &out);
}

/// Charts through the SVG writer: a grouped column chart with value labels, a
/// stacked one and a bar chart, each settled at its size, and a flattened copy
/// of the first resized wider and shorter, which pins the reflow: its bars and
/// gridlines follow the plot, its labels keep their size, and its ticks stay
/// those it was flattened with.
#[test]
fn charts_match_their_golden() {
    use mastik_core::chart::{
        Chart, ChartKind, Column, ColumnId, Mapping, Stacking, Table, ValuePosition,
    };
    let col = |id, name: &str| Column {
        id: ColumnId(id),
        name: name.into(),
    };
    let rows = [
        ["Jan", "42", "30", "12"],
        ["Feb", "48", "32", "16"],
        ["Mar", "45", "34", "-11"],
        ["Apr", "56", "36", "20"],
    ];
    let chart = |kind, stacking, values| {
        let mut c = Chart {
            kind,
            table: Table {
                columns: vec![
                    col(0, "Month"),
                    col(1, "Revenue"),
                    col(2, "Costs"),
                    col(3, "Profit"),
                ],
                rows: rows
                    .iter()
                    .map(|r| r.iter().map(|s| s.to_string()).collect())
                    .collect(),
            },
            mapping: Mapping {
                category: Some(ColumnId(0)),
                series: vec![ColumnId(1), ColumnId(2), ColumnId(3)],
                ..Mapping::default()
            },
            series: vec![],
            nodes: vec![],
            options: Default::default(),
            source: None,
            data: None,
            parts: vec![],
            generated: None,
            grounded: None,
            minted: 0,
            highlight: Default::default(),
            references: Vec::new(),
        };
        c.options.bars.stacking = stacking;
        c.options.values.position = values;
        c
    };
    let mut ids = IdSource::new(0xC6);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let mut ops = Vec::new();
    let mut frames = Vec::new();
    for (i, (kind, stacking, values, w, h)) in [
        (
            ChartKind::Column,
            Stacking::Apart,
            ValuePosition::Outside,
            480.0,
            280.0,
        ),
        (
            ChartKind::Column,
            Stacking::Stacked,
            ValuePosition::Inside,
            400.0,
            220.0,
        ),
        (
            ChartKind::Bar,
            Stacking::Apart,
            ValuePosition::Off,
            320.0,
            240.0,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = ids.mint();
        frames.push(id);
        ops.push(Operation::CreateNode {
            id,
            parent: page,
            index: i,
            kind: NodeKind::Artboard {
                size: Size::new(w, h),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((0.0, 320.0 * i as f64))),
            name: Some(format!("Chart {}", i + 1)),
        });
        // On white, as a chart is made.
        ops.push(Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: Brush::Solid(Color::WHITE).into(),
                visible: true,
            }]),
        });
        ops.push(Operation::SetChart {
            id,
            chart: Some(Box::new(chart(kind, stacking, values))),
        });
    }
    doc.apply(&Transaction(ops)).unwrap();
    let mut res = Resolved::settled(&mut doc);
    assert!(mastik_core::chart::stale(&doc, &res).is_empty(), "settled");

    // A copy of the first, flattened and then resized.
    let copy = doc.capture_subtree(frames[0]).unwrap();
    let (copy, top) = mastik_core::document::remap_subtree(&copy, &mut ids).unwrap();
    doc.apply(&Transaction(vec![
        Operation::InsertSubtree {
            parent: page,
            index: 3,
            nodes: copy,
        },
        Operation::SetTransform {
            id: top,
            transform: Affine::translate((560.0, 0.0)),
        },
    ]))
    .unwrap();
    doc.apply(&Transaction(vec![
        mastik_core::chart::flatten(&doc, top).unwrap(),
        Operation::SetGeometry {
            id: top,
            geometry: mastik_core::GeometryPatch::Size(Size::new(640.0, 200.0)),
        },
    ]))
    .unwrap();
    res = Resolved::settled(&mut doc);
    check_golden("charts.svg", &svg(&doc, &res, page, None));
}

/// The JSON snapshot, byte for byte, produced the way `mastik export --json` does.
#[test]
fn json_snapshot_matches_its_golden() {
    let (doc, res) = golden_document();
    let snap = snapshot(&doc, &res);
    let json = serde_json::to_vec_pretty(&snap).expect("serialize snapshot");
    check_golden(
        "every-kind.json",
        &String::from_utf8(json).expect("snapshot is UTF-8"),
    );
}

/// The prototype and data fields of the snapshot, byte for byte: a page's flows
/// and play, a layer's reactions and play, the export's play settings, a
/// staggered list over a data set with its copies, and a chart reading the same
/// set.
#[test]
fn prototype_and_data_snapshot_matches_its_golden() {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{self, DataSet, Source};
    use mastik_core::prototype::{
        Action, Flow, FlowRef, LayerPlay, PagePlay, PlayExport, Reaction, ScrollAxis, Transition,
        Trigger,
    };
    use mastik_core::verbs::{self, Ctx};
    use mastik_core::{Keyed, NodeId};
    let mut ids = IdSource::new(0x60D);
    let mut doc = Document::new(ids.mint());
    let page = doc.first_page();
    let run = |doc: &mut Document, ids: &mut IdSource, name: &str, args: serde_json::Value| {
        let res = Resolved::rebuild(doc);
        let mut done = verbs::call(
            &mut Ctx {
                doc,
                res: &res,
                ids,
                images: None,
                contrast: None,
            },
            name,
            &args,
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        mastik_core::propagate::owed(doc, &mut done.tx, ids);
        doc.apply(&done.tx).unwrap();
        done.created
    };
    let frame = |w: f64, h: f64| {
        serde_json::to_value(NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        })
        .unwrap()
    };
    let main = run(
        &mut doc,
        &mut ids,
        "create_node",
        serde_json::json!({ "parent": page.to_wire(), "kind": frame(200.0, 40.0), "name": "Row" }),
    )[0];
    let text = run(
        &mut doc,
        &mut ids,
        "create_text",
        serde_json::json!({ "parent": main.to_wire(), "text": "Name" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "make_component",
        serde_json::json!({ "nodes": [main.to_wire()] }),
    );
    run(
        &mut doc,
        &mut ids,
        "define_property",
        serde_json::json!({ "node": text.to_wire(), "kind": "text", "name": "Title" }),
    );
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        serde_json::json!({ "main": main.to_wire(), "parent": page.to_wire(), "x": 400, "y": 0 }),
    )[0];
    let set_id = ids.mint_data_set();
    let table = Table {
        columns: vec![
            Column {
                id: ColumnId(0),
                name: "title".into(),
            },
            Column {
                id: ColumnId(1),
                name: "count".into(),
            },
        ],
        rows: vec![vec!["A".into(), "3".into()], vec!["B".into(), "5".into()]],
    };
    let set = DataSet {
        id: set_id,
        name: "rows.csv".into(),
        table: table.clone(),
        source: None,
        pictures: Vec::new(),
    };
    let res = Resolved::rebuild(&doc);
    let (tx, l) = list::make(&doc, &res, &mut ids, inst, Source::New(set)).unwrap();
    doc.apply(&tx).unwrap();
    let staggered = list::List {
        stagger_ms: 120,
        ..doc.get(l).unwrap().list().unwrap().clone()
    };
    doc.apply(&Transaction(vec![Operation::SetList {
        id: l,
        list: Some(Box::new(staggered)),
    }]))
    .unwrap();
    list::regenerate_outside_history(&mut doc, &[l]);

    let (screen, chart) = (ids.mint(), ids.mint());
    let mut reading = sample_chart(mastik_core::chart::ChartKind::Column);
    reading.table = table;
    reading.mapping.category = Some(ColumnId(0));
    reading.mapping.series = vec![ColumnId(1)];
    reading.data = Some(set_id);
    let flow = ids.mint_item();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: screen,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 800.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((0.0, 400.0))),
            name: Some("Home".into()),
        },
        Operation::CreateNode {
            id: chart,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(300.0, 200.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((600.0, 400.0))),
            name: Some("Counts".into()),
        },
        Operation::SetChart {
            id: chart,
            chart: Some(Box::new(reading)),
        },
        Operation::SetReactions {
            id: screen,
            reactions: vec![Keyed::new(
                ids.mint_item(),
                Reaction {
                    trigger: Trigger::Click,
                    actions: vec![Keyed::new(
                        ids.mint_item(),
                        Action::Navigate {
                            to: chart,
                            transition: Transition::default(),
                            keep_scroll: false,
                        },
                    )],
                },
            )],
        },
        Operation::SetPlay {
            id: screen,
            play: LayerPlay {
                scroll: ScrollAxis::Vertical,
                ..LayerPlay::default()
            },
        },
        Operation::SetFlows {
            id: page,
            flows: vec![Keyed::new(
                flow,
                Flow {
                    name: "Browse".into(),
                    start: screen,
                    modes: Vec::new(),
                    values: Vec::new(),
                },
            )],
        },
        Operation::SetPagePlay {
            id: page,
            play: PagePlay {
                device: Some("iPhone 18 Pro".into()),
                ..PagePlay::default()
            },
        },
        Operation::SetPlayExport {
            settings: PlayExport {
                opens: Some(FlowRef { page, flow }),
                player_bar: false,
                ..PlayExport::default()
            },
        },
    ]))
    .expect("a flow, a reaction, play settings and a chart over the set");
    let res = Resolved::settled(&mut doc);
    let snap = snapshot(&doc, &res);
    let node = |id: NodeId| {
        snap.nodes
            .iter()
            .find(|n| n.id == id.to_wire())
            .expect("in the snapshot")
    };
    // The fixture reached the state the golden is meant to hold.
    assert!(snap.play_export.is_some(), "the export's play settings");
    let list = node(l).list.as_ref().expect("the list");
    assert_eq!(list.table_rows, Some(2), "the list's rows");
    assert_eq!(list.stagger_ms, Some(120), "the list's stagger");
    assert!(list.table_id.is_some(), "the list's table");
    let c = node(chart).chart.as_ref().expect("the chart");
    assert_eq!(c.data_id, list.table_id, "the chart reads the list's set");
    let json = serde_json::to_vec_pretty(&snap).expect("serialize snapshot");
    check_golden(
        "prototype-and-data.json",
        &String::from_utf8(json).expect("snapshot is UTF-8"),
    );
}

/// The motion fields of the snapshot, byte for byte: a screen's timeline off
/// its defaults, and a layer keyed on it — an x track with a spring key, a fill
/// colour, a trim end on a trimmed stroke and a gradient stop's colour — whose
/// stroke says its trim.
///
/// flip: `snapshot`'s stroke summary leaving out `trim` → the golden differs.
#[test]
fn motion_snapshot_matches_its_golden() {
    use mastik_core::ItemId;
    use mastik_core::motion::{Direction, Ease, Key, Property, Repeat, Timeline, Track, Value};
    let mut ids = IdSource::new(0x60E);
    let mut doc = Document::new(ids.mint());
    let page = doc.first_page();
    let (screen, mover) = (ids.mint(), ids.mint());
    let key = |ms, value, ease| Key { ms, value, ease };
    let track = |property, keys: Vec<Key>| Track {
        property,
        keys,
        by_parent: false,
    };
    let (n, c) = (Value::Number, |r, g, b| {
        Value::Color(Color::from_rgba8(r, g, b, 255))
    });
    let spring = Ease::Spring {
        mass: 1.0,
        stiffness: 170.0,
        damping: 26.0,
    };
    let ramp = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(60.0, 0.0)).with_stops([
        (0.0_f32, Color::from_rgba8(255, 0, 0, 255)),
        (1.0_f32, Color::from_rgba8(0, 0, 255, 255)),
    ]);
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: screen,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(300.0, 200.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Stage".into()),
        },
        Operation::CreateNode {
            id: mover,
            parent: screen,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(60.0, 40.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0, 20.0))),
            name: Some("Mover".into()),
        },
        Operation::SetFills {
            id: mover,
            fills: keyed_by_position([
                Fill {
                    brush: Brush::Solid(Color::from_rgba8(200, 40, 40, 255)).into(),
                    visible: true,
                },
                Fill {
                    brush: Brush::Gradient(ramp.into()).into(),
                    visible: true,
                },
            ]),
        },
        Operation::SetStrokes {
            id: mover,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::BLACK).into(),
                width: 2.0,
                trim: mastik_core::Trim {
                    start: 0.0,
                    end: 0.75,
                },
                ..Default::default()
            }]),
        },
        Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline {
                length_ms: 1200,
                repeat: Repeat::Times(2),
                direction: Direction::Alternate,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: mover,
            tracks: keyed_by_position([
                track(
                    Property::X,
                    vec![key(0, n(0.0), spring), key(600, n(40.0), Ease::default())],
                ),
                track(
                    Property::Fill(ItemId::positional(0)),
                    vec![
                        key(0, c(200, 40, 40), Ease::default()),
                        key(1200, c(0, 128, 0), Ease::default()),
                    ],
                ),
                track(
                    Property::TrimEnd(ItemId::positional(0)),
                    vec![
                        key(0, n(0.75), Ease::default()),
                        key(1200, n(1.0), Ease::default()),
                    ],
                ),
                track(
                    Property::StopColor {
                        fill: ItemId::positional(1),
                        stop: 1,
                    },
                    vec![
                        key(0, c(0, 0, 255), Ease::default()),
                        key(1200, c(0, 200, 0), Ease::default()),
                    ],
                ),
            ]),
        },
    ]))
    .expect("a timeline and a layer keyed on it");
    let res = Resolved::rebuild(&doc);
    let snap = snapshot(&doc, &res);
    let node = snap
        .nodes
        .iter()
        .find(|s| s.id == mover.to_wire())
        .expect("in the snapshot");
    // The fixture reached the state the golden is meant to hold.
    assert!(node.motion.is_some(), "the layer's motion");
    let json = serde_json::to_vec_pretty(&snap).expect("serialize snapshot");
    check_golden(
        "motion.json",
        &String::from_utf8(json).expect("snapshot is UTF-8"),
    );
}

/// Exporting the same document twice gives the same bytes, which separates a
/// changed writer from a non-deterministic one when a golden goes red.
#[test]
fn exporting_the_same_document_twice_gives_the_same_bytes() {
    let (doc, res) = golden_document();
    assert_eq!(
        svg(&doc, &res, doc.first_page(), None),
        svg(&doc, &res, doc.first_page(), None),
        "SVG is stable"
    );

    let a = serde_json::to_vec_pretty(&snapshot(&doc, &res)).unwrap();
    let b = serde_json::to_vec_pretty(&snapshot(&doc, &res)).unwrap();
    assert_eq!(a, b, "the snapshot is stable");

    // A second resolve, where an iteration order could leak in.
    let again = Resolved::rebuild(&doc);
    assert_eq!(
        svg(&doc, &res, doc.first_page(), None),
        svg(&doc, &again, doc.first_page(), None),
        "SVG does not depend on which rebuild produced the layout"
    );
}

/// Every kind and effect converts to a PDF in both text modes, and the same
/// document gives the same bytes, so a re-export does not churn a checked-in file.
#[test]
fn every_kind_converts_to_a_stable_pdf() {
    use mastik_core::ExportText;
    use mastik_export::pdf::pdf_of;
    let (doc, res) = golden_document();
    let page = [doc.first_page()];
    for text in [ExportText::Live, ExportText::Outlines] {
        let a = pdf_of(&doc, &res, &page, text).expect("the converter takes our SVG");
        assert!(a.pdf.starts_with(b"%PDF-"), "{text:?}");
        let b = pdf_of(&doc, &res, &page, text).expect("again");
        assert!(
            a.pdf == b.pdf,
            "{text:?} PDF bytes differ between two exports"
        );
    }
}

/// Every kind goes out as a Penpot file and a Sketch file whose readers take it
/// back whole: no layer left out as unknown or unreadable, every page there.
#[test]
fn every_kind_goes_out_to_penpot_and_sketch_and_back() {
    use rich::{Pictures, Zip};
    let (doc, res) = golden_document();
    let pages = doc.page_ids().count();
    let lost = ["Layers of an unknown kind", "Paths that could not be read"];

    let penpot = mastik_export::penpot::export(&doc, &res, "Golden").unwrap();
    let back = mastik_core::penpot_in::read(
        &mut Zip::of(penpot.bytes),
        &mut IdSource::new(0x51),
        &mut Pictures,
    )
    .expect("Penpot's reader takes it");
    assert_eq!(back.doc.page_ids().count(), pages);
    assert!(
        back.report.iter().all(|r| !lost.contains(&r.what)),
        "{:?}",
        back.report.iter().map(|r| r.what).collect::<Vec<_>>()
    );

    let sketch = crate::sketch_schema::export(&doc, &res, "Golden").unwrap();
    let back = mastik_core::sketch_in::read(
        &mut Zip::of(sketch.bytes),
        &mut IdSource::new(0x52),
        &mut Pictures,
    )
    .expect("Sketch's reader takes it");
    assert_eq!(back.doc.page_ids().count(), pages);
    assert!(
        back.report.iter().all(|r| !lost.contains(&r.what)),
        "{:?}",
        back.report.iter().map(|r| r.what).collect::<Vec<_>>()
    );
}
