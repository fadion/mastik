//! The playhead's layer and the commit-door rewrite, on a screen with one card.

use super::*;
use mastik_core::kurbo::{RoundedRectRadii, Size};
use mastik_core::{IdSource, NodeKind};

struct F {
    doc: Document,
    res: Resolved,
    ids: IdSource,
    screen: NodeId,
    card: NodeId,
}

/// A screen holding a 100×50 card at (20, 30).
fn fixture() -> F {
    let mut ids = IdSource::new(0x4D);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (screen, card) = (ids.mint(), ids.mint());
    let frame = |id, parent, size: Size, at: (f64, f64), name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    };
    doc.apply(&Transaction(vec![
        frame(screen, page, Size::new(400.0, 400.0), (0.0, 0.0), "Screen"),
        frame(card, screen, Size::new(100.0, 50.0), (20.0, 30.0), "Card"),
    ]))
    .unwrap();
    let res = Resolved::settled(&mut doc);
    F {
        doc,
        res,
        ids,
        screen,
        card,
    }
}

fn numbers(ids: &mut IdSource, p: Property, keys: &[(u32, f64)]) -> Keyed<Track> {
    Keyed::new(
        ids.mint_item(),
        Track {
            property: p,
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

fn cx(f: &F, at: u32, auto_key: bool) -> Ctx {
    Ctx {
        owner: f.screen,
        at,
        design_ms: 0,
        auto_key,
        resize_scale: true,
    }
}

fn apply(f: &mut F, tx: Transaction) {
    f.doc.apply(&tx).unwrap();
    f.res = Resolved::settled(&mut f.doc);
}

fn track(f: &mut F, t: Keyed<Track>) {
    let card = f.card;
    apply(
        f,
        Transaction(vec![Operation::SetTracks {
            id: card,
            tracks: vec![t],
        }]),
    );
}

fn key(f: &F, p: Property, ms: u32) -> Option<f64> {
    let n = f.doc.get(f.card).unwrap();
    let t = n.tracks().iter().find(|t| t.property == p)?;
    t.key_at(ms)?.value.number()
}

fn translation(f: &F) -> Vec2 {
    f.doc.get(f.card).unwrap().transform().translation()
}

fn edit(f: &mut F, tx: Transaction, cx: Ctx) -> Vec<(NodeId, Property)> {
    let rw = rewrite(&f.doc, &f.res, &mut f.ids, tx, cx);
    apply(f, rw.tx);
    rw.keyed
}

/// A move at the playhead keys the keyed axis there and moves the design on
/// the other, from the layer as drawn.
///
/// flip: `rewrite` reading the move against the design rather than the drawn
/// layer → fails at "x keyed from the drawn place".
#[test]
fn a_move_at_the_playhead_keys_the_keyed_axis_and_moves_the_design_on_the_other() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    track(&mut f, t);
    // The canvas's move: the committed layer translated by (10, 5).
    let moved = Affine::translate((10.0, 5.0)) * f.doc.get(f.card).unwrap().transform();
    let at = cx(&f, 500, false);
    let card = f.card;
    let keyed = edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: moved,
        }]),
        at,
    );
    assert_eq!(keyed, vec![(f.card, Property::X)]);
    let x = key(&f, Property::X, 500).unwrap();
    assert!((x - 50.0).abs() < 1e-6, "x keyed from the drawn place: {x}");
    assert!(
        key(&f, Property::X, 0).unwrap().abs() < 1e-9,
        "design key stays zero"
    );
    let tr = translation(&f);
    assert!((tr.x - 20.0).abs() < 1e-6, "x's design stays: {tr:?}");
    assert!(
        (tr.y - 35.0).abs() < 1e-6,
        "y has no track, so the design moves: {tr:?}"
    );
}

