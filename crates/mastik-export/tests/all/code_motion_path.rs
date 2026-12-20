//! Code export of a layer moving along another layer's outline: `offset-path`
//! measured from the element's own top-left and shifted so the design stands
//! still, the distance through a registered `--m-path`, and the turn through
//! `offset-rotate`; in a browser, paused at several times, where the evaluator
//! draws it.

use mastik_core::keying;
use mastik_core::kurbo::{Affine, BezPath, Point, Rect, RoundedRectRadii, Size};
use mastik_core::motion::eval::pose;
use mastik_core::motion::{Ease, Key, Property, Track, Value};
use mastik_core::prototype::Easing;
use mastik_core::{Document, IdSource, Keyed, NodeId, NodeKind, Operation, Resolved, Transaction};
use mastik_export::code::{CodeExport, Options, Target};

fn create(id: NodeId, parent: NodeId, kind: NodeKind, at: Affine, name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(at),
        name: Some(name.into()),
    }
}

/// An L: right 100 px, then down 100 px.
fn ell() -> NodeKind {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((100.0, 0.0));
    path.line_to((100.0, 100.0));
    NodeKind::Path {
        path,
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: Default::default(),
    }
}

struct Fixture {
    doc: Document,
    res: Resolved,
    board: NodeId,
    card: NodeId,
}

