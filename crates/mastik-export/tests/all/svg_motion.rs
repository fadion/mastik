//! An animated SVG (`ExportSpec::motion`): the still file is untouched, the
//! animated one plays code export's keyframes from a `<style>` inside it, each
//! keyed layer in a group of its own, and what an SVG cannot play is held and
//! named.

use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, Property, Timeline, Track, Value};
use mastik_core::peniko::{Color, Gradient};
use mastik_core::{
    Brush, Document, ExportFormat, ExportScale, ExportSpec, Fill, IdSource, ItemId, NodeId,
    NodeKind, Operation, Resolved, SvgMotion, Transaction, item::keyed_by_position,
};
use mastik_export::svg::{animates, svg_spec};

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

fn track(property: Property, keys: &[(u32, Value)]) -> Track {
    Track {
        property,
        keys: keys
            .iter()
            .map(|&(ms, value)| Key {
                ms,
                value,
                ease: Ease::default(),
            })
            .collect(),
        by_parent: false,
    }
}

fn solid(r: u8, g: u8, b: u8) -> Fill {
    Fill {
        brush: Brush::Solid(Color::from_rgba8(r, g, b, 255)).into(),
        visible: true,
    }
}

/// A 200×100 frame on a 1 s timeline: *Dot* moves, recolours and fades at
/// half opacity, *Ghost* is hidden at its design and shown by a track, *Card*
/// keys its radius, which an SVG cannot play, and *Ramp* keys a gradient stop.
fn fixture(keyed: bool) -> (Document, Resolved, NodeId) {
    let mut ids = IdSource::new(0x70);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let board = ids.mint();
    let [dot, ghost, card, ramp] = [(); 4].map(|_| ids.mint());
    let mut ops = vec![Operation::CreateNode {
        id: board,
        parent: page,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(200.0, 100.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: None,
        name: Some("Board".into()),
    }];
    for (i, (id, name, x)) in [
        (dot, "Dot", 10.0),
        (ghost, "Ghost", 60.0),
        (card, "Card", 110.0),
        (ramp, "Ramp", 160.0),
    ]
    .into_iter()
    .enumerate()
    {
        ops.push(Operation::CreateNode {
            id,
            parent: board,
            index: i,
            kind: rect(30.0, 30.0),
            transform: Some(Affine::translate((x, 20.0))),
            name: Some(name.into()),
        });
        ops.push(Operation::SetFills {
            id,
            fills: keyed_by_position([solid(200, 40, 40)]),
        });
    }
    let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(30.0, 0.0)).with_stops([
        (0.0_f32, Color::from_rgba8(255, 0, 0, 255)),
        (1.0_f32, Color::from_rgba8(0, 0, 255, 255)),
    ]);
    ops.push(Operation::SetFills {
        id: ramp,
        fills: keyed_by_position([Fill {
            brush: Brush::Gradient(gradient.into()).into(),
            visible: true,
        }]),
    });
    ops.push(Operation::SetOpacity {
        id: dot,
        opacity: 0.5,
    });
    ops.push(Operation::SetVisible {
        id: ghost,
        visible: false,
    });
    if keyed {
        let n = Value::Number;
        let c = |r, g, b| Value::Color(Color::from_rgba8(r, g, b, 255));
        ops.push(Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        });
        for (id, tracks) in [
            (
                dot,
                vec![
                    track(Property::X, &[(0, n(0.0)), (1000, n(40.0))]),
                    track(
                        Property::Fill(ItemId::positional(0)),
                        &[(0, c(200, 40, 40)), (1000, c(0, 128, 0))],
                    ),
                    track(Property::Opacity, &[(0, n(0.5)), (1000, n(1.0))]),
                ],
            ),
            (
                ghost,
                vec![track(Property::Visible, &[(0, n(0.0)), (500, n(1.0))])],
            ),
            (
                card,
                vec![track(Property::Radius, &[(0, n(0.0)), (1000, n(8.0))])],
            ),
            (
                ramp,
                vec![track(
                    Property::StopColor {
                        fill: ItemId::positional(0),
                        stop: 1,
                    },
                    &[(0, c(0, 0, 255)), (1000, c(0, 255, 0))],
                )],
            ),
        ] {
            ops.push(Operation::SetTracks {
                id,
                tracks: keyed_by_position(tracks),
            });
        }
    }
    doc.apply(&Transaction(ops)).unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, board)
}

