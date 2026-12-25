//! Keyframe timelines in play: when a screen's timeline runs, what it draws,
//! and what keeps or restarts its clock.

use super::*;
use mastik_core::motion::{
    Ease, Key, Property, Start as Begin, Timeline, Track, Value as KeyValue,
};
use mastik_core::{Brush, Fill, variable::BrushSource};

/// A key at `ms` holding `value`, eased linearly to the next.
fn key(ms: u32, value: f64) -> Key {
    Key {
        ms,
        value: KeyValue::Number(value),
        ease: Ease::Curve(Easing::Linear),
    }
}

/// Give `id` one track per `(property, keys)`, all its own.
fn keyed(fx: &mut Fx, id: NodeId, tracks: Vec<(Property, Vec<Key>)>) {
    let tracks = tracks
        .into_iter()
        .map(|(property, keys)| {
            Keyed::new(
                fx.ids.mint_item(),
                Track {
                    property,
                    keys,
                    by_parent: false,
                },
            )
        })
        .collect();
    fx.apply(vec![Operation::SetTracks { id, tracks }]);
}

fn timeline(fx: &mut Fx, owner: NodeId, length_ms: u32, start: Begin) {
    let timeline = Timeline {
        length_ms,
        start,
        ..Timeline::default()
    };
    fx.apply(vec![Operation::SetTimeline {
        id: owner,
        timeline: Some(timeline),
    }]);
}

