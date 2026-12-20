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

/// A spring's overshoot is read within the width's range: an edit at the
/// playhead leaves the design's width at 0, not past it, and a key at an
/// overshooting time takes 0.
///
/// flip: `rewrite` reading the design time with `sample` → fails at "the
/// design width held"; `value_at` reading `sample` → fails at "keyed within
/// its range".
#[test]
fn an_overshooting_spring_is_read_within_its_range() {
    let mut f = fixture();
    let (card, screen) = (f.card, f.screen);
    let mut shrink = numbers(&mut f.ids, Property::Width, &[(0, 10.0), (400, 0.0)]);
    shrink.value.keys[0].ease = Ease::Spring {
        mass: 1.0,
        stiffness: 100.0,
        damping: 2.0,
    };
    let ops = settle_node(&f.doc, &f.res, card, vec![shrink], 300, false);
    apply(&mut f, Transaction(ops));
    let at = |ms| Ctx {
        owner: screen,
        at: ms,
        design_ms: 300,
        auto_key: false,
        resize_scale: false,
    };
    edit(
        &mut f,
        Transaction(vec![Operation::SetGeometry {
            id: card,
            geometry: GeometryPatch::Size(Size::new(20.0, 50.0)),
        }]),
        at(0),
    );
    let width = f.doc.get(card).unwrap().kind().box_size().unwrap().width;
    assert!(width >= 0.0, "the design width held: {width}");
    let tx = toggle_key(&f.doc, &f.res, &mut f.ids, at(300), card, Property::Width)
        .expect("a key")
        .expect("settled");
    f.doc.apply(&tx).expect("keyed within its range");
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
/// flip: `may` answering `false` → fails at "the design keeps its opacity".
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

/// The card given a 2-pt stroke and a drop shadow blurred 4, answering their
/// item ids.
fn dress(f: &mut F) -> (ItemId, ItemId) {
    use mastik_core::effect::{Effect, EffectKind, Shadow};
    let (s, e, card) = (f.ids.mint_item(), f.ids.mint_item(), f.card);
    apply(
        f,
        Transaction(vec![
            Operation::SetStrokes {
                id: card,
                strokes: vec![Keyed::new(
                    s,
                    mastik_core::node::Stroke {
                        brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                        width: 2.0,
                        ..Default::default()
                    },
                )],
            },
            Operation::SetEffects {
                id: card,
                effects: vec![Keyed::new(
                    e,
                    Effect::new(EffectKind::DropShadow(Shadow {
                        blur: 4.0,
                        ..Shadow::default()
                    })),
                )],
            },
        ]),
    );
    (s, e)
}

/// The card's first stroke's width.
fn stroke_width(f: &F) -> f64 {
    f.doc.get(f.card).unwrap().paint().strokes[0].width
}

/// The card's first effect, a shadow.
fn shadow(f: &F) -> mastik_core::effect::Shadow {
    match &f.doc.get(f.card).unwrap().effects()[0].kind {
        mastik_core::effect::EffectKind::DropShadow(s) => s.clone(),
        k => panic!("a shadow: {k:?}"),
    }
}

/// An inspector's edit at the playhead writes the whole list as drawn: a keyed
/// stroke width takes a key there and the design keeps its width; with Auto-key
/// a shadow's blur starts a track, its design keeping its blur.
///
/// flip: `written_properties` skipping `SetStrokes` → fails at "keyed at the
/// playhead".
#[test]
fn an_edit_of_a_stroke_or_shadow_at_the_playhead_keys_it_and_keeps_the_design() {
    let mut f = fixture();
    let (s, e) = dress(&mut f);
    let t = numbers(
        &mut f.ids,
        Property::StrokeWidth(s),
        &[(0, 2.0), (500, 6.0)],
    );
    track(&mut f, t);
    // The weight field over the drawn 6, typed to 10.
    let mut strokes = f.doc.get(f.card).unwrap().paint().strokes.clone();
    strokes[0].value.width = 10.0;
    let (card, at) = (f.card, cx(&f, 500, false));
    let keyed = edit(
        &mut f,
        Transaction(vec![Operation::SetStrokes { id: card, strokes }]),
        at,
    );
    assert_eq!(
        key(&f, Property::StrokeWidth(s), 500),
        Some(10.0),
        "keyed at the playhead"
    );
    assert_eq!(stroke_width(&f), 2.0, "the design keeps its width");
    assert_eq!(keyed, vec![(card, Property::StrokeWidth(s))]);

    // With Auto-key, a blur with no track starts one.
    let mut effects = f.doc.get(card).unwrap().effects().to_vec();
    if let mastik_core::effect::EffectKind::DropShadow(sh) = &mut effects[0].value.kind {
        sh.blur = 12.0;
    }
    let at = cx(&f, 500, true);
    edit(
        &mut f,
        Transaction(vec![Operation::SetEffects { id: card, effects }]),
        at,
    );
    assert_eq!(key(&f, Property::ShadowBlur(e), 0), Some(4.0));
    assert_eq!(key(&f, Property::ShadowBlur(e), 500), Some(12.0));
    assert_eq!(shadow(&f).blur, 4.0, "the design keeps its blur");
    assert_eq!(
        stroke_width(&f),
        2.0,
        "the keyed width is untouched by an effects edit"
    );
}

/// At the design time an edit of a keyed absolute field moves its key there
/// and the design together; its other keys stay.
///
/// flip: `rewrite` writing the edited value back as the design without keying
/// it (the `differs` arm skipped) → fails at "the key moves with the design".
#[test]
fn an_edit_of_a_keyed_radius_at_the_design_time_moves_its_key_with_the_design() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::Radius, &[(0, 8.0), (500, 20.0)]);
    let card = f.card;
    apply(
        &mut f,
        Transaction(vec![Operation::SetGeometry {
            id: card,
            geometry: GeometryPatch::CornerRadius(8.0),
        }]),
    );
    track(&mut f, t);
    let at = cx(&f, 0, false);
    edit(
        &mut f,
        Transaction(vec![Operation::SetGeometry {
            id: card,
            geometry: GeometryPatch::CornerRadius(12.0),
        }]),
        at,
    );
    assert_eq!(
        key(&f, Property::Radius, 0),
        Some(12.0),
        "the key moves with the design"
    );
    assert_eq!(key(&f, Property::Radius, 500), Some(20.0));
    let r = f.doc.get(card).unwrap().kind().corner_radii().unwrap();
    assert_eq!(r.top_left, 12.0, "the design takes the edit");
}

/// Hiding a layer at the playhead with Auto-key keys visibility, shown at the
/// design time and hidden there, and the design stays shown.
///
/// flip: `field_op` leaving out `SetVisible` → fails at "the design stays
/// shown".
#[test]
fn hiding_a_layer_at_the_playhead_keys_its_visibility() {
    let mut f = fixture();
    let (card, at) = (f.card, cx(&f, 300, true));
    edit(
        &mut f,
        Transaction(vec![Operation::SetVisible {
            id: card,
            visible: false,
        }]),
        at,
    );
    assert!(f.doc.get(card).unwrap().visible(), "the design stays shown");
    assert_eq!(key(&f, Property::Visible, 0), Some(1.0));
    assert_eq!(key(&f, Property::Visible, 300), Some(0.0));
}

/// With the resize toggle on size, a resize from the left edge at the playhead keys
/// width and the move that holds the right edge, and the design keeps its box.
/// The height, which did not change, gets no track.
///
/// flip: `size_keys` ignoring *Size* under Auto-key → fails at "the design keeps
/// its width".
#[test]
fn resizing_keys_size_keys_width_and_height() {
    let mut f = fixture();
    let design = f.doc.get(f.card).unwrap().transform();
    let at = Ctx {
        resize_scale: false,
        ..cx(&f, 500, true)
    };
    let card = f.card;
    edit(
        &mut f,
        Transaction(vec![
            Operation::SetGeometry {
                id: card,
                geometry: GeometryPatch::Size(Size::new(200.0, 50.0)),
            },
            Operation::SetTransform {
                id: card,
                transform: Affine::translate((-100.0, 0.0)) * design,
            },
        ]),
        at,
    );
    let n = f.doc.get(card).unwrap();
    assert_eq!(
        n.kind().box_size(),
        Some(Size::new(100.0, 50.0)),
        "the design keeps its width"
    );
    assert_eq!(n.transform(), design, "and its place");
    assert_eq!(key(&f, Property::Width, 0), Some(100.0));
    assert_eq!(key(&f, Property::Width, 500), Some(200.0));
    assert_eq!(key(&f, Property::X, 500), Some(-100.0));
    assert_eq!(
        key(&f, Property::Height, 500),
        None,
        "the height is untouched"
    );
    assert_eq!(key(&f, Property::ScaleX, 500), None, "nothing keys scale");
}

