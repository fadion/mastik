//! Code export of a timeline that follows the scroll: a scrolling frame
//! written as a scroll container, the same keyframes played on a scroll
//! timeline over its range, guarded by `@supports`, and the report saying what
//! each timeline follows.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{
    Drive, Ease, InstanceClock, Key, Property, Start, Timeline, Track, Value, ViewRange,
};
use mastik_core::peniko::Color;
use mastik_core::prototype::{
    Easing, EffectEnds, LayerPlay, Pin, ScrollAxis, ScrollEffect, ScrollProp,
};
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    item::keyed_by_position,
};
use mastik_export::code::{CodeExport, Target};

fn frame(w: f64, h: f64) -> NodeKind {
    NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

/// A 400×300 *Landing* screen holding a black *Header* that fades to 60% over a 1 s
/// timeline, and a *Feed* frame that scrolls down; the timeline follows
/// `drive` of the feed's id.
fn landing(drive: impl Fn(NodeId) -> Drive) -> (Document, Resolved, NodeId) {
    let mut ids = IdSource::new(0x5C);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [screen, header, feed, long] = [(); 4].map(|_| ids.mint());
    let at = |x: f64, y: f64| Some(Affine::translate((x, y)));
    let ops = vec![
        Operation::CreateNode {
            id: screen,
            parent: page,
            index: 0,
            kind: frame(400.0, 300.0),
            transform: None,
            name: Some("Landing".into()),
        },
        Operation::CreateNode {
            id: header,
            parent: screen,
            index: 0,
            kind: frame(400.0, 60.0),
            transform: at(0.0, 0.0),
            name: Some("Header".into()),
        },
        Operation::CreateNode {
            id: feed,
            parent: screen,
            index: 1,
            kind: frame(400.0, 240.0),
            transform: at(0.0, 60.0),
            name: Some("Feed".into()),
        },
        Operation::CreateNode {
            id: long,
            parent: feed,
            index: 0,
            kind: frame(400.0, 900.0),
            transform: at(0.0, 0.0),
            name: Some("List".into()),
        },
        Operation::SetFills {
            id: header,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::BLACK).into(),
                visible: true,
            }]),
        },
        Operation::SetPlay {
            id: feed,
            play: LayerPlay {
                scroll: ScrollAxis::Vertical,
                ..LayerPlay::default()
            },
        },
        Operation::SetTracks {
            id: header,
            tracks: keyed_by_position([Track {
                property: Property::Opacity,
                keys: [(0, 1.0), (400, 0.6)]
                    .into_iter()
                    .map(|(ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    })
                    .collect(),
                by_parent: false,
            }]),
        },
        Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline {
                length_ms: 1000,
                drive: drive(feed),
                ..Timeline::default()
            }),
        },
    ];
    doc.apply(&Transaction(ops)).unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, screen)
}

fn file(out: &CodeExport, path: &str) -> String {
    String::from_utf8(out.file(path).unwrap().to_vec()).unwrap()
}

/// The feed is a scroll container naming its scroll timeline, the screen
/// brings it into scope, and the header plays the keyframes a timeline over
/// time would write, on that timeline over 0–600 px, inside `@supports`; the
/// report says what it follows.
///
/// flip: `clock_decls` writing a scroll-driven rule's clock → fails at "no
/// length".
#[test]
fn a_timeline_following_a_frame_plays_on_its_scroll_timeline() {
    let (doc, res, screen) = landing(|feed| Drive::Scroll {
        frame: Some(feed),
        from: 0.0,
        to: 600.0,
    });
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    let feed = css
        .find(".feed {")
        .map(|at| &css[at..at + css[at..].find('}').unwrap()])
        .unwrap_or_else(|| panic!("the feed's rule: {css}"));
    assert!(
        feed.contains("overflow: hidden auto;"),
        "a scroll container: {feed}"
    );
    assert!(feed.contains("scrollbar-width: none;"), "{feed}");
    assert!(feed.contains("scroll-timeline: --m-feed-"), "{feed}");
    let supports = css
        .find("@supports (animation-timeline: scroll()) {")
        .unwrap_or_else(|| panic!("guarded: {css}"));
    let guarded = &css[supports..];
    assert!(guarded.contains("timeline-scope: --m-feed-"), "{css}");
    assert!(
        guarded.contains("animation-duration: auto;"),
        "no length: {css}"
    );
    assert!(guarded.contains("animation-timeline: --m-feed-"), "{css}");
    assert!(guarded.contains("animation-range: 0px 600px;"), "{css}");
    assert!(
        css.contains("40%, 100% { --m-op: 0.6; }"),
        "the time keyframes: {css}"
    );
    let report = out.motion.join("\n");
    assert!(
        report.contains("played with Feed's scroll from 0 to 600 px"),
        "{report}"
    );
}

/// The screen's own scroll is the page's: `scroll(root block)`.
#[test]
fn a_timeline_following_the_screen_plays_on_the_pages_scroll() {
    let (doc, res, screen) = landing(|_| Drive::Scroll {
        frame: None,
        from: 0.0,
        to: 300.0,
    });
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains("animation-timeline: scroll(root block);"),
        "{css}"
    );
    assert!(!css.contains("timeline-scope"), "nothing named: {css}");
}

/// The report names reduced motion as showing the design only while the
/// export wraps its timelines for it.
///
/// flip: `export_with` keeping the wrapped line when the wrap is off → fails
/// at "no reduced motion unwrapped".
#[test]
fn the_report_names_reduced_motion_only_when_wrapped() {
    let (doc, res, screen) = landing(|_| Drive::Scroll {
        frame: None,
        from: 0.0,
        to: 300.0,
    });
    for target in Target::ALL {
        let wrapped = target.export(&doc, &res, &[screen]).motion.join("\n");
        assert!(
            wrapped.contains(
                "Browsers without scroll-driven animations, and reduced motion, show the design"
            ),
            "wrapped: {wrapped}"
        );
        let options = mastik_export::code::Options {
            reduced_motion_wrap: false,
        };
        let bare = target
            .export_with(&doc, &res, &[screen], &options)
            .motion
            .join("\n");
        assert!(
            !bare.contains("reduced motion"),
            "no reduced motion unwrapped: {bare}"
        );
        assert!(
            bare.contains("Browsers without scroll-driven animations show the design"),
            "{bare}"
        );
    }
}