/// Two screens: A's button (10,10 50×30) goes to B by `transition`, and B's
/// *Title* (20,20 40×20) fades in from 0 and rises 20 px over B's 500 ms
/// timeline, which starts as `start` says. A click on B outside the title
/// goes back, instantly.
fn entrance(transition: Transition, start: Begin) -> (Fx, NodeId, NodeId, NodeId) {
    let (mut fx, a, b, _) = two_screens(transition);
    let title = fx.rect(b, "Title", 20.0, 20.0, 40.0, 20.0);
    keyed(
        &mut fx,
        title,
        vec![
            (Property::Opacity, vec![key(0, 0.0), key(500, 1.0)]),
            (Property::Y, vec![key(0, 20.0), key(500, 0.0)]),
        ],
    );
    timeline(&mut fx, b, 500, start);
    fx.on(
        b,
        Trigger::Click,
        vec![Action::Navigate {
            to: a,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    (fx, a, b, title)
}

/// `id`'s patched opacity and offset from where layout placed it, this frame.
fn drawn(p: &Player, id: NodeId) -> (Option<f32>, Option<Vec2>) {
    let s = p.scene();
    let patch = s.patches.iter().find(|x| x.node == id);
    let placed = p.res.used_local(&p.doc, id).unwrap().translation();
    (
        patch.and_then(|x| x.opacity),
        patch
            .and_then(|x| x.transform)
            .map(|t| t.translation() - placed),
    )
}

fn close(a: Option<f32>, b: f32) -> bool {
    a.is_some_and(|a| (a - b).abs() < 1e-4)
}

/// A screen's timeline waits for the transition that showed it, the screen
/// holding the first key meanwhile, then plays and holds its last key.
///
/// flip: `Player::start_timeline` starting at `now` whatever the start →
/// fails at "the first key during the push".
#[test]
fn a_timeline_starts_after_the_transition() {
    let (fx, a, b, title) = entrance(linear(TransitionKind::Push, 300), Begin::AfterTransition);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    assert_eq!(p.screen(), b, "fixture: navigated");
    p.tick(150.0);
    let (o, at) = drawn(&p, title);
    assert!(close(o, 0.0), "the first key during the push: {o:?}");
    assert_eq!(at, Some(Vec2::new(0.0, 20.0)));
    assert_eq!(p.next_due(), Some(300.0), "due as the push ends");
    p.tick(150.0);
    let (o, _) = drawn(&p, title);
    assert!(close(o, 0.0), "still the first key as the push ends: {o:?}");
    p.tick(250.0);
    let (o, at) = drawn(&p, title);
    assert!(close(o, 0.5), "half way: {o:?}");
    assert_eq!(at, Some(Vec2::new(0.0, 10.0)));
    assert!(p.is_animating(), "a playing timeline draws every frame");
    p.tick(1000.0);
    let (o, at) = drawn(&p, title);
    assert!(close(o, 1.0), "the last key held: {o:?}");
    assert_eq!(at, None, "no offset at the end");
    assert!(!p.is_moving(), "a finished timeline is still");
}

/// *With the transition* overlaps the two.
///
/// flip: `Player::start_timeline` ignoring `Start::WithTransition` → fails at
/// "moving during the push".
#[test]
fn a_timeline_with_the_transition_overlaps_it() {
    let (fx, a, _, title) = entrance(linear(TransitionKind::Push, 300), Begin::WithTransition);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(150.0);
    let (o, _) = drawn(&p, title);
    assert!(close(o, 0.3), "moving during the push: {o:?}");
}

/// Leaving a screen stops its timeline, and coming back replays it from the
/// start, as a page reload does.
///
/// flip: `Player::stop_timeline` not dropping a clock no transition draws →
/// fails at "stopped and dropped".
#[test]
fn leaving_stops_a_timeline_and_coming_back_replays_it() {
    let (fx, a, b, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(250.0);
    assert!(close(drawn(&p, title).0, 0.5), "fixture: half way");
    click(&mut p, 150.0, 80.0);
    assert_eq!(p.screen(), a, "fixture: back on A");
    assert!(!p.timelines.clocks.contains_key(&b), "stopped and dropped");
    p.tick(100.0);
    click(&mut p, 20.0, 20.0);
    let (o, _) = drawn(&p, title);
    assert!(close(o, 0.0), "replayed from the start: {o:?}");
    p.tick(100.0);
    assert!(close(drawn(&p, title).0, 0.2));
}

/// A screen left by a transition holds the pose it had while it is drawn
/// leaving, then its clock goes.
///
/// flip: `Player::stop_timeline` doing nothing → fails at "held while it
/// leaves".
#[test]
fn a_screen_left_by_a_transition_holds_its_pose() {
    let (mut fx, a, b, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    fx.on(
        title,
        Trigger::Click,
        vec![Action::Navigate {
            to: a,
            transition: linear(TransitionKind::Dissolve, 200),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(250.0);
    assert!(close(drawn(&p, title).0, 0.5), "fixture: half way");
    // The title, half risen, takes the click where it is drawn.
    click(&mut p, 30.0, 35.0);
    assert_eq!(p.screen(), a, "fixture: left by the dissolve");
    p.tick(100.0);
    assert!(close(drawn(&p, title).0, 0.5), "held while it leaves");
    p.tick(150.0);
    assert!(
        !p.timelines.clocks.contains_key(&b),
        "gone once B is not drawn"
    );
}

/// A live edit the copy refuses re-clones it, and the timeline's clock,
/// kept by the owner's id, runs on undisturbed.
///
/// flip: `Player::reclone` clearing `timelines.clocks` → fails at "kept
/// across the re-clone".
#[test]
fn a_re_clone_keeps_the_clock() {
    let (mut fx, a, b, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    let doomed = fx.rect(b, "Doomed", 150.0, 5.0, 5.0, 5.0);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(250.0);
    p.commit(Transaction(vec![Operation::DeleteNode { id: doomed }]))
        .unwrap();
    let tx = Transaction(vec![Operation::SetName {
        id: doomed,
        name: "Renamed".into(),
    }]);
    fx.doc.apply(&tx).unwrap();
    p.apply_edit(&tx).unwrap();
    assert_eq!(
        p.doc.get(doomed).unwrap().name(),
        "Renamed",
        "fixture: re-cloned"
    );
    assert!(close(drawn(&p, title).0, 0.5), "kept across the re-clone");
    p.tick(50.0);
    assert!(close(drawn(&p, title).0, 0.6), "and still running");
}

/// A re-clone that cuts the move short starts a timeline still waiting for it.
///
/// flip: `Player::reclone` leaving waiting clocks alone → fails at "started
/// with the cut".
#[test]
fn a_re_clone_cutting_the_move_starts_the_waiting_timeline() {
    let (mut fx, a, b, title) = entrance(linear(TransitionKind::Push, 300), Begin::AfterTransition);
    let doomed = fx.rect(b, "Doomed", 150.0, 5.0, 5.0, 5.0);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(100.0);
    p.commit(Transaction(vec![Operation::DeleteNode { id: doomed }]))
        .unwrap();
    let tx = Transaction(vec![Operation::SetName {
        id: doomed,
        name: "Renamed".into(),
    }]);
    fx.doc.apply(&tx).unwrap();
    p.apply_edit(&tx).unwrap();
    assert!(p.anims.screen.is_none(), "fixture: the move was cut");
    p.tick(100.0);
    assert!(close(drawn(&p, title).0, 0.2), "started with the cut");
}

/// Reduced motion draws the design and plays nothing; turned off, the
/// timeline draws where its clock is.
///
/// flip: `Player::timeline_ms` ignoring `reduce` → fails at "the design".
#[test]
fn reduced_motion_draws_the_design() {
    let (fx, a, _, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    let mut p = fx.play(a);
    assert!(p.has_timelines(), "something for the switch to act on");
    let (still, a2, _, _) = two_screens(Transition::INSTANT);
    assert!(
        !still.play(a2).has_timelines(),
        "nothing in a still prototype"
    );
    assert!(p.input(Input::ReduceMotion(true)));
    assert!(p.reduce_motion());
    click(&mut p, 20.0, 20.0);
    p.tick(100.0);
    assert_eq!(drawn(&p, title), (None, None), "the design");
    assert!(!p.is_animating() && !p.is_moving(), "nothing plays");
    p.restart();
    assert!(p.reduce_motion(), "kept across a restart");
    click(&mut p, 20.0, 20.0);
    p.tick(100.0);
    p.input(Input::ReduceMotion(false));
    assert!(close(drawn(&p, title).0, 0.2), "where its clock is");
}

/// A take replays a timeline: the same pose at the same time, reduced motion
/// included.
///
/// flip: `Player::record` not recording `Input::ReduceMotion` → fails at
/// "reduced in the replay".
#[test]
fn a_take_replays_a_timeline() {
    let (fx, a, _, title) = entrance(
        linear(TransitionKind::Dissolve, 100),
        Begin::AfterTransition,
    );
    let mut p = fx.play(a);
    p.input(Input::ReduceMotion(true));
    p.record();
    p.tick(10.0);
    click(&mut p, 20.0, 20.0);
    p.tick(20.0);
    p.input(Input::ReduceMotion(false));
    p.tick(237.0);
    let want = drawn(&p, title);
    // Started at 110 ms, once the dissolve after the click at 10 ms ended.
    assert!(close(want.0, 0.314), "fixture: mid-timeline: {want:?}");
    let take = p.stop_recording().unwrap();
    let mut replay = crate::Replay::new(&fx.doc, take.clone(), PLAYER).unwrap();
    assert!(replay.player().reduce_motion(), "reduced in the replay");
    replay.finish();
    assert_eq!(drawn(replay.player(), title), want, "the same pose");
    // At another frame rate.
    let mut replay = crate::Replay::new(&fx.doc, take, PLAYER).unwrap();
    while replay.player().now() + 7.0 <= 267.0 {
        replay.advance(7.0);
    }
    let left = 267.0 - replay.player().now();
    replay.advance(left);
    assert_eq!(drawn(replay.player(), title), want, "at 7 ms steps");
}

/// A key past the timeline's length never plays: the track holds its last
/// key within the length rather than heading for it.
///
/// flip: `played` returning the tracks whole → fails at "held, not heading
/// for the key past the length".
#[test]
fn keys_past_the_length_never_play() {
    let (mut fx, a, _, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    keyed(
        &mut fx,
        title,
        vec![(
            Property::Opacity,
            vec![key(0, 0.0), key(300, 1.0), key(1000, 0.0)],
        )],
    );
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(400.0);
    let (o, _) = drawn(&p, title);
    assert!(
        close(o, 1.0),
        "held, not heading for the key past the length: {o:?}"
    );
}

/// A fill track animates the fill it names, in sRGB; one naming a fill the
/// layer no longer has is skipped.
///
/// flip: `keying::value_ops` colouring the first fill whatever the track's
/// item → fails at "half way".
#[test]
fn a_fill_track_colours_its_fill_and_a_gone_one_is_skipped() {
    let (mut fx, a, _, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    let solid = |c| Fill {
        brush: BrushSource::Literal(Brush::Solid(c)),
        visible: true,
    };
    let (keyed_fill, other, gone) = (fx.ids.mint_item(), fx.ids.mint_item(), fx.ids.mint_item());
    fx.apply(vec![Operation::SetFills {
        id: title,
        fills: vec![
            Keyed::new(other, solid(Color::from_rgb8(0, 255, 0))),
            Keyed::new(keyed_fill, solid(Color::from_rgb8(255, 0, 0))),
        ],
    }]);
    let colour = |ms, c| Key {
        ms,
        value: KeyValue::Color(c),
        ease: Ease::Curve(Easing::Linear),
    };
    let red = Color::from_rgb8(255, 0, 0);
    let blue = Color::from_rgb8(0, 0, 255);
    keyed(
        &mut fx,
        title,
        vec![
            (
                Property::Fill(keyed_fill),
                vec![colour(0, red), colour(500, blue)],
            ),
            (Property::Fill(gone), vec![colour(0, red), colour(500, red)]),
        ],
    );
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(250.0);
    let s = p.scene();
    let paint = s
        .patches
        .iter()
        .find(|x| x.node == title)
        .and_then(|x| x.paint.clone())
        .expect("painted");
    let brush = |id| match &paint.fills.iter().find(|f| f.id == id).unwrap().brush {
        BrushSource::Literal(Brush::Solid(c)) => c.to_rgba8(),
        other => panic!("{other:?}"),
    };
    let mid = brush(keyed_fill);
    assert!(
        mid.r > 100 && mid.b > 100 && mid.g == 0,
        "half way: {mid:?}"
    );
    assert_eq!(
        brush(other),
        Color::from_rgb8(0, 255, 0).to_rgba8(),
        "the other fill untouched"
    );
    assert_eq!(paint.fills.len(), 2, "no fill added for the gone one");
}

/// The rest of the keyable set plays: a stroke's width and trim, a shadow's
/// blur, the radius and the width land on the patch, and a visibility track shows a
/// layer hidden in the design once its key turns it on, never before.
///
/// flip: `Player::posed` ignoring `SetVisible` → fails at "shown by its
/// track"; ignoring `SetEffects` → fails at "shadowed".
#[test]
fn every_keyed_field_plays_and_a_visibility_track_shows_a_hidden_layer() {
    use mastik_core::effect::{Effect, EffectKind, Shadow};
    let (mut fx, a, _, title) = entrance(Transition::INSTANT, Begin::AfterTransition);
    let (stroke, shadow) = (fx.ids.mint_item(), fx.ids.mint_item());
    fx.apply(vec![
        Operation::SetStrokes {
            id: title,
            strokes: vec![Keyed::new(
                stroke,
                mastik_core::node::Stroke {
                    brush: Brush::Solid(Color::BLACK).into(),
                    width: 2.0,
                    ..Default::default()
                },
            )],
        },
        Operation::SetEffects {
            id: title,
            effects: vec![Keyed::new(
                shadow,
                Effect::new(EffectKind::DropShadow(Shadow::default())),
            )],
        },
        Operation::SetVisible {
            id: title,
            visible: false,
        },
    ]);
    keyed(
        &mut fx,
        title,
        vec![
            (
                Property::StrokeWidth(stroke),
                vec![key(0, 0.0), key(500, 10.0)],
            ),
            (
                Property::ShadowBlur(shadow),
                vec![key(0, 0.0), key(500, 20.0)],
            ),
            (Property::TrimEnd(stroke), vec![key(0, 0.0), key(500, 1.0)]),
            (Property::Radius, vec![key(0, 0.0), key(500, 10.0)]),
            (Property::Width, vec![key(0, 40.0), key(500, 80.0)]),
            (Property::Visible, vec![key(0, 0.0), key(200, 1.0)]),
        ],
    );
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    p.tick(100.0);
    let patch = |p: &Player| p.scene().patches.into_iter().find(|x| x.node == title);
    assert_ne!(
        patch(&p).and_then(|x| x.visible),
        Some(true),
        "hidden before its key"
    );
    p.tick(150.0);
    let at = patch(&p).expect("patched");
    assert_eq!(at.visible, Some(true), "shown by its track");
    let paint = at.paint.expect("stroked");
    assert!(
        (paint.strokes[0].width - 5.0).abs() < 1e-6,
        "the stroke's width"
    );
    assert!(
        (paint.strokes[0].trim.end - 0.5).abs() < 1e-6,
        "the stroke's trim: {:?}",
        paint.strokes[0].trim
    );
    let blur = match &at.effects.expect("shadowed")[0].kind {
        EffectKind::DropShadow(s) => s.blur,
        other => panic!("{other:?}"),
    };
    assert!((blur - 10.0).abs() < 1e-6, "the shadow's blur");
    assert!(
        (at.radii.expect("rounded").top_left - 5.0).abs() < 1e-6,
        "radius"
    );
    assert!((at.size.expect("sized").width - 60.0).abs() < 1e-6, "width");
}

/// A layer is hit where its timeline draws it.
///
/// flip: `Player::walk` skipping `motion_delta` → fails at "not hit where it
/// is placed".
#[test]
fn a_posed_layer_is_hit_where_it_is_drawn() {
    let (mut fx, a, b, button) = two_screens(Transition::INSTANT);
    keyed(&mut fx, button, vec![(Property::X, vec![key(0, 100.0)])]);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    assert_eq!(p.screen(), a, "not hit where it is placed");
    click(&mut p, 120.0, 20.0);
    assert_eq!(p.screen(), b, "hit where drawn");
}

/// A layer hidden in the design is hit once its visibility track shows it.
///
/// flip: `Player::walk` reading `Node::visible` alone → fails at "hit once
/// shown".
#[test]
fn a_layer_its_track_shows_is_hit() {
    let (mut fx, a, b, button) = two_screens(Transition::INSTANT);
    fx.apply(vec![Operation::SetVisible {
        id: button,
        visible: false,
    }]);
    keyed(
        &mut fx,
        button,
        vec![(Property::Visible, vec![key(0, 1.0)])],
    );
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    assert_eq!(p.screen(), b, "hit once shown");
}

/// A layer its visibility track hides is not hit.
///
/// flip: `Player::walk` taking the design's visibility when the track hides
/// the layer → fails at "hidden by its track".
#[test]
fn a_layer_its_track_hides_is_not_hit() {
    let (mut fx, a, _, button) = two_screens(Transition::INSTANT);
    keyed(
        &mut fx,
        button,
        vec![(Property::Visible, vec![key(0, 0.0)])],
    );
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    assert_eq!(p.screen(), a, "hidden by its track");
}

/// A layer whose width track grows it is hit over the grown part, and one it
/// shrinks is missed where it no longer draws.
///
/// flip: `Player::hits` reading the laid-out size → fails at "hit where it
/// grew".
#[test]
fn a_layer_is_hit_at_the_size_its_tracks_give_it() {
    for (width, at, hit) in [
        (150.0, 120.0, "hit where it grew"),
        (10.0, 40.0, "missed where it shrank from"),
    ] {
        let (mut fx, a, b, button) = two_screens(Transition::INSTANT);
        keyed(
            &mut fx,
            button,
            vec![(Property::Width, vec![key(0, width)])],
        );
        let mut p = fx.play(a);
        assert_eq!(
            p.scene()
                .patches
                .iter()
                .find(|x| x.node == button)
                .and_then(|x| x.size)
                .map(|s| s.width),
            Some(width),
            "fixture: drawn {width} wide"
        );
        click(&mut p, at, 20.0);
        let to = if width > 50.0 { b } else { a };
        assert_eq!(p.screen(), to, "{hit}");
    }
}

/// A layer scaled twice its size by its timeline, inside a scrolled frame on a
/// screen away from the page's origin, is hit where it is drawn and missed
/// just past it.
///
/// flip: `Player::motion_delta` leaving the scroll out of the world it
/// conjugates by → fails at "hit in the scaled box".
#[test]
fn a_scaled_layer_in_a_scrolled_frame_is_hit_where_it_is_drawn() {
    let mut fx = Fx::new();
    let a = fx.frame("A", 500.0, 200.0, 100.0);
    let b = fx.frame("B", 900.0, 200.0, 100.0);
    let list = fx.node(a, "List", frame_kind(200.0, 100.0), (0.0, 0.0));
    fx.rect(list, "Long", 0.0, 0.0, 10.0, 400.0);
    fx.play_settings(
        list,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    let button = fx.rect(list, "Button", 50.0, 80.0, 40.0, 20.0);
    fx.on(
        button,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    keyed(
        &mut fx,
        button,
        vec![
            (Property::ScaleX, vec![key(0, 2.0)]),
            (Property::ScaleY, vec![key(0, 2.0)]),
        ],
    );
    let mut p = fx.play(a);
    p.input(Input::Wheel {
        at: Point::new(100.0, 50.0),
        delta: Vec2::new(0.0, 40.0),
    });
    assert_eq!(
        p.scroll_offset(list),
        Vec2::new(0.0, 40.0),
        "fixture: scrolled"
    );
    // Placed at 50,40–90,60, drawn twice that about its centre: 30,30–110,70.
    click(&mut p, 115.0, 50.0);
    assert_eq!(p.screen(), a, "missed past the scaled box");
    click(&mut p, 104.0, 66.0);
    assert_eq!(p.screen(), b, "hit in the scaled box");
}

/// A layer its timeline turns is hit along its drawn length and missed where
/// it was designed.
///
/// flip: `Player::motion_delta` leaving the pose's turn out → fails at "missed
/// where the design lay".
#[test]
fn a_turned_layer_is_hit_where_it_is_drawn() {
    let (mut fx, a, b, _) = two_screens(Transition::INSTANT);
    let bar = fx.rect(a, "Bar", 60.0, 45.0, 80.0, 10.0);
    fx.on(
        bar,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    keyed(&mut fx, bar, vec![(Property::Rotation, vec![key(0, 90.0)])]);
    let mut p = fx.play(a);
    // Designed 60,45–140,55; turned a quarter about its centre: 95,10–105,90.
    click(&mut p, 70.0, 50.0);
    assert_eq!(p.screen(), a, "missed where the design lay");
    click(&mut p, 100.0, 20.0);
    assert_eq!(p.screen(), b, "hit along its drawn length");
}

/// A layer moved by its timeline and scaled by a scroll effect is hit where
/// both draw it: the effect about the posed centre.
///
/// flip: `Player::walk` taking the effect about the design centre → fails at
/// "hit at its drawn centre".
#[test]
fn a_posed_layer_with_a_scroll_effect_is_hit_where_drawn() {
    use mastik_core::prototype::{EffectEnds, ScrollEffect, ScrollProp};
    let (mut fx, a, b, _) = two_screens(Transition::INSTANT);
    fx.rect(a, "Long", 0.0, 0.0, 10.0, 500.0);
    fx.play_settings(
        a,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    let card = fx.rect(a, "Card", 0.0, 120.0, 40.0, 40.0);
    fx.on(
        card,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    keyed(&mut fx, card, vec![(Property::X, vec![key(0, 100.0)])]);
    fx.play_settings(
        card,
        LayerPlay {
            scroll_effect: Some(ScrollEffect {
                frame: None,
                from: 0.0,
                to: 100.0,
                props: vec![EffectEnds {
                    prop: ScrollProp::Scale,
                    start: 1.0,
                    end: 0.5,
                }],
            }),
            ..LayerPlay::default()
        },
    );
    let mut p = fx.play(a);
    p.input(Input::Wheel {
        at: Point::new(150.0, 50.0),
        delta: Vec2::new(0.0, 100.0),
    });
    assert_eq!(
        p.scroll_offset(a),
        Vec2::new(0.0, 100.0),
        "fixture: scrolled"
    );
    // Placed at 0,20–40,60, moved to 100,20, halved about 120,40: 110,30–130,50.
    click(&mut p, 125.0, 35.0);
    assert_eq!(p.screen(), b, "hit at its drawn centre");
}

/// A frame scaled 2× holding a button whose scroll effect moves it 100 along
/// its parent's axis: the move is drawn 200 world px, and the button is hit
/// there, not 100 px along.
///
/// flip: `Player::walk` taking the effect back in world units (no
/// conjugation by the parent) → fails at "missed at the world-unit guess".
#[test]
fn a_scroll_effect_under_a_scaled_parent_is_hit_where_drawn() {
    use mastik_core::prototype::{EffectEnds, ScrollEffect, ScrollProp};
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 400.0, 100.0);
    let b = fx.frame("B", 500.0, 200.0, 100.0);
    fx.rect(a, "Long", 0.0, 0.0, 10.0, 500.0);
    fx.play_settings(
        a,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    let holder = fx.node(a, "Holder", frame_kind(150.0, 100.0), (0.0, 0.0));
    fx.apply(vec![Operation::SetTransform {
        id: holder,
        transform: Affine::scale(2.0),
    }]);
    let button = fx.rect(holder, "Button", 0.0, 60.0, 20.0, 20.0);
    fx.on(
        button,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    fx.play_settings(
        button,
        LayerPlay {
            scroll_effect: Some(ScrollEffect {
                frame: None,
                from: 0.0,
                to: 100.0,
                props: vec![EffectEnds {
                    prop: ScrollProp::MoveX,
                    start: 0.0,
                    end: 100.0,
                }],
            }),
            ..LayerPlay::default()
        },
    );
    let mut p = fx.play(a);
    p.input(Input::Wheel {
        at: Point::new(300.0, 50.0),
        delta: Vec2::new(0.0, 100.0),
    });
    assert_eq!(
        p.scroll_offset(a),
        Vec2::new(0.0, 100.0),
        "fixture: scrolled"
    );
    // Placed at 0,120–40,160 in the world, scrolled up 100 and moved 2 × 100:
    // 200,20–240,60.
    click(&mut p, 120.0, 40.0);
    assert_eq!(p.screen(), a, "missed at the world-unit guess");
    click(&mut p, 220.0, 40.0);
    assert_eq!(p.screen(), b, "hit where the scaled move drew it");
}

/// A scrolling list inside a frame scaled 2×: its offset moves its rows twice
/// as far in the world, and a row is hit where it is drawn.
///
/// flip: `Player::child_offset_world` answering the offset as it is, in the
/// list's units → fails at "missed at the world-unit guess".
#[test]
fn a_scrolled_row_under_a_scaled_parent_is_hit_where_drawn() {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 400.0, 200.0);
    let b = fx.frame("B", 500.0, 200.0, 100.0);
    let holder = fx.node(a, "Holder", frame_kind(150.0, 100.0), (0.0, 0.0));
    fx.apply(vec![Operation::SetTransform {
        id: holder,
        transform: Affine::scale(2.0),
    }]);
    let list = fx.node(holder, "List", frame_kind(100.0, 40.0), (0.0, 0.0));
    fx.rect(list, "Long", 0.0, 0.0, 10.0, 400.0);
    fx.play_settings(
        list,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    let row = fx.rect(list, "Row", 20.0, 30.0, 40.0, 10.0);
    fx.on(
        row,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    p.input(Input::Wheel {
        at: Point::new(150.0, 40.0),
        delta: Vec2::new(0.0, 20.0),
    });
    let off = p.scroll_offset(list).y;
    assert!(off > 5.0, "fixture: scrolled {off}");
    // Drawn at 2 × (30 − off) to 2 × (40 − off) down.
    let (top, bottom) = (2.0 * (30.0 - off), 2.0 * (40.0 - off));
    let guess = 60.0 - off + 10.0;
    assert!(guess > bottom, "fixture: the guess misses the drawn row");
    click(&mut p, 80.0, guess);
    assert_eq!(p.screen(), a, "missed at the world-unit guess");
    click(&mut p, 80.0, (top + bottom) / 2.0);
    assert_eq!(p.screen(), b, "hit where the scaled scroll drew it");
}

/// An overlay placed by hand opens by its button's corner as the button's
/// timeline draws it.
///
/// flip: `drawn_corner` reading the design box → fails at "by the moved
/// button".
#[test]
fn a_manual_overlay_opens_by_its_posed_button() {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let menu = fx.frame("Menu", 600.0, 60.0, 40.0);
    let open = fx.rect(a, "Open", 120.0, 30.0, 40.0, 20.0);
    fx.on(
        open,
        Trigger::Click,
        vec![Action::OpenOverlay {
            overlay: menu,
            settings: OverlaySettings {
                position: OverlayPosition::Manual { x: 0.0, y: 24.0 },
                ..OverlaySettings::default()
            },
            transition: Transition::INSTANT,
        }],
    );
    keyed(&mut fx, open, vec![(Property::X, vec![key(0, -100.0)])]);
    let mut p = fx.play(a);
    click(&mut p, 30.0, 40.0);
    assert_eq!(p.overlays(), vec![menu], "fixture: opened");
    let at = p
        .scene()
        .layers
        .iter()
        .find(|l| l.frame == menu)
        .map(|l| l.at);
    assert_eq!(at, Some(Point::new(20.0, 54.0)), "by the moved button");
}

/// Smart animate leaving mid-timeline morphs from the pose drawn then, to the
/// screen it shows.
///
/// flip: `Player::look_scrolled` reading `look` → fails at "from the drawn
/// pose".
#[test]
fn smart_animate_morphs_from_the_drawn_pose() {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    let card_a = fx.rect(a, "Card", 0.0, 0.0, 20.0, 20.0);
    let card_b = fx.rect(b, "Card", 100.0, 0.0, 20.0, 20.0);
    keyed(
        &mut fx,
        card_a,
        vec![(Property::X, vec![key(0, 0.0), key(1000, 100.0)])],
    );
    timeline(&mut fx, a, 1000, Begin::AfterTransition);
    fx.on(
        a,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: linear(TransitionKind::SmartAnimate, 100),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    p.tick(400.0);
    // The card is drawn 40 px along; a click beside it takes the frame's.
    click(&mut p, 150.0, 80.0);
    assert_eq!(p.screen(), b, "fixture: navigated");
    p.tick(50.0);
    let s = p.scene();
    let at = s
        .patches
        .iter()
        .find(|x| x.node == card_b)
        .and_then(|x| x.transform)
        .map(|t| t.translation());
    assert_eq!(at, Some(Vec2::new(70.0, 0.0)), "from the drawn pose");
}

/// Smart animate into a screen whose timeline waits for the move ends on that
/// timeline's first key, so the layer never morphs to its design and then
/// jumps back.
///
/// flip: `Player::navigate` without `Smart::land_on_poses` → fails at "toward
/// the first key".
#[test]
fn smart_animate_morphs_to_where_the_timeline_starts() {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    fx.rect(a, "Card", 0.0, 0.0, 20.0, 20.0);
    let card_b = fx.rect(b, "Card", 100.0, 0.0, 20.0, 20.0);
    keyed(
        &mut fx,
        card_b,
        vec![(Property::X, vec![key(0, -100.0), key(1000, 0.0)])],
    );
    timeline(&mut fx, b, 1000, Begin::AfterTransition);
    fx.on(
        a,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: linear(TransitionKind::SmartAnimate, 100),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    click(&mut p, 150.0, 80.0);
    assert_eq!(p.screen(), b, "fixture: navigated");
    p.tick(50.0);
    let s = p.scene();
    let at = s
        .patches
        .iter()
        .find(|x| x.node == card_b)
        .and_then(|x| x.transform)
        .map(|t| t.translation());
    assert_eq!(at, Some(Vec2::new(0.0, 0.0)), "toward the first key");
}

/// Smart animate from a screen scrolled far down the stage to one that fits
/// the room lands on the new screen's poses at the scroll it opens at, its top,
/// not at the old screen's offset.
///
/// flip: `show` keeping the stage's offset → fails at "toward the pose at its
/// top".
#[test]
fn smart_animate_lands_on_the_poses_at_the_new_screens_scroll() {
    use mastik_core::motion::Drive;
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 1000.0);
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    fx.rect(a, "Card", 0.0, 0.0, 20.0, 20.0);
    let card_b = fx.rect(b, "Card", 100.0, 0.0, 20.0, 20.0);
    keyed(
        &mut fx,
        card_b,
        vec![(Property::X, vec![key(0, -100.0), key(1000, 0.0)])],
    );
    fx.apply(vec![Operation::SetTimeline {
        id: b,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 400.0,
            },
            ..Timeline::default()
        }),
    }]);
    fx.on(
        a,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: linear(TransitionKind::SmartAnimate, 100),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    p.set_stage_scroll(400.0, 100.0);
    click(&mut p, 150.0, 80.0);
    assert_eq!(p.screen(), b, "fixture: navigated");
    p.tick(50.0);
    let s = p.scene();
    let at = s
        .patches
        .iter()
        .find(|x| x.node == card_b)
        .and_then(|x| x.transform)
        .map(|t| t.translation());
    assert_eq!(at, Some(Vec2::new(0.0, 0.0)), "toward the pose at its top");
}

/// Smart animate from a screen whose own timeline follows the stage's scroll,
/// scrolled to 400, to a shorter screen starts the morph where the old screen
/// drew its card at that scroll, not at the offset the new screen opens at.
///
/// flip: `show` holding the stage's offset to the new screen before smart
/// animate measures the old one → fails at "from where it was drawn".
#[test]
fn smart_animate_starts_from_the_old_screens_scroll() {
    use mastik_core::motion::Drive;
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 1000.0);
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    let card_a = fx.rect(a, "Card", 0.0, 0.0, 20.0, 20.0);
    let card_b = fx.rect(b, "Card", 100.0, 0.0, 20.0, 20.0);
    keyed(
        &mut fx,
        card_a,
        vec![(Property::X, vec![key(0, -100.0), key(1000, 0.0)])],
    );
    fx.apply(vec![Operation::SetTimeline {
        id: a,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 400.0,
            },
            ..Timeline::default()
        }),
    }]);
    fx.on(
        a,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: linear(TransitionKind::SmartAnimate, 100),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    p.set_stage_scroll(400.0, 100.0);
    let drawn_at = p
        .scene()
        .patches
        .iter()
        .find(|x| x.node == card_a)
        .and_then(|x| x.transform)
        .map_or(Vec2::ZERO, |t| t.translation());
    assert_eq!(drawn_at, Vec2::ZERO, "fixture: drawn at its scroll");
    click(&mut p, 150.0, 80.0);
    assert_eq!(p.screen(), b, "fixture: navigated");
    p.tick(50.0);
    let at = p
        .scene()
        .patches
        .iter()
        .find(|x| x.node == card_b)
        .and_then(|x| x.transform)
        .map(|t| t.translation());
    assert_eq!(at, Some(Vec2::new(50.0, 0.0)), "from where it was drawn");
}

/// An overlay's timeline starts after the overlay's own transition, and a
/// track on the overlay frame itself patches the frame. Closed under a
/// transition, it holds its pose while the close draws it.
///
/// flip: `Player::start_timeline` reading only the screen's transition →
/// fails at "waits for the overlay's"; `drop_left_timelines` dropping a
/// closing overlay's clock → fails at "held while it closes".
#[test]
fn an_overlays_timeline_waits_for_its_transition() {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let sheet = fx.frame("Sheet", 300.0, 100.0, 50.0);
    let shut = fx.rect(sheet, "Close", 0.0, 0.0, 100.0, 50.0);
    fx.on(
        shut,
        Trigger::Click,
        vec![Action::CloseOverlay {
            transition: linear(TransitionKind::Dissolve, 200),
        }],
    );
    let open = fx.rect(a, "Open", 10.0, 10.0, 50.0, 30.0);
    fx.on(
        open,
        Trigger::Click,
        vec![Action::OpenOverlay {
            overlay: sheet,
            settings: OverlaySettings::default(),
            transition: linear(TransitionKind::Dissolve, 200),
        }],
    );
    keyed(
        &mut fx,
        sheet,
        vec![(Property::Opacity, vec![key(0, 0.5), key(100, 1.0)])],
    );
    timeline(&mut fx, sheet, 100, Begin::AfterTransition);
    let mut p = fx.play(a);
    click(&mut p, 20.0, 20.0);
    assert_eq!(p.overlays(), vec![sheet], "fixture: open");
    p.tick(250.0);
    let (o, _) = drawn(&p, sheet);
    assert!(close(o, 0.75), "waits for the overlay's: {o:?}");

    // The sheet sits centred, 50,25–150,75.
    click(&mut p, 100.0, 50.0);
    assert!(p.overlays().is_empty(), "fixture: closing");
    p.tick(100.0);
    let (o, _) = drawn(&p, sheet);
    assert!(close(o, 0.75), "held while it closes: {o:?}");
}

/// Hovering an instance shows its Hover variant, whose timeline the instance
/// plays from the switch on its own clock, the delay it sets included; leaving
/// to Rest, which has none, draws the design.
///
/// flip: `find_tracks` leaving copies inside an instance unplayed → fails at
/// "the hover nudge plays".
#[test]
fn an_instance_plays_its_variants_timeline_on_its_own_clock() {
    use mastik_core::motion::InstanceClock;
    let (mut fx, a, instance, [_, hover, _]) = super::button_set();
    keyed(
        &mut fx,
        hover,
        vec![(Property::X, vec![key(0, 0.0), key(500, 20.0)])],
    );
    timeline(&mut fx, hover, 500, Begin::AfterTransition);
    let mut p = fx.play(a);
    p.input(Input::PointerMove(Point::new(20.0, 20.0)));
    assert_eq!(
        p.doc.get(instance).unwrap().link(),
        Some(hover),
        "fixture: hover"
    );
    p.tick(250.0);
    let (_, at) = drawn(&p, instance);
    assert_eq!(at, Some(Vec2::new(10.0, 0.0)), "the hover nudge plays");

    // The instance's own delay holds the first key before it runs.
    fx.apply(vec![Operation::SetClock {
        id: instance,
        clock: InstanceClock {
            delay_ms: Some(200),
            ..InstanceClock::default()
        },
    }]);
    let mut p = fx.play(a);
    p.input(Input::PointerMove(Point::new(20.0, 20.0)));
    p.tick(250.0);
    let (_, at) = drawn(&p, instance);
    assert_eq!(at, Some(Vec2::new(2.0, 0.0)), "50 ms in after the delay");

    p.input(Input::PointerMove(Point::new(150.0, 80.0)));
    p.tick(16.0);
    let (_, at) = drawn(&p, instance);
    assert_eq!(at, None, "Rest draws its design");
}

/// *Change state* into a variant with a timeline morphs toward its first key,
/// and starts it once the morph ends.
///
/// flip: `change_state` restarting the clock with no morph → fails at "half way
/// after the morph"; without `Smart::land_on_poses` → fails at "toward the
/// first key".
#[test]
fn a_change_of_state_starts_the_variants_timeline_after_the_morph() {
    let (mut fx, a, instance, [_, hover, _]) = super::button_set();
    keyed(
        &mut fx,
        hover,
        vec![(Property::Opacity, vec![key(0, 0.0), key(100, 1.0)])],
    );
    timeline(&mut fx, hover, 100, Begin::AfterTransition);
    let go = fx.rect(a, "Go", 150.0, 50.0, 40.0, 40.0);
    fx.on(
        go,
        Trigger::Click,
        vec![Action::ChangeState {
            instance,
            to: hover,
            transition: linear(TransitionKind::SmartAnimate, 200),
        }],
    );
    let mut p = fx.play(a);
    click(&mut p, 160.0, 60.0);
    p.tick(100.0);
    let (o, _) = drawn(&p, instance);
    assert!(close(o, 0.5), "toward the first key: {o:?}");
    p.tick(150.0);
    let (o, _) = drawn(&p, instance);
    assert!(close(o, 0.5), "half way after the morph: {o:?}");
}

/// Screen *A* holding a list of three rows, 100 ms apart: each row fades in
/// over A's 500 ms timeline, and its main moves its *Dot* 50 px over its own
/// 500 ms one. Returns the screen and the rows, template first.
fn staggered_rows() -> (Fx, NodeId, Vec<NodeId>) {
    use mastik_core::chart::{Column, ColumnId, Table};
    use mastik_core::list::{DataSet, List, Source};
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 200.0);
    let main = fx.frame("Row", 600.0, 180.0, 30.0);
    fx.apply(vec![Operation::SetComponent {
        id: main,
        component: true,
    }]);
    let dot = fx.rect(main, "Dot", 0.0, 0.0, 10.0, 10.0);
    keyed(
        &mut fx,
        dot,
        vec![(Property::X, vec![key(0, 0.0), key(500, 50.0)])],
    );
    timeline(&mut fx, main, 500, Begin::AfterTransition);
    let item = super::row_instance(&mut fx, main, a);
    let fade = Keyed::new(
        fx.ids.mint_item(),
        Track {
            property: Property::Opacity,
            keys: vec![key(0, 0.0), key(500, 1.0)],
            by_parent: true,
        },
    );
    fx.apply(vec![Operation::SetTracks {
        id: item,
        tracks: vec![fade],
    }]);
    timeline(&mut fx, a, 500, Begin::AfterTransition);
    let set = DataSet {
        id: fx.ids.mint_data_set(),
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
    let l = super::listed(&mut fx, item, Source::New(set));
    let staggered = List {
        stagger_ms: 100,
        ..fx.doc.get(l).unwrap().list().unwrap().clone()
    };
    fx.apply(vec![Operation::SetList {
        id: l,
        list: Some(Box::new(staggered)),
    }]);
    mastik_core::list::regenerate_outside_history(&mut fx.doc, &[l]);
    let rows: Vec<NodeId> = std::iter::once(item)
        .chain(fx.doc.get(l).unwrap().list().unwrap().copies.clone())
        .collect();
    assert_eq!(rows.len(), 3, "fixture: three rows");
    (fx, a, rows)
}

/// A list's stagger plays each row late by its place: the rows fading in from
/// the screen's timeline stand at 0.5, 0.3 and 0.1 a quarter second in, and a
/// row's own clock (its main nudging its inside) lags the same way.
///
/// flip: `pose_now` leaving out the row's own stagger → fails at "row 1
/// behind"; leaving out the owner's → fails at "its inside lags too".
#[test]
fn a_lists_stagger_plays_each_row_late_by_its_place() {
    let (fx, a, rows) = staggered_rows();
    let mut p = fx.play(a);
    p.tick(250.0);
    let fades: Vec<Option<f32>> = rows.iter().map(|r| drawn(&p, *r).0).collect();
    assert!(close(fades[0], 0.5), "the template on time: {fades:?}");
    assert!(close(fades[1], 0.3), "row 1 behind: {fades:?}");
    assert!(
        close(fades[2], 0.1),
        "row 2 a tenth of a second behind: {fades:?}"
    );
    let inside = |p: &Player, row: NodeId| {
        let dot = p.doc.get(row).unwrap().children()[0];
        drawn(p, dot).1.map(|v| v.x)
    };
    assert_eq!(inside(&p, rows[0]), Some(25.0), "the template's inside");
    assert_eq!(inside(&p, rows[2]), Some(5.0), "its inside lags too");
}

/// A list made again in play keeps its new rows on the timeline: they fade
/// in step with the screen's clock, and their own clocks run with it.
///
/// flip: `take_up_copies` not taking up the new copies' timelines → fails at
/// "row 1 still posed".
#[test]
fn a_list_made_again_in_play_keeps_its_rows_on_the_timeline() {
    let (fx, a, rows) = staggered_rows();
    let l = fx.doc.get(rows[0]).unwrap().parent().unwrap();
    let mut p = fx.play(a);
    p.tick(200.0);
    p.regenerate_list(l);
    p.tick(50.0);
    let now: Vec<NodeId> = std::iter::once(rows[0])
        .chain(p.doc.get(l).unwrap().list().unwrap().copies.clone())
        .collect();
    assert_ne!(now[1], rows[1], "fixture: new copies");
    let fades: Vec<Option<f32>> = now.iter().map(|r| drawn(&p, *r).0).collect();
    assert!(close(fades[1], 0.3), "row 1 still posed: {fades:?}");
    assert!(close(fades[2], 0.1), "row 2 still posed: {fades:?}");
    let dot = p.doc.get(now[2]).unwrap().children()[0];
    assert_eq!(drawn(&p, dot).1.map(|v| v.x), Some(5.0), "its own clock");
}

/// Play keeps ticking until the last row of a staggered list ends its run,
/// and stops once it has.
///
/// flip: `timelines_due` leaving out the stagger → fails at "the last row
/// still fading".
#[test]
fn a_staggered_list_keeps_play_ticking_until_its_last_row_ends() {
    let (fx, a, rows) = staggered_rows();
    let mut p = fx.play(a);
    p.tick(510.0);
    assert!(
        p.is_animating() && p.is_moving(),
        "the last row still fading: {:?}",
        drawn(&p, rows[2]).0
    );
    p.tick(200.0);
    assert!(close(drawn(&p, rows[2]).0, 1.0), "the last row in");
    assert!(!p.is_moving(), "every row has ended its run");
    assert_eq!(p.next_due(), None, "nothing waits");
}

/// Rows of a staggered list whose clocks are held show one still frame, so
/// play asks for no frame every frame across the stagger.
///
/// flip: `timelines_due` counting a held clock's stagger as running → fails at
/// "held rows ask for no frames".
#[test]
fn held_staggered_rows_ask_for_no_frames() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let (mut fx, a, rows) = staggered_rows();
    // Only the rows' own clocks play: the screen's fade goes.
    let mut ops = vec![Operation::SetTimeline {
        id: a,
        timeline: None,
    }];
    for r in &rows {
        let n = fx.doc.get(*r).unwrap();
        let mut own = n.tracks().to_vec();
        own.retain(|t| !t.by_parent);
        ops.push(Operation::SetTracks {
            id: *r,
            tracks: own,
        });
        ops.push(Operation::SetClock {
            id: *r,
            clock: InstanceClock {
                repeat: Some(Repeat::Hold),
                ..InstanceClock::default()
            },
        });
    }
    fx.apply(ops);
    assert!(
        mastik_core::list::stagger_of(&fx.doc, rows[2]) > 0.0,
        "fixture: the last row is late"
    );
    let mut p = fx.play(a);
    for step in 0..60 {
        assert!(
            !p.is_animating(),
            "held rows ask for no frames: at {} ms",
            step * 16
        );
        p.tick(16.0);
    }
}

/// A screen timeline asks for frames for as many passes as it repeats: one
/// played forever is still playing after three passes, one played twice
/// stops after its second.
///
/// flip: `timelines_due` counting one pass for *Forever* → fails at "Forever:
/// in its second pass".
#[test]
fn a_repeating_timeline_asks_for_frames_for_every_pass() {
    use mastik_core::motion::Repeat;
    for (repeat, forever) in [(Repeat::Forever, true), (Repeat::Times(2), false)] {
        let mut fx = Fx::new();
        let a = fx.frame("A", 0.0, 200.0, 100.0);
        let dot = fx.rect(a, "Dot", 0.0, 0.0, 10.0, 10.0);
        keyed(
            &mut fx,
            dot,
            vec![(Property::X, vec![key(0, 0.0), key(500, 20.0)])],
        );
        fx.apply(vec![Operation::SetTimeline {
            id: a,
            timeline: Some(Timeline {
                length_ms: 500,
                repeat,
                ..Timeline::default()
            }),
        }]);
        let mut p = fx.play(a);
        p.tick(900.0);
        assert!(p.is_animating(), "{repeat:?}: in its second pass");
        p.tick(800.0);
        match forever {
            true => assert!(p.is_animating(), "forever, three passes on"),
            false => assert!(!p.is_moving(), "twice, done"),
        }
    }
}

/// An instance's own clock schedules its frames: at twice the speed two
/// passes of a 500 ms timeline end at 500 ms; held with a delay, it asks
/// for one frame as the delay runs out and none after.
///
/// flip: `timelines_due` leaving out the speed → fails at "two passes at
/// twice the speed"; a held clock due at its start → fails at "held: no frame
/// every frame".
#[test]
fn an_instance_clock_schedules_its_frames() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let (mut fx, a, instance, [_, hover, _]) = super::button_set();
    keyed(
        &mut fx,
        hover,
        vec![(Property::X, vec![key(0, 0.0), key(500, 20.0)])],
    );
    timeline(&mut fx, hover, 500, Begin::AfterTransition);
    fx.apply(vec![Operation::SetClock {
        id: instance,
        clock: InstanceClock {
            repeat: Some(Repeat::Times(2)),
            speed: Some(2.0),
            ..InstanceClock::default()
        },
    }]);
    let mut p = fx.play(a);
    p.input(Input::PointerMove(Point::new(20.0, 20.0)));
    p.tick(490.0);
    assert!(p.is_animating(), "the second pass under way");
    p.tick(20.0);
    assert!(!p.is_moving(), "two passes at twice the speed");

    fx.apply(vec![Operation::SetClock {
        id: instance,
        clock: InstanceClock {
            repeat: Some(Repeat::Hold),
            delay_ms: Some(200),
            ..InstanceClock::default()
        },
    }]);
    let mut p = fx.play(a);
    p.input(Input::PointerMove(Point::new(20.0, 20.0)));
    let at = p.now();
    assert!(!p.is_animating(), "held: no frame every frame");
    assert_eq!(p.next_due(), Some(at + 200.0), "due as the delay runs out");
    p.tick(250.0);
    assert!(!p.is_moving(), "held, nothing after");
    assert_eq!(p.next_due(), None);
}

/// An instance root keyed by both of its timelines takes both poses: its
/// main's scale on its own clock and the screen's move on the screen's.
///
/// flip: `pose_now` taking the first owner's pose alone → fails at "scaled
/// by its main" or "moved by the screen".
#[test]
fn an_instance_root_keyed_by_both_timelines_takes_both() {
    let (mut fx, a, instance, [rest, ..]) = super::button_set();
    keyed(
        &mut fx,
        rest,
        vec![(Property::ScaleX, vec![key(0, 1.0), key(500, 2.0)])],
    );
    timeline(&mut fx, rest, 500, Begin::AfterTransition);
    // The instance's copy of its main's track, and its own on the screen.
    let pulse = fx.doc.get(rest).unwrap().tracks()[0].clone();
    let slide = Keyed::new(
        fx.ids.mint_item(),
        Track {
            property: Property::X,
            keys: vec![key(0, 0.0), key(500, 100.0)],
            by_parent: true,
        },
    );
    fx.apply(vec![Operation::SetTracks {
        id: instance,
        tracks: vec![pulse, slide],
    }]);
    timeline(&mut fx, a, 500, Begin::AfterTransition);
    let mut p = fx.play(a);
    assert_eq!(
        p.timelines.layers.get(&instance).map(Vec::len),
        Some(2),
        "fixture: two owners"
    );
    p.tick(250.0);
    let s = p.scene();
    let t = s
        .patches
        .iter()
        .find(|x| x.node == instance)
        .and_then(|x| x.transform)
        .expect("posed");
    let c = t.as_coeffs();
    assert!(
        (c[0] - 1.5).abs() < 1e-9 && (c[3] - 1.0).abs() < 1e-9,
        "scaled by its main: {c:?}"
    );
    // The 80×30 root placed at 10,10, its centre moved 50 right.
    let centre = t * Point::new(40.0, 15.0);
    assert!(
        (centre - Point::new(100.0, 25.0)).hypot() < 1e-9,
        "moved by the screen: {centre:?}"
    );
}

/// A layer on a path plays along the path's shape from where it stands: half
/// way along an L of two 100 px strokes it has moved 100 px right.
///
/// flip: `Player::pose_now` leaving out `keying::follow` → fails at "posed",
/// the pose then being neutral.
#[test]
fn a_layer_plays_along_its_path() {
    let mut fx = Fx::new();
    let screen = fx.frame("Screen", 0.0, 300.0, 300.0);
    let mut path = mastik_core::kurbo::BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((100.0, 0.0));
    path.line_to((100.0, 100.0));
    let route = fx.node(
        screen,
        "Route",
        NodeKind::Path {
            path,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        },
        (20.0, 30.0),
    );
    let card = fx.rect(screen, "Card", 40.0, 60.0, 20.0, 10.0);
    keyed(
        &mut fx,
        card,
        vec![(
            Property::Path {
                layer: route,
                turn: false,
            },
            vec![key(0, 0.0), key(1000, 1.0)],
        )],
    );
    timeline(&mut fx, screen, 1000, Begin::AfterTransition);
    let mut p = fx.play(screen);
    p.tick(500.0);
    let (_, at) = drawn(&p, card);
    let at = at.expect("posed");
    assert!(
        (at - Vec2::new(100.0, 0.0)).hypot() < 1e-3,
        "along the path: {at:?}"
    );
    p.tick(250.0);
    let (_, at) = drawn(&p, card);
    assert!((at.expect("posed") - Vec2::new(100.0, 50.0)).hypot() < 1e-3);
}

/// A scrolling screen A (200×100, 500 tall inside) whose *Title* fades in over
/// a 1 s timeline driven by `drive` of A's id.
fn scrolled(drive: impl Fn(NodeId) -> mastik_core::motion::Drive) -> (Fx, NodeId, NodeId) {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    fx.play_settings(
        a,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    let title = fx.rect(a, "Title", 10.0, 10.0, 100.0, 40.0);
    fx.rect(a, "Long", 0.0, 100.0, 10.0, 400.0);
    keyed(
        &mut fx,
        title,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    fx.apply(vec![Operation::SetTimeline {
        id: a,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: drive(a),
            ..Timeline::default()
        }),
    }]);
    (fx, a, title)
}

/// A timeline following a frame's scroll stands at its offset's share of the
/// range, whatever time it is, and asks for no frames of its own; reduced
/// motion holds the design.
///
/// flip: `Player::timeline_ms` reading the clock for a scroll drive → fails at
/// "at the top, the first key".
#[test]
fn a_timeline_follows_its_frames_scroll() {
    use mastik_core::motion::Drive;
    let (fx, a, title) = scrolled(|a| Drive::Scroll {
        frame: Some(a),
        from: 0.0,
        to: 200.0,
    });
    let mut p = fx.play(a);
    p.tick(5000.0);
    assert!(close(drawn(&p, title).0, 0.0), "at the top, the first key");
    p.input(Input::Wheel {
        at: Point::new(20.0, 20.0),
        delta: Vec2::new(0.0, 50.0),
    });
    assert_eq!(
        p.scroll_offset(a),
        Vec2::new(0.0, 50.0),
        "fixture: scrolled"
    );
    p.tick(16.0);
    assert!(
        close(drawn(&p, title).0, 0.25),
        "a quarter of the way down: {:?}",
        drawn(&p, title).0
    );
    assert!(!p.is_animating(), "time moves nothing");
    p.input(Input::ReduceMotion(true));
    assert_eq!(drawn(&p, title).0, None, "the design");
}

/// A timeline following the screen's own scroll reads the stage's offset, which
/// the window sets.
///
/// flip: `Player::offset_along` reading 0 for the stage → fails at "half way".
#[test]
fn a_timeline_follows_the_stages_scroll() {
    use mastik_core::motion::Drive;
    let (fx, a, title) = scrolled(|_| Drive::Scroll {
        frame: None,
        from: 100.0,
        to: 300.0,
    });
    let mut p = fx.play(a);
    p.set_stage_scroll(200.0, 100.0);
    p.tick(16.0);
    assert!(
        close(drawn(&p, title).0, 0.5),
        "half way: {:?}",
        drawn(&p, title).0
    );
    p.set_stage_scroll(0.0, 100.0);
    p.tick(16.0);
    assert!(
        close(drawn(&p, title).0, 0.0),
        "held at From above the range"
    );
}

/// A take records the stage's scroll, so its replay draws a timeline following
/// the screen's own scroll as the run did.
///
/// flip: `set_stage_scroll` not recording into a take → fails at "the replay".
#[test]
fn a_take_replays_the_stages_scroll() {
    use mastik_core::motion::Drive;
    let (fx, a, title) = scrolled(|_| Drive::Scroll {
        frame: None,
        from: 100.0,
        to: 300.0,
    });
    let mut p = fx.play(a);
    p.record();
    p.tick(16.0);
    p.set_stage_scroll(200.0, 100.0);
    p.tick(16.0);
    let run = drawn(&p, title).0;
    assert!(close(run, 0.5), "the run: {run:?}");
    let take = p.stop_recording().expect("a take");
    let mut replay = crate::Replay::new(&fx.doc, take, PLAYER).unwrap();
    replay.finish();
    let got = drawn(replay.player(), title).0;
    assert!(close(got, 0.5), "the replay: {got:?}");
}

/// An instance of a main whose timeline plays in view stands at the share of
/// its range its own use has crossed: a 30 px tall button just below a 100 px
/// view is half in once the stage has scrolled 25 px.
///
/// flip: `ViewRange::progress` measuring from the view's top rather than its
/// bottom → fails at "below the view, the first key".
#[test]
fn an_in_view_main_follows_each_use_through_the_view() {
    use mastik_core::motion::{Drive, ViewRange};
    let (mut fx, a, instance, [rest, ..]) = super::button_set();
    keyed(
        &mut fx,
        rest,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    fx.apply(vec![
        Operation::SetTimeline {
            id: rest,
            timeline: Some(Timeline {
                length_ms: 1000,
                drive: Drive::View(ViewRange::Enter),
                ..Timeline::default()
            }),
        },
        Operation::SetTransform {
            id: instance,
            transform: Affine::translate((10.0, 110.0)),
        },
    ]);
    let mut p = fx.play(a);
    p.set_stage_scroll(0.0, 100.0);
    p.tick(16.0);
    assert!(
        close(drawn(&p, instance).0, 0.0),
        "below the view, the first key"
    );
    p.set_stage_scroll(25.0, 100.0);
    p.tick(16.0);
    assert!(
        close(drawn(&p, instance).0, 0.5),
        "half entered: {:?}",
        drawn(&p, instance).0
    );
}

/// A main *Badge* (80×30) fading in over a 1 s timeline driven by `drive`,
/// and screen *A* (200×100) holding a scrolling *Feed* (200×100, 500 tall
/// inside) with a use of the badge at `at` in it. Returns A, the feed and the
/// use.
fn badge_in_a_feed(drive: mastik_core::motion::Drive, at: (f64, f64)) -> (Fx, [NodeId; 3]) {
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let feed = fx.node(a, "Feed", frame_kind(200.0, 100.0), (0.0, 0.0));
    fx.rect(feed, "Long", 0.0, 0.0, 10.0, 500.0);
    fx.play_settings(
        feed,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    let main = fx.frame("Badge", 600.0, 80.0, 30.0);
    fx.apply(vec![Operation::SetComponent {
        id: main,
        component: true,
    }]);
    keyed(
        &mut fx,
        main,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    fx.apply(vec![Operation::SetTimeline {
        id: main,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive,
            ..Timeline::default()
        }),
    }]);
    let badge = super::row_instance(&mut fx, main, feed);
    fx.apply(vec![Operation::SetTransform {
        id: badge,
        transform: Affine::translate(at),
    }]);
    (fx, [a, feed, badge])
}

/// Scroll `amount` down at `at`, and check the frame `f` took it.
fn wheel(p: &mut Player, at: (f64, f64), amount: Vec2, f: NodeId) {
    p.input(Input::Wheel {
        at: Point::new(at.0, at.1),
        delta: amount,
    });
    assert_eq!(p.scroll_offset(f), amount, "fixture: scrolled");
    p.tick(16.0);
}

/// A main's timeline following no named frame follows the nearest scrolling
/// frame above each use, not the stage.
///
/// flip: `scrolled_share` reading the stage for a use → fails at "its feed's
/// scroll".
#[test]
fn a_mains_scroll_timeline_follows_the_feed_above_its_use() {
    use mastik_core::motion::Drive;
    let drive = Drive::Scroll {
        frame: None,
        from: 0.0,
        to: 100.0,
    };
    let (fx, [a, feed, badge]) = badge_in_a_feed(drive, (10.0, 10.0));
    let mut p = fx.play(a);
    wheel(&mut p, (150.0, 50.0), Vec2::new(0.0, 50.0), feed);
    let o = drawn(&p, badge).0;
    assert!(close(o, 0.5), "its feed's scroll: {o:?}");
}

/// A use inside a scrolling frame plays its main's in-view timeline against
/// that frame's view: 30 tall just below a 100 tall feed, it is half in once
/// the feed has scrolled 15.
///
/// flip: `in_view` leaving out the frame's offset → fails at "half entered
/// the feed".
#[test]
fn a_use_in_a_scrolling_frame_enters_that_frames_view() {
    use mastik_core::motion::{Drive, ViewRange};
    let (fx, [a, feed, badge]) = badge_in_a_feed(Drive::View(ViewRange::Enter), (10.0, 100.0));
    let mut p = fx.play(a);
    p.tick(16.0);
    assert!(close(drawn(&p, badge).0, 0.0), "below the feed's view");
    wheel(&mut p, (150.0, 50.0), Vec2::new(0.0, 15.0), feed);
    let o = drawn(&p, badge).0;
    assert!(close(o, 0.5), "half entered the feed: {o:?}");
}

/// In view measures the use and its scroller by their boxes, as CSS measures
/// their border boxes: an 8 px outside stroke on either moves nothing.
///
/// flip: `in_view` measuring the stroked world bounds → fails at "by the
/// boxes".
#[test]
fn in_view_measures_boxes_not_strokes() {
    use mastik_core::motion::{Drive, ViewRange};
    use mastik_core::node::{Stroke, StrokeAlign};
    let (mut fx, [a, feed, badge]) = badge_in_a_feed(Drive::View(ViewRange::Enter), (10.0, 100.0));
    for id in [feed, badge] {
        let item = fx.ids.mint_item();
        fx.apply(vec![Operation::SetStrokes {
            id,
            strokes: vec![Keyed::new(
                item,
                Stroke {
                    brush: Brush::Solid(Color::BLACK).into(),
                    width: 8.0,
                    align: StrokeAlign::Outside,
                    ..Default::default()
                },
            )],
        }]);
    }
    let mut p = fx.play(a);
    wheel(&mut p, (150.0, 50.0), Vec2::new(0.0, 15.0), feed);
    let o = drawn(&p, badge).0;
    assert!(close(o, 0.5), "by the boxes: {o:?}");
}

/// A main's timeline naming a scrolling frame inside the main follows each
/// use's own copy of it.
///
/// flip: `scrolled_share` without `resolve_target` → fails at "the use's own
/// list".
#[test]
fn a_mains_named_frame_is_each_uses_own() {
    use mastik_core::motion::Drive;
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let main = fx.frame("Card", 600.0, 100.0, 60.0);
    fx.apply(vec![Operation::SetComponent {
        id: main,
        component: true,
    }]);
    let inner = fx.node(main, "Inner", frame_kind(80.0, 60.0), (0.0, 0.0));
    fx.rect(inner, "Rows", 0.0, 0.0, 80.0, 300.0);
    fx.play_settings(
        inner,
        LayerPlay {
            scroll: ScrollAxis::Vertical,
            ..LayerPlay::default()
        },
    );
    keyed(
        &mut fx,
        main,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    fx.apply(vec![Operation::SetTimeline {
        id: main,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: Some(inner),
                from: 0.0,
                to: 100.0,
            },
            ..Timeline::default()
        }),
    }]);
    let card = super::row_instance(&mut fx, main, a);
    let own = fx.doc.get(card).unwrap().children()[0];
    let mut p = fx.play(a);
    // The use at 10,10, its list 10..90 across.
    wheel(&mut p, (50.0, 40.0), Vec2::new(0.0, 50.0), own);
    let o = drawn(&p, card).0;
    assert!(close(o, 0.5), "the use's own list: {o:?}");
}

/// A screen's timeline following a sideways carousel reads its offset across.
///
/// flip: `offset_along` reading down for a sideways frame → fails at "a
/// quarter across".
#[test]
fn a_timeline_follows_a_carousel_across() {
    use mastik_core::motion::Drive;
    let mut fx = Fx::new();
    let a = fx.frame("A", 0.0, 200.0, 100.0);
    let carousel = fx.node(a, "Carousel", frame_kind(200.0, 40.0), (0.0, 50.0));
    fx.rect(carousel, "Cards", 0.0, 0.0, 600.0, 40.0);
    fx.play_settings(
        carousel,
        LayerPlay {
            scroll: ScrollAxis::Horizontal,
            ..LayerPlay::default()
        },
    );
    let title = fx.rect(a, "Title", 10.0, 10.0, 100.0, 30.0);
    keyed(
        &mut fx,
        title,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    fx.apply(vec![Operation::SetTimeline {
        id: a,
        timeline: Some(Timeline {
            length_ms: 1000,
            drive: Drive::Scroll {
                frame: Some(carousel),
                from: 0.0,
                to: 200.0,
            },
            ..Timeline::default()
        }),
    }]);
    let mut p = fx.play(a);
    wheel(&mut p, (100.0, 70.0), Vec2::new(50.0, 0.0), carousel);
    let o = drawn(&p, title).0;
    assert!(close(o, 0.25), "a quarter across: {o:?}");
}

/// The design holds where a scroll drive's named frame no longer scrolls.
/// (In view on a screen is refused by the document, so play never meets it.)
///
/// flip: `scrolled_share` reading a named frame's offset whether it scrolls →
/// fails at "a frame that stopped scrolling".
#[test]
fn a_scroll_drive_with_nothing_to_follow_holds_the_design() {
    use mastik_core::motion::Drive;
    let (mut fx, a, title) = scrolled(|a| Drive::Scroll {
        frame: Some(a),
        from: 100.0,
        to: 200.0,
    });
    fx.play_settings(a, LayerPlay::default());
    let mut p = fx.play(a);
    p.tick(16.0);
    assert_eq!(drawn(&p, title).0, None, "a frame that stopped scrolling");
}

/// A list's stagger does not apply under a scroll drive: every row stands at
/// the scroll's share.
///
/// flip: `timeline_ms` taking the stagger off a scroll's time → fails at
/// "every row at the scroll's share".
#[test]
fn a_staggered_list_under_a_scroll_drive_plays_in_step() {
    use mastik_core::motion::Drive;
    let (mut fx, a, rows) = staggered_rows();
    fx.apply(vec![Operation::SetTimeline {
        id: a,
        timeline: Some(Timeline {
            length_ms: 500,
            drive: Drive::Scroll {
                frame: None,
                from: 0.0,
                to: 100.0,
            },
            ..Timeline::default()
        }),
    }]);
    let mut p = fx.play(a);
    p.set_stage_scroll(50.0, 100.0);
    p.tick(16.0);
    let fades: Vec<Option<f32>> = rows.iter().map(|r| drawn(&p, *r).0).collect();
    assert!(
        fades.iter().all(|o| close(*o, 0.5)),
        "every row at the scroll's share: {fades:?}"
    );
}

/// `badge_in_a_feed` over time, its main starting on entering the view.
fn badge_entering_a_feed(at: (f64, f64)) -> (Fx, [NodeId; 3]) {
    let (mut fx, ids) = badge_in_a_feed(mastik_core::motion::Drive::Time, at);
    let main = mastik_core::component::main_of(&fx.doc, ids[2]).unwrap();
    timeline(&mut fx, main, 1000, Begin::InView);
    (fx, ids)
}

/// A use that starts on entering the view stands at its first key while its box
/// only touches the feed's foot, asking for no frames, then plays over time, late
/// by its own delay, once: scrolled away and back it plays on.
///
/// flip: `motion::shows` taking a flush box → fails at "only a scroll brings it
/// in".
#[test]
fn a_use_starts_once_when_it_enters_the_view() {
    let (mut fx, [a, feed, badge]) = badge_entering_a_feed((10.0, 100.0));
    fx.apply(vec![Operation::SetClock {
        id: badge,
        clock: mastik_core::motion::InstanceClock {
            delay_ms: Some(200),
            ..Default::default()
        },
    }]);
    let mut p = fx.play(a);
    p.tick(100.0);
    assert!(close(drawn(&p, badge).0, 0.0), "flush with the fold");
    assert!(!p.is_moving(), "only a scroll brings it in");
    wheel(&mut p, (150.0, 50.0), Vec2::new(0.0, 20.0), feed);
    assert!(p.is_moving(), "entered");
    p.tick(684.0);
    let o = drawn(&p, badge).0;
    assert!(close(o, 0.5), "half in, its delay taken: {o:?}");
    let scroll = |p: &mut Player, by: f64| {
        p.input(Input::Wheel {
            at: Point::new(150.0, 50.0),
            delta: Vec2::new(0.0, by),
        });
    };
    scroll(&mut p, -20.0);
    p.tick(250.0);
    let o = drawn(&p, badge).0;
    assert!(close(o, 0.75), "out of view, it plays on: {o:?}");
    p.tick(300.0);
    scroll(&mut p, 20.0);
    p.tick(100.0);
    assert!(close(drawn(&p, badge).0, 1.0), "back in view, it is done");
    assert!(!p.is_moving(), "and plays no more");
}

/// A use already in view when its screen is shown starts with it, not at the
/// first look.
///
/// flip: `start_shown` starting an unmissed clock at `now` → fails at the
/// assertion.
#[test]
fn a_use_in_view_from_the_first_starts_with_its_screen() {
    let (fx, [a, _, badge]) = badge_entering_a_feed((10.0, 10.0));
    let mut p = fx.play(a);
    p.tick(500.0);
    let o = drawn(&p, badge).0;
    assert!(close(o, 0.5), "from when the screen was shown: {o:?}");
}

/// Against the screen's own scroll a use waits for the window to say what
/// shows, asking for frames until it has, and starts as the stage scrolls it in;
/// a take replays it at the same moment.
///
/// flip: `shows` reading the stage before it is told → fails at "not told yet",
/// since an untold stage shows the whole screen.
#[test]
fn a_use_enters_the_stages_view() {
    let (mut fx, a, instance, [rest, ..]) = super::button_set();
    keyed(
        &mut fx,
        rest,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    timeline(&mut fx, rest, 1000, Begin::InView);
    fx.apply(vec![Operation::SetTransform {
        id: instance,
        transform: Affine::translate((10.0, 60.0)),
    }]);
    let mut p = fx.play(a);
    p.record();
    p.tick(300.0);
    assert!(close(drawn(&p, instance).0, 0.0), "not told yet");
    assert!(p.is_moving(), "so the shell draws another frame");
    p.set_stage_scroll(0.0, 50.0);
    p.tick(300.0);
    assert!(close(drawn(&p, instance).0, 0.0), "below the view");
    p.set_stage_scroll(20.0, 50.0);
    p.tick(500.0);
    let run = drawn(&p, instance).0;
    assert!(close(run, 0.5), "from when it scrolled in: {run:?}");
    let take = p.stop_recording().expect("a take");
    let mut replay = crate::Replay::new(&fx.doc, take, PLAYER).unwrap();
    replay.finish();
    let got = drawn(replay.player(), instance).0;
    assert!(close(got, 0.5), "the replay: {got:?}");
}

/// A screen just shown is not measured against the stage the last one left: its
/// uses wait until the window tells it, the same numbers said again included.
///
/// flip: `show` leaving `stage_told` set → fails at "not by the old stage".
#[test]
fn a_screen_just_shown_waits_for_its_own_stage() {
    let (mut fx, a, instance, [rest, ..]) = super::button_set();
    keyed(
        &mut fx,
        rest,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    timeline(&mut fx, rest, 1000, Begin::InView);
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    fx.on(
        b,
        Trigger::Click,
        vec![Action::Navigate {
            to: a,
            transition: Transition::INSTANT,
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(b);
    p.set_stage_scroll(0.0, 100.0);
    p.input(Input::PointerDown(Point::new(190.0, 90.0)));
    p.input(Input::PointerUp(Point::new(190.0, 90.0)));
    assert_eq!(p.screen(), a, "fixture: shown");
    p.tick(500.0);
    assert!(close(drawn(&p, instance).0, 0.0), "not by the old stage");
    p.set_stage_scroll(0.0, 100.0);
    let o = drawn(&p, instance).0;
    assert!(close(o, 0.5), "then from when it was shown: {o:?}");
}

/// Rows of a list made again in play that already show are not replayed: they
/// run from when the screen was shown, each late by its stagger.
///
/// flip: `take_up_timelines` handing a new row a clock that `missed` → fails at
/// "in step".
#[test]
fn a_row_made_again_on_screen_does_not_enter_again() {
    let (mut fx, a, rows) = staggered_rows();
    let main = mastik_core::component::main_of(&fx.doc, rows[0]).unwrap();
    timeline(&mut fx, main, 500, Begin::InView);
    let l = fx.doc.get(rows[0]).unwrap().parent().unwrap();
    let mut p = fx.play(a);
    p.set_stage_scroll(0.0, 200.0);
    p.tick(250.0);
    p.regenerate_list(l);
    p.tick(50.0);
    let last = *p.doc.get(l).unwrap().list().unwrap().copies.last().unwrap();
    assert_ne!(last, rows[2], "fixture: a new copy");
    let dot = p.doc.get(last).unwrap().children()[0];
    assert_eq!(drawn(&p, dot).1.map(|v| v.x), Some(10.0), "in step");
}

/// A row made again in play out of view waits there, and enters when the stage
/// scrolls it in, late by its stagger.
///
/// flip: `take_up_timelines` giving every new row the frame's clock → fails at
/// "it waits".
#[test]
fn a_row_made_again_out_of_view_waits_to_enter() {
    let (mut fx, a, rows) = staggered_rows();
    let main = mastik_core::component::main_of(&fx.doc, rows[0]).unwrap();
    timeline(&mut fx, main, 500, Begin::InView);
    let l = fx.doc.get(rows[0]).unwrap().parent().unwrap();
    let mut p = fx.play(a);
    p.set_stage_scroll(0.0, 30.0);
    p.tick(250.0);
    p.regenerate_list(l);
    let last = *p.doc.get(l).unwrap().list().unwrap().copies.last().unwrap();
    assert_ne!(last, rows[2], "fixture: a new copy");
    let dot = p.doc.get(last).unwrap().children()[0];
    p.tick(50.0);
    let x = |p: &Player| drawn(p, dot).1.map_or(0.0, |v| v.x);
    assert_eq!(x(&p), 0.0, "it waits");
    p.set_stage_scroll(0.0, 200.0);
    p.tick(300.0);
    assert!(
        (x(&p) - 10.0).abs() < 1e-6,
        "from when it showed: {}",
        x(&p)
    );
}

/// `button_set` with its Rest main fading in over a second from entering the
/// view, for a use anywhere.
fn entering_button() -> (Fx, NodeId, NodeId, NodeId) {
    let (mut fx, a, instance, [rest, ..]) = super::button_set();
    keyed(
        &mut fx,
        rest,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    timeline(&mut fx, rest, 1000, Begin::InView);
    (fx, a, instance, rest)
}

/// A use in an overlay is not measured against the scroll of the screen under it:
/// opened over a screen scrolled far down, it enters at once.
///
/// flip: `shows` without its overlay arm → fails at "half played".
#[test]
fn a_use_in_an_overlay_enters_whatever_the_screens_scroll() {
    let (mut fx, a, _, rest) = entering_button();
    let sheet = fx.frame("Sheet", 300.0, 100.0, 50.0);
    let used = super::row_instance(&mut fx, rest, sheet);
    let open = fx.rect(a, "Open", 150.0, 50.0, 40.0, 40.0);
    fx.on(
        open,
        Trigger::Click,
        vec![Action::OpenOverlay {
            overlay: sheet,
            settings: OverlaySettings::default(),
            transition: Transition::INSTANT,
        }],
    );
    let mut p = fx.play(a);
    p.set_stage_scroll(500.0, 100.0);
    click(&mut p, 160.0, 60.0);
    assert_eq!(p.overlays(), vec![sheet], "fixture: open");
    p.tick(500.0);
    let o = drawn(&p, used).0;
    assert!(close(o, 0.5), "half played: {o:?}");
}

/// *Change state* into a variant that starts on entering the view, already in it,
/// starts it once the morph ends.
///
/// flip: `first_clock` waiting from now rather than the move's end → fails at "the
/// first key as the morph ends".
#[test]
fn a_change_of_state_in_view_enters_after_the_morph() {
    let (mut fx, a, instance, [_, hover, _]) = super::button_set();
    keyed(
        &mut fx,
        hover,
        vec![(Property::Opacity, vec![key(0, 0.0), key(1000, 1.0)])],
    );
    timeline(&mut fx, hover, 1000, Begin::InView);
    let go = fx.rect(a, "Go", 150.0, 50.0, 40.0, 40.0);
    fx.on(
        go,
        Trigger::Click,
        vec![Action::ChangeState {
            instance,
            to: hover,
            transition: linear(TransitionKind::SmartAnimate, 300),
        }],
    );
    let mut p = fx.play(a);
    p.set_stage_scroll(0.0, 100.0);
    click(&mut p, 160.0, 60.0);
    p.tick(300.0);
    let o = drawn(&p, instance).0;
    assert!(close(o, 0.0), "the first key as the morph ends: {o:?}");
    p.tick(500.0);
    let o = drawn(&p, instance).0;
    assert!(close(o, 0.5), "half way after it: {o:?}");
}

/// A use still waiting below the view when its screen is left holds its first key
/// while the screen is drawn leaving, then its clock goes.
///
/// flip: `stop_timeline` leaving a waiting clock alone → fails at "gone once A is
/// not drawn".
#[test]
fn a_waiting_use_goes_with_its_screen() {
    let (mut fx, a, instance, _) = entering_button();
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    fx.apply(vec![Operation::SetTransform {
        id: instance,
        transform: Affine::translate((10.0, 60.0)),
    }]);
    fx.on(
        a,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: linear(TransitionKind::Dissolve, 200),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(a);
    p.set_stage_scroll(0.0, 50.0);
    p.tick(100.0);
    click(&mut p, 150.0, 20.0);
    assert_eq!(p.screen(), b, "fixture: left");
    p.tick(100.0);
    assert!(close(drawn(&p, instance).0, 0.0), "held while it leaves");
    p.tick(150.0);
    assert!(
        !p.timelines.clocks.contains_key(&instance),
        "gone once A is not drawn"
    );
}

/// A re-clone that cuts the move short lets a use in view start with the cut, not
/// when the move would have ended.
///
/// flip: `Player::reclone` moving only running clocks → fails at "started with the
/// cut".
#[test]
fn a_re_clone_cutting_the_move_lets_a_use_in_view_start() {
    let (mut fx, a, instance, _) = entering_button();
    let doomed = fx.rect(a, "Doomed", 150.0, 5.0, 5.0, 5.0);
    let b = fx.frame("B", 300.0, 200.0, 100.0);
    fx.on(
        b,
        Trigger::Click,
        vec![Action::Navigate {
            to: a,
            transition: linear(TransitionKind::Push, 300),
            keep_scroll: false,
        }],
    );
    let mut p = fx.play(b);
    click(&mut p, 190.0, 90.0);
    p.set_stage_scroll(0.0, 100.0);
    p.tick(100.0);
    p.commit(Transaction(vec![Operation::DeleteNode { id: doomed }]))
        .unwrap();
    let tx = Transaction(vec![Operation::SetName {
        id: doomed,
        name: "Renamed".into(),
    }]);
    fx.doc.apply(&tx).unwrap();
    p.apply_edit(&tx).unwrap();
    assert!(p.anims.screen.is_none(), "fixture: the move was cut");
    p.tick(100.0);
    let o = drawn(&p, instance).0;
    assert!(close(o, 0.1), "started with the cut: {o:?}");
}
