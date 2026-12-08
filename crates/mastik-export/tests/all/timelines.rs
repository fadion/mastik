//! `get_motion` (`timelines::read`): what it says each layer shows at a time,
//! sampled as the player plays it.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::read as timelines;
use mastik_core::motion::{Drive, Ease, Key, Property, Repeat, Timeline, Track, Value};
use mastik_core::prototype::Easing;
use mastik_core::{
    Document, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction, item::keyed_by_position,
};

fn frame(id: NodeId, parent: NodeId, w: f64, at: (f64, f64), name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(w, 20.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    }
}

fn track(property: Property, keys: &[(u32, f64)]) -> Track {
    Track {
        property,
        keys: keys
            .iter()
            .map(|&(ms, v)| Key {
                ms,
                value: Value::Number(v),
                ease: Ease::Curve(Easing::Linear),
            })
            .collect(),
        by_parent: false,
    }
}

/// A 1000 ms screen *Landing* and a main *Row* whose *Dot* is keyed; an
/// instance of Row on Landing keyed `by_parent` (`fade`), made a list of three
/// rows with a 100 ms stagger.
struct Listed {
    doc: Document,
    res: Resolved,
    board: NodeId,
}

fn listed(fade: Track) -> Listed {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{DataSet, List, Source};
    let mut ids = IdSource::new(0x7A);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, main, dot] = [(); 3].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        frame(board, page, 400.0, (0.0, 0.0), "Landing"),
        frame(main, page, 120.0, (600.0, 0.0), "Row"),
        frame(dot, main, 10.0, (0.0, 0.0), "Dot"),
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: dot,
            tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (800, 20.0)])]),
        },
    ]))
    .unwrap();
    let (tx, item) = mastik_core::build::place_instance(&doc, &mut ids, main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    let mut fade = fade;
    fade.by_parent = true;
    doc.apply(&Transaction(vec![Operation::SetTracks {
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
    assert_eq!(
        doc.get(l).unwrap().list().unwrap().copies.len(),
        2,
        "fixture: three rows"
    );
    let res = Resolved::rebuild(&doc);
    Listed { doc, res, board }
}

/// Each layer's values at the one time `at` read on `owner`'s timeline, in
/// document order: its id and the first value it reports.
fn values_at(doc: &Document, res: &Resolved, owner: NodeId, at: u32) -> Vec<(String, String)> {
    let out = timelines::read(doc, res, Some(owner), &[at]).unwrap();
    let layers = &out["timelines"][0]["at"][0]["layers"];
    layers
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let v = l["values"].as_object().unwrap().values().next().unwrap();
            (
                l["id"].as_str().unwrap().to_owned(),
                v.as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// A list row samples the tracks it takes from the timeline around it late by
/// its stagger, as the player poses it, and its clock says so.
///
/// flip: `owner_json` sampling every row at the owner's time → fails at "rows
/// late by their place".
#[test]
fn a_lists_stagger_delays_each_row() {
    let f = listed(track(Property::Opacity, &[(0, 0.0), (600, 1.0)]));
    let mut got: Vec<String> = values_at(&f.doc, &f.res, f.board, 300)
        .into_iter()
        .map(|(_, v)| v)
        .filter(|v| v.ends_with('%'))
        .collect();
    got.sort();
    assert_eq!(got, ["16.67%", "33.33%", "50%"], "rows late by their place");
    let out = timelines::read(&f.doc, &f.res, None, &[]).unwrap();
    let says: Vec<&str> = out["instances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["says"].as_str().unwrap())
        .collect();
    assert!(
        says.iter()
            .any(|s| s.contains("200 ms late, by its place in the list")),
        "{says:?}"
    );
}

/// Keys past the timeline's length are left out before sampling, as the
/// player leaves them: the last key within it holds, and a track with none
/// within it shows the design; for a path, the distance at the design time,
/// which no field stores.
///
/// flip: `sampled` sampling the whole track → fails at "the last key within
/// the length holds"; `sampled` sampling the emptied path track → fails at
/// "the path's design distance".
#[test]
fn keys_past_the_length_never_play() {
    let mut ids = IdSource::new(0x7B);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, title, late, route, rider] = [(); 5].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        frame(board, page, 400.0, (0.0, 0.0), "Screen"),
        frame(title, board, 100.0, (0.0, 0.0), "Title"),
        frame(late, board, 100.0, (0.0, 40.0), "Late"),
        frame(route, board, 100.0, (0.0, 80.0), "Route"),
        frame(rider, board, 10.0, (0.0, 120.0), "Rider"),
        Operation::SetTracks {
            id: rider,
            tracks: keyed_by_position([track(
                Property::Path {
                    layer: route,
                    turn: false,
                },
                &[(1500, 0.5), (2000, 1.0)],
            )]),
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: title,
            tracks: keyed_by_position([track(
                Property::Opacity,
                &[(0, 0.0), (300, 1.0), (2000, 0.0)],
            )]),
        },
        Operation::SetTracks {
            id: late,
            tracks: keyed_by_position([track(Property::Opacity, &[(1500, 0.2), (2000, 0.6)])]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let got = values_at(&doc, &res, board, 500);
    let of = |id: NodeId| {
        got.iter()
            .find(|(w, _)| *w == id.to_wire())
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(
        of(title),
        Some("100%"),
        "the last key within the length holds"
    );
    assert_eq!(of(late), Some("100%"), "the design shows");
    assert_eq!(of(rider), Some("50%"), "the path's design distance");
}

/// A *Card* main on a 1000 ms timeline whose *Dot* is keyed X 0 → 20 px over
/// it, and an instance of Card on a screen; the document and the instance.
fn card_on_screen() -> (Document, NodeId) {
    let mut ids = IdSource::new(0x7D);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, main, dot] = [(); 3].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        frame(board, page, 400.0, (0.0, 0.0), "Screen"),
        frame(main, page, 100.0, (600.0, 0.0), "Card"),
        frame(dot, main, 10.0, (0.0, 0.0), "Dot"),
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
            tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (1000, 20.0)])]),
        },
    ]))
    .unwrap();
    let (tx, inst) = mastik_core::build::place_instance(&doc, &mut ids, main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    (doc, inst)
}

/// A held instance names the frame the evaluator shows: its negative delay
/// through its speed, within the timeline's length.
///
/// flip: `instance_json` naming the delay alone → fails at "through its speed".
#[test]
fn a_held_instance_names_the_frame_it_shows() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let (doc, inst) = card_on_screen();
    let says = |doc: &Document, delay: i32| {
        let mut doc = doc.clone();
        doc.apply(&Transaction(vec![Operation::SetClock {
            id: inst,
            clock: InstanceClock {
                repeat: Some(Repeat::Hold),
                delay_ms: Some(delay),
                speed: Some(2.0),
                ..InstanceClock::default()
            },
        }]))
        .unwrap();
        let res = Resolved::rebuild(&doc);
        let out = timelines::read(&doc, &res, None, &[]).unwrap();
        out["instances"][0]["says"].as_str().unwrap().to_owned()
    };
    assert!(
        says(&doc, -300).contains("held at 600 ms"),
        "through its speed"
    );
    assert!(
        says(&doc, -5000).contains("held at 1000 ms"),
        "within the length"
    );
}

