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
    let (tx, moved) = move_keys(&f.doc, &f.res, &[r(100), r(500)], -500, false, 0, 1000);
    apply(&mut f, tx);
    assert_eq!(moved, vec![r(0), r(400)], "both keys kept");
    assert_eq!(key(&f, Property::Opacity, 0), Some(0.2));
    assert_eq!(key(&f, Property::Opacity, 400), Some(1.0));
    let (tx, moved) = move_keys(&f.doc, &f.res, &[r(0), r(400)], 900, false, 0, 1000);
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

/// A nested instance's bar runs where the player plays it: a negative delay
/// ends its first pass early, and a held clock spans the lane with no ticks.
/// flip: `instance_span` clamping the delay to 0 → fails at "part-way in";
/// treating Hold as Once → fails at "held".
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
    let span = |c| panel::instance_span(&c, 1000, 3000.0);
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
}