/// What the player holds at the design, code export writes still and reports:
/// a timeline following a frame that no longer scrolls, and a scroll effect
/// with no scrolling frame to follow. A screen's timeline in view is refused
/// by the document, so its arm is reached by no fixture.
///
/// flip: `Follows::of` answering a time clock for a frame that no longer
/// scrolls → fails at "holds the design".
#[test]
fn what_follows_no_scroll_holds_the_design() {
    let held = |out: &CodeExport, line: &str| {
        let css = file(out, "styles.css");
        assert!(
            !css.contains("animation-name: header-op"),
            "holds the design: {css}"
        );
        assert!(
            out.motion.iter().any(|l| l == line),
            "{line}: {:?}",
            out.motion
        );
    };
    let (mut doc, _, screen) = landing(|feed| Drive::Scroll {
        frame: Some(feed),
        from: 0.0,
        to: 600.0,
    });
    let feed = doc.get(screen).unwrap().children()[1];
    doc.apply(&Transaction(vec![Operation::SetPlay {
        id: feed,
        play: LayerPlay::default(),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    held(
        &Target::Html.export(&doc, &res, &[screen]),
        "frame “Header”: its timeline follows “Feed”, which no longer scrolls, so it holds the \
         design",
    );

    let (mut doc, _, screen) = landing(|_| Drive::Time);
    let header = doc.get(screen).unwrap().children()[0];
    doc.apply(&Transaction(vec![
        Operation::SetTracks {
            id: header,
            tracks: keyed_by_position([]),
        },
        Operation::SetPlay {
            id: header,
            play: LayerPlay {
                scroll_effect: Some(ScrollEffect {
                    frame: None,
                    from: 0.0,
                    to: 100.0,
                    props: vec![EffectEnds {
                        prop: ScrollProp::Opacity,
                        start: 1.0,
                        end: 0.0,
                    }],
                }),
                ..LayerPlay::default()
            },
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = Target::Html.export(&doc, &res, &[screen]);
    assert!(!file(&out, "styles.css").contains("header-scroll"));
    assert!(
        out.motion.iter().any(|l| l
            == "frame “Header”: its scroll effect follows no frame that scrolls, so it is left out"),
        "{:?}",
        out.motion
    );
}

/// The header's opacity in the browser with the feed scrolled to `offset`,
/// read from a screenshot: its black over the page's white. A scroll timeline
/// moves only at a frame, which `--dump-dom` never runs.
fn in_browser(
    doc: &Document,
    res: &Resolved,
    screen: NodeId,
    browser: &std::path::Path,
    offset: f64,
) -> f64 {
    let out = Target::Html.export_with(
        doc,
        res,
        &[screen],
        &mastik_export::code::Options {
            reduced_motion_wrap: false,
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "mastik-motion-scroll-{}-{:?}-{offset}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mastik_export::code::fidelity::write_page(&out, &dir).unwrap();
    let index = dir.join("index.html");
    let html = std::fs::read_to_string(&index).unwrap().replace(
        "</body>",
        &format!("<script>document.querySelector('.feed').scrollTop = {offset};</script></body>"),
    );
    std::fs::write(&index, html).unwrap();
    let shot = dir.join("shot.png");
    let args = [
        "--disable-gpu".to_string(),
        "--hide-scrollbars".to_string(),
        "--force-device-scale-factor=1".to_string(),
        "--force-color-profile=srgb".to_string(),
        "--virtual-time-budget=3000".to_string(),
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
    // The header's middle, 200 px across and 30 down.
    let at = 30 * info.line_size + 200 * channels;
    1.0 - f64::from(buf[at]) / 255.0
}

/// Scrolled to three offsets in Chrome, the header stands where the player's
/// evaluator puts it at the time each offset's share of the range gives.
///
/// flip: `Follows::of` writing the range's end twice as far → fails at the
/// assertion, at 150 px.
#[test]
fn the_browser_plays_the_scroll_as_the_evaluator_does() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (doc, res, screen) = landing(|feed| Drive::Scroll {
        frame: Some(feed),
        from: 0.0,
        to: 600.0,
    });
    let header = doc.get(screen).unwrap().children()[0];
    let offsets = [0.0, 150.0, 300.0];
    let got: Vec<f64> = offsets
        .iter()
        .map(|y| in_browser(&doc, &res, screen, &browser, *y))
        .collect();
    for (y, g) in offsets.iter().zip(&got) {
        let ms = 1000.0 * (y / 600.0);
        let pose = mastik_play::motion::pose(doc.get(header).unwrap().tracks(), false, ms);
        let want = pose.opacity.expect("keyed");
        assert!(
            (g - want).abs() < 0.01,
            "at {y} px: browser {g}, evaluator {want}"
        );
    }
}

/// The landing screen with no timeline of its own, a *Reveal* main beside it
/// whose black *Face* fades in over a 1 s timeline played as each use enters
/// view, and one use of it in the feed's list, 400 px down: below the feed's
/// 240 px view until the feed scrolls. Answers the document, the screen and
/// the use.
fn reveal() -> (Document, Resolved, NodeId, NodeId) {
    let (mut doc, _, screen) = landing(|_| Drive::Time);
    let feed = doc.get(screen).unwrap().children()[1];
    let list = doc.get(feed).unwrap().children()[0];
    let mut ids = IdSource::new(0x5D);
    let page = doc.first_page();
    let (main, face) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        Operation::SetTimeline {
            id: screen,
            timeline: None,
        },
        Operation::SetTracks {
            id: doc.get(screen).unwrap().children()[0],
            tracks: keyed_by_position([]),
        },
        Operation::CreateNode {
            id: main,
            parent: page,
            index: 1,
            kind: frame(400.0, 40.0),
            transform: Some(Affine::translate((600.0, 0.0))),
            name: Some("Reveal".into()),
        },
        Operation::CreateNode {
            id: face,
            parent: main,
            index: 0,
            kind: frame(400.0, 40.0),
            transform: None,
            name: Some("Face".into()),
        },
        Operation::SetFills {
            id: face,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::BLACK).into(),
                visible: true,
            }]),
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                length_ms: 1000,
                drive: Drive::View(ViewRange::Enter),
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: face,
            tracks: keyed_by_position([Track {
                property: Property::Opacity,
                keys: [(0, 0.0), (1000, 1.0)]
                    .into_iter()
                    .map(|(ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::Curve(Easing::Linear),
                    })
                    .collect(),
                by_parent: false,
            }]),
        },
    ]))
    .unwrap();
    let (tx, used) = mastik_core::build::place_instance(&doc, &mut ids, main, list, None).unwrap();
    doc.apply(&tx).unwrap();
    doc.apply(&Transaction(vec![Operation::SetTransform {
        id: used,
        transform: Affine::translate((0.0, 400.0)),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, screen, used)
}

/// A use of an in-view main names the view timeline on its root, and the
/// layers inside read it over the range's `entry 0% entry 100%`, inside
/// `@supports`; the report says the main plays as each use enters view.
///
/// flip: `Walk` not naming `view-timeline` on an in-view main's use → fails at
/// "the use names it".
#[test]
fn an_in_view_mains_use_names_its_view_timeline() {
    let (doc, res, screen, used) = reveal();
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    let name = view_name(&doc, used, "reveal");
    assert!(
        css.contains(&format!("view-timeline: {name} block;")),
        "the use names it: {css}"
    );
    let supports = css
        .find("@supports (animation-timeline: scroll())")
        .map(|at| &css[at..])
        .unwrap_or_else(|| panic!("guarded: {css}"));
    assert!(
        supports.contains(&format!("animation-timeline: {name};")),
        "{css}"
    );
    assert!(
        supports.contains("animation-range: entry 0% entry 100%;"),
        "{css}"
    );
    assert!(!css.contains("--m-delay"), "the scroll is the clock: {css}");
    assert_eq!(
        out.motion,
        [
            "main “Reveal”: 1 track, written as 1 @keyframes, played as each use enters view",
            SHOWS_THE_DESIGN
        ]
    );
}

/// The view timeline the main of `used` names: `--m-view-`, `slug` and its id.
fn view_name(doc: &Document, used: NodeId, slug: &str) -> String {
    let main = mastik_core::component::main_of(doc, used).expect("a use");
    format!("--m-view-{slug}-{}", main.to_wire().replace(':', "-"))
}

/// A main whose timeline follows the scroll plays on the scroller above each
/// use, on that scroller's axis, as the player does: the use in the feed names
/// the feed's scroll timeline, across when the feed scrolls sideways, and a
/// use on the screen names the page's scroll. Its layers read the use's choice.
///
/// flip: `Walk::animate` setting no `--m-scroll` on a use → fails at "the use
/// in the feed names it".
#[test]
fn a_scrolling_mains_uses_follow_the_scroller_above_them() {
    let (mut doc, _, screen, used) = reveal();
    let main = mastik_core::component::main_of(&doc, used).unwrap();
    let feed = doc.get(screen).unwrap().children()[1];
    let mut ids = IdSource::new(0x5F);
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: main,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 200.0,
            },
            ..Timeline::default()
        }),
    }]))
    .unwrap();
    let (tx, _) = mastik_core::build::place_instance(&doc, &mut ids, main, screen, None).unwrap();
    doc.apply(&tx).unwrap();
    let feed_name = format!("--m-feed-{}", feed.to_wire().replace(':', "-"));
    for (axis, word) in [
        (ScrollAxis::Vertical, "block"),
        (ScrollAxis::Horizontal, "inline"),
    ] {
        doc.apply(&Transaction(vec![Operation::SetPlay {
            id: feed,
            play: LayerPlay {
                scroll: axis,
                ..LayerPlay::default()
            },
        }]))
        .unwrap();
        let res = Resolved::rebuild(&doc);
        let out = Target::Html.export(&doc, &res, &[screen]);
        let css = file(&out, "styles.css");
        assert!(
            css.contains(&format!("--m-scroll: {feed_name};")),
            "the use in the feed names it: {css}"
        );
        assert!(
            css.contains(&format!("scroll-timeline: {feed_name} {word};")),
            "the feed's timeline runs {word}: {css}"
        );
        assert!(
            css.contains("--m-scroll: scroll(root block);"),
            "the use on the screen names the page: {css}"
        );
        assert!(
            css.contains("animation-timeline: var(--m-scroll, scroll(nearest block));"),
            "the face reads its use's: {css}"
        );
    }
    let res = Resolved::rebuild(&doc);
    let out = Target::React.export(&doc, &res, &[screen]);
    let all: String = out
        .files
        .iter()
        .map(|f| String::from_utf8_lossy(&f.bytes).into_owned())
        .collect();
    assert!(
        all.contains(&format!("--m-scroll: {feed_name};"))
            && all.contains("--m-scroll: scroll(root block);"),
        "a component's uses name theirs too: {all}"
    );
}