/// A 1 s *Screen* holding the L at (20, 30) and a 20×10 *Card* at (60, 100),
/// turned by `turned` radians, travelling the L linearly from distance `from`
/// at 0 ms, the design time, to `to` at 1 s, turning with it when `turn`.
fn fixture(turn: bool, turned: f64, (from, to): (f64, f64)) -> Fixture {
    let mut ids = IdSource::new(0x5C);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, route, card] = [(); 3].map(|_| ids.mint());
    let key = |ms, v| Key {
        ms,
        value: Value::Number(v),
        ease: Ease::Curve(Easing::Linear),
    };
    doc.apply(&Transaction(vec![
        create(
            board,
            page,
            NodeKind::Artboard {
                size: Size::new(300.0, 300.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            Affine::IDENTITY,
            "Screen",
        ),
        create(
            route,
            board,
            ell(),
            Affine::translate((20.0, 30.0)),
            "Route",
        ),
        create(
            card,
            board,
            NodeKind::Rect {
                size: Size::new(20.0, 10.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            Affine::translate((60.0, 100.0)) * Affine::rotate(turned),
            "Card",
        ),
        Operation::SetTracks {
            id: card,
            tracks: vec![Keyed::new(
                ids.mint_item(),
                Track {
                    property: Property::Path { layer: route, turn },
                    keys: vec![key(0, from), key(1000, to)],
                    by_parent: false,
                },
            )],
        },
    ]))
    .expect("seed");
    let res = Resolved::rebuild(&doc);
    Fixture {
        doc,
        res,
        board,
        card,
    }
}

/// `f` with the card's pivot moved to its top-left corner.
fn pivoted(mut f: Fixture) -> Fixture {
    f.doc
        .apply(&Transaction(vec![Operation::SetPivot {
            id: f.card,
            pivot: Some(mastik_core::Pivot::Normalized(
                mastik_core::kurbo::Vec2::ZERO,
            )),
        }]))
        .expect("a pivot");
    f.res = Resolved::rebuild(&f.doc);
    f
}

fn file(out: &CodeExport, path: &str) -> String {
    String::from_utf8(out.file(path).expect("the file").to_vec()).unwrap()
}

fn rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let at = css
        .find(&format!("{selector} {{"))
        .unwrap_or_else(|| panic!("no rule {selector}: {css}"));
    let end = css[at..].find('}').unwrap();
    &css[at..at + end]
}

/// The path is written from the element's own top-left, its point at the design
/// distance on the pivot, which is the anchor; the distance animates a
/// registered percentage.
///
/// flip: `Walk::offset_path` leaving the route where it lies in the parent →
/// fails at "shifted onto the anchor"; its anchor without the pivot term →
/// fails at "the pivot is the anchor".
#[test]
fn a_path_track_is_an_offset_path_through_a_registered_percentage() {
    let f = fixture(true, 0.0, (0.0, 1.0));
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let card = rule(&css, ".card");
    assert!(
        card.contains("offset-path: path(\"M 10 5 L 110 5 L 110 105\");"),
        "shifted onto the anchor: {card}"
    );
    assert!(card.contains("offset-anchor: 10px 5px;"), "{card}");
    assert!(card.contains("offset-rotate: auto;"), "{card}");
    assert!(
        card.contains("offset-distance: var(--m-path, 0%);"),
        "{card}"
    );
    assert!(card.contains("--m-path: 0%;"), "{card}");
    assert!(css.contains("syntax: '<percentage>'"), "{css}");
    assert!(
        css.contains("0% { --m-path: 0%; }") && css.contains("100% { --m-path: 100%; }"),
        "{css}"
    );
    // Unturned, the path never turns the layer.
    let f = fixture(false, 0.0, (0.0, 1.0));
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(
        rule(&css, ".card").contains("offset-rotate: 0deg;"),
        "{css}"
    );
    // Designed on the down stroke, the tangent's quarter turn is taken back.
    let f = fixture(true, 0.0, (0.6, 0.0));
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    assert!(
        rule(&css, ".card").contains("offset-rotate: auto -90deg;"),
        "{css}"
    );
    // A pivot at the top-left is the anchor, the route shifted onto it.
    let f = pivoted(fixture(true, 0.0, (0.0, 1.0)));
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let card = rule(&css, ".card");
    assert!(
        card.contains("offset-anchor: 0 0;"),
        "the pivot is the anchor: {card}"
    );
    assert!(
        card.contains("offset-path: path(\"M 0 0 L 100 0 L 100 100\");"),
        "{card}"
    );
}

/// A key past the timeline's end plays no part in the design distance, as the
/// canvas reads it: on a half-second timeline designed at its end, the 1 s key
/// is left out and the design holds the 0 ms key's 0%.
///
/// flip: `Walk::offset_path` sampling the whole track → fails at "the design
/// distance" (50%).
#[test]
fn a_path_key_past_the_end_leaves_the_design_distance_alone() {
    let mut f = fixture(true, 0.0, (0.0, 1.0));
    f.doc
        .apply(&Transaction(vec![Operation::SetTimeline {
            id: f.board,
            timeline: Some(mastik_core::motion::Timeline {
                length_ms: 500,
                design_ms: 500,
                ..Default::default()
            }),
        }]))
        .expect("a timeline");
    f.res = Resolved::rebuild(&f.doc);
    let out = Target::Html.export(&f.doc, &f.res, &[f.board]);
    let css = file(&out, "styles.css");
    let card = rule(&css, ".card");
    assert!(
        card.contains("--m-path: 0%;"),
        "the design distance: {card}"
    );
}

/// The card's box the evaluator draws at `ms`, in the screen's space.
fn evaluated(f: &Fixture, ms: f64) -> Rect {
    let n = f.doc.get(f.card).unwrap();
    let p = pose(n.tracks(), false, ms);
    let ops = keying::pose_ops(
        &f.doc,
        &f.res,
        f.card,
        n.transform(),
        &p,
        &keying::Fields::of(n),
    );
    let m = ops
        .iter()
        .find_map(|op| match op {
            Operation::SetTransform { transform, .. } => Some(*transform),
            _ => None,
        })
        .unwrap_or_else(|| n.transform());
    let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)].map(|c| m * Point::from(c));
    corners
        .iter()
        .skip(1)
        .fold(Rect::from_points(corners[0], corners[0]), |r, p| {
            r.union_pt(*p)
        })
}

