//! The motion model on a layer (`motion`): tracks and timelines through the
//! commit door, undo, the save format, a copy and an instance.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, MotionError, Property, Repeat, Timeline, Track, Value};
use mastik_core::{
    Document, History, IdSource, Keyed, NodeId, NodeKind, OpError, Operation, Transaction, io,
};

fn frame(id: NodeId, parent: NodeId, index: usize, name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Artboard {
            size: Size::new(100.0, 100.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::IDENTITY),
        name: Some(name.into()),
    }
}

/// A page holding a frame `screen` with a child frame `card`.
fn screen() -> (Document, IdSource, NodeId, NodeId) {
    let mut ids = IdSource::new(0x7E);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (screen, card) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(screen, page, 0, "Screen"),
        frame(card, screen, 0, "Card"),
    ]))
    .expect("seed");
    (doc, ids, screen, card)
}

fn track(ids: &mut IdSource, property: Property, keys: &[(u32, f64)]) -> Keyed<Track> {
    Keyed::new(
        ids.mint_item(),
        Track {
            property,
            keys: keys
                .iter()
                .map(|&(ms, v)| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::default(),
                })
                .collect(),
            by_parent: false,
        },
    )
}

fn set(id: NodeId, tracks: Vec<Keyed<Track>>) -> Transaction {
    Transaction(vec![Operation::SetTracks { id, tracks }])
}

fn round_trip(doc: &Document) -> Document {
    io::load(&io::save(doc).expect("saves")).expect("loads")
}

/// A layer's tracks and an owner's timeline save and load as they were.
///
/// flip: `NodeDto::from_node` writing no tracks → fails at "tracks loaded".
#[test]
fn tracks_and_a_timeline_round_trip_through_the_file() {
    let (mut doc, mut ids, screen, card) = screen();
    let tracks = vec![
        track(&mut ids, Property::X, &[(0, -80.0), (400, 0.0)]),
        track(&mut ids, Property::Opacity, &[(0, 0.0), (250, 1.0)]),
    ];
    let timeline = Timeline {
        length_ms: 2400,
        design_ms: 2400,
        repeat: Repeat::Forever,
        ..Timeline::default()
    };
    doc.apply(&Transaction(vec![
        Operation::SetTracks {
            id: card,
            tracks: tracks.clone(),
        },
        Operation::SetTimeline {
            id: screen,
            timeline: Some(timeline),
        },
    ]))
    .expect("taken");
    let loaded = round_trip(&doc);
    assert_eq!(loaded.get(card).unwrap().tracks(), tracks, "tracks loaded");
    assert_eq!(
        loaded.get(screen).unwrap().timeline(),
        Some(&timeline),
        "timeline loaded"
    );
}

/// A scroll drive saves and loads as it was, a timeline over time writes no
/// `drive` at all, and the door refuses an empty range and in view on a
/// screen's timeline.
///
/// flip: `op_set_timeline` without its in-view check → fails at "a screen
/// follows no view".
#[test]
fn a_drive_round_trips_and_the_door_checks_it() {
    use mastik_core::motion::{Drive, ViewRange};
    let (mut doc, _, screen, card) = screen();
    let over_time = Timeline::default();
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: screen,
        timeline: Some(over_time),
    }]))
    .expect("taken");
    let text = String::from_utf8(io::save(&doc).unwrap()).unwrap();
    assert!(!text.contains("drive"), "skipped over time");
    let scrolled = Timeline {
        drive: Drive::Scroll {
            frame: Some(card),
            from: 0.0,
            to: 600.0,
        },
        ..Timeline::default()
    };
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: screen,
        timeline: Some(scrolled),
    }]))
    .expect("taken");
    assert_eq!(
        round_trip(&doc).get(screen).unwrap().timeline(),
        Some(&scrolled)
    );
    let refused = |drive: Drive| {
        let t = Timeline {
            drive,
            ..Timeline::default()
        };
        doc.clone()
            .apply(&Transaction(vec![Operation::SetTimeline {
                id: screen,
                timeline: Some(t),
            }]))
            .err()
    };
    assert!(
        matches!(
            refused(Drive::View(ViewRange::Cover)),
            Some(OpError::BadMotion(MotionError::ViewOnScreen))
        ),
        "a screen follows no view"
    );
    assert!(matches!(
        refused(Drive::Scroll {
            frame: None,
            from: 40.0,
            to: 40.0
        }),
        Some(OpError::BadMotion(MotionError::BadRange))
    ));
}