fn spec(motion: SvgMotion) -> ExportSpec {
    ExportSpec {
        motion,
        ..ExportSpec::new(ExportFormat::Svg, ExportScale::default())
    }
}

/// The still file of a keyed document is byte for byte the file of the same
/// document unkeyed, and an animated file of a document with nothing keyed is
/// the still file: the choice changes nothing it has nothing to play.
#[test]
fn a_still_file_and_an_unkeyed_one_are_unchanged() {
    let (doc, res, board) = fixture(true);
    let (plain, plain_res, _) = fixture(false);
    let still = svg_spec(&doc, &res, board, &spec(SvgMotion::Still)).svg;
    assert_eq!(
        still,
        svg_spec(&plain, &plain_res, board, &spec(SvgMotion::Still)).svg
    );
    assert!(!still.contains("<style>"));
    assert_eq!(
        svg_spec(&plain, &plain_res, board, &spec(SvgMotion::Animated)).svg,
        still
    );
    assert!(animates(&doc, &res, board));
    assert!(!animates(&plain, &plain_res, board));
}

/// The animated file carries code export's keyframes under the reduced-motion
/// wrap, its properties registered to inherit; each keyed layer's group runs
/// them and holds its design values, a keyed fill and stop read theirs, a
/// keyed opacity moves from the shape to the group, and a layer hidden at its
/// design is written hidden. The radius is held and named.
#[test]
fn an_animated_file_plays_its_keys_in_css() {
    let (doc, res, board) = fixture(true);
    let out = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated));
    let svg = &out.svg;
    roxmltree::Document::parse(svg).expect("well-formed XML");
    assert!(svg.contains("<style><![CDATA["), "{svg}");
    assert!(svg.contains("@property --m-x {\n  syntax: '<length>';\n  inherits: true;"));
    assert!(svg.contains("@media (prefers-reduced-motion: no-preference)"));
    assert!(svg.contains("@keyframes "), "{svg}");
    // The dot's group: its offset, its opacity and its colour's design.
    let dot = svg
        .lines()
        .find(|l| l.contains("<g class=") && l.contains("--m-color:"))
        .expect("the dot's group");
    assert!(
        dot.contains("transform:translate(var(--m-x), 0px)"),
        "{dot}"
    );
    assert!(dot.contains("opacity:var(--m-op)"), "{dot}");
    assert!(dot.contains(r#"opacity="0.5""#), "{dot}");
    assert!(dot.contains("--m-op:0.5"), "{dot}");
    assert!(dot.contains("--m-color:#c82828"), "{dot}");
    // The shape inside reads the colour, and leaves its opacity to the group.
    assert!(svg.contains(r#"style="fill:var(--m-color);fill-opacity:1""#));
    // The ghost is written, hidden until its key.
    assert!(
        svg.contains(r#"visibility="hidden" style="visibility:var(--m-vis);--m-vis:hidden""#),
        "{svg}"
    );
    // The stop wears the layer's class and reads its colour.
    assert!(
        svg.contains("stop-color:var(--m-stop-color);stop-opacity:1"),
        "{svg}"
    );
    assert_eq!(out.held, vec!["Card: radius".to_string()]);
}

/// At no decimal places, the unitless motion values keep their own precision, as
/// the still file's do: the keyed dot's design opacity and its 0.5 key.
/// flip: `Layer::opacity` and `plan`'s design written through `fmt` → fails at
/// the design attribute; `css_value`'s unitless arm through `fmt` → fails at
/// the keyframe.
#[test]
fn at_no_places_a_keyed_opacity_keeps_its_value() {
    let (doc, res, board) = fixture(true);
    let mut at_zero = spec(SvgMotion::Animated);
    at_zero.precision = 0;
    let svg = svg_spec(&doc, &res, board, &at_zero).svg;
    let dot = svg
        .lines()
        .find(|l| l.contains("<g class=") && l.contains("--m-color:"))
        .expect("the dot's group");
    assert!(
        dot.contains(r#"opacity="0.5""#),
        "the design attribute: {dot}"
    );
    assert!(dot.contains("--m-op:0.5"), "the design variable: {dot}");
    assert!(svg.contains("{ --m-op: 0.5;"), "the keyframe:\n{svg}");
}

/// A board on a 1 s timeline holding *Menu*, a frame hidden at its design and
/// keyed shown at 500 ms, and inside it *Badge*, shown at its design, keyed
/// hidden at 800 ms and shown again at 1000 ms. Answers the document, the board
/// and the badge.
fn menu_and_badge() -> (Document, Resolved, NodeId, NodeId) {
    let mut ids = IdSource::new(0x7E);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, menu, badge] = [(); 3].map(|_| ids.mint());
    let frame = |w: f64| NodeKind::Artboard {
        size: Size::new(w, w),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let n = Value::Number;
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: frame(200.0),
            transform: None,
            name: Some("Board".into()),
        },
        Operation::CreateNode {
            id: menu,
            parent: board,
            index: 0,
            kind: frame(100.0),
            transform: Some(Affine::translate((20.0, 20.0))),
            name: Some("Menu".into()),
        },
        Operation::CreateNode {
            id: badge,
            parent: menu,
            index: 0,
            kind: rect(20.0, 20.0),
            transform: Some(Affine::translate((10.0, 10.0))),
            name: Some("Badge".into()),
        },
        Operation::SetFills {
            id: badge,
            fills: keyed_by_position([solid(200, 40, 40)]),
        },
        Operation::SetVisible {
            id: menu,
            visible: false,
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: menu,
            tracks: keyed_by_position([track(Property::Visible, &[(0, n(0.0)), (500, n(1.0))])]),
        },
        Operation::SetTracks {
            id: badge,
            tracks: keyed_by_position([track(
                Property::Visible,
                &[(0, n(1.0)), (800, n(0.0)), (1000, n(1.0))],
            )]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, board, badge)
}

/// A keyed child of a hidden ancestor it folds with is hidden at its design
/// too, so at rest and under reduced motion it never shows alone.
///
/// flip: `Layer::anims` writing the visibility design from the layer's own eye
/// → fails at "hidden with its menu".
#[test]
fn a_keyed_child_of_a_hidden_menu_is_hidden_at_rest() {
    let (doc, res, board, badge) = menu_and_badge();
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let class = format!("m{}", badge.to_wire().replace(':', "_"));
    let group = svg
        .lines()
        .find(|l| l.contains(&format!("<g class=\"{class}\"")))
        .unwrap_or_else(|| panic!("the badge's group: {svg}"));
    assert!(
        group.contains("--m-vis:hidden"),
        "hidden with its menu: {group}"
    );
}

/// A trim a dash pattern cannot draw is held and named, as code export
/// refuses it: an arrowed line's, whose head would stand at the full end, and
/// a stroke with two caps', which the file writes as filled ink, its width too.
///
/// flip: `Layer::anims` admitting any first stroke's trim → fails at "the
/// arrow's trim is held".
#[test]
fn a_trim_a_dash_cannot_draw_is_held() {
    use mastik_core::kurbo::Cap;
    use mastik_core::marker::Marker;
    use mastik_core::{ItemId, Stroke};
    let mut ids = IdSource::new(0x7F);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, arrow, capped] = [(); 3].map(|_| ids.mint());
    let line = |id, y: f64, name: &str| Operation::CreateNode {
        id,
        parent: board,
        index: 0,
        kind: NodeKind::Line {
            end: Point::new(100.0, 0.0),
        },
        transform: Some(Affine::translate((20.0, y))),
        name: Some(name.into()),
    };
    let stroke = |s: Stroke| Stroke {
        brush: Brush::Solid(Color::BLACK).into(),
        width: 4.0,
        ..s
    };
    let item = ItemId::positional(0);
    let n = Value::Number;
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 100.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Board".into()),
        },
        line(arrow, 20.0, "Arrow"),
        line(capped, 60.0, "Capped"),
        Operation::SetStrokes {
            id: arrow,
            strokes: keyed_by_position([stroke(Stroke {
                end: Marker::Arrow,
                ..Stroke::default()
            })]),
        },
        Operation::SetStrokes {
            id: capped,
            strokes: keyed_by_position([stroke(Stroke {
                cap: Cap::Butt,
                end_cap: Some(Cap::Round),
                ..Stroke::default()
            })]),
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: arrow,
            tracks: keyed_by_position([track(
                Property::TrimEnd(item),
                &[(0, n(0.0)), (800, n(1.0))],
            )]),
        },
        Operation::SetTracks {
            id: capped,
            tracks: keyed_by_position([
                track(Property::TrimEnd(item), &[(0, n(0.0)), (800, n(1.0))]),
                track(Property::StrokeWidth(item), &[(0, n(4.0)), (800, n(8.0))]),
            ]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated));
    let held = |name: &str| out.held.iter().filter(|h| h.starts_with(name)).count();
    assert_eq!(
        held("Arrow:"),
        1,
        "the arrow's trim is held: {:?}",
        out.held
    );
    assert_eq!(held("Capped:"), 2, "trim and width: {:?}", out.held);
}

/// A blended layer's keyed opacity sits on its blend wrapper, not on the
/// motion group outside it, whose opacity below 1 would isolate the blend.
///
/// flip: `emit_node` opening the motion group as unblended → fails at "not on
/// the group".
#[test]
fn a_blended_layers_opacity_sits_with_its_blend() {
    use mastik_core::BlendMode;
    let (mut doc, _, board) = fixture(true);
    let dot = doc.get(board).unwrap().children()[0];
    assert_eq!(doc.get(dot).unwrap().name(), "Dot", "the fixture's dot");
    doc.apply(&Transaction(vec![Operation::SetBlend {
        id: dot,
        blend: BlendMode::Multiply,
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let blend = svg
        .lines()
        .find(|l| l.contains("mix-blend-mode:multiply"))
        .unwrap_or_else(|| panic!("the blend wrapper: {svg}"));
    assert!(
        blend.contains("opacity:var(--m-op)"),
        "with the blend: {blend}"
    );
    assert!(blend.contains(r#"opacity="0.5""#), "{blend}");
    let group = svg
        .lines()
        .find(|l| l.contains("<g class=") && l.contains("--m-color:"))
        .expect("the dot's group");
    assert!(!group.contains("opacity:var"), "not on the group: {group}");
}

/// A moving layer's group sets its offset's neutral, so outside its run it
/// never reads a keyed ancestor's live offset through the inheriting variable.
///
/// flip: `Layer::anims` pushing no design for a combining property → fails at
/// "its own neutral".
#[test]
fn a_moving_layers_group_sets_its_neutral_offset() {
    let (doc, res, board) = fixture(true);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let dot = svg
        .lines()
        .find(|l| l.contains("<g class=") && l.contains("--m-color:"))
        .expect("the dot's group");
    assert!(dot.contains("--m-x:0;"), "its own neutral: {dot}");
}

/// A keyed trim on a rounded rect runs along the canvas's outline, written as
/// a `<path>`, where a `<rect>`'s dash would start a corner's arc later.
///
/// flip: `write_element` writing the rect as `box_shape` whatever its trim →
/// fails at "a path".
#[test]
fn a_keyed_trim_on_a_rounded_rect_rides_its_outline() {
    use mastik_core::{ItemId, Stroke};
    let mut ids = IdSource::new(0x80);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, card] = [(); 2].map(|_| ids.mint());
    let n = Value::Number;
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Board".into()),
        },
        Operation::CreateNode {
            id: card,
            parent: board,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 100.0),
                corner_radii: RoundedRectRadii::from_single_radius(20.0),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0, 20.0))),
            name: Some("Card".into()),
        },
        Operation::SetStrokes {
            id: card,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::BLACK).into(),
                width: 4.0,
                ..Stroke::default()
            }]),
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: card,
            tracks: keyed_by_position([track(
                Property::TrimEnd(ItemId::positional(0)),
                &[(0, n(0.0)), (800, n(1.0))],
            )]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let trimmed = svg
        .lines()
        .find(|l| l.contains(r#"pathLength="1""#))
        .unwrap_or_else(|| panic!("the trimmed stroke: {svg}"));
    assert!(
        trimmed.trim_start().starts_with("<path"),
        "a path: {trimmed}"
    );
}

/// What an SVG cannot play is held and named, each as `Layer: property`: a
/// shadow's and a blur's numbers, a fill that is no visible solid, a stroke
/// past the first; and every track of a timeline that follows a scroll.
///
/// flip: `Layer::anims` playing the colour of a stroke past the first → fails
/// at "the held list".
#[test]
fn what_an_svg_cannot_play_is_held_and_named() {
    use mastik_core::effect::{Effect, EffectKind, Shadow};
    use mastik_core::motion::Drive;
    use mastik_core::{ItemId, Stroke};
    let (mut doc, _, board) = fixture(false);
    let kids = doc.get(board).unwrap().children().to_vec();
    let (card, ramp) = (kids[2], kids[3]);
    let item = ItemId::positional;
    let n = Value::Number;
    let c = |r, g, b| Value::Color(Color::from_rgba8(r, g, b, 255));
    let stroke = |r| Stroke {
        brush: Brush::Solid(Color::from_rgba8(r, 0, 0, 255)).into(),
        width: 2.0,
        ..Stroke::default()
    };
    doc.apply(&Transaction(vec![
        Operation::SetEffects {
            id: card,
            effects: keyed_by_position([
                Effect::new(EffectKind::DropShadow(Shadow {
                    blur: 4.0,
                    ..Shadow::default()
                })),
                Effect::new(EffectKind::LayerBlur {
                    radius: 2.0,
                    ramp: None,
                }),
            ]),
        },
        Operation::SetStrokes {
            id: card,
            strokes: keyed_by_position([stroke(10), stroke(200)]),
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: card,
            tracks: keyed_by_position([
                track(
                    Property::ShadowBlur(item(0)),
                    &[(0, n(4.0)), (1000, n(8.0))],
                ),
                track(Property::Blur(item(1)), &[(0, n(2.0)), (1000, n(0.0))]),
                track(
                    Property::StrokeColor(item(1)),
                    &[(0, c(200, 0, 0)), (1000, c(0, 0, 200))],
                ),
            ]),
        },
        Operation::SetTracks {
            id: ramp,
            tracks: keyed_by_position([track(
                Property::Fill(item(0)),
                &[(0, c(255, 0, 0)), (1000, c(0, 255, 0))],
            )]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated));
    let mut held = out.held.clone();
    held.sort();
    assert_eq!(
        held,
        [
            "Card: blur",
            "Card: shadow blur",
            "Card: stroke colour",
            "Ramp: fill colour",
        ],
        "the held list"
    );

    // Following a scroll, which a picture has not, every track holds.
    let (mut doc, _, board) = fixture(true);
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: board,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 300.0,
            },
            ..Timeline::default()
        }),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated));
    assert!(!out.svg.contains("@keyframes"), "{}", out.svg);
    assert!(out.held.iter().any(|h| h == "Dot: x"), "{:?}", out.held);
}

/// An instance plays its main's timeline on its own clock: the inside's
/// animation waits the instance's delay.
///
/// flip: `plan` taking the main's own clock for an instance's inside → fails
/// at "the instance's delay".
#[test]
fn an_instance_plays_its_mains_timeline_on_its_clock() {
    use mastik_core::motion::InstanceClock;
    let mut ids = IdSource::new(0x81);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, main, dot] = [(); 3].map(|_| ids.mint());
    let frame = |w: f64| NodeKind::Artboard {
        size: Size::new(w, w),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: frame(200.0),
            transform: None,
            name: Some("Board".into()),
        },
        Operation::CreateNode {
            id: main,
            parent: page,
            index: 1,
            kind: frame(40.0),
            transform: Some(Affine::translate((400.0, 0.0))),
            name: Some("Card".into()),
        },
        Operation::CreateNode {
            id: dot,
            parent: main,
            index: 0,
            kind: rect(10.0, 10.0),
            transform: None,
            name: Some("Dot".into()),
        },
        Operation::SetFills {
            id: dot,
            fills: keyed_by_position([solid(200, 40, 40)]),
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: dot,
            tracks: keyed_by_position([track(
                Property::X,
                &[(0, Value::Number(0.0)), (1000, Value::Number(20.0))],
            )]),
        },
    ]))
    .unwrap();
    let (tx, inst) = mastik_core::build::place_instance(&doc, &mut ids, main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    doc.apply(&Transaction(vec![Operation::SetClock {
        id: inst,
        clock: InstanceClock {
            delay_ms: Some(250),
            ..InstanceClock::default()
        },
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    assert!(
        svg.contains("animation-delay: 250ms"),
        "the instance's delay: {svg}"
    );
}

/// An instance root keyed by both owners on two different fills gives each
/// fill its own variable.
///
/// flip: `Layer::anims` naming the fills per owner → fails at "two colours".
#[test]
fn two_owners_keying_two_fills_give_each_its_own_variable() {
    use mastik_core::ItemId;
    let mut ids = IdSource::new(0x82);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, chip] = [(); 2].map(|_| ids.mint());
    let c = |r, g, b| Value::Color(Color::from_rgba8(r, g, b, 255));
    let frame = |w: f64| NodeKind::Artboard {
        size: Size::new(w, w),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: frame(200.0),
            transform: None,
            name: Some("Board".into()),
        },
        Operation::CreateNode {
            id: chip,
            parent: page,
            index: 1,
            kind: frame(40.0),
            transform: Some(Affine::translate((400.0, 0.0))),
            name: Some("Chip".into()),
        },
        Operation::SetFills {
            id: chip,
            fills: keyed_by_position([solid(200, 40, 40), solid(40, 40, 200)]),
        },
        Operation::SetComponent {
            id: chip,
            component: true,
        },
        Operation::SetTimeline {
            id: chip,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: chip,
            tracks: keyed_by_position([track(
                Property::Fill(ItemId::positional(0)),
                &[(0, c(200, 40, 40)), (1000, c(250, 200, 200))],
            )]),
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
    ]))
    .unwrap();
    let (tx, inst) = mastik_core::build::place_instance(&doc, &mut ids, chip, board, None).unwrap();
    doc.apply(&tx).unwrap();
    let mut tracks: Vec<Track> = doc
        .get(inst)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| t.value.clone())
        .collect();
    let mut around = track(
        Property::Fill(ItemId::positional(1)),
        &[(0, c(40, 40, 200)), (1000, c(0, 200, 0))],
    );
    around.by_parent = true;
    tracks.push(around);
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: inst,
        tracks: keyed_by_position(tracks),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let class = format!("m{}", inst.to_wire().replace(':', "_"));
    let group = svg
        .lines()
        .find(|l| l.contains(&format!("<g class=\"{class}\"")))
        .unwrap_or_else(|| panic!("the chip's group: {svg}"));
    assert!(
        group.contains("--m-color:") && group.contains("--m-color-2:"),
        "two colours: {group}"
    );
}

