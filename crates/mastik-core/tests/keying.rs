//! Which timeline a layer belongs to, what may be keyed, and the commit pass that
//! keeps a keyed absolute field's track with the design (`keying`).

use mastik_core::keying::{self, Refusal};
use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, Property, Timeline, Track, Value};
use mastik_core::node::Fill;
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, IdSource, ItemId, Keyed, NodeId, NodeKind, Operation, Transaction,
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
    let (_, dropped) = keying::detach_tracks(&f.doc, use_);
    assert_eq!(dropped, vec!["its repeat".to_string()]);
    let tx = mastik_core::component::detach(&f.doc, use_).unwrap();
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
