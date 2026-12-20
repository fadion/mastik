//! Snapshot projection: schema completeness, serde round-trip, determinism.

use crate::{common, rich};
use mastik_core::item::keyed_by_position;
use mastik_export::snapshot::{Geometry, PaintSummary, Snapshot, snapshot};

/// The `moving` summary of the first fill of the layer named `name`.
fn moving_of(f: &rich::Fixture, name: &str) -> Option<mastik_export::snapshot::MovingSummary> {
    let id = rich::named(&f.doc, name);
    let snap = snapshot(&f.doc, &f.res);
    let n = snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
    match &n.fills[0].paint {
        PaintSummary::Image { moving, .. } => moving.clone(),
        other => panic!("not a picture: {other:?}"),
    }
}

/// A GIF's and a video's `moving` say their kind, frames, loop length and
/// poster; a one-frame GIF and a still have none.
///
/// flip: `moving` always `None` → fails at "a GIF moves"; `kind` always `gif`
/// → fails at "a video"; `frames` and `length` swapped → fails at "a GIF
/// moves".
#[test]
fn a_moving_picture_says_how_it_moves() {
    use mastik_export::snapshot::MovingSummary;
    let gif = rich::gif_board(0.1);
    assert_eq!(
        moving_of(&gif, "Board"),
        Some(MovingSummary {
            kind: "gif".into(),
            frames: 2,
            length: 0.2,
            poster: 0.1,
        }),
        "a GIF moves"
    );
    let video = rich::video_board(2.0);
    assert_eq!(
        moving_of(&video, "Board"),
        Some(MovingSummary {
            kind: "video".into(),
            frames: 4,
            length: 4.0,
            poster: 2.0,
        }),
        "a video"
    );

    // The GIF's bytes swapped for a one-frame GIF, then a PNG.
    let mut still = rich::gif_board(0.0);
    let id = mastik_core::ImageId("g".into());
    let one_frame = {
        let mut gif = Vec::new();
        let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
        let f = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 255]));
        enc.encode_frame(image::Frame::new(f)).unwrap();
        drop(enc);
        gif
    };
    let png = mastik_export::png::encode_rgba8(&[0, 255, 0, 255].repeat(4), 2, 2);
    for (bytes, format) in [
        (one_frame, mastik_core::ImageFormat::Gif),
        (png, mastik_core::ImageFormat::Png),
    ] {
        still
            .doc
            .apply(&mastik_core::Transaction(vec![
                mastik_core::Operation::RemoveImage { id: id.clone() },
                mastik_core::Operation::AddImage {
                    id: id.clone(),
                    entry: mastik_core::ImageEntry {
                        source: mastik_core::ImageSource::Embedded(bytes.into()),
                        format,
                        width: 2,
                        height: 2,
                    },
                },
            ]))
            .expect("the picture swapped");
        assert_eq!(moving_of(&still, "Board"), None, "{format:?} is still");
    }
}

/// A picture's read carries its turn, tile scale and stored crop, so writing it
/// back keeps them; an upright, unscaled, whole picture reads none of the three.
/// flip: the `Image` summary's `orient` always `None` → fails at "the turn".
#[test]
fn a_pictures_read_carries_its_turn_scale_and_crop() {
    let mut f = rich::gif_board(0.0);
    let id = rich::named(&f.doc, "Board");
    let read = |f: &rich::Fixture| {
        let snap = snapshot(&f.doc, &f.res);
        let n = snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
        match &n.fills[0].paint {
            PaintSummary::Image {
                orient,
                tile_scale,
                crop,
                ..
            } => (*orient, *tile_scale, crop.as_deref().copied()),
            other => panic!("not a picture: {other:?}"),
        }
    };
    assert_eq!(read(&f), (None, None, None), "at rest");
    let mut fills = f.doc.get(id).unwrap().paint().fills.clone();
    let Some(mastik_core::Brush::Image(mut img)) = fills[0].brush.literal().cloned() else {
        panic!("a picture")
    };
    img.image.orient = mastik_core::ImageOrient {
        quarters: 1,
        mirrored: true,
    };
    img.image.tile_scale = 0.5;
    img.image.crop = mastik_core::kurbo::Rect::new(0.0, 0.0, 0.5, 0.5);
    fills[0].brush = mastik_core::Brush::Image(img).into();
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetFills { id, fills },
        ]))
        .expect("the fill");
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let (orient, scale, crop) = read(&f);
    assert_eq!(
        orient.map(|o| (o.quarters, o.mirrored)),
        Some((1, true)),
        "the turn"
    );
    assert_eq!(scale, Some(0.5));
    assert_eq!(crop, Some([0.0, 0.0, 0.5, 0.5]));
}

#[test]
fn snapshot_covers_tree_and_kinds() {
    let f = common::fixture();
    let snap = snapshot(&f.doc, &f.res);

    assert_eq!(
        snap.snapshot_version,
        mastik_export::snapshot::SNAPSHOT_VERSION
    );
    // root + artboard + rect + ellipse + line + group + nested + path + text = 9
    assert_eq!(snap.nodes.len(), 9);

    let kinds: Vec<&str> = snap.nodes.iter().map(|n| n.kind.as_str()).collect();
    for expected in [
        "root", "artboard", "group", "rect", "ellipse", "line", "path", "text",
    ] {
        assert!(kinds.contains(&expected), "missing kind {expected}");
    }
}

#[test]
fn rect_snapshot_has_world_data_and_paint() {
    let f = common::fixture();
    let snap = snapshot(&f.doc, &f.res);
    let rect = snap
        .nodes
        .iter()
        .find(|n| n.id == wire(f.rect))
        .expect("rect present");

    // Geometry projected.
    assert!(matches!(
        rect.geometry,
        Geometry::Rect { corner_radii, .. }
            if corner_radii == mastik_core::kurbo::RoundedRectRadii::from_single_radius(6.0)
    ));
    // Fill summarized as a solid hex color.
    assert_eq!(rect.fills.len(), 1);
    assert!(
        matches!(&rect.fills[0].paint, PaintSummary::Solid { color, .. } if color == "#3c78dc")
    );
    assert_eq!(rect.strokes.len(), 1);
    // World transform = artboard(10,10)+rect(20,20) translation => e=30, f=30.
    assert_eq!(rect.world()[4], 30.0);
    assert_eq!(rect.world()[5], 30.0);
    // Membership: the rect belongs to the artboard.
    assert_eq!(rect.artboard, Some(wire(f.artboard)));
    // World bounds as `[x, y, w, h]`, the shape of every other MCP box.
    let b = f.res.world_bounds(f.rect).expect("the rect has bounds");
    assert_eq!(
        rect.world_bounds,
        Some([b.x0, b.y0, b.width(), b.height()]),
        "a width and height, not the far corner"
    );
}