/// A gesture's preview at the playhead draws a keyed field as the playhead
/// does, even when the edit changes only another field of the same list.
///
/// flip: `preview_ops` posing only transform, opacity and fill edits → fails at
/// "the blur is drawn at the playhead".
#[test]
fn a_preview_of_an_effects_edit_keeps_the_keyed_blur_drawn() {
    let mut f = fixture();
    let (_, e) = dress(&mut f);
    let t = numbers(
        &mut f.ids,
        Property::ShadowBlur(e),
        &[(0, 4.0), (500, 16.0)],
    );
    track(&mut f, t);
    // The spread field over the drawn list: the blur as the playhead draws it.
    let mut effects = f.doc.get(f.card).unwrap().effects().to_vec();
    if let mastik_core::effect::EffectKind::DropShadow(sh) = &mut effects[0].value.kind {
        sh.blur = 16.0;
        sh.spread = 3.0;
    }
    let card = f.card;
    let tx = Transaction(vec![Operation::SetEffects { id: card, effects }]);
    let ops = preview_ops(&f.doc, &f.res, &tx, cx(&f, 500, false));
    let last = ops.0.iter().rev().find_map(|op| match op {
        Operation::SetEffects { id, effects } if *id == card => Some(effects.clone()),
        _ => None,
    });
    let Some(mastik_core::effect::EffectKind::DropShadow(sh)) =
        last.as_ref().map(|l| l[0].value.kind.clone())
    else {
        panic!("an effects write: {ops:?}");
    };
    assert_eq!(sh.blur, 16.0, "the blur is drawn at the playhead");
    assert_eq!(sh.spread, 3.0, "with the edit");
    // Committed, the spread is the design's and the blur keeps its design value.
    let at = cx(&f, 500, false);
    edit(&mut f, tx, at);
    assert_eq!(shadow(&f).spread, 3.0);
    assert_eq!(shadow(&f).blur, 4.0);
}

/// The playhead draws every absolute property its tracks key: a stroke's
/// width, a shadow's blur and the layer's visibility.
///
/// flip: `keying::pose_ops` giving `value_ops` no values → fails at "the width
/// is drawn".
#[test]
fn the_playhead_draws_widths_shadows_and_visibility() {
    let mut f = fixture();
    let (s, e) = dress(&mut f);
    let card = f.card;
    let tracks = vec![
        numbers(
            &mut f.ids,
            Property::StrokeWidth(s),
            &[(0, 2.0), (500, 6.0)],
        ),
        numbers(
            &mut f.ids,
            Property::ShadowBlur(e),
            &[(0, 4.0), (500, 16.0)],
        ),
        numbers(&mut f.ids, Property::Visible, &[(0, 1.0), (500, 0.0)]),
    ];
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks { id: card, tracks }]),
    );
    let ops = playhead_ops(&f.doc, &f.res, f.screen, 500.0);
    let width = ops.0.iter().find_map(|op| match op {
        Operation::SetStrokes { id, strokes } if *id == card => Some(strokes[0].width),
        _ => None,
    });
    assert_eq!(width, Some(6.0), "the width is drawn: {ops:?}");
    let blur = ops.0.iter().find_map(|op| match op {
        Operation::SetEffects { id, effects } if *id == card => match &effects[0].kind {
            mastik_core::effect::EffectKind::DropShadow(sh) => Some(sh.blur),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(blur, Some(16.0), "the blur is drawn");
    assert!(
        ops.0
            .iter()
            .any(|op| matches!(op, Operation::SetVisible { id, visible: false } if *id == card)),
        "hidden at the playhead"
    );
    assert!(
        playhead_ops(&f.doc, &f.res, f.screen, 0.0).0.is_empty(),
        "the design at the design time"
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

/// A key past the timeline's end is left out by the playhead as the player
/// leaves it out: at the end the layer holds the last key within it.
///
/// flip: `pose_in` posing every key → fails at "held at the last key within".
#[test]
fn the_playhead_leaves_out_a_key_past_the_end() {
    use mastik_core::motion::Timeline;
    let mut f = fixture();
    let screen = f.screen;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline {
                length_ms: 1000,
                ..Timeline::default()
            }),
        }]),
    );
    let t = numbers(
        &mut f.ids,
        Property::Y,
        &[(0, 0.0), (600, 100.0), (1500, 300.0)],
    );
    track(&mut f, t);
    let ops = playhead_ops(&f.doc, &f.res, f.screen, 1000.0);
    let Some(Operation::SetTransform { transform, .. }) = ops.0.first() else {
        panic!("a transform: {ops:?}");
    };
    assert!(
        (transform.translation().y - 130.0).abs() < 1e-6,
        "held at the last key within: {transform:?}"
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

/// A use of a main that plays as it scrolls stands where the player has it on
/// an unscrolled screen, whatever the playhead: half way through a scroll from
/// −250 to 250 px, at either playhead time; at its design when the drive names
/// a frame that does not scroll.
/// flip: `instance_ms` reading every drive on the instance's clock → fails at
/// "at the playhead's start"; `unscrolled_share` without its frame check →
/// fails at "the design".
#[test]
fn the_playhead_holds_a_scroll_driven_use_at_its_unscrolled_share() {
    use mastik_core::motion::{Drive, Timeline};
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
            frame(main, page, (600.0, 0.0), "Reveal"),
            frame(dot, main, (0.0, 0.0), "Dot"),
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTimeline {
                id: main,
                timeline: Some(Timeline {
                    length_ms: 500,
                    drive: Drive::Scroll {
                        frame: None,
                        from: -250.0,
                        to: 250.0,
                    },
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
    let shift = |f: &F, ms: f64| {
        playhead_ops(&f.doc, &f.res, f.screen, ms)
            .0
            .iter()
            .find_map(|op| match op {
                Operation::SetTransform { id, transform } if *id == copy => {
                    Some(transform.translation().x)
                }
                _ => None,
            })
    };
    assert_eq!(shift(&f, 0.0), Some(20.0), "at the playhead's start");
    assert_eq!(shift(&f, 450.0), Some(20.0), "and later");

    // Driven by a named frame that does not scroll, the use draws its design,
    // as the player draws it.
    apply(
        &mut f,
        Transaction(vec![Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                length_ms: 500,
                drive: Drive::Scroll {
                    frame: Some(dot),
                    from: -250.0,
                    to: 250.0,
                },
                ..Timeline::default()
            }),
        }]),
    );
    let s = shift(&f, 450.0);
    assert!(matches!(s, None | Some(0.0)), "the design: {s:?}");
}

/// In an instance's own view its root is drawn with the timeline around it at
/// that timeline's design time, as the rest of the canvas stands.
///
/// flip: `other_pose` neutral for the scope itself → fails at "the around side
/// is composed".
#[test]
fn an_instance_view_composes_the_root_around_side_at_its_design_time() {
    let mut f = fixture();
    let page = f.doc.pages()[0].id;
    let main = f.ids.mint();
    apply(
        &mut f,
        Transaction(vec![
            Operation::CreateNode {
                id: main,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(20.0, 20.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((600.0, 0.0))),
                name: Some("Loader".into()),
            },
            Operation::SetComponent {
                id: main,
                component: true,
            },
        ]),
    );
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    apply(&mut f, tx);
    let mut around = numbers(&mut f.ids, Property::ScaleX, &[(0, 1.5), (500, 3.0)]);
    around.value.by_parent = true;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: instance,
            tracks: vec![around],
        }]),
    );
    assert!(
        keying::is_scope(&f.doc, instance),
        "the fixture's instance is a scope"
    );
    let scale_x = playhead_ops(&f.doc, &f.res, instance, 400.0)
        .0
        .iter()
        .find_map(|op| match op {
            Operation::SetTransform { id, transform } if *id == instance => {
                Some(transform.as_coeffs()[0])
            }
            _ => None,
        });
    assert!(
        scale_x.is_some_and(|s| (s - 1.5).abs() < 1e-9),
        "the around side is composed: {scale_x:?}"
    );
}

/// The Key popover's *Time* over keys at different times takes every one to the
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
    let (tx, moved) = set_key_times(&f.doc, &f.res, &[r(yid, 400), r(xid, 600)], 800, 0).unwrap();
    apply(&mut f, tx);
    assert_eq!(key(&f, Property::Y, 800), Some(50.0), "y at 800");
    assert_eq!(key(&f, Property::X, 800), Some(10.0), "x at 800");
    assert_eq!(key(&f, Property::X, 600), None, "x left 600");
    assert_eq!(moved, vec![r(yid, 800), r(xid, 800)]);

    let (tx, moved) = set_key_times(&f.doc, &f.res, &[r(yid, 800), r(yid, 1000)], 1000, 0).unwrap();
    apply(&mut f, tx);
    assert_eq!(moved, vec![r(yid, 1000)], "one key where two landed");
    assert_eq!(key(&f, Property::Y, 800), None);
    assert_eq!(
        key(&f, Property::Y, 1000),
        Some(100.0),
        "the later key wins"
    );
}

