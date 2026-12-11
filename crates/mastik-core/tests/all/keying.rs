//! Which timeline a layer belongs to, what may be keyed, and the commit pass that
//! keeps a keyed absolute field's track with the design (`keying`).

use mastik_core::keying::{self, Refusal};
use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, Property, Timeline, Track, Value};
use mastik_core::node::Fill;
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, IdSource, ItemId, Keyed, NodeId, NodeKind, Operation, Transaction, VarId,
};

const RED: Color = Color::from_rgb8(0xe0, 0x20, 0x20);
const BLUE: Color = Color::from_rgb8(0x20, 0x40, 0xe0);
const GREEN: Color = Color::from_rgb8(0x40, 0xa0, 0x60);

fn node(id: NodeId, parent: NodeId, kind: NodeKind, name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(Affine::IDENTITY),
        name: Some(name.into()),
    }
}

fn frame_kind() -> NodeKind {
    NodeKind::Artboard {
        size: Size::new(100.0, 100.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

fn rect_kind() -> NodeKind {
    NodeKind::Rect {
        size: Size::new(10.0, 10.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

struct Fixture {
    doc: Document,
    ids: IdSource,
    page: NodeId,
    screen: NodeId,
    card: NodeId,
}

/// A page holding a screen with a card in it.
fn fixture() -> Fixture {
    let mut ids = IdSource::new(0x6B);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (screen, card) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        node(screen, page, frame_kind(), "Screen"),
        node(card, screen, rect_kind(), "Card"),
    ]))
    .expect("seed");
    Fixture {
        doc,
        ids,
        page,
        screen,
        card,
    }
}

fn numbers(ids: &mut IdSource, property: Property, keys: &[(u32, f64)]) -> Keyed<Track> {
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

fn solid(item: ItemId, c: Color) -> Keyed<Fill> {
    Keyed::new(
        item,
        Fill {
            brush: Brush::Solid(c).into(),
            visible: true,
        },
    )
}

/// The commit door's passes over `tx`, then applied.
fn commit(doc: &mut Document, ids: &mut IdSource, tx: Transaction) {
    let mut tx = tx;
    mastik_core::propagate::owed(doc, &mut tx, ids);
    doc.apply(&tx).expect("commits");
}

/// A screen owns the timeline of what is in it; a loose layer on the page has
/// none.
///
/// flip: `is_owner` answering only for mains → fails at "the card plays the
/// screen's".
#[test]
fn a_layer_belongs_to_its_top_level_frame() {
    let mut f = fixture();
    let loose = f.ids.mint();
    f.doc
        .apply(&Transaction(vec![node(
            loose,
            f.page,
            rect_kind(),
            "Loose",
        )]))
        .unwrap();
    assert_eq!(
        keying::owner(&f.doc, f.card),
        Some(f.screen),
        "the card plays the screen's"
    );
    assert_eq!(keying::owner(&f.doc, f.screen), Some(f.screen));
    assert_eq!(
        keying::keyable(&f.doc, loose, Property::X),
        Err(Refusal::NoOwner),
        "a loose layer has no timeline"
    );
}

/// An instance root is keyed from the timeline around it; what is inside it is
/// its main's, keyed on the instance's view of that timeline as an override.
///
/// flip: `owner` walking on through an instance → fails at "the inside is not
/// the screen's".
#[test]
fn an_instance_root_is_keyed_from_around_and_its_inside_on_its_main() {
    let mut f = fixture();
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Loader"),
            node(dot, main, rect_kind(), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
        ]))
        .unwrap();
    assert_eq!(
        keying::owner(&f.doc, dot),
        Some(main),
        "a main owns its own"
    );
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let inner = f.doc.get(use_).unwrap().children()[0];
    assert_eq!(
        keying::owner(&f.doc, use_),
        Some(f.screen),
        "the root plays around"
    );
    assert!(keying::by_parent(&f.doc, use_));
    assert!(!keying::by_parent_in(&f.doc, use_, use_));
    assert_eq!(
        keying::owner(&f.doc, inner),
        None,
        "the inside is not the screen's"
    );
    assert_eq!(
        keying::keyable(&f.doc, inner, Property::Opacity),
        Ok(use_),
        "the inside keys on the instance's view of its main's timeline"
    );
    assert!(keying::is_scope(&f.doc, use_));
    f.doc
        .apply(&Transaction(vec![Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                length_ms: 2400,
                ..Timeline::default()
            }),
        }]))
        .unwrap();
    assert_eq!(
        keying::timeline_of(&f.doc, use_).length_ms,
        2400,
        "an instance plays its main's settings"
    );
}

/// A mask, a gradient fill and a fill that is gone are refused with their reason.
///
/// flip: `keyable` skipping the brush match → fails at "a gradient is not keyed".
#[test]
fn masks_and_gradients_are_not_keyable() {
    let mut f = fixture();
    let (solid_id, grad_id) = (f.ids.mint_item(), f.ids.mint_item());
    let gradient = Keyed::new(
        grad_id,
        Fill {
            brush: Brush::Gradient(
                mastik_core::peniko::Gradient::new_linear((0.0, 0.0), (10.0, 0.0)).into(),
            )
            .into(),
            visible: true,
        },
    );
    f.doc
        .apply(&Transaction(vec![Operation::SetFills {
            id: f.card,
            fills: vec![solid(solid_id, RED), gradient],
        }]))
        .unwrap();
    assert_eq!(
        keying::keyable(&f.doc, f.card, Property::Fill(solid_id)),
        Ok(f.screen)
    );
    assert_eq!(
        keying::keyable(&f.doc, f.card, Property::Fill(grad_id)),
        Err(Refusal::NotSolid),
        "a gradient is not keyed"
    );
    assert_eq!(
        keying::keyable(&f.doc, f.card, Property::Fill(f.ids.mint_item())),
        Err(Refusal::NoFill)
    );
    f.doc
        .apply(&Transaction(vec![Operation::SetMask {
            id: f.card,
            mask: true,
        }]))
        .unwrap();
    assert_eq!(
        keying::keyable(&f.doc, f.card, Property::X),
        Err(Refusal::Mask)
    );
}

