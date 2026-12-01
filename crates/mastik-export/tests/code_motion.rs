//! Code export of a screen's timeline: each track as a `@keyframes` animating a
//! registered custom property, the keyed transform split, the reduced-motion
//! wrap and its option, the report's *Motion* list, and the static writers
//! drawing the design.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Direction, Ease, Jump, Key, Property, Repeat, Timeline, Track, Value};
use mastik_core::peniko::Color;
use mastik_core::prototype::Easing;
use mastik_core::{
    Brush, Document, Fill, IdSource, ItemId, NodeId, NodeKind, Operation, Resolved, Transaction,
    keyed_by_position,
};
use mastik_export::code::{CodeExport, Options, Target, html};

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

fn track(property: Property, keys: &[(u32, Value, Ease)]) -> Track {
    Track {
        property,
        keys: keys
            .iter()
            .map(|&(ms, value, ease)| Key { ms, value, ease })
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

const SPRING: Ease = Ease::Spring {
    mass: 1.0,
    stiffness: 170.0,
    damping: 26.0,
};

/// A 2.4 s screen, played twice alternating: a turned card keyed on every
/// slice-one property with two keyed fills, a ghost hidden at its design time
/// whose opacity fades in, a layer with a key past the end, one whose keyed
/// fill is gone, and a polygon drawn as a picture that turns.
struct Fixture {
    doc: Document,
    res: Resolved,
    board: NodeId,
    keyed: bool,
}

fn fixture(keyed: bool) -> Fixture {
    let mut ids = IdSource::new(0x40);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let board = ids.mint();
    let [card, ghost, tail, gone, star] = [(); 5].map(|_| ids.mint());
    let mut ops = vec![Operation::CreateNode {
        id: board,
        parent: page,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(400.0, 300.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: None,
        name: Some("Landing".into()),
    }];
    for (i, (id, name, kind, at)) in [
        (
            card,
            "Card",
            rect(80.0, 40.0),
            Affine::translate((60.0, 40.0)) * Affine::rotate(std::f64::consts::FRAC_PI_6),
        ),
        (
            ghost,
            "Ghost",
            rect(30.0, 30.0),
            Affine::translate((200.0, 20.0)),
        ),
        (
            tail,
            "Tail",
            rect(30.0, 30.0),
            Affine::translate((200.0, 120.0)),
        ),
        (
            gone,
            "Gone",
            rect(30.0, 30.0),
            Affine::translate((260.0, 120.0)),
        ),
        (
            star,
            "Star",
            NodeKind::Polygon {
                size: Size::new(50.0, 50.0),
                sides: 5,
                corner_radius: 0.0,
                corner_smoothing: 0.0,
            },
            Affine::translate((120.0, 180.0)),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        ops.push(Operation::CreateNode {
            id,
            parent: board,
            index: i,
            kind,
            transform: Some(at),
            name: Some(name.into()),
        });
        ops.push(Operation::SetFills {
            id,
            fills: keyed_by_position([solid(200, 40, 40)]),
        });
    }
    ops.push(Operation::SetFills {
        id: card,
        fills: keyed_by_position([solid(255, 0, 0), solid(0, 0, 255)]),
    });
    ops.push(Operation::SetOpacity {
        id: ghost,
        opacity: 0.0,
    });
    if keyed {
        let n = Value::Number;
        let c = |r, g, b| Value::Color(Color::from_rgba8(r, g, b, 128));
        ops.push(Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 2400,
                repeat: Repeat::Times(2),
                direction: Direction::Alternate,
                ..Timeline::default()
            }),
        });
        let card_tracks = vec![
            track(
                Property::X,
                &[(200, n(-80.0), SPRING), (1000, n(0.0), SPRING)],
            ),
            track(
                Property::Y,
                &[
                    (0, n(20.0), Ease::Curve(Easing::EaseIn)),
                    (700, n(0.0), Ease::default()),
                ],
            ),
            track(
                Property::Rotation,
                &[
                    (
                        0,
                        n(0.0),
                        Ease::Steps {
                            count: 4,
                            jump: Jump::End,
                        },
                    ),
                    (1200, n(720.0), Ease::default()),
                ],
            ),
            track(
                Property::ScaleX,
                &[
                    (0, n(0.5), Ease::Curve(Easing::Cubic([0.2, 0.0, 0.0, 1.0]))),
                    (800, n(1.0), Ease::default()),
                ],
            ),
            track(
                Property::ScaleY,
                &[(0, n(0.5), Ease::default()), (800, n(1.0), Ease::default())],
            ),
            track(
                Property::Fill(ItemId::positional(0)),
                &[
                    (0, c(0, 255, 0), Ease::default()),
                    (600, c(255, 0, 0), Ease::default()),
                ],
            ),
            track(
                Property::Fill(ItemId::positional(1)),
                &[
                    (0, c(0, 0, 0), Ease::default()),
                    (600, c(0, 0, 255), Ease::default()),
                ],
            ),
        ];
        for (id, tracks) in [
            (card, card_tracks),
            (
                ghost,
                vec![track(
                    Property::Opacity,
                    &[(0, n(0.0), Ease::default()), (500, n(1.0), Ease::default())],
                )],
            ),
            (
                tail,
                vec![track(
                    Property::X,
                    &[
                        (0, n(0.0), Ease::Curve(Easing::Linear)),
                        (3600, n(30.0), Ease::default()),
                    ],
                )],
            ),
            (
                gone,
                vec![track(
                    Property::Fill(ItemId::positional(9)),
                    &[(0, c(1, 2, 3), Ease::default())],
                )],
            ),
            (
                star,
                vec![track(
                    Property::Rotation,
                    &[
                        (0, n(-90.0), Ease::default()),
                        (400, n(0.0), Ease::default()),
                    ],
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
    Fixture {
        doc,
        res,
        board,
        keyed,
    }
}

fn file(out: &CodeExport, path: &str) -> String {
    String::from_utf8(out.file(path).unwrap().to_vec()).unwrap()
}

/// The rule for `selector` in `css`, from its brace to the next closing one.
fn rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let at = css
        .find(&format!("{selector} {{"))
        .unwrap_or_else(|| panic!("no rule {selector}: {css}"));
    let end = css[at..].find('}').unwrap();
    &css[at..at + end]
}

/// Each track is one `@keyframes` animating its own registered custom
/// property, in linear time with the eases on the keyframes; the clock reads
/// the use's custom properties with the timeline's as fallbacks; and it all
/// sits inside the reduced-motion query.
///
/// flip: `motion::stylesheet` leaving out the `@property` rules → fails at
/// "registered"; `clock_decls` writing `--m-iter`'s fallback as `1` → fails at
/// "played twice".
#[test]
fn a_screens_tracks_are_keyframes_on_custom_properties() {
    let f = fixture(true);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains(
            "@property --m-x {\n  syntax: '<length>';\n  inherits: false;\n  initial-value: 0px;\n}"
        ),
        "registered: {css}"
    );
    for (p, syntax) in [
        ("--m-r", "<angle>"),
        ("--m-sx", "<number>"),
        ("--m-op", "<number>"),
        ("--m-color", "<color>"),
        ("--m-color-2", "<color>"),
    ] {
        assert!(
            css.contains(&format!("@property {p} {{\n  syntax: '{syntax}';")),
            "{p}: {css}"
        );
    }
    let media = css
        .find("@media (prefers-reduced-motion: no-preference) {\n  .card {")
        .unwrap_or_else(|| panic!("wrapped: {css}"));
    let animated = &css[media..];
    assert!(
        animated.contains(
            "    animation-name: card-x, card-y, card-r, card-sx, card-sy, card-color, card-color-2;\n\
             \x20   animation-duration: calc(2400ms / var(--m-speed, 1));\n\
             \x20   animation-timing-function: linear;\n\
             \x20   animation-delay: var(--m-delay, 0ms);\n\
             \x20   animation-iteration-count: var(--m-iter, 2);\n\
             \x20   animation-direction: var(--m-dir, alternate);\n\
             \x20   animation-fill-mode: var(--m-fill, both);"
        ),
        "played twice, alternating: {css}"
    );
    let keyframes = css.find("@keyframes").unwrap();
    assert!(keyframes > media, "keyframes after the query: {css}");
    // Spring: a sampled `linear()` from the first key, held from 0%.
    assert!(
        css.contains("@keyframes card-x {\n  0%, 8.3333% { --m-x: -80px; animation-timing-function: linear(0, "),
        "{css}"
    );
    assert!(
        css.contains("  0% { --m-y: 20px; animation-timing-function: ease-in; }"),
        "{css}"
    );
    assert!(
        css.contains("  0% { --m-r: 0deg; animation-timing-function: steps(4, jump-end); }"),
        "{css}"
    );
    assert!(
        css.contains("  50%, 100% { --m-r: 720deg; }"),
        "turns kept: {css}"
    );
    assert!(
        css.contains("animation-timing-function: cubic-bezier(0.2, 0, 0, 1);"),
        "{css}"
    );
    assert!(
        css.contains("  0% { --m-color: #00ff0080;"),
        "absolute sRGB: {css}"
    );
    assert!(
        css.contains("@keyframes ghost-op {\n  0% { --m-op: 0;"),
        "{css}"
    );
}

/// A keyed element's transform splits: the design rotation into `rotate`
/// beside the track's, `scale` from the tracks, the pivot into
/// `transform-origin`, the offsets into `translate`; each keyed colour and the
/// opacity go through their custom properties with the design beside them.
///
/// flip: `write_transform` leaving the walk's `transform` matrix in place →
/// fails at "nothing left to transform".
#[test]
fn a_keyed_transform_splits_and_paints_through_its_properties() {
    let f = fixture(true);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let card = rule(&css, ".card");
    assert!(
        card.contains("transform-origin: 40px 20px;"),
        "the pivot: {card}"
    );
    assert!(
        card.contains("rotate: calc(30deg + var(--m-r, 0deg));"),
        "{card}"
    );
    assert!(
        card.contains("scale: var(--m-sx, 1) var(--m-sy, 1);"),
        "{card}"
    );
    assert!(
        card.contains("translate: var(--m-x, 0px) var(--m-y, 0px);"),
        "{card}"
    );
    assert!(
        !card.contains("transform:"),
        "nothing left to transform: {card}"
    );
    assert!(card.contains("--m-color: #ff0000;"), "{card}");
    assert!(card.contains("--m-color-2: #0000ff;"), "{card}");
    assert!(
        card.contains(
            "background: linear-gradient(var(--m-color-2, #0000ff), var(--m-color-2, #0000ff)), \
             linear-gradient(var(--m-color, #ff0000), var(--m-color, #ff0000));"
        ),
        "two keyed fills share background, each through its own property: {card}"
    );
    let ghost = rule(&css, ".ghost");
    assert!(ghost.contains("--m-op: 0;"), "{ghost}");
    assert!(ghost.contains("opacity: var(--m-op, 0);"), "{ghost}");
    // The picture turns about its pivot, placed by `translate` from 0, 0.
    let star = rule(&css, ".star");
    assert!(star.contains("rotate: var(--m-r, 0deg);"), "{star}");
    assert!(star.contains("left: 0;\n  top: 0;"), "{star}");
    assert!(star.contains("transform-origin: 25px 25px;"), "{star}");
    assert!(star.contains("translate: 120px 180px;"), "{star}");
}

/// A layer hidden at its design time but keyed on opacity is still written.
///
/// flip: dropping the ghost's opacity track from the fixture → fails at
/// "animated", while the element is still written (the walk elides only a
/// hidden layer, never one at zero opacity).
#[test]
fn a_layer_with_an_opacity_track_is_written() {
    let f = fixture(true);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    assert!(file(&out, "index.html").contains("class=\"ghost\""));
    let css = file(&out, "styles.css");
    assert!(
        css.contains("  .ghost {\n    animation-name: ghost-op;"),
        "animated: {css}"
    );
}

/// The report lists what was written, sampled, approximated and left out.
///
/// flip: `Report::text` without the Motion heading → fails at the heading.
#[test]
fn the_report_lists_the_motion() {
    let f = fixture(true);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let report = file(&out, "report.txt");
    assert!(report.contains("Motion:\n"), "{report}");
    assert_eq!(
        out.motion[0],
        "frame “Landing”: 10 tracks, written as 10 @keyframes, played on load"
    );
    for line in [
        "layer “Card”, x: spring at 200 ms written as linear() with ",
        "layer “Tail”, x: 1 key past the timeline's end never plays",
        "layer “Tail”, x: its last segment runs past the timeline's end, sampled at 60 fps up to it",
        "layer “Gone”: its fill colour track names a fill that is gone, so it is skipped",
    ] {
        assert!(
            out.motion.iter().any(|m| m.starts_with(line)),
            "{line}: {:#?}",
            out.motion
        );
    }
}

/// The export option drops the reduced-motion query and keeps the rest.
///
/// flip: `html_of_with` ignoring the option → fails at "no query".
#[test]
fn an_option_drops_the_reduced_motion_wrap() {
    let f = fixture(true);
    let options = Options {
        reduced_motion_wrap: false,
    };
    let out = html::html_of_with(&f.doc, &f.res, &[f.board], &options);
    let css = file(&out, "styles.css");
    assert!(!css.contains("prefers-reduced-motion"), "no query: {css}");
    assert!(
        css.contains("\n.card {\n  animation-name: card-x,"),
        "{css}"
    );
    let same = Target::Html.export_with(&f.doc, &f.res, &[f.board], &options);
    assert_eq!(file(&same, "styles.css"), css);
}

/// React and Vue play a screen's timeline as HTML does: the page's stylesheet
/// (its CSS module, its scoped style) holds the same registered properties,
/// rules and keyframes, inside the reduced-motion query, and the report leads
/// with the same line.
///
/// flip: `file_stylesheet` leaving out `motion::stylesheet` → fails at "the
/// card's keyframes".
#[test]
fn react_and_vue_play_a_screens_timeline() {
    let f = fixture(true);
    let html = Target::Html.export(&f.doc, &f.res, &[f.board]);
    for (target, path) in [(Target::React, "App.module.css"), (Target::Vue, "App.vue")] {
        let out = target.export(&f.doc, &f.res, &[f.board]);
        let css = file(&out, path);
        assert!(
            css.contains("@keyframes card-x {"),
            "{}: the card's keyframes: {css}",
            target.label()
        );
        assert!(css.contains("@property --m-r {"), "{css}");
        assert!(
            css.contains("@media (prefers-reduced-motion: no-preference) {"),
            "{css}"
        );
        assert_eq!(out.motion[0], html.motion[0], "{}", target.label());
    }
}

/// In a browser asking for reduced motion, the keyed page draws its design: the
/// split transform, the custom properties' design values and the fallbacks
/// hold every layer where the canvas draws it. Skipped without a browser,
/// except on CI.
///
/// flip: `fidelity::screenshot` without `--force-prefers-reduced-motion` →
/// fails at "the design at rest" (the shot catches the timeline's end, which
/// alternating twice puts on the first keys).
#[test]
fn the_page_at_rest_is_the_design() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let f = fixture(true);
    let dir = std::env::temp_dir().join(format!("mastik-code-motion-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let found = mastik_export::code::fidelity::check(&f.doc, &f.res, &[f.board], &browser, &dir)
        .expect("the check runs");
    assert!(found.holds(), "the design at rest: {found:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `motion_blocker` refuses a mask and a layer inside a frame written as one
/// picture, and lets through a layer drawn as a picture of its own and one in
/// a plain frame, as the walk tiers them.
///
/// flip: `motion_blocker` starting its climb at the layer itself → fails at
/// "a picture of its own".
#[test]
fn motion_blocker_follows_the_walks_tiers() {
    let f = fixture(false);
    let mut doc = f.doc;
    let mut ids = IdSource::new(0x41);
    let (holder, mask, dot) = (ids.mint(), ids.mint(), ids.mint());
    let frame = NodeKind::Artboard {
        size: Size::new(60.0, 60.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let mut ops = Vec::new();
    for (i, (id, parent, kind, name)) in [
        (holder, f.board, frame, "Logo"),
        (mask, holder, rect(40.0, 40.0), "Shape"),
        (dot, holder, rect(10.0, 10.0), "Dot"),
    ]
    .into_iter()
    .enumerate()
    {
        ops.push(Operation::CreateNode {
            id,
            parent,
            index: if i == 0 { 5 } else { i - 1 },
            kind,
            transform: None,
            name: Some(name.into()),
        });
    }
    ops.push(Operation::SetMask {
        id: mask,
        mask: true,
    });
    doc.apply(&Transaction(ops)).unwrap();
    let res = Resolved::rebuild(&doc);
    let star = doc
        .get(f.board)
        .unwrap()
        .children()
        .iter()
        .copied()
        .find(|c| doc.get(*c).is_some_and(|n| n.name() == "Star"))
        .unwrap();
    let card = doc.get(f.board).unwrap().children()[0];
    let blocker = |id| mastik_export::motion_blocker(&doc, &res, id);
    assert_eq!(blocker(star), None, "a picture of its own");
    assert_eq!(blocker(card), None, "in a plain frame");
    assert_eq!(blocker(holder), None, "the picture itself");
    assert_eq!(
        blocker(mask).as_deref(),
        Some("it is a mask, which its parent's picture draws")
    );
    assert_eq!(
        blocker(dot).as_deref(),
        Some("it is drawn inside frame “Logo”, which code export writes as one picture (a mask)")
    );
}

/// SVG and PNG draw the stored design: tracks change neither.
#[test]
fn the_static_writers_draw_the_design() {
    let (plain, keyed) = (fixture(false), fixture(true));
    assert!(!plain.keyed && keyed.keyed);
    let svg = |f: &Fixture| mastik_export::svg::svg_of(&f.doc, &f.res, &[f.board]);
    assert_eq!(svg(&plain), svg(&keyed));
    let png = |f: &Fixture| mastik_export::png::png_of(&f.doc, &f.res, &[f.board]);
    assert_eq!(png(&plain), png(&keyed));
}

/// An instance on a screen plays its main's timeline: its inside's rules read
/// the clock's custom properties, which the instance's own rule sets, resolved
/// from its clock over the main's timeline; *Hold* pauses them. The screen's
/// report line counts the clock.
///
/// flip: `motion::scope` leaving an instance's inside out → fails at "the dot
/// animates".
#[test]
fn an_instance_plays_its_mains_timeline_on_its_clock() {
    use mastik_core::motion::InstanceClock;
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x41);
    let page = f.doc.first_page();
    let (main, dot) = (ids.mint(), ids.mint());
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: main,
                parent: page,
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(40.0, 40.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((600.0, 0.0))),
                name: Some("Loader".into()),
            },
            Operation::CreateNode {
                id: dot,
                parent: main,
                index: 0,
                kind: rect(10.0, 10.0),
                transform: None,
                name: Some("Dot".into()),
            },
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTimeline {
                id: main,
                timeline: Some(Timeline {
                    length_ms: 1600,
                    repeat: Repeat::Forever,
                    ..Timeline::default()
                }),
            },
            Operation::SetTracks {
                id: dot,
                tracks: keyed_by_position([track(
                    Property::X,
                    &[
                        (0, Value::Number(0.0), Ease::default()),
                        (800, Value::Number(20.0), Ease::default()),
                    ],
                )]),
            },
        ]))
        .unwrap();
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut ids, main, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let clock = |repeat| InstanceClock {
        delay_ms: Some(270),
        repeat,
        ..InstanceClock::default()
    };
    f.doc
        .apply(&Transaction(vec![Operation::SetClock {
            id: instance,
            clock: clock(None),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains("animation-name: dot-x"),
        "the dot animates: {css}"
    );
    assert!(css.contains("--m-delay: 270ms;"), "the use's delay: {css}");
    assert!(
        css.contains("--m-iter: infinite;"),
        "the main's repeat, resolved: {css}"
    );
    assert!(
        css.contains("animation-play-state: var(--m-play, running)"),
        "{css}"
    );
    assert!(!css.contains("--m-play: paused"), "{css}");
    assert_eq!(
        out.motion[0],
        "frame “Landing”: 1 track, 1 instance clock, written as 1 @keyframes, played on load"
    );

    f.doc
        .apply(&Transaction(vec![Operation::SetClock {
            id: instance,
            clock: clock(Some(Repeat::Hold)),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    assert!(
        file(&out, "styles.css").contains("--m-play: paused;"),
        "held"
    );
}

/// A nested instance keyed by the main around it plays on the outer instance's
/// clock, over that main's timeline, never the screen's.
///
/// flip: `motion::scope` climbing past the enclosing instance root to the
/// screen → fails at "the outer main's length".
#[test]
fn a_nested_instance_plays_on_the_instance_around_it() {
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x42);
    let page = f.doc.first_page();
    let frame = |id, parent, index, at: (f64, f64), name: &str| Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    };
    let (inner, outer) = (ids.mint(), ids.mint());
    f.doc
        .apply(&Transaction(vec![
            frame(inner, page, 1, (600.0, 0.0), "Dot"),
            Operation::SetComponent {
                id: inner,
                component: true,
            },
            frame(outer, page, 2, (700.0, 0.0), "Row"),
            Operation::SetComponent {
                id: outer,
                component: true,
            },
            Operation::SetTimeline {
                id: outer,
                timeline: Some(Timeline {
                    length_ms: 2000,
                    ..Timeline::default()
                }),
            },
        ]))
        .unwrap();
    // The dot inside the row, keyed by the row's timeline.
    let (tx, nested) =
        mastik_core::build::place_instance(&f.doc, &mut ids, inner, outer, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let mut keyed = track(
        Property::X,
        &[
            (0, Value::Number(0.0), Ease::default()),
            (1000, Value::Number(20.0), Ease::default()),
        ],
    );
    keyed.by_parent = true;
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: nested,
            tracks: keyed_by_position([keyed]),
        }]))
        .unwrap();
    let (tx, _) =
        mastik_core::build::place_instance(&f.doc, &mut ids, outer, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains("animation-duration: calc(2000ms / var(--m-speed, 1));"),
        "the outer main's length: {css}"
    );
    assert!(
        css.contains("animation-play-state: var(--m-play, running)"),
        "{css}"
    );
    assert!(
        css.contains("--m-delay: 0ms;"),
        "the row sets its clock: {css}"
    );
}

/// A nested instance that sets its own clock, since its inside plays, and is
/// keyed by the instance around it reads that instance's clock as `--p-*`,
/// which its parent element passes down from the `--m-*` there.
///
/// flip: `Walk::animate` reading a clock-setting root's timeline around it as
/// `Reads::Instance` → fails at "the row's timeline".
#[test]
fn a_nested_root_setting_its_clock_reads_the_one_around_it() {
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x44);
    let page = f.doc.first_page();
    let frame = |id, parent, index, at: (f64, f64), name: &str| Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    };
    let keys = [
        (0, Value::Number(0.0), Ease::default()),
        (1000, Value::Number(20.0), Ease::default()),
    ];
    let (inner, pip, outer) = (ids.mint(), ids.mint(), ids.mint());
    f.doc
        .apply(&Transaction(vec![
            frame(inner, page, 1, (600.0, 0.0), "Dot"),
            frame(pip, inner, 0, (0.0, 0.0), "Pip"),
            Operation::SetComponent {
                id: inner,
                component: true,
            },
            Operation::SetTracks {
                id: pip,
                tracks: keyed_by_position([track(Property::Y, &keys)]),
            },
            frame(outer, page, 2, (700.0, 0.0), "Row"),
            Operation::SetComponent {
                id: outer,
                component: true,
            },
            Operation::SetTimeline {
                id: outer,
                timeline: Some(Timeline {
                    length_ms: 2000,
                    ..Timeline::default()
                }),
            },
        ]))
        .unwrap();
    let (tx, nested) =
        mastik_core::build::place_instance(&f.doc, &mut ids, inner, outer, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let mut keyed = track(Property::X, &keys);
    keyed.by_parent = true;
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: nested,
            tracks: keyed_by_position([keyed]),
        }]))
        .unwrap();
    let (tx, _) =
        mastik_core::build::place_instance(&f.doc, &mut ids, outer, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let dot = rule(&css, "  .dot");
    assert!(
        dot.contains("animation-duration: calc(2000ms / var(--p-speed, 1));"),
        "the row's timeline: {dot}"
    );
    assert!(
        dot.contains("animation-delay: var(--p-delay, 0ms);"),
        "{dot}"
    );
    assert!(
        dot.contains("animation-play-state: var(--p-play, running);"),
        "{dot}"
    );
    let row = rule(&css, ".row");
    assert!(
        row.contains("--p-delay: var(--m-delay, 0ms);"),
        "the row's clock, passed down: {row}"
    );
    assert!(row.contains("--m-delay: 0ms;"), "{row}");
    assert!(
        rule(&css, ".dot").contains("--m-delay: 0ms;"),
        "the dot sets its own: {css}"
    );
}

/// A main with its root keyed on its own timeline, beside the screen, and its
/// instance on the screen keyed by the screen's timeline too: x and opacity
/// by both owners.
fn two_owners() -> Fixture {
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x43);
    let page = f.doc.first_page();
    let main = ids.mint();
    let keys = |a: f64, b: f64| {
        [
            (0, Value::Number(a), Ease::default()),
            (800, Value::Number(b), Ease::default()),
        ]
    };
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: main,
                parent: page,
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(40.0, 40.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((600.0, 0.0))),
                name: Some("Loader".into()),
            },
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTimeline {
                id: main,
                timeline: Some(Timeline {
                    length_ms: 1600,
                    repeat: Repeat::Forever,
                    ..Timeline::default()
                }),
            },
            Operation::SetTracks {
                id: main,
                tracks: keyed_by_position([
                    track(Property::X, &keys(0.0, 20.0)),
                    track(Property::Opacity, &keys(1.0, 0.5)),
                ]),
            },
        ]))
        .unwrap();
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut ids, main, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let mut tracks: Vec<Track> = f
        .doc
        .get(instance)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| (**t).clone())
        .collect();
    assert_eq!(tracks.len(), 2, "the copy follows its main's tracks");
    for (p, a, b) in [(Property::X, 0.0, -10.0), (Property::Opacity, 1.0, 0.0)] {
        let mut t = track(p, &keys(a, b));
        t.by_parent = true;
        tracks.push(t);
    }
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: instance,
            tracks: keyed_by_position(tracks),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    f
}