/// A scrolling *Reveal* used inside a *Card* main with no timeline, and Card
/// used in a feed scrolling sideways: in React and Vue the Card use names the
/// feed for the Reveal inside it, which inherits it, and the feed runs its
/// timeline inline, as the player plays the reveal on the feed.
///
/// flip: `use_scroller` answering only for a main that follows the scroll
/// itself → fails at "the card's use names the feed".
#[test]
fn a_scrolling_main_inside_a_still_main_follows_the_scroller_above() {
    let (mut doc, _, screen, used) = reveal();
    let reveal_main = mastik_core::component::main_of(&doc, used).unwrap();
    let list = doc.get(used).unwrap().parent().unwrap();
    let feed = doc.get(screen).unwrap().children()[1];
    let mut ids = IdSource::new(0x60);
    let card = ids.mint();
    let page = doc.first_page();
    doc.apply(&Transaction(vec![
        Operation::DeleteNode { id: used },
        Operation::SetTimeline {
            id: reveal_main,
            timeline: Some(Timeline {
                length_ms: 1000,
                drive: Drive::Scroll {
                    frame: None,
                    from: 0.0,
                    to: 200.0,
                },
                ..Timeline::default()
            }),
        },
        Operation::CreateNode {
            id: card,
            parent: page,
            index: 2,
            kind: frame(400.0, 40.0),
            transform: Some(Affine::translate((1100.0, 0.0))),
            name: Some("Card".into()),
        },
        Operation::SetComponent {
            id: card,
            component: true,
        },
        Operation::SetPlay {
            id: feed,
            play: LayerPlay {
                scroll: ScrollAxis::Horizontal,
                ..LayerPlay::default()
            },
        },
    ]))
    .unwrap();
    let (tx, _) =
        mastik_core::build::place_instance(&doc, &mut ids, reveal_main, card, None).unwrap();
    doc.apply(&tx).unwrap();
    let (tx, _) = mastik_core::build::place_instance(&doc, &mut ids, card, list, None).unwrap();
    doc.apply(&tx).unwrap();
    let res = Resolved::rebuild(&doc);
    let feed_name = format!("--m-feed-{}", feed.to_wire().replace(':', "-"));
    for target in [Target::React, Target::Vue] {
        let out = target.export(&doc, &res, &[screen]);
        let all: String = out
            .files
            .iter()
            .map(|f| String::from_utf8_lossy(&f.bytes).into_owned())
            .collect();
        assert!(
            all.contains(&format!("--m-scroll: {feed_name};")),
            "the card's use names the feed: {all}"
        );
        assert!(
            all.contains(&format!("scroll-timeline: {feed_name} inline;")),
            "the feed runs its timeline inline: {all}"
        );
    }
}

/// An in-view *Avatar* inside the in-view *Reveal*, its root keyed `by_parent`
/// to slide as the reveal enters view: the root names its own view timeline,
/// and its slide follows the reveal's, as the player poses it with the use
/// around it.
///
/// flip: `Follows::of` naming one view timeline for every in-view main →
/// fails at "the slide follows the reveal".
#[test]
fn a_nested_in_view_roots_slide_follows_the_view_around_it() {
    let (mut doc, _, screen, first) = reveal();
    let reveal_main = mastik_core::component::main_of(&doc, first).unwrap();
    let list = doc.get(first).unwrap().parent().unwrap();
    let mut ids = IdSource::new(0x5E);
    let page = doc.first_page();
    let avatar = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: avatar,
            parent: page,
            index: 2,
            kind: frame(40.0, 40.0),
            transform: Some(Affine::translate((1100.0, 0.0))),
            name: Some("Avatar".into()),
        },
        Operation::SetComponent {
            id: avatar,
            component: true,
        },
        Operation::SetTimeline {
            id: avatar,
            timeline: Some(Timeline {
                length_ms: 1000,
                drive: Drive::View(ViewRange::Enter),
                ..Timeline::default()
            }),
        },
    ]))
    .unwrap();
    let (tx, nested) =
        mastik_core::build::place_instance(&doc, &mut ids, avatar, reveal_main, None).unwrap();
    doc.apply(&tx).unwrap();
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: nested,
        tracks: keyed_by_position([Track {
            property: Property::X,
            keys: [(0, 0.0), (1000, 20.0)]
                .into_iter()
                .map(|(ms, v)| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::Curve(Easing::Linear),
                })
                .collect(),
            by_parent: true,
        }]),
    }]))
    .unwrap();
    let (tx, used) =
        mastik_core::build::place_instance(&doc, &mut ids, reveal_main, list, None).unwrap();
    doc.apply(&tx).unwrap();
    let res = Resolved::rebuild(&doc);
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    let inner = doc.get(used).unwrap().children()[1];
    let (outer, own) = (
        view_name(&doc, used, "reveal"),
        view_name(&doc, inner, "avatar"),
    );
    assert!(
        css.contains(&format!("view-timeline: {own} block;")),
        "the avatar names its own: {css}"
    );
    let slide = css
        .find("@supports (animation-timeline: scroll())")
        .and_then(|at| css[at..].find(".avatar {").map(|r| &css[at + r..]))
        .and_then(|r| r.find('}').map(|end| &r[..end]))
        .unwrap_or_else(|| panic!("the slide is guarded: {css}"));
    assert!(
        slide.contains(&format!("animation-timeline: {outer};")),
        "the slide follows the reveal: {slide}"
    );
}

/// The report's last motion line wherever a timeline follows a scroll.
const SHOWS_THE_DESIGN: &str =
    "Browsers without scroll-driven animations, and reduced motion, show the design";

/// The report's last motion line where only scroll effects follow a scroll,
/// which reduced motion keeps.
const EFFECTS_SHOW_THE_DESIGN: &str = "Browsers without scroll-driven animations show the design";