/// A gradient's stop colours are keyed by place, refused on a solid fill and
/// past the last stop, and a stop's track at the design time is the colour the
/// stop stores.
///
/// flip: `value_ops` leaving a stop colour unwritten → fails at "the stop holds
/// the key".
#[test]
fn a_gradients_stop_colours_are_keyable() {
    use mastik_core::peniko::color::{DynamicColor, Srgb};
    let mut f = fixture();
    let (solid_id, grad_id) = (f.ids.mint_item(), f.ids.mint_item());
    let ramp = mastik_core::peniko::Gradient::new_linear((0.0, 0.0), (10.0, 0.0))
        .with_stops([RED, BLUE].as_slice());
    let gradient = Keyed::new(
        grad_id,
        Fill {
            brush: Brush::Gradient(ramp.into()).into(),
            visible: true,
        },
    );
    f.doc
        .apply(&Transaction(vec![Operation::SetFills {
            id: f.card,
            fills: vec![solid(solid_id, RED), gradient],
        }]))
        .unwrap();
    let card = f.card;
    let ok = |doc: &Document, p| keying::keyable(doc, card, p).map(|_| ());
    let stop = |stop| Property::StopColor {
        fill: grad_id,
        stop,
    };
    assert_eq!(ok(&f.doc, stop(1)), Ok(()));
    assert_eq!(ok(&f.doc, stop(2)), Err(Refusal::NoStop));
    assert_eq!(
        ok(
            &f.doc,
            Property::StopColor {
                fill: solid_id,
                stop: 0
            }
        ),
        Err(Refusal::NoGradient)
    );
    let track = Keyed::new(
        f.ids.mint_item(),
        Track {
            property: stop(1),
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Color(GREEN),
                    ease: Ease::default(),
                },
                Key {
                    ms: 500,
                    value: Value::Color(BLUE),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let ops = keying::settle_node(&f.doc, &res, card, vec![track], 0, false);
    f.doc.apply(&Transaction(ops)).unwrap();
    let fills = &f.doc.get(card).unwrap().paint().fills;
    let mastik_core::variable::BrushSource::Literal(Brush::Gradient(g)) = &fills[1].brush else {
        panic!("still a gradient");
    };
    assert_eq!(
        g.gradient.stops[1].color,
        DynamicColor::from_alpha_color(GREEN),
        "the stop holds the key"
    );
    assert_eq!(
        g.gradient.stops[0].color.to_alpha_color::<Srgb>(),
        RED,
        "the other stop is left alone"
    );
}

/// Changing a keyed opacity outside the timeline shifts its track by the change.
///
/// flip: `propagate::owed` skipping `keying::settle` → fails at "clamped at 0".
#[test]
fn an_opacity_edit_shifts_its_track() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::Opacity, &[(0, 0.2), (500, 1.0)]);
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![t],
        }]))
        .unwrap();
    commit(
        &mut f.doc,
        &mut f.ids,
        Transaction(vec![Operation::SetOpacity {
            id: f.card,
            opacity: 0.5,
        }]),
    );
    let keys: Vec<f64> = f.doc.get(f.card).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| k.value.number().unwrap())
        .collect();
    assert_eq!(keys.len(), 2);
    assert!((keys[0] - 0.0).abs() < 1e-6, "clamped at 0: {keys:?}");
    assert!((keys[1] - 0.5).abs() < 1e-6, "the track moved: {keys:?}");
}

/// A keyed fill colour edited becomes the track's key at the design time, and an
/// edit that writes the tracks itself is left as stated.
///
/// flip: `settle` writing the key at 0 rather than the design time → fails at
/// "the design-time key took the colour".
#[test]
fn a_fill_edit_sets_the_design_time_key() {
    let mut f = fixture();
    let item = f.ids.mint_item();
    let track = Keyed::new(
        f.ids.mint_item(),
        Track {
            property: Property::Fill(item),
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Color(RED),
                    ease: Ease::default(),
                },
                Key {
                    ms: 500,
                    value: Value::Color(BLUE),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    f.doc
        .apply(&Transaction(vec![
            Operation::SetFills {
                id: f.card,
                fills: vec![solid(item, BLUE)],
            },
            Operation::SetTracks {
                id: f.card,
                tracks: vec![track.clone()],
            },
            Operation::SetTimeline {
                id: f.screen,
                timeline: Some(Timeline {
                    design_ms: 500,
                    ..Timeline::default()
                }),
            },
        ]))
        .unwrap();
    commit(
        &mut f.doc,
        &mut f.ids,
        Transaction(vec![Operation::SetFills {
            id: f.card,
            fills: vec![solid(item, GREEN)],
        }]),
    );
    let keys = &f.doc.get(f.card).unwrap().tracks()[0].keys;
    assert_eq!(keys[0].value, Value::Color(RED));
    assert_eq!(
        keys[1].value,
        Value::Color(GREEN),
        "the design-time key took the colour"
    );
    // Stated together, the edit is the editor's: nothing is added.
    let tx = Transaction(vec![
        Operation::SetFills {
            id: f.card,
            fills: vec![solid(item, RED)],
        },
        Operation::SetTracks {
            id: f.card,
            tracks: vec![track],
        },
    ]);
    assert!(keying::settle(&f.doc, &tx).is_empty());
}

/// An instance root's main-side colour track is keyed at its main's design
/// time when the instance's fill is edited, not the screen's around it.
///
/// flip: `settle` taking the design time of `scope_of` for every track → fails
/// at "the main's design time took the colour".
#[test]
fn an_instance_roots_main_side_settles_at_its_mains_design_time() {
    let mut f = fixture();
    let (main, item) = (f.ids.mint(), f.ids.mint_item());
    let fade = Keyed::new(
        f.ids.mint_item(),
        Track {
            property: Property::Fill(item),
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Color(RED),
                    ease: Ease::default(),
                },
                Key {
                    ms: 600,
                    value: Value::Color(BLUE),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Card"),
            Operation::SetFills {
                id: main,
                fills: vec![solid(item, BLUE)],
            },
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTracks {
                id: main,
                tracks: vec![fade],
            },
            Operation::SetTimeline {
                id: main,
                timeline: Some(Timeline {
                    design_ms: 600,
                    ..Timeline::default()
                }),
            },
        ]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    commit(
        &mut f.doc,
        &mut f.ids,
        Transaction(vec![Operation::SetFills {
            id: use_,
            fills: vec![solid(item, GREEN)],
        }]),
    );
    let keys = &f.doc.get(use_).unwrap().tracks()[0].keys;
    assert_eq!(
        keys.iter().map(|k| (k.ms, k.value)).collect::<Vec<_>>(),
        vec![(0, Value::Color(RED)), (600, Value::Color(GREEN))],
        "the main's design time took the colour"
    );
}

/// Detaching an instance writes its main's tracks onto the timeline around it,
/// each key retimed by the clock's delay and speed, and says it dropped the
/// clock's repeat.
///
/// flip: `detach_tracks` keeping the keys' times → fails at "retimed".
#[test]
fn detaching_writes_the_mains_tracks_on_retimed_by_its_clock() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let mut f = fixture();
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    let track = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Loader"),
            node(dot, main, rect_kind(), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTracks {
                id: dot,
                tracks: vec![track],
            },
        ]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.doc
        .apply(&Transaction(vec![Operation::SetClock {
            id: use_,
            clock: InstanceClock {
                delay_ms: Some(200),
                speed: Some(2.0),
                repeat: Some(Repeat::Forever),
                ..InstanceClock::default()
            },
        }]))
        .unwrap();
    let inner = f.doc.get(use_).unwrap().children()[0];
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let (_, dropped) = keying::detach_tracks(&f.doc, &res, use_);
    assert_eq!(dropped, vec!["its repeat".to_string()]);
    let tx = mastik_core::component::detach(&f.doc, &res, use_).unwrap();
    f.doc.apply(&tx).unwrap();
    let times: Vec<u32> = f.doc.get(inner).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| k.ms)
        .collect();
    assert_eq!(times, vec![200, 450], "retimed");
    assert_eq!(
        keying::owner(&f.doc, inner),
        Some(f.screen),
        "the screen's now"
    );
    assert_eq!(
        *f.doc.get(use_).unwrap().clock(),
        InstanceClock::default(),
        "the clock goes with the instance"
    );
}

/// A detached instance's layers are settled at the design time of the timeline
/// they land on: a position track re-zeroed there with the design moved by it,
/// an opacity track's value there written onto the field.
///
/// flip: `detach_tracks` writing the tracks without `settle_node` → fails at
/// "the design moved to the key".
#[test]
fn a_detached_design_is_settled_at_the_new_design_time() {
    let mut f = fixture();
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    let x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    let fade = numbers(&mut f.ids, Property::Opacity, &[(0, 0.2), (500, 1.0)]);
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Loader"),
            node(dot, main, rect_kind(), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetOpacity {
                id: dot,
                opacity: 0.2,
            },
            Operation::SetTracks {
                id: dot,
                tracks: vec![x, fade],
            },
            Operation::SetTimeline {
                id: f.screen,
                timeline: Some(Timeline {
                    length_ms: 1000,
                    design_ms: 500,
                    ..Timeline::default()
                }),
            },
        ]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let inner = f.doc.get(use_).unwrap().children()[0];
    let before = f.doc.get(inner).unwrap().transform().translation();
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let tx = mastik_core::component::detach(&f.doc, &res, use_).unwrap();
    f.doc.apply(&tx).unwrap();
    let n = f.doc.get(inner).unwrap();
    assert!(
        (n.transform().translation().x - before.x - 40.0).abs() < 1e-6,
        "the design moved to the key"
    );
    let x = n
        .tracks()
        .iter()
        .find(|t| t.property == Property::X)
        .unwrap();
    assert_eq!(
        x.keys.iter().map(|k| k.value).collect::<Vec<_>>(),
        vec![Value::Number(-40.0), Value::Number(0.0)],
        "re-zeroed at the design time"
    );
    assert!((n.opacity() - 1.0).abs() < 1e-6, "the opacity there");
}

/// A detach that lands a scale off 1 at the new design time cannot refuse, so
/// it says so among what it could not carry; an x track does not.
///
/// flip: `detach_tracks` without its `design_breaks` check → fails at "the
/// scale is said".
#[test]
fn a_detach_says_a_scale_no_design_holds_at_the_new_design_time() {
    let mut f = fixture();
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    let grow = numbers(&mut f.ids, Property::ScaleX, &[(0, 0.8), (600, 1.0)]);
    let x = numbers(&mut f.ids, Property::X, &[(0, -12.0), (600, 0.0)]);
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Badge"),
            node(dot, main, rect_kind(), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTimeline {
                id: main,
                timeline: Some(Timeline {
                    length_ms: 600,
                    design_ms: 600,
                    ..Timeline::default()
                }),
            },
            Operation::SetTracks {
                id: dot,
                tracks: vec![grow, x],
            },
        ]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let (_, dropped) = mastik_core::keying::detach_tracks(&f.doc, &res, use_);
    let said: Vec<&String> = dropped
        .iter()
        .filter(|d| d.contains("at the design time"))
        .collect();
    assert_eq!(said.len(), 1, "the scale is said: {dropped:?}");
    assert!(said[0].starts_with("Dot's"), "{dropped:?}");
}

/// A main `name` on the page holding a dot whose X is keyed at `keys`, and an
/// instance of it on the screen with `clock`: the main, the instance and the
/// instance's dot.
fn keyed_use(
    f: &mut Fixture,
    name: &str,
    keys: &[(u32, f64)],
    clock: mastik_core::motion::InstanceClock,
) -> (NodeId, NodeId, NodeId) {
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    let x = numbers(&mut f.ids, Property::X, keys);
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), name),
            node(dot, main, rect_kind(), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTracks {
                id: dot,
                tracks: vec![x],
            },
        ]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    f.doc
        .apply(&Transaction(vec![Operation::SetClock { id: use_, clock }]))
        .unwrap();
    let inner = f.doc.get(use_).unwrap().children()[0];
    (main, use_, inner)
}

