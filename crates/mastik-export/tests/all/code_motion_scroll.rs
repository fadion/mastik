//! Code export of a timeline that follows the scroll: a scrolling frame
//! written as a scroll container, the same keyframes played on a scroll
//! timeline over its range, guarded by `@supports`, and the report saying what
//! each timeline follows.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Drive, Ease, Key, Property, Timeline, Track, Value};
use mastik_core::peniko::Color;
use mastik_core::prototype::{LayerPlay, ScrollAxis};
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    keyed_by_position,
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
