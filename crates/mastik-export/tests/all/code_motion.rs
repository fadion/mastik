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
    item::keyed_by_position,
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

/// An instance whose root its main keys plays that root's tracks on the clock
/// it sets itself, so a use's delay holds its root back too, not only what is
/// inside it.
///
/// flip: `Walk::animate` reading such a root as `Reads::Parent` → fails at "the
/// root waits its own delay".
#[test]
fn a_root_its_main_keys_plays_on_its_own_clock() {
    use mastik_core::motion::InstanceClock;
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x45);
    let page = f.doc.first_page();
    let main = ids.mint();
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
                name: Some("Tile".into()),
            },
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTracks {
                id: main,
                tracks: keyed_by_position([track(
                    Property::Opacity,
                    &[
                        (0, Value::Number(0.0), Ease::default()),
                        (400, Value::Number(1.0), Ease::default()),
                    ],
                )]),
            },
        ]))
        .unwrap();
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut ids, main, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.doc
        .apply(&Transaction(vec![Operation::SetClock {
            id: instance,
            clock: InstanceClock {
                delay_ms: Some(700),
                ..InstanceClock::default()
            },
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(css.contains("--m-delay: 700ms;"), "the use's delay: {css}");
    let animated = rule(&css, "  .tile");
    assert!(
        animated.contains("animation-delay: var(--m-delay, 0ms);"),
        "the root waits its own delay: {animated}"
    );
    assert!(!css.contains("--p-delay"), "no clock passed down: {css}");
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

/// A list's stagger delays each row by its place: the clock each row sets for
/// its inside, and the fade it takes from the screen, start 0, 100 and 200 ms
/// late.
///
/// flip: `instance_clock` leaving out `stagger_ms` → fails at "row 1's clock";
/// `Walk::animate`'s wait leaving it out → fails at "row 1's fade".
#[test]
fn a_lists_stagger_delays_each_row() {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{DataSet, List, Source};
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x46);
    let page = f.doc.first_page();
    let (main, dot) = (ids.mint(), ids.mint());
    f.doc
        .apply(&Transaction(vec![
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
    let (tx, item) =
        mastik_core::build::place_instance(&f.doc, &mut ids, main, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let mut fade = track(
        Property::Opacity,
        &[
            (0, Value::Number(0.0), Ease::default()),
            (600, Value::Number(1.0), Ease::default()),
        ],
    );
    fade.by_parent = true;
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: item,
            tracks: keyed_by_position([fade]),
        }]))
        .unwrap();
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
    let res = Resolved::rebuild(&f.doc);
    let (tx, l) = mastik_core::list::make(&f.doc, &res, &mut ids, item, Source::New(set)).unwrap();
    f.doc.apply(&tx).unwrap();
    let staggered = List {
        stagger_ms: 100,
        ..f.doc.get(l).unwrap().list().unwrap().clone()
    };
    f.doc
        .apply(&Transaction(vec![Operation::SetList {
            id: l,
            list: Some(Box::new(staggered)),
        }]))
        .unwrap();
    mastik_core::list::regenerate_outside_history(&mut f.doc, &[l]);
    assert_eq!(
        f.doc.get(l).unwrap().list().unwrap().copies.len(),
        2,
        "fixture: three rows"
    );
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    for (ms, row) in [(0, "the template's"), (100, "row 1's"), (200, "row 2's")] {
        assert!(
            css.contains(&format!("--m-delay: {ms}ms;")),
            "{row} clock: {css}"
        );
        assert!(
            css.contains(&format!("animation-delay: {ms}ms;")),
            "{row} fade: {css}"
        );
    }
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

    // The timeline around it starting on entering the view, the row passes its
    // start too, and the dot waits on that one.
    f.doc
        .apply(&Transaction(vec![Operation::SetTimeline {
            id: outer,
            timeline: Some(Timeline {
                length_ms: 2000,
                start: mastik_core::motion::Start::InView,
                ..Timeline::default()
            }),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let css = file(
        &Target::Html.export(&f.doc, &f.res, &[f.board]),
        "styles.css",
    );
    let enters = format!(
        "--m-enter-row-{} play-once",
        outer.to_wire().replace(':', "-")
    );
    let row = rule(&css, ".row");
    assert!(
        row.contains(&format!("--p-start: var(--m-start, {enters});")),
        "the row's start, passed down: {row}"
    );
    let dot = rule(&css, "  .dot");
    assert!(
        dot.contains(&format!("animation-trigger: var(--p-start, {enters});")),
        "the row's start: {dot}"
    );
}

/// An inserted icon moved out onto the page owns its keys, as the editor and the
/// player have it, though it is no screen.
/// flip: `scope` asking `is_page_frame` → fails at "its keys".
#[test]
fn an_icon_on_the_page_plays_its_own_keys() {
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x47);
    let (icon, art) = (ids.mint(), ids.mint());
    let turn = track(
        Property::Rotation,
        &[
            (0, Value::Number(0.0), Ease::default()),
            (1000, Value::Number(360.0), Ease::default()),
        ],
    );
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: icon,
                parent: f.doc.first_page(),
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(24.0, 24.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((600.0, 0.0))),
                name: Some("Spinner".into()),
            },
            Operation::CreateNode {
                id: art,
                parent: icon,
                index: 0,
                kind: rect(20.0, 20.0),
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: art,
                fills: keyed_by_position([solid(0, 0, 0)]),
            },
            Operation::SetCredit {
                id: icon,
                credit: Some(Box::new(mastik_core::Credit {
                    kind: mastik_core::CreditKind::Icon,
                    text: "Icons by Lucide, ISC".into(),
                    author: "Lucide".into(),
                    author_url: String::new(),
                    provider: "Lucide".into(),
                    provider_url: String::new(),
                    source_url: String::new(),
                    licence: "ISC".into(),
                    licence_url: String::new(),
                    required: false,
                    inserted: "2026-11-08".into(),
                })),
            },
            Operation::SetTracks {
                id: icon,
                tracks: keyed_by_position([turn]),
            },
        ]))
        .unwrap();
    assert!(mastik_core::query::is_icon_frame(&f.doc, icon));
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[icon]);
    let css = file(&out, "styles.css");
    assert_eq!(css.matches("@keyframes").count(), 1, "its keys: {css}");
}

/// Three levels of roots that each set their own clock, the middle one keyed
/// by the outer instance and holding the inner one directly, keyed by the
/// middle's timeline: the middle reads the outer clock in one set of passed
/// properties and passes its own down to the inner in the other, so it never
/// shadows what it reads.
///
/// flip: `motion::passed_set` answering one set at every depth → fails at
/// "the middle passes its own in the other set".
#[test]
fn a_root_passing_its_clock_down_keeps_the_one_it_reads() {
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x45);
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
    let timeline = |id, length_ms| Operation::SetTimeline {
        id,
        timeline: Some(Timeline {
            length_ms,
            ..Timeline::default()
        }),
    };
    let around = |id| {
        let mut keyed = track(Property::X, &keys);
        keyed.by_parent = true;
        Operation::SetTracks {
            id,
            tracks: keyed_by_position([keyed]),
        }
    };
    let (pip, bead, dot, spot, row) = (ids.mint(), ids.mint(), ids.mint(), ids.mint(), ids.mint());
    f.doc
        .apply(&Transaction(vec![
            frame(pip, page, 1, (600.0, 0.0), "Pip"),
            frame(bead, pip, 0, (0.0, 0.0), "Bead"),
            Operation::SetComponent {
                id: pip,
                component: true,
            },
            Operation::SetTracks {
                id: bead,
                tracks: keyed_by_position([track(Property::Y, &keys)]),
            },
            frame(dot, page, 2, (700.0, 0.0), "Dot"),
            frame(spot, dot, 0, (0.0, 0.0), "Spot"),
            Operation::SetComponent {
                id: dot,
                component: true,
            },
            Operation::SetTracks {
                id: spot,
                tracks: keyed_by_position([track(Property::Y, &keys)]),
            },
            timeline(dot, 1500),
            frame(row, page, 3, (800.0, 0.0), "Row"),
            Operation::SetComponent {
                id: row,
                component: true,
            },
            timeline(row, 2000),
        ]))
        .unwrap();
    let (tx, inner) = mastik_core::build::place_instance(&f.doc, &mut ids, pip, dot, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.doc.apply(&Transaction(vec![around(inner)])).unwrap();
    let (tx, middle) =
        mastik_core::build::place_instance(&f.doc, &mut ids, dot, row, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.doc.apply(&Transaction(vec![around(middle)])).unwrap();
    let (tx, _) = mastik_core::build::place_instance(&f.doc, &mut ids, row, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let row = rule(&css, ".row");
    assert!(
        row.contains("--p-delay: var(--m-delay, 0ms);"),
        "the row's clock, passed down: {row}"
    );
    let dot = rule(&css, ".dot");
    assert!(
        dot.contains("--q-delay: var(--m-delay, 0ms);"),
        "the middle passes its own in the other set: {dot}"
    );
    assert!(!dot.contains("--p-delay:"), "{dot}");
    assert!(
        rule(&css, "  .dot").contains("calc(2000ms / var(--p-speed, 1))"),
        "the middle plays the row's timeline on the row's clock: {css}"
    );
    assert!(
        rule(&css, "  .pip").contains("calc(1500ms / var(--q-speed, 1))"),
        "the inner plays the middle's timeline on the middle's clock: {css}"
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

/// A 1 s screen, “Stage”, keyed on the rest of the keyable set: a stroked
/// frame with a child (stroke colour, stroke width, radius), a chip with a
/// drop shadow and a layer blur (each shadow number, its colour and the
/// blur), a pane with a background blur, a box resized, a layer hidden at its
/// design time shown by its visibility track, and one hidden in a row's flow.
fn dressed() -> Fixture {
    use mastik_core::container::{Display, Flex};
    use mastik_core::effect::{Effect, EffectKind, Shadow};
    use mastik_core::kurbo::Vec2;
    use mastik_core::node::Stroke;
    let mut ids = IdSource::new(0x50);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, panel, inner, chip, pane, boxed, peek, row, tag] = [(); 9].map(|_| ids.mint());
    let artboard = |w, h| NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let mut ops = vec![Operation::CreateNode {
        id: board,
        parent: page,
        index: 0,
        kind: artboard(400.0, 300.0),
        transform: None,
        name: Some("Stage".into()),
    }];
    for (id, parent, index, name, kind, at) in [
        (
            panel,
            board,
            0,
            "Panel",
            artboard(120.0, 80.0),
            (20.0, 20.0),
        ),
        (inner, panel, 0, "Inner", rect(20.0, 20.0), (10.0, 10.0)),
        (chip, board, 1, "Chip", rect(60.0, 30.0), (200.0, 20.0)),
        (pane, board, 2, "Pane", rect(60.0, 30.0), (200.0, 100.0)),
        (boxed, board, 3, "Box", rect(50.0, 40.0), (20.0, 150.0)),
        (peek, board, 4, "Peek", rect(30.0, 30.0), (300.0, 150.0)),
        (row, board, 5, "Row", artboard(200.0, 60.0), (100.0, 220.0)),
        (tag, row, 0, "Tag", rect(20.0, 20.0), (0.0, 0.0)),
    ] {
        ops.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(Affine::translate(at)),
            name: Some(name.into()),
        });
        ops.push(Operation::SetFills {
            id,
            fills: keyed_by_position([solid(200, 200, 200)]),
        });
    }
    let red = Color::from_rgba8(255, 0, 0, 255);
    ops.push(Operation::SetStrokes {
        id: panel,
        strokes: keyed_by_position([Stroke {
            brush: Brush::Solid(red).into(),
            width: 2.0,
            ..Stroke::default()
        }]),
    });
    ops.push(Operation::SetEffects {
        id: chip,
        effects: keyed_by_position([
            Effect::new(EffectKind::DropShadow(Shadow {
                offset: Vec2::new(4.0, 6.0),
                blur: 8.0,
                color: Color::from_rgba8(0, 0, 0, 255),
                ..Shadow::default()
            })),
            Effect::new(EffectKind::LayerBlur {
                radius: 4.0,
                ramp: None,
            }),
        ]),
    });
    ops.push(Operation::SetEffects {
        id: pane,
        effects: keyed_by_position([Effect::new(EffectKind::BackgroundBlur {
            radius: 10.0,
            ramp: None,
        })]),
    });
    for id in [peek, tag] {
        ops.push(Operation::SetVisible { id, visible: false });
    }
    ops.push(Operation::SetDisplay {
        id: row,
        display: Some(Display::Flex(Flex::default())),
    });
    ops.push(Operation::SetTimeline {
        id: board,
        timeline: Some(Timeline {
            length_ms: 1000,
            ..Timeline::default()
        }),
    });
    let n = Value::Number;
    let lin = Ease::Curve(Easing::Linear);
    let num = |p, a, b| track(p, &[(0, n(a), lin), (500, n(b), lin)]);
    let item = ItemId::positional;
    let blue = Value::Color(Color::from_rgba8(0, 0, 255, 255));
    let shown = || {
        track(
            Property::Visible,
            &[(0, n(0.0), lin), (400, n(1.0), lin), (800, n(0.0), lin)],
        )
    };
    for (id, tracks) in [
        (
            panel,
            vec![
                track(
                    Property::StrokeColor(item(0)),
                    &[(0, Value::Color(red), lin), (500, blue, lin)],
                ),
                num(Property::StrokeWidth(item(0)), 2.0, 6.0),
                num(Property::Radius, 0.0, 12.0),
            ],
        ),
        (
            chip,
            vec![
                num(Property::ShadowX(item(0)), 4.0, 0.0),
                num(Property::ShadowY(item(0)), 6.0, 12.0),
                num(Property::ShadowBlur(item(0)), 8.0, 20.0),
                num(Property::ShadowSpread(item(0)), 0.0, 4.0),
                track(
                    Property::ShadowColor(item(0)),
                    &[(0, Value::Color(red), lin), (500, blue, lin)],
                ),
                num(Property::Blur(item(1)), 4.0, 0.0),
            ],
        ),
        (pane, vec![num(Property::Blur(item(0)), 10.0, 24.0)]),
        (
            boxed,
            vec![
                num(Property::Width, 50.0, 100.0),
                num(Property::Height, 40.0, 10.0),
            ],
        ),
        (peek, vec![shown()]),
        (tag, vec![shown()]),
    ] {
        ops.push(Operation::SetTracks {
            id,
            tracks: keyed_by_position(tracks),
        });
    }
    doc.apply(&Transaction(ops)).unwrap();
    let res = Resolved::rebuild(&doc);
    Fixture {
        doc,
        res,
        board,
        keyed: true,
    }
}

/// The registration of `property` in `css`: its syntax.
fn registered(css: &str, property: &str, syntax: &str) -> bool {
    css.contains(&format!(
        "@property {property} {{\n  syntax: '{syntax}';\n  inherits: false;"
    ))
}

/// A stroke's colour and width and a frame's corners each animate a registered
/// property the outline and `border-radius` read, the design beside them; the
/// part of the stroke drawn over the children inherits the frame's values.
///
/// flip: `paint` leaving out the over-children stroke's `inherit` → fails at
/// "reads the frame's animated values"; `value_through` refusing a radius where
/// none is drawn → fails at "corners from 0 animate".
#[test]
fn strokes_and_corners_animate_through_registered_properties() {
    let f = dressed();
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(registered(&css, "--m-stroke-color", "<color>"), "{css}");
    assert!(registered(&css, "--m-stroke-width", "<length>"), "{css}");
    assert!(
        registered(&css, "--m-radius", "<length>"),
        "corners from 0 animate: {css}"
    );
    assert!(
        rule(&css, "  .panel")
            .contains("animation-name: panel-stroke-color, panel-stroke-width, panel-radius;"),
        "{css}"
    );
    assert!(
        css.contains("@keyframes panel-stroke-color {\n  0% { --m-stroke-color: #ff0000; }\n  50%, 100% { --m-stroke-color: #0000ff; }\n}"),
        "{css}"
    );
    assert!(
        css.contains("@keyframes panel-stroke-width {\n  0% { --m-stroke-width: 2px; }\n  50%, 100% { --m-stroke-width: 6px; }\n}"),
        "{css}"
    );
    let panel = rule(&css, ".panel");
    assert!(panel.contains("--m-stroke-color: #ff0000;"), "{panel}");
    assert!(panel.contains("--m-stroke-width: 2px;"), "{panel}");
    assert!(
        panel.contains(
            "outline: calc(var(--m-stroke-width, 2px) * 0.5) solid var(--m-stroke-color, #ff0000);"
        ),
        "{panel}"
    );
    assert!(
        panel.contains("--m-radius: 0;\n  border-radius: var(--m-radius, 0);"),
        "the design's square corners: {panel}"
    );
    let over = rule(&css, ".panel-stroke");
    assert!(
        over.contains("--m-stroke-color: inherit;\n  --m-stroke-width: inherit;"),
        "reads the frame's animated values: {over}"
    );
    assert!(
        over.contains("outline-offset: calc(var(--m-stroke-width, 2px) * -0.5);"),
        "{over}"
    );
}

/// A 1 s screen holding a ring whose stroke is trimmed to its first quarter, its
/// trim's end keyed from there to the whole ring.
fn trimmed_ring() -> Fixture {
    use mastik_core::node::Stroke;
    let mut ids = IdSource::new(0x5A);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let (board, ring) = (ids.mint(), ids.mint());
    let n = Value::Number;
    let lin = Ease::Curve(Easing::Linear);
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
            name: Some("Stage".into()),
        },
        Operation::CreateNode {
            id: ring,
            parent: board,
            index: 0,
            kind: NodeKind::Ellipse {
                size: Size::new(100.0, 100.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((50.0, 50.0))),
            name: Some("Ring".into()),
        },
        Operation::SetStrokes {
            id: ring,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgba8(0, 0, 255, 255)).into(),
                width: 4.0,
                trim: mastik_core::Trim {
                    start: 0.0,
                    end: 0.25,
                },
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
    ]))
    .unwrap();
    let item = doc.get(ring).unwrap().paint().strokes[0].id;
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: ring,
        tracks: keyed_by_position([track(
            Property::TrimEnd(item),
            &[(0, n(0.25), lin), (1000, n(1.0), lin)],
        )]),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    Fixture {
        doc,
        res,
        board,
        keyed: true,
    }
}