/// A copy that overrides its main's track lists its own under its instance,
/// sampled on the instance's clock (twice as fast here), and a read of that
/// layer is not refused; the root's own main-side track is listed too.
///
/// flip: `overridden` finding no layer → fails at "the copy's own keys";
/// `instance_json` sampling on the timeline's own clock → fails at "on the
/// instance's clock"; `overridden` skipping the root → fails at "the root's
/// own track".
#[test]
fn an_instances_own_tracks_are_read() {
    use mastik_core::motion::InstanceClock;
    let (mut doc, inst) = card_on_screen();
    let dot = doc.get(inst).unwrap().children()[0];
    doc.apply(&Transaction(vec![
        Operation::SetTracks {
            id: dot,
            tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (1000, 300.0)])]),
        },
        Operation::SetClock {
            id: inst,
            clock: InstanceClock {
                speed: Some(2.0),
                ..InstanceClock::default()
            },
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = timelines::read(&doc, &res, Some(dot), &[500]).unwrap();
    let instance = &out["instances"][0];
    let row = |at: &serde_json::Value, id: NodeId| {
        at.as_array()
            .and_then(|l| l.iter().find(|r| r["id"] == id.to_wire()).cloned())
            .unwrap_or_default()
    };
    assert_eq!(
        row(&instance["layers"], dot)["tracks"][0]["says"],
        "0 px at 0 ms, linear to 300 px at 1000 ms",
        "the copy's own keys: {out}"
    );
    assert_eq!(
        row(&instance["at"][0]["layers"], dot)["values"]["x"],
        "300 px",
        "on the instance's clock: {out}"
    );
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: inst,
        tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (1000, 50.0)])]),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = timelines::read(&doc, &res, None, &[]).unwrap();
    let instance = &out["instances"][0];
    assert_eq!(
        row(&instance["layers"], inst)["tracks"][0]["says"],
        "0 px at 0 ms, linear to 50 px at 1000 ms",
        "the root's own track: {out}"
    );
}