/// The card's box in the browser at each of `times`, paused there, relative to
/// the screen's element.
fn in_browser(f: &Fixture, browser: &std::path::Path, times: &[f64]) -> Vec<Rect> {
    let out = Target::Html.export_with(
        &f.doc,
        &f.res,
        &[f.board],
        &Options {
            reduced_motion_wrap: false,
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "mastik-motion-path-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mastik_export::code::fidelity::write_page(&out, &dir).unwrap();
    let index = dir.join("index.html");
    let mut html = std::fs::read_to_string(&index).unwrap();
    let list: Vec<String> = times.iter().map(|t| t.to_string()).collect();
    let script = format!(
        "<script>
        const out = [];
        for (const t of [{}]) {{
          for (const a of document.getAnimations()) {{ a.pause(); a.currentTime = t; }}
          const s = document.querySelector('.screen').getBoundingClientRect();
          const b = document.querySelector('.card').getBoundingClientRect();
          out.push([b.left - s.left, b.top - s.top, b.right - s.left, b.bottom - s.top].join(','));
        }}
        document.body.setAttribute('data-boxes', out.join(';'));
        </script>",
        list.join(",")
    );
    html = html.replace("</body>", &format!("{script}</body>"));
    std::fs::write(&index, html).unwrap();
    let args = [
        "--disable-gpu".to_string(),
        "--virtual-time-budget=5000".to_string(),
        "--dump-dom".to_string(),
        format!("file://{}", index.display()),
    ];
    let dom =
        mastik_export::code::fidelity::headless(browser, &dir, &args).expect("the browser runs");
    let dom = String::from_utf8_lossy(&dom).to_string();
    let _ = std::fs::remove_dir_all(&dir);
    let at = dom.find("data-boxes=\"").expect("the script ran") + "data-boxes=\"".len();
    let end = dom[at..].find('"').unwrap();
    dom[at..at + end]
        .split(';')
        .map(|b| {
            let v: Vec<f64> = b.split(',').map(|x| x.parse().unwrap()).collect();
            Rect::new(v[0], v[1], v[2], v[3])
        })
        .collect()
}

/// Paused along the way back from the down stroke round the corner to the
/// start, a plain and a turned card, each turning with the path or not, and a
/// turned one pivoting at its top-left, stand in the browser where the
/// evaluator puts them, which is where the player and the playhead draw them.
///
/// flip: `Walk::offset_path` writing `offset-rotate: auto` without the design
/// tangent taken back → fails at "turn true, turned 0"; its anchor without the
/// pivot term → fails at "pivot moved true".
#[test]
fn the_browser_plays_the_path_as_the_evaluator_does() {
    let Some(browser) = mastik_export::code::fidelity::browser() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "no headless browser found"
        );
        eprintln!("skipped: no headless browser found (set MASTIK_BROWSER)");
        return;
    };
    let times = [0.0, 250.0, 500.0, 750.0];
    for (turn, turned, pivot) in [
        (false, 0.0, false),
        (true, 0.0, false),
        (true, 0.4, false),
        (false, 0.4, false),
        (true, 0.4, true),
    ] {
        let f = match pivot {
            true => pivoted(fixture(turn, turned, (0.6, 0.0))),
            false => fixture(turn, turned, (0.6, 0.0)),
        };
        let (start, half) = (evaluated(&f, 0.0), evaluated(&f, 500.0));
        assert!(
            (start.center() - half.center()).hypot() > 20.0,
            "fixture: the card moves"
        );
        let got = in_browser(&f, &browser, &times);
        for (t, g) in times.iter().zip(&got) {
            let want = evaluated(&f, *t);
            let off = [
                g.x0 - want.x0,
                g.y0 - want.y0,
                g.x1 - want.x1,
                g.y1 - want.y1,
            ];
            assert!(
                off.iter().all(|d| d.abs() < 0.5),
                "turn {turn}, turned {turned}, pivot moved {pivot}, at {t} ms: browser {g:?}, \
                 evaluator {want:?}"
            );
        }
    }
}