/// A ring whose stroke's trim is keyed is written as inline SVG whose stroke
/// draws its whole outline through a one-dash pattern over `pathLength="1"`,
/// read from `--m-trim-start` and `--m-trim-end`, which the picture's element
/// animates and its stroke inherits; the static SVG writer draws the trim cut.
///
/// flip: `stroke_attr` leaving out the dash pattern for a listed stroke → fails
/// at "the dash reads the trim".
#[test]
fn a_keyed_trim_plays_through_the_dash_pattern() {
    let Fixture {
        doc, res, board, ..
    } = trimmed_ring();
    let out = Target::Html.export(&doc, &res, &[board]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains("@property --m-trim-end {\n  syntax: '<number>';\n  inherits: true;"),
        "registered, inherited: {css}"
    );
    assert!(
        css.contains("@keyframes ring-trim-end {\n  0% { --m-trim-end: 0.25; }\n  100% { --m-trim-end: 1; }\n}"),
        "{css}"
    );
    assert!(rule(&css, ".ring").contains("--m-trim-end: 0.25;"), "{css}");
    let html = file(&out, "index.html");
    assert!(
        html.contains(r#"pathLength="1""#)
            && html.contains(
                "stroke-dasharray: calc(var(--m-trim-end, 0.25) - var(--m-trim-start, 0)) 2"
            ),
        "the dash reads the trim: {html}"
    );
    assert!(
        !out.motion.iter().any(|m| m.contains("left out")),
        "{:?}",
        out.motion
    );
    let svg = mastik_export::svg::svg_with(&doc, &res, &[board], mastik_core::ExportText::Live);
    assert!(
        !svg.svg.contains("pathLength"),
        "the static writer draws the cut: {}",
        svg.svg
    );
}

/// Beside the ring keying its trim end, an *Arc* trimmed to 0.75 keys only its
/// trim start: its element and its animated SVG group set its design end too,
/// since the registered `--m-trim-end` never falls back to the dash's 0.75.
///
/// flip: `Walk::value_through` setting only the keyed end's design → fails at
/// "the arc's end in HTML"; `Layer::anims` doing so → fails at "the arc's end
/// in the animated SVG".
#[test]
fn a_stroke_keyed_on_one_trim_end_sets_the_others_design() {
    use mastik_core::node::Stroke;
    let Fixture { mut doc, board, .. } = trimmed_ring();
    let mut ids = IdSource::new(0x5B);
    let arc = ids.mint();
    let lin = Ease::Curve(Easing::Linear);
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: arc,
            parent: board,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(60.0, 60.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((20.0, 20.0))),
            name: Some("Arc".into()),
        },
        Operation::SetStrokes {
            id: arc,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::from_rgba8(255, 0, 0, 255)).into(),
                width: 4.0,
                trim: mastik_core::Trim {
                    start: 0.0,
                    end: 0.75,
                },
                ..Stroke::default()
            }]),
        },
    ]))
    .unwrap();
    let item = doc.get(arc).unwrap().paint().strokes[0].id;
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: arc,
        tracks: keyed_by_position([track(
            Property::TrimStart(item),
            &[
                (0, Value::Number(0.0), lin),
                (1000, Value::Number(0.5), lin),
            ],
        )]),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = Target::Html.export(&doc, &res, &[board]);
    let css = file(&out, "styles.css");
    assert!(
        rule(&css, ".arc").contains("--m-trim-end: 0.75;"),
        "the arc's end in HTML: {css}"
    );
    let spec = mastik_core::ExportSpec {
        motion: mastik_core::SvgMotion::Animated,
        ..mastik_core::ExportSpec::new(
            mastik_core::ExportFormat::Svg,
            mastik_core::ExportScale::default(),
        )
    };
    let svg = mastik_export::svg::svg_spec(&doc, &res, board, &spec).svg;
    assert!(
        svg.contains("--m-trim-end:0.75"),
        "the arc's end in the animated SVG: {svg}"
    );
}