/// Starting on entering the view is a main's timeline's and any instance's clock,
/// never a screen's, and saves and loads as it was. A held use waits for nothing,
/// nor does one whose timeline follows the scroll.
///
/// flip: `Timeline::check_owner` without its start arm → fails at "a screen has no
/// use to enter".
#[test]
fn a_start_on_entering_the_view_is_a_mains() {
    use mastik_core::motion::{Drive, InstanceClock, Start, ViewRange, shows};
    let (mut doc, _, screen, card) = screen();
    let enters = Timeline {
        start: Start::InView,
        ..Timeline::default()
    };
    let set = |id| {
        Transaction(vec![Operation::SetTimeline {
            id,
            timeline: Some(enters),
        }])
    };
    assert!(
        matches!(
            doc.apply(&set(screen)),
            Err(OpError::BadMotion(MotionError::EntersOnScreen))
        ),
        "a screen has no use to enter"
    );
    doc.apply(&Transaction(vec![Operation::SetComponent {
        id: card,
        component: true,
    }]))
    .expect("a main");
    doc.apply(&set(card)).expect("taken");
    assert_eq!(
        round_trip(&doc).get(card).unwrap().timeline(),
        Some(&enters)
    );

    let waits = |clock: InstanceClock, t: &Timeline| clock.waits_for_view(t);
    assert!(waits(InstanceClock::default(), &enters), "the timeline's");
    let own = |start| InstanceClock {
        start: Some(start),
        ..InstanceClock::default()
    };
    assert!(waits(own(Start::InView), &Timeline::default()), "its own");
    assert!(!waits(own(Start::WithTransition), &enters), "set apart");
    let held = InstanceClock {
        repeat: Some(Repeat::Hold),
        ..InstanceClock::default()
    };
    assert!(!waits(held, &enters), "one frame waits for nothing");
    let scrolled = Timeline {
        drive: Drive::View(ViewRange::Enter),
        ..enters
    };
    assert!(!waits(InstanceClock::default(), &scrolled), "no clock");

    assert!(!shows(100.0, 30.0, 100.0), "flush below shows nothing");
    assert!(shows(99.0, 30.0, 100.0) && shows(-30.0, 30.0, 100.0));
    assert!(!shows(-31.0, 30.0, 100.0), "gone past the top");
}

/// A frame left holding an in-view timeline (a main made a plain frame, as an
/// import with *Components* off does) can be changed to play over time and the
/// change undone: the undo puts the view drive back.
///
/// flip: `op_set_timeline` refusing in view while restoring → fails at "undone".
#[test]
fn an_in_view_timeline_left_on_a_frame_undoes() {
    use mastik_core::motion::{Drive, ViewRange};
    let (mut doc, _, screen, _) = screen();
    let in_view = Timeline {
        drive: Drive::View(ViewRange::Cover),
        ..Timeline::default()
    };
    doc.apply(&Transaction(vec![
        Operation::SetComponent {
            id: screen,
            component: true,
        },
        Operation::SetTimeline {
            id: screen,
            timeline: Some(in_view),
        },
        Operation::SetComponent {
            id: screen,
            component: false,
        },
    ]))
    .expect("fixture: a frame holding an in-view timeline");
    let mut history = History::default();
    history
        .commit(
            &mut doc,
            Transaction(vec![Operation::SetTimeline {
                id: screen,
                timeline: Some(Timeline::default()),
            }]),
        )
        .expect("over time is taken");
    assert!(history.undo(&mut doc).is_ok_and(|u| u.is_some()), "undone");
    assert_eq!(doc.get(screen).unwrap().timeline(), Some(&in_view));
}