/// A *Button* main used inside *Card*, and Card on a screen: a key on the
/// label inside the nested button copy is listed under that copy, on its
/// clock, and not under the Card instance around it.
///
/// flip: `overridden` taking every overridden layer in reset's scope → fails
/// at "not under the card".
#[test]
fn a_nested_copys_keys_are_read_under_the_nested_copy() {
    use mastik_core::motion::InstanceClock;
    let (mut doc, first) = card_on_screen();
    let card_main = mastik_core::component::main_of(&doc, first).unwrap();
    let board = doc.get(first).unwrap().parent().unwrap();
    let mut ids = IdSource::new(0x7F);
    let page = doc.first_page();
    let [button, label] = [(); 2].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        frame(button, page, 60.0, (900.0, 0.0), "Button"),
        frame(label, button, 40.0, (0.0, 0.0), "Label"),
        Operation::SetComponent {
            id: button,
            component: true,
        },
        Operation::SetTimeline {
            id: button,
            timeline: Some(Timeline {
                length_ms: 400,
                ..Timeline::default()
            }),
        },
    ]))
    .unwrap();
    let (tx, _) =
        mastik_core::build::place_instance(&doc, &mut ids, button, card_main, None).unwrap();
    doc.apply(&tx).unwrap();
    let (tx, card) =
        mastik_core::build::place_instance(&doc, &mut ids, card_main, board, None).unwrap();
    doc.apply(&tx).unwrap();
    let btn = doc
        .get(card)
        .unwrap()
        .children()
        .iter()
        .copied()
        .find(|c| mastik_core::component::main_of(&doc, *c) == Some(button))
        .expect("the card holds a button copy");
    let inner = doc.get(btn).unwrap().children()[0];
    doc.apply(&Transaction(vec![
        Operation::SetTracks {
            id: inner,
            tracks: keyed_by_position([track(Property::Opacity, &[(0, 0.0), (400, 1.0)])]),
        },
        Operation::SetClock {
            id: btn,
            clock: InstanceClock {
                speed: Some(2.0),
                ..InstanceClock::default()
            },
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = timelines::read(&doc, &res, None, &[100]).unwrap();
    let entry = |id: NodeId| {
        out["instances"]
            .as_array()
            .and_then(|l| l.iter().find(|i| i["id"] == id.to_wire()).cloned())
            .unwrap_or_else(|| panic!("an entry for {id:?}: {out}"))
    };
    let lists = |e: &serde_json::Value| {
        e["layers"]
            .as_array()
            .is_some_and(|l| l.iter().any(|r| r["id"] == inner.to_wire()))
    };
    assert!(!lists(&entry(card)), "not under the card: {out}");
    let nested = entry(btn);
    assert!(lists(&nested), "under the nested copy: {out}");
    let at = nested["at"][0]["layers"]
        .as_array()
        .and_then(|l| l.iter().find(|r| r["id"] == inner.to_wire()).cloned())
        .unwrap_or_default();
    assert_eq!(at["values"]["opacity"], "50%", "on its clock: {out}");
}

/// A layer's keyed offsets move it along its parent's axes: under a parent
/// turned a quarter, an x key carries it up, out of a short clipping frame,
/// which the read notes.
///
/// flip: `clipped` adding the offsets to the world bounds as they are → fails
/// at "noted".
#[test]
fn a_clip_is_judged_along_the_parents_axes() {
    let mut ids = IdSource::new(0x7E);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, window, turned, dot] = [(); 4].map(|_| ids.mint());
    let artboard = |w: f64, h: f64| NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let create = |id, parent, kind, transform, name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(transform),
        name: Some(name.into()),
    };
    doc.apply(&Transaction(vec![
        create(
            board,
            page,
            artboard(400.0, 200.0),
            Affine::IDENTITY,
            "Screen",
        ),
        create(
            window,
            board,
            artboard(400.0, 200.0),
            Affine::IDENTITY,
            "Window",
        ),
        create(
            turned,
            window,
            artboard(50.0, 50.0),
            Affine::translate((200.0, 150.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2),
            "Turned",
        ),
        create(dot, turned, artboard(20.0, 20.0), Affine::IDENTITY, "Dot"),
        Operation::SetClip {
            id: window,
            clip: true,
        },
        Operation::SetClip {
            id: turned,
            clip: false,
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: dot,
            tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (1000, -170.0)])]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = timelines::read(&doc, &res, None, &[]).unwrap();
    let noted = out["notes"].as_array().is_some_and(|n| {
        n.iter()
            .any(|n| n.as_str().unwrap().contains("outside “Window”"))
    });
    assert!(noted, "noted: {out}");
}

/// A 400×200 clipping *Screen* on a 1000 ms timeline (`drive`, repeating
/// forever) holding a 20 px *Dot* at `at` keyed X 0 → `dx`, inside a clipping
/// 400×200 *Window* when `window`; the screen a main when `main`.
fn moving_dot(at: (f64, f64), dx: f64, window: bool, main: bool, drive: Drive) -> Document {
    let mut ids = IdSource::new(0x7F);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, frame_id, dot] = [(); 3].map(|_| ids.mint());
    let parent = if window { frame_id } else { board };
    let mut ops = vec![frame(board, page, 400.0, (0.0, 0.0), "Screen")];
    if window {
        ops.push(frame(frame_id, board, 400.0, (0.0, 0.0), "Window"));
        ops.push(Operation::SetClip {
            id: frame_id,
            clip: true,
        });
    }
    ops.extend([
        frame(dot, parent, 20.0, at, "Dot"),
        Operation::SetClip {
            id: board,
            clip: true,
        },
        Operation::SetComponent {
            id: board,
            component: main,
        },
        Operation::SetTimeline {
            id: board,
            timeline: Some(Timeline {
                length_ms: 1000,
                repeat: Repeat::Forever,
                drive,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: dot,
            tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (1000, dx)])]),
        },
    ]);
    doc.apply(&Transaction(ops)).unwrap();
    doc
}