/// Every kind the shared fixture lacks reads as itself: each boolean names its
/// operation, and the polygon, star, spiral, arc and slice give their own
/// numbers, rounded as the others are, and read back through JSON.
///
/// flip: `kind_name` swapping `boolean-subtract` and `boolean-intersect` →
/// fails at the booleans' kinds.
#[test]
fn snapshot_names_every_kind_and_its_numbers() {
    use mastik_core::kurbo::{Point, RoundedRectRadii, Size};
    use mastik_core::{BoolOp, Document, IdSource, NodeKind, Operation, Resolved, Transaction};
    let mut ids = IdSource::new(0x5A5B);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let rect = || NodeKind::Rect {
        size: Size::new(20.0, 20.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let mut ops = Vec::new();
    let mut count: std::collections::HashMap<mastik_core::NodeId, usize> = Default::default();
    let mut create = |id, parent, kind| {
        let index = count.entry(parent).or_default();
        ops.push(Operation::CreateNode {
            id,
            parent,
            index: *index,
            kind,
            transform: None,
            name: None,
        });
        *index += 1;
    };
    let shapes = [
        NodeKind::Polygon {
            size: Size::new(40.0, 30.0),
            sides: 6,
            corner_radius: 1.234_56,
            corner_smoothing: 0.0,
        },
        NodeKind::Star {
            size: Size::new(40.0, 40.0),
            points: 5,
            inner_ratio: 0.4,
            corner_radius: 2.0,
            corner_smoothing: 0.0,
        },
        NodeKind::Spiral {
            size: Size::new(30.0, 30.0),
            turns: 3.5,
        },
        NodeKind::Arc {
            end: Point::new(40.0, 0.0),
            sweep: 90.0,
        },
        NodeKind::Slice {
            size: Size::new(50.0, 30.0),
        },
    ];
    let shape_ids: Vec<_> = shapes.iter().map(|_| ids.mint()).collect();
    for (id, kind) in shape_ids.iter().zip(shapes) {
        create(*id, root, kind);
    }
    let ops_of = [
        BoolOp::Union,
        BoolOp::Subtract,
        BoolOp::Intersect,
        BoolOp::Exclude,
    ];
    let mut bools = Vec::new();
    for op in ops_of {
        let (b, x, y) = (ids.mint(), ids.mint(), ids.mint());
        create(b, root, NodeKind::Boolean { op });
        create(x, b, rect());
        create(y, b, rect());
        bools.push(b);
    }
    doc.apply(&Transaction(ops)).expect("every kind");
    let res = Resolved::rebuild(&doc);
    let snap = snapshot(&doc, &res);
    let entry = |id: mastik_core::NodeId| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();

    let kinds: Vec<&str> = bools.iter().map(|b| entry(*b).kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "boolean-union",
            "boolean-subtract",
            "boolean-intersect",
            "boolean-exclude"
        ]
    );
    let [polygon, star, spiral, arc, slice] = shape_ids[..] else {
        unreachable!()
    };
    assert_eq!(entry(polygon).kind, "polygon");
    assert_eq!(
        entry(polygon).geometry,
        Geometry::Polygon {
            width: 40.0,
            height: 30.0,
            sides: 6,
            corner_radius: 1.2346,
            corner_smoothing: 0.0,
        }
    );
    assert_eq!(entry(star).kind, "star");
    assert_eq!(
        entry(star).geometry,
        Geometry::Star {
            width: 40.0,
            height: 40.0,
            points: 5,
            inner_ratio: 0.4,
            corner_radius: 2.0,
            corner_smoothing: 0.0,
        }
    );
    assert_eq!(entry(spiral).kind, "spiral");
    assert_eq!(
        entry(spiral).geometry,
        Geometry::Spiral {
            width: 30.0,
            height: 30.0,
            turns: 3.5,
        }
    );
    assert_eq!(entry(arc).kind, "arc");
    assert_eq!(
        entry(arc).geometry,
        Geometry::Arc {
            end_x: 40.0,
            end_y: 0.0,
            sweep: 90.0,
        }
    );
    assert_eq!(entry(slice).kind, "slice");
    assert_eq!(
        entry(slice).geometry,
        Geometry::Slice {
            width: 50.0,
            height: 30.0,
        }
    );
    let back: Snapshot = serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
    assert_eq!(back, snap);
}

#[test]
fn snapshot_round_trips_through_json() {
    let f = common::fixture();
    let snap = snapshot(&f.doc, &f.res);
    let json = serde_json::to_string_pretty(&snap).unwrap();
    let back: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(snap, back);
}

/// A field away from its default is written and one at it is absent, and the
/// absent ones read back as their defaults.
/// flip: `mask_mode` written on every node → fails at the text's `mask_mode`.
#[test]
fn a_field_is_written_only_away_from_its_default() {
    use mastik_core::{MaskMode, Operation, Resolved, Transaction};
    let mut f = common::fixture();
    let id = f.rect;
    f.doc
        .apply(&Transaction(vec![
            Operation::SetVisible { id, visible: false },
            Operation::SetLocked { id, locked: true },
            Operation::SetProportionsLocked { id, locked: true },
            Operation::SetOpacity { id, opacity: 0.5 },
            Operation::SetMask { id, mask: true },
            Operation::SetMaskMode {
                id,
                mode: MaskMode::Alpha,
            },
            Operation::SetMaskInverted { id, inverted: true },
        ]))
        .expect("the rect away from every default");
    f.res = Resolved::rebuild(&f.doc);
    let snap = snapshot(&f.doc, &f.res);
    let value = serde_json::to_value(&snap).unwrap();
    let entry = |id: mastik_core::NodeId| {
        value["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == wire(id))
            .unwrap()
            .clone()
    };
    let rect = entry(f.rect);
    assert_eq!(rect["visible"], false, "{rect}");
    assert_eq!(rect["locked"], true);
    assert_eq!(rect["proportions_locked"], true);
    assert_eq!(rect["opacity"], 0.5);
    assert_eq!(rect["mask"], true);
    assert_eq!(rect["mask_mode"], "Alpha");
    assert_eq!(rect["mask_inverted"], true);
    let text = entry(f.text);
    for key in [
        "visible",
        "locked",
        "proportions_locked",
        "opacity",
        "mask",
        "mask_mode",
        "mask_inverted",
        "clip",
        "fills",
        "strokes",
        "children",
    ] {
        assert!(text.get(key).is_none(), "the text writes `{key}`: {text}");
    }
    let back: Snapshot = serde_json::from_value(value).unwrap();
    assert_eq!(back, snap, "an absent field reads back as its default");
}

#[test]
fn snapshot_is_deterministic() {
    let f = common::fixture();
    let a = serde_json::to_string(&snapshot(&f.doc, &f.res)).unwrap();
    let b = serde_json::to_string(&snapshot(&f.doc, &f.res)).unwrap();
    assert_eq!(a, b);
}

fn wire(id: mastik_core::NodeId) -> String {
    id.to_wire()
}

/// A text's line height, alignment and box, asserted as values on a default node
/// and on a centred, fixed-box one, since the fixture's defaults are what a
/// constant projection would answer.
/// flip: `paragraph` written as `ParagraphStyle::default()` → fails at the
/// non-default `paragraph.align`.
#[test]
fn text_snapshot_carries_the_full_style() {
    use mastik_core::{GeometryPatch, Operation, Resolved, TextSizing, Transaction};

    let mut f = common::fixture();
    let snap = mastik_export::snapshot(&f.doc, &f.res);
    let text = snap
        .nodes
        .iter()
        .find(|n| n.kind == "text")
        .expect("fixture has text");
    let id = text.id.clone();
    match &text.geometry {
        mastik_export::snapshot::Geometry::Text {
            line_height,
            letter_spacing,
            paragraph,
            sizing,
            ..
        } => {
            // The fixture's is `Length::Em(1.2)`.
            assert_eq!(line_height, "120%");
            assert_eq!(letter_spacing, &None, "absent at none");
            assert_eq!(paragraph.align, mastik_core::TextAlign::Start);
            assert_eq!(sizing, &mastik_export::snapshot::TextSizingSummary::Auto);
        }
        other => panic!("expected text geometry, got {other:?}"),
    }

    // The same node given a non-default alignment and a fixed box, so a constant
    // in place of either projection is visible.
    let node = mastik_core::NodeId::from_wire(&id)
        .expect("the snapshot's text id is the wire form of a real one");
    let paragraph = mastik_core::ParagraphStyle {
        align: mastik_core::TextAlign::Center,
        ..Default::default()
    };
    let style = match f.doc.get(node).expect("the text").kind() {
        mastik_core::NodeKind::Text { style, .. } => mastik_core::TextStyle {
            letter_spacing: mastik_core::Length::Px(-1.4),
            ..(**style).clone()
        },
        other => panic!("expected a text, got {other:?}"),
    };
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTextStyle {
                id: node,
                style,
                spans: None,
            },
            Operation::SetParagraphStyle {
                id: node,
                paragraph,
                spans: None,
            },
            Operation::SetGeometry {
                id: node,
                geometry: GeometryPatch::TextSizing(TextSizing::Fixed(
                    mastik_core::kurbo::Size::new(300.0, 80.0),
                )),
            },
        ]))
        .expect("centre it and give it a box");
    f.res = Resolved::rebuild(&f.doc);

    let snap = mastik_export::snapshot(&f.doc, &f.res);
    let text = snap
        .nodes
        .iter()
        .find(|n| n.kind == "text")
        .expect("still there");
    match &text.geometry {
        mastik_export::snapshot::Geometry::Text {
            paragraph,
            sizing,
            letter_spacing,
            ..
        } => {
            assert_eq!(
                letter_spacing.as_deref(),
                Some("-1.4px"),
                "tracking set is reported, as `get_tree` writes it"
            );
            assert_eq!(
                paragraph.align,
                mastik_core::TextAlign::Center,
                "a centred paragraph must report centred — a constant `start` \
                 tells an agent the heading is already left-aligned"
            );
            assert_eq!(
                sizing,
                &mastik_export::snapshot::TextSizingSummary::Fixed {
                    width: 300.0,
                    height: 80.0
                },
                "and a fixed box must report its size rather than `Auto`"
            );
        }
        other => panic!("expected text geometry, got {other:?}"),
    }
}