/// A view range's progress follows CSS's block view timeline: a 100 px card in
/// a 400 px view enters over its own height, crosses over both, and is fully in
/// view between; a subject taller than its view takes CSS's min and max.
/// flip: `ViewRange::progress`'s `Contain` as `(height, view)` → fails at
/// "tall: contain starts".
#[test]
fn a_view_range_measures_as_css_does() {
    use mastik_core::motion::ViewRange;
    let at = |r: ViewRange, top: f64| r.progress(top, 100.0, 400.0);
    // Its top at the view's bottom, then fully in, then its bottom at the top.
    assert_eq!(at(ViewRange::Enter, 400.0), 0.0);
    assert_eq!(at(ViewRange::Enter, 350.0), 0.5);
    assert_eq!(at(ViewRange::Enter, 300.0), 1.0);
    assert_eq!(at(ViewRange::Cover, 150.0), 0.5);
    assert_eq!(at(ViewRange::Contain, 300.0), 0.0);
    assert_eq!(at(ViewRange::Contain, 0.0), 1.0);
    assert_eq!(at(ViewRange::Exit, 0.0), 0.0);
    assert_eq!(at(ViewRange::Exit, -50.0), 0.5);
    assert_eq!(at(ViewRange::Exit, -100.0), 1.0);
    // A subject taller than its view: contained while it covers the view,
    // entered once the view is full, exited from its top at the view's.
    let tall = |r: ViewRange, top: f64| r.progress(top, 600.0, 400.0);
    assert_eq!(tall(ViewRange::Contain, 0.0), 0.0, "tall: contain starts");
    assert_eq!(tall(ViewRange::Contain, -200.0), 1.0, "tall: contain ends");
    assert_eq!(tall(ViewRange::Enter, 0.0), 1.0, "tall: entered");
    assert_eq!(tall(ViewRange::Exit, -200.0), 0.0, "tall: exit starts");
    assert_eq!(tall(ViewRange::Exit, -600.0), 1.0, "tall: exit ends");
}

/// A file holding a track the door would refuse loads, without that track.
///
/// flip: `NodeDto::into_node` keeping every track → fails at "the bad track is
/// dropped".
#[test]
fn a_track_the_door_would_refuse_is_dropped_on_load() {
    let (mut doc, mut ids, _, card) = screen();
    let good = track(&mut ids, Property::X, &[(0, 0.0), (100, 5.0)]);
    doc.apply(&set(card, vec![good.clone()])).expect("taken");
    let text = String::from_utf8(io::save(&doc).unwrap()).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let bad = serde_json::json!({
        "id": "7e:999",
        "property": "Opacity",
        "keys": [{ "ms": 0, "value": { "Number": 3.0 } }]
    });
    let wire = card.to_wire();
    let node = json["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["id"] == wire.as_str())
        .unwrap();
    node["tracks"].as_array_mut().unwrap().push(bad);
    let loaded = io::load(json.to_string().as_bytes()).expect("loads");
    assert_eq!(
        loaded.get(card).unwrap().tracks(),
        [good],
        "the bad track is dropped"
    );
}

/// The door refuses a track no timeline could play, and undo puts back the old
/// list.
///
/// flip: `op_set_tracks` skipping `motion::check` → fails at "refused".
#[test]
fn the_door_checks_tracks_and_undo_restores_them() {
    let (mut doc, mut ids, _, card) = screen();
    let unsorted = track(&mut ids, Property::Y, &[(300, 0.0), (100, 1.0)]);
    assert!(
        matches!(
            doc.apply(&set(card, vec![unsorted])),
            Err(OpError::BadMotion(MotionError::KeyOrder))
        ),
        "refused"
    );
    let first = vec![track(
        &mut ids,
        Property::Rotation,
        &[(0, 0.0), (800, 720.0)],
    )];
    let second = vec![track(&mut ids, Property::ScaleX, &[(0, 1.0), (300, 1.2)])];
    let mut history = History::new();
    history.commit(&mut doc, set(card, first.clone())).unwrap();
    history.commit(&mut doc, set(card, second.clone())).unwrap();
    assert_eq!(doc.get(card).unwrap().tracks(), second);
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.get(card).unwrap().tracks(), first, "undo restores");
}