/// With Auto-key on, an edit of a property with no track makes one: a key at
/// the design time with the old value and one at the playhead. Off, the edit
/// changes the design.
///
/// flip: `may` ignoring `auto_key` → fails at "auto-key made the track".
#[test]
fn auto_key_makes_a_track_from_the_design_and_the_playhead() {
    let mut f = fixture();
    let (card, at) = (f.card, cx(&f, 300, true));
    edit(
        &mut f,
        Transaction(vec![Operation::SetOpacity {
            id: card,
            opacity: 0.25,
        }]),
        at,
    );
    assert_eq!(
        f.doc.get(card).unwrap().opacity(),
        1.0,
        "the design keeps its opacity"
    );
    assert_eq!(key(&f, Property::Opacity, 0), Some(1.0));
    assert_eq!(
        key(&f, Property::Opacity, 300),
        Some(0.25),
        "auto-key made the track"
    );

    let mut g = fixture();
    let (card, at) = (g.card, cx(&g, 300, false));
    edit(
        &mut g,
        Transaction(vec![Operation::SetOpacity {
            id: card,
            opacity: 0.25,
        }]),
        at,
    );
    assert_eq!(g.doc.get(card).unwrap().opacity(), 0.25);
    assert!(g.doc.get(card).unwrap().tracks().is_empty());
}

/// An edit of a keyed position at the design time moves the design, and the
/// track keeps its other keys where they were drawn, zero at the design time.
///
/// flip: `rewrite` skipping `normalize` → fails at "zero at the design time".
#[test]
fn an_edit_at_the_design_time_moves_the_design_and_rezeroes_the_track() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    track(&mut f, t);
    let moved = Affine::translate((10.0, 0.0)) * f.doc.get(f.card).unwrap().transform();
    let (card, at) = (f.card, cx(&f, 0, false));
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: moved,
        }]),
        at,
    );
    assert!(
        key(&f, Property::X, 0).unwrap().abs() < 1e-9,
        "zero at the design time"
    );
    assert!((translation(&f).x - 30.0).abs() < 1e-6);
    // The other key keeps its drawn place: 20 + 40 before, 30 + 30 now.
    assert!((key(&f, Property::X, 500).unwrap() - 30.0).abs() < 1e-6);
}

/// A resize at the playhead on a layer with a scale track keys scale, and the
/// layer keeps its design size.
///
/// flip: `rewrite` never turning a resize to scale → fails at "the size stays
/// the design's".
#[test]
fn a_resize_at_the_playhead_keys_scale() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::ScaleX, &[(0, 1.0), (500, 1.0)]);
    track(&mut f, t);
    let design = f.doc.get(f.card).unwrap().transform();
    // The right handle: twice as wide, the left edge where it was.
    let (card, at) = (f.card, cx(&f, 500, false));
    edit(
        &mut f,
        Transaction(vec![
            Operation::SetGeometry {
                id: card,
                geometry: GeometryPatch::Size(Size::new(200.0, 50.0)),
            },
            Operation::SetTransform {
                id: card,
                transform: design,
            },
        ]),
        at,
    );
    let n = f.doc.get(card).unwrap();
    assert!(
        matches!(n.kind(), NodeKind::Artboard { size, .. } if size.width == 100.0),
        "the size stays the design's"
    );
    assert!((key(&f, Property::ScaleX, 500).unwrap() - 2.0).abs() < 1e-6);
    // Scale turns about the centre; x has no track, so the design moves to
    // hold the left edge.
    assert!(
        (translation(&f).x - 70.0).abs() < 1e-6,
        "{:?}",
        translation(&f)
    );
}

/// The playhead's layer draws a keyed layer where its track puts it, and
/// nothing at the design time.
///
/// flip: `playhead_ops` posing at 0 → fails at "posed at the playhead".
#[test]
fn the_playhead_poses_the_scope() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::Y, &[(0, 0.0), (1000, 100.0)]);
    track(&mut f, t);
    assert!(playhead_ops(&f.doc, &f.res, f.screen, 0.0).0.is_empty());
    let ops = playhead_ops(&f.doc, &f.res, f.screen, 1000.0);
    let Some(Operation::SetTransform { transform, .. }) = ops.0.first() else {
        panic!("a transform: {ops:?}");
    };
    assert!(
        (transform.translation().y - 130.0).abs() < 1e-6,
        "posed at the playhead: {transform:?}"
    );
}