/// A *Row* main on a 1 s timeline under `page`, its root keyed visibility
/// `root_keys` and hidden at its design when `hidden`, holding a *Badge*
/// shown at its design and keyed hidden at 600 ms. Answers the main and the
/// badge.
fn row_main(
    doc: &mut Document,
    ids: &mut IdSource,
    hidden: bool,
    root_keys: &[(u32, Value)],
) -> (NodeId, NodeId) {
    let page = doc.first_page();
    let (main, badge) = (ids.mint(), ids.mint());
    let n = Value::Number;
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: main,
            parent: page,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(120.0, 20.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((600.0, 0.0))),
            name: Some("Row".into()),
        },
        Operation::CreateNode {
            id: badge,
            parent: main,
            index: 0,
            kind: rect(10.0, 10.0),
            transform: None,
            name: Some("Badge".into()),
        },
        Operation::SetFills {
            id: badge,
            fills: keyed_by_position([solid(200, 40, 40)]),
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetVisible {
            id: main,
            visible: !hidden,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: main,
            tracks: keyed_by_position([track(Property::Visible, root_keys)]),
        },
        Operation::SetTracks {
            id: badge,
            tracks: keyed_by_position([track(Property::Visible, &[(0, n(1.0)), (600, n(0.0))])]),
        },
    ]))
    .unwrap();
    (main, badge)
}