#[test]
fn gradients_are_described_not_just_flagged() {
    use mastik_core::Brush;
    use mastik_core::kurbo::Point;
    use mastik_core::peniko::{Color, Gradient};
    use mastik_core::{Fill, Operation, Resolved, Transaction};
    use mastik_export::snapshot::PaintSummary;

    let mut f = common::fixture();
    let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(10.0, 0.0)).with_stops([
        (0.0_f32, Color::from_rgba8(255, 0, 0, 255)),
        (1.0_f32, Color::from_rgba8(0, 255, 0, 255)),
    ]);
    f.doc
        .apply(&Transaction(vec![Operation::SetFills {
            id: f.rect,
            fills: keyed_by_position([Fill {
                brush: Brush::Gradient(gradient.into()).into(),
                visible: true,
            }]),
        }]))
        .unwrap();
    let res = Resolved::rebuild(&f.doc);
    let snap = mastik_export::snapshot(&f.doc, &res);

    let rect = snap
        .nodes
        .iter()
        .find(|n| n.id == f.rect.to_wire())
        .expect("rect present");
    match &rect.fills[0].paint {
        PaintSummary::Gradient {
            kind,
            opacity,
            stops,
            extend,
            smooth,
        } => {
            assert_eq!(*extend, None, "an untouched gradient pads");
            assert!(!smooth, "an untouched gradient mixes in sRGB");
            assert_eq!(kind, "linear");
            assert_eq!(stops.len(), 2);
            assert_eq!(stops[0].color, "#ff0000");
            assert_eq!(stops[1].color, "#00ff00");
            // The ramp's own multiplier, new in snapshot version 10 (§15 D767).
            // Destructured by name rather than with `..`, so the next field added
            // to this summary is a compile error here rather than a value that
            // silently never reaches an agent.
            assert_eq!(
                *opacity, 1.0,
                "an untouched gradient's ramp is fully opaque"
            );
        }
        other => panic!("expected a described gradient, got {other:?}"),
    }
}

#[test]
fn missing_fonts_are_reported_as_warnings() {
    use mastik_core::{NodeKind, Operation, Resolved, TextSizing, Transaction};
    use mastik_export::snapshot::Warning;

    let mut f = common::fixture();
    let NodeKind::Text { style, .. } = f.doc.get(f.text).unwrap().kind().clone() else {
        panic!("fixture text node");
    };
    let mut missing = style;
    missing.font_family = "Definitely Not Installed 9000".into();
    f.doc
        .apply(&Transaction(vec![Operation::SetTextStyle {
            id: f.text,
            style: *missing,
            spans: None,
        }]))
        .unwrap();
    let res = Resolved::rebuild(&f.doc);
    let snap = mastik_export::snapshot(&f.doc, &res);

    assert!(
        snap.warnings.iter().any(|w| matches!(
            w,
            Warning::MissingFont { node, family }
                if *node == f.text.to_wire() && family.contains("9000")
        )),
        "expected a missing-font warning, got {:?}",
        snap.warnings
    );
    let _ = TextSizing::Auto;
}

#[test]
fn a_document_with_available_fonts_warns_about_nothing() {
    let f = common::fixture();
    let snap = mastik_export::snapshot(&f.doc, &f.res);
    assert!(
        snap.warnings.is_empty(),
        "bundled Inter should resolve: {:?}",
        snap.warnings
    );
}