/// The face's opacity in the browser with the feed scrolled to `offset`, read
/// as `in_browser` reads the header's.
fn face_in_browser(
    doc: &Document,
    res: &Resolved,
    screen: NodeId,
    browser: &std::path::Path,
    offset: f64,
) -> f64 {
    let out = Target::Html.export_with(
        doc,
        res,
        &[screen],
        &mastik_export::code::Options {
            reduced_motion_wrap: false,
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "mastik-motion-view-{}-{:?}-{offset}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mastik_export::code::fidelity::write_page(&out, &dir).unwrap();
    let index = dir.join("index.html");
    let html = std::fs::read_to_string(&index).unwrap().replace(
        "</body>",
        &format!("<script>document.querySelector('.feed').scrollTop = {offset};</script></body>"),
    );
    std::fs::write(&index, html).unwrap();
    let shot = dir.join("shot.png");
    let args = [
        "--disable-gpu".to_string(),
        "--hide-scrollbars".to_string(),
        "--force-device-scale-factor=1".to_string(),
        "--force-color-profile=srgb".to_string(),
        "--virtual-time-budget=3000".to_string(),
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
    // Just under the use's top, which shows: the feed starts 60 down, the use
    // 400 into it.
    let y = (60.0 + 400.0 + 4.0 - offset) as usize;
    let at = y * info.line_size + 200 * channels;
    1.0 - f64::from(buf[at]) / 255.0
}

/// A main following the scroll over the feed's first 400 px plays in Chrome on
/// the timeline its use names in `--m-scroll`, as the evaluator does.
///
/// flip: `Walk::scroll_container` not naming the feed's scroll timeline for a
/// use's main → fails at the assertion, at 170 px.
#[test]
fn the_browser_plays_a_scrolling_main_on_its_uses_scroller() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (mut doc, _, screen, used) = reveal();
    let main = mastik_core::component::main_of(&doc, used).unwrap();
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: main,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 400.0,
            },
            ..Timeline::default()
        }),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let face = doc.get(used).unwrap().children()[0];
    let tracks = doc.get(face).unwrap().tracks().to_vec();
    for offset in [170.0, 200.0, 230.0] {
        let got = face_in_browser(&doc, &res, screen, &browser, offset);
        let want = mastik_play::motion::pose(&tracks, false, 1000.0 * offset / 400.0)
            .opacity
            .expect("keyed");
        assert!(
            (got - want).abs() < 0.02,
            "at {offset} px: browser {got}, evaluator {want}"
        );
    }
}

/// Scrolled so the use is a quarter, half and three quarters of the way into
/// the feed's view, the face's opacity in Chrome is the evaluator's at the
/// share `ViewRange::progress` gives.
///
/// flip: `css_element` writing a frame's clip as `overflow: hidden` → fails
/// at the assertion: the list is a scroll container that never scrolls, so the
/// use's view timeline follows it.
#[test]
fn the_browser_plays_a_use_entering_view_as_the_evaluator_does() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (doc, res, screen, used) = reveal();
    let face = doc.get(used).unwrap().children()[0];
    let tracks = doc.get(face).unwrap().tracks().to_vec();
    // The use's top sits 400 − offset down the 240 px view: it has risen
    // 240 − (400 − offset) = offset − 160 px of its 40 px entry.
    for offset in [170.0, 180.0, 190.0] {
        let got = face_in_browser(&doc, &res, screen, &browser, offset);
        let share = ViewRange::Enter.progress(400.0 - offset, 40.0, 240.0);
        let want = mastik_play::motion::pose(&tracks, false, 1000.0 * share)
            .opacity
            .expect("keyed");
        assert!(
            (got - want).abs() < 0.02,
            "at {offset} px: browser {got}, evaluator {want}"
        );
    }
}

/// `reveal`, its main starting on entering the view instead of following it.
fn entering() -> (Document, Resolved, NodeId, NodeId) {
    let (mut doc, _, screen, used) = reveal();
    let main = mastik_core::component::main_of(&doc, used).unwrap();
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: main,
        timeline: Some(Timeline {
            length_ms: 1000,
            start: Start::InView,
            ..Timeline::default()
        }),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, screen, used)
}

/// A use that starts on entering the view plays over time on its clock, on a
/// trigger its root names in scope for itself, and a use that starts otherwise
/// says so; the report says what a browser without triggers does.
///
/// flip: `clock_decls` without the trigger → fails at "the rule waits on it";
/// `instance_clock` without its start → fails at "a use set apart".
#[test]
fn a_use_starting_in_view_waits_for_its_trigger() {
    let (mut doc, res, screen, used) = entering();
    let main = mastik_core::component::main_of(&doc, used).unwrap();
    let name = format!("--m-enter-reveal-{}", main.to_wire().replace(':', "-"));
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains(&format!(
            "timeline-trigger: {name} view(block) entry 1px exit 100%;"
        )),
        "{css}"
    );
    assert!(css.contains(&format!("trigger-scope: {name};")), "{css}");
    assert!(
        css.contains(&format!("--m-start: {name} play-once;")),
        "{css}"
    );
    assert!(
        css.contains(&format!(
            "animation-trigger: var(--m-start, {name} play-once);"
        )),
        "the rule waits on it: {css}"
    );
    assert!(
        css.contains("animation-duration: calc(1000ms / var(--m-speed, 1));"),
        "over time: {css}"
    );
    assert!(
        out.motion
            .iter()
            .any(|l| l.contains("without scroll-triggered animations")),
        "{:?}",
        out.motion
    );
    // A component's file names the trigger on its root; its use leaves the start
    // to the timeline.
    let react = Target::React.export(&doc, &res, &[screen]);
    let component = file(&react, "components/Reveal.module.css");
    assert!(
        component.contains(&format!("timeline-trigger: {name} view(block)")),
        "{component}"
    );
    let app = file(&react, "App.module.css");
    assert!(app.contains("--m-start: initial;"), "{app}");

    doc.apply(&Transaction(vec![Operation::SetClock {
        id: used,
        clock: InstanceClock {
            start: Some(Start::WithTransition),
            ..InstanceClock::default()
        },
    }]))
    .unwrap();
    let css = file(&Target::Html.export(&doc, &res, &[screen]), "styles.css");
    assert!(css.contains("--m-start: none;"), "a use set apart: {css}");
}

/// A use of a main that never starts on entering the view writes none of it,
/// though another main in the document does.
///
/// flip: `trigger_name` naming every main's → fails here.
#[test]
fn nothing_waits_where_nothing_enters() {
    let (mut doc, _, screen, used) = reveal();
    let main = mastik_core::component::main_of(&doc, used).unwrap();
    let other = IdSource::new(0x5F).mint();
    let start = |id, start| Operation::SetTimeline {
        id,
        timeline: Some(Timeline {
            start,
            ..Timeline::default()
        }),
    };
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: other,
            parent: doc.first_page(),
            index: 2,
            kind: frame(40.0, 40.0),
            transform: Some(Affine::translate((600.0, 200.0))),
            name: Some("Other".into()),
        },
        Operation::SetComponent {
            id: other,
            component: true,
        },
        start(other, Start::InView),
        start(main, Start::AfterTransition),
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let css = file(&Target::Html.export(&doc, &res, &[screen]), "styles.css");
    for word in ["trigger", "--m-start"] {
        assert!(!css.contains(word), "{word}: {css}");
    }
}