/// Keys the instance root `inst` to slide 20 px on the timeline around it
/// (`by_parent`), beside the main-side tracks its copy holds.
fn slide_around(doc: &mut Document, inst: NodeId) {
    let mut tracks: Vec<Track> = doc
        .get(inst)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| t.value.clone())
        .collect();
    let mut slide = track(
        Property::X,
        &[(0, Value::Number(0.0)), (1000, Value::Number(20.0))],
    );
    slide.by_parent = true;
    tracks.push(slide);
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: inst,
        tracks: keyed_by_position(tracks),
    }]))
    .unwrap();
}

/// The `<g>` line of `id`'s motion group in `svg`.
fn group_of(svg: &str, id: NodeId) -> &str {
    let class = format!("m{}", id.to_wire().replace(':', "_"));
    svg.lines()
        .find(|l| l.contains(&format!("<g class=\"{class}\"")))
        .unwrap_or_else(|| panic!("the group of {id:?}: {svg}"))
}

/// In a list staggered 100 ms, a later row's badge plays on the row's clock
/// with the row's root, so it folds with the root's visibility and is hidden
/// at its design where the root is.
///
/// flip: `visibility_within` taking no root as the clock's (`clock_root`
/// false) → fails at "a later row's badge folds".
#[test]
fn a_staggered_rows_badge_folds_with_its_root() {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{DataSet, List, Source};
    let (mut doc, _, board) = fixture(false);
    let mut ids = IdSource::new(0x48);
    let n = Value::Number;
    let (main, _) = row_main(&mut doc, &mut ids, true, &[(0, n(0.0)), (300, n(1.0))]);
    let (tx, item) = mastik_core::build::place_instance(&doc, &mut ids, main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    let set = DataSet {
        id: ids.mint_data_set(),
        name: "rows".into(),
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
    let (tx, l) = mastik_core::list::make(&doc, &res, &mut ids, item, Source::New(set)).unwrap();
    doc.apply(&tx).unwrap();
    let staggered = List {
        stagger_ms: 100,
        ..doc.get(l).unwrap().list().unwrap().clone()
    };
    doc.apply(&Transaction(vec![Operation::SetList {
        id: l,
        list: Some(Box::new(staggered)),
    }]))
    .unwrap();
    mastik_core::list::regenerate_outside_history(&mut doc, &[l]);
    let copies = doc.get(l).unwrap().list().unwrap().copies.clone();
    assert_eq!(copies.len(), 2, "fixture: three rows");
    let last = *copies.last().unwrap();
    assert!(
        mastik_core::list::stagger_of(&doc, last) > 0.0,
        "fixture: the last row is late"
    );
    let res = Resolved::rebuild(&doc);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let badge = doc.get(last).unwrap().children()[0];
    assert!(
        group_of(&svg, badge).contains("--m-vis:hidden"),
        "a later row's badge folds: {}",
        group_of(&svg, badge)
    );
}

/// An instance root keyed by both owners, its visibility on its main's side:
/// the badge inside folds with that side's track and is hidden at its design
/// with the root.
///
/// flip: `visibility_within` reading the root's around-side tracks for the
/// clock's root (`beside`) → fails at "folds with the main's side".
#[test]
fn a_badge_folds_with_its_roots_main_side_visibility() {
    let (mut doc, _, board) = fixture(false);
    let mut ids = IdSource::new(0x49);
    let n = Value::Number;
    let (main, _) = row_main(&mut doc, &mut ids, true, &[(0, n(0.0)), (300, n(1.0))]);
    let (tx, inst) = mastik_core::build::place_instance(&doc, &mut ids, main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    slide_around(&mut doc, inst);
    let res = Resolved::rebuild(&doc);
    let svg = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated)).svg;
    let badge = doc.get(inst).unwrap().children()[0];
    assert!(
        group_of(&svg, badge).contains("--m-vis:hidden"),
        "folds with the main's side: {}",
        group_of(&svg, badge)
    );
}

/// A screen's *Gate* group keyed hidden at 500 ms holds an instance root keyed
/// by both owners whose main blinks its root's visibility on its own 1 s
/// timeline: the root's main-side keyframes are its main's track alone, not
/// folded with Gate's on the screen's clock, and the file reports that it
/// shows while Gate is hidden.
///
/// flip: `visibility_within` folding a main-side track with the ancestors on
/// the screen's timeline → fails at "the main's blink alone".
#[test]
fn a_roots_main_side_visibility_folds_no_screen_ancestor() {
    let (mut doc, _, board) = fixture(false);
    let mut ids = IdSource::new(0x4A);
    let n = Value::Number;
    let gate = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: gate,
            parent: board,
            index: 0,
            kind: NodeKind::Group,
            transform: None,
            name: Some("Gate".into()),
        },
        Operation::SetTracks {
            id: gate,
            tracks: keyed_by_position([track(Property::Visible, &[(0, n(1.0)), (500, n(0.0))])]),
        },
    ]))
    .unwrap();
    let (main, _) = row_main(
        &mut doc,
        &mut ids,
        false,
        &[(0, n(1.0)), (200, n(0.0)), (300, n(1.0))],
    );
    let (tx, inst) = mastik_core::build::place_instance(&doc, &mut ids, main, gate, None).unwrap();
    doc.apply(&tx).unwrap();
    slide_around(&mut doc, inst);
    let res = Resolved::rebuild(&doc);
    let out = svg_spec(&doc, &res, board, &spec(SvgMotion::Animated));
    let class = format!("m{}", inst.to_wire().replace(':', "_"));
    let frames = out
        .svg
        .split("@keyframes ")
        .find(|k| k.starts_with(&class) && k.contains("--m-vis"))
        .map(|k| &k[..k.find("}\n}").map_or(k.len(), |e| e + 3)])
        .unwrap_or_else(|| panic!("the root's visibility keyframes: {}", out.svg));
    assert!(
        frames.contains("100% { --m-vis: visible; }"),
        "the main's blink alone: {frames}"
    );
    assert!(
        out.held
            .iter()
            .any(|h| h.starts_with("Row:") && h.contains("Gate")),
        "reported: {:?}",
        out.held
    );
}