/// An instance root keyed by both owners plays both: the timeline around it
/// animates `--p-*` on the screen's clock, its main's `--m-*` on its own, one
/// value per animation in each list; offsets add and opacities multiply.
///
/// flip: `motion::scope` leaving the main's tracks out of a root keyed by both
/// → fails at "both play".
#[test]
fn an_instance_root_keyed_by_both_owners_plays_both() {
    let f = two_owners();
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let anim = rule(&css, "  .loader");
    assert!(
        anim.contains("animation-name: loader-x, loader-op, loader-p-x, loader-p-op;"),
        "both play: {css}"
    );
    assert!(
        anim.contains(
            "animation-duration: calc(1600ms / var(--m-speed, 1)), \
             calc(1600ms / var(--m-speed, 1)), 1000ms, 1000ms;"
        ),
        "{anim}"
    );
    assert!(
        anim.contains(
            "animation-iteration-count: var(--m-iter, infinite), var(--m-iter, infinite), 1, 1;"
        ),
        "{anim}"
    );
    let own = rule(&css, ".loader");
    assert!(
        own.contains("var(--p-x, 0px) + var(--m-x, 0px))"),
        "offsets add: {own}"
    );
    assert!(
        own.contains("opacity: calc(var(--p-op, 1) * var(--m-op, 1));"),
        "opacities multiply: {own}"
    );
    assert!(css.contains("@property --p-x {"), "{css}");
    assert!(css.contains("@keyframes loader-p-x {"), "{css}");
    assert!(
        !out.motion.iter().any(|m| m.contains("left out")),
        "{:?}",
        out.motion
    );
    // A component's use is its root's element, whose own rule the use's wins.
    let out = Target::React.export(&f.doc, &f.res, &[f.board]);
    assert!(
        out.motion.iter().any(|m| m
            == "frame “Loader”: its use and its component's root are one element, so the \
                timeline around it is written and its main's keys on the root are left out"),
        "{:?}",
        out.motion
    );
}