/// The key times of `id`'s first track.
fn key_times(doc: &Document, id: NodeId) -> Vec<u32> {
    doc.get(id).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| k.ms)
        .collect()
}

/// A main whose timeline follows the view or a scroll never read the
/// instance's clock: detaching keeps the keys' times, names the drive it loses,
/// and names no repeat the clock never played.
///
/// flip: `detach_tracks` reading the clock whatever the main's drive → fails at
/// the drop list, which names the repeat too.
#[test]
fn detaching_a_use_of_a_scrolled_main_names_the_drive() {
    use mastik_core::motion::{Drive, InstanceClock, Repeat, ViewRange};
    let mut f = fixture();
    let clock = InstanceClock {
        delay_ms: Some(200),
        speed: Some(2.0),
        repeat: Some(Repeat::Forever),
        ..InstanceClock::default()
    };
    let (main, use_, inner) = keyed_use(&mut f, "Card", &[(0, 0.0), (500, 40.0)], clock);
    for (drive, word) in [
        (Drive::View(ViewRange::Enter), "playing in view"),
        (
            Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 600.0,
            },
            "following the scroll",
        ),
    ] {
        let mut doc = f.doc.clone();
        doc.apply(&Transaction(vec![Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                drive,
                ..Timeline::default()
            }),
        }]))
        .unwrap();
        let res = mastik_core::Resolved::rebuild(&doc);
        let d = mastik_core::component::detach_reported(&doc, &res, use_).unwrap();
        assert_eq!(d.dropped, vec![word.to_string()], "{drive:?}");
        doc.apply(&d.tx).unwrap();
        assert_eq!(
            key_times(&doc, inner),
            vec![0, 500],
            "the keys keep their times"
        );
    }
}

/// What the retime changes beyond carrying is named: keys its speed puts on one
/// millisecond, merged, and keys it stretches past the end of the timeline
/// around, which never play.
///
/// flip: `detach_tracks` merging keys without a word → fails at "merged".
#[test]
fn detaching_names_merged_keys_and_keys_past_the_end() {
    use mastik_core::motion::InstanceClock;
    let mut f = fixture();
    let fast = InstanceClock {
        speed: Some(10.0),
        ..InstanceClock::default()
    };
    let (_, use_, _) = keyed_use(&mut f, "Blink", &[(0, 0.0), (4, 10.0), (500, 40.0)], fast);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let (_, dropped) = keying::detach_tracks(&f.doc, &res, use_);
    assert_eq!(
        dropped,
        vec!["keys its speed put at one time".to_string()],
        "merged"
    );

    let slow = InstanceClock {
        speed: Some(0.5),
        ..InstanceClock::default()
    };
    let (_, use_, _) = keyed_use(&mut f, "Drift", &[(0, 0.0), (800, 40.0)], slow);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let (_, dropped) = keying::detach_tracks(&f.doc, &res, use_);
    assert_eq!(
        dropped,
        vec!["what runs past the end of “Screen”'s timeline".to_string()],
        "past the end"
    );
}