/// A timeline whose design time lies past its length is refused.
#[test]
fn the_door_checks_a_timeline() {
    let (mut doc, _, screen, _) = screen();
    let timeline = Timeline {
        length_ms: 500,
        design_ms: 600,
        ..Timeline::default()
    };
    assert!(matches!(
        doc.apply(&Transaction(vec![Operation::SetTimeline {
            id: screen,
            timeline: Some(timeline),
        }])),
        Err(OpError::BadMotion(MotionError::BadLength))
    ));
}

/// A main with a timeline and a keyed child, and an instance of it on the page.
struct Instance {
    doc: Document,
    ids: IdSource,
    main: NodeId,
    child: NodeId,
    instance: NodeId,
    copy: NodeId,
}

fn instance() -> Instance {
    let (mut doc, mut ids, main, child) = screen();
    let page = doc.pages()[0].id;
    let tracks = vec![track(&mut ids, Property::X, &[(0, 0.0), (500, 40.0)])];
    doc.apply(&Transaction(vec![
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline::default()),
        },
        Operation::SetTracks { id: child, tracks },
    ]))
    .expect("a main");
    let (tx, instance) =
        mastik_core::build::place_instance(&doc, &mut ids, main, page, None).expect("placed");
    doc.apply(&tx).expect("instance");
    let copy = mastik_core::build::subtree_nodes(&doc, &[instance])
        .into_iter()
        .find(|id| doc.get(*id).unwrap().name() == "Card")
        .unwrap();
    Instance {
        doc,
        ids,
        main,
        child,
        instance,
        copy,
    }
}

fn commit(f: &mut Instance, tx: Transaction) {
    let mut tx = tx;
    mastik_core::propagate::owed(&f.doc, &mut tx, &mut f.ids);
    f.doc.apply(&tx).expect("commits");
}

/// An instance holds its main's tracks but never its timeline, which it plays
/// through its link.
///
/// flip: `Node::make_copy_of` keeping the timeline → fails at "no timeline".
#[test]
fn an_instance_holds_its_mains_tracks_and_no_timeline() {
    let f = instance();
    assert_eq!(
        f.doc.get(f.copy).unwrap().tracks(),
        f.doc.get(f.child).unwrap().tracks(),
        "the main's tracks"
    );
    assert!(f.doc.get(f.main).unwrap().timeline().is_some());
    assert_eq!(
        f.doc.get(f.instance).unwrap().timeline(),
        None,
        "no timeline"
    );
}

/// A main's track edit reaches a copy still holding the main's track, and not a
/// copy that overrode it: a track is one field.
///
/// flip: `propagate::mode` answering `Skip` for `SetTracks` → fails at
/// "followed".
#[test]
fn a_copy_follows_its_mains_track_whole_until_it_overrides_it() {
    let mut f = instance();
    let (child, copy) = (f.child, f.copy);
    let main_track = f.doc.get(child).unwrap().tracks()[0].clone();
    let moved = main_track.map(|t| Track {
        keys: vec![
            t.keys[0],
            Key {
                ms: 700,
                ..t.keys[1]
            },
        ],
        ..t.clone()
    });
    commit(&mut f, set(child, vec![moved.clone()]));
    assert_eq!(
        f.doc.get(copy).unwrap().tracks(),
        std::slice::from_ref(&moved),
        "followed"
    );

    // The copy overrides the whole track; a later main edit leaves it alone.
    let own = moved.map(|t| Track {
        keys: vec![
            t.keys[0],
            Key {
                value: Value::Number(99.0),
                ..t.keys[1]
            },
        ],
        ..t.clone()
    });
    commit(&mut f, set(copy, vec![own.clone()]));
    let again = moved.map(|t| Track {
        keys: vec![
            t.keys[0],
            Key {
                ms: 900,
                ..t.keys[1]
            },
        ],
        ..t.clone()
    });
    commit(&mut f, set(child, vec![again]));
    assert_eq!(
        f.doc.get(copy).unwrap().tracks(),
        [own],
        "kept the override"
    );
}