/// The face's opacity in the browser 700 ms in, half a second after `scroll` then
/// runs, and nearly a second after that, on the wall clock: a trigger fires only
/// at a drawn frame, and virtual time draws two. An open document in an `<iframe>`
/// holds the page's load, which the dump waits for, until it is done.
fn face_over_time(
    doc: &Document,
    screen: NodeId,
    browser: &std::path::Path,
    scroll: &str,
) -> [f64; 3] {
    let res = Resolved::rebuild(doc);
    let out = Target::Html.export_with(
        doc,
        &res,
        &[screen],
        &mastik_export::code::Options {
            reduced_motion_wrap: false,
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "mastik-motion-enter-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mastik_export::code::fidelity::write_page(&out, &dir).unwrap();
    let index = dir.join("index.html");
    let script = format!(
        "<iframe hidden></iframe><script>\
         const held = document.querySelector('iframe').contentDocument;\
         held.open(); held.write('-');\
         const wait = (ms) => new Promise((r) => setTimeout(r, ms));\
         const seen = [];\
         const look = () => seen.push(getComputedStyle(document.querySelector('.face')).opacity);\
         (function f() {{ requestAnimationFrame(f); }})();\
         (async () => {{\
           await wait(700); look(); {scroll};\
           await wait(500); look();\
           await wait(900); look();\
           document.body.dataset.seen = seen.join(' '); held.close();\
         }})();</script></body>"
    );
    let html = std::fs::read_to_string(&index)
        .unwrap()
        .replace("</body>", &script);
    std::fs::write(&index, html).unwrap();
    let args = [
        "--disable-gpu".to_string(),
        "--window-size=600,600".to_string(),
        "--dump-dom".to_string(),
        format!("file://{}", index.display()),
    ];
    let dom = mastik_export::code::fidelity::headless(browser, &dir, &args).expect("it runs");
    let _ = std::fs::remove_dir_all(&dir);
    let dom = String::from_utf8_lossy(&dom);
    let seen = dom
        .split_once("data-seen=\"")
        .and_then(|(_, r)| r.split_once('"'))
        .unwrap_or_else(|| panic!("the page watched itself: {dom}"))
        .0;
    let seen: Vec<f64> = seen.split(' ').map(|v| v.parse().unwrap()).collect();
    seen.try_into().expect("three looks")
}

/// In Chrome a use flush below its feed's fold, or past the window's, holds its
/// first key until it is scrolled in, then plays over time. One in a feed with
/// nothing to scroll plays as the page loads.
///
/// flip: the trigger's range written from `entry 0%` → fails at "waits below the
/// feed's fold"; no trigger → the same.
#[test]
fn the_browser_starts_a_use_as_it_enters_the_view() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (mut doc, _, screen, used) = entering();
    doc.apply(&Transaction(vec![Operation::SetTransform {
        id: used,
        transform: Affine::translate((0.0, 240.0)),
    }]))
    .unwrap();
    let doc = doc;
    let feed = doc.get(screen).unwrap().children()[1];
    let list = doc.get(feed).unwrap().children()[0];
    let tall = |id, h| Operation::SetGeometry {
        id,
        geometry: mastik_core::op::GeometryPatch::Size(Size::new(400.0, h)),
    };
    // The feed as tall as its list, so it holds all of it.
    let mut still = doc.clone();
    still
        .apply(&Transaction(vec![tall(screen, 960.0), tall(feed, 900.0)]))
        .unwrap();
    // The feed no scroller, the screen taller than the window, the use past it.
    let mut paged = doc.clone();
    paged
        .apply(&Transaction(vec![
            tall(screen, 1560.0),
            tall(feed, 1500.0),
            tall(list, 1500.0),
            Operation::SetPlay {
                id: feed,
                play: LayerPlay::default(),
            },
            Operation::SetTransform {
                id: used,
                transform: Affine::translate((0.0, 1200.0)),
            },
        ]))
        .unwrap();
    let watch = |doc: &Document, scroll| face_over_time(doc, screen, &browser, scroll);
    let feed_scroll = "document.querySelector('.feed').scrollTop = 180";
    let [in_feed, in_page, held] = std::thread::scope(|s| {
        [
            s.spawn(|| watch(&doc, feed_scroll)),
            s.spawn(|| watch(&paged, "scrollTo(0, 900)")),
            s.spawn(|| watch(&still, "")),
        ]
        .map(|t| t.join().expect("no panic"))
    });
    let enters = |[before, after, end]: [f64; 3], whose: &str| {
        assert_eq!(before, 0.0, "waits below {whose} fold");
        assert!(
            after > 0.0 && end > after,
            "enters {whose} view: {after}, {end}"
        );
    };
    enters(in_feed, "the feed's");
    enters(in_page, "the page's");
    assert!(held[0] > 0.0, "nothing to scroll: {held:?}");
}

/// `entering`, its main a 900 px tall *Wide* variant holding at its foot a use of
/// its sibling *Small*, called *Face*, that fades on *Wide*'s timeline; the screen's
/// use 400 px down the feed.
fn nested_variants() -> (Document, NodeId) {
    let (mut doc, res, screen, used) = entering();
    let wide = mastik_core::component::main_of(&doc, used).unwrap();
    let old = doc.get(wide).unwrap().children()[0];
    let fade = doc.get(old).unwrap().tracks()[0].value.clone();
    let mut ids = IdSource::new(0x5A);
    let small = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::SetName {
            id: old,
            name: "Top".into(),
        },
        Operation::SetTracks {
            id: old,
            tracks: Vec::new(),
        },
        Operation::SetGeometry {
            id: wide,
            geometry: mastik_core::op::GeometryPatch::Size(Size::new(400.0, 900.0)),
        },
        Operation::CreateNode {
            id: small,
            parent: doc.first_page(),
            index: 2,
            kind: frame(400.0, 40.0),
            transform: Some(Affine::translate((1200.0, 0.0))),
            name: Some("Small".into()),
        },
        Operation::SetFills {
            id: small,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::BLACK).into(),
                visible: true,
            }]),
        },
        Operation::SetComponent {
            id: small,
            component: true,
        },
    ]))
    .unwrap();
    let (tx, foot) = mastik_core::build::place_instance(&doc, &mut ids, small, wide, None).unwrap();
    doc.apply(&tx).unwrap();
    let mut tx = Transaction(vec![
        Operation::SetName {
            id: foot,
            name: "Face".into(),
        },
        Operation::SetTransform {
            id: foot,
            transform: Affine::translate((0.0, 860.0)),
        },
        Operation::SetTracks {
            id: foot,
            tracks: keyed_by_position([Track {
                by_parent: true,
                ..fade
            }]),
        },
    ]);
    mastik_core::propagate::owed(&doc, &mut tx, &mut ids);
    doc.apply(&tx).unwrap();
    drop(res);
    let res = Resolved::rebuild(&doc);
    let (tx, _) =
        mastik_core::variant::combine(&doc, &res, &mut ids, &[wide, small]).expect("one set");
    doc.apply(&tx).unwrap();
    // The use on the screen is made again from the main as it is now.
    let list = doc.get(used).unwrap().parent().unwrap();
    let page_used = {
        doc.apply(&Transaction(vec![Operation::DeleteNode { id: used }]))
            .unwrap();
        let (tx, page_used) =
            mastik_core::build::place_instance(&doc, &mut ids, wide, list, None).unwrap();
        doc.apply(&tx).unwrap();
        page_used
    };
    doc.apply(&Transaction(vec![
        Operation::SetGeometry {
            id: list,
            geometry: mastik_core::op::GeometryPatch::Size(Size::new(400.0, 1500.0)),
        },
        Operation::SetTransform {
            id: page_used,
            transform: Affine::translate((0.0, 400.0)),
        },
    ]))
    .unwrap();
    assert_eq!(
        mastik_core::component::main_of(&doc, page_used),
        Some(wide),
        "the fixture: the tall variant"
    );
    (doc, screen)
}

/// In Chrome a use of a sibling variant, keyed on the timeline of the variant
/// holding it, plays as that one enters, though it is far below the fold itself.
///
/// flip: `trigger_name` giving a nested use of a set the set's own name → fails at
/// "with the outer".
#[test]
fn the_browser_plays_a_nested_variant_with_the_one_around_it() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (doc, screen) = nested_variants();
    let scroll = "document.querySelector('.feed').scrollTop = 200";
    let [before, after, end] = face_over_time(&doc, screen, &browser, scroll);
    assert_eq!(before, 0.0, "waits below the fold");
    assert!(after > 0.0 && end > after, "with the outer: {after}, {end}");
}

/// A set whose variant holds a sibling is written to React and Vue, the sibling as
/// its layers with a line saying why.
///
/// flip: `why_inline` without `holds_what_holds_it` → the test overflows its stack.
#[test]
fn a_set_whose_variant_holds_a_sibling_is_exported() {
    let (doc, screen) = nested_variants();
    let res = Resolved::rebuild(&doc);
    for target in [Target::React, Target::Vue] {
        let out = target.export(&doc, &res, &[screen]);
        assert!(
            out.inlined.iter().any(|l| l.contains("Face")),
            "{target:?}: {:?}",
            out.inlined
        );
        assert!(
            out.files.iter().any(|f| f.path.starts_with("components/")),
            "{target:?}: the set is still a component"
        );
    }
}