/// Detaching an instance whose clock starts otherwise than the timeline around
/// and shows the design outside its keys names both; one that shows its keys
/// before and after, starting as the timeline around does, names neither.
///
/// flip: `detach_tracks` without its start check → fails at "its start";
/// without its `ends` check → fails at "before and after".
#[test]
fn detaching_names_a_start_and_ends_the_timeline_around_plays_otherwise() {
    use mastik_core::motion::{Ends, InstanceClock, Start};
    let mut f = fixture();
    let own = InstanceClock {
        start: Some(Start::WithTransition),
        ends: Some(Ends::Design),
        ..InstanceClock::default()
    };
    let (_, use_, _) = keyed_use(&mut f, "Card", &[(0, 0.0), (500, 40.0)], own);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let (_, dropped) = keying::detach_tracks(&f.doc, &res, use_);
    assert!(
        dropped.contains(&"its start".to_string()),
        "its start: {dropped:?}"
    );
    assert!(
        dropped.contains(&"what it shows before and after".to_string()),
        "before and after: {dropped:?}"
    );

    let plain = InstanceClock {
        ends: Some(Ends::Both),
        ..InstanceClock::default()
    };
    let (_, use_, _) = keyed_use(&mut f, "Tile", &[(0, 0.0), (500, 40.0)], plain);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let (_, dropped) = keying::detach_tracks(&f.doc, &res, use_);
    assert!(dropped.is_empty(), "nothing to name: {dropped:?}");
}

/// The root's branches: its own `by_parent` track stays at its times as a plain
/// track, its main's track of the same property goes and is named, a nested
/// instance's main side keeps its times, and a negative delay and a direction
/// are named.
///
/// flip: `detach_tracks` keeping `by_parent` on the root's own side → fails at
/// "a plain track now".
#[test]
fn detaching_carries_the_roots_own_side_and_a_nested_main_side() {
    use mastik_core::motion::{Direction, InstanceClock};
    let mut f = fixture();
    let (spinner, spin_use, _) = keyed_use(
        &mut f,
        "Spinner",
        &[(0, 0.0), (300, 10.0)],
        InstanceClock::default(),
    );
    // The spinner's root keys its own X, so a use of it carries a main side.
    let spin_x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (300, 5.0)]);
    let card = f.ids.mint();
    let card_x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (400, 20.0)]);
    let card_fade = numbers(&mut f.ids, Property::Opacity, &[(0, 0.5), (400, 1.0)]);
    f.doc
        .apply(&Transaction(vec![
            Operation::DeleteNode { id: spin_use },
            Operation::SetTracks {
                id: spinner,
                tracks: vec![spin_x.clone()],
            },
            node(card, f.page, frame_kind(), "Card"),
            Operation::SetComponent {
                id: card,
                component: true,
            },
            Operation::SetTracks {
                id: card,
                tracks: vec![card_x, card_fade],
            },
        ]))
        .unwrap();
    let (tx, nested) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, spinner, card, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, card, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let mut own = numbers(&mut f.ids, Property::X, &[(100, 0.0), (600, 30.0)]);
    own.value.by_parent = true;
    let mut tracks = f.doc.get(use_).unwrap().tracks().to_vec();
    tracks.push(own.clone());
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTracks { id: use_, tracks },
            Operation::SetClock {
                id: use_,
                clock: InstanceClock {
                    delay_ms: Some(-100),
                    speed: Some(2.0),
                    direction: Some(Direction::Reverse),
                    ..InstanceClock::default()
                },
            },
        ]))
        .unwrap();
    let inner = f
        .doc
        .get(use_)
        .unwrap()
        .children()
        .iter()
        .copied()
        .find(|c| f.doc.get(*c).unwrap().link() == Some(nested))
        .unwrap();
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let d = mastik_core::component::detach_reported(&f.doc, &res, use_).unwrap();
    assert_eq!(
        d.dropped,
        vec![
            "its negative delay".to_string(),
            "Card's x from its main".to_string(),
            "its direction".to_string(),
        ]
    );
    f.doc.apply(&d.tx).unwrap();
    let root = f.doc.get(use_).unwrap().tracks();
    let xs: Vec<_> = root.iter().filter(|t| t.property == Property::X).collect();
    assert_eq!(xs.len(), 1, "the main's x went");
    assert!(!xs[0].by_parent, "a plain track now");
    assert_eq!(
        xs[0].keys.iter().map(|k| k.ms).collect::<Vec<_>>(),
        vec![100, 600],
        "at its own times"
    );
    assert!(
        !f.doc.get(inner).unwrap().tracks()[0].by_parent,
        "the nested root's main side"
    );
    assert_eq!(key_times(&f.doc, inner), vec![0, 300], "kept as it was");
}

/// The `detach_instance` verb says what of the motion it could not carry, as
/// the app's *Detach instance* does.
///
/// flip: the verb answering `Done::ops` without `Detached::said` → fails at
/// "names the repeat".
#[test]
fn the_detach_verb_says_what_it_dropped() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let mut f = fixture();
    let clock = InstanceClock {
        repeat: Some(Repeat::Forever),
        ..InstanceClock::default()
    };
    let (_, use_, _) = keyed_use(&mut f, "Card", &[(0, 0.0), (500, 40.0)], clock);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let done = mastik_core::verbs::call(
        &mut mastik_core::verbs::Ctx {
            doc: &f.doc,
            res: &res,
            ids: &mut f.ids,
            images: None,
            contrast: None,
        },
        "detach_instance",
        &serde_json::json!({ "nodes": [use_.to_wire()] }),
    )
    .expect("detaches");
    assert_eq!(
        done.said.as_deref(),
        Some("Its motion plays without its repeat"),
        "names the repeat"
    );
}

/// Deleting or ungrouping a main detaches its instances as *Detach instance*
/// does: the main's keys retimed by the clock, the root's own `by_parent` track
/// made plain, the clock cleared.
///
/// flip: `propagate::owed` without `keying::stranded` → fails at "delete: a
/// plain track now".
#[test]
fn deleting_a_main_writes_its_motion_onto_its_instances() {
    use mastik_core::motion::InstanceClock;
    let mut f = fixture();
    let clock = InstanceClock {
        delay_ms: Some(200),
        speed: Some(2.0),
        ..InstanceClock::default()
    };
    let (main, use_, inner) = keyed_use(&mut f, "Card", &[(0, 0.0), (500, 40.0)], clock);
    let mut own = numbers(&mut f.ids, Property::Y, &[(100, 0.0), (600, 30.0)]);
    own.value.by_parent = true;
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: use_,
            tracks: vec![own],
        }]))
        .unwrap();
    let dot = f.doc.get(main).unwrap().children()[0];
    let delete = {
        let mut ops = vec![Operation::DeleteNode { id: main }];
        ops.extend(mastik_core::component::relink_for_delete(&f.doc, &[main]));
        ops
    };
    let ungroup = vec![
        Operation::Reparent {
            id: dot,
            new_parent: f.page,
            index: 0,
        },
        Operation::DeleteNode { id: main },
    ];
    for (how, ops) in [("delete", delete), ("ungroup", ungroup)] {
        let mut doc = f.doc.clone();
        commit(&mut doc, &mut f.ids, Transaction(ops));
        let root = doc.get(use_).unwrap();
        assert_eq!(root.link(), None, "{how}: detached");
        assert!(!root.tracks()[0].by_parent, "{how}: a plain track now");
        assert_eq!(*root.clock(), InstanceClock::default(), "{how}: no clock");
        assert_eq!(key_times(&doc, inner), vec![200, 450], "{how}: retimed");
    }
}