/// A main's new track that would leave a copy's list one the door refuses stays
/// off that copy, which keeps what it had: a copy's own x beside the main's x
/// keyed again under a new id, and an instance travelling a path on its own
/// timeline beside the main's new rotation. The main's edit commits.
///
/// flip: `follow` merging tracks by `items` alone → the commit fails at
/// "commits".
#[test]
fn a_mains_new_track_the_copy_cannot_hold_stays_off_it() {
    let mut f = instance();
    let (main, child, copy, inst) = (f.main, f.child, f.copy, f.instance);
    let own = track(&mut f.ids, Property::X, &[(0, 5.0), (500, 99.0)]);
    f.doc.apply(&set(copy, vec![own.clone()])).unwrap();
    commit(&mut f, set(child, vec![]));
    assert_eq!(
        f.doc.get(copy).unwrap().tracks(),
        std::slice::from_ref(&own),
        "kept"
    );
    let again = track(&mut f.ids, Property::X, &[(0, 0.0), (300, 20.0)]);
    commit(&mut f, set(child, vec![again.clone()]));
    assert_eq!(f.doc.get(child).unwrap().tracks(), [again], "the main's");
    assert_eq!(f.doc.get(copy).unwrap().tracks(), [own], "the copy's own");

    let route = f.doc.get(main).unwrap().children()[0];
    let mut along = track(
        &mut f.ids,
        Property::Path {
            layer: route,
            turn: false,
        },
        &[(0, 0.0), (500, 1.0)],
    );
    along.value.by_parent = true;
    f.doc.apply(&set(inst, vec![along.clone()])).unwrap();
    let spin = track(&mut f.ids, Property::Rotation, &[(0, 0.0), (500, 90.0)]);
    commit(&mut f, set(main, vec![spin.clone()]));
    assert_eq!(f.doc.get(main).unwrap().tracks(), [spin], "the main spins");
    assert_eq!(
        f.doc.get(inst).unwrap().tracks(),
        [along],
        "the use travels"
    );
}

/// A main's track that an instance holds off beside its own screen track — a
/// rotation beside a path, one fill keyed on both timelines — is no override:
/// the instance shows none, its reset commits, and a push of another override
/// leaves the held-off track on the main.
///
/// flip: `root_tracks` comparing against the main's whole list → fails at "no
/// override"; `pushed_side` sending the copy's main side alone → fails at "the
/// main keeps its track".
#[test]
fn a_mains_track_an_instance_holds_off_is_no_override() {
    use mastik_core::push::{self, Kind};
    use mastik_core::reset;
    for fill in [false, true] {
        let mut f = instance();
        let (main, inst) = (f.main, f.instance);
        let (mut own, theirs) = if fill {
            let item = f.ids.mint_item();
            let mut pair = [Property::Fill(item); 2].map(|p| track(&mut f.ids, p, &[(0, 0.0)]));
            for t in &mut pair {
                t.value.keys[0].value = Value::Color(mastik_core::peniko::Color::BLACK);
            }
            let [a, b] = pair;
            (a, b)
        } else {
            let route = f.doc.get(main).unwrap().children()[0];
            let along = Property::Path {
                layer: route,
                turn: false,
            };
            (
                track(&mut f.ids, along, &[(0, 0.0), (500, 1.0)]),
                track(&mut f.ids, Property::Rotation, &[(0, 0.0), (500, 90.0)]),
            )
        };
        own.value.by_parent = true;
        f.doc.apply(&set(inst, vec![own.clone()])).unwrap();
        commit(&mut f, set(main, vec![theirs.clone()]));
        assert_eq!(f.doc.get(inst).unwrap().tracks(), [own.clone()], "held off");
        assert!(reset::overrides(&f.doc, inst).is_empty(), "no override");

        let fade = track(&mut f.ids, Property::Opacity, &[(0, 0.0), (500, 1.0)]);
        commit(&mut f, set(main, vec![theirs.clone(), fade.clone()]));
        let mut faded = fade.clone();
        faded.value.keys[1].ms = 800;
        f.doc
            .apply(&set(inst, vec![own.clone(), faded.clone()]))
            .unwrap();
        let mut reset_doc = f.doc.clone();
        let reset = reset::reset_fields(&reset_doc, &[inst]);
        reset_doc
            .apply(&Transaction(reset))
            .expect("the reset commits");
        assert_eq!(reset_doc.get(inst).unwrap().tracks(), [fade, own], "reset");
        let tx = Transaction(push::push(&f.doc, Kind::All, inst, &mut f.ids));
        commit(&mut f, tx);
        assert_eq!(
            f.doc.get(main).unwrap().tracks(),
            [theirs, faded],
            "the main keeps its track"
        );
    }
}