/// Picked keys moved past either end stop as a group, keeping their spacing:
/// none is lost by landing on another picked key, none goes past the length.
///
/// flip: `move_keys` passing `delta` through unclamped → fails at "both keys
/// kept".
#[test]
fn picked_keys_move_as_a_group_within_the_timeline() {
    let mut f = fixture();
    let o = numbers(
        &mut f.ids,
        Property::Opacity,
        &[(100, 0.2), (300, 0.6), (500, 1.0)],
    );
    let (oid, card) = (o.id, f.card);
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: card,
            tracks: vec![o],
        }]),
    );
    let r = |ms| KeyRef {
        node: card,
        track: oid,
        ms,
    };
    let (tx, moved) = move_keys(&f.doc, &f.res, &[r(100), r(500)], -500, false, 0, 1000).unwrap();
    apply(&mut f, tx);
    assert_eq!(moved, vec![r(0), r(400)], "both keys kept");
    assert_eq!(key(&f, Property::Opacity, 0), Some(0.2));
    assert_eq!(key(&f, Property::Opacity, 400), Some(1.0));
    let (tx, moved) = move_keys(&f.doc, &f.res, &[r(0), r(400)], 900, false, 0, 1000).unwrap();
    apply(&mut f, tx);
    assert_eq!(moved, vec![r(600), r(1000)], "the latest stops at the end");
}

/// Onion skin takes the nearest two key times each side of the playhead, over
/// every track, nearest first, and leaves out a key at the playhead; each is
/// drawn where the timeline poses the layer then.
///
/// flip: `onion_times` taking the earliest keys before the playhead rather
/// than the nearest → fails at "nearest first".
#[test]
fn onion_skin_shows_the_nearest_keys_each_side() {
    let mut f = fixture();
    let x = numbers(
        &mut f.ids,
        Property::X,
        &[(0, 0.0), (200, 10.0), (600, 30.0)],
    );
    let y = numbers(
        &mut f.ids,
        Property::Y,
        &[(0, 0.0), (400, 20.0), (900, 0.0)],
    );
    let card = f.card;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: card,
            tracks: vec![x, y],
        }]),
    );
    let [before, after] = onion_times(&f.doc, f.screen, card, 400);
    assert_eq!(before, vec![200, 0], "nearest first");
    assert_eq!(after, vec![600, 900]);
    let at = local_at(&f.doc, &f.res, f.screen, card, 600.0).unwrap();
    let want = Vec2::new(20.0 + 30.0, 30.0 + y_at(&f, 600.0));
    assert!((at.translation() - want).hypot() < 1e-9, "{at:?}");
}

/// Onion skin's copies are the layer whole, posed at each key: its keyed
/// opacity as well as its place, faded more the farther the key, the farthest
/// first, each under the layer's parent just below it.
/// flip: `ghost_posed` ignoring the pose's opacity → fails at "the opacity
/// keyed at 600 ms".
#[test]
fn onion_skin_copies_the_layer_posed_at_each_key() {
    let mut f = fixture();
    let x = numbers(
        &mut f.ids,
        Property::X,
        &[(0, 0.0), (200, 10.0), (600, 30.0)],
    );
    let o = numbers(
        &mut f.ids,
        Property::Opacity,
        &[(0, 1.0), (200, 0.8), (600, 0.5)],
    );
    let card = f.card;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: card,
            tracks: vec![x, o],
        }]),
    );
    let ghosts = onion_ghosts(&f.doc, &f.res, f.screen, 400, &[card]);
    assert_eq!(ghosts.len(), 3, "0 and 200 ms before, 600 ms after");
    let index = f
        .doc
        .get(f.screen)
        .unwrap()
        .children()
        .iter()
        .position(|c| *c == card);
    for g in &ghosts {
        assert_eq!(
            (g.parent, Some(g.index)),
            (f.screen, index),
            "just below the card"
        );
    }
    // The farthest (0 ms) first and fainter; then the nearest each side.
    assert!(
        (ghosts[0].node.opacity - ONION_ALPHA[1]).abs() < 1e-6,
        "the farthest first, fainter: {}",
        ghosts[0].node.opacity
    );
    let after = &ghosts[2].node;
    let want = local_at(&f.doc, &f.res, f.screen, card, 600.0).unwrap();
    assert_eq!(
        after.transform, want,
        "placed where the playhead would draw it"
    );
    assert!(
        (after.opacity - 0.5 * ONION_ALPHA[0]).abs() < 1e-6,
        "the opacity keyed at 600 ms, faded: {}",
        after.opacity
    );
    let before = &ghosts[1].node;
    assert!(
        (before.opacity - 0.8 * ONION_ALPHA[0]).abs() < 1e-6,
        "{}",
        before.opacity
    );
}

/// Onion skin draws a boolean whose operand is keyed in the shape the pose
/// re-evaluates at each key, not its committed one.
///
/// flip: `ghost_posed` reading the boolean's committed outline → fails at "the
/// posed outline".
#[test]
fn onion_skin_draws_a_boolean_at_each_keys_shape() {
    use mastik_core::BoolOp;
    use mastik_core::kurbo::Shape;
    let mut f = fixture();
    let (boolean, wide) = (f.ids.mint(), f.ids.mint());
    let screen = f.screen;
    apply(
        &mut f,
        Transaction(vec![
            Operation::CreateNode {
                id: boolean,
                parent: screen,
                index: 0,
                kind: NodeKind::Boolean { op: BoolOp::Union },
                transform: Some(Affine::translate((200.0, 200.0))),
                name: Some("Shape".into()),
            },
            Operation::CreateNode {
                id: wide,
                parent: boolean,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: Some("Bar".into()),
            },
        ]),
    );
    let w = numbers(&mut f.ids, Property::Width, &[(0, 20.0), (600, 80.0)]);
    // The boolean's own keys, at the same times, are what onion skin shows.
    let x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (600, 10.0)]);
    apply(
        &mut f,
        Transaction(vec![
            Operation::SetTracks {
                id: wide,
                tracks: vec![w],
            },
            Operation::SetTracks {
                id: boolean,
                tracks: vec![x],
            },
        ]),
    );
    let committed = f.res.boolean_path(boolean).expect("fixture: evaluated");
    assert!(
        (committed.bounding_box().width() - 20.0).abs() < 1e-6,
        "fixture: committed at 20 wide"
    );
    let ghosts = onion_ghosts(&f.doc, &f.res, f.screen, 300, &[boolean]);
    assert!(!ghosts.is_empty(), "fixture: onion copies");
    let posed = ghosts.iter().any(|g| {
        g.node
            .path
            .as_ref()
            .is_some_and(|p| p.bounding_box().width() > 50.0)
    });
    assert!(posed, "the posed outline");
}

/// The Y track's value at `ms` on the fixture's card.
fn y_at(f: &F, ms: f64) -> f64 {
    value_at(&f.doc, f.screen, f.card, Property::Y, ms)
        .and_then(|v| v.number())
        .unwrap()
}

/// Picking a path keys 0% to 100% over the timeline and puts the card's pivot
/// on the path's start, where the design time stands; a turn keeps the keys
/// and the place; *None* takes the track off and leaves the card where it is.
///
/// flip: `set_path` keeping the design where it was → fails at "onto the
/// path".
#[test]
fn picking_a_path_puts_the_layer_on_it() {
    let mut f = fixture();
    let route = f.ids.mint();
    let mut path = mastik_core::kurbo::BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((200.0, 0.0));
    let screen = f.screen;
    apply(
        &mut f,
        Transaction(vec![Operation::CreateNode {
            id: route,
            parent: screen,
            index: 0,
            kind: NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: Some(Affine::translate((150.0, 200.0))),
            name: Some("Route".into()),
        }]),
    );
    assert_eq!(path_choices(&f.doc, f.screen, f.card), vec![route]);
    let (card, c) = (f.card, cx(&f, 0, false));
    let tx = set_path(&f.doc, &f.res, &mut f.ids, c, card, Some((route, false))).expect("a path");
    apply(&mut f, tx);
    let pivot = f.doc.get(card).unwrap().transform() * Point::new(50.0, 25.0);
    assert!(
        (pivot - Point::new(150.0, 200.0)).hypot() < 1e-6,
        "onto the path: {pivot:?}"
    );
    let t = path_track(&f.doc, f.screen, card).expect("a path track");
    let keys: Vec<(u32, f64)> = t
        .keys
        .iter()
        .map(|k| (k.ms, k.value.number().unwrap()))
        .collect();
    assert_eq!(keys, vec![(0, 0.0), (1000, 1.0)]);

    let placed = f.doc.get(card).unwrap().transform();
    let tx = set_path(&f.doc, &f.res, &mut f.ids, c, card, Some((route, true))).expect("a turn");
    apply(&mut f, tx);
    let turned = path_track(&f.doc, f.screen, card).unwrap();
    assert_eq!(turned.property.path(), Some((route, true)));
    assert_eq!(turned.keys, t.keys, "the keys kept");
    assert_eq!(f.doc.get(card).unwrap().transform(), placed);

    let tx = set_path(&f.doc, &f.res, &mut f.ids, c, card, None).expect("off");
    apply(&mut f, tx);
    assert!(path_track(&f.doc, f.screen, card).is_none());
    assert_eq!(f.doc.get(card).unwrap().transform(), placed);
}