/// Deleting or ungrouping a main says what of its motion its instances could
/// not take: the `delete_node` verb's answer, and `stranded_dropped` for an
/// ungroup, whose cut only the commit's link pass writes.
///
/// flip: `stranded` answering no phrases → fails at "the delete names the
/// repeat"; `stranded_dropped` without `settle_links` → fails at "the ungroup
/// names the repeat".
#[test]
fn deleting_a_main_says_what_its_instances_lost() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let mut f = fixture();
    let clock = InstanceClock {
        repeat: Some(Repeat::Forever),
        ..InstanceClock::default()
    };
    let (main, _, _) = keyed_use(&mut f, "Card", &[(0, 0.0), (500, 40.0)], clock);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let done = mastik_core::verbs::call(
        &mut mastik_core::verbs::Ctx {
            doc: &f.doc,
            res: &res,
            ids: &mut f.ids,
            images: None,
            contrast: None,
        },
        "delete_node",
        &serde_json::json!({ "nodes": [main.to_wire()] }),
    )
    .expect("deletes");
    assert_eq!(
        done.said.as_deref(),
        Some("Its motion plays without its repeat"),
        "the delete names the repeat"
    );
    let dot = f.doc.get(main).unwrap().children()[0];
    let ungroup = Transaction(vec![
        Operation::Reparent {
            id: dot,
            new_parent: f.page,
            index: 0,
        },
        Operation::DeleteNode { id: main },
    ]);
    assert_eq!(
        mastik_core::keying::stranded_dropped(&f.doc, &ungroup),
        ["its repeat"],
        "the ungroup names the repeat"
    );
}

/// A main's edit of a keyed opacity reaches a copy whose opacity track is its
/// own by a follow of the field, and the copy's track shifts with it as the
/// main's does.
///
/// flip: `propagate::owed` without its settle over the follows → fails at "the
/// copy's own track moved with the field".
#[test]
fn a_copys_own_track_moves_with_its_mains_field_edit() {
    let mut f = fixture();
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Loader"),
            node(dot, main, rect_kind(), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
        ]))
        .unwrap();
    let theirs = numbers(&mut f.ids, Property::Opacity, &[(0, 1.0), (500, 0.4)]);
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: dot,
            tracks: vec![theirs],
        }]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let copy = f.doc.get(use_).unwrap().children()[0];
    let own = numbers(&mut f.ids, Property::Opacity, &[(0, 1.0), (800, 0.6)]);
    commit(
        &mut f.doc,
        &mut f.ids,
        Transaction(vec![Operation::SetTracks {
            id: copy,
            tracks: vec![own],
        }]),
    );
    commit(
        &mut f.doc,
        &mut f.ids,
        Transaction(vec![Operation::SetOpacity {
            id: dot,
            opacity: 0.8,
        }]),
    );
    assert_eq!(
        f.doc.get(copy).unwrap().opacity(),
        0.8,
        "the field followed"
    );
    let keys: Vec<f64> = f.doc.get(copy).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| k.value.number().unwrap())
        .collect();
    assert_eq!(keys.len(), 2, "still its own keys: {keys:?}");
    assert!(
        (keys[0] - 0.8).abs() < 1e-6 && (keys[1] - 0.4).abs() < 1e-6,
        "the copy's own track moved with the field: {keys:?}"
    );
}