/// A component's file gives each variant a trigger of its own, which its timeline
/// waits on, and its set's beside it, which a use's own start asks for.
///
/// flip: the file naming the variant's alone → fails at "both"; `trigger_name`
/// naming the set → fails at "its own".
#[test]
fn a_variant_names_its_own_trigger_and_its_sets() {
    let (doc, screen) = nested_variants();
    let res = Resolved::rebuild(&doc);
    let out = Target::React.export(&doc, &res, &[screen]);
    let css: String = out
        .files
        .iter()
        .filter(|f| f.path.ends_with(".module.css") && !f.path.starts_with("App"))
        .map(|f| String::from_utf8_lossy(&f.bytes).into_owned())
        .collect();
    let scoped: Vec<&str> = css
        .lines()
        .filter_map(|l| l.trim().strip_prefix("trigger-scope: "))
        .collect();
    assert!(!scoped.is_empty(), "{css}");
    let names: Vec<Vec<&str>> = scoped
        .iter()
        .map(|l| l.trim_end_matches(';').split(", ").collect())
        .collect();
    // The two variants, and the sibling written as its layers inside one of them,
    // which must not take the set's name over.
    let mut each: Vec<usize> = names.iter().map(Vec::len).collect();
    each.sort_unstable();
    assert_eq!(each, [1, 2, 2], "both: {scoped:?}");
    let waits = css
        .split("animation-trigger: var(--m-start, ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap_or_else(|| panic!("a layer waits: {css}"));
    assert!(names.iter().any(|n| n[0] == waits), "its own: {waits}");
}

/// The landing screen with no timeline: a black 400×40 *Title* 150 px down the
/// feed's list fades from 1 to 0 and rises 40 px over the feed's first
/// 200 px of scroll (`frame: None`, the nearest scroller), and the header
/// carries `header`'s effect and `pin`. Answers the document, the screen, the
/// header and the title.
fn effects(header: Option<ScrollEffect>, pin: Pin) -> (Document, Resolved, NodeId, NodeId, NodeId) {
    let (mut doc, _, screen) = landing(|_| Drive::Time);
    let [head, feed] = [0, 1].map(|i| doc.get(screen).unwrap().children()[i]);
    let list = doc.get(feed).unwrap().children()[0];
    let title = IdSource::new(0x5E).mint();
    let ends = |prop, start, end| EffectEnds { prop, start, end };
    doc.apply(&Transaction(vec![
        Operation::SetTimeline {
            id: screen,
            timeline: None,
        },
        Operation::SetTracks {
            id: head,
            tracks: keyed_by_position([]),
        },
        Operation::CreateNode {
            id: title,
            parent: list,
            index: 0,
            kind: frame(400.0, 40.0),
            transform: Some(Affine::translate((0.0, 150.0))),
            name: Some("Title".into()),
        },
        Operation::SetFills {
            id: title,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::BLACK).into(),
                visible: true,
            }]),
        },
        Operation::SetPlay {
            id: title,
            play: LayerPlay {
                scroll_effect: Some(ScrollEffect {
                    frame: None,
                    from: 0.0,
                    to: 200.0,
                    props: vec![
                        ends(ScrollProp::Opacity, 1.0, 0.0),
                        ends(ScrollProp::MoveY, 0.0, -40.0),
                    ],
                }),
                ..LayerPlay::default()
            },
        },
        Operation::SetPlay {
            id: head,
            play: LayerPlay {
                scroll_effect: header,
                pin,
                ..LayerPlay::default()
            },
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, screen, head, title)
}

/// A layer's scroll effect plays on its nearest scroller over its range,
/// inside `@supports`, animating CSS's own `opacity` and `translate`, which
/// take no `@property`; one naming a frame it sits outside reads the frame's
/// named scroll timeline, which the screen brings into scope.
///
/// flip: `scroll_child` returning before writing the effect → fails at "the
/// title's effect".
#[test]
fn a_scroll_effect_plays_on_its_frames_scroll() {
    let (doc, res, screen, _, _) = effects(None, Pin::Scrolls);
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    let supports = css
        .find("@supports (animation-timeline: scroll())")
        .map(|at| &css[at..])
        .unwrap_or_else(|| panic!("the title's effect: {css}"));
    assert!(supports.contains("animation-name: title-scroll;"), "{css}");
    assert!(
        supports.contains("animation-timeline: scroll(nearest block);"),
        "{css}"
    );
    assert!(supports.contains("animation-range: 0px 200px;"), "{css}");
    assert!(
        css.contains("0% { opacity: 1; translate: 0 0; }")
            && css.contains("100% { opacity: 0; translate: 0 -40px; }"),
        "{css}"
    );
    assert!(!css.contains("@property opacity"), "{css}");
    assert_eq!(out.motion, [EFFECTS_SHOW_THE_DESIGN]);

    let feed = doc.get(screen).unwrap().children()[1];
    let named = ScrollEffect {
        frame: Some(feed),
        from: 0.0,
        to: 100.0,
        props: vec![EffectEnds {
            prop: ScrollProp::Opacity,
            start: 1.0,
            end: 0.5,
        }],
    };
    let (doc, res, screen, _, _) = effects(Some(named), Pin::Scrolls);
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    assert!(css.contains("scroll-timeline: --m-feed-"), "{css}");
    assert!(css.contains("timeline-scope: --m-feed-"), "{css}");
    assert!(
        css.contains("animation-name: header-scroll;"),
        "the header's effect: {css}"
    );
}

/// Reduced motion keeps a scroll effect, as the player plays it whatever
/// reduced motion says: its rule sits outside the wrap, a named timeline it
/// follows in scope there too.
///
/// flip: `Walk::scroll_effect` writing its motion as not `layout` → fails at
/// "outside the wrap".
#[test]
fn reduced_motion_keeps_a_scroll_effect() {
    let feed_named = |doc: &Document, screen: NodeId| ScrollEffect {
        frame: Some(doc.get(screen).unwrap().children()[1]),
        from: 0.0,
        to: 100.0,
        props: vec![EffectEnds {
            prop: ScrollProp::Opacity,
            start: 1.0,
            end: 0.5,
        }],
    };
    let (doc, _, screen, _, _) = effects(None, Pin::Scrolls);
    let named = feed_named(&doc, screen);
    let (doc, res, screen, _, _) = effects(Some(named), Pin::Scrolls);
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    let media = css
        .find("@media (prefers-reduced-motion")
        .unwrap_or(css.len());
    for name in ["title-scroll", "header-scroll"] {
        let at = css
            .find(&format!("animation-name: {name};"))
            .unwrap_or_else(|| panic!("{name}: {css}"));
        assert!(at < media, "outside the wrap: {name}: {css}");
    }
    let scope = css.find("timeline-scope: --m-feed-").expect("in scope");
    assert!(scope < media, "in scope outside the wrap: {css}");
}

/// A layer that also plays its screen's timeline plays both in one rule, the
/// effect's list after the timeline's; when the timeline moves the layer too,
/// the effect, which would replace its `translate`, is left out and reported.
///
/// flip: `scroll_child` replacing the element's motion with the effect →
/// fails at "both play".
#[test]
fn a_scroll_effect_shares_a_rule_with_a_timeline() {
    let keyed = |property, a: f64, b: f64| Track {
        property,
        keys: [(0, a), (1000, b)]
            .into_iter()
            .map(|(ms, v)| Key {
                ms,
                value: Value::Number(v),
                ease: Ease::default(),
            })
            .collect(),
        by_parent: false,
    };
    let export = |track: Track| {
        let (mut doc, _, screen, _, title) = effects(None, Pin::Scrolls);
        doc.apply(&Transaction(vec![
            Operation::SetTimeline {
                id: screen,
                timeline: Some(Timeline::default()),
            },
            Operation::SetTracks {
                id: title,
                tracks: keyed_by_position([track]),
            },
        ]))
        .unwrap();
        let res = Resolved::rebuild(&doc);
        Target::Html.export(&doc, &res, &[screen])
    };
    let out = export(keyed(Property::Opacity, 0.5, 1.0));
    let css = file(&out, "styles.css");
    assert!(
        css.contains("animation-name: title-op, title-scroll;"),
        "both play: {css}"
    );
    assert!(
        css.contains("animation-timeline: auto, scroll(nearest block);"),
        "{css}"
    );
    let out = export(keyed(Property::X, 0.0, 20.0));
    let css = file(&out, "styles.css");
    assert!(!css.contains("title-scroll"), "{css}");
    assert!(
        out.motion.iter().any(|l| l
            == "frame “Title”: its scroll effect is left out: the layer's timeline already moves it"),
        "{:?}",
        out.motion
    );
}