/// Under a scroll the panel reads a place in px of the scroller's offset and
/// snaps to a whole px of the range; in view, a percent and a whole percent;
/// over time, seconds and the fps grid.
///
/// flip: `panel::place` laying the range over `to` alone, without `from` →
/// fails at "half way through 100–500".
#[test]
fn a_scroll_drive_reads_in_px_and_snaps_to_whole_ones() {
    use mastik_core::motion::{Drive, Timeline, ViewRange};
    use panel::{grid_ms, place};
    let scroll = Timeline {
        length_ms: 2000,
        drive: Drive::Scroll {
            frame: None,
            from: 100.0,
            to: 500.0,
        },
        ..Timeline::default()
    };
    assert_eq!(place(&scroll, 1000.0), "300 px", "half way through 100–500");
    assert_eq!(grid_ms(&scroll), Some(5.0), "one px of 400 over 2 s");
    let view = Timeline {
        drive: Drive::View(ViewRange::Cover),
        ..scroll
    };
    assert_eq!(place(&view, 500.0), "25 %");
    assert_eq!(grid_ms(&view), Some(20.0));
    let time = Timeline {
        drive: Drive::Time,
        ..scroll
    };
    assert_eq!(place(&time, 500.0), "0.50 s");
    assert_eq!(grid_ms(&time), Some(1000.0 / 60.0));
}

/// The canvas's view box under a scroll drive: on a scrolling frame, the
/// frame's own size at the playhead's offset; on the screen's own scroll, the
/// device's height, turned under landscape; none over time or on a main's
/// nearest scroller.
///
/// flip: `scroll_view` laying the offset over `to` alone, without `from` →
/// fails at "half way through 100–300".
#[test]
fn the_view_box_stands_at_the_playheads_offset() {
    use mastik_core::motion::{Drive, Timeline};
    use mastik_core::prototype::{LayerPlay, PagePlay, ScrollAxis};
    let mut f = fixture();
    let (card, screen) = (f.card, f.screen);
    let drive = |frame| Operation::SetTimeline {
        id: screen,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame,
                from: 100.0,
                to: 300.0,
            },
            ..Timeline::default()
        }),
    };
    let tx = Transaction(vec![
        Operation::SetPlay {
            id: card,
            play: LayerPlay {
                scroll: ScrollAxis::Vertical,
                ..LayerPlay::default()
            },
        },
        drive(Some(card)),
    ]);
    apply(&mut f, tx);
    assert_eq!(
        scroll_view(&f.doc, screen, 500.0),
        Some((card, Rect::new(0.0, 200.0, 100.0, 250.0))),
        "half way through 100–300, the card's own height"
    );
    apply(&mut f, Transaction(vec![drive(None)]));
    assert_eq!(
        scroll_view(&f.doc, screen, 1000.0),
        Some((screen, Rect::new(0.0, 300.0, 400.0, 700.0))),
        "no device: the screen's own height"
    );
    let page = f.doc.first_page();
    let device = |landscape| Operation::SetPagePlay {
        id: page,
        play: PagePlay {
            device: Some("iPhone 16e".into()),
            landscape,
            ..PagePlay::default()
        },
    };
    apply(&mut f, Transaction(vec![device(false)]));
    assert_eq!(
        scroll_view(&f.doc, screen, 0.0).map(|(_, r)| r.height()),
        Some(844.0)
    );
    apply(&mut f, Transaction(vec![device(true)]));
    assert_eq!(
        scroll_view(&f.doc, screen, 0.0).map(|(_, r)| r.height()),
        Some(390.0),
        "turned"
    );
    apply(
        &mut f,
        Transaction(vec![Operation::SetComponent {
            id: screen,
            component: true,
        }]),
    );
    assert_eq!(scroll_view(&f.doc, screen, 0.0), None, "each use's own");
    apply(
        &mut f,
        Transaction(vec![Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline::default()),
        }]),
    );
    assert_eq!(scroll_view(&f.doc, screen, 0.0), None, "over time");
}

/// `t` with every key eased linearly.
fn linear(mut t: Keyed<Track>) -> Keyed<Track> {
    for k in &mut t.value.keys {
        k.ease = Ease::Curve(mastik_core::prototype::Easing::Linear);
    }
    t
}

/// The fixture's screen given a one-second timeline designed at its end.
fn designed_at_end(f: &mut F) {
    let screen = f.screen;
    apply(
        f,
        Transaction(vec![Operation::SetTimeline {
            id: screen,
            timeline: Some(mastik_core::motion::Timeline {
                length_ms: 1000,
                design_ms: 1000,
                ..Default::default()
            }),
        }]),
    );
}

/// `cx` with the design time the screen's timeline has.
fn cx_designed(f: &F, at: u32, auto_key: bool) -> Ctx {
    Ctx {
        design_ms: keying::timeline_of(&f.doc, f.screen).design_ms,
        ..cx(f, at, auto_key)
    }
}

/// A 200-px horizontal path *Route* on the screen, starting at (150, 200).
fn route(f: &mut F) -> NodeId {
    let route = f.ids.mint();
    let mut path = mastik_core::kurbo::BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((200.0, 0.0));
    let screen = f.screen;
    apply(
        f,
        Transaction(vec![Operation::CreateNode {
            id: route,
            parent: screen,
            index: 0,
            kind: NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: Some(Affine::translate((150.0, 200.0))),
            name: Some("Route".into()),
        }]),
    );
    route
}

/// A 20×20 main *Dot* off the screen whose root keys `tracks` on its own
/// one-second timeline, and its instance on the screen, answered.
fn instance_keyed(f: &mut F, tracks: Vec<Keyed<Track>>) -> NodeId {
    let page = f.doc.pages()[0].id;
    let main = f.ids.mint();
    apply(
        f,
        Transaction(vec![
            Operation::CreateNode {
                id: main,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(20.0, 20.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((600.0, 0.0))),
                name: Some("Dot".into()),
            },
            Operation::SetComponent {
                id: main,
                component: true,
            },
            Operation::SetTracks { id: main, tracks },
        ]),
    );
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    apply(f, tx);
    instance
}

/// A key past the timeline's end moves neither a settled main's instances nor
/// the value the fields and key toggle read: neither plays.
///
/// flip: `carried_to_instances` sampling the whole track → fails at "the
/// instance stays"; `value_at` sampling the whole track → fails at "the shown
/// value".
#[test]
fn a_key_past_the_end_moves_no_instance_and_shows_nothing() {
    let mut f = fixture();
    let x = linear(numbers(
        &mut f.ids,
        Property::X,
        &[(0, -40.0), (800, 0.0), (1500, 30.0)],
    ));
    let instance = instance_keyed(&mut f, vec![x.clone()]);
    let page = f.doc.pages()[0].id;
    let main = (f.doc.get(page).unwrap().children().iter().copied())
        .find(|&c| f.doc.get(c).is_some_and(|n| n.component()))
        .expect("the main");
    apply(
        &mut f,
        Transaction(vec![Operation::SetTimeline {
            id: main,
            timeline: Some(mastik_core::motion::Timeline {
                length_ms: 1000,
                design_ms: 1000,
                ..Default::default()
            }),
        }]),
    );
    let ops = settled(&f.doc, &f.res, main, vec![x], 1000, false).unwrap();
    assert!(
        !ops.iter()
            .any(|o| matches!(o, Operation::SetTransform { id, .. } if *id == instance)),
        "the instance stays: {ops:?}"
    );

    designed_at_end(&mut f);
    let t = linear(numbers(&mut f.ids, Property::X, &[(0, 0.0), (1500, 150.0)]));
    track(&mut f, t);
    let shown = value_at(&f.doc, f.screen, f.card, Property::X, 500.0).and_then(|v| v.number());
    assert_eq!(shown, Some(0.0), "the shown value");
}

/// The key at `ms` of `id`'s track of `p` on side `by_parent`.
fn side_key(f: &F, id: NodeId, p: Property, by_parent: bool, ms: u32) -> Option<f64> {
    let n = f.doc.get(id).unwrap();
    let t = n
        .tracks()
        .iter()
        .find(|t| t.property == p && t.by_parent == by_parent)?;
    t.key_at(ms)?.value.number()
}

/// On a timeline designed at its end, Auto-key's new track takes its first key
/// at the design time, 1000 ms, and the design keeps its opacity.
///
/// flip: `rewrite`'s field branch giving `set_key` 0 for the design time → fails
/// at "the design's key at the design time".
#[test]
fn auto_key_on_a_timeline_designed_at_its_end_keys_the_design_there() {
    let mut f = fixture();
    designed_at_end(&mut f);
    let (card, at) = (f.card, cx_designed(&f, 300, true));
    assert_eq!(at.design_ms, 1000, "fixture: designed at the end");
    edit(
        &mut f,
        Transaction(vec![Operation::SetOpacity {
            id: card,
            opacity: 0.25,
        }]),
        at,
    );
    assert_eq!(
        key(&f, Property::Opacity, 1000),
        Some(1.0),
        "the design's key at the design time"
    );
    assert_eq!(key(&f, Property::Opacity, 300), Some(0.25));
    assert_eq!(key(&f, Property::Opacity, 0), None);
    assert_eq!(f.doc.get(card).unwrap().opacity(), 1.0, "the design stays");
}

