//! An animated SVG (`ExportSpec::motion`): the still file is untouched, the
//! animated one plays code export's keyframes from a `<style>` inside it, each
//! keyed layer in a group of its own, and what an SVG cannot play is held and
//! named.

use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, Property, Timeline, Track, Value};
use mastik_core::peniko::{Color, Gradient};
use mastik_core::{
    Brush, Document, ExportFormat, ExportScale, ExportSpec, Fill, IdSource, ItemId, NodeId,
    NodeKind, Operation, Resolved, SvgMotion, Transaction, keyed_by_position,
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