/// Whether the read of `doc` notes a clip by a frame named `frame`.
fn clip_noted(doc: &Document, frame: &str) -> bool {
    let res = Resolved::rebuild(doc);
    let out = timelines::read(doc, &res, None, &[]).unwrap();
    out["notes"].as_array().is_some_and(|n| {
        n.iter()
            .any(|n| n.as_str().unwrap().contains(&format!("outside “{frame}”")))
    })
}

/// A layer designed outside the frame that clips it is not noted for moving
/// further out: it starts where the clip already hides it.
///
/// flip: `clipped` without the return for a layer starting outside → fails at
/// "starts outside already".
#[test]
fn a_layer_starting_outside_its_clip_is_not_noted() {
    let inside = moving_dot((0.0, 0.0), 500.0, true, false, Drive::Time);
    assert!(
        clip_noted(&inside, "Window"),
        "fixture: moving out is noted"
    );
    let outside = moving_dot((500.0, 0.0), 100.0, true, false, Drive::Time);
    assert!(!clip_noted(&outside, "Window"), "starts outside already");
}

/// A screen's edge is not a clip the read notes, since an entrance comes from
/// off-screen; a main's edge is, as each use clips there.
///
/// flip: `clipped` counting the owner as clipping whatever it is → fails at
/// "a screen's edge".
#[test]
fn a_screens_edge_is_no_clip_but_a_mains_is() {
    let screen = moving_dot((0.0, 0.0), 500.0, false, false, Drive::Time);
    assert!(!clip_noted(&screen, "Screen"), "a screen's edge");
    let main = moving_dot((0.0, 0.0), 500.0, false, true, Drive::Time);
    assert!(clip_noted(&main, "Screen"), "a main's edge");
}

/// Under a scroll drive the time asked for is the place on the timeline
/// itself, never wrapped through the repeat: no `on_timeline_ms` is said.
///
/// flip: `on_timeline` sampling a scroll-driven timeline through its clock →
/// fails at "the place itself".
#[test]
fn a_scroll_driven_read_samples_the_place_itself() {
    let scroll = Drive::Scroll {
        frame: None,
        from: 0.0,
        to: 600.0,
    };
    let read = |drive| {
        let doc = moving_dot((0.0, 0.0), 100.0, false, false, drive);
        let res = Resolved::rebuild(&doc);
        timelines::read(&doc, &res, None, &[1500]).unwrap()["timelines"][0]["at"][0].clone()
    };
    let timed = read(Drive::Time);
    assert_eq!(
        timed["on_timeline_ms"], 500.0,
        "fixture: time wraps: {timed}"
    );
    let scrolled = read(scroll);
    assert!(
        scrolled.get("on_timeline_ms").is_none()
            && scrolled["layers"][0].get("on_timeline_ms").is_none(),
        "the place itself: {scrolled}"
    );
}