/// Duplicating a keyed screen carries its timeline and its layers' tracks.
///
/// flip: `remap_subtree` writing no tracks → fails at "tracks carried".
#[test]
fn a_duplicate_carries_the_timeline_and_tracks() {
    let (mut doc, mut ids, screen, card) = screen();
    let tracks = vec![track(&mut ids, Property::Y, &[(0, 20.0), (300, 0.0)])];
    doc.apply(&Transaction(vec![
        Operation::SetTracks {
            id: card,
            tracks: tracks.clone(),
        },
        Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline::default()),
        },
    ]))
    .unwrap();
    let template = doc.capture_subtree(screen).expect("captured");
    let (nodes, _) = mastik_core::document::remap_subtree(&template, &mut ids).expect("copied");
    let copy_card = nodes.iter().find(|n| n.name() == "Card").unwrap();
    let copy_screen = nodes.iter().find(|n| n.name() == "Screen").unwrap();
    assert_eq!(copy_card.tracks(), tracks, "tracks carried");
    assert_eq!(copy_screen.timeline(), Some(&Timeline::default()));
}

/// A copy of a screen whose timeline follows one of its scrolling frames
/// follows the copy of that frame.
///
/// flip: `remap_subtree` copying the timeline raw → fails at "the copy's own
/// scroller".
#[test]
fn a_copys_scroll_drive_names_the_copys_frame() {
    use mastik_core::motion::Drive;
    let (mut doc, mut ids, screen, card) = screen();
    let drive = |frame| Drive::Scroll {
        frame: Some(frame),
        from: 0.0,
        to: 600.0,
    };
    doc.apply(&Transaction(vec![Operation::SetTimeline {
        id: screen,
        timeline: Some(Timeline {
            drive: drive(card),
            ..Timeline::default()
        }),
    }]))
    .unwrap();
    let template = doc.capture_subtree(screen).expect("captured");
    let (nodes, _) = mastik_core::document::remap_subtree(&template, &mut ids).expect("copied");
    let copy_card = nodes.iter().find(|n| n.name() == "Card").unwrap().id();
    let copy_screen = nodes.iter().find(|n| n.name() == "Screen").unwrap();
    assert_eq!(
        copy_screen.timeline().unwrap().drive,
        drive(copy_card),
        "the copy's own scroller"
    );
}