/// Settling an instance root's side from around leaves its main's side alone,
/// which plays on the main's timeline and its own design time.
///
/// flip: `normalize` without its side filter → fails at "the main's side is
/// untouched".
#[test]
fn settling_one_side_of_an_instance_root_leaves_the_other() {
    let mut f = fixture();
    let main = f.ids.mint();
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Loader"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
        ]))
        .unwrap();
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    f.doc.apply(&tx).unwrap();
    let theirs = numbers(&mut f.ids, Property::X, &[(0, 30.0), (500, 0.0)]);
    let mut around = numbers(&mut f.ids, Property::X, &[(0, 20.0), (500, 0.0)]);
    around.value.by_parent = true;
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let ops = keying::settle_node(&f.doc, &res, use_, vec![theirs.clone(), around], 0, true);
    let tracks = ops
        .iter()
        .find_map(|op| match op {
            Operation::SetTracks { tracks, .. } => Some(tracks.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(tracks[0], theirs, "the main's side is untouched");
    assert_eq!(
        tracks[1].keys[0].value,
        Value::Number(0.0),
        "the side from around re-zeroed"
    );
}

/// A stroke of `width` in solid `c`.
fn stroke(item: ItemId, c: Color, width: f64) -> Keyed<mastik_core::node::Stroke> {
    Keyed::new(
        item,
        mastik_core::node::Stroke {
            brush: Brush::Solid(c).into(),
            width,
            ..Default::default()
        },
    )
}

/// One effect of `kind`, visible.
fn effect(
    item: ItemId,
    kind: mastik_core::effect::EffectKind,
) -> Keyed<mastik_core::effect::Effect> {
    Keyed::new(item, mastik_core::effect::Effect::new(kind))
}

/// The card with one stroke, a drop shadow and an even layer blur, answering
/// their item ids.
fn dressed(f: &mut Fixture) -> (ItemId, ItemId, ItemId) {
    use mastik_core::effect::{EffectKind, Shadow};
    let (s, sh, bl) = (f.ids.mint_item(), f.ids.mint_item(), f.ids.mint_item());
    f.doc
        .apply(&Transaction(vec![
            Operation::SetStrokes {
                id: f.card,
                strokes: vec![stroke(s, RED, 2.0)],
            },
            Operation::SetEffects {
                id: f.card,
                effects: vec![
                    effect(sh, EffectKind::DropShadow(Shadow::default())),
                    effect(
                        bl,
                        EffectKind::LayerBlur {
                            radius: 4.0,
                            ramp: None,
                        },
                    ),
                ],
            },
        ]))
        .unwrap();
    (s, sh, bl)
}

/// The rest of the keyable set may be keyed where CSS plays it, and is refused,
/// in its own words, where it cannot: split corners, a kind without four
/// corners, a progressive blur, a group's size, a gone item.
///
/// flip: `field_keyable` answering `Ok` for `Radius` without `radius_of` → fails
/// at "split corners".
#[test]
fn the_rest_of_the_keyable_set_is_refused_where_css_cannot_play_it() {
    use mastik_core::effect::EffectKind;
    let mut f = fixture();
    let (s, sh, bl) = dressed(&mut f);
    let card = f.card;
    let ok = |doc: &Document, p| keying::keyable(doc, card, p).map(|_| ());
    for p in [
        Property::StrokeColor(s),
        Property::StrokeWidth(s),
        Property::Radius,
        Property::ShadowX(sh),
        Property::ShadowBlur(sh),
        Property::ShadowColor(sh),
        Property::Blur(bl),
        Property::Width,
        Property::Height,
        Property::Visible,
    ] {
        assert_eq!(ok(&f.doc, p), Ok(()), "{p:?}");
    }
    assert_eq!(ok(&f.doc, Property::ShadowX(bl)), Err(Refusal::NoShadow));
    assert_eq!(ok(&f.doc, Property::Blur(sh)), Err(Refusal::NoBlur));
    let gone = f.ids.mint_item();
    assert_eq!(
        ok(&f.doc, Property::StrokeWidth(gone)),
        Err(Refusal::NoStroke)
    );

    f.doc
        .apply(&Transaction(vec![
            Operation::SetGeometry {
                id: f.card,
                geometry: mastik_core::GeometryPatch::CornerRadii(RoundedRectRadii::new(
                    1.0, 2.0, 3.0, 4.0,
                )),
            },
            Operation::SetEffects {
                id: f.card,
                effects: vec![effect(
                    bl,
                    EffectKind::LayerBlur {
                        radius: 4.0,
                        ramp: Some(mastik_core::effect::BlurRamp {
                            end: 0.0,
                            from: mastik_core::kurbo::Point::ZERO,
                            to: mastik_core::kurbo::Point::new(0.0, 1.0),
                            ease: Default::default(),
                        }),
                    },
                )],
            },
        ]))
        .unwrap();
    assert_eq!(
        ok(&f.doc, Property::Radius),
        Err(Refusal::SplitCorners),
        "split corners"
    );
    assert_eq!(ok(&f.doc, Property::Blur(bl)), Err(Refusal::Ramp));

    let (dot, group) = (f.ids.mint(), f.ids.mint());
    f.doc
        .apply(&Transaction(vec![
            node(
                dot,
                f.screen,
                NodeKind::Ellipse {
                    size: Size::new(10.0, 10.0),
                    arc: Default::default(),
                },
                "Dot",
            ),
            node(group, f.screen, NodeKind::Group, "Group"),
        ]))
        .unwrap();
    assert_eq!(
        keying::keyable(&f.doc, dot, Property::Radius),
        Err(Refusal::NoCorners)
    );
    assert!(keying::keyable(&f.doc, dot, Property::Width).is_ok());
    assert_eq!(
        keying::keyable(&f.doc, group, Property::Height),
        Err(Refusal::NoSize)
    );
}

/// A stroke's trim is keyable until the stroke is dashed, which CSS trims with,
/// and a track's value at the design time is what the field stores.
///
/// flip: `field_keyable` letting a dashed stroke's trim through → fails at
/// "refused once dashed".
#[test]
fn a_strokes_trim_is_keyable_until_it_is_dashed() {
    let mut f = fixture();
    let (s, _, _) = dressed(&mut f);
    let card = f.card;
    let ok = |doc: &Document, p| keying::keyable(doc, card, p).map(|_| ());
    assert_eq!(ok(&f.doc, Property::TrimStart(s)), Ok(()));
    assert_eq!(ok(&f.doc, Property::TrimEnd(s)), Ok(()));
    let track = numbers(&mut f.ids, Property::TrimEnd(s), &[(0, 0.25), (500, 1.0)]);
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let ops = keying::settle_node(&f.doc, &res, card, vec![track], 0, false);
    f.doc.apply(&Transaction(ops)).unwrap();
    let trim = f.doc.get(card).unwrap().paint().strokes[0].trim;
    assert_eq!(
        (trim.start, trim.end),
        (0.0, 0.25),
        "the design holds the key"
    );
    let mut dashed = f.doc.get(card).unwrap().paint().strokes.clone();
    dashed[0].value.dashes = vec![4.0, 2.0];
    f.doc
        .apply(&Transaction(vec![Operation::SetStrokes {
            id: card,
            strokes: dashed,
        }]))
        .unwrap();
    assert_eq!(
        ok(&f.doc, Property::TrimStart(s)),
        Err(Refusal::Dashed),
        "refused once dashed"
    );
}

/// A variable holding `cell` in its one mode `mode`, added to `doc`.
fn variable(
    doc: &mut Document,
    ids: &mut IdSource,
    kind: mastik_core::VarKind,
    (mode, cell): (mastik_core::ModeId, mastik_core::Cell),
) -> VarId {
    let id = ids.mint_var();
    doc.apply(&Transaction(vec![Operation::AddVariable {
        var: mastik_core::Variable {
            id,
            name: format!("{kind:?}").to_lowercase(),
            kind,
            cells: [(mode, cell)].into(),
            scope: None,
            origin: None,
            forked: None,
            description: String::new(),
        },
    }]))
    .expect("a variable");
    id
}

/// Every bindable field the keyable set reaches takes keys while literal and is
/// refused `Bound` once bound to a variable, a track hiding the binding.
///
/// flip: `field_keyable`'s `unbound` answering `Ok` → fails at the first bound
/// row, `Opacity`.
#[test]
fn a_bound_field_is_refused_a_track() {
    use mastik_core::effect::EffectKind;
    use mastik_core::variable::BrushSource;
    let mut f = fixture();
    let (s, sh, bl) = dressed(&mut f);
    let fill = f.ids.mint_item();
    f.doc
        .apply(&Transaction(vec![Operation::SetFills {
            id: f.card,
            fills: vec![solid(fill, RED)],
        }]))
        .unwrap();
    let card = f.card;
    let ok = |doc: &Document, p| keying::keyable(doc, card, p).map(|_| ());
    let rows = [
        Property::Opacity,
        Property::Fill(fill),
        Property::StrokeColor(s),
        Property::StrokeWidth(s),
        Property::Radius,
        Property::ShadowX(sh),
        Property::ShadowY(sh),
        Property::ShadowBlur(sh),
        Property::ShadowSpread(sh),
        Property::Blur(bl),
        Property::Width,
        Property::Height,
        Property::Visible,
    ];
    for p in rows {
        assert_eq!(ok(&f.doc, p), Ok(()), "{p:?} keys while literal");
    }

    use mastik_core::{Cell, VarKind};
    let mode = f.ids.mint_mode();
    f.doc
        .apply(&Transaction(vec![Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: mastik_core::Mode {
                id: mode,
                name: "Light".into(),
            },
            index: 0,
            cells: vec![],
        }]))
        .unwrap();
    let num = variable(
        &mut f.doc,
        &mut f.ids,
        VarKind::Number,
        (mode, Cell::Number(2.0)),
    );
    let col = variable(
        &mut f.doc,
        &mut f.ids,
        VarKind::Color,
        (mode, Cell::Color(BLUE)),
    );
    let flag = variable(
        &mut f.doc,
        &mut f.ids,
        VarKind::Boolean,
        (mode, Cell::Boolean(true)),
    );
    let bound = BrushSource::Bound {
        var: col,
        alpha: 1.0,
    };
    let n = f.doc.get(card).unwrap();
    let mut fills = n.paint().fills.clone();
    fills[0].value.brush = bound.clone();
    let mut strokes = n.paint().strokes.clone();
    strokes[0].value.brush = bound.clone();
    strokes[0].value.width = 0.0;
    strokes[0].value.width_var = Some(num);
    let mut effects = n.effects().to_vec();
    for e in &mut effects {
        match e.kind {
            EffectKind::DropShadow(_) => e.vars = [Some(num); 4],
            _ => e.vars[mastik_core::effect::EFFECT_BLUR] = Some(num),
        }
    }
    f.doc
        .apply(&Transaction(vec![
            Operation::SetOpacityVar {
                id: card,
                var: Some(num),
            },
            Operation::SetFills { id: card, fills },
            Operation::SetStrokes { id: card, strokes },
            Operation::SetEffects { id: card, effects },
            Operation::SetCornerVars {
                id: card,
                vars: [Some(num), None, None, None],
            },
            Operation::SetSizeVars {
                id: card,
                vars: [Some(num), Some(num)],
            },
            Operation::SetVisibleVar {
                id: card,
                var: Some(flag),
            },
        ]))
        .expect("every field bound");
    for p in rows {
        assert_eq!(ok(&f.doc, p), Err(Refusal::Bound), "{p:?} refused bound");
    }
    assert_eq!(
        ok(&f.doc, Property::StopColor { fill, stop: 0 }),
        Err(Refusal::Bound),
        "a bound fill has no stops of its own"
    );
}

/// A stroke drawn with a width per side keys no width and no trim, one on a
/// single side keys its width but no trim, and a chart's part and a list's copy
/// key nothing.
///
/// flip: `field_keyable`'s `StrokeWidth` arm skipping `draws_own_sides` → fails
/// at "custom sides key no width".
#[test]
fn per_side_strokes_chart_parts_and_list_copies_are_refused() {
    use mastik_core::StrokeSides;
    let mut f = fixture();
    let (s, _, _) = dressed(&mut f);
    let card = f.card;
    let sides = |doc: &mut Document, sides| {
        let mut strokes = doc.get(card).unwrap().paint().strokes.clone();
        strokes[0].value.sides = sides;
        doc.apply(&Transaction(vec![Operation::SetStrokes {
            id: card,
            strokes,
        }]))
        .unwrap();
    };
    let ok = |doc: &Document, p| keying::keyable(doc, card, p).map(|_| ());
    sides(
        &mut f.doc,
        StrokeSides::Custom {
            top: 4.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        },
    );
    assert_eq!(
        ok(&f.doc, Property::StrokeWidth(s)),
        Err(Refusal::OwnSides),
        "custom sides key no width"
    );
    assert_eq!(ok(&f.doc, Property::TrimEnd(s)), Err(Refusal::PerSide));
    sides(&mut f.doc, StrokeSides::Top);
    assert_eq!(
        ok(&f.doc, Property::StrokeWidth(s)),
        Ok(()),
        "one side keys"
    );
    assert_eq!(ok(&f.doc, Property::TrimStart(s)), Err(Refusal::PerSide));

    let (chart, bar, list, main) = (f.ids.mint(), f.ids.mint(), f.ids.mint(), f.ids.mint());
    f.doc
        .apply(&Transaction(vec![
            node(main, f.page, frame_kind(), "Item"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            node(list, f.screen, frame_kind(), "List"),
        ]))
        .unwrap();
    // The template and one copy, each an instance of the item.
    let [_, row] = [(); 2].map(|_| {
        let (tx, at) =
            mastik_core::build::place_instance(&f.doc, &mut f.ids, main, list, None).unwrap();
        f.doc.apply(&tx).unwrap();
        at
    });
    f.doc
        .apply(&Transaction(vec![
            node(chart, f.screen, frame_kind(), "Chart"),
            node(bar, chart, rect_kind(), "Bar"),
            Operation::SetChart {
                id: chart,
                chart: Some(Box::new(mastik_core::chart::Chart::sample(
                    mastik_core::chart::ChartKind::Bar,
                ))),
            },
            Operation::SetList {
                id: list,
                list: Some(Box::new(mastik_core::list::List {
                    data: mastik_core::list::DataSetId(f.ids.mint()),
                    rows: Default::default(),
                    fill: Vec::new(),
                    copies: vec![row],
                    opened: 0,
                    filter: Default::default(),
                    sort: Vec::new(),
                    stagger_ms: 0,
                })),
            },
        ]))
        .expect("a chart with a part and a list with a copy");
    assert_eq!(
        keying::keyable(&f.doc, bar, Property::X),
        Err(Refusal::ChartPart)
    );
    assert_eq!(
        keying::keyable(&f.doc, row, Property::X),
        Err(Refusal::ListCopy)
    );
    assert!(
        keying::keyable(&f.doc, chart, Property::X).is_ok(),
        "the chart itself keys"
    );
}

/// A field bound to a variable after it was keyed keeps its binding when its
/// layer is settled at another design time: the track writes no value over it.
///
/// flip: `settle_node` passing bound fields to `value_ops` → fails at "the
/// width stays bound".
#[test]
fn settling_writes_no_value_over_a_bound_field() {
    use mastik_core::{Cell, VarKind};
    let mut f = fixture();
    let mode = f.ids.mint_mode();
    f.doc
        .apply(&Transaction(vec![Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: mastik_core::Mode {
                id: mode,
                name: "Light".into(),
            },
            index: 0,
            cells: vec![],
        }]))
        .unwrap();
    let num = variable(
        &mut f.doc,
        &mut f.ids,
        VarKind::Number,
        (mode, Cell::Number(10.0)),
    );
    let wide = numbers(&mut f.ids, Property::Width, &[(0, 10.0), (500, 200.0)]);
    let fade = numbers(&mut f.ids, Property::Opacity, &[(0, 1.0), (500, 0.2)]);
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![wide, fade],
        }]))
        .unwrap();
    f.doc
        .apply(&Transaction(vec![
            Operation::SetSizeVars {
                id: f.card,
                vars: [Some(num), None],
            },
            Operation::SetOpacityVar {
                id: f.card,
                var: Some(num),
            },
        ]))
        .unwrap();
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let tracks = f.doc.get(f.card).unwrap().tracks().to_vec();
    let ops = keying::settle_node(&f.doc, &res, f.card, tracks, 500, false);
    commit(&mut f.doc, &mut f.ids, Transaction(ops));
    let n = f.doc.get(f.card).unwrap();
    assert_eq!(n.size_vars()[0], Some(num), "the width stays bound");
    assert_eq!(n.opacity_var(), Some(num), "the opacity stays bound");
}