/// A length short of the design time takes the design time to its end and
/// re-derives the stored design there in the same step, read on the new length
/// (a key past it never plays); a scale off 100% there is refused, as moving the
/// design time is.
///
/// flip: `timeline_change` writing the timeline alone → fails at "the design
/// follows the design time"; `retimed` settling on the old length → fails there
/// too (0.833, interpolated toward the dropped key).
#[test]
fn a_length_short_of_the_design_time_rederives_the_design() {
    let mut f = fixture();
    designed_at_end(&mut f);
    let t = linear(numbers(
        &mut f.ids,
        Property::Opacity,
        &[(0, 0.0), (400, 0.8), (1000, 1.0)],
    ));
    track(&mut f, t);
    let short = mastik_core::motion::Timeline {
        length_ms: 500,
        design_ms: 500,
        ..keying::timeline_of(&f.doc, f.screen)
    };
    let tx = timeline_change(&f.doc, &f.res, f.screen, short).unwrap();
    apply(&mut f, tx);
    let o = f.doc.get(f.card).unwrap().opacity();
    assert!(
        (o - 0.8).abs() < 1e-6,
        "the design follows the design time: {o}"
    );
    assert_eq!(keying::timeline_of(&f.doc, f.screen).design_ms, 500);

    let mut f = fixture();
    designed_at_end(&mut f);
    let t = linear(numbers(
        &mut f.ids,
        Property::ScaleX,
        &[(0, 0.5), (1000, 1.0)],
    ));
    track(&mut f, t);
    let short = mastik_core::motion::Timeline {
        length_ms: 500,
        design_ms: 500,
        ..keying::timeline_of(&f.doc, f.screen)
    };
    assert!(
        timeline_change(&f.doc, &f.res, f.screen, short).is_err(),
        "a scale off 100% refused"
    );
}

/// On a timeline designed at its end, a move at the playhead keys the keyed x
/// there and keeps the track zero at 1000 ms; Auto-key's new y track takes its
/// zero key at 1000 ms too. The design does not move.
///
/// flip: `rewrite` normalizing at 0 rather than `cx.design_ms` → fails at "x
/// keyed at 300"; its transform branch giving `set_key` 0 for the design time
/// → fails at "y zero at the design time".
#[test]
fn a_move_on_a_timeline_designed_at_its_end_keeps_the_tracks_zero_there() {
    let mut f = fixture();
    designed_at_end(&mut f);
    let t = numbers(&mut f.ids, Property::X, &[(0, -40.0), (1000, 0.0)]);
    track(&mut f, t);
    let before = value_at(&f.doc, f.screen, f.card, Property::X, 300.0)
        .and_then(|v| v.number())
        .unwrap();
    let moved = Affine::translate((10.0, 5.0)) * f.doc.get(f.card).unwrap().transform();
    let (card, at) = (f.card, cx_designed(&f, 300, true));
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: moved,
        }]),
        at,
    );
    let x = key(&f, Property::X, 300).unwrap();
    assert!((x - before - 10.0).abs() < 1e-6, "x keyed at 300: {x}");
    assert!(
        key(&f, Property::X, 1000).unwrap().abs() < 1e-9,
        "x zero at the design time"
    );
    assert_eq!(
        key(&f, Property::Y, 1000),
        Some(0.0),
        "y zero at the design time"
    );
    assert_eq!(key(&f, Property::Y, 300), Some(5.0));
    let tr = translation(&f);
    assert!(
        (tr - Vec2::new(20.0, 30.0)).hypot() < 1e-6,
        "the design stays: {tr:?}"
    );
}

/// On a timeline designed at its end, picking a path puts the card's pivot on
/// the path's end, where the design time stands on it.
///
/// flip: `set_path` reading the distance at 0 rather than `cx.design_ms` →
/// fails at "on the path's end".
#[test]
fn a_path_on_a_timeline_designed_at_its_end_puts_the_pivot_on_its_end() {
    let mut f = fixture();
    designed_at_end(&mut f);
    let route = route(&mut f);
    let (card, c) = (f.card, cx_designed(&f, 0, false));
    let tx = set_path(&f.doc, &f.res, &mut f.ids, c, card, Some((route, false))).expect("a path");
    apply(&mut f, tx);
    let pivot = f.doc.get(card).unwrap().transform() * Point::new(50.0, 25.0);
    assert!(
        (pivot - Point::new(350.0, 200.0)).hypot() < 1e-6,
        "on the path's end: {pivot:?}"
    );
}

/// A turn at the playhead keys the rotation past a whole turn when the track
/// holds one, and a move of that turned layer keys x and leaves the rotation's
/// key alone, though the drawn angle reads −10°.
///
/// flip: `nearest_turn` answering `deg` → fails at "keyed past a whole turn".
#[test]
fn a_turn_at_the_playhead_keeps_the_tracks_whole_turns() {
    let mut f = fixture();
    let card = f.card;
    let tracks = vec![
        numbers(&mut f.ids, Property::Rotation, &[(0, 0.0), (500, 350.0)]),
        numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 0.0)]),
    ];
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks { id: card, tracks }]),
    );
    let design = f.doc.get(card).unwrap().transform();
    // The card's pivot, its centre, where the design and the playhead draw it.
    let centre = design * Point::new(50.0, 25.0);
    let turned = Affine::rotate_about(20f64.to_radians(), centre) * design;
    let at = cx(&f, 500, false);
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: turned,
        }]),
        at,
    );
    let r = key(&f, Property::Rotation, 500).unwrap();
    assert!((r - 370.0).abs() < 1e-6, "keyed past a whole turn: {r}");
    let tr = f.doc.get(card).unwrap().transform();
    assert!(
        tr.as_coeffs()
            .iter()
            .zip(design.as_coeffs())
            .all(|(a, b)| (a - b).abs() < 1e-6),
        "the design stays: {tr:?}"
    );

    // Back to 350 at 500, then a move there.
    let tracks = vec![
        numbers(&mut f.ids, Property::Rotation, &[(0, 0.0), (500, 350.0)]),
        numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 0.0)]),
    ];
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks { id: card, tracks }]),
    );
    let at = cx(&f, 500, false);
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: Affine::translate((10.0, 0.0)) * design,
        }]),
        at,
    );
    let r = key(&f, Property::Rotation, 500).unwrap();
    assert!((r - 350.0).abs() < 1e-6, "the turn stays 350: {r}");
    let x = key(&f, Property::X, 500).unwrap();
    assert!((x - 10.0).abs() < 1e-6, "x keyed: {x}");
}

/// A move at the playhead of a layer whose design is turned 30° and stretched
/// keys x alone and keeps the design's shape.
///
/// flip: `rewrite`'s `rest` with its two factors swapped → fails at "the design
/// keeps its shape".
#[test]
fn a_move_of_a_turned_and_stretched_layer_keeps_its_shape() {
    let mut f = fixture();
    let card = f.card;
    let design = Affine::translate((20.0, 30.0))
        * Affine::rotate(30f64.to_radians())
        * Affine::scale_non_uniform(2.0, 1.0);
    apply(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: design,
        }]),
    );
    let t = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 0.0)]);
    track(&mut f, t);
    let at = cx(&f, 500, false);
    let keyed = edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: Affine::translate((10.0, 0.0)) * design,
        }]),
        at,
    );
    assert_eq!(keyed, vec![(card, Property::X)]);
    assert!((key(&f, Property::X, 500).unwrap() - 10.0).abs() < 1e-6);
    let tr = f.doc.get(card).unwrap().transform();
    assert!(
        tr.as_coeffs()
            .iter()
            .zip(design.as_coeffs())
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "the design keeps its shape: {tr:?}"
    );
}

/// Clearing one track's key leaves another track's key at the same time.
///
/// flip: `clear_keys` matching a key by layer and time alone → fails at "y
/// keeps its key at 500".
#[test]
fn clearing_one_tracks_key_leaves_the_others_at_that_time() {
    let mut f = fixture();
    let card = f.card;
    let x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    let y = numbers(&mut f.ids, Property::Y, &[(0, 0.0), (500, 40.0)]);
    let xid = x.id;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: card,
            tracks: vec![x, y],
        }]),
    );
    let pick = [KeyRef {
        node: card,
        track: xid,
        ms: 500,
    }];
    let tx = clear_keys(&f.doc, &f.res, &pick, 0).unwrap();
    apply(&mut f, tx);
    assert_eq!(key(&f, Property::X, 500), None, "x's key cleared");
    assert_eq!(
        key(&f, Property::Y, 500),
        Some(40.0),
        "y keeps its key at 500"
    );
}

