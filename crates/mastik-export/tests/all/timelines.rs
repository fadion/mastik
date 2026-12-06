//! `get_motion` (`timelines::read`): what it says each layer shows at a time,
//! sampled as the player plays it.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, Property, Timeline, Track, Value};
use mastik_core::prototype::Easing;
use mastik_core::{
    Document, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction, keyed_by_position,
};
use mastik_export::timelines;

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
/// within it shows the design.
///
/// flip: `sampled` sampling the whole track → fails at "the last key within
/// the length holds".
#[test]
fn keys_past_the_length_never_play() {
    let mut ids = IdSource::new(0x7B);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [board, title, late] = [(); 3].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        frame(board, page, 400.0, (0.0, 0.0), "Screen"),
        frame(title, board, 100.0, (0.0, 0.0), "Title"),
        frame(late, board, 100.0, (0.0, 40.0), "Late"),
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
/// sampled on the instance's clock, and a read of that layer is not refused.
///
/// flip: `overridden` finding no layer → fails at "the copy's own keys".
#[test]
fn an_instances_own_tracks_are_read() {
    let (mut doc, inst) = card_on_screen();
    let dot = doc.get(inst).unwrap().children()[0];
    doc.apply(&Transaction(vec![Operation::SetTracks {
        id: dot,
        tracks: keyed_by_position([track(Property::X, &[(0, 0.0), (1000, 300.0)])]),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = timelines::read(&doc, &res, Some(dot), &[1000]).unwrap();
    let instance = &out["instances"][0];
    assert_eq!(
        instance["layers"][0]["tracks"][0]["says"], "0 px at 0 ms, linear to 300 px at 1000 ms",
        "the copy's own keys: {out}"
    );
    assert_eq!(
        instance["at"][0]["layers"][0]["values"]["x"], "300 px",
        "{out}"
    );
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