/// A key past the timeline's end plays nowhere, so the settle reads the track
/// as the player does: at a design time of the full length the move is the
/// last key within it, held.
///
/// flip: `normalize` sampling every key → fails at "the last key within".
#[test]
fn settling_leaves_out_a_key_past_the_end() {
    let mut f = fixture();
    f.doc
        .apply(&Transaction(vec![Operation::SetTimeline {
            id: f.screen,
            timeline: Some(Timeline {
                length_ms: 1000,
                design_ms: 1000,
                ..Timeline::default()
            }),
        }]))
        .unwrap();
    let x = numbers(
        &mut f.ids,
        Property::X,
        &[(0, 0.0), (600, 100.0), (1500, 300.0)],
    );
    let before = f.doc.get(f.card).unwrap().transform().translation().x;
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let ops = keying::settle_node(&f.doc, &res, f.card, vec![x], 1000, false);
    f.doc.apply(&Transaction(ops)).unwrap();
    let moved = f.doc.get(f.card).unwrap().transform().translation().x - before;
    assert!((moved - 100.0).abs() < 1e-9, "the last key within: {moved}");
}

/// A spring overshooting its range at the design time settles the field at the
/// range's end, as the player draws it, never at a negative width.
///
/// flip: `settle_node` writing the raw sample → fails at "held at 0".
#[test]
fn settling_holds_an_overshoot_within_the_range() {
    let mut f = fixture();
    let mut shrink = numbers(&mut f.ids, Property::Width, &[(0, 10.0), (400, 0.0)]);
    shrink.value.keys[0].ease = mastik_core::motion::Ease::Spring {
        mass: 1.0,
        stiffness: 100.0,
        damping: 2.0,
    };
    let res = mastik_core::Resolved::rebuild(&f.doc);
    let ops = keying::settle_node(&f.doc, &res, f.card, vec![shrink.clone()], 300, false);
    f.doc.apply(&Transaction(ops)).unwrap();
    let width = f.doc.get(f.card).unwrap().kind().box_size().unwrap().width;
    let raw = match mastik_core::motion::eval::sample(&shrink.value, 300.0) {
        Value::Number(v) => v,
        Value::Color(_) => unreachable!(),
    };
    assert!(raw < 0.0, "the spring overshoots there: {raw}");
    assert_eq!(width, 0.0, "held at 0");
}