/// Clearing an instance root's around-side key settles that side against its
/// own timeline: the key left is re-zeroed and the design takes its offset.
///
/// flip: `side_of` answering `false` → fails at "the around side re-zeroed".
#[test]
fn clearing_an_instance_roots_around_key_settles_its_own_side() {
    let mut f = fixture();
    let instance = instance_keyed(&mut f, Vec::new());
    let mut around = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    around.value.by_parent = true;
    let item = around.id;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: instance,
            tracks: vec![around],
        }]),
    );
    let was = f.doc.get(instance).unwrap().transform().translation();
    let pick = [KeyRef {
        node: instance,
        track: item,
        ms: 0,
    }];
    let tx = clear_keys(&f.doc, &f.res, &pick, 0).unwrap();
    apply(&mut f, tx);
    assert_eq!(
        side_key(&f, instance, Property::X, true, 500),
        Some(0.0),
        "the around side re-zeroed"
    );
    let now = f.doc.get(instance).unwrap().transform().translation();
    assert!((now.x - was.x - 40.0).abs() < 1e-6, "{was:?} → {now:?}");
}

/// A move at the playhead of an instance whose main flips it there keys no
/// scale: the drawn −1 over the main's −1 is the own side's 1.
///
/// flip: `rewrite_transform` dividing by the other side's scale held to at
/// least 1e-9 → fails at "no scale keyed".
#[test]
fn a_move_of_an_instance_its_main_flips_keys_no_scale() {
    let mut f = fixture();
    let flip = linear(numbers(
        &mut f.ids,
        Property::ScaleX,
        &[(0, 1.0), (500, -1.0)],
    ));
    let instance = instance_keyed(&mut f, vec![flip]);
    let at = cx(&f, 500, true);
    let design = f.doc.get(instance).unwrap().transform();
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: instance,
            transform: Affine::translate((10.0, 0.0)) * design,
        }]),
        at,
    );
    let s = side_key(&f, instance, Property::ScaleX, true, 500);
    assert!(
        s.is_none_or(|s| (s - 1.0).abs() < 1e-6),
        "no scale keyed: {s:?}"
    );
}

/// Clearing, moving, retiming or toggling off a key so a laid-out layer's x is
/// off 0 at the design time is refused with the layer named, as moving the
/// design time is: its layout keeps no design offset, so settling would lose
/// the motion.
///
/// flip: `settle_checked` asking no track → fails at "clear refused";
/// `toggle_key` settling with `settle_node` → fails at "toggle refused".
#[test]
fn a_key_edit_that_leaves_a_laid_out_offset_is_refused() {
    use mastik_core::container::{Display, Flex, FlexDirection};
    let mut f = fixture();
    let card = f.card;
    let arrow = f.ids.mint();
    let x = numbers(&mut f.ids, Property::X, &[(0, 0.0), (1000, 100.0)]);
    let xid = x.id;
    apply(
        &mut f,
        Transaction(vec![
            Operation::CreateNode {
                id: arrow,
                parent: card,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(20.0, 20.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Arrow".into()),
            },
            Operation::SetDisplay {
                id: card,
                display: Some(Display::Flex(Flex {
                    direction: FlexDirection::Row,
                    ..Default::default()
                })),
            },
            Operation::SetTracks {
                id: arrow,
                tracks: vec![x],
            },
        ]),
    );
    let r = |ms| KeyRef {
        node: arrow,
        track: xid,
        ms,
    };
    let why = clear_keys(&f.doc, &f.res, &[r(0)], 0).expect_err("clear refused");
    assert!(why.contains("“Arrow”"), "{why}");
    move_keys(&f.doc, &f.res, &[r(1000)], -1000, false, 0, 1000).expect_err("move refused");
    set_key_times(&f.doc, &f.res, &[r(1000)], 0, 0).expect_err("time refused");
    let at_design = cx(&f, 0, false);
    toggle_key(&f.doc, &f.res, &mut f.ids, at_design, arrow, Property::X)
        .expect("a toggle")
        .expect_err("toggle refused");
    assert!(
        clear_keys(&f.doc, &f.res, &[r(1000)], 0).is_ok(),
        "a key off the design time clears"
    );
}

/// `F6` keys every track of the scope's side at the playhead with the value it
/// shows there, and nothing on an instance root's main side or on a layer off
/// the scope.
///
/// flip: `key_tracks` sampling at the design time → fails at "x keyed with what
/// it shows"; dropping its side filter → fails at "the main's side untouched".
#[test]
fn f6_keys_the_scopes_tracks_with_what_they_show() {
    let mut f = fixture();
    let t = linear(numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]));
    track(&mut f, t);
    let tx = key_tracks(&f.doc, &f.res, cx(&f, 250, false), &[f.card]).unwrap();
    apply(&mut f, tx);
    let x = key(&f, Property::X, 250);
    assert!(
        x.is_some_and(|x| (x - 20.0).abs() < 1e-9),
        "x keyed with what it shows: {x:?}"
    );

    let main_x = linear(numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]));
    let instance = instance_keyed(&mut f, vec![main_x]);
    let mut tracks = f.doc.get(instance).unwrap().tracks().to_vec();
    let mut around = linear(numbers(&mut f.ids, Property::Y, &[(0, 0.0), (500, 10.0)]));
    around.value.by_parent = true;
    tracks.push(around);
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: instance,
            tracks,
        }]),
    );
    let tx = key_tracks(&f.doc, &f.res, cx(&f, 250, false), &[instance]).unwrap();
    apply(&mut f, tx);
    assert!(
        side_key(&f, instance, Property::Y, true, 250).is_some(),
        "the around side keyed"
    );
    assert_eq!(
        side_key(&f, instance, Property::X, false, 250),
        None,
        "the main's side untouched"
    );

    // A layer on another screen keys on a timeline the panel does not show.
    let page = f.doc.pages()[0].id;
    let (other, dot) = (f.ids.mint(), f.ids.mint());
    let frame = |id, parent, at: (f64, f64)| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(20.0, 20.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: None,
    };
    let t = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    apply(
        &mut f,
        Transaction(vec![
            frame(other, page, (0.0, 900.0)),
            frame(dot, other, (0.0, 0.0)),
            Operation::SetTracks {
                id: dot,
                tracks: vec![t],
            },
        ]),
    );
    let tx = key_tracks(&f.doc, &f.res, cx(&f, 250, false), &[dot]).unwrap();
    assert!(tx.0.is_empty(), "nothing off the scope: {tx:?}");
}

/// `F6` over a track with a key past the timeline's end keys what the canvas
/// draws, the played keys' value, not the way to the unplayed key.
///
/// flip: `key_tracks` sampling the raw track → fails at "the shown value".
#[test]
fn f6_keys_the_shown_value_past_a_key_beyond_the_end() {
    let mut f = fixture();
    let t = linear(numbers(&mut f.ids, Property::X, &[(0, 0.0), (1500, 150.0)]));
    track(&mut f, t);
    let shown = value_at(&f.doc, f.screen, f.card, Property::X, 500.0).and_then(|v| v.number());
    assert_eq!(shown, Some(0.0), "fixture: the canvas draws 0 at 500");
    let tx = key_tracks(&f.doc, &f.res, cx(&f, 500, false), &[f.card]).unwrap();
    apply(&mut f, tx);
    assert_eq!(key(&f, Property::X, 500), Some(0.0), "the shown value");
}

/// An Alt-drag copies a key: the moved one stays where it was and its copy
/// lands at the new time with its value.
///
/// flip: `shift_keys` ignoring `copy` → fails at "the key stays and a copy
/// lands".
#[test]
fn alt_dragging_a_key_copies_it() {
    let mut f = fixture();
    let t = numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 40.0)]);
    let (item, card) = (t.id, f.card);
    track(&mut f, t);
    let r = |ms| KeyRef {
        node: card,
        track: item,
        ms,
    };
    let (tx, moved) = move_keys(&f.doc, &f.res, &[r(500)], 100, true, 0, 1000).unwrap();
    apply(&mut f, tx);
    let keys: Vec<(u32, f64)> = f.doc.get(card).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| (k.ms, k.value.number().unwrap()))
        .collect();
    assert_eq!(
        keys,
        vec![(0, 0.0), (500, 40.0), (600, 40.0)],
        "the key stays and a copy lands"
    );
    assert_eq!(moved, vec![r(600)], "the copy is picked");
}

/// A key moved onto an unpicked key of its track takes its place with its own
/// value, and leaves its old time.
///
/// flip: `shift_keys`' `!copy` arm inverted → fails at "one key at 300, the
/// moved one's".
#[test]
fn a_moved_key_landing_on_another_takes_its_place() {
    let mut f = fixture();
    let t = numbers(
        &mut f.ids,
        Property::X,
        &[(0, 0.0), (300, 10.0), (500, 40.0)],
    );
    let (item, card) = (t.id, f.card);
    track(&mut f, t);
    let pick = [KeyRef {
        node: card,
        track: item,
        ms: 500,
    }];
    let (tx, _) = move_keys(&f.doc, &f.res, &pick, -200, false, 0, 1000).unwrap();
    apply(&mut f, tx);
    let keys: Vec<(u32, f64)> = f.doc.get(card).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| (k.ms, k.value.number().unwrap()))
        .collect();
    assert_eq!(
        keys,
        vec![(0, 0.0), (300, 40.0)],
        "one key at 300, the moved one's"
    );
}