/// In a browser asking for reduced motion, the trimmed ring's dash pattern
/// draws the quarter the canvas cuts. Skipped without a browser, except on CI.
///
/// flip: `stroke_attr` writing the dash's gap as 0 → fails at "the trim at
/// rest", the whole ring drawn.
#[test]
fn a_trimmed_ring_at_rest_is_the_design() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let f = trimmed_ring();
    let dir = std::env::temp_dir().join(format!(
        "mastik-code-trim-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let found = mastik_export::code::fidelity::check(&f.doc, &f.res, &[f.board], &browser, &dir)
        .expect("the check runs");
    assert!(found.holds(), "the trim at rest: {found:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 1 s screen holding a card filled with a red-to-blue linear gradient, its
/// second stop's colour keyed from blue to green.
fn keyed_stop() -> Fixture {
    let mut ids = IdSource::new(0x5B);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let (board, card) = (ids.mint(), ids.mint());
    let red = Color::from_rgba8(255, 0, 0, 255);
    let blue = Color::from_rgba8(0, 0, 255, 255);
    let green = Color::from_rgba8(0, 255, 0, 255);
    let ramp = mastik_core::peniko::Gradient::new_linear((0.0, 0.0), (120.0, 0.0))
        .with_stops([red, blue].as_slice());
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 120.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Stage".into()),
        },
        Operation::CreateNode {
            id: card,
            parent: board,
            index: 0,
            kind: rect(120.0, 60.0),
            transform: Some(Affine::translate((40.0, 30.0))),
            name: Some("Card".into()),
        },
        Operation::SetFills {
            id: card,
            fills: keyed_by_position([Fill {
                brush: Brush::Gradient(ramp.into()).into(),
                visible: true,
            }]),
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
    let fill = doc.get(card).unwrap().paint().fills[0].id;
    let lin = Ease::Curve(Easing::Linear);
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: card,
        tracks: keyed_by_position([track(
            Property::StopColor { fill, stop: 1 },
            &[
                (0, Value::Color(blue), lin),
                (1000, Value::Color(green), lin),
            ],
        )]),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    Fixture {
        doc,
        res,
        board,
        keyed: true,
    }
}

/// A keyed gradient stop's colour is written through a registered colour in
/// the CSS gradient, its design value on the element, its keyframes beside.
///
/// flip: `paint` writing a gradient through `background_layer` whatever its
/// stops' tracks → fails at `--m-stop-color`'s registration, the track left out.
#[test]
fn a_keyed_stop_colour_plays_through_its_property() {
    let f = keyed_stop();
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(registered(&css, "--m-stop-color", "<color>"), "{css}");
    let card = rule(&css, ".card");
    assert!(
        card.contains("--m-stop-color: #0000ff;") && card.contains("var(--m-stop-color, #0000ff)"),
        "the stop reads its property: {card}"
    );
    assert!(
        css.contains("@keyframes card-stop-color {\n  0% { --m-stop-color: #0000ff; }\n  100% { --m-stop-color: #00ff00; }\n}"),
        "{css}"
    );
    assert!(
        !out.motion.iter().any(|m| m.contains("left out")),
        "{:?}",
        out.motion
    );
}

/// In a browser asking for reduced motion, the card's gradient with its keyed
/// stop draws as the canvas does. Skipped without a browser, except on CI.
///
/// flip: `paint` setting a stop's design value as another colour → fails at
/// "the gradient at rest".
#[test]
fn a_keyed_stop_at_rest_is_the_design() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let f = keyed_stop();
    let dir = std::env::temp_dir().join(format!(
        "mastik-code-stop-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let found = mastik_export::code::fidelity::check(&f.doc, &f.res, &[f.board], &browser, &dir)
        .expect("the check runs");
    assert!(found.holds(), "the gradient at rest: {found:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drop shadow's offset, blur and colour and an even blur's radius each
/// animate a registered property composed inside the one `filter` or
/// `backdrop-filter`, a radius halved into CSS's deviation; a shadow's spread,
/// which `drop-shadow()` lacks, is left out and reported.
///
/// flip: `effects` writing the shadow's blur as its deviation without its
/// property → fails at `--m-shadow-blur`'s registration, the track left out.
#[test]
fn shadows_and_blurs_animate_through_registered_properties() {
    let f = dressed();
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    for (p, syntax) in [
        ("--m-shadow-x", "<length>"),
        ("--m-shadow-y", "<length>"),
        ("--m-shadow-blur", "<length>"),
        ("--m-shadow-color", "<color>"),
        ("--m-blur", "<length>"),
    ] {
        assert!(registered(&css, p, syntax), "{p}: {css}");
    }
    let chip = rule(&css, ".chip");
    assert!(
        chip.contains(
            "filter: blur(calc(var(--m-blur, 4px) * 0.5)) drop-shadow(var(--m-shadow-x, 4px) \
             var(--m-shadow-y, 6px) calc(var(--m-shadow-blur, 8px) * 0.5) \
             var(--m-shadow-color, #000000));"
        ),
        "composed in one filter: {chip}"
    );
    for design in [
        "--m-blur: 4px;",
        "--m-shadow-x: 4px;",
        "--m-shadow-y: 6px;",
        "--m-shadow-blur: 8px;",
        "--m-shadow-color: #000000;",
    ] {
        assert!(chip.contains(design), "{design}: {chip}");
    }
    assert!(
        rule(&css, "  .chip").contains(
            "animation-name: chip-shadow-x, chip-shadow-y, chip-shadow-blur, chip-shadow-color, \
             chip-blur;"
        ),
        "{css}"
    );
    assert!(
        css.contains("@keyframes chip-shadow-blur {\n  0% { --m-shadow-blur: 8px; }\n  50%, 100% { --m-shadow-blur: 20px; }\n}"),
        "{css}"
    );
    let pane = rule(&css, ".pane");
    assert!(
        pane.contains("backdrop-filter: blur(calc(var(--m-blur, 10px) * 0.5));"),
        "{pane}"
    );
    assert!(
        css.contains("@keyframes pane-blur {\n  0% { --m-blur: 10px; }"),
        "{css}"
    );
    assert!(
        out.motion.iter().any(|m| m
            == "layer “Chip”: its shadow spread track is left out, since CSS's drop-shadow() \
                has no spread"),
        "{:?}",
        out.motion
    );
}

/// A fifth even blur on one layer has no property left to animate through,
/// and the report says so rather than that it is not drawn.
///
/// flip: `value_through` without the four-blur reason → fails at "at most
/// four".
#[test]
fn a_fifth_blur_is_reported_as_past_the_four() {
    use mastik_core::effect::{Effect, EffectKind};
    let mut f = dressed();
    let pane = f
        .doc
        .node_ids()
        .into_iter()
        .find(|id| f.doc.get(*id).is_some_and(|n| n.name() == "Pane"))
        .unwrap();
    let blur = |radius| Effect::new(EffectKind::LayerBlur { radius, ramp: None });
    let lin = Ease::Curve(Easing::Linear);
    let tracks = (0..5)
        .map(|i| {
            track(
                Property::Blur(ItemId::positional(i)),
                &[(0, Value::Number(2.0), lin), (500, Value::Number(8.0), lin)],
            )
        })
        .collect::<Vec<_>>();
    f.doc
        .apply(&Transaction(vec![
            Operation::SetEffects {
                id: pane,
                effects: keyed_by_position((0..5).map(|_| blur(2.0))),
            },
            Operation::SetTracks {
                id: pane,
                tracks: keyed_by_position(tracks),
            },
        ]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    assert!(
        out.motion
            .iter()
            .any(|m| m.starts_with("layer “Pane”") && m.contains("at most four blurs")),
        "at most four: {:?}",
        out.motion
    );
}

/// A box's width and height animate registered lengths that its `width` and
/// `height` read, the design beside them.
///
/// flip: `value_through` writing no size through its property → fails at
/// `--m-w`'s registration, the track left out.
#[test]
fn width_and_height_animate_through_registered_lengths() {
    let f = dressed();
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(registered(&css, "--m-w", "<length>"), "{css}");
    assert!(registered(&css, "--m-h", "<length>"), "{css}");
    let b = rule(&css, ".box");
    assert!(
        b.contains("width: var(--m-w, 50px);\n  height: var(--m-h, 40px);"),
        "read through: {b}"
    );
    assert!(b.contains("--m-w: 50px;\n  --m-h: 40px;"), "{b}");
    assert!(
        css.contains("@keyframes box-w {\n  0% { --m-w: 50px; }\n  50%, 100% { --m-w: 100px; }\n}"),
        "{css}"
    );
    assert!(
        css.contains("@keyframes box-h {\n  0% { --m-h: 40px; }\n  50%, 100% { --m-h: 10px; }\n}"),
        "{css}"
    );
}

/// A turned box whose size is keyed turns about its design centre in px, as
/// the player does, not CSS's default centre of the box as it animates.
///
/// flip: `Walk::animate` leaving the origin to CSS → fails at "about the
/// design centre".
#[test]
fn a_turned_box_with_a_keyed_size_turns_about_its_design_centre() {
    let mut f = dressed();
    let boxed = f
        .doc
        .get(f.board)
        .unwrap()
        .children()
        .iter()
        .copied()
        .find(|c| f.doc.get(*c).unwrap().name() == "Box")
        .expect("fixture: the box");
    f.doc
        .apply(&Transaction(vec![Operation::SetTransform {
            id: boxed,
            transform: Affine::translate((20.0, 150.0)) * Affine::rotate(0.5),
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let b = rule(&file(&out, "styles.css"), ".box").to_string();
    assert!(b.contains("transform: matrix("), "fixture: turned: {b}");
    assert!(
        b.contains("transform-origin: 25px 20px;"),
        "about the design centre: {b}"
    );
}

/// A layer hidden at its design time but keyed on visibility is still written,
/// hidden; its track animates `visibility`'s two keywords, each keyframe
/// stepping at its end. One hidden in a layout's flow is left out, since CSS
/// would keep its room.
///
/// flip: `Walk::node` eliding every hidden layer → fails at "written";
/// `keyframes` leaving a held track's eases alone → fails at "held".
#[test]
fn a_layer_with_a_visibility_track_is_written() {
    let f = dressed();
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    assert!(
        file(&out, "index.html").contains("class=\"peek\""),
        "written"
    );
    let css = file(&out, "styles.css");
    assert!(registered(&css, "--m-vis", "visible | hidden"), "{css}");
    let peek = rule(&css, ".peek");
    assert!(
        peek.contains("--m-vis: hidden;\n  visibility: var(--m-vis, hidden);"),
        "{peek}"
    );
    assert!(
        css.contains(
            "@keyframes peek-vis {\n  \
             0% { --m-vis: hidden; animation-timing-function: steps(1, jump-end); }\n  \
             40% { --m-vis: visible; animation-timing-function: steps(1, jump-end); }\n  \
             80%, 100% { --m-vis: hidden; }\n}"
        ),
        "held: {css}"
    );
    assert!(!file(&out, "index.html").contains("class=\"tag\""));
    assert!(
        out.motion.iter().any(|m| m
            == "layer “Tag”: its visibility track is left out, since it is hidden at its \
                design time in a layout's flow, where CSS would keep its room"),
        "{:?}",
        out.motion
    );
    assert_eq!(
        out.motion[0],
        "frame “Stage”: 12 tracks, written as 12 @keyframes, played on load"
    );
}

/// A child whose own visibility track shows it is hidden too while an
/// ancestor's track on the same timeline hides it: its keyframes are the two
/// folded, since CSS draws a visible element inside a hidden one.
///
/// flip: `anims_of` writing the child's own visibility track → fails at
/// "folded with the panel's".
#[test]
fn a_visibility_track_inside_a_hidden_ancestor_is_folded() {
    let mut f = dressed();
    let child = |f: &Fixture, of: NodeId, name: &str| {
        f.doc
            .get(of)
            .unwrap()
            .children()
            .iter()
            .copied()
            .find(|c| f.doc.get(*c).unwrap().name() == name)
            .unwrap()
    };
    let panel = child(&f, f.board, "Panel");
    let inner = child(&f, panel, "Inner");
    let n = Value::Number;
    let lin = Ease::Curve(Easing::Linear);
    let mut panel_tracks: Vec<Track> = f
        .doc
        .get(panel)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| t.value.clone())
        .collect();
    panel_tracks.push(track(
        Property::Visible,
        &[(0, n(1.0), lin), (600, n(0.0), lin)],
    ));
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTracks {
                id: panel,
                tracks: keyed_by_position(panel_tracks),
            },
            Operation::SetVisible {
                id: inner,
                visible: false,
            },
            Operation::SetTracks {
                id: inner,
                tracks: keyed_by_position([track(
                    Property::Visible,
                    &[(0, n(0.0), lin), (200, n(1.0), lin)],
                )]),
            },
        ]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains(
            "@keyframes inner-vis {\n  \
             0% { --m-vis: hidden; animation-timing-function: steps(1, jump-end); }\n  \
             20% { --m-vis: visible; animation-timing-function: steps(1, jump-end); }\n  \
             60%, 100% { --m-vis: hidden; }\n}"
        ),
        "folded with the panel's: {css}"
    );
    assert!(
        !out.motion.iter().any(|m| m.contains("around it is hidden")),
        "nothing left to report: {:?}",
        out.motion
    );
}

/// An ancestor's visibility key past the timeline's end never plays, so the
/// fold leaves it out as the player does, and the child shows from the start;
/// under a panel hidden in its design, it never shows; its own unplayed track
/// folds as shown, so the panel's hidden start reaches it.
/// flip: `all_shown` sampling keys past the length → fails at "shown at 0%";
/// `all_shown` dropping a track with no played key → fails at "never shown
/// under a hidden panel"; returning no keys when the first track has none
/// played → fails at "hidden with the panel at 0%".
#[test]
fn a_visibility_key_past_the_end_does_not_fold() {
    let mut f = dressed();
    let child = |f: &Fixture, of: NodeId, name: &str| {
        f.doc
            .get(of)
            .unwrap()
            .children()
            .iter()
            .copied()
            .find(|c| f.doc.get(*c).unwrap().name() == name)
            .unwrap()
    };
    let panel = child(&f, f.board, "Panel");
    let inner = child(&f, panel, "Inner");
    let length = f.doc.get(f.board).unwrap().timeline().unwrap().length_ms;
    let n = Value::Number;
    let lin = Ease::Curve(Easing::Linear);
    let mut panel_tracks: Vec<Track> = f
        .doc
        .get(panel)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| t.value.clone())
        .collect();
    panel_tracks.push(track(Property::Visible, &[(length + 500, n(0.0), lin)]));
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTracks {
                id: panel,
                tracks: keyed_by_position(panel_tracks),
            },
            Operation::SetTracks {
                id: inner,
                tracks: keyed_by_position([track(
                    Property::Visible,
                    &[(0, n(1.0), lin), (length * 6 / 10, n(0.0), lin)],
                )]),
            },
        ]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let frames = css
        .split("@keyframes inner-vis {")
        .nth(1)
        .and_then(|s| s.split("\n}").next())
        .expect("the inner layer's keyframes");
    assert!(
        frames.contains("0% { --m-vis: visible"),
        "shown at 0%: {frames}"
    );
    assert!(
        frames.contains("60%, 100% { --m-vis: hidden; }"),
        "{frames}"
    );

    // Hidden in its design, the panel stays hidden the whole run, so its child
    // never shows: the unplayed track folds as the design it leaves.
    f.doc
        .apply(&Transaction(vec![Operation::SetVisible {
            id: panel,
            visible: false,
        }]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let frames = css
        .split("@keyframes inner-vis {")
        .nth(1)
        .and_then(|s| s.split("\n}").next())
        .expect("the inner layer's keyframes under a hidden panel");
    assert!(
        !frames.contains("--m-vis: visible"),
        "never shown under a hidden panel: {frames}"
    );

    // The layer's own track whose only key is past the end folds as its design,
    // shown, so the panel's own hidden start still reaches it.
    let mut panel_tracks: Vec<Track> = f
        .doc
        .get(panel)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| t.value.clone())
        .filter(|t| t.property != Property::Visible)
        .collect();
    panel_tracks.push(track(
        Property::Visible,
        &[(0, n(0.0), lin), (length / 2, n(1.0), lin)],
    ));
    f.doc
        .apply(&Transaction(vec![
            Operation::SetVisible {
                id: panel,
                visible: true,
            },
            Operation::SetTracks {
                id: panel,
                tracks: keyed_by_position(panel_tracks),
            },
            Operation::SetTracks {
                id: inner,
                tracks: keyed_by_position([track(
                    Property::Visible,
                    &[(length + 500, n(1.0), lin)],
                )]),
            },
        ]))
        .unwrap();
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let frames = css
        .split("@keyframes inner-vis {")
        .nth(1)
        .and_then(|s| s.split("\n}").next())
        .expect("the inner layer's keyframes with its own track unplayed");
    assert!(
        frames.contains("0% { --m-vis: hidden"),
        "hidden with the panel at 0%: {frames}"
    );
}

/// In a staggered list, a row's root and a layer inside it both play on the
/// row's clock, which carries the stagger, so the inside's visibility folds
/// with the root's in every row.
///
/// flip: `Walk::visibility_within` comparing the root's stagger with the
/// inside layer's → fails at "every row folds".
#[test]
fn a_staggered_rows_visibility_folds_with_its_root() {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{DataSet, List, Source};
    let mut f = fixture(false);
    let mut ids = IdSource::new(0x47);
    let page = f.doc.first_page();
    let (main, badge) = (ids.mint(), ids.mint());
    let n = Value::Number;
    let lin = Ease::Curve(Easing::Linear);
    f.doc
        .apply(&Transaction(vec![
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
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTracks {
                id: main,
                tracks: keyed_by_position([track(
                    Property::Visible,
                    &[(0, n(0.0), lin), (300, n(1.0), lin)],
                )]),
            },
            Operation::SetTracks {
                id: badge,
                tracks: keyed_by_position([track(
                    Property::Visible,
                    &[(0, n(1.0), lin), (600, n(0.0), lin)],
                )]),
            },
        ]))
        .unwrap();
    let (tx, item) =
        mastik_core::build::place_instance(&f.doc, &mut ids, main, f.board, None).unwrap();
    f.doc.apply(&tx).unwrap();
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
    let res = Resolved::rebuild(&f.doc);
    let (tx, l) = mastik_core::list::make(&f.doc, &res, &mut ids, item, Source::New(set)).unwrap();
    f.doc.apply(&tx).unwrap();
    let staggered = List {
        stagger_ms: 100,
        ..f.doc.get(l).unwrap().list().unwrap().clone()
    };
    f.doc
        .apply(&Transaction(vec![Operation::SetList {
            id: l,
            list: Some(Box::new(staggered)),
        }]))
        .unwrap();
    mastik_core::list::regenerate_outside_history(&mut f.doc, &[l]);
    assert_eq!(
        f.doc.get(l).unwrap().list().unwrap().copies.len(),
        2,
        "fixture: three rows"
    );
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    assert!(
        !out.motion.iter().any(|m| m.contains("around it is hidden")),
        "every row folds: {:?}",
        out.motion
    );
    let css = file(&out, "styles.css");
    assert!(css.contains("--m-delay: 200ms;"), "row 2's clock: {css}");
}

/// The darkness of the ink at `(x, y)` in Chrome, every animation of the page
/// written from `doc` paused `at` ms in, with no reduced-motion wrap.
fn ink_at_time(
    doc: &Document,
    res: &Resolved,
    board: NodeId,
    browser: &std::path::Path,
    at: f64,
    (x, y): (usize, usize),
) -> f64 {
    let out = Target::Html.export_with(
        doc,
        res,
        &[board],
        &Options {
            reduced_motion_wrap: false,
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "mastik-motion-clock-{}-{:?}-{at}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mastik_export::code::fidelity::write_page(&out, &dir).unwrap();
    let index = dir.join("index.html");
    let pause = format!(
        "<script>document.getAnimations().forEach(a => {{ a.pause(); a.currentTime = {at}; }});\
         </script></body>"
    );
    let html = std::fs::read_to_string(&index)
        .unwrap()
        .replace("</body>", &pause);
    std::fs::write(&index, html).unwrap();
    let shot = dir.join("shot.png");
    let args = [
        "--disable-gpu".to_string(),
        "--hide-scrollbars".to_string(),
        "--force-device-scale-factor=1".to_string(),
        "--force-color-profile=srgb".to_string(),
        "--virtual-time-budget=2000".to_string(),
        "--default-background-color=ffffffff".to_string(),
        "--window-size=600,600".to_string(),
        format!("--screenshot={}", shot.display()),
        format!("file://{}", index.display()),
    ];
    mastik_export::code::fidelity::headless(browser, &dir, &args).expect("the browser runs");
    let bytes = std::fs::read(&shot).expect("a screenshot");
    let _ = std::fs::remove_dir_all(&dir);
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let channels = info.line_size / info.width as usize;
    1.0 - f64::from(buf[y * info.line_size + x * channels]) / 255.0
}

/// Paused at three moments in Chrome, an instance's inside fades as the
/// evaluator plays it on the instance's clock — its delay, speed and
/// direction, which reach the inside as inherited `--m-*` values: the clock
/// plumbing played, not read as text.
///
/// flip: `instance_clock` writing `--m-speed: 1` → fails at the assertion, at
/// 450 ms.
#[test]
fn the_browser_plays_an_instance_clock_as_the_evaluator_does() {
    use mastik_core::motion::eval::{At, timeline_at};
    use mastik_core::motion::{Ends, InstanceClock};
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let mut ids = IdSource::new(0x48);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, main, dot] = [(); 3].map(|_| ids.mint());
    let frame = |w: f64, h: f64| NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let lin = Ease::Curve(Easing::Linear);
    let fade = track(
        Property::Opacity,
        &[
            (0, Value::Number(1.0), lin),
            (1000, Value::Number(0.0), lin),
        ],
    );
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: board,
            parent: page,
            index: 0,
            kind: frame(300.0, 200.0),
            transform: None,
            name: Some("Stage".into()),
        },
        Operation::CreateNode {
            id: main,
            parent: page,
            index: 1,
            kind: frame(100.0, 100.0),
            transform: Some(Affine::translate((600.0, 0.0))),
            name: Some("Card".into()),
        },
        Operation::CreateNode {
            id: dot,
            parent: main,
            index: 0,
            kind: rect(100.0, 100.0),
            transform: None,
            name: Some("Dot".into()),
        },
        Operation::SetFills {
            id: dot,
            fills: keyed_by_position([solid(0, 0, 0)]),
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
            tracks: keyed_by_position([fade.clone()]),
        },
    ]))
    .unwrap();
    let (tx, inst) = mastik_core::build::place_instance(&doc, &mut ids, main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    let own = InstanceClock {
        delay_ms: Some(200),
        speed: Some(2.0),
        direction: Some(Direction::Reverse),
        ends: Some(Ends::Both),
        ..InstanceClock::default()
    };
    doc.apply(&Transaction(vec![
        Operation::SetClock {
            id: inst,
            clock: own,
        },
        Operation::SetTransform {
            id: inst,
            transform: Affine::translate((50.0, 50.0)),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let clock = own.over(doc.get(main).unwrap().timeline().unwrap());
    for at in [100.0, 450.0, 600.0] {
        let got = ink_at_time(&doc, &res, board, &browser, at, (100, 100));
        let want = match timeline_at(&clock, 1000.0, at) {
            At::Ms(t) => mastik_core::motion::eval::sample(&fade, t)
                .number()
                .unwrap(),
            At::Design => 1.0,
        };
        assert!(
            (got - want).abs() < 0.03,
            "at {at} ms: browser {got}, evaluator {want}"
        );
    }
}

/// React and Vue carry the rest of the keyable set as HTML does, in each
/// component's stylesheet.
///
/// flip: `effects` writing the shadow's colour without its property → fails at
/// "the shadow's colour through its property", for React first.
#[test]
fn react_and_vue_play_the_rest_of_the_keyable_set() {
    let f = dressed();
    for (target, path) in [(Target::React, "App.module.css"), (Target::Vue, "App.vue")] {
        let out = target.export(&f.doc, &f.res, &[f.board]);
        let css = file(&out, path);
        assert!(
            css.contains("var(--m-shadow-color, #000000))"),
            "{}: the shadow's colour through its property: {css}",
            target.label()
        );
        assert!(registered(&css, "--m-shadow-color", "<color>"), "{css}");
        assert!(css.contains("@keyframes chip-shadow-color {"), "{css}");
        assert!(css.contains("visibility: var(--m-vis, hidden);"), "{css}");
    }
}

/// In a browser asking for reduced motion, the page keyed on the rest of the
/// keyable set draws its design: every `var()`'s fallback and design value is
/// the field as stored, and the layer hidden at its design time stays hidden.
/// Skipped without a browser, except on CI.
///
/// flip: `value_through` writing a visibility's design as `visible` → fails at
/// "the design at rest".
#[test]
fn the_dressed_page_at_rest_is_the_design() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let f = dressed();
    let dir = std::env::temp_dir().join(format!("mastik-code-dressed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let found = mastik_export::code::fidelity::check(&f.doc, &f.res, &[f.board], &browser, &dir)
        .expect("the check runs");
    assert!(found.holds(), "the design at rest: {found:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fill keyed before it was bound to a variable holds the variable's colour,
/// as the player does: no property animates it and the background is the token.
/// flip: `fill_props` without the binding check → fails at "no animated colour".
#[test]
fn a_fill_bound_after_it_was_keyed_holds_its_variable() {
    use mastik_core::variable::CollectionId;
    use mastik_core::{BrushSource, Cell, Mode, VarKind, Variable};
    let mut f = fixture(true);
    let card = f
        .doc
        .get(f.board)
        .unwrap()
        .children()
        .iter()
        .copied()
        .find(|&id| f.doc.get(id).unwrap().name() == "Card")
        .unwrap();
    let mut ids = IdSource::new(0x41);
    let (mode, brand) = (ids.mint_mode(), ids.mint_var());
    f.doc
        .apply(&Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: brand,
                    name: "brand".into(),
                    kind: VarKind::Color,
                    cells: [(mode, Cell::Color(Color::from_rgba8(60, 120, 240, 255)))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetFills {
                id: card,
                fills: keyed_by_position([Fill {
                    brush: BrushSource::Bound {
                        var: brand,
                        alpha: 1.0,
                    },
                    visible: true,
                }]),
            },
        ]))
        .unwrap();
    assert!(mastik_core::keying::bound(
        f.doc.get(card).unwrap(),
        Property::Fill(ItemId::positional(0))
    ));
    f.res = Resolved::rebuild(&f.doc);
    let out = html::html_of_with(&f.doc, &f.res, &[f.board], &Options::default());
    let css = file(&out, "styles.css");
    assert!(!css.contains("--m-color"), "no animated colour:\n{css}");
    assert!(css.contains("var(--brand"), "the token:\n{css}");
}