/// The landing screen with no timeline and a black 400×30 *Bar* in the feed,
/// `at` px down, pinned as `pin`; the feed scrolls along `axis`, and the
/// header, outside it, is pinned too, which does nothing. Answers the
/// document, the screen and the bar.
fn pinned(pin: Pin, at: f64, axis: ScrollAxis) -> (Document, Resolved, NodeId, NodeId) {
    let (mut doc, _, screen, _, _) = effects(None, Pin::Fixed);
    let feed = doc.get(screen).unwrap().children()[1];
    let bar = IdSource::new(0x5F).mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: bar,
            parent: feed,
            index: 1,
            kind: frame(400.0, 30.0),
            transform: Some(Affine::translate((0.0, at))),
            name: Some("Bar".into()),
        },
        Operation::SetFills {
            id: bar,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::BLACK).into(),
                visible: true,
            }]),
        },
        Operation::SetPlay {
            id: bar,
            play: LayerPlay {
                pin,
                ..LayerPlay::default()
            },
        },
        Operation::SetPlay {
            id: feed,
            play: LayerPlay {
                scroll: axis,
                ..LayerPlay::default()
            },
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, screen, bar)
}

/// A pinned child undoes its frame's scroll on the frame's own scroll
/// timeline, outside the reduced-motion wrap, since a pin is layout: a fixed
/// one from 0, a sticky one from where it is placed, each over the content's
/// 900 px reach. A frame scrolling both ways is reported instead.
///
/// flip: `sheet` writing a pin's rule inside the reduced-motion wrap → fails
/// at "outside the wrap".
#[test]
fn a_pinned_child_undoes_the_scroll() {
    let rule = |css: &str| {
        let at = css.find(".bar {").unwrap_or_else(|| panic!("{css}"));
        css[at..at + css[at..].find('}').unwrap()].to_string()
    };
    let (doc, res, screen, _) = pinned(Pin::Fixed, 0.0, ScrollAxis::Vertical);
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    let media = css
        .find("@media (prefers-reduced-motion")
        .unwrap_or(css.len());
    let pin = css.find("animation-name: bar-pin;").expect("the pin");
    assert!(pin < media, "outside the wrap: {css}");
    let bar = &css[css[..pin].rfind(".bar {").unwrap()..];
    assert!(
        bar.contains("animation-timeline: scroll(nearest block);"),
        "{css}"
    );
    assert!(bar.contains("animation-range: 0px 900px;"), "{css}");
    assert!(
        css.contains("0% { translate: 0 0; }\n  100% { translate: 0 900px; }"),
        "{css}"
    );
    assert_eq!(out.motion, [EFFECTS_SHOW_THE_DESIGN], "the title's effect");

    let (doc, res, screen, _) = pinned(Pin::Sticky, 100.0, ScrollAxis::Vertical);
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    assert!(css.contains("animation-range: 100px 1000px;"), "{css}");
    assert!(!rule(&css).contains("position: sticky"), "{css}");

    let (doc, res, screen, _) = pinned(Pin::Sticky, 100.0, ScrollAxis::Both);
    let out = Target::Html.export(&doc, &res, &[screen]);
    assert!(!file(&out, "styles.css").contains("bar-pin"));
    assert_eq!(
        out.motion,
        [
            "Feed scrolls sideways and down; what follows its scroll follows it down",
            "frame “Bar”: pinned in Feed as Sticky; Feed scrolls both ways, so it is written \
             as scrolling and moves with Feed's content",
            EFFECTS_SHOW_THE_DESIGN
        ],
        "the title's effect follows Feed down"
    );
}