/// The playhead poses a nested instance's inside by its main's timeline on the
/// instance's own clock: its delay shifts where the copy is drawn.
///
/// flip: `playhead_ops` leaving nested instances alone → fails at "the copy
/// is posed".
#[test]
fn the_playhead_plays_a_nested_instance_on_its_clock() {
    use mastik_core::motion::{InstanceClock, Timeline};
    let mut f = fixture();
    let page = f.doc.pages()[0].id;
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    let frame = |id, parent, at: (f64, f64), name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: mastik_core::NodeKind::Artboard {
            size: Size::new(20.0, 20.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    };
    let mut x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    x.value.keys[0].ease = Ease::Curve(mastik_core::prototype::Easing::Linear);
    apply(
        &mut f,
        Transaction(vec![
            frame(main, page, (600.0, 0.0), "Loader"),
            frame(dot, main, (0.0, 0.0), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTimeline {
                id: main,
                timeline: Some(Timeline {
                    length_ms: 500,
                    ..Timeline::default()
                }),
            },
            Operation::SetTracks {
                id: dot,
                tracks: vec![x],
            },
        ]),
    );
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    apply(&mut f, tx);
    let copy = f.doc.get(instance).unwrap().children()[0];
    let shift = |f: &F| {
        playhead_ops(&f.doc, &f.res, f.screen, 250.0)
            .0
            .iter()
            .find_map(|op| match op {
                Operation::SetTransform { id, transform } if *id == copy => {
                    Some(transform.translation().x)
                }
                _ => None,
            })
    };
    assert_eq!(shift(&f), Some(20.0), "the copy is posed");
    apply(
        &mut f,
        Transaction(vec![Operation::SetClock {
            id: instance,
            clock: InstanceClock {
                delay_ms: Some(125),
                ..InstanceClock::default()
            },
        }]),
    );
    assert_eq!(shift(&f), Some(10.0), "125 ms in after its delay");
}

/// The Key card's *Time* over keys at different times takes every one to the
/// time set, and two picked keys of one track land as one.
///
/// flip: `set_key_times` shifting by the first key's delta → fails at "x at 800".
#[test]
fn set_key_times_takes_every_picked_key_to_one_time() {
    let mut f = fixture();
    let y = numbers(
        &mut f.ids,
        Property::Y,
        &[(0, 0.0), (400, 50.0), (1000, 100.0)],
    );
    let x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (600, 10.0)]);
    let (yid, xid, card) = (y.id, x.id, f.card);
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: card,
            tracks: vec![y, x],
        }]),
    );
    let r = |track, ms| KeyRef {
        node: card,
        track,
        ms,
    };
    let (tx, moved) = set_key_times(&f.doc, &f.res, &[r(yid, 400), r(xid, 600)], 800, 0);
    apply(&mut f, tx);
    assert_eq!(key(&f, Property::Y, 800), Some(50.0), "y at 800");
    assert_eq!(key(&f, Property::X, 800), Some(10.0), "x at 800");
    assert_eq!(key(&f, Property::X, 600), None, "x left 600");
    assert_eq!(moved, vec![r(yid, 800), r(xid, 800)]);

    let (tx, moved) = set_key_times(&f.doc, &f.res, &[r(yid, 800), r(yid, 1000)], 1000, 0);
    apply(&mut f, tx);
    assert_eq!(moved, vec![r(yid, 1000)], "one key where two landed");
    assert_eq!(key(&f, Property::Y, 800), None);
    assert_eq!(
        key(&f, Property::Y, 1000),
        Some(100.0),
        "the later key wins"
    );
}