/// **The snapshot says *which* picture, not just that there is one.** A bare
/// `Image` variant cannot answer the first question anyone asks about a
/// photograph in a document, and the id is its content hash, so it doubles as
/// "these two fills are the same file" (§7.1, §15 D185). Its pixel size says
/// what aspect `fit` and `crop` keep.
#[test]
fn an_image_fill_is_summarised_by_its_id_and_its_framing_mode() {
    use mastik_core::{
        Fill, ImageEntry, ImageFit, ImageFormat, ImageId, ImageRef, ImageSource, Operation,
        Resolved, Transaction,
    };
    let mut f = common::fixture();
    let id = ImageId("hash-of-the-bytes".into());
    f.doc
        .apply(&Transaction(vec![
            Operation::AddImage {
                id: id.clone(),
                entry: ImageEntry {
                    source: ImageSource::Embedded(vec![1, 2, 3].into()),
                    format: ImageFormat::Png,
                    width: 300,
                    height: 200,
                },
            },
            Operation::SetFills {
                id: f.rect,
                fills: keyed_by_position([Fill {
                    brush: mastik_core::Brush::Image(mastik_core::ImageBrush {
                        image: ImageRef {
                            fit: ImageFit::Tile,
                            ..ImageRef::new(id)
                        },
                        sampler: Default::default(),
                    })
                    .into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("give the rect a picture");
    f.res = Resolved::rebuild(&f.doc);

    let json = serde_json::to_string(&snapshot(&f.doc, &f.res)).expect("serialise");
    assert!(
        json.contains(
            r#""type":"Image","id":"hash-of-the-bytes","pixel_size":[300,200],"fit":"tile""#
        ),
        "the summary has to name the file, its size and how it sits: {json}"
    );
}

/// **An adjusted picture says which sliders moved, and an untouched one says
/// nothing at all.**
///
/// Both halves are the claim. An agent asked "why is this photograph so dark"
/// needs the exposure to be in the summary at all; and seven zeroes on every
/// picture in a document would be seven fields to read past on the overwhelming
/// majority, which carry none — so the untouched case has to stay byte-identical
/// to what version 4 wrote.
#[test]
fn an_adjusted_picture_summarises_only_the_sliders_that_moved() {
    use mastik_core::{
        Fill, ImageAdjust, ImageEntry, ImageFormat, ImageId, ImageRef, ImageSource, Operation,
        Resolved, Transaction,
    };
    let picture = |adjust: ImageAdjust| {
        let mut f = common::fixture();
        let id = ImageId("hash-of-the-bytes".into());
        f.doc
            .apply(&Transaction(vec![
                Operation::AddImage {
                    id: id.clone(),
                    entry: ImageEntry {
                        source: ImageSource::Embedded(vec![1, 2, 3].into()),
                        format: ImageFormat::Png,
                        width: 200,
                        height: 200,
                    },
                },
                Operation::SetFills {
                    id: f.rect,
                    fills: keyed_by_position([Fill {
                        brush: mastik_core::Brush::Image(mastik_core::ImageBrush {
                            image: ImageRef {
                                adjust,
                                ..ImageRef::new(id)
                            },
                            sampler: Default::default(),
                        })
                        .into(),
                        visible: true,
                    }]),
                },
            ]))
            .expect("give the rect a picture");
        f.res = Resolved::rebuild(&f.doc);
        serde_json::to_string(&snapshot(&f.doc, &f.res)).expect("serialise")
    };

    let untouched = picture(ImageAdjust::NEUTRAL);
    assert!(
        !untouched.contains("adjust"),
        "an untouched picture must carry no adjustment key: {untouched}"
    );

    let moved = picture(ImageAdjust {
        exposure: -0.5,
        saturation: 0.25,
        ..ImageAdjust::NEUTRAL
    });
    assert!(
        moved.contains(r#""adjust":{"exposure":-0.5,"saturation":0.25}"#),
        "the two moved sliders and only those, in the model's own units: {moved}"
    );
    assert!(
        !moved.contains("duotone"),
        "duotone's colours are absent while it draws nothing: {moved}"
    );

    let duo = picture(ImageAdjust {
        duotone: 0.5,
        ..ImageAdjust::NEUTRAL
    });
    assert!(
        duo.contains(r##""duotone":["#23215c","#f7b267"]"##),
        "a duotone names the two colours it maps onto: {duo}"
    );
}

/// **The projection must not describe a shadowed layer as an unshadowed one.**
///
/// A reader of this file cannot tell "no effects" from "effects this writer does
/// not know about", so the absence of the key has to mean the first — which makes
/// its *presence* the thing worth pinning, and the numbers with it.
///
/// The authored radius, not the gaussian deviation: a caller setting `blur` back
/// would otherwise halve it every round trip. And the opacity split out of the
/// colour, exactly as a solid fill's is, so a reader meets one convention.
#[test]
fn the_snapshot_carries_a_layers_effects_in_the_units_the_panel_shows() {
    use mastik_core::kurbo::Vec2;
    use mastik_core::{Effect, EffectKind, Operation, Resolved, Shadow, Transaction};

    let mut f = common::fixture();
    let plain = serde_json::to_string(&snapshot(&f.doc, &f.res)).unwrap();
    assert!(
        !plain.contains("effects"),
        "a document with no effect carries no key: {plain}"
    );

    f.doc
        .apply(&Transaction(vec![Operation::SetEffects {
            id: f.rect,
            effects: keyed_by_position([
                Effect::new(EffectKind::DropShadow(Shadow {
                    offset: Vec2::new(0.0, 4.0),
                    blur: 12.0,
                    spread: 1.5,
                    color: mastik_core::peniko::Color::from_rgba8(0, 0, 0, 102),
                    blend: mastik_core::BlendMode::Normal,
                })),
                // Hidden, so the filter that keeps it out is exercised alongside.
                Effect {
                    kind: EffectKind::layer_blur(9.0),
                    visible: false,
                    vars: Default::default(),
                },
            ]),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = serde_json::to_string(&snapshot(&f.doc, &f.res)).unwrap();

    assert!(
        out.contains(r#""kind":"DropShadow""#),
        "named, not numbered"
    );
    assert!(
        out.contains(r#""blur":12.0"#),
        "the authored radius, not the deviation of 6: {out}"
    );
    assert!(out.contains(r#""spread":1.5"#));
    assert!(
        out.contains(r#""opacity":0.4"#),
        "the colour's alpha, split out like a fill's: {out}"
    );
    assert!(
        !out.contains("LayerBlur"),
        "and the hidden entry is filtered out, as a hidden fill is: {out}"
    );
}

/// A progressive blur reads its ramp as the MCP writes it: the end radius, the
/// angle and the ease, with the ends left out where the angle places them.
/// flip: `ramp_summary` writing the ends always → fails at the framed shape.
#[test]
fn the_snapshot_reads_a_ramp_as_its_angle() {
    use mastik_core::{Effect, EffectKind, Operation, Resolved, Transaction};
    let mut f = common::fixture();
    f.doc
        .apply(&Transaction(vec![Operation::SetEffects {
            id: f.rect,
            effects: keyed_by_position([Effect::new(EffectKind::BackgroundBlur {
                radius: 24.0,
                ramp: Some(mastik_core::BlurRamp::down(0.0)),
            })]),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let v = serde_json::to_value(snapshot(&f.doc, &f.res)).unwrap();
    let rect = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == f.rect.to_wire())
        .unwrap();
    assert_eq!(rect["effects"][0]["blur"], 24.0);
    assert_eq!(
        rect["effects"][0]["ramp"],
        serde_json::json!({ "end": 0.0, "angle": 90.0, "ease": "smooth" })
    );
}

/// **A pivot reaches the snapshot as a resolved point, and a node that has not
/// moved its pivot carries no key at all** — §15 D651.
///
/// 🚨 **`pivot` was the one field of the MCP surface with no test and no golden.**
/// Every other schema addition since version 4 has both halves covered —
/// `Image`/`fit`/`alpha`, `adjust`, `effects` — and `pivot` had neither: no reader
/// outside `snapshot.rs` workspace-wide, and `golden_document()` set no pivot on
/// any of its **fourteen** nodes, so `json_snapshot_matches_its_golden` was silent
/// about it. **Past tense from §15 D658**, which gave the fixture a
/// `Normalized(0.25, 0.75)` pivot on the ellipse; the golden now watches this
/// field, and this test is what says what the number means.
///
/// **It is also the only field in `node_snapshot` that *derives* rather than
/// projects.** The others read the node; this one measures
/// `mastik_core::query::local_box` and resolves the model's fraction-or-point enum
/// against it through `geometry::pivot_point`, which is what the field's own doc
/// promises (*"reported as the resolved point rather than as the model's
/// fraction-or-point enum"*). So the two `Pivot` variants have to be asserted
/// separately: a `Local` point passes through and a `Normalized` fraction does
/// not, and only the second can be wrong.
///
/// ⚠️ **The fourth case pins a rough edge rather than a bug.** `local_box` is
/// `None` for a node it cannot measure — an empty `Group` falls through to a child
/// union that is `None` — and the writer's `unwrap_or_default()` makes that
/// `Rect::ZERO`, so a *fractional* pivot on an empty group resolves against a zero
/// box and is reported as `[0, 0]` whatever the fraction says. It is recorded here
/// because it is the one input that makes the derivation observable, not because
/// it is reachable: nothing in the UI sets a pivot on an empty group.
///
/// ⚠️ **Flip run, twice, and the predicted site was right both times** — the
/// `Normalized` assertion. `pivot: node.pivot().map(|_| [0.0, 0.0])` fails there
/// at `[0, 0]` against `[80, 40]`, and leaves the *absent* assertion green, which
/// is why that one is asserted at all. Replacing `geometry::pivot_point`'s
/// `Normalized` arm with `local.center()` — the plausible wrong version, since
/// `None` already means the centre — fails the same assertion at `[40, 20]` and
/// leaves `Local` green.
#[test]
fn a_pivot_is_reported_as_a_point_and_only_when_it_has_been_moved() {
    use mastik_core::kurbo::{Point, Vec2};
    use mastik_core::{IdSource, NodeKind, Operation, Pivot, Resolved, Transaction};

    let pivot_of = |snap: &Snapshot, id: mastik_core::NodeId| -> Option<[f64; 2]> {
        snap.nodes
            .iter()
            .find(|n| n.id == wire(id))
            .unwrap_or_else(|| panic!("{} is in the snapshot", wire(id)))
            .pivot
    };

    // The snapshot of the fixture's 80x40 rect with `pivot` set to `p`.
    let rect_pivot = |p: Option<Pivot>| -> Option<[f64; 2]> {
        let mut f = common::fixture();
        f.doc
            .apply(&Transaction(vec![Operation::SetPivot {
                id: f.rect,
                pivot: p,
            }]))
            .expect("a pivot on a rect");
        f.res = Resolved::rebuild(&f.doc);
        pivot_of(&snapshot(&f.doc, &f.res), f.rect)
    };

    // The fixture: a rect that has never had its pivot moved says nothing, and
    // the key is absent from the JSON rather than present and null.
    let f = common::fixture();
    let untouched = snapshot(&f.doc, &f.res);
    assert_eq!(
        pivot_of(&untouched, f.rect),
        None,
        "a node on its own centre carries no pivot"
    );
    let json = serde_json::to_string(&untouched).expect("serialise");
    assert!(
        !json.contains("\"pivot\""),
        "and the key is absent rather than null — every document in the world \
         would carry it otherwise: {json}"
    );

    // A fraction is resolved against the node's own box. `(1, 1)` is its
    // bottom-right, and the rect is 80 x 40.
    assert_eq!(
        rect_pivot(Some(Pivot::Normalized(Vec2::new(1.0, 1.0)))),
        Some([80.0, 40.0]),
        "a normalized pivot is reported as the point it resolves to"
    );
    // A point is already in local space and passes through.
    assert_eq!(
        rect_pivot(Some(Pivot::Local(Point::new(7.0, 9.0)))),
        Some([7.0, 9.0]),
        "a local pivot is reported as itself"
    );

    // The rough edge: an empty group has no measurable box, so a fraction
    // resolves against `Rect::ZERO`.
    let mut f = common::fixture();
    let mut ids = IdSource::new(0x9147);
    let empty = ids.mint();
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: empty,
                parent: f.artboard,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::SetPivot {
                id: empty,
                pivot: Some(Pivot::Normalized(Vec2::new(1.0, 1.0))),
            },
        ]))
        .expect("an empty group with a fractional pivot");
    f.res = Resolved::rebuild(&f.doc);
    assert_eq!(
        pivot_of(&snapshot(&f.doc, &f.res), empty),
        Some([0.0, 0.0]),
        "a fraction of a box that cannot be measured is a fraction of zero — \
         recorded, not endorsed"
    );
}

/// **A rotated layer's transforms and bounds are written at four places**
/// (§15 D972): a 30° rotation's `sin` and `cos` are where a
/// platform's maths library can differ in the last digit, and the golden is a
/// byte comparison on three of them.
///
/// **Flip-check, run**: `round4` returning `v` unchanged fails on the rect's
/// `local_transform`, whose `cos 30°` prints as `0.8660254037844387`.
#[test]
fn a_rotated_layers_numbers_are_written_at_four_places() {
    use mastik_core::{Operation, Resolved, Transaction};
    let mut f = common::fixture();
    let turned = mastik_core::kurbo::Affine::translate((20.0, 20.0))
        * mastik_core::kurbo::Affine::rotate(30f64.to_radians());
    f.doc
        .apply(&Transaction(vec![Operation::SetTransform {
            id: f.rect,
            transform: turned,
        }]))
        .expect("rotate the rect");
    f.res = Resolved::rebuild(&f.doc);
    let snap = snapshot(&f.doc, &f.res);
    let rect = snap.nodes.iter().find(|n| n.id == wire(f.rect)).unwrap();
    assert!(rect.local_transform[1] != 0.0, "the fixture is rotated");
    let places = |v: f64| {
        let s = serde_json::to_string(&v).unwrap();
        s.split_once('.').map_or(0, |(_, frac)| frac.len())
    };
    for node in &snap.nodes {
        let numbers = node
            .local_transform
            .iter()
            .chain(node.world_transform.iter().flatten())
            .chain(node.world_bounds.iter().flatten());
        for &v in numbers {
            assert!(places(v) <= 4, "{} writes {v}", node.id);
        }
    }
}

/// **The snapshot reports a bound field's drawn value, in the mode in force**
/// (D1037 premise (v)): the artboard set to mode B, the rect's fill, corners
/// and visibility and the text's content each bound — the rect blue, its
/// corners 12, the text *Beta*; then the rect hidden by its variable.
///
/// flips: `node_snapshot` reading the stored brush → fails *"B's blue"*;
/// reading `node.visible()` → fails *"hidden by its variable"*.
#[test]
fn a_bound_field_reports_its_drawn_value() {
    use mastik_core::{Cell, Mode, Operation, Transaction, VarKind, Variable};
    let mut f = common::fixture();
    let mut ids = mastik_core::IdSource::new(0xB1);
    let (a, b) = (ids.mint_mode(), ids.mint_mode());
    let [colour, radius, label, shown] = [(); 4].map(|_| ids.mint_var());
    let var =
        |id, name: &str, kind, cells: [(mastik_core::ModeId, Cell); 2]| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind,
                cells: cells.into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
    let red = mastik_core::peniko::Color::from_rgba8(255, 0, 0, 255);
    let blue = mastik_core::peniko::Color::from_rgba8(0, 0, 255, 255);
    let mode = |id, name: &str, index| Operation::AddMode {
        collection: mastik_core::variable::CollectionId::FIRST,
        mode: Mode {
            id,
            name: name.into(),
        },
        index,
        cells: vec![],
    };
    f.doc
        .apply(&Transaction(vec![
            mode(a, "A", 0),
            mode(b, "B", 1),
            var(
                colour,
                "c",
                VarKind::Color,
                [(a, Cell::Color(red)), (b, Cell::Color(blue))],
            ),
            var(
                radius,
                "r",
                VarKind::Number,
                [(a, Cell::Number(4.0)), (b, Cell::Number(12.0))],
            ),
            var(
                label,
                "l",
                VarKind::String,
                [
                    (a, Cell::String("Alpha".into())),
                    (b, Cell::String("Beta".into())),
                ],
            ),
            var(
                shown,
                "s",
                VarKind::Boolean,
                [(a, Cell::Boolean(true)), (b, Cell::Boolean(false))],
            ),
            Operation::SetModes {
                id: f.artboard,
                modes: vec![b],
            },
        ]))
        .unwrap();
    let mut ops = mastik_core::build::bind_brush_at_all(
        &f.doc,
        &[f.rect],
        mastik_core::PaintTarget::Fill,
        0,
        colour,
    )
    .0;
    ops.extend(mastik_core::build::bind_corners_ops(
        &f.doc,
        f.rect,
        [Some(radius); 4],
    ));
    ops.extend(mastik_core::build::bind_text_ops(
        &f.doc,
        f.text,
        mastik_core::variable::text_vars_at(mastik_core::variable::TEXT_CONTENT, label),
    ));
    f.doc.apply(&Transaction(ops)).unwrap();
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let snap = snapshot(&f.doc, &res);
    let node = |id| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
    let rect = node(f.rect);
    assert!(
        matches!(&rect.fills[0].paint, PaintSummary::Solid { color, .. } if color == "#0000ff"),
        "B's blue: {:?}",
        rect.fills[0]
    );
    assert!(matches!(
        rect.geometry,
        Geometry::Rect { corner_radii, .. } if corner_radii.top_left == 12.0
    ));
    assert!(matches!(
        &node(f.text).geometry,
        Geometry::Text { content, .. } if content == "Beta"
    ));
    assert!(rect.visible, "the fixture: shown before its binding");

    let bind = mastik_core::build::bind_visible_ops(&f.doc, f.rect, shown);
    f.doc.apply(&Transaction(bind)).unwrap();
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let snap = snapshot(&f.doc, &res);
    let rect = snap.nodes.iter().find(|n| n.id == wire(f.rect)).unwrap();
    assert!(!rect.visible, "hidden by its variable");
}

/// A chart frame carries its description — kind, variant, header, row count,
/// mapping and series, each with its dash and point when its own, its options,
/// references and highlight with colours as hex — and every part under it its
/// role; nothing else does.
///
/// flip: `node_snapshot` leaving `role` out → fails at "every part has its role";
/// `chart_summary` writing references in the model's shape → fails at "a
/// reference's colour as hex".
#[test]
fn a_chart_reports_its_description_and_its_parts_their_roles() {
    use mastik_core::chart::{Chart, ChartKind, ColumnId, SeriesStyle, Stacking};
    use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
    use mastik_core::{Document, IdSource, NodeKind, Operation, Resolved, Transaction};
    let mut ids = IdSource::new(0xC8);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let frame = ids.mint();
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.stacking = Stacking::Stacked;
    chart.options.below_zero =
        Some(mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgb8(0xff, 0, 0)).into());
    chart.series.push(SeriesStyle {
        column: ColumnId(2),
        fill: Some(
            mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgb8(0x11, 0x22, 0x33))
                .into(),
        ),
        visible: false,
        dash: mastik_core::chart::Dash::Dashed,
        point: Some(mastik_core::chart::PointShape::Square),
    });
    chart.references.push(mastik_core::chart::Reference {
        id: 7,
        colour: mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgb8(0, 0xff, 0)).into(),
        ..Default::default()
    });
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(480.0, 280.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: Some("Sales".into()),
        },
        Operation::SetChart {
            id: frame,
            chart: Some(Box::new(chart)),
        },
    ]))
    .unwrap();
    let res = Resolved::settled(&mut doc);
    let snap = snapshot(&doc, &res);
    let me = snap.nodes.iter().find(|n| n.id == wire(frame)).unwrap();
    let c = me.chart.as_ref().expect("the frame carries its chart");
    assert_eq!(me.role, None);
    assert_eq!(
        (c.kind.as_str(), c.variant.as_deref()),
        ("Column", Some("Stacked"))
    );
    let header: Vec<&str> = c.columns.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(header, ["Category", "Revenue", "Costs", "Profit"]);
    assert_eq!(
        c.columns.iter().map(|x| x.numeric).collect::<Vec<_>>(),
        [false, true, true, true]
    );
    assert_eq!(c.rows, 6);
    assert_eq!(c.mapping.category, Some(ColumnId(0)));
    assert_eq!(c.series.len(), 3);
    assert!(
        c.series[0].visible
            && c.series[0].fill.is_none()
            && c.series[0].dash.is_none()
            && c.series[0].point.is_none(),
        "{:?}",
        c.series[0]
    );
    assert!(!c.series[1].visible);
    assert_eq!(
        (c.series[1].dash, c.series[1].point),
        (
            Some(mastik_core::chart::Dash::Dashed),
            Some(mastik_core::chart::PointShape::Square)
        ),
        "its dash and point"
    );
    assert!(
        matches!(&c.series[1].fill, Some(PaintSummary::Solid { color, .. }) if color == "#112233"),
        "{:?}",
        c.series[1]
    );
    assert!(!c.linked);
    assert_eq!(
        c.references
            .iter()
            .map(|r| r["id"].as_u64())
            .collect::<Vec<_>>(),
        [Some(7)],
        "references read back"
    );
    assert_eq!(
        c.references[0]["colour"], "#00ff00",
        "a reference's colour as hex"
    );
    assert_eq!(c.highlight, None, "no highlight, no key");
    let options = c
        .options
        .as_ref()
        .expect("a stacked chart's options differ");
    assert_eq!(
        options["bars"]["stacking"], "Stacked",
        "options read back: {options}"
    );
    assert!(
        options.get("padding").is_none(),
        "only what differs: {options}"
    );
    assert_eq!(options["below_zero"], "#ff0000", "a colour as hex");
    assert_eq!(
        Some(options),
        mastik_core::verbs::chart_value(&doc, frame)
            .as_ref()
            .and_then(|v| v.get("options")),
        "as a script's `chart.options` reads them"
    );

    let parts = &doc.get(frame).unwrap().chart().unwrap().parts;
    assert!(parts.len() > 10, "the fixture settled: {}", parts.len());
    for (k, id) in parts {
        let n = snap.nodes.iter().find(|n| n.id == wire(*id)).unwrap();
        let role = serde_json::to_value(k.role).unwrap();
        assert_eq!(n.role.as_deref(), role.as_str(), "every part has its role");
        assert!(n.chart.is_none());
    }
    assert!(
        snap.nodes
            .iter()
            .any(|n| n.role.as_deref() == Some("Bar") && n.name == "Revenue · Jan"),
        "a column reads as a bar"
    );
    let back: Snapshot = serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
    assert_eq!(snap, back);

    let mut lit = doc.get(frame).unwrap().chart().unwrap().clone();
    lit.highlight.target = mastik_core::chart::Highlighted::Series(vec!["Revenue".into()]);
    lit.highlight.muted =
        Some(mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgb8(0, 0, 0xff)).into());
    doc.apply(&Transaction(vec![Operation::SetChart {
        id: frame,
        chart: Some(Box::new(lit)),
    }]))
    .unwrap();
    let res = Resolved::settled(&mut doc);
    let snap = snapshot(&doc, &res);
    let me = snap.nodes.iter().find(|n| n.id == wire(frame)).unwrap();
    let h = me.chart.as_ref().and_then(|c| c.highlight.as_ref());
    assert_eq!(
        h.map(|h| &h["muted"]),
        Some(&serde_json::Value::from("#0000ff")),
        "a highlight's colour as hex: {h:?}"
    );
}

/// A node's HTML element is its tag, and its address is written only while it
/// is a Link: a text set back to a heading keeps its address in the model, and
/// the snapshot leaves it out.
/// flip: `node_snapshot` writing `href` whatever the element → fails at "the
/// heading's address".
#[test]
fn an_element_is_its_tag_and_only_a_link_has_an_address() {
    use mastik_core::element::HtmlElement;
    use mastik_core::{Operation, Transaction};
    let mut f = common::fixture();
    f.doc
        .apply(&Transaction(vec![
            Operation::SetElement {
                id: f.artboard,
                element: Some(HtmlElement::Nav),
            },
            Operation::SetElement {
                id: f.text,
                element: Some(HtmlElement::Link),
            },
            Operation::SetHref {
                id: f.text,
                href: "/go".into(),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let node = |snap: &Snapshot, id| snap.nodes.iter().find(|n| n.id == wire(id)).cloned();
    let snap = snapshot(&f.doc, &f.res);
    let (board, text, rect) = (
        node(&snap, f.artboard).unwrap(),
        node(&snap, f.text).unwrap(),
        node(&snap, f.rect).unwrap(),
    );
    assert_eq!(
        (board.element.as_deref(), board.href.as_deref()),
        (Some("nav"), None)
    );
    assert_eq!(
        (text.element.as_deref(), text.href.as_deref()),
        (Some("a"), Some("/go")),
        "the link"
    );
    assert_eq!((rect.element, rect.href), (None, None), "no element");
    let json = serde_json::to_value(&snap).unwrap();
    let rect_json = json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == wire(f.rect))
        .unwrap();
    assert!(
        rect_json.get("element").is_none() && rect_json.get("href").is_none(),
        "absent, not null: {rect_json}"
    );

    f.doc
        .apply(&Transaction(vec![Operation::SetElement {
            id: f.text,
            element: Some(HtmlElement::H1),
        }]))
        .unwrap();
    assert_eq!(
        f.doc.get(f.text).unwrap().href(),
        "/go",
        "the fixture keeps it"
    );
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let snap = snapshot(&f.doc, &f.res);
    let text = node(&snap, f.text).unwrap();
    assert_eq!(
        (text.element.as_deref(), text.href.as_deref()),
        (Some("h1"), None),
        "the heading's address"
    );
}

/// The layout reads report a flex frame's gap as its variable draws it, an
/// item's grow and a pinned layer's insets, each in the shape its write tool
/// takes, and stay absent on a layer with none.
/// flip: `display` read from `Node::display` → fails at the drawn gap.
#[test]
fn layout_reads_report_display_item_and_insets() {
    use mastik_core::container::{Display, Flex, LayoutItem};
    use mastik_core::variable::{Cell, CollectionId, Mode, VarKind, Variable};
    use mastik_core::{IdSource, Insets, LengthPct, Operation, Transaction};

    let mut f = common::fixture();
    let mut ids = IdSource::new(0x7777);
    let (mode, gap) = (ids.mint_mode(), ids.mint_var());
    f.doc
        .apply(&Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "A".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: gap,
                    name: "gap".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(12.0))].into_iter().collect(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetDisplay {
                id: f.artboard,
                display: Some(Display::Flex(Flex {
                    row_gap: 3.0,
                    ..Flex::default()
                })),
            },
            Operation::SetLayoutItem {
                id: f.rect,
                item: LayoutItem {
                    grow: 1.0,
                    ..LayoutItem::default()
                },
            },
            Operation::SetInsets {
                id: f.text,
                insets: Insets {
                    top: Some(LengthPct::Px(8.0)),
                    ..Insets::default()
                },
            },
        ]))
        .expect("lay the frame out");
    let bind = mastik_core::build::bind_spacing_ops(
        &f.doc,
        f.artboard,
        [Some(gap), None, None, None, None, None],
    );
    f.doc
        .apply(&Transaction(bind))
        .expect("bind the column gap");
    f.res = mastik_core::Resolved::rebuild(&f.doc);

    let snap = snapshot(&f.doc, &f.res);
    let at = |id: mastik_core::NodeId| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
    match &at(f.artboard).display {
        Some(Display::Flex(flex)) => {
            assert_eq!(flex.column_gap, 12.0, "the bound gap as drawn");
            assert_eq!(flex.row_gap, 3.0, "the literal gap kept");
        }
        other => panic!("the frame's flex layout, got {other:?}"),
    }
    assert_eq!(at(f.rect).item.map(|i| i.grow), Some(1.0));
    assert_eq!(
        at(f.text).insets.and_then(|i| i.top),
        Some(LengthPct::Px(8.0))
    );
    let ellipse = snap.nodes.iter().find(|n| n.kind == "ellipse").unwrap();
    assert!(
        ellipse.display.is_none() && ellipse.item.is_none() && ellipse.insets.is_none(),
        "absent on a layer with no layout"
    );
    let back: Snapshot = serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
    assert_eq!(back, snap, "the layout fields round-trip");
}

/// A layer reports what it is bound to — variables by `bind_variable`'s field,
/// styles by slot, the modes it sets — its part in a component, and each fill's
/// and stroke's place in its whole list past a hidden one.
/// flip: `component_summary` without its instance-root test → fails at the
/// copy's role.
#[test]
fn bindings_styles_modes_and_component_links_are_reported() {
    use mastik_core::build::BoundField;
    use mastik_core::kurbo::Affine;
    use mastik_core::style::{Style, StyleValue};
    use mastik_core::variable::{Cell, CollectionId, Mode, VarKind, Variable};
    use mastik_core::{Brush, Fill, IdSource, Operation, Transaction};

    let mut f = common::fixture();
    let mut ids = IdSource::new(0x8888);
    let (mode, half, style) = (ids.mint_mode(), ids.mint_var(), ids.mint_style());
    let (copy_frame, copy_rect) = (ids.mint(), ids.mint());
    let solid = |r| Fill {
        brush: Brush::Solid(mastik_core::peniko::Color::from_rgba8(r, 0, 0, 255)).into(),
        visible: true,
    };
    let rect = f.doc.get(f.rect).unwrap();
    let rect_kind = rect.kind().clone();
    let mut fills = rect.paint().fills.clone();
    fills.insert(
        0,
        mastik_core::Keyed {
            id: mastik_core::ItemId(ids.mint()),
            value: Fill {
                visible: false,
                ..solid(9)
            },
        },
    );
    let page = f.doc.first_page();
    f.doc
        .apply(&Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "A".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: half,
                    name: "half".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(50.0))].into_iter().collect(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::AddStyle {
                style: Style {
                    id: style,
                    name: "Ink".into(),
                    value: StyleValue::Fills(keyed_by_position([solid(200)])),
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetFills { id: f.rect, fills },
            Operation::SetOpacityVar {
                id: f.rect,
                var: Some(half),
            },
            Operation::SetModes {
                id: f.artboard,
                modes: vec![mode],
            },
            Operation::SetComponent {
                id: f.artboard,
                component: true,
            },
            Operation::CreateNode {
                id: copy_frame,
                parent: page,
                index: 1,
                kind: f.doc.get(f.artboard).unwrap().kind().clone(),
                transform: Some(Affine::translate((600.0, 0.0))),
                name: None,
            },
            Operation::CreateNode {
                id: copy_rect,
                parent: copy_frame,
                index: 0,
                kind: rect_kind,
                transform: None,
                name: None,
            },
            Operation::SetLink {
                id: copy_frame,
                link: Some(f.artboard),
            },
            Operation::SetLink {
                id: copy_rect,
                link: Some(f.rect),
            },
        ]))
        .expect("bind, style and copy");
    f.doc
        .apply(&Transaction(vec![Operation::SetFillStyle {
            id: f.text,
            style: Some(style),
        }]))
        .expect("style a fill");
    f.res = mastik_core::Resolved::rebuild(&f.doc);

    let snap = snapshot(&f.doc, &f.res);
    let at = |id: mastik_core::NodeId| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
    let rect = at(f.rect);
    assert!(
        rect.bindings
            .iter()
            .any(|b| b.field == BoundField::Opacity && b.variable == half),
        "the opacity's variable, got {:?}",
        rect.bindings
    );
    assert_eq!(rect.opacity, 0.5, "and its drawn value");
    assert_eq!(
        rect.fills.iter().map(|f| f.index).collect::<Vec<_>>(),
        vec![1],
        "the shown fill sits above a hidden one"
    );
    assert_eq!(rect.strokes[0].index, 0);
    assert_eq!(at(f.artboard).modes, vec![mode.0.to_wire()]);

    let role = |id| at(id).component.as_ref().map(|c| c.role.as_str());
    assert_eq!(role(f.artboard), Some("main"));
    assert_eq!(role(copy_frame), Some("instance"));
    assert_eq!(role(copy_rect), Some("copy"));
    assert_eq!(role(f.text), None, "the main's own child is no copy");
    let instance = at(copy_frame).component.as_ref().unwrap();
    assert_eq!(instance.main.as_deref(), Some(wire(f.artboard).as_str()));
    let copy = at(copy_rect).component.as_ref().unwrap();
    assert_eq!(copy.source.as_deref(), Some(wire(f.rect).as_str()));
    assert_eq!(copy.main, None, "only an instance's root names its main");

    assert_eq!(at(f.text).styles.map(|s| s.fills), Some(Some(style)));
    let back: Snapshot = serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
    assert_eq!(back, snap, "the new fields round-trip");
}

/// A layer its insets stretch reports its authored transform and size beside the
/// used ones; a layer drawn as authored reports none.
/// flip: `specified` comparing the used geometry with itself → fails at the
/// authored width.
#[test]
fn a_stretched_layer_reports_its_specified_values() {
    use mastik_core::{Insets, LengthPct, Operation, Transaction};
    use mastik_export::snapshot::Specified;
    let mut f = common::fixture();
    let stored = match f.doc.get(f.rect).unwrap().kind() {
        mastik_core::NodeKind::Rect { size, .. } => size.width,
        other => panic!("the fixture's rect is a {other:?}"),
    };
    let frame = match f.doc.get(f.artboard).unwrap().kind() {
        mastik_core::NodeKind::Artboard { size, .. } => size.width,
        other => panic!("the fixture's artboard is a {other:?}"),
    };
    assert_ne!(stored, frame - 20.0, "the stretch must change the width");
    f.doc
        .apply(&Transaction(vec![Operation::SetInsets {
            id: f.rect,
            insets: Insets {
                left: Some(LengthPct::Px(10.0)),
                right: Some(LengthPct::Px(10.0)),
                ..Default::default()
            },
        }]))
        .expect("pin both edges");
    f.res = mastik_core::Resolved::rebuild(&f.doc);

    let snap = snapshot(&f.doc, &f.res);
    let at = |id: mastik_core::NodeId| snap.nodes.iter().find(|n| n.id == id.to_wire()).unwrap();
    let rect = at(f.rect);
    assert!(
        matches!(rect.geometry, Geometry::Rect { width, .. } if width == frame - 20.0),
        "used: {:?}",
        rect.geometry
    );
    let Some(Specified {
        geometry: Some(Geometry::Rect { width, .. }),
        ..
    }) = &rect.specified
    else {
        panic!("the authored width: {:?}", rect.specified);
    };
    assert_eq!(*width, stored);
    assert_eq!(at(f.text).specified, None, "drawn as authored");
}

/// A text's runs and per-paragraph overrides read back in characters, as
/// `style_text` and `style_paragraphs` take them: a coloured run past a
/// two-byte character, a list item's marker and level, the block style, the
/// glyphs' own colour, and a run's missing family as a warning.
/// flip: `text_runs` counting bytes instead of characters → fails at the run's
/// range.
#[test]
fn a_texts_runs_paragraphs_and_block_read_back() {
    use mastik_core::{
        BlockStyle, CharAttr, CharSpans, ListMarker, Operation, ParaAttr, ParaSpans,
        ParagraphStyle, TextStyle, Transaction, peniko::Color,
    };
    use mastik_export::snapshot::{TextRun, Warning};
    let mut f = common::fixture();
    // `é` is two bytes, so "Two" is bytes 6..9 and characters 5..8.
    let content = "Caf\u{e9}\nTwo";
    let style = TextStyle {
        color: Some(Color::from_rgba8(0x11, 0x22, 0x33, 0xff)),
        ..TextStyle::default()
    };
    let red = Color::from_rgb8(0xff, 0, 0);
    let mut spans = CharSpans::default();
    spans.set(6..9, CharAttr::Color(Some(red)), &style);
    spans.set(6..9, CharAttr::Family("Nowhere Sans".into()), &style);
    let paragraph = ParagraphStyle::default();
    let mut para_spans = ParaSpans::default();
    para_spans.set(
        6..9,
        ParaAttr::Marker(Some(ListMarker::Decimal)),
        &paragraph,
    );
    para_spans.set(6..9, ParaAttr::Level(1), &paragraph);
    let block = BlockStyle {
        max_lines: 3,
        ..BlockStyle::default()
    };
    f.doc
        .apply(&Transaction(vec![
            Operation::SetText {
                id: f.text,
                content: content.into(),
                spans: CharSpans::default(),
                para_spans,
            },
            Operation::SetTextStyle {
                id: f.text,
                style: style.clone(),
                spans: Some(spans),
            },
            Operation::SetBlockStyle { id: f.text, block },
        ]))
        .expect("style the text");
    f.res = mastik_core::Resolved::rebuild(&f.doc);

    let snap = snapshot(&f.doc, &f.res);
    let id = f.text.to_wire();
    let text = snap.nodes.iter().find(|n| n.id == id).unwrap();
    let Geometry::Text {
        color,
        block: read_block,
        runs,
        paragraphs,
        ..
    } = &text.geometry
    else {
        panic!("expected text geometry, got {:?}", text.geometry);
    };
    assert_eq!(color.as_deref(), Some("#112233ff"));
    assert_eq!(read_block.max_lines, 3);
    assert_eq!(runs.len(), 1, "one range, both attributes: {runs:?}");
    assert_eq!((runs[0].start, runs[0].end), (5, 8));
    assert!(runs[0].attrs.contains(&CharAttr::Color(Some(red))));
    assert_eq!(
        paragraphs,
        &vec![TextRun {
            start: 5,
            end: 8,
            attrs: vec![
                ParaAttr::Marker(Some(ListMarker::Decimal)),
                ParaAttr::Level(1)
            ],
        }]
    );
    assert!(
        snap.warnings.contains(&Warning::MissingFont {
            node: id.clone(),
            family: "Nowhere Sans".into(),
        }),
        "{:?}",
        snap.warnings
    );
}

/// A frame's subtree, read the way `get_node` with `subtree` answers it, stays
/// within a byte budget: defaults and repeats are left out and lengths are
/// written at four places.
/// flips: `visible` serialised unconditionally → fails at the budget;
/// `geometry` writing a rect's size unrounded → fails at four places.
#[test]
fn a_frames_subtree_stays_within_its_byte_budget() {
    use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
    use mastik_core::{IdSource, NodeKind, Operation, Resolved, Transaction};

    let mut f = common::fixture();
    let mut ids = IdSource::new(0xB0D6);
    let (star, polygon, third) = (ids.mint(), ids.mint(), ids.mint());
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: star,
                parent: f.artboard,
                index: 6,
                kind: NodeKind::Star {
                    size: Size::new(60.0, 60.0),
                    points: 5,
                    inner_ratio: 0.382,
                    corner_radius: 0.0,
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((240.0, 20.0))),
                name: None,
            },
            Operation::CreateNode {
                id: polygon,
                parent: f.artboard,
                index: 7,
                kind: NodeKind::Polygon {
                    size: Size::new(60.0, 60.0),
                    sides: 6,
                    corner_radius: 0.0,
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((310.0, 20.0))),
                name: None,
            },
            // A width with float noise in its last digits.
            Operation::CreateNode {
                id: third,
                parent: f.artboard,
                index: 8,
                kind: NodeKind::Rect {
                    size: Size::new(0.1 + 0.2, 100.0 / 3.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((240.0, 120.0))),
                name: None,
            },
        ]))
        .expect("three more layers in the frame");
    f.res = Resolved::rebuild(&f.doc);

    let snap = snapshot(&f.doc, &f.res);
    let by_id: std::collections::HashMap<&str, &mastik_export::snapshot::NodeSnapshot> =
        snap.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut nodes = vec![by_id[wire(f.artboard).as_str()]];
    let mut i = 0;
    while i < nodes.len() {
        for c in &nodes[i].children {
            nodes.push(by_id[c.as_str()]);
        }
        i += 1;
    }
    assert_eq!(nodes.len(), 11, "the frame and its ten layers");
    assert!(
        matches!(
            by_id[wire(third).as_str()].geometry,
            Geometry::Rect { width, height, .. } if width == 0.3 && height == 33.3333
        ),
        "a length is written at four places"
    );
    let json = serde_json::json!({ "nodes": nodes }).to_string();
    const BUDGET: usize = 3850;
    assert!(
        json.len() <= BUDGET,
        "the subtree is {} bytes, past its {BUDGET}: {json}",
        json.len()
    );
}

/// A path's `subpaths` give each point's arriving handle as `in` and its leaving
/// one as `out`, the closing segment's handle folded onto the first point.
/// flip: `path_runs` writing `in` from `a.out` and `out` from `a.back` → fails at
/// "the first point's handles".
#[test]
fn a_paths_points_carry_their_handles_in_and_out() {
    use mastik_core::kurbo::{Affine, BezPath};
    use mastik_core::{Document, IdSource, NodeKind, Operation, Resolved, Transaction};
    let mut ids = IdSource::new(0x5B5B);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let id = ids.mint();
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.curve_to((5.0, -5.0), (15.0, -5.0), (20.0, 0.0));
    p.curve_to((15.0, 5.0), (5.0, 5.0), (0.0, 0.0));
    p.close_path();
    doc.apply(&Transaction(vec![Operation::CreateNode {
        id,
        parent: root,
        index: 0,
        kind: NodeKind::Path {
            path: p,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        },
        transform: Some(Affine::IDENTITY),
        name: None,
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let snap = snapshot(&doc, &res);
    let node = snap
        .nodes
        .iter()
        .find(|n| n.id == wire(id))
        .expect("the path");
    let Geometry::Path { subpaths, .. } = &node.geometry else {
        panic!("a path: {:?}", node.geometry)
    };
    assert_eq!(subpaths.len(), 1);
    assert!(subpaths[0].closed);
    let pts = &subpaths[0].points;
    assert_eq!(pts.len(), 2, "the closing duplicate folded: {pts:?}");
    let handles = |i: usize| (pts[i].in_x, pts[i].in_y, pts[i].out_x, pts[i].out_y);
    assert_eq!(
        handles(0),
        (Some(5.0), Some(5.0), Some(5.0), Some(-5.0)),
        "the first point's handles"
    );
    assert_eq!(handles(1), (Some(15.0), Some(-5.0), Some(15.0), Some(5.0)));
}

/// A layer's reactions are in its node, in the shape `set_reactions` takes with
/// the page's transition left out, and a layer with none has no key.
///
/// flip: `node_snapshot` writing no reactions → fails at "the rect's reaction".
#[test]
fn a_layers_reactions_are_in_its_node() {
    use mastik_core::prototype::{Action, Reaction, Transition, Trigger};
    use mastik_core::{IdSource, Keyed, Operation, Transaction};
    let mut f = common::fixture();
    let mut ids = IdSource::new(0x5A);
    let reactions = vec![Keyed::new(
        ids.mint_item(),
        Reaction {
            trigger: Trigger::Click,
            actions: vec![Keyed::new(
                ids.mint_item(),
                Action::Navigate {
                    to: f.artboard,
                    transition: Transition::default(),
                    keep_scroll: false,
                },
            )],
        },
    )];
    f.doc
        .apply(&Transaction(vec![Operation::SetReactions {
            id: f.rect,
            reactions,
        }]))
        .unwrap();
    let snap = snapshot(&f.doc, &f.res);
    let node = |id| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
    let read = node(f.rect).reactions.clone().expect("the rect's reaction");
    assert_eq!(
        read[0]["actions"][0],
        serde_json::json!({
            "id": read[0]["actions"][0]["id"],
            "Navigate": { "to": wire(f.artboard) },
        }),
        "the page's transition left out: {read}"
    );
    assert!(node(f.text).reactions.is_none());
    let json = serde_json::to_string(&snap).unwrap();
    assert_eq!(json.matches("\"reactions\"").count(), 1, "absent elsewhere");
}

/// A list frame carries its description, and a copy and every layer inside it
/// name the list as `list_copy`; the template and its layers do not.
/// flip: `node_snapshot` leaving `list_copy` out → fails at "inside a copy".
#[test]
fn a_list_reports_its_description_and_marks_its_copies() {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::kurbo::Size;
    use mastik_core::list::{self, DataSet, Source};
    use mastik_core::verbs::{self, Ctx};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Resolved};
    let mut ids = IdSource::new(0x1157);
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
    let frame = serde_json::to_value(NodeKind::Artboard {
        size: Size::new(200.0, 40.0),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    })
    .unwrap();
    let main = run(
        &mut doc,
        &mut ids,
        "create_node",
        serde_json::json!({ "parent": page.to_wire(), "kind": frame, "name": "Row" }),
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
    let set = DataSet {
        id: ids.mint_data_set(),
        name: "rows.csv".into(),
        table: Table {
            columns: vec![Column {
                id: ColumnId(0),
                name: "title".into(),
            }],
            rows: vec![vec!["A".into()], vec!["B".into()], vec!["C".into()]],
        },
        source: None,
        pictures: Vec::new(),
    };
    let res = Resolved::rebuild(&doc);
    let (tx, l) = list::make(&doc, &res, &mut ids, inst, Source::New(set)).unwrap();
    doc.apply(&tx).unwrap();
    list::regenerate_outside_history(&mut doc, &[l]);
    let res = Resolved::settled(&mut doc);
    let snap = snapshot(&doc, &res);
    let node = |id: NodeId| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();

    let d = node(l).list.as_ref().expect("the frame carries its list");
    assert_eq!(d.data.as_deref(), Some("rows.csv"));
    assert_eq!(d.template, Some(wire(inst)));
    assert_eq!(d.rows, 3);
    assert_eq!(
        (d.fill[0].property.as_str(), d.fill[0].column.as_str()),
        ("Title", "title")
    );
    assert_eq!(node(l).list_copy, None);
    let template_text = node(inst).children[0].clone();
    for id in [wire(inst), template_text] {
        let n = snap.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(n.list_copy, None, "the template is no copy");
    }
    let copies = doc.get(l).unwrap().list().unwrap().copies.clone();
    assert_eq!(copies.len(), 2, "the fixture made its rows");
    for c in copies {
        assert_eq!(node(c).list_copy, Some(wire(l)), "a copy");
        let inner = node(c).children[0].clone();
        let n = snap.nodes.iter().find(|n| n.id == inner).unwrap();
        assert_eq!(n.list_copy, Some(wire(l)), "inside a copy");
    }
}

/// A keyed layer's snapshot carries its tracks and its owner's the timeline's settings, as
/// the file stores them; a layer with neither has no `motion`.
///
/// flip: `motion_value` ignoring the timeline → fails at "the owner's timeline".
#[test]
fn motion_says_a_layers_tracks_and_its_owners_timeline() {
    use mastik_core::motion::{Ease, Key, Property, Timeline, Track, Value};
    use mastik_core::{Keyed, Operation, Transaction};
    let mut f = common::fixture();
    let track = Keyed::new(
        mastik_core::ItemId::positional(0),
        Track {
            property: Property::Opacity,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::default(),
                },
                Key {
                    ms: 400,
                    value: Value::Number(1.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTracks {
                id: f.rect,
                tracks: vec![track],
            },
            Operation::SetTimeline {
                id: f.artboard,
                timeline: Some(Timeline {
                    length_ms: 1200,
                    ..Timeline::default()
                }),
            },
        ]))
        .unwrap();
    let snap = snapshot(&f.doc, &f.res);
    let node = |id: mastik_core::NodeId| snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
    let m = node(f.rect).motion.as_ref().expect("the keyed layer");
    assert_eq!(m["tracks"][0]["property"], "Opacity");
    assert_eq!(m["tracks"][0]["keys"][1]["ms"], 400);
    let t = node(f.artboard)
        .motion
        .as_ref()
        .expect("the owner's timeline");
    assert_eq!(t["timeline"]["length_ms"], 1200);
    assert!(node(f.text).motion.is_none(), "absent when empty");
}

/// A stroke says where it sits, which sides it draws, its dashes, caps and
/// join, and a layer its fill rule, each absent at the default, so a reader
/// does not take a bottom-only dashed border for a solid outline.
/// flip: `node_snapshot` leaving the stroke's `sides` out → fails at "the
/// bottom only".
#[test]
fn a_stroke_and_a_fill_rule_say_what_they_draw() {
    use mastik_core::kurbo::{Cap, Join};
    use mastik_core::{FillRule, Operation, Stroke, StrokeAlign, StrokeSides, Transaction};
    let plain = common::fixture();
    let mut f = common::fixture();
    f.doc
        .apply(&Transaction(vec![
            Operation::SetStrokes {
                id: f.rect,
                strokes: keyed_by_position([Stroke {
                    width: 2.0,
                    align: StrokeAlign::Inside,
                    sides: StrokeSides::Bottom,
                    dashes: vec![4.0, 2.0],
                    dash_offset: 1.0,
                    cap: Cap::Round,
                    join: Join::Bevel,
                    ..Stroke::default()
                }]),
            },
            Operation::SetFillRule {
                id: f.rect,
                rule: FillRule::EvenOdd,
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let json = |d: &mastik_core::Document, r: &mastik_core::Resolved, id| {
        let snap = snapshot(d, r);
        let n = snap.nodes.iter().find(|n| n.id == wire(id)).unwrap();
        serde_json::to_value(n).unwrap()
    };
    let n = json(&f.doc, &f.res, f.rect);
    let s = &n["strokes"][0];
    assert_eq!(s["sides"], "Bottom", "the bottom only: {s}");
    assert_eq!(s["align"], "Inside", "{s}");
    assert_eq!(s["dashes"], serde_json::json!([4.0, 2.0]), "{s}");
    assert_eq!(s["dash_offset"], 1.0, "{s}");
    assert_eq!((&s["cap"], &s["join"]), (&"Round".into(), &"Bevel".into()));
    assert_eq!(n["fill_rule"], "EvenOdd");
    let n = json(&plain.doc, &plain.res, plain.rect);
    assert!(n.get("fill_rule").is_none(), "absent at the default: {n}");
    if let Some(s) = n["strokes"].get(0) {
        for k in ["sides", "align", "dashes", "dash_offset", "end_cap"] {
            assert!(s.get(k).is_none(), "{k} absent at the default: {s}");
        }
    }
}
