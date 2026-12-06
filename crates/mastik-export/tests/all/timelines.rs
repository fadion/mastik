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