/// A turn at the playhead of a layer on a path (which keys no rotation) is read
/// about where the path draws it: x keeps its key and the design turns about
/// its own pivot. (A plain move would not tell: the path's part cancels out of
/// a translation.)
///
/// flip: `rewrite` leaving `along` out of the other pose → fails at "x keeps
/// its key".
#[test]
fn a_turn_on_a_path_is_read_where_the_path_draws_the_layer() {
    let mut f = fixture();
    let route = route(&mut f);
    let (card, c) = (f.card, cx(&f, 0, false));
    let tx = set_path(&f.doc, &f.res, &mut f.ids, c, card, Some((route, false))).expect("a path");
    apply(&mut f, tx);
    let mut tracks = f.doc.get(card).unwrap().tracks().to_vec();
    tracks.push(numbers(&mut f.ids, Property::X, &[(0, 0.0), (500, 0.0)]));
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks { id: card, tracks }]),
    );
    let design = f.doc.get(card).unwrap().transform();
    // The canvas turns the layer about its pivot where the playhead draws it.
    let drawn = local_at(&f.doc, &f.res, f.screen, card, 500.0).unwrap();
    let centre = drawn * Point::new(50.0, 25.0);
    let design_centre = design * Point::new(50.0, 25.0);
    assert!(
        (centre - design_centre).hypot() > 10.0,
        "fixture: the path moves the layer by 500 ms: {centre:?}"
    );
    let at = cx(&f, 500, false);
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: card,
            transform: Affine::rotate_about(20f64.to_radians(), centre) * design,
        }]),
        at,
    );
    let x = key(&f, Property::X, 500).unwrap();
    assert!(x.abs() < 1e-6, "x keeps its key: {x}");
    let now = f.doc.get(card).unwrap().transform();
    let angle = Orientation::of(now).angle.to_degrees();
    assert!((angle - 20.0).abs() < 1e-6, "the design turned: {angle}");
    let pivot = now * Point::new(50.0, 25.0);
    assert!(
        (pivot - design_centre).hypot() < 1e-6,
        "about its own pivot: {pivot:?}"
    );
}

/// An instance root whose main fades it to half and scales it twice by the
/// playhead: an opacity edit there keys the screen's factor of what is drawn, a
/// resize keys the screen's scale over the main's, and a visibility the main
/// keys is left to the main.
///
/// flip: `rewrite` dropping the opacity factor → fails at "opacity keyed as the
/// screen's factor"; dropping the divide by `other.scale` → fails at "scale
/// keyed as the screen's factor"; dropping `theirs` → fails at "the main's
/// visibility is left to it".
#[test]
fn an_edit_of_an_instance_root_keys_the_screens_part_of_what_is_drawn() {
    let mut f = fixture();
    let main = vec![
        linear(numbers(
            &mut f.ids,
            Property::Opacity,
            &[(0, 1.0), (500, 0.5)],
        )),
        linear(numbers(
            &mut f.ids,
            Property::ScaleX,
            &[(0, 1.0), (500, 2.0)],
        )),
        linear(numbers(
            &mut f.ids,
            Property::ScaleY,
            &[(0, 1.0), (500, 2.0)],
        )),
        numbers(&mut f.ids, Property::Visible, &[(0, 1.0), (500, 0.0)]),
    ];
    let instance = instance_keyed(&mut f, main);
    let at = cx(&f, 500, true);
    edit(
        &mut f,
        Transaction(vec![Operation::SetOpacity {
            id: instance,
            opacity: 0.4,
        }]),
        at,
    );
    let o = side_key(&f, instance, Property::Opacity, true, 500);
    assert!(
        o.is_some_and(|o| (o - 0.8).abs() < 1e-6),
        "opacity keyed as the screen's factor: {o:?}"
    );

    let design = f.doc.get(instance).unwrap().transform();
    let c = design * keying::pivot_of(&f.doc, &f.res, instance);
    let grown = Affine::translate(c.to_vec2())
        * Affine::scale(1.5)
        * Affine::translate(-c.to_vec2())
        * design;
    edit(
        &mut f,
        Transaction(vec![Operation::SetTransform {
            id: instance,
            transform: grown,
        }]),
        at,
    );
    let s = side_key(&f, instance, Property::ScaleX, true, 500);
    assert!(
        s.is_some_and(|s| (s - 1.5).abs() < 1e-6),
        "scale keyed as the screen's factor: {s:?}"
    );

    // Read before it is applied: the document refuses a property keyed by both
    // owners, so a rewrite that keyed it would fail to commit rather than land.
    let tx = Transaction(vec![Operation::SetVisible {
        id: instance,
        visible: true,
    }]);
    let rw = rewrite(&f.doc, &f.res, &mut f.ids, tx, at);
    let keys_visible = rw.tx.0.iter().any(|op| match op {
        Operation::SetTracks { tracks, .. } => tracks
            .iter()
            .any(|t| t.by_parent && t.property == Property::Visible),
        _ => false,
    });
    assert!(!keys_visible, "the main's visibility is left to it");
    assert!(rw.keyed.is_empty());
}

/// With Auto-key on and the playhead at the design time, an edit changes the
/// design and makes no track.
///
/// flip: `new_tracks_allowed` ignoring the design time → fails at "no track at
/// the design time".
#[test]
fn auto_key_at_the_design_time_makes_no_track() {
    let mut f = fixture();
    let (card, at) = (f.card, cx(&f, 0, true));
    let moved = Affine::translate((10.0, 0.0)) * f.doc.get(card).unwrap().transform();
    let keyed = edit(
        &mut f,
        Transaction(vec![
            Operation::SetOpacity {
                id: card,
                opacity: 0.25,
            },
            Operation::SetTransform {
                id: card,
                transform: moved,
            },
        ]),
        at,
    );
    let n = f.doc.get(card).unwrap();
    assert_eq!(n.opacity(), 0.25, "the design takes the edit");
    assert_eq!(n.transform(), moved);
    assert!(n.tracks().is_empty(), "no track at the design time");
    assert!(keyed.is_empty());
}

/// A key edit's step names the layer and its property for one property, the
/// layer alone for several of its properties, and a count for several layers.
///
/// flip: `step_name` counting layers without `dedup` → fails at "one layer's
/// two properties".
#[test]
fn a_key_edits_step_names_one_property_one_layer_or_a_count() {
    let mut f = fixture();
    let card = f.card;
    let design = f.doc.get(card).unwrap().transform();
    let at = Ctx {
        resize_scale: false,
        ..cx(&f, 500, true)
    };
    // The left edge's resize: width and x keyed on the card.
    let keyed = edit(
        &mut f,
        Transaction(vec![
            Operation::SetGeometry {
                id: card,
                geometry: GeometryPatch::Size(Size::new(200.0, 50.0)),
            },
            Operation::SetTransform {
                id: card,
                transform: Affine::translate((-100.0, 0.0)) * design,
            },
        ]),
        at,
    );
    assert_eq!(keyed.len(), 2, "fixture: two properties keyed: {keyed:?}");
    assert_eq!(
        step_name(&f.doc, &keyed).as_deref(),
        Some("Key Card"),
        "one layer's two properties"
    );
    assert_eq!(
        step_name(&f.doc, &[(card, Property::X)]).as_deref(),
        Some("Key Card x")
    );
    assert_eq!(
        step_name(&f.doc, &[(card, Property::X), (f.screen, Property::X)]).as_deref(),
        Some("Key 2 layers")
    );
    assert_eq!(step_name(&f.doc, &[]), None);
}

/// A main *Loader* whose *Dot* moves x by 40 over its 500-ms timeline, designed
/// at its end so the dot's track runs −40 → 0; answers the main.
fn loader_designed_at_end(f: &mut F) -> NodeId {
    use mastik_core::motion::Timeline;
    let page = f.doc.pages()[0].id;
    let (main, dot) = (f.ids.mint(), f.ids.mint());
    let frame = |id, parent, at: (f64, f64), name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(20.0, 20.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    };
    let x = linear(numbers(&mut f.ids, Property::X, &[(0, -40.0), (500, 0.0)]));
    apply(
        f,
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
                    design_ms: 500,
                    ..Timeline::default()
                }),
            },
            Operation::SetTracks {
                id: dot,
                tracks: vec![x],
            },
        ]),
    );
    main
}

/// The x the playhead's layer draws `id` at, at `ms` on the screen's timeline.
fn drawn_x_at(f: &F, id: NodeId, ms: f64) -> Option<f64> {
    playhead_ops(&f.doc, &f.res, f.screen, ms)
        .0
        .iter()
        .find_map(|op| match op {
            Operation::SetTransform { id: i, transform } if *i == id => {
                Some(transform.translation().x)
            }
            _ => None,
        })
}