/// An edit of a keyed number outside Motion mode shifts its track by the change
/// (a stroke's width, the radius, the width); a colour or visibility edit
/// becomes the track's key at the design time.
///
/// flip: `settle` reading `before` where it reads `after` → fails at "the
/// stroke's track moved with it".
#[test]
fn an_edit_of_a_keyed_field_moves_its_track() {
    use mastik_core::effect::{EffectKind, Shadow};
    let mut f = fixture();
    let (s, sh, _) = dressed(&mut f);
    let colour = |ids: &mut IdSource, p, a: Color, b: Color| {
        Keyed::new(
            ids.mint_item(),
            Track {
                property: p,
                keys: vec![
                    Key {
                        ms: 0,
                        value: Value::Color(a),
                        ease: Ease::default(),
                    },
                    Key {
                        ms: 500,
                        value: Value::Color(b),
                        ease: Ease::default(),
                    },
                ],
                by_parent: false,
            },
        )
    };
    let shadow_c = Shadow::default().color;
    let tracks = vec![
        numbers(
            &mut f.ids,
            Property::StrokeWidth(s),
            &[(0, 2.0), (500, 8.0)],
        ),
        numbers(&mut f.ids, Property::Radius, &[(0, 0.0), (500, 6.0)]),
        numbers(&mut f.ids, Property::Width, &[(0, 10.0), (500, 40.0)]),
        numbers(&mut f.ids, Property::Visible, &[(0, 1.0), (500, 0.0)]),
        colour(&mut f.ids, Property::ShadowColor(sh), shadow_c, BLUE),
    ];
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks,
        }]))
        .unwrap();
    let moved_shadow = Shadow {
        color: GREEN,
        ..Shadow::default()
    };
    commit(
        &mut f.doc,
        &mut f.ids,
        Transaction(vec![
            Operation::SetStrokes {
                id: f.card,
                strokes: vec![stroke(s, RED, 5.0)],
            },
            Operation::SetGeometry {
                id: f.card,
                geometry: mastik_core::GeometryPatch::CornerRadii(
                    RoundedRectRadii::from_single_radius(4.0),
                ),
            },
            Operation::SetGeometry {
                id: f.card,
                geometry: mastik_core::GeometryPatch::Size(Size::new(30.0, 10.0)),
            },
            Operation::SetVisible {
                id: f.card,
                visible: false,
            },
            Operation::SetEffects {
                id: f.card,
                effects: vec![effect(sh, EffectKind::DropShadow(moved_shadow))],
            },
        ]),
    );
    let n = f.doc.get(f.card).unwrap();
    let keys = |p: Property| -> Vec<Value> {
        n.tracks()
            .iter()
            .find(|t| t.property == p)
            .unwrap()
            .keys
            .iter()
            .map(|k| k.value)
            .collect()
    };
    let num = Value::Number;
    assert_eq!(
        keys(Property::StrokeWidth(s)),
        vec![num(5.0), num(11.0)],
        "the stroke's track moved with it"
    );
    assert_eq!(keys(Property::Radius), vec![num(4.0), num(10.0)]);
    assert_eq!(keys(Property::Width), vec![num(30.0), num(60.0)]);
    assert_eq!(
        keys(Property::Visible),
        vec![num(0.0), num(0.0)],
        "hidden at the design time"
    );
    assert_eq!(
        keys(Property::ShadowColor(sh)),
        vec![Value::Color(GREEN), Value::Color(BLUE)]
    );
}

/// `value_ops` lands every absolute value on its field and writes nothing a
/// field already holds.
///
/// flip: `value_ops` without its size arm → fails at "the width".
#[test]
fn value_ops_land_every_value_on_its_field() {
    use mastik_core::effect::EffectKind;
    let mut f = fixture();
    let (s, sh, bl) = dressed(&mut f);
    let base = keying::Fields::of(f.doc.get(f.card).unwrap());
    let num = Value::Number;
    let values = vec![
        (Property::StrokeColor(s), Value::Color(BLUE)),
        (Property::StrokeWidth(s), num(3.0)),
        (Property::Radius, num(5.0)),
        (Property::ShadowBlur(sh), num(12.0)),
        (Property::Blur(bl), num(7.0)),
        (Property::Width, num(44.0)),
        (Property::Visible, num(0.0)),
    ];
    let ops = keying::value_ops(f.card, &base, Some(0.5), &values);
    f.doc.apply(&Transaction(ops)).unwrap();
    let n = f.doc.get(f.card).unwrap();
    assert_eq!(n.paint().strokes[0].width, 3.0);
    assert!(matches!(n.paint().strokes[0].brush.literal(), Some(Brush::Solid(c)) if *c == BLUE));
    assert_eq!(n.kind().corner_radii().unwrap().top_left, 5.0);
    assert_eq!(n.kind().box_size().unwrap().width, 44.0, "the width");
    assert!(!n.visible());
    assert_eq!(n.opacity(), 0.5);
    match (&n.effects()[0].kind, &n.effects()[1].kind) {
        (EffectKind::DropShadow(sd), EffectKind::LayerBlur { radius, .. }) => {
            assert_eq!(sd.blur, 12.0);
            assert_eq!(*radius, 7.0);
        }
        other => panic!("{other:?}"),
    }
    let again = keying::value_ops(f.card, &keying::Fields::of(n), Some(0.5), &values);
    assert!(again.is_empty(), "nothing to write: {again:?}");
}