/// An instance's clock: the door refuses a speed out of range and no passes,
/// takes *Hold*, plays a timeline with every unset field the timeline's own,
/// and round-trips through the file.
///
/// flip: `InstanceClock::over` ignoring `repeat` → fails at "the clock's repeat".
#[test]
fn an_instance_clock_plays_over_its_mains_timeline() {
    use mastik_core::motion::{Direction, InstanceClock, Start};
    let mut f = instance();
    let bad = |clock| {
        let mut doc = f.doc.clone();
        doc.apply(&Transaction(vec![Operation::SetClock {
            id: f.instance,
            clock,
        }]))
    };
    for clock in [
        InstanceClock {
            speed: Some(0.0),
            ..InstanceClock::default()
        },
        InstanceClock {
            repeat: Some(Repeat::Times(0)),
            ..InstanceClock::default()
        },
    ] {
        assert!(
            matches!(bad(clock), Err(OpError::BadMotion(_))),
            "{clock:?}"
        );
    }
    let clock = InstanceClock {
        delay_ms: Some(-400),
        repeat: Some(Repeat::Hold),
        speed: Some(2.0),
        ..InstanceClock::default()
    };
    let id = f.instance;
    commit(&mut f, Transaction(vec![Operation::SetClock { id, clock }]));
    let timeline = Timeline {
        direction: Direction::Alternate,
        start: Start::WithTransition,
        ..Timeline::default()
    };
    let played = clock.over(&timeline);
    assert_eq!(played.repeat, Repeat::Hold, "the clock's repeat");
    assert_eq!(played.delay_ms, -400);
    assert_eq!(played.speed, 2.0);
    assert_eq!(played.direction, Direction::Alternate, "the timeline's own");
    assert_eq!(clock.start_over(&timeline), Start::WithTransition);
    let back = round_trip(&f.doc);
    assert_eq!(back.get(f.instance).unwrap().clock(), &clock, "round trip");
}

/// A nested instance's clock reaches its copies setting by setting: a copy that
/// set its own repeat keeps it while it still follows the main's delay.
///
/// flip: `follow` writing the main's whole clock rather than its `fields` →
/// fails at "the delay followed, the repeat kept".
#[test]
fn a_nested_instances_clock_follows_setting_by_setting() {
    use mastik_core::motion::InstanceClock;
    let mut f = instance();
    let page = f.doc.pages()[0].id;
    // An outer main holding the instance, and an instance of that.
    let outer = f.ids.mint();
    let inner = f.instance;
    commit(
        &mut f,
        Transaction(vec![
            frame(outer, page, 0, "Outer"),
            Operation::Reparent {
                id: inner,
                new_parent: outer,
                index: 0,
            },
            Operation::SetComponent {
                id: outer,
                component: true,
            },
        ]),
    );
    let (tx, outer_copy) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, outer, page, None).expect("placed");
    f.doc.apply(&tx).expect("instance");
    let inner_copy = f.doc.get(outer_copy).unwrap().children()[0];
    let clock = |delay, repeat| InstanceClock {
        delay_ms: delay,
        repeat,
        ..InstanceClock::default()
    };
    commit(
        &mut f,
        Transaction(vec![Operation::SetClock {
            id: inner_copy,
            clock: clock(None, Some(Repeat::Forever)),
        }]),
    );
    commit(
        &mut f,
        Transaction(vec![Operation::SetClock {
            id: inner,
            clock: clock(Some(200), None),
        }]),
    );
    assert_eq!(
        f.doc.get(inner_copy).unwrap().clock(),
        &clock(Some(200), Some(Repeat::Forever)),
        "the delay followed, the repeat kept"
    );
}

/// A reopened file's track ids are reserved: a session on the same actor never
/// re-mints one.
///
/// flip: `Node::keyed_lists` without `tracks` → fails at "past the track".
#[test]
fn a_loaded_track_id_is_never_minted_again() {
    let (mut doc, mut ids, _, card) = screen();
    let tracks = vec![track(&mut ids, Property::X, &[(0, 0.0), (400, 10.0)])];
    let last = tracks[0].id;
    doc.apply(&set(card, tracks)).expect("taken");
    assert_eq!(
        ids.next_seq(),
        last.0.seq + 1,
        "fixture: the track is the last id minted"
    );
    let loaded = round_trip(&doc);

    let mut fresh = IdSource::new(0x7E);
    mastik_core::document::reserve_existing_ids(&loaded, &mut fresh);
    assert!(fresh.next_seq() > last.0.seq, "past the track");
}