/// `pinned`'s sticky bar 100 px down, which also moves 60 px down over the
/// feed's first 300 px of scroll by its scroll effect.
fn pinned_and_moved() -> (Document, Resolved, NodeId) {
    let (mut doc, _, screen, bar) = pinned(Pin::Sticky, 100.0, ScrollAxis::Vertical);
    doc.apply(&Transaction(vec![Operation::SetPlay {
        id: bar,
        play: LayerPlay {
            pin: Pin::Sticky,
            scroll_effect: Some(ScrollEffect {
                frame: None,
                from: 0.0,
                to: 300.0,
                props: vec![EffectEnds {
                    prop: ScrollProp::MoveY,
                    start: 0.0,
                    end: 60.0,
                }],
            }),
            ..LayerPlay::default()
        },
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res, screen)
}

/// A pinned child whose scroll effect moves it plays both in one rule, the
/// pin last and adding its `translate` to the effect's rather than replacing
/// it; nothing is reported for the bar.
///
/// flip: `all_decls` leaving out `animation-composition` → fails at "the pin
/// adds".
#[test]
fn a_pinned_child_moved_by_its_scroll_effect_adds_the_pin() {
    let (doc, res, screen) = pinned_and_moved();
    let out = Target::Html.export(&doc, &res, &[screen]);
    let css = file(&out, "styles.css");
    assert!(
        css.contains("animation-name: bar-scroll, bar-pin;"),
        "both play: {css}"
    );
    assert!(
        css.contains("animation-composition: replace, add;"),
        "the pin adds: {css}"
    );
    assert!(
        css.contains("animation-range: 0px 300px, 100px 1000px;"),
        "{css}"
    );
    assert_eq!(out.motion, [EFFECTS_SHOW_THE_DESIGN], "the title's effect");
}

/// A frame scrolling sideways is followed along `inline`: its scroll
/// container and named timeline, a scroll effect on its nearest scroller, and
/// a *Fixed* child, which undoes the scroll across, over the content's
/// 1000 px width.
///
/// flip: `Walk::pin` taking every frame to scroll down (`across` false) →
/// fails at "the pin follows the scroll across".
#[test]
fn a_frame_scrolling_sideways_is_followed_inline() {
    let sideways = |doc: &mut Document, screen: NodeId| {
        let feed = doc.get(screen).unwrap().children()[1];
        doc.apply(&Transaction(vec![Operation::SetPlay {
            id: feed,
            play: LayerPlay {
                scroll: ScrollAxis::Horizontal,
                ..LayerPlay::default()
            },
        }]))
        .unwrap();
        feed
    };
    let rule_of = |css: &str, selector: &str| {
        let at = css
            .find(&format!("{selector} {{"))
            .unwrap_or_else(|| panic!("no {selector}: {css}"));
        css[at..at + css[at..].find('}').unwrap()].to_string()
    };

    let (mut doc, _, screen) = landing(|feed| Drive::Scroll {
        frame: Some(feed),
        from: 0.0,
        to: 600.0,
    });
    let feed = sideways(&mut doc, screen);
    let res = Resolved::rebuild(&doc);
    let css = file(&Target::Html.export(&doc, &res, &[screen]), "styles.css");
    let rule = rule_of(&css, ".feed");
    assert!(rule.contains("overflow: auto hidden;"), "{rule}");
    let name = feed.to_wire().replace(':', "-");
    assert!(
        rule.contains(&format!("scroll-timeline: --m-feed-{name} inline;")),
        "the feed names its timeline across: {rule}"
    );

    let (mut doc, _, screen, _, _) = effects(None, Pin::Scrolls);
    sideways(&mut doc, screen);
    let res = Resolved::rebuild(&doc);
    let css = file(&Target::Html.export(&doc, &res, &[screen]), "styles.css");
    assert!(
        css.contains("animation-timeline: scroll(nearest inline);"),
        "the title's effect follows the scroll across: {css}"
    );

    let (mut doc, _, screen, _) = pinned(Pin::Fixed, 0.0, ScrollAxis::Horizontal);
    let feed = doc.get(screen).unwrap().children()[1];
    doc.apply(&Transaction(vec![Operation::CreateNode {
        id: IdSource::new(0x60).mint(),
        parent: feed,
        index: 2,
        kind: frame(1000.0, 30.0),
        transform: Some(Affine::translate((0.0, 100.0))),
        name: Some("Strip".into()),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let css = file(&Target::Html.export(&doc, &res, &[screen]), "styles.css");
    let pin = css.find("animation-name: bar-pin;").expect("the pin");
    let bar = &css[css[..pin].rfind(".bar {").unwrap()..];
    assert!(
        bar.contains("animation-timeline: scroll(nearest inline);"),
        "the pin follows the scroll across: {css}"
    );
    assert!(bar.contains("animation-range: 0px 1000px;"), "{css}");
    assert!(
        css.contains("0% { translate: 0 0; }\n  100% { translate: 1000px 0; }"),
        "{css}"
    );
}

/// In Chrome, a fixed bar stays at the feed's top as the feed scrolls, and a
/// sticky one 100 px down scrolls with the content until it reaches the top,
/// then stays, as the player's `scroll_shift` draws them.
///
/// flip: `Walk::pin` starting a sticky pin's range at 0 → fails at "sticky at
/// 50 px".
#[test]
fn the_browser_holds_pins_as_the_player_does() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (doc, res, screen, _) = pinned(Pin::Fixed, 0.0, ScrollAxis::Vertical);
    for offset in [0.0, 100.0, 300.0] {
        let ink = sample(&doc, &res, screen, &browser, offset, 75.0);
        assert!(ink > 0.98, "fixed at {offset} px: {ink}");
    }
    let (doc, res, screen, _) = pinned(Pin::Sticky, 100.0, ScrollAxis::Vertical);
    // The feed's top is 60 down; the bar's middle is 15 under its top, which
    // sits 160 − offset down until the scroll reaches 100.
    for (offset, y, name) in [
        (0.0, 175.0, "sticky at 0 px"),
        (50.0, 125.0, "sticky at 50 px"),
        (250.0, 75.0, "sticky at 250 px"),
    ] {
        let ink = sample(&doc, &res, screen, &browser, offset, y);
        assert!(ink > 0.98, "{name}: {ink}");
    }
}

/// In Chrome, a sticky bar that its scroll effect also moves is drawn where
/// the player draws it, the pin's shift and the effect's move summed: inside
/// the effect's range, past it, and past the bar's sticking point, where
/// either alone would leave the sampled row white.
///
/// flip: `all_decls` leaving out `animation-composition` → fails at "at
/// 150 px".
#[test]
fn the_browser_adds_a_pin_to_a_scroll_effect_as_the_player_does() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (doc, res, screen) = pinned_and_moved();
    for offset in [150.0_f64, 250.0, 450.0] {
        // The feed's top is 60 down and the bar 100 into it: it scrolls up by
        // the offset, the pin brings back what passed 100, and the effect
        // lowers it by its share of 60 px. Sampled at the bar's middle.
        let pin = (offset - 100.0).max(0.0);
        let effect = 60.0 * (offset / 300.0).min(1.0);
        let top = 60.0 + 100.0 - offset + pin + effect;
        let ink = sample(&doc, &res, screen, &browser, offset, top + 15.0);
        assert!(ink > 0.98, "at {offset} px: {ink}");
    }
}

/// Scrolled to three offsets in Chrome, the title's opacity is the effect's
/// linear share of its range, as the player's `effect_now` reads it.
///
/// flip: `scroll_child` writing the range's ends swapped → fails at the
/// assertion, at 0 px.
#[test]
fn the_browser_plays_a_scroll_effect_as_the_player_does() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let (doc, res, screen, _, _) = effects(None, Pin::Scrolls);
    for offset in [0.0, 50.0, 100.0] {
        // The feed starts 60 down and the title 150 into it; it sits `offset`
        // higher and has risen its share of 40 px. Sampled 20 px under its top.
        let drawn_top = 60.0 + 150.0 - offset - 40.0 * (offset / 200.0);
        let got = sample(&doc, &res, screen, &browser, offset, drawn_top + 20.0);
        let want = 1.0 - offset / 200.0;
        assert!(
            (got - want).abs() < 0.02,
            "at {offset} px: browser {got}, player {want}"
        );
    }
}

/// The ink's darkness in the browser at `(200, y)` with the feed scrolled to
/// `offset`.
fn sample(
    doc: &Document,
    res: &Resolved,
    screen: NodeId,
    browser: &std::path::Path,
    offset: f64,
    y: f64,
) -> f64 {
    let out = Target::Html.export_with(
        doc,
        res,
        &[screen],
        &mastik_export::code::Options {
            reduced_motion_wrap: false,
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "mastik-scroll-effect-{}-{:?}-{offset}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mastik_export::code::fidelity::write_page(&out, &dir).unwrap();
    let index = dir.join("index.html");
    let html = std::fs::read_to_string(&index).unwrap().replace(
        "</body>",
        &format!("<script>document.querySelector('.feed').scrollTop = {offset};</script></body>"),
    );
    std::fs::write(&index, html).unwrap();
    let shot = dir.join("shot.png");
    let args = [
        "--disable-gpu".to_string(),
        "--hide-scrollbars".to_string(),
        "--force-device-scale-factor=1".to_string(),
        "--force-color-profile=srgb".to_string(),
        "--virtual-time-budget=3000".to_string(),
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
    let at = (y as usize) * info.line_size + 200 * channels;
    1.0 - f64::from(buf[at]) / 255.0
}

/// A scrolling frame's stroke stays on its box: the child that draws it over the
/// content undoes the scroll as a fixed pin does, and an outside stroke on a frame
/// that does not clip stays on the frame itself, where `overflow` cannot clip it.
/// flip: the Artboard arm without `hold_still` on the stroke → fails at "held";
/// `paint` reading `node.clip()` alone → fails at "outside".
#[test]
fn a_scrolling_frames_stroke_stays_on_its_box() {
    use mastik_core::{Stroke, StrokeAlign};
    let stroked = |align: StrokeAlign, clip: bool| {
        let (mut doc, _, screen) = landing(|_| Drive::default());
        let feed = doc.get(screen).unwrap().children()[1];
        doc.apply(&Transaction(vec![
            Operation::SetClip { id: feed, clip },
            Operation::SetStrokes {
                id: feed,
                strokes: keyed_by_position([Stroke {
                    brush: Brush::Solid(Color::BLACK).into(),
                    width: 1.0,
                    align,
                    ..Stroke::default()
                }]),
            },
        ]))
        .unwrap();
        let res = Resolved::rebuild(&doc);
        let out = Target::Html.export(&doc, &res, &[screen]);
        file(&out, "styles.css")
    };
    let rule = |css: &str, class: &str| {
        let at = css
            .find(&format!(".{class} {{"))
            .unwrap_or_else(|| panic!("{class}: {css}"));
        css[at..at + css[at..].find('}').unwrap()].to_string()
    };

    let css = stroked(StrokeAlign::Inside, true);
    assert!(rule(&css, "feed-stroke").contains("outline-offset: -1px;"));
    let pin = css
        .find("animation-name: feed-stroke-pin;")
        .unwrap_or_else(|| panic!("held: {css}"));
    let held = &css[pin..pin + css[pin..].find('}').unwrap()];
    assert!(
        held.contains("animation-timeline: scroll(nearest block);"),
        "{held}"
    );
    assert!(css.contains("100% { translate: 0 900px; }"), "{css}");

    let css = stroked(StrokeAlign::Outside, false);
    assert!(
        rule(&css, "feed").contains("outline: 1px solid"),
        "outside: {css}"
    );
    assert!(!css.contains(".feed-stroke"), "no over child: {css}");
}