/// A nested instance whose ends show the design draws its design while still in
/// its delay, not its first key.
///
/// flip: `instance_ms` answering 0 before the delay → fails at "the design
/// during the delay".
#[test]
fn a_nested_instance_in_its_delay_draws_its_design() {
    use mastik_core::motion::{Ends, InstanceClock};
    let mut f = fixture();
    let main = loader_designed_at_end(&mut f);
    let (tx, instance) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, main, f.screen, None).unwrap();
    apply(&mut f, tx);
    let copy = f.doc.get(instance).unwrap().children()[0];
    apply(
        &mut f,
        Transaction(vec![Operation::SetClock {
            id: instance,
            clock: InstanceClock {
                delay_ms: Some(125),
                ends: Some(Ends::Design),
                ..InstanceClock::default()
            },
        }]),
    );
    assert_eq!(
        drawn_x_at(&f, copy, 100.0),
        None,
        "the design during the delay"
    );
    assert_eq!(
        drawn_x_at(&f, copy, 375.0),
        Some(-20.0),
        "fixture: posed after it"
    );
}

/// An instance inside an instance plays its own tracks from the outer main's
/// timeline on the outer instance's clock, which its delay puts behind the
/// screen's playhead.
///
/// flip: `playhead_ops` posing a nested instance root's own tracks at the
/// screen's `ms` rather than its outer instance's clock → fails at "on the
/// outer clock".
#[test]
fn an_instance_inside_an_instance_plays_on_the_outer_clock() {
    use mastik_core::motion::{InstanceClock, Timeline};
    let mut f = fixture();
    let loader = loader_designed_at_end(&mut f);
    let page = f.doc.pages()[0].id;
    let outer = f.ids.mint();
    apply(
        &mut f,
        Transaction(vec![
            Operation::CreateNode {
                id: outer,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((800.0, 0.0))),
                name: Some("Outer".into()),
            },
            Operation::SetComponent {
                id: outer,
                component: true,
            },
            Operation::SetTimeline {
                id: outer,
                timeline: Some(Timeline {
                    length_ms: 500,
                    ..Timeline::default()
                }),
            },
        ]),
    );
    let (tx, inner) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, loader, outer, None).unwrap();
    apply(&mut f, tx);
    let mut y = linear(numbers(&mut f.ids, Property::Y, &[(0, 0.0), (500, 100.0)]));
    y.value.by_parent = true;
    apply(
        &mut f,
        Transaction(vec![Operation::SetTracks {
            id: inner,
            tracks: vec![y],
        }]),
    );
    let (tx, use_) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, outer, f.screen, None).unwrap();
    apply(&mut f, tx);
    apply(
        &mut f,
        Transaction(vec![Operation::SetClock {
            id: use_,
            clock: InstanceClock {
                delay_ms: Some(100),
                ..InstanceClock::default()
            },
        }]),
    );
    let copy = f.doc.get(use_).unwrap().children()[0];
    let design_y = f.doc.get(copy).unwrap().transform().translation().y;
    let y = playhead_ops(&f.doc, &f.res, f.screen, 250.0)
        .0
        .iter()
        .find_map(|op| match op {
            Operation::SetTransform { id, transform } if *id == copy => {
                Some(transform.translation().y - design_y)
            }
            _ => None,
        });
    assert!(
        y.is_some_and(|y| (y - 30.0).abs() < 1e-6),
        "on the outer clock, 150 ms in: {y:?}"
    );
}

/// A list's rows take the timeline around them late by their stagger on the
/// canvas, as the player plays them.
///
/// flip: `playhead_ops` with `late` always 0 → fails at "row 1 a tenth behind".
#[test]
fn the_playhead_staggers_a_lists_rows() {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{DataSet, List, Source};
    let mut f = fixture();
    let instance = instance_keyed(&mut f, Vec::new());
    let mut fade = linear(numbers(
        &mut f.ids,
        Property::Opacity,
        &[(0, 0.0), (500, 1.0)],
    ));
    fade.value.by_parent = true;
    apply(
        &mut f,
        Transaction(vec![
            Operation::SetOpacity {
                id: instance,
                opacity: 0.0,
            },
            Operation::SetTracks {
                id: instance,
                tracks: vec![fade],
            },
        ]),
    );
    let set = DataSet {
        id: f.ids.mint_data_set(),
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
    let (tx, list) =
        mastik_core::list::make(&f.doc, &f.res, &mut f.ids, instance, Source::New(set)).unwrap();
    apply(&mut f, tx);
    let staggered = List {
        stagger_ms: 100,
        ..f.doc.get(list).unwrap().list().unwrap().clone()
    };
    apply(
        &mut f,
        Transaction(vec![Operation::SetList {
            id: list,
            list: Some(Box::new(staggered)),
        }]),
    );
    mastik_core::list::regenerate_outside_history(&mut f.doc, &[list]);
    f.res = Resolved::settled(&mut f.doc);
    let rows: Vec<NodeId> = std::iter::once(instance)
        .chain(f.doc.get(list).unwrap().list().unwrap().copies.clone())
        .collect();
    assert_eq!(rows.len(), 3, "fixture: three rows");
    let ops = playhead_ops(&f.doc, &f.res, f.screen, 250.0);
    let opacity = |id: NodeId| {
        ops.0.iter().find_map(|op| match op {
            Operation::SetOpacity { id: i, opacity } if *i == id => Some(*opacity),
            _ => None,
        })
    };
    let near = |o: Option<f32>, want: f32| o.is_some_and(|o| (o - want).abs() < 1e-4);
    assert!(near(opacity(rows[0]), 0.5), "the template on time: {ops:?}");
    assert!(near(opacity(rows[1]), 0.3), "row 1 a tenth behind: {ops:?}");
}

/// Play runs each pass in the timeline's direction, as the player does: a
/// reversed timeline counts down, an alternating one comes back, and play stops
/// on its last pass's end.
/// flip: `played_at` ignoring the direction → fails at "counts down".
#[test]
fn play_follows_the_timelines_direction() {
    use mastik_core::motion::{Direction, Repeat, Timeline};
    let t = |direction, repeat| Timeline {
        length_ms: 1000,
        direction,
        repeat,
        ..Timeline::default()
    };
    let reverse = t(Direction::Reverse, Repeat::Once);
    assert_eq!(
        panel::played_at(&reverse, 600.0),
        (400.0, false),
        "counts down"
    );
    assert_eq!(panel::played_at(&reverse, 1200.0), (0.0, true), "ends at 0");
    assert_eq!(panel::play_from(&reverse, 0.0), 0.0, "from its end, again");
    assert_eq!(panel::play_from(&reverse, 300.0), 700.0, "from where it is");
    let alternate = t(Direction::Alternate, Repeat::Forever);
    assert_eq!(
        panel::played_at(&alternate, 1300.0),
        (700.0, false),
        "comes back"
    );
    assert_eq!(
        panel::played_at(&alternate, 2300.0),
        (300.0, false),
        "and out again"
    );
    let normal = t(Direction::Normal, Repeat::Times(2));
    assert_eq!(
        panel::played_at(&normal, 1300.0),
        (300.0, false),
        "a second pass"
    );
    assert_eq!(
        panel::played_at(&normal, 2500.0),
        (1000.0, true),
        "stops at the end"
    );
    assert_eq!(
        panel::play_from(&normal, 1000.0),
        0.0,
        "from the end, the start"
    );
}

/// A nested instance's bar runs where the player plays it: a negative delay
/// ends its first pass early, a list row's stagger starts it late, and a held
/// clock spans the lane with no ticks.
/// flip: `instance_span` clamping the delay to 0 → fails at "part-way in";
/// treating Hold as Once → fails at "held"; ignoring `late` → fails at "a list
/// row's stagger plays it late".
#[test]
fn an_instance_bar_follows_its_delay_and_hold() {
    use mastik_core::motion::{Clock, Direction, Ends, Repeat};
    let clock = |delay_ms, repeat| Clock {
        delay_ms,
        repeat,
        direction: Direction::Normal,
        speed: 1.0,
        ends: Ends::default(),
    };
    let span = |c| panel::instance_span(&c, 1000, 3000.0, 0.0);
    assert_eq!(
        span(clock(-270, Repeat::Once)),
        (-270.0, 730.0, vec![]),
        "part-way in"
    );
    assert_eq!(
        span(clock(-270, Repeat::Times(3))),
        (-270.0, 2730.0, vec![730.0, 1730.0]),
        "each pass after the first, from the shortened one's end"
    );
    assert_eq!(
        span(clock(-2500, Repeat::Forever)).2,
        vec![500.0, 1500.0, 2500.0],
        "no tick before the lane"
    );
    assert_eq!(
        span(clock(200, Repeat::Times(2))),
        (200.0, 2200.0, vec![1200.0])
    );
    assert_eq!(
        span(clock(-270, Repeat::Hold)),
        (0.0, 3000.0, vec![]),
        "held"
    );
    assert_eq!(
        panel::instance_span(&clock(0, Repeat::Once), 1000, 3000.0, 400.0),
        (400.0, 1400.0, vec![]),
        "a list row's stagger plays it late"
    );
    assert_eq!(
        panel::instance_span(&clock(0, Repeat::Hold), 1000, 3000.0, 400.0),
        (0.0, 3000.0, vec![]),
        "a stagger never moves a hold"
    );
}
