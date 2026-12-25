//! Motion mode in the app: its switch, the playhead's layer under the previews,
//! keys from the fields and the panel, and the keys that step the playhead.

use crate::app::MastikApp;
use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size};
use mastik_core::motion::{Ease, Key, Property, Track, Value};
use mastik_core::{Document, IdSource, Keyed, NodeId, NodeKind, Operation, Transaction};

struct F {
    ctx: egui::Context,
    app: MastikApp,
    screen: NodeId,
    card: NodeId,
}

/// A headless app on a page holding a screen with a selected 100×50 card at
/// (20, 30), whose x is keyed 0 → 40 over half a second.
fn fixture() -> F {
    let ctx = crate::theme::test_context();
    crate::theme::install(&ctx);
    let mut app = MastikApp::headless(&ctx);
    let mut ids = IdSource::new(0x4E);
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
    let track = Keyed::new(
        ids.mint_item(),
        Track {
            property: Property::X,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::Curve(mastik_core::prototype::Easing::Linear),
                },
                Key {
                    ms: 500,
                    value: Value::Number(40.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    doc.apply(&Transaction(vec![
        frame(screen, page, Size::new(400.0, 400.0), (0.0, 0.0), "Screen"),
        frame(card, screen, Size::new(100.0, 50.0), (20.0, 30.0), "Card"),
        Operation::SetTracks {
            id: card,
            tracks: vec![track],
        },
    ]))
    .unwrap();
    app.session.adopt_document(doc, None);
    app.session.selection.set_one(card);
    F {
        ctx,
        app,
        screen,
        card,
    }
}

fn drawn_x(f: &F) -> f64 {
    f.app
        .session
        .preview_world_transform(f.card)
        .unwrap()
        .translation()
        .x
}

/// Motion mode's switch sits after undo and redo and before Prototype mode, and
/// the two modes exclude each other, saying both changes in one sentence.
///
/// flip: `set_motion_mode` leaving Prototype mode on → fails at "motion mode
/// turns prototype mode off".
#[test]
fn motion_mode_follows_redo_and_excludes_prototype_mode() {
    use crate::theme::icon;
    let mut f = fixture();
    let out = f.ctx.run_ui(Default::default(), |ui| f.app.top_bar(ui));
    let x = |glyph: &str| {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == glyph => Some(t.pos.x),
            _ => None,
        })
    };
    let (redo, motion, proto) = (
        x(icon::ARROW_U_UP_RIGHT).expect("redo"),
        x(icon::MOTION).expect("the motion switch"),
        x(icon::PROTOTYPE).expect("prototype mode"),
    );
    assert!(redo < motion && motion < proto, "{redo} {motion} {proto}");
    f.app.set_prototype_mode(true);
    f.app.set_motion_mode(true);
    assert!(
        !f.app.prototype_mode(),
        "motion mode turns prototype mode off"
    );
    assert_eq!(
        f.app.session.status().text,
        "Motion mode on, Prototype mode off"
    );
    f.app.set_prototype_mode(true);
    assert!(!f.app.motion_mode(), "prototype mode turns motion mode off");
    assert_eq!(
        f.app.session.status().text,
        "Prototype mode on, Motion mode off"
    );
}

/// With the playhead at the end, the card is drawn where its track puts it, and
/// leaving Motion mode draws the design again.
///
/// flip: `clear_preview` dropping the playhead's layer → fails at "posed".
#[test]
fn the_playhead_draws_the_scope_and_leaving_drops_it() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    assert_eq!(
        f.app.session.motion.scope,
        Some(f.screen),
        "the scope follows the selection"
    );
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    assert!((drawn_x(&f) - 60.0).abs() < 1e-6, "posed: {}", drawn_x(&f));
    f.app.set_motion_mode(false);
    assert!((drawn_x(&f) - 20.0).abs() < 1e-6, "the design again");
}

/// The selection's box, which the resize handles stand on, is the posed width
/// at the playhead, not the committed one.
///
/// flip: `clear_preview` dropping the playhead's layer → fails at "the posed
/// width".
#[test]
fn the_selection_box_follows_a_posed_width() {
    let mut f = fixture();
    let wide = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::Width,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(100.0),
                    ease: Ease::Curve(mastik_core::prototype::Easing::Linear),
                },
                Key {
                    ms: 500,
                    value: Value::Number(200.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    let mut tracks = f.app.session.doc.get(f.card).unwrap().tracks().to_vec();
    tracks.push(wide);
    assert!(f.app.session.commit(Transaction(vec![Operation::SetTracks {
        id: f.card,
        tracks,
    }])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    let b = f.app.session.preview_local_box(f.card).unwrap();
    assert!((b.width() - 200.0).abs() < 1e-6, "the posed width: {b:?}");
}

/// Snapping reads the playhead: a posed layer is a target where it is drawn,
/// and a move snaps its box from there.
///
/// flip: `shape_targets` leaving the posed layers to `snap::targets` → fails at
/// "the drawn card is a target".
#[test]
fn snapping_reads_the_playhead() {
    use mastik_core::kurbo::Rect;
    let mut f = fixture();
    f.app.canvas_px = (800, 600);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let targets = f.app.snapping(&[]).targets;
    assert!(
        targets.contains(&Rect::new(60.0, 30.0, 160.0, 80.0)),
        "the drawn card is a target: {targets:?}"
    );
    assert!(
        !targets.contains(&Rect::new(20.0, 30.0, 120.0, 80.0)),
        "and not its stored place: {targets:?}"
    );
    assert_eq!(
        f.app.session.playhead_bounds(f.card),
        Some(Rect::new(60.0, 30.0, 160.0, 80.0)),
        "a move's box starts where the card is drawn"
    );
}

/// A move committed at the playhead keys x there and names the step for it.
///
/// flip: `commit_inner` skipping `motion::rewrite` → fails at "keyed at the
/// playhead".
#[test]
fn a_move_at_the_playhead_is_a_key_edit() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let design = f.app.session.doc.get(f.card).unwrap().transform();
    f.app
        .session
        .name_step("Move", crate::theme::icon::ARROWS_OUT_CARDINAL);
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetTransform {
        id: f.card,
        transform: Affine::translate((5.0, 0.0)) * design,
    }])));
    let n = f.app.session.doc.get(f.card).unwrap();
    let key = n.tracks()[0].key_at(500).unwrap().value.number().unwrap();
    assert!((key - 45.0).abs() < 1e-6, "keyed at the playhead: {key}");
    assert_eq!(n.transform(), design, "the design stays");
    let step = f
        .app
        .session
        .history
        .done()
        .last()
        .map(|s| s.note.label.clone());
    assert_eq!(step.as_deref(), Some("Key Card x"));
}

/// An in-flow item the playhead moves and turns is drawn on the canvas where
/// the playhead poses it, as the player draws it, not re-laid in its slot.
///
/// flip: `flex_relayout` re-laying a posed layer it sees turned → fails at
/// "drawn as posed".
#[test]
fn a_laid_out_item_the_playhead_turns_is_drawn_as_posed() {
    use mastik_core::container::{Display, Flex, FlexDirection};
    let mut f = fixture();
    let (screen, card) = (f.screen, f.card);
    let mut tracks = f.app.session.doc.get(card).unwrap().tracks().to_vec();
    tracks.push(Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::Rotation,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::default(),
                },
                Key {
                    ms: 500,
                    value: Value::Number(45.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    ));
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetDisplay {
            id: screen,
            display: Some(Display::Flex(Flex {
                direction: FlexDirection::Row,
                ..Default::default()
            })),
        },
        Operation::SetTracks { id: card, tracks },
    ])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let posed = super::playhead_ops(&f.app.session.doc, &f.app.session.resolved, screen, 500.0)
        .0
        .into_iter()
        .find_map(|op| match op {
            Operation::SetTransform { id, transform } if id == card => Some(transform),
            _ => None,
        })
        .expect("the card is posed");
    let world = f.app.session.resolved.world_transform(screen).unwrap() * posed;
    let drawn = f.app.session.preview_world_transform(card).unwrap();
    let off = drawn
        .as_coeffs()
        .iter()
        .zip(world.as_coeffs())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(off < 1e-6, "drawn as posed: {drawn:?} vs {world:?}");
}

/// The *Motion path* card's disables: a layer code export draws inside one
/// picture takes no path row and no turn, saying why, but keeps *None*; a layer
/// whose path is gone takes no turn; a healthy one takes both.
///
/// flip: `path_card` without code export's `motion_blocker` → fails at "the
/// picture's rows are off"; `switch_off` without its `gone` arm → fails at "a
/// gone path's switch is off".
#[test]
fn the_motion_path_card_disables_what_does_not_apply() {
    let mut f = fixture();
    let ids = &mut f.app.session.ids;
    let (holder, mask, dot, route) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
    let node = |id, parent, index, kind, name: &str| Operation::CreateNode {
        id,
        parent,
        index,
        kind,
        transform: Some(Affine::translate((20.0, 20.0))),
        name: Some(name.into()),
    };
    let rect = |w: f64| NodeKind::Rect {
        size: Size::new(w, w),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let frame = NodeKind::Artboard {
        size: Size::new(60.0, 60.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    assert!(f.app.session.commit(Transaction(vec![
        node(holder, f.screen, 0, frame, "Logo"),
        node(mask, holder, 0, rect(40.0), "Mask"),
        node(dot, holder, 1, rect(10.0), "Dot"),
        node(route, f.screen, 1, rect(80.0), "Route"),
        Operation::SetMask {
            id: mask,
            mask: true
        },
    ])));
    f.app.set_motion_mode(true);
    let cx = super::Ctx::of(&f.app.session).unwrap();
    for id in [dot, f.card] {
        let tx = super::set_path(
            &f.app.session.doc,
            &f.app.session.resolved,
            &mut f.app.session.ids,
            cx,
            id,
            Some((route, false)),
        )
        .expect("a path");
        assert!(f.app.session.commit(tx), "on its path");
    }

    let card = f.app.path_card(dot).expect("a card");
    assert!(!card.rows_live(), "the picture's rows are off");
    assert!(card.combo_live(), "None stays live");
    assert!(
        card.switch_off()
            .is_some_and(|w| w.starts_with("Not keyable")),
        "the picture's switch says why: {:?}",
        card.switch_off()
    );
    let card = f.app.path_card(f.card).expect("a card");
    assert!(card.rows_live() && card.switch_off().is_none(), "healthy");

    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::DeleteNode { id: route }]))
    );
    let card = f.app.path_card(f.card).expect("a card");
    assert_eq!(
        card.switch_off(),
        Some("Its path is gone: pick another, or undo the delete"),
        "a gone path's switch is off"
    );
}

/// Moving the design time to where a laid-out layer's x track is off 0 is
/// refused, as `set_timeline` refuses it: its layout keeps no design offset, so
/// settling would lose the motion.
///
/// flip: `retime_design` skipping `breaks_design` → fails at "refused".
#[test]
fn moving_the_design_time_refuses_a_laid_out_offset() {
    use mastik_core::container::{Display, Flex, FlexDirection};
    let mut f = fixture();
    let (stack, item) = (f.app.session.ids.mint(), f.app.session.ids.mint());
    let frame = |id, parent, at: (f64, f64)| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(100.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some("Arrow".into()),
    };
    let track = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::X,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::default(),
                },
                Key {
                    ms: 500,
                    value: Value::Number(100.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        frame(stack, f.screen, (200.0, 100.0)),
        frame(item, stack, (0.0, 0.0)),
        Operation::SetDisplay {
            id: stack,
            display: Some(Display::Flex(Flex {
                direction: FlexDirection::Row,
                ..Default::default()
            })),
        },
        Operation::SetTracks {
            id: item,
            tracks: vec![track],
        },
    ])));
    let got = super::retime_design(&f.app.session.doc, &f.app.session.resolved, f.screen, 500);
    let why = got.expect_err("refused");
    assert!(why.contains("Arrow"), "{why}");
}

/// A layer code export draws inside one picture (beside a mask) takes no key:
/// Auto-key moves its design instead of making a track, and an agent's
/// `set_track` on it is refused with export's reason.
///
/// flip: `rewrite`'s `may` not asking `motion_blocker` → fails at "no track";
/// `refuse_unexported_keys` passing everything → fails at "refused".
#[test]
fn a_layer_inside_one_picture_takes_no_key() {
    let mut f = fixture();
    let ids = &mut f.app.session.ids;
    let (holder, mask, dot) = (ids.mint(), ids.mint(), ids.mint());
    let size = |w: f64| Size::new(w, w);
    let node = |id, parent, index, kind| Operation::CreateNode {
        id,
        parent,
        index,
        kind,
        transform: Some(Affine::translate((20.0, 20.0))),
        name: Some("Logo".into()),
    };
    let rect = |w: f64| NodeKind::Rect {
        size: size(w),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let frame = NodeKind::Artboard {
        size: size(60.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    assert!(f.app.session.commit(Transaction(vec![
        node(holder, f.screen, 0, frame),
        node(mask, holder, 0, rect(40.0)),
        node(dot, holder, 1, rect(10.0)),
        Operation::SetMask {
            id: mask,
            mask: true
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.session.motion.auto_key = true;
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    let design = f.app.session.doc.get(dot).unwrap().transform();
    let moved = Affine::translate((5.0, 0.0)) * design;
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetTransform {
        id: dot,
        transform: moved,
    }])));
    let n = f.app.session.doc.get(dot).unwrap();
    assert!(n.tracks().is_empty(), "no track");
    assert_eq!(n.transform(), moved, "the design moved");
    let track = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::Opacity,
            keys: vec![Key {
                ms: 0,
                value: Value::Number(0.5),
                ease: Ease::default(),
            }],
            by_parent: false,
        },
    );
    let tx = Transaction(vec![Operation::SetTracks {
        id: dot,
        tracks: vec![track],
    }]);
    let got = crate::mcp::writes::refuse_unexported_keys(&f.app.session, &tx);
    assert!(
        got.as_ref()
            .is_err_and(|why| why.starts_with("Not keyable: ")),
        "refused: {got:?}"
    );
}

/// A keyed layer that is not selected, once code export draws it inside one
/// picture, has its track row's key button refused: the scope's keyed layers
/// are asked, not only the selection.
///
/// flip: `motion_tick` asking code export of the selection alone → fails at
/// "refused".
#[test]
fn an_unselected_keyed_layer_inside_one_picture_is_refused() {
    let mut f = fixture();
    let ids = &mut f.app.session.ids;
    let (holder, mask, dot) = (ids.mint(), ids.mint(), ids.mint());
    let rect = |id, parent, index, w: f64| Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Rect {
            size: Size::new(w, w),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((20.0, 20.0))),
        name: Some("Part".into()),
    };
    let fade = Keyed::new(
        ids.mint_item(),
        Track {
            property: Property::Opacity,
            keys: [(0, 0.0), (500, 1.0)]
                .map(|(ms, v)| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::default(),
                })
                .to_vec(),
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        Operation::CreateNode {
            id: holder,
            parent: f.screen,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(60.0, 60.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Logo".into()),
        },
        rect(mask, holder, 0, 40.0),
        rect(dot, holder, 1, 10.0),
        Operation::SetTracks {
            id: dot,
            tracks: vec![fade],
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.session.selection.set_one(f.card);
    let none = egui::Modifiers::NONE;
    held_pass(&mut f, vec![], none);
    assert!(
        matches!(
            f.app.key_mark(dot, Property::Opacity),
            Some(crate::ui::KeyMark::Keyed { .. })
        ),
        "fixture: keyable before the mask"
    );
    assert!(f.app.session.commit(Transaction(vec![Operation::SetMask {
        id: mask,
        mask: true,
    }])));
    held_pass(&mut f, vec![], none);
    assert!(
        matches!(
            f.app.key_mark(dot, Property::Opacity),
            Some(crate::ui::KeyMark::Refused(_))
        ),
        "refused"
    );
}

/// Switching a playing timeline to follow the scroll stops playing, as its
/// disabled Pause says.
///
/// flip: `motion_tick` keeping `playing` under a scroll drive → fails at
/// "playing stops".
#[test]
fn a_timeline_switched_to_the_scroll_stops_playing() {
    use mastik_core::motion::{Drive, Timeline};
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_toggle_play();
    assert!(f.app.session.motion.playing.is_some(), "the fixture plays");
    let t = Timeline {
        drive: Drive::Scroll {
            frame: None,
            from: 0.0,
            to: 600.0,
        },
        ..mastik_core::keying::timeline_of(&f.app.session.doc, f.screen)
    };
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTimeline {
                id: f.screen,
                timeline: Some(t),
            }]))
    );
    let ctx = f.ctx.clone();
    let _ = ctx.run_ui(Default::default(), |ui| f.app.motion_tick(ui.ctx()));
    assert!(f.app.session.motion.playing.is_none(), "playing stops");
}

/// A pause leaves the playhead on the whole ms every edit and key reads, so the
/// drawn pose is the one an edit is compared with.
///
/// flip: `motion_toggle_play`'s pause keeping the fractional playhead → fails
/// at "a whole ms".
#[test]
fn a_pause_rests_the_playhead_on_a_whole_ms() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.playhead = 100.6;
    f.app.motion_toggle_play();
    assert!(f.app.session.motion.playing.is_some(), "the fixture plays");
    f.app.session.motion.playing = Some((std::time::Instant::now(), 100.6));
    f.app.session.motion.playhead = 100.6;
    f.app.motion_toggle_play();
    assert_eq!(f.app.session.motion.playhead, 101.0, "a whole ms");
}

/// In Motion mode a click picks by `hit_test`'s rules where layers are drawn: a
/// posed card's child is picked where it is drawn, and a locked posed
/// background never takes a click.
///
/// flip: `hits_at` adding only the posed layers themselves → fails at "the
/// child where it is drawn".
#[test]
fn a_click_in_motion_mode_follows_the_pose_and_the_rules() {
    let mut f = fixture();
    let ids = &mut f.app.session.ids;
    let (title, back) = (ids.mint(), ids.mint());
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
    let slide = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::X,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::default(),
                },
                Key {
                    ms: 500,
                    value: Value::Number(10.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        frame(title, f.card, Size::new(40.0, 20.0), (10.0, 10.0), "Title"),
        frame(back, f.screen, Size::new(400.0, 400.0), (0.0, 0.0), "Back"),
        Operation::SetTracks {
            id: back,
            tracks: vec![slide],
        },
        Operation::SetLocked {
            id: back,
            locked: true,
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    // The card is drawn 40 px right: Title at (70, 40)–(110, 60).
    assert_eq!(
        f.app.pick_leaf(mastik_core::kurbo::Point::new(100.0, 50.0)),
        Some(title),
        "the child where it is drawn"
    );
    assert_ne!(
        f.app
            .pick_leaf(mastik_core::kurbo::Point::new(300.0, 300.0)),
        Some(back),
        "a locked layer takes no click"
    );
}

/// In Motion mode a clipping frame and a visibility track cut picking where
/// layers are drawn: a card slid into a clipping screen is picked where it is
/// drawn, one slid out of it is not picked beside the screen, and a layer the
/// playhead hides takes no click.
///
/// flip: `hit_test_posed` testing clipping frames at the leaf's carried point →
/// fails at "slid out, not picked"; `hits_at` reading the stored visibility →
/// fails at "a hidden layer takes no click".
#[test]
fn a_click_in_motion_mode_follows_the_drawn_clip_and_visibility() {
    use mastik_core::kurbo::Point;
    let mut f = fixture();
    let x_track = |ids: &mut IdSource, to: f64| {
        Keyed::new(
            ids.mint_item(),
            Track {
                property: Property::X,
                keys: [(0, 0.0), (500, to)]
                    .map(|(ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    })
                    .to_vec(),
                by_parent: false,
            },
        )
    };
    let out = x_track(&mut f.app.session.ids, 500.0);
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetClip {
            id: f.screen,
            clip: true,
        },
        Operation::SetTracks {
            id: f.card,
            tracks: vec![out],
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    // Drawn at (520, 30)–(620, 80), outside the clipping screen.
    assert_ne!(
        f.app.pick_leaf(Point::new(570.0, 55.0)),
        Some(f.card),
        "slid out, not picked beside the screen"
    );

    let into = x_track(&mut f.app.session.ids, -500.0);
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetTransform {
            id: f.card,
            transform: Affine::translate((520.0, 30.0)),
        },
        Operation::SetTracks {
            id: f.card,
            tracks: vec![into],
        },
    ])));
    f.app.session.refresh_playhead();
    // Stored at (520, 30), drawn at (20, 30)–(120, 80), inside the screen.
    assert_eq!(
        f.app.pick_leaf(Point::new(70.0, 55.0)),
        Some(f.card),
        "slid in, picked where drawn"
    );

    let toast = f.app.session.ids.mint();
    let hide = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::Visible,
            keys: [(0, 1.0), (400, 0.0)]
                .map(|(ms, v)| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::default(),
                })
                .to_vec(),
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        Operation::CreateNode {
            id: toast,
            parent: f.screen,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 400.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Toast".into()),
        },
        Operation::SetTracks {
            id: toast,
            tracks: vec![hide],
        },
    ])));
    f.app.session.refresh_playhead();
    assert!(
        f.app.session.doc.shown(toast) && !f.app.session.shown_at_playhead(toast),
        "fixture: shown in its design, hidden at the playhead"
    );
    assert_eq!(
        f.app.pick_leaf(Point::new(70.0, 55.0)),
        Some(f.card),
        "a hidden layer takes no click"
    );
}

/// A timeline shortened under the playhead takes the playhead to its new end,
/// so a key made next lands inside the length.
///
/// flip: `motion_tick` leaving the playhead alone → fails at "the playhead
/// follows the end".
#[test]
fn a_shortened_timeline_takes_the_playhead_to_its_end() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    let t = mastik_core::motion::Timeline {
        length_ms: 200,
        ..mastik_core::keying::timeline_of(&f.app.session.doc, f.screen)
    };
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTimeline {
                id: f.screen,
                timeline: Some(t),
            }]))
    );
    let ctx = f.ctx.clone();
    let _ = ctx.run_ui(Default::default(), |ui| f.app.motion_tick(ui.ctx()));
    assert_eq!(
        f.app.session.motion.playhead, 200.0,
        "the playhead follows the end"
    );
}

/// `Delete` in the focused timeline panel with no key picked clears the
/// selection's keys at the playhead and leaves the layer; a hidden panel
/// (focus mode) takes no keys.
///
/// flip: `motion_keys` reading `Delete` only with keys picked → fails at "the
/// key at the playhead is cleared"; dropping the `focus` gate → fails at "a
/// hidden panel takes no keys".
#[test]
fn delete_in_the_focused_panel_clears_keys_not_layers() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.motion.focused = true;
    let press = |f: &mut F| {
        let raw = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let ctx = f.ctx.clone();
        let _ = ctx.run_ui(raw, |ui| f.app.motion_keys(ui.ctx()));
    };
    let key_at_500 = |f: &F| {
        f.app.session.doc.get(f.card).unwrap().tracks()[0]
            .key_at(500)
            .is_some()
    };
    f.app.focus = true;
    press(&mut f);
    assert!(key_at_500(&f), "a hidden panel takes no keys");
    f.app.focus = false;
    press(&mut f);
    assert!(f.app.session.doc.get(f.card).is_some(), "the layer stays");
    assert!(!key_at_500(&f), "the key at the playhead is cleared");
}

/// `⌘⌫` and `Ctrl+Delete` in the focused timeline panel, through whole frames
/// and the keymap, clear the keys at the playhead and leave the layer.
///
/// flip: `motion_keys` spending `Delete` under no modifier only → fails at
/// "the layer stays".
#[test]
fn a_modified_delete_in_the_focused_panel_leaves_the_layer() {
    for (key, mods) in [
        (egui::Key::Backspace, egui::Modifiers::COMMAND),
        (egui::Key::Delete, egui::Modifiers::CTRL),
    ] {
        let mut f = fixture();
        f.app.set_motion_mode(true);
        f.app.motion_seek(500.0);
        f.app.session.refresh_playhead();
        held_pass(&mut f, vec![], egui::Modifiers::NONE);
        f.app.session.motion.focused = true;
        let keyed = |f: &F| {
            f.app
                .session
                .doc
                .get(f.card)
                .is_some_and(|n| n.tracks()[0].key_at(500).is_some())
        };
        assert!(keyed(&f), "fixture");
        tap(&mut f, key, mods);
        assert!(f.app.session.doc.get(f.card).is_some(), "the layer stays");
        assert!(!keyed(&f), "{key:?}: the key at the playhead is cleared");
    }
}

/// In Motion mode a layer the playhead leaves alone is measured where layout
/// places it: a free child of an in-flow item whose stored place is not its
/// slot has its committed bounds, as outside Motion mode.
///
/// flip: `playhead_world` composing stored transforms → fails at "the slot,
/// not the stored place".
#[test]
fn an_unposed_layer_under_a_laid_out_frame_keeps_its_bounds() {
    use mastik_core::container::{Display, Flex, FlexDirection};
    let mut f = fixture();
    let ids = &mut f.app.session.ids;
    let (stack, first, second, icon) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
    let frame = |id, parent, index, h: f64, at: (f64, f64)| Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Artboard {
            size: Size::new(100.0, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: None,
    };
    assert!(f.app.session.commit(Transaction(vec![
        frame(stack, f.screen, 0, 300.0, (200.0, 100.0)),
        frame(first, stack, 0, 120.0, (0.0, 0.0)),
        frame(second, stack, 1, 60.0, (0.0, 0.0)),
        frame(icon, second, 0, 10.0, (5.0, 5.0)),
        Operation::SetDisplay {
            id: stack,
            display: Some(Display::Flex(Flex {
                direction: FlexDirection::Column,
                ..Default::default()
            })),
        },
    ])));
    let committed = f.app.session.resolved.world_bounds(icon).unwrap();
    assert!(
        committed.y0 >= 220.0,
        "the fixture: the second item is laid out below the first: {committed:?}"
    );
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    let drawn = f.app.session.playhead_bounds(icon).unwrap();
    assert!(
        (drawn.y0 - committed.y0).abs() < 1e-6 && (drawn.x0 - committed.x0).abs() < 1e-6,
        "the slot, not the stored place: {drawn:?} vs {committed:?}"
    );
}

/// A place typed at the playhead is a change to the layer as drawn there, laid on
/// the committed one along the axes of the frame it is measured in.
///
/// flip: `world_of_placed` without its posed arm → fails at "the same change".
#[test]
fn a_place_typed_at_the_playhead_moves_the_committed_layer_as_far() {
    let mut f = fixture();
    let turn = Affine::translate((300.0, 0.0)) * Affine::rotate(0.6);
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTransform {
                id: f.screen,
                transform: turn,
            }]))
    );
    let committed = f.app.session.resolved.world_transform(f.card).unwrap();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let s = &f.app.session;
    let drawn = s.preview_world_transform(f.card).unwrap();
    let placed = s.placed_in_reference(f.card, drawn);
    assert!(
        (placed.translation().x - 60.0).abs() < 1e-6,
        "fixture: posed 40 past its 20"
    );
    let asked = s.world_of_placed(f.card, Affine::translate((10.0, 0.0)) * placed);
    let moved = turn.inverse() * asked * Point::ZERO - turn.inverse() * committed * Point::ZERO;
    assert!(
        (moved.x - 10.0).abs() < 1e-6 && moved.y.abs() < 1e-6,
        "the same change: {moved:?}"
    );
}

/// One property keyed `0 ms → at 500 ms`, linear.
fn keyed_track(f: &mut F, property: Property, from: f64, to: f64) -> Keyed<Track> {
    let key = |ms, v| Key {
        ms,
        value: Value::Number(v),
        ease: Ease::Curve(mastik_core::prototype::Easing::Linear),
    };
    Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property,
            keys: vec![key(0, from), key(500, to)],
            by_parent: false,
        },
    )
}

/// Where the playhead draws `id`, read as the inspector reads it.
fn shown_place(f: &F, id: NodeId) -> Affine {
    let s = &f.app.session;
    s.placed_in_reference(id, s.preview_world_transform(id).unwrap())
}

/// A place typed for a layer in a plain group that is itself turned at the playhead
/// lands along the frame's axes, not the group's.
/// flip: `world_of_placed` laying the change on in the frame rather than in the
/// parent → fails at "10 along X".
#[test]
fn a_place_typed_under_a_posed_group_lands_along_the_frame() {
    let mut f = fixture();
    let (group, dot) = (f.app.session.ids.mint(), f.app.session.ids.mint());
    let turn = keyed_track(&mut f, Property::Rotation, 0.0, 90.0);
    let make = |id, parent, kind, at: (f64, f64)| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(Affine::translate(at)),
        name: None,
    };
    let rect = NodeKind::Rect {
        size: Size::new(40.0, 20.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    assert!(f.app.session.commit(Transaction(vec![
        make(group, f.screen, NodeKind::Group, (200.0, 200.0)),
        make(dot, group, rect, (10.0, 0.0)),
        Operation::SetTracks {
            id: group,
            tracks: vec![turn],
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let was = shown_place(&f, dot);
    assert!(
        was.as_coeffs()[0].abs() < 1e-6,
        "fixture: a quarter turn: {was:?}"
    );
    let asked = Affine::translate((10.0, 0.0)) * was;
    let world = f.app.session.world_of_placed(dot, asked);
    let tx =
        mastik_core::build::place_at_world(&f.app.session.doc, &f.app.session.resolved, dot, world)
            .unwrap();
    assert!(f.app.commit_edit(tx));
    f.app.session.refresh_playhead();
    let by = shown_place(&f, dot).translation() - was.translation();
    // The group turns about its own centre, which is the layer's: only the step
    // between the group's box before and after is compared.
    let resting = f.app.session.resolved.world_transform(dot).unwrap();
    let step = resting.translation() - mastik_core::kurbo::Vec2::new(210.0, 200.0);
    assert!(
        step.x.abs() < 1e-6 && (step.y + 10.0).abs() < 1e-6,
        "10 along X as drawn is -10 along Y at rest: {step:?}, drawn {by:?}"
    );
}

/// A layer keyed to scale 0 at the playhead, drawn as nothing, still takes a place:
/// it moves as far as asked.
/// flip: `carried` inverting a flattened pose → the place is not finite and the
/// commit is refused.
#[test]
fn a_place_typed_on_a_layer_scaled_to_nothing_moves_it() {
    let mut f = fixture();
    let sx = keyed_track(&mut f, Property::ScaleX, 0.0, 1.0);
    let sy = keyed_track(&mut f, Property::ScaleY, 0.0, 1.0);
    let design_ms = 500;
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetTimeline {
            id: f.screen,
            timeline: Some(mastik_core::motion::Timeline {
                design_ms,
                ..Default::default()
            }),
        },
        Operation::SetTracks {
            id: f.card,
            tracks: vec![sx, sy],
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(0.0);
    f.app.session.refresh_playhead();
    let was = shown_place(&f, f.card);
    assert!(
        !mastik_core::limits::affine_is_invertible(was),
        "fixture: drawn flattened: {was:?}"
    );
    let rest = f.app.session.resolved.world_transform(f.card).unwrap();
    let asked = Affine::translate((10.0, 4.0)) * was;
    let world = f.app.session.world_of_placed(f.card, asked);
    let by = world.translation() - rest.translation();
    assert!(
        (by.x - 10.0).abs() < 1e-6 && (by.y - 4.0).abs() < 1e-6,
        "as far as asked: {by:?}"
    );
    assert!(
        (world.as_coeffs()[0] - rest.as_coeffs()[0]).abs() < 1e-9,
        "and no other change"
    );
}

/// The Scale tool at the playhead keys an inserted icon's frame and leaves its art
/// in the design as it was, since the scale key draws the art scaled.
/// flip: `rewrite` without `art_of_scaled_icon` → fails at "the art".
#[test]
fn the_scale_tool_at_the_playhead_leaves_an_icons_art() {
    let mut f = fixture();
    let art = f.app.session.ids.mint();
    let item = f.app.session.ids.mint_item();
    let spec = crate::assets::sets::SetSpec::by_key("lucide").unwrap();
    let credit = crate::assets::place::icon_credit(spec, "2026-11-08");
    let mut outline = mastik_core::kurbo::BezPath::new();
    outline.move_to((10.0, 10.0));
    outline.line_to((90.0, 40.0));
    assert!(f.app.session.commit(Transaction(vec![
        Operation::CreateNode {
            id: art,
            parent: f.card,
            index: 0,
            kind: NodeKind::Path {
                path: outline,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            transform: None,
            name: None,
        },
        Operation::SetStrokes {
            id: art,
            strokes: vec![Keyed::new(
                item,
                mastik_core::node::Stroke {
                    width: 2.0,
                    ..Default::default()
                },
            )],
        },
        Operation::SetCredit {
            id: f.card,
            credit: Some(Box::new(credit)),
        },
    ])));
    assert!(mastik_core::query::is_icon_frame(
        &f.app.session.doc,
        f.card
    ));
    let before = f.app.session.doc.get(art).unwrap().clone();
    f.app.set_motion_mode(true);
    f.app.session.motion.auto_key = true;
    f.app.session.motion.resize = super::ResizeKeys::Scale;
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    let tx = mastik_core::edit::resize_layer(
        &f.app.session.doc,
        &f.app.session.resolved,
        f.card,
        mastik_core::edit::Handle::BottomRight,
        Point::new(220.0, 130.0),
        mastik_core::edit::Resize {
            keep_ratio: false,
            symmetric: false,
            scaling: mastik_core::edit::Scaling::Photographic,
        },
    );
    assert!(
        tx.0.iter().any(|op| op.overwrites() == Some(art)),
        "fixture: the resize scales the art: {tx:?}"
    );
    f.app.session.name_step("Scale", crate::theme::icon::RESIZE);
    assert!(f.app.commit_edit(tx));
    assert!(
        key_at_250(&f, f.card, Property::ScaleX).is_some_and(|k| (k - 2.0).abs() < 1e-6),
        "the frame is keyed"
    );
    let after = f.app.session.doc.get(art).unwrap();
    assert_eq!(after.kind(), before.kind(), "the art");
    assert_eq!(after.paint().strokes, before.paint().strokes);
    assert_eq!(after.transform(), before.transform());
    assert!(after.tracks().is_empty(), "and it takes no key");
}

/// An agent's edit over MCP in Motion mode changes the design, never a key at
/// the person's playhead.
///
/// flip: `commit_inner` rewriting an MCP-named step → fails at "the design
/// moved".
#[test]
fn an_agents_edit_in_motion_mode_is_not_a_key_edit() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let design = f.app.session.doc.get(f.card).unwrap().transform();
    let moved = Affine::translate((5.0, 0.0)) * design;
    f.app.session.name_mcp_step("agent", "set", "");
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetTransform {
        id: f.card,
        transform: moved,
    }])));
    let n = f.app.session.doc.get(f.card).unwrap();
    assert_eq!(n.transform(), moved, "the design moved");
    let key = n.tracks()[0].key_at(500).unwrap().value.number().unwrap();
    assert!((key - 40.0).abs() < 1e-9, "the key stays: {key}");
}

/// An agent's `run_script` commits through the session host with no step name
/// of its own; the call's agent marker alone keeps it past the rewrite.
///
/// flip: `commit_inner` reading `naming` alone for `by_agent` → fails at "the
/// design moved".
#[test]
fn a_scripts_edit_in_motion_mode_is_not_a_key_edit() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let design = f.app.session.doc.get(f.card).unwrap().transform();
    let moved = Affine::translate((5.0, 0.0)) * design;
    f.app.session.mcp_agent = Some("agent".into());
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTransform {
                id: f.card,
                transform: moved,
            }]))
    );
    f.app.session.mcp_agent = None;
    let n = f.app.session.doc.get(f.card).unwrap();
    assert_eq!(n.transform(), moved, "the design moved");
}

/// A field's key on a property with no track starts one: a key at the design
/// time and one at the playhead, both with what it shows; a second click there
/// removes the playhead's key.
///
/// flip: `toggle_key` adding only the playhead's key → fails at "two keys".
#[test]
fn a_field_key_starts_a_track_and_a_second_click_takes_the_key_off() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    f.app.motion_toggle_key(f.card, Property::Opacity);
    let keys = |f: &F| {
        f.app
            .session
            .doc
            .get(f.card)
            .unwrap()
            .tracks()
            .iter()
            .find(|t| t.property == Property::Opacity)
            .map(|t| t.keys.iter().map(|k| k.ms).collect::<Vec<_>>())
    };
    assert_eq!(keys(&f), Some(vec![0, 250]), "two keys");
    f.app.motion_toggle_key(f.card, Property::Opacity);
    assert_eq!(keys(&f), Some(vec![0]));
    assert_eq!(
        f.app.key_mark(f.card, Property::Opacity),
        Some(crate::ui::KeyMark::Keyed { at_key: false })
    );
}

/// `,` and `.` step a frame on the grid, `[` and `]` jump between keys.
///
/// flip: `motion_jump` searching forward for `[` → fails at "back to the start".
#[test]
fn the_playhead_steps_frames_and_jumps_keys() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(100.0);
    f.app.motion_step(1);
    assert_eq!(f.app.session.motion.playhead, 117.0, "one 60 fps frame on");
    f.app.motion_jump(1);
    assert_eq!(f.app.session.motion.playhead, 500.0);
    f.app.motion_jump(-1);
    assert_eq!(f.app.session.motion.playhead, 0.0, "back to the start");
}

/// Moving the design time to the end, committed through the door at the
/// playhead, re-derives the design in one step: the card is stored where the
/// timeline ends, its track zero there.
///
/// flip: `rewrite` no longer skipping a transaction that writes the scope's
/// timeline → fails at the step name (`Key Card x`).
#[test]
fn moving_the_design_time_re_derives_the_design() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let tx =
        super::retime_design(&f.app.session.doc, &f.app.session.resolved, f.screen, 500).unwrap();
    f.app
        .session
        .name_step("Move design time", crate::theme::icon::KEYFRAME);
    assert!(f.app.commit_edit(tx));
    let step = f
        .app
        .session
        .history
        .done()
        .last()
        .map(|s| s.note.label.clone());
    assert_eq!(step.as_deref(), Some("Move design time"));
    let doc = &f.app.session.doc;
    let n = doc.get(f.card).unwrap();
    assert!(
        (n.transform().translation().x - 60.0).abs() < 1e-6,
        "the design moved"
    );
    let keys: Vec<f64> = n.tracks()[0]
        .keys
        .iter()
        .map(|k| k.value.number().unwrap())
        .collect();
    assert_eq!(keys, vec![-40.0, 0.0]);
    assert_eq!(
        doc.get(f.screen).unwrap().timeline().unwrap().design_ms,
        500
    );
}

/// Moving a main's design time moves each following instance root by what it
/// moved the main's root, so the instance plays where it did: its design and
/// its re-zeroed track together start where they started.
///
/// flip: `keying::settle_checked` without `carried_to_instances` → fails at "the
/// instance starts where it did".
#[test]
fn moving_a_mains_design_time_keeps_its_instances_in_place() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: f.card,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        f.card,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let start = |f: &F| {
        let n = f.app.session.doc.get(instance).unwrap();
        let x0 = n
            .tracks()
            .iter()
            .find(|t| t.property == Property::X && !t.by_parent)
            .and_then(|t| t.keys.first())
            .and_then(|k| k.value.number())
            .unwrap();
        n.transform().translation().x + x0
    };
    let before = start(&f);
    let tx =
        super::retime_design(&f.app.session.doc, &f.app.session.resolved, f.card, 500).unwrap();
    f.app
        .session
        .name_step("Move design time", crate::theme::icon::KEYFRAME);
    assert!(f.app.commit_edit(tx));
    assert!(
        (start(&f) - before).abs() < 1e-6,
        "the instance starts where it did: {} vs {before}",
        start(&f)
    );
}

/// Dragging a main's keyed layer off the design time previews its instances
/// as the commit will leave them: the move becomes a key, so the copies' design
/// does not move.
///
/// flip: `set_preview` computing the follows from the raw gesture → fails at
/// "the instance stays".
#[test]
fn a_mains_move_at_the_playhead_previews_its_instances_unmoved() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: f.screen,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        f.screen,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let copy = f.app.session.doc.get(instance).unwrap().children()[0];
    f.app.session.selection.set_one(f.card);
    f.app.set_motion_mode(true);
    assert_eq!(
        f.app.session.motion.scope,
        Some(f.screen),
        "the main's view"
    );
    f.app.motion_seek(300.0);
    f.app.session.refresh_playhead();
    let shown = |f: &F| f.app.session.preview_world_transform(copy).unwrap();
    let before = shown(&f);
    let design = f.app.session.doc.get(f.card).unwrap().transform();
    f.app
        .session
        .set_preview(&Transaction(vec![Operation::SetTransform {
            id: f.card,
            transform: Affine::translate((50.0, 0.0)) * design,
        }]));
    assert_eq!(shown(&f), before, "the instance's copy stays");
}

/// Clearing the design-time key with the playhead elsewhere re-derives the
/// design from the key left, through the door: the cleared key is gone and no
/// key is made at the playhead.
///
/// flip: `rewrite` no longer skipping a layer whose tracks the transaction
/// writes → fails at the key list.
#[test]
fn clearing_the_design_time_key_off_it_leaves_the_other_key() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    let keys = [super::KeyRef {
        node: f.card,
        track,
        ms: 0,
    }];
    let tx = super::clear_keys(&f.app.session.doc, &f.app.session.resolved, &keys, 0).unwrap();
    f.app
        .session
        .name_step("Clear keys", crate::theme::icon::KEYFRAME);
    assert!(f.app.commit_edit(tx));
    let n = f.app.session.doc.get(f.card).unwrap();
    let keys: Vec<(u32, f64)> = n.tracks()[0]
        .keys
        .iter()
        .map(|k| (k.ms, k.value.number().unwrap()))
        .collect();
    assert_eq!(keys, vec![(500, 0.0)]);
    assert!((n.transform().translation().x - 60.0).abs() < 1e-6);
}

/// A stroke's weight edited at the playhead under Auto-key, through the commit
/// door: the width is keyed there and drawn there, the design keeps its width,
/// and the step names the track.
///
/// flip: `field_op` leaving out `SetStrokes` → fails at "the design keeps its
/// width".
#[test]
fn a_stroke_weight_at_the_playhead_is_a_key_edit() {
    let mut f = fixture();
    let item = f.app.session.ids.mint_item();
    let stroke = mastik_core::node::Stroke {
        brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
        width: 2.0,
        ..Default::default()
    };
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetStrokes {
                id: f.card,
                strokes: vec![Keyed::new(item, stroke)],
            }]))
    );
    f.app.set_motion_mode(true);
    f.app.session.motion.auto_key = true;
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let mut strokes = f
        .app
        .session
        .doc
        .get(f.card)
        .unwrap()
        .paint()
        .strokes
        .clone();
    strokes[0].value.width = 8.0;
    f.app
        .session
        .name_step("Stroke weight", crate::theme::icon::STROKE_WEIGHT);
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetStrokes {
        id: f.card,
        strokes,
    }])));
    let n = f.app.session.doc.get(f.card).unwrap();
    assert_eq!(
        n.paint().strokes[0].width,
        2.0,
        "the design keeps its width"
    );
    let t = n
        .tracks()
        .iter()
        .find(|t| t.property == Property::StrokeWidth(item))
        .expect("a width track");
    assert_eq!(t.key_at(500).and_then(|k| k.value.number()), Some(8.0));
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    let drawn = f
        .app
        .session
        .display_node(f.card)
        .map(|n| n.paint().strokes[0].width);
    assert_eq!(drawn, Some(8.0), "drawn at the playhead");
    let step = f
        .app
        .session
        .history
        .done()
        .last()
        .map(|s| s.note.label.clone());
    assert_eq!(step.as_deref(), Some("Key Card stroke width"));
}

/// The header's resize toggle reaches the commit door: under Auto-key a
/// resize at the playhead keys scale on scale and width on size.
///
/// flip: `Ctx::of` reading every switch as *Scale* → fails at "Size keys the
/// width".
#[test]
fn resizing_keys_picks_scale_or_size() {
    let resize = |mode: super::ResizeKeys| {
        let mut f = fixture();
        f.app.set_motion_mode(true);
        f.app.session.motion.auto_key = true;
        f.app.session.motion.resize = mode;
        f.app.motion_seek(250.0);
        f.app.session.refresh_playhead();
        let design = f.app.session.doc.get(f.card).unwrap().transform();
        f.app
            .session
            .name_step("Resize", crate::theme::icon::ARROWS_OUT);
        assert!(f.app.commit_edit(Transaction(vec![
            Operation::SetGeometry {
                id: f.card,
                geometry: mastik_core::GeometryPatch::Size(Size::new(150.0, 50.0)),
            },
            Operation::SetTransform {
                id: f.card,
                transform: design,
            },
        ])));
        let n = f.app.session.doc.get(f.card).unwrap();
        assert_eq!(n.kind().box_size(), Some(Size::new(100.0, 50.0)));
        let at = |p: Property| {
            n.tracks()
                .iter()
                .find(|t| t.property == p)
                .and_then(|t| t.key_at(250))
                .and_then(|k| k.value.number())
        };
        (at(Property::ScaleX), at(Property::Width))
    };
    let (scale, width) = resize(super::ResizeKeys::Scale);
    assert!(scale.is_some_and(|s| (s - 1.5).abs() < 1e-6), "{scale:?}");
    assert_eq!(width, None, "Scale leaves the width alone");
    let (scale, width) = resize(super::ResizeKeys::Size);
    assert_eq!(width, Some(150.0), "Size keys the width");
    assert_eq!(scale, None);
}

/// A percentage typed into Transform's Scale off the design time keys the
/// layer's scale at the playhead with that value, and the field sits on the
/// rotation row.
///
/// flip: `motion_scale_field` without its held value → fails at "the typed 200%
/// keyed".
#[test]
fn typing_a_scale_at_the_playhead_keys_it() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let t = texts(&out);
    // The angle row's two `°` suffixes and Scale's `%` beside them.
    let degrees: Vec<egui::Rect> = t
        .iter()
        .filter(|(s, r)| s == "°" && r.left() > 900.0)
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(degrees.len(), 2, "fixture: rotation and skew {degrees:?}");
    let field = t
        .iter()
        .filter(|(s, r)| s == "%" && (r.top() - degrees[0].top()).abs() < 2.0)
        .map(|(_, r)| *r)
        .next()
        .expect("Scale on the rotation row");
    let at = field.center() - egui::vec2(20.0, 0.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(at)]);
    pass(&f.ctx, &mut f.app, vec![click(true)]);
    pass(&f.ctx, &mut f.app, vec![click(false)]);
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(f.ctx.memory(|m| m.focused()).is_some(), "fixture: focused");
    for ch in "200".chars() {
        pass(&f.ctx, &mut f.app, vec![egui::Event::Text(ch.to_string())]);
    }
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    pass(&f.ctx, &mut f.app, vec![enter]);
    pass(&f.ctx, &mut f.app, vec![]);
    let scale = f
        .app
        .session
        .doc
        .get(f.card)
        .unwrap()
        .tracks()
        .iter()
        .find(|t| t.property == Property::ScaleX)
        .and_then(|t| t.key_at(250))
        .and_then(|k| k.value.number());
    assert_eq!(scale, Some(2.0), "the typed 200% keyed");
}

/// The fixture with a 40×40 *Dot* at (200, 200) in the screen, a mask when
/// `mask`, selected with the card, in Motion mode at 250 ms.
fn card_and_dot(mask: bool) -> (F, NodeId) {
    let mut f = fixture();
    let dot = f.app.session.ids.mint();
    assert!(f.app.session.commit(Transaction(vec![
        Operation::CreateNode {
            id: dot,
            parent: f.screen,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(40.0, 40.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((200.0, 200.0))),
            name: Some("Dot".into()),
        },
        Operation::SetMask { id: dot, mask },
    ])));
    f.app.session.selection.set_one(f.card);
    f.app.session.selection.add(dot);
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    (f, dot)
}

/// `id`'s key on `p` at 250 ms.
fn key_at_250(f: &F, id: NodeId, p: Property) -> Option<f64> {
    f.app
        .session
        .doc
        .get(id)?
        .tracks()
        .iter()
        .find(|t| t.property == p)
        .and_then(|t| t.key_at(250))
        .and_then(|k| k.value.number())
}

/// Off the design time, 200% typed into the several-layer card's Scale keys
/// each layer's scale at the playhead to twice what it was there, each axis
/// its own, in one *Key scale* step; every design keeps its size.
///
/// flip: `scale_field` taking several layers to the design's scale
/// (`several_scale_keys` answering none) → fails at "the design keeps its size";
/// `several_scale_tx` reading x for both axes → fails at `ScaleY`.
#[test]
fn several_layers_scale_off_the_design_time_keys_each() {
    let (mut f, dot) = card_and_dot(false);
    let cx = super::Ctx::of(&f.app.session).unwrap();
    let tx = super::scale_keys(
        &f.app.session.doc,
        &f.app.session.resolved,
        &mut f.app.session.ids,
        cx,
        f.card,
        [1.5, 2.0],
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    assert_eq!(
        key_at_250(&f, f.card, Property::ScaleY),
        Some(2.0),
        "fixture"
    );
    let steps = f.app.session.history.done().len();
    type_several_scale(&mut f, "200");
    let size = f.app.session.resolved.world_bounds(dot).unwrap().size();
    assert_eq!(size, Size::new(40.0, 40.0), "the design keeps its size");
    let card = f.app.session.doc.get(f.card).unwrap().kind().box_size();
    assert_eq!(card, Some(Size::new(100.0, 50.0)));
    for (id, want) in [(f.card, [3.0, 4.0]), (dot, [2.0, 2.0])] {
        for (p, want) in [Property::ScaleX, Property::ScaleY].into_iter().zip(want) {
            let got = key_at_250(&f, id, p);
            assert!(
                got.is_some_and(|s| (s - want).abs() < 1e-9),
                "{p:?}: {got:?}"
            );
        }
    }
    let done = f.app.session.history.done();
    assert_eq!(done.len(), steps + 1, "one step");
    assert_eq!(done.last().unwrap().note.label, "Key scale");
}

/// Off the design time, the several-layer card's Scale is disabled while one
/// of the layers may not key its scale, saying which and why, and 200% typed
/// there changes nothing.
///
/// flip: `several_scale_keys` skipping a refused layer → fails at the reason.
#[test]
fn several_layers_scale_with_a_refused_layer_is_disabled() {
    let (mut f, dot) = card_and_dot(true);
    assert_eq!(
        f.app.several_scale_keys(),
        Err("Not keyable on Dot: a mask has no element of its own to animate".into())
    );
    type_several_scale(&mut f, "200");
    assert_eq!(key_at_250(&f, f.card, Property::ScaleX), None);
    assert_eq!(key_at_250(&f, dot, Property::ScaleX), None);
    let size = f.app.session.resolved.world_bounds(dot).unwrap().size();
    assert_eq!(size, Size::new(40.0, 40.0), "the design keeps its size");
}

/// The canvas's Scale tool at the playhead, its resize turned to a scale key:
/// the stroke weight and radius it scales with the box keep their design
/// values and take no key, since the scale key draws them scaled.
///
/// flip: `rewrite` keeping the ops `scales_with_box` names → fails at "no
/// stroke weight key".
#[test]
fn the_scale_tool_at_the_playhead_keys_scale_alone() {
    let mut f = fixture();
    let item = f.app.session.ids.mint_item();
    let stroke = mastik_core::node::Stroke {
        brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
        width: 2.0,
        ..Default::default()
    };
    let radii = RoundedRectRadii::from_single_radius(8.0);
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetStrokes {
            id: f.card,
            strokes: vec![Keyed::new(item, stroke)],
        },
        Operation::SetGeometry {
            id: f.card,
            geometry: mastik_core::GeometryPatch::CornerRadii(radii),
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.session.motion.auto_key = true;
    f.app.session.motion.resize = super::ResizeKeys::Scale;
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    let tx = mastik_core::edit::resize_layer(
        &f.app.session.doc,
        &f.app.session.resolved,
        f.card,
        mastik_core::edit::Handle::BottomRight,
        mastik_core::kurbo::Point::new(170.0, 105.0),
        mastik_core::edit::Resize {
            keep_ratio: false,
            symmetric: false,
            scaling: mastik_core::edit::Scaling::Photographic,
        },
    );
    assert!(
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetStrokes { .. })),
        "fixture: the resize scales the stroke {tx:?}"
    );
    f.app.session.name_step("Scale", crate::theme::icon::RESIZE);
    assert!(f.app.commit_edit(tx));
    let n = f.app.session.doc.get(f.card).unwrap();
    assert_eq!(n.kind().box_size(), Some(Size::new(100.0, 50.0)));
    assert_eq!(
        n.paint().strokes[0].width,
        2.0,
        "the design keeps its width"
    );
    assert_eq!(n.kind().corner_radii(), Some(radii));
    let scale = key_at_250(&f, f.card, Property::ScaleX);
    assert!(scale.is_some_and(|s| (s - 1.5).abs() < 1e-6), "{scale:?}");
    assert_eq!(
        key_at_250(&f, f.card, Property::StrokeWidth(item)),
        None,
        "no stroke weight key"
    );
    assert_eq!(key_at_250(&f, f.card, Property::Radius), None);
}

/// `typed` entered into the several-layer card's Scale.
fn type_several_scale(f: &mut F, typed: &str) {
    use crate::cards::repeat::tests::pass;
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let field = texts(&out)
        .into_iter()
        .filter(|(s, r)| s == "%" && r.left() > 900.0)
        .map(|(_, r)| r)
        .next()
        .expect("the Scale field");
    let at = field.center() - egui::vec2(20.0, 0.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(at)]);
    pass(&f.ctx, &mut f.app, vec![click(true)]);
    pass(&f.ctx, &mut f.app, vec![click(false)]);
    pass(&f.ctx, &mut f.app, vec![]);
    for ch in typed.chars() {
        pass(&f.ctx, &mut f.app, vec![egui::Event::Text(ch.to_string())]);
    }
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    pass(&f.ctx, &mut f.app, vec![enter]);
    pass(&f.ctx, &mut f.app, vec![]);
}

/// Scale's key keys x and y together, and takes both off together.
///
/// flip: `toggle_key` keying the clicked property alone → fails at "y with it".
#[test]
fn scale_keys_as_a_linked_pair() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    f.app.motion_toggle_key(f.card, Property::ScaleX);
    let has = |f: &F, p: Property| {
        f.app
            .session
            .doc
            .get(f.card)
            .unwrap()
            .tracks()
            .iter()
            .any(|t| t.property == p && t.key_at(250).is_some())
    };
    assert!(has(&f, Property::ScaleX));
    assert!(has(&f, Property::ScaleY), "y with it");
    f.app.motion_toggle_key(f.card, Property::ScaleX);
    assert!(!has(&f, Property::ScaleX) && !has(&f, Property::ScaleY));
}

/// In Motion mode an instance gets the *Motion* card: its main's timeline,
/// shown by default, with its length, and the clock's fields; outside Motion
/// mode it has none.
///
/// flip: `inspector_ui` not drawing `clock_card` → fails at "the Motion card".
#[test]
fn an_instance_gets_the_motion_card() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let main = f.screen;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: main,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    f.app.session.selection.set_one(instance);
    let texts = |f: &mut F| {
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let out = f
            .ctx
            .run_ui(Default::default(), |ui| f.app.inspector_ui(ui));
        let mut v = Vec::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut v));
        v
    };
    assert!(
        !texts(&mut f).iter().any(|t| t == "TIMELINES"),
        "not outside Motion mode"
    );
    f.app.set_motion_mode(true);
    let shown = texts(&mut f);
    assert!(
        shown.iter().any(|t| t == "TIMELINES"),
        "the Motion card: {shown:?}"
    );
    assert!(shown.iter().any(|t| t == "shown · 1.00 s"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Delay"), "{shown:?}");
}

/// In private mode the instance's *Motion* card names its main as the rest of
/// the inspector does, by kind and place: neither its head nor its timeline
/// row draws the real name.
///
/// flip: `played_by` naming each main by `n.name()` → fails at "masked".
#[test]
fn the_motion_card_masks_the_main_in_private_mode() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let main = f.screen;
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetName {
            id: main,
            name: "Checkout button".into(),
        },
    ])));
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    f.app.session.selection.set_one(instance);
    f.app.set_motion_mode(true);
    let card = |f: &mut F| {
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let out = f
            .ctx
            .run_ui(Default::default(), |ui| f.app.inspector_ui(ui));
        let mut v = Vec::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut v));
        v
    };
    let named = |texts: &[String]| texts.iter().any(|t| t.contains("Checkout button"));
    let open = card(&mut f);
    assert!(
        open.iter().any(|t| t == "TIMELINES") && named(&open),
        "the fixture: the card names the main outside private mode: {open:?}"
    );
    crate::private::set(true);
    let masked = card(&mut f);
    let word = crate::private::layer(&f.app.session.doc, main).into_owned();
    crate::private::set(false);
    assert!(!named(&masked), "masked: {masked:?}");
    assert!(
        masked.iter().filter(|t| t.contains(&word)).count() >= 2,
        "the head and the row name it {word:?}: {masked:?}"
    );
}

/// A scrub of the instance Motion card's *Delay* lands on release: the clock
/// takes the scrubbed delay.
///
/// flip: `clock_fields` reading Delay without `scrub_held` → fails at "the
/// delay landed".
#[test]
fn scrubbing_an_instances_delay_lands_on_release() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let main = f.screen;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: main,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    f.app.session.selection.set_one(instance);
    f.app.set_motion_mode(true);
    let none = egui::Modifiers::NONE;
    let mut out = held_pass(&mut f, vec![], none);
    for _ in 0..3 {
        out = held_pass(&mut f, vec![], none);
    }
    let label = texts(&out)
        .into_iter()
        .find(|(t, _)| t == "Delay")
        .map(|(_, r)| r.center())
        .expect("the Delay field");
    let mut at = label;
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    for _ in 0..20 {
        at.x += 5.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let delay = f.app.session.doc.get(instance).unwrap().clock().delay_ms;
    assert!(delay.is_some_and(|d| d > 0), "the delay landed: {delay:?}");
}

/// Selecting a layer inside an instance scopes the panel to the instance, on
/// its main's timeline; a move at the playhead there overrides the copy's whole
/// track and leaves the main's, and the track's reset puts the main's back.
///
/// flip: `on_scope` refusing a layer inside an instance's view → fails at
/// "keyed on the copy"; `reset_track` returning the copy's own tracks → fails
/// at "follows again".
#[test]
fn a_key_inside_an_instance_overrides_its_track_and_resets() {
    use mastik_core::reset::ItemState;
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let main = f.screen;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: main,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let copy = f.app.session.doc.get(instance).unwrap().children()[0];
    let item = f.app.session.doc.get(copy).unwrap().tracks()[0].id;
    let state = |f: &F| crate::motion::track_state(&f.app.session.doc, copy, item);
    assert_eq!(
        state(&f),
        Some(ItemState::Follows),
        "the copy follows at first"
    );
    f.app.session.selection.set_one(copy);
    f.app.set_motion_mode(true);
    assert_eq!(
        f.app.session.motion.scope,
        Some(instance),
        "the instance's view"
    );
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let design = f.app.session.doc.get(copy).unwrap().transform();
    f.app
        .session
        .name_step("Move", crate::theme::icon::ARROWS_OUT_CARDINAL);
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetTransform {
        id: copy,
        transform: Affine::translate((5.0, 0.0)) * design,
    }])));
    let at_500 = |f: &F, id: NodeId| {
        f.app.session.doc.get(id).unwrap().tracks()[0]
            .key_at(500)
            .and_then(|k| k.value.number())
    };
    assert_eq!(at_500(&f, copy), Some(45.0), "keyed on the copy");
    assert_eq!(at_500(&f, f.card), Some(40.0), "the main's track stays");
    assert_eq!(state(&f), Some(ItemState::Overridden));
    let tx = crate::motion::reset_track(
        &f.app.session.doc,
        &f.app.session.resolved,
        instance,
        copy,
        item,
    )
    .unwrap();
    f.app.commit_reset(tx);
    assert_eq!(state(&f), Some(ItemState::Follows), "follows again");
}

/// A field's reset in Motion mode off the design time puts the main's value
/// back on the copy: it is not keyed at the playhead, and the copy's track
/// still follows its main's.
///
/// flip: `commit_reset` committing without `past_rewrite` → fails at "the copy is
/// back on its main".
#[test]
fn a_fields_reset_at_the_playhead_is_not_a_key_edit() {
    use mastik_core::reset::ItemState;
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: f.screen,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        f.screen,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let copy = f.app.session.doc.get(instance).unwrap().children()[0];
    let item = f.app.session.doc.get(copy).unwrap().tracks()[0].id;
    let design = f.app.session.doc.get(copy).unwrap().transform();
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTransform {
                id: copy,
                transform: Affine::translate((7.0, 0.0)) * design,
            }]))
    );
    f.app.session.selection.set_one(copy);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app
        .commit_reset(Transaction(vec![Operation::SetTransform {
            id: copy,
            transform: design,
        }]));
    let n = f.app.session.doc.get(copy).unwrap();
    assert_eq!(n.transform(), design, "the copy is back on its main");
    assert_eq!(
        crate::motion::track_state(&f.app.session.doc, copy, item),
        Some(ItemState::Follows)
    );
}

/// The context menu's *Reset instance* in Motion mode off the design time puts
/// the main's values back on the copy, as the card's reset does: no key at the
/// playhead.
///
/// flip: `reset_selection` committing without `past_rewrite` → fails at "the
/// copy is back on its main".
#[test]
fn reset_instance_at_the_playhead_is_not_a_key_edit() {
    use mastik_core::reset::ItemState;
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetComponent {
                id: f.screen,
                component: true,
            }]))
    );
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        f.screen,
        page,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let copy = f.app.session.doc.get(instance).unwrap().children()[0];
    let item = f.app.session.doc.get(copy).unwrap().tracks()[0].id;
    let design = f.app.session.doc.get(copy).unwrap().transform();
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTransform {
                id: copy,
                transform: Affine::translate((7.0, 0.0)) * design,
            }]))
    );
    f.app.session.selection.set_one(copy);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.reset_selection(mastik_core::reset::Kind::All);
    let n = f.app.session.doc.get(copy).unwrap();
    assert_eq!(n.transform(), design, "the copy is back on its main");
    assert_eq!(
        crate::motion::track_state(&f.app.session.doc, copy, item),
        Some(ItemState::Follows),
        "its track follows"
    );
}

/// An instance root keyed by both owners is drawn with its main's pose too, and
/// a move at the playhead keys only what the screen's side must add.
///
/// flip: `rewrite` reading the offset without taking the other owner's off →
/// fails at "the screen's side keys the move alone".
#[test]
fn a_move_of_an_instance_keyed_by_both_owners_keys_its_own_side() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let dot = f.app.session.ids.mint();
    let mut ids = IdSource::new(0x77);
    let track = Keyed::new(
        ids.mint_item(),
        Track {
            property: Property::X,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::Curve(mastik_core::prototype::Easing::Linear),
                },
                Key {
                    ms: 500,
                    value: Value::Number(40.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        Operation::CreateNode {
            id: dot,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(10.0, 10.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((600.0, 0.0))),
            name: Some("Dot".into()),
        },
        Operation::SetComponent {
            id: dot,
            component: true,
        },
        Operation::SetTracks {
            id: dot,
            tracks: vec![track],
        },
    ])));
    let (tx, instance) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        dot,
        f.screen,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    f.app.session.selection.set_one(instance);
    f.app.set_motion_mode(true);
    assert_eq!(f.app.session.motion.scope, Some(f.screen));
    f.app.session.motion.auto_key = true;
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let design = f.app.session.doc.get(instance).unwrap().transform();
    let drawn = |f: &F| {
        f.app
            .session
            .preview_world_transform(instance)
            .unwrap()
            .translation()
            .x
    };
    let before = drawn(&f);
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetTransform {
        id: instance,
        transform: Affine::translate((5.0, 0.0)) * design,
    }])));
    let n = f.app.session.doc.get(instance).unwrap();
    let mine = n
        .tracks()
        .iter()
        .find(|t| t.by_parent && t.property == Property::X)
        .and_then(|t| t.key_at(500))
        .and_then(|k| k.value.number());
    assert_eq!(mine, Some(5.0), "the screen's side keys the move alone");
    f.app.session.refresh_playhead();
    assert!(
        (drawn(&f) - before - 5.0).abs() < 1e-6,
        "drawn where the move put it: {} → {}",
        before,
        drawn(&f)
    );
}

/// On a timeline following the screen's own scroll, the canvas shows the view
/// at the playhead's offset, named on its pill; over time it shows none.
///
/// flip: `canvas_ui` not calling `draw_scroll_view` → fails at "the view's
/// pill".
#[test]
fn the_canvas_shows_the_view_at_the_playheads_offset() {
    use mastik_core::motion::{Drive, Timeline};
    let mut f = fixture();
    let screen = f.screen;
    let timeline = |drive| {
        Transaction(vec![Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline {
                length_ms: 1000,
                drive,
                ..Timeline::default()
            }),
        }])
    };
    let scroll = timeline(Drive::Scroll {
        frame: None,
        from: 0.0,
        to: 400.0,
    });
    assert!(f.app.session.commit(scroll));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    let texts = |f: &mut F| {
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let input = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let out = f.ctx.run_ui(input, |ui| f.app.canvas_ui(ui));
        let mut v = Vec::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut v));
        v
    };
    let shown = texts(&mut f);
    assert!(
        shown.iter().any(|t| t == "View at 200 px"),
        "the view's pill: {shown:?}"
    );
    assert!(f.app.session.commit(timeline(Drive::Time)));
    assert!(!texts(&mut f).iter().any(|t| t.starts_with("View at")));
}

/// A double-click on a nested instance's bar goes to its main, and its clicks
/// never scrub the playhead.
///
/// flip: the lanes' click branch not standing aside for `GoMain` → fails at
/// "the main's view".
#[test]
fn a_double_click_on_an_instance_bar_goes_to_its_main() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let (main, dot) = (f.app.session.ids.mint(), f.app.session.ids.mint());
    let track = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::Opacity,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::default(),
                },
                Key {
                    ms: 1000,
                    value: Value::Number(1.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    let frame = |id, parent, name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(80.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((600.0, 0.0))),
        name: Some(name.into()),
    };
    assert!(f.app.session.commit(Transaction(vec![
        frame(main, page, "Reveal"),
        frame(dot, main, "Dot"),
        Operation::SetTracks {
            id: dot,
            tracks: vec![track],
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
    ])));
    let (tx, _) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        f.screen,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    f.app.set_motion_mode(true);
    let none = egui::Modifiers::NONE;
    let mut out = held_pass(&mut f, vec![], none);
    for _ in 0..3 {
        out = held_pass(&mut f, vec![], none);
    }
    let bar = texts(&out)
        .into_iter()
        .find(|(t, _)| t.starts_with("plays Reveal"))
        .map(|(_, r)| r.center())
        .expect("the instance's bar");
    let before = f.app.session.motion.playhead;
    held_pass(&mut f, vec![egui::Event::PointerMoved(bar)], none);
    for _ in 0..2 {
        held_pass(&mut f, vec![press(bar, true, none)], none);
        held_pass(&mut f, vec![press(bar, false, none)], none);
    }
    held_pass(&mut f, vec![], none);
    assert_eq!(f.app.session.motion.scope, Some(main), "the main's view");
    assert_eq!(f.app.session.motion.playhead, before, "no scrub");
}

/// A click on a nested instance's own diamond inside its bar's span picks the
/// diamond's keys.
///
/// flip: the lanes' bar guard standing aside for every click on the bar →
/// fails at "the diamond picks".
#[test]
fn a_diamond_over_an_instance_bar_picks() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let (main, dot) = (f.app.session.ids.mint(), f.app.session.ids.mint());
    let keyed = |ids: &mut IdSource, property, by_parent, to: f64, at: [u32; 2]| {
        Keyed::new(
            ids.mint_item(),
            Track {
                property,
                keys: at
                    .iter()
                    .zip([0.0, to])
                    .map(|(&ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    })
                    .collect(),
                by_parent,
            },
        )
    };
    let fade = keyed(
        &mut f.app.session.ids,
        Property::Opacity,
        false,
        1.0,
        [0, 1000],
    );
    let frame = |id, parent, name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(80.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((600.0, 0.0))),
        name: Some(name.into()),
    };
    assert!(f.app.session.commit(Transaction(vec![
        frame(main, page, "Reveal"),
        frame(dot, main, "Dot"),
        Operation::SetTracks {
            id: dot,
            tracks: vec![fade],
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
    ])));
    let (tx, inst) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        f.screen,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let side = mastik_core::keying::by_parent_in(&f.app.session.doc, inst, f.screen);
    let slide = keyed(&mut f.app.session.ids, Property::X, side, 40.0, [0, 250]);
    assert!(f.app.session.commit(Transaction(vec![Operation::SetTracks {
        id: inst,
        tracks: vec![slide],
    }])));
    let l = lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let out = held_pass(&mut f, vec![], none);
    let bar = texts(&out)
        .into_iter()
        .find(|(t, _)| t.starts_with("plays Reveal"))
        .map(|(_, r)| r)
        .expect("the instance's bar");
    let at = egui::pos2(l.at0 + (l.at500 - l.at0) / 2.0, bar.center().y);
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let picked = &f.app.session.motion.selected;
    assert!(
        picked.iter().any(|k| k.node == inst && k.ms == 250),
        "the diamond picks: {picked:?}"
    );
}

/// A nested use of a main that plays in view shows its bar in the screen's
/// panel as what it follows, not a clock's passes; in the use's own view the
/// breadcrumb says when nothing above it scrolls.
///
/// flip: `instance_bar` reading an in-view main by its clock → fails at "the
/// bar says it plays in view".
#[test]
fn a_nested_in_view_use_says_what_it_follows() {
    use mastik_core::motion::{Drive, Timeline, ViewRange};
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let (main, dot) = (f.app.session.ids.mint(), f.app.session.ids.mint());
    let track = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::Opacity,
            keys: vec![
                Key {
                    ms: 0,
                    value: Value::Number(0.0),
                    ease: Ease::default(),
                },
                Key {
                    ms: 1000,
                    value: Value::Number(1.0),
                    ease: Ease::default(),
                },
            ],
            by_parent: false,
        },
    );
    let frame = |id, parent, name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(80.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((600.0, 0.0))),
        name: Some(name.into()),
    };
    assert!(f.app.session.commit(Transaction(vec![
        frame(main, page, "Reveal"),
        frame(dot, main, "Dot"),
        Operation::SetTracks {
            id: dot,
            tracks: vec![track],
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline {
                drive: Drive::View(ViewRange::Enter),
                ..Timeline::default()
            }),
        },
    ])));
    let (tx, used) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        main,
        f.screen,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    f.app.session.selection.set_one(f.card);
    f.app.set_motion_mode(true);
    assert_eq!(f.app.session.motion.scope, Some(f.screen));
    fn walk(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 400.0));
    let input = egui::RawInput {
        screen_rect: Some(rect),
        ..Default::default()
    };
    let out = f.ctx.run_ui(input.clone(), |ui| f.app.timeline_panel(ui));
    let mut shown = Vec::new();
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut shown));
    assert!(
        shown
            .iter()
            .any(|t| t == "plays Reveal · in view · as it enters"),
        "the bar says it plays in view: {shown:?}"
    );

    // In the use's own view, its breadcrumb says nothing above it scrolls,
    // until the screen does.
    let inside = f.app.session.doc.get(used).unwrap().children()[0];
    f.app.session.selection.set_one(inside);
    f.app.set_motion_mode(false);
    f.app.set_motion_mode(true);
    assert_eq!(f.app.session.motion.scope, Some(used));
    let crumb = |f: &mut F| {
        let out = f.ctx.run_ui(input.clone(), |ui| f.app.timeline_panel(ui));
        let mut shown = Vec::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut shown));
        shown.into_iter().find(|t| t.starts_with("Reveal"))
    };
    // The crumb's step is the caret glyph, not a typed `›`.
    let path = format!("Reveal{}Dot", crate::theme::icon::CARET_RIGHT);
    let stuck = crumb(&mut f).unwrap_or_default();
    assert!(
        stuck.starts_with(&format!("{path} · No frame")),
        "nothing scrolls: {stuck}"
    );
    let play = mastik_core::prototype::LayerPlay {
        scroll: mastik_core::prototype::ScrollAxis::Vertical,
        ..Default::default()
    };
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetPlay { id: f.screen, play }]))
    );
    assert_eq!(crumb(&mut f), Some(path));
}

/// On a variant's timeline designed at its end, a first key away from the
/// design, which a switch to the variant morphs onto, is drawn in the warn
/// ink; on a plain main it is not.
///
/// flip: the panel's key ink ignoring `stray` → fails at "warned".
#[test]
fn a_variants_first_key_off_its_design_is_warned() {
    use mastik_core::motion::Timeline;
    let mut f = fixture();
    let (screen, card) = (f.screen, f.card);
    let track = Keyed::new(
        f.app.session.ids.mint_item(),
        Track {
            property: Property::X,
            keys: [(0, -40.0), (500, 0.0)]
                .into_iter()
                .map(|(ms, v)| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::default(),
                })
                .collect(),
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetComponent {
            id: screen,
            component: true,
        },
        Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline {
                length_ms: 500,
                design_ms: 500,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: card,
            tracks: vec![track],
        },
    ])));
    let warned = |f: &mut F| {
        f.app.session.selection.set_one(card);
        f.app.set_motion_mode(false);
        f.app.set_motion_mode(true);
        if !f.app.session.motion.open.contains(&card) {
            f.app.session.motion.open.push(card);
        }
        fn walk(s: &egui::Shape, ink: egui::Color32) -> bool {
            match s {
                egui::Shape::Path(p) => p.fill == ink,
                egui::Shape::Vec(v) => v.iter().any(|s| walk(s, ink)),
                _ => false,
            }
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 600.0));
        let input = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let out = f.ctx.run_ui(input, |ui| f.app.timeline_panel(ui));
        let ink = crate::theme::color::warn();
        out.shapes.iter().any(|s| walk(&s.shape, ink))
    };
    assert!(!warned(&mut f), "a plain main's");
    let doc = &f.app.session.doc;
    let (tx, _) = mastik_core::variant::combine(
        doc,
        &f.app.session.resolved,
        &mut f.app.session.ids,
        &[screen],
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    assert!(mastik_core::variant::set_of(&f.app.session.doc, screen).is_some());
    assert!(warned(&mut f), "warned");
}

/// A position row reads the place drawn at the playhead, as the X field does:
/// the card's design x of 20 plus its 40 px offset.
///
/// flip: the panel's track row reading X by `value_text` alone → fails at
/// "the sum".
#[test]
fn a_position_row_reads_the_sum() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    f.app.session.motion.open.push(f.card);
    fn walk(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 600.0));
    let input = egui::RawInput {
        screen_rect: Some(rect),
        ..Default::default()
    };
    let out = f.ctx.run_ui(input, |ui| f.app.timeline_panel(ui));
    let mut shown = Vec::new();
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut shown));
    assert!(shown.iter().any(|t| t == "60.0"), "the sum: {shown:?}");
    assert!(!shown.iter().any(|t| t == "+40.0"), "{shown:?}");
}

/// What one frame of the timeline panel painted: its texts with their rects,
/// its filled rects, and the y of each full-width hairline.
struct Painted {
    texts: Vec<(String, egui::Rect)>,
    rects: Vec<egui::Rect>,
    rules: Vec<f32>,
}

/// One frame of the timeline panel, 1400 wide, given `events`.
fn panel_frame(f: &mut F, events: Vec<egui::Event>) -> Painted {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 400.0),
        )),
        events,
        ..Default::default()
    };
    let out = f.ctx.run_ui(input, |ui| f.app.timeline_panel(ui));
    fn walk(s: &egui::Shape, p: &mut Painted) {
        match s {
            egui::Shape::Text(t) => p
                .texts
                .push((t.galley.text().to_owned(), t.visual_bounding_rect())),
            egui::Shape::Rect(r) => p.rects.push(r.rect),
            egui::Shape::LineSegment { points, .. }
                if points[0].y == points[1].y && points[1].x - points[0].x >= 1000.0 =>
            {
                p.rules.push(points[0].y)
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, p)),
            _ => {}
        }
    }
    let mut p = Painted {
        texts: Vec::new(),
        rects: Vec::new(),
        rules: Vec::new(),
    };
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut p));
    p
}

/// A click at `at`, with the frames around it the app needs to see one.
fn panel_click(f: &mut F, at: egui::Pos2) -> Painted {
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    panel_frame(f, vec![egui::Event::PointerMoved(at)]);
    panel_frame(f, vec![press(true)]);
    panel_frame(f, vec![press(false)]);
    panel_frame(f, vec![])
}

/// The header's controls sit centred between the panel's top and the rule
/// under them, and the crumb starts where the layer names below it start.
/// flip: `timeline_panel` leaving the item spacing under the header → fails at
/// "centred on the band".
#[test]
fn the_header_row_is_centred_on_its_band() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    for _ in 0..2 {
        panel_frame(&mut f, vec![]);
    }
    let p = panel_frame(&mut f, vec![]);
    let mut rules = p.rules.clone();
    rules.sort_by(f32::total_cmp);
    let (top, rule) = (rules[0], rules[1]);
    let mid = (top + rule) / 2.0;
    // Auto-key's and onion skin's buttons, and the resize toggle's track.
    let controls: Vec<_> = p
        .rects
        .iter()
        .filter(|r| r.top() > top && r.bottom() < rule && r.height() == crate::ui::CONTROL_H)
        .collect();
    assert!(controls.len() >= 3, "the header's controls: {controls:?}");
    for c in controls {
        assert!(
            (c.center().y - mid).abs() < 0.75,
            "centred on the band {top}..{rule}: {c:?}"
        );
    }
    let crumb = p
        .texts
        .iter()
        .find(|(t, r)| t.starts_with("Screen") && r.top() < rule);
    let name = p
        .texts
        .iter()
        .find(|(t, r)| t == "Screen" && r.top() > rule);
    let (Some((_, crumb)), Some((_, name))) = (crumb, name) else {
        panic!("the crumb and the screen's row: {:?}", p.texts);
    };
    assert_eq!(
        crumb.left(),
        name.left(),
        "the crumb starts where the names do"
    );
}

/// The Length menu opens from the length under the header and sets a preset.
/// flip: `length_menu` taking a preset's row without setting `to` → fails at
/// "the preset is the length".
#[test]
fn the_length_menu_sets_a_preset() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let p = panel_frame(&mut f, vec![]);
    let len = f.app.motion_timeline().unwrap_or_default().length_ms;
    let face = crate::motion::panel::seconds(f64::from(len));
    let head = p
        .texts
        .iter()
        .find(|(t, _)| *t == face)
        .map(|(_, r)| r.center());
    let open = panel_click(&mut f, head.expect("the length's face"));
    let five = open
        .texts
        .iter()
        .find(|(t, _)| t == "5 s")
        .map(|(_, r)| r.center());
    assert!(
        open.texts.iter().any(|(t, _)| t == "Length"),
        "the field over the presets"
    );
    panel_click(&mut f, five.expect("the 5 s preset"));
    assert_eq!(
        f.app.motion_timeline().map(|t| t.length_ms),
        Some(5000),
        "the preset is the length"
    );
}

/// The panel with no timeline to show keeps the height it is dragged to, and
/// its note sits at the names' inset.
/// flip: `timeline_panel` without the content's minimum size → fails at "keeps
/// the dragged height".
#[test]
fn an_empty_timeline_keeps_its_dragged_height() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.scope = None;
    let p = panel_frame(&mut f, vec![]);
    let note = p
        .texts
        .iter()
        .find(|(t, _)| t.starts_with("Select a layer in a top-level frame"))
        .map(|(_, r)| *r)
        .expect("the note");
    assert!(
        note.left() >= crate::ui::CARD_MARGIN_X,
        "inset from the edge: {note:?}"
    );
    let height = |f: &F| {
        egui::PanelState::load(&f.ctx, egui::ViewportId::ROOT.root_ui_id().with("timeline"))
            .map(|s| s.outer_rect.height())
            .unwrap_or_default()
    };
    let before = height(&f);
    let top = 400.0 - before;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let mut at = egui::pos2(700.0, top);
    panel_frame(&mut f, vec![egui::Event::PointerMoved(at)]);
    panel_frame(&mut f, vec![button(at, true)]);
    for _ in 0..8 {
        at.y -= 10.0;
        panel_frame(&mut f, vec![egui::Event::PointerMoved(at)]);
    }
    panel_frame(&mut f, vec![button(at, false)]);
    for _ in 0..3 {
        panel_frame(&mut f, vec![]);
    }
    assert!(
        (height(&f) - (before + 80.0)).abs() < 1.0,
        "keeps the dragged height: {before} → {}",
        height(&f)
    );
}

/// The panel's top edge lights as the layers panel's does: not as the pointer
/// arrives, but once it has rested there, anywhere egui shows the resize
/// cursor — here 6pt inside the panel, past the 3pt grab radius.
/// flip: `ui::panel_edge` measuring the band as the grab radius about the edge
/// → fails at "lit after the dwell".
#[test]
fn the_timelines_edge_lights_after_a_rest() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let at_time = |f: &mut F, t: f64, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 400.0),
            )),
            time: Some(t),
            events,
            ..Default::default()
        };
        let app = &mut f.app;
        let _ = f.ctx.run_ui(input, |ui| app.timeline_panel(ui));
    };
    at_time(&mut f, 0.0, vec![]);
    let top = egui::PanelState::load(&f.ctx, egui::ViewportId::ROOT.root_ui_id().with("timeline"))
        .expect("the panel's rect")
        .outer_rect
        .top();
    at_time(
        &mut f,
        0.1,
        vec![egui::Event::PointerMoved(egui::pos2(950.0, top + 6.0))],
    );
    at_time(&mut f, 0.15, vec![]);
    assert!(!f.app.timeline_edge.lit(), "dark as the pointer arrives");
    at_time(&mut f, 0.5, vec![]);
    assert!(f.app.timeline_edge.lit(), "lit after the dwell");
}

/// A row's name in the timeline selects its layer.
/// flip: `timeline_body` dropping `LaneAct::Select` → fails at "the screen's row
/// selects it".
#[test]
fn a_rows_name_selects_its_layer() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    panel_frame(&mut f, vec![]);
    let p = panel_frame(&mut f, vec![]);
    let row = |p: &Painted, name: &str| {
        p.texts
            .iter()
            .filter(|(t, _)| t == name)
            .map(|(_, r)| r.center())
            .next_back()
            .unwrap_or_else(|| panic!("{name}'s row: {:?}", p.texts))
    };
    let screen = row(&p, "Screen");
    panel_click(&mut f, screen);
    assert_eq!(
        f.app.session.selection.ids(),
        &[f.screen],
        "the screen's row selects it"
    );
}

/// The rows scroll under the ruler by the wheel when they overflow the panel.
/// flip: `timeline_body` ignoring the wheel → fails at "the wheel scrolls".
#[test]
fn the_rows_scroll_under_the_ruler() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.open = vec![f.card];
    panel_frame(&mut f, vec![]);
    let p = panel_frame(&mut f, vec![]);
    let (_, name) = p
        .texts
        .iter()
        .find(|(t, _)| t == "Card")
        .expect("the card's row");
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -60.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Default::default(),
    };
    panel_frame(&mut f, vec![egui::Event::PointerMoved(name.center())]);
    for _ in 0..30 {
        panel_frame(&mut f, vec![wheel.clone()]);
    }
    assert!(f.app.session.motion.scroll > 0.0, "the wheel scrolls");
    // It stops at the last row.
    for _ in 0..200 {
        panel_frame(&mut f, vec![wheel.clone()]);
    }
    let end = f.app.session.motion.scroll;
    for _ in 0..20 {
        panel_frame(&mut f, vec![wheel.clone()]);
    }
    assert_eq!(f.app.session.motion.scroll, end, "held at the last row");
    assert!(end < 2000.0, "short of the wheel's whole run: {end}");
}

/// The ruler's last label fits in the panel: the lanes end short of the edge
/// by the label's width.
/// flip: `timeline_body` without the `tail` → fails at "fits".
#[test]
fn the_rulers_last_label_fits() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    panel_frame(&mut f, vec![]);
    let p = panel_frame(&mut f, vec![]);
    let len = f.app.motion_timeline().unwrap_or_default().length_ms;
    let last = crate::motion::panel::seconds(f64::from(len));
    let r = p
        .texts
        .iter()
        .filter(|(t, _)| *t == last)
        .map(|(_, r)| *r)
        .min_by(|a, b| a.top().total_cmp(&b.top()).reverse())
        .expect("the last mark");
    assert!(
        r.right() <= 1400.0 - crate::ui::CARD_MARGIN_X + 0.5,
        "fits: {r:?}"
    );
}

/// Scrubbing the Length field moves the length on release; the field is not
/// put back to the stored length each pass.
/// flip: `length_menu` without `scrub_held` → fails at "the scrub set it".
#[test]
fn scrubbing_the_length_sets_it() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let p = panel_frame(&mut f, vec![]);
    let before = f.app.motion_timeline().unwrap_or_default().length_ms;
    let face = crate::motion::panel::seconds(f64::from(before));
    let head = p
        .texts
        .iter()
        .find(|(t, _)| *t == face)
        .map(|(_, r)| r.center())
        .expect("the length's face");
    let open = panel_click(&mut f, head);
    let field = open
        .texts
        .iter()
        .find(|(t, _)| t == "Length")
        .map(|(_, r)| r.center())
        .expect("the Length field");
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    panel_frame(&mut f, vec![egui::Event::PointerMoved(field)]);
    panel_frame(&mut f, vec![button(field, true)]);
    let mut at = field;
    for _ in 0..20 {
        at.x += 5.0;
        panel_frame(&mut f, vec![egui::Event::PointerMoved(at)]);
    }
    panel_frame(&mut f, vec![button(at, false)]);
    panel_frame(&mut f, vec![]);
    let after = f.app.motion_timeline().unwrap_or_default().length_ms;
    assert!(after > before + 50, "the scrub set it: {before} → {after}");
}

/// One canvas frame of 800×600 given `events`, a tenth of a second after the last.
fn canvas_frame(f: &mut F, events: Vec<egui::Event>) {
    let time = f.ctx.input(|i| i.time) + 0.1;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    };
    let app = &mut f.app;
    let _ = f.ctx.run_ui(input, |ui| {
        app.motion_tick(ui.ctx());
        app.canvas_ui(ui);
    });
}

/// A canvas drag in world space from `from` to `to`, in eight steps. The move
/// starts from the first step, so it carries the layer 7/8 of the way.
fn canvas_drag(f: &mut F, from: mastik_core::kurbo::Point, to: mastik_core::kurbo::Point) {
    let rect = f.app.canvas_rect;
    let at = |app: &MastikApp, w| app.to_screen(w, rect, 1.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let start = at(&f.app, from);
    canvas_frame(f, vec![egui::Event::PointerMoved(start)]);
    canvas_frame(f, vec![button(start, true)]);
    for step in 1..=8 {
        let w = from + (to - from) * (f64::from(step) / 8.0);
        let p = at(&f.app, w);
        canvas_frame(f, vec![egui::Event::PointerMoved(p)]);
    }
    let end = at(&f.app, to);
    canvas_frame(f, vec![button(end, false)]);
    canvas_frame(f, Vec::new());
}

/// The timeline opening or resized under the canvas covers it, not pans it: the
/// world point at the canvas's top-left stays there as its bottom edge moves.
/// flip: `canvas_ui` without the bottom-edge camera shift → fails at "the top
/// stays put".
#[test]
fn a_shorter_canvas_keeps_its_top_where_it_was() {
    use mastik_core::kurbo::Point;
    let mut f = fixture();
    f.app.session.camera.center = Point::new(200.0, 200.0);
    f.app.session.camera.zoom = 2.0;
    let mut top = Vec::new();
    for h in [600.0, 600.0, 380.0, 520.0] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, h),
            )),
            ..Default::default()
        };
        let app = &mut f.app;
        let _ = f.ctx.run_ui(input, |ui| app.canvas_ui(ui));
        let rect = f.app.canvas_rect;
        top.push(f.app.to_world(rect.min, rect, 1.0));
    }
    for t in &top[1..] {
        assert!((t.y - top[0].y).abs() < 1e-9, "the top stays put: {top:?}");
    }
}

/// A canvas move of a posed layer lands from where it is drawn: a card keyed
/// far right, dragged left at the playhead, stays in its frame even though its
/// stored place moved as far would leave it.
/// flip: `move_destination` measuring the stored bounds → fails at "stays in
/// its frame".
#[test]
fn a_posed_layer_moves_from_where_it_is_drawn() {
    use mastik_core::kurbo::{Point, Vec2};
    let mut f = fixture();
    let mut tracks = f.app.session.doc.get(f.card).unwrap().tracks().to_vec();
    tracks[0].value.keys[1].value = Value::Number(300.0);
    let card = f.card;
    f.app.session.adopt_document(
        {
            let mut doc = f.app.session.doc.clone();
            doc.apply(&Transaction(vec![Operation::SetTracks {
                id: card,
                tracks,
            }]))
            .unwrap();
            doc
        },
        None,
    );
    f.app.session.selection.set_one(card);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.camera.center = Point::new(200.0, 200.0);
    f.app.session.camera.zoom = 1.0;
    for _ in 0..2 {
        canvas_frame(&mut f, Vec::new());
    }
    assert_eq!(drawn_x(&f), 320.0, "the fixture draws the card at its key");
    let from = Point::new(370.0, 55.0);
    // By -227.5 to x 92.5, clear of every snap; the stored place moved as far
    // is at -207.5, out of the frame.
    canvas_drag(&mut f, from, from - Vec2::new(260.0, 0.0));
    assert_eq!(
        f.app.session.doc.get(card).and_then(|n| n.parent()),
        Some(f.screen),
        "stays in its frame"
    );
    assert!(
        (drawn_x(&f) - 92.5).abs() <= 0.5,
        "drawn where it was dropped: {}",
        drawn_x(&f)
    );
}

/// A posed layer's resize handle takes the pointer onto the committed box: a
/// 10 px drag of the right handle grows the card by 10, not by the pose's
/// offset too.
///
/// flip: `resize_tx` passing the drawn pointer through → fails at "grows by
/// the drag".
#[test]
fn resizing_a_posed_layer_grows_it_by_the_drag() {
    use mastik_core::kurbo::{Point, Vec2};
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.camera.center = Point::new(200.0, 200.0);
    f.app.session.camera.zoom = 1.0;
    for _ in 0..2 {
        canvas_frame(&mut f, Vec::new());
    }
    assert_eq!(drawn_x(&f), 60.0, "the fixture draws the card at its key");
    let from = Point::new(160.0, 55.0);
    canvas_drag(&mut f, from, from + Vec2::new(10.0, 0.0));
    let w = f.app.session.resolved.world_bounds(f.card).unwrap().width();
    assert!((w - 110.0).abs() <= 0.5, "grows by the drag: {w}");
}

/// In Motion mode Align and Flip act on the box the playhead draws: *Align
/// left* puts the drawn card at its screen's left, and *Flip horizontal*
/// keeps its drawn centre.
///
/// flip: `as_drawn` ignoring the playhead → fails at "drawn at the left edge"
/// (40, the ledger's 20 px move laid on the pose).
#[test]
fn align_and_flip_act_on_the_drawn_box() {
    use mastik_core::build::{Axis, Edge};
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    assert_eq!(drawn_x(&f), 60.0, "the fixture draws the card at its key");
    f.app.align(Axis::X, Edge::Min);
    f.app.session.refresh_playhead();
    assert!(
        drawn_x(&f).abs() < 1e-6,
        "drawn at the left edge: {}",
        drawn_x(&f)
    );
    let centre = |f: &F| f.app.session.playhead_bounds(f.card).unwrap().center().x;
    let before = centre(&f);
    f.app.flip(Axis::X);
    f.app.session.refresh_playhead();
    assert!(
        (centre(&f) - before).abs() < 1e-6,
        "the drawn centre stays: {} vs {before}",
        centre(&f)
    );
}

/// In Motion mode the spacing field's gap is the gap the playhead draws: a
/// typed gap lands between the drawn boxes, not the stored ones.
/// flip: `spacing_tx` reading the committed tree without `as_drawn` → fails
/// at "the drawn gap".
#[test]
fn spacing_sets_the_drawn_gap() {
    use mastik_core::build::Axis;
    let mut f = fixture();
    let other = with_other(&mut f, false);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let gap = |f: &F| {
        let a = f.app.session.playhead_bounds(f.card).unwrap();
        let b = f.app.session.playhead_bounds(other).unwrap();
        b.x0 - a.x1
    };
    assert!((gap(&f) - 25.0).abs() > 1.0, "fixture: not already 25");
    let tx = f.app.spacing_tx(Axis::X, 25.0);
    f.app.commit_edit(tx);
    f.app.session.refresh_playhead();
    assert!((gap(&f) - 25.0).abs() < 1e-6, "the drawn gap: {}", gap(&f));
}

/// The fixture with a second 100×50 card *Other* at (200, 200), keyed to move
/// as the card does when `keyed`, selected with the card. Answers the other.
fn with_other(f: &mut F, keyed: bool) -> NodeId {
    let other = f.app.session.ids.mint();
    let mut ops = vec![Operation::CreateNode {
        id: other,
        parent: f.screen,
        index: 1,
        kind: NodeKind::Artboard {
            size: Size::new(100.0, 50.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((200.0, 200.0))),
        name: Some("Other".into()),
    }];
    if keyed {
        let mut tracks = f.app.session.doc.get(f.card).unwrap().tracks().to_vec();
        tracks[0].id = f.app.session.ids.mint_item();
        ops.push(Operation::SetTracks { id: other, tracks });
    }
    let mut doc = f.app.session.doc.clone();
    doc.apply(&Transaction(ops)).unwrap();
    f.app.session.adopt_document(doc, None);
    f.app.session.selection.set_one(f.card);
    f.app.session.selection.add(other);
    other
}

/// In Motion mode the align target is the box the playhead draws: *Align
/// left* to a posed key layer puts the other card's drawn left at the key's
/// drawn left, and *Align centre* by visual centres at its drawn centre.
///
/// flip: `align` reading `align_target` off the committed tree → fails at "at
/// the key's drawn left"; `align_visual_centres` measuring the key's visual
/// centre on the committed tree → fails at "at the key's drawn centre".
#[test]
fn align_targets_a_posed_key_where_it_is_drawn() {
    use mastik_core::build::{Axis, Edge};
    let mut f = fixture();
    let other = with_other(&mut f, false);
    f.app.session.selection.set_key(f.card);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    assert_eq!(drawn_x(&f), 60.0, "the fixture draws the card at its key");
    let left = |f: &F| f.app.session.playhead_bounds(other).unwrap().min_x();
    f.app.align(Axis::X, Edge::Min);
    f.app.session.refresh_playhead();
    assert!(
        (left(&f) - 60.0).abs() < 1e-6,
        "at the key's drawn left: {}",
        left(&f)
    );
    f.app.align_visual = true;
    f.app.align(Axis::X, Edge::Mid);
    f.app.session.refresh_playhead();
    let centre = f.app.session.playhead_bounds(other).unwrap().center().x;
    assert!(
        (centre - 110.0).abs() < 1e-6,
        "at the key's drawn centre: {centre}"
    );
}

/// Two posed cards resized by a 10 px drag of the set's right handle, drawn on
/// their posed box, grow by that pixel, not by the pose's offset too.
///
/// flip: `resize_tx` measuring the set on the committed tree → fails at "grows
/// by the drag".
#[test]
fn resizing_two_posed_layers_grows_them_by_the_drag() {
    use mastik_core::kurbo::{Point, Vec2};
    let mut f = fixture();
    let other = with_other(&mut f, true);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.camera.center = Point::new(200.0, 150.0);
    f.app.session.camera.zoom = 1.0;
    for _ in 0..2 {
        canvas_frame(&mut f, Vec::new());
    }
    assert_eq!(drawn_x(&f), 60.0, "the fixture draws the card at its key");
    let union = |f: &F| {
        let s = &f.app.session;
        s.playhead_bounds(f.card)
            .unwrap()
            .union(s.playhead_bounds(other).unwrap())
    };
    assert_eq!(union(&f).min_x(), 60.0, "fixture: the set drawn at its key");
    assert_eq!(union(&f).width(), 280.0, "fixture: the drawn set");
    // Drawn from 60 to 340 across and 30 to 250 down: the right handle's middle.
    let from = Point::new(340.0, 140.0);
    canvas_drag(&mut f, from, from + Vec2::new(10.0, 0.0));
    f.app.session.refresh_playhead();
    let w = union(&f).width();
    assert!((w - 290.0).abs() <= 0.5, "grows by the drag: {w}");
}

/// Two posed cards with the set's origin placed at its left edge flip about
/// that edge as drawn: the drawn set ends where it started, at 60, and the
/// origin stays on that drawn point.
///
/// flip: `flip` reading the placed origin off the committed tree → fails at
/// "mirrored about the drawn origin"; `flip` keeping the origin on the
/// committed box → fails at "the origin stays on the drawn edge".
#[test]
fn a_placed_origin_flip_mirrors_about_the_drawn_origin() {
    use mastik_core::build::Axis;
    use mastik_core::kurbo::Vec2;
    let mut f = fixture();
    let other = with_other(&mut f, true);
    f.app.session.selection.set_pivot(Some(Vec2::new(0.0, 0.5)));
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let union = |f: &F| {
        let s = &f.app.session;
        s.playhead_bounds(f.card)
            .unwrap()
            .union(s.playhead_bounds(other).unwrap())
    };
    assert_eq!(union(&f).min_x(), 60.0, "fixture: the set drawn at its key");
    f.app.flip(Axis::X);
    f.app.session.refresh_playhead();
    let right = union(&f).max_x();
    assert!(
        (right - 60.0).abs() < 1e-6,
        "mirrored about the drawn origin: {right}"
    );
    assert_eq!(
        f.app.session.selection.pivot().map(|p| p.x),
        Some(1.0),
        "the origin stays on the drawn edge, now the set's right"
    );
}

/// A commit at the playhead draws the layer posed under its new design at
/// once, not for a frame at the old pose.
/// flip: `clear_preview` keeping the old playhead layer → fails at "posed
/// under the new design".
#[test]
fn a_commit_at_the_playhead_poses_the_new_design_at_once() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.motion_tick(&f.ctx.clone());
    let design = f.app.session.doc.get(f.card).unwrap().transform();
    let y = |f: &F| {
        f.app
            .session
            .preview_world_transform(f.card)
            .unwrap()
            .translation()
            .y
    };
    assert_eq!(y(&f), 30.0, "the fixture's card");
    assert!(f.app.commit_edit(Transaction(vec![Operation::SetTransform {
        id: f.card,
        transform: Affine::translate((0.0, 10.0)) * design,
    }])));
    assert_eq!(y(&f), 40.0, "posed under the new design");
}

/// Every text the full app drew this pass, with its rect.
fn texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Text(t) => {
                out.push((t.galley.text().to_owned(), t.visual_bounding_rect()))
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut v = Vec::new();
    out.shapes.iter().for_each(|c| walk(&c.shape, &mut v));
    v
}

/// `Escape` mid-scrub of the Length field puts the length back and leaves the
/// menu open; the scrub moves in whole seconds.
/// flip: `hold_scrub` not arming `InFlight::held_scrub` → fails at "the menu
/// stays open".
#[test]
fn escape_mid_length_scrub_keeps_the_menu() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let before = f.app.motion_timeline().unwrap_or_default().length_ms;
    let face = crate::motion::panel::seconds(f64::from(before));
    let head = texts(&out)
        .into_iter()
        .find(|(t, _)| *t == face)
        .map(|(_, r)| r.center())
        .expect("face");
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(head)]);
    pass(&f.ctx, &mut f.app, vec![button(head, true)]);
    pass(&f.ctx, &mut f.app, vec![button(head, false)]);
    let out = pass(&f.ctx, &mut f.app, vec![]);
    let field = texts(&out)
        .into_iter()
        .find(|(t, _)| t == "Length")
        .map(|(_, r)| r.center())
        .expect("field");
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(field)]);
    pass(&f.ctx, &mut f.app, vec![button(field, true)]);
    let mut at = field;
    for _ in 0..20 {
        at.x += 5.0;
        pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(at)]);
    }
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let open = |o: &egui::FullOutput| texts(o).iter().any(|(t, _)| t == "Length");
    let len = |f: &F| f.app.motion_timeline().map(|t| t.length_ms);
    // The field's number: the one text beside the Length label on its row.
    let shown = |o: &egui::FullOutput| {
        texts(o)
            .into_iter()
            .find(|(t, r)| (r.center().y - field.y).abs() < 4.0 && t.parse::<f64>().is_ok())
            .map(|(t, _)| t)
    };
    let o = pass(&f.ctx, &mut f.app, vec![]);
    let mid = shown(&o).expect("the scrubbed number");
    assert!(
        !mid.contains('.') && mid != "1",
        "the scrub moved in whole seconds: {mid}"
    );
    pass(&f.ctx, &mut f.app, vec![escape]);
    for _ in 0..2 {
        pass(&f.ctx, &mut f.app, vec![]);
    }
    pass(&f.ctx, &mut f.app, vec![button(at, false)]);
    let o = pass(&f.ctx, &mut f.app, vec![]);
    assert!(open(&o), "the menu stays open");
    assert_eq!(
        shown(&o).as_deref(),
        Some("1"),
        "the field shows the length again"
    );
    assert_eq!(len(&f), Some(before), "the length is put back");
}

/// The loop button sits as far from play as from the time after it, ink to ink.
/// flip: `timeline_header` keeping the column gap between play and loop →
/// fails at "loop sits midway".
#[test]
fn the_loop_button_sits_midway_between_play_and_the_time() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    panel_frame(&mut f, vec![]);
    let p = panel_frame(&mut f, vec![]);
    let at = |s: &str| {
        p.texts
            .iter()
            .find(|(t, _)| t.starts_with(s))
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("{s:?} in {:?}", p.texts))
    };
    let (play, lp, time) = (
        at(crate::theme::icon::PLAY),
        at(crate::theme::icon::LOOP),
        at("0.00 s"),
    );
    let (before, after) = (lp.left() - play.right(), time.left() - lp.right());
    assert!(
        (before - after).abs() < 2.0,
        "loop sits midway: {before} before it, {after} after"
    );
}

/// With onion skin on, a frame of the app hangs faded copies of the selected
/// card under its screen; a frame that moves nothing keeps the same copies,
/// and turning it off takes them away.
/// flip: `draw_canvas` not installing `onion_now` → fails at "the copies are
/// drawn".
#[test]
fn onion_skin_draws_copies_of_the_selection() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.onion = true;
    f.app.motion_seek(250.0);
    pass(&f.ctx, &mut f.app, vec![]);
    let copies = |f: &F| {
        let (_, _, ov) = f.app.session.render_inputs();
        (ov.onion_stamp(), ov.ghosts_of(f.screen).count())
    };
    let (stamp, n) = copies(&f);
    assert_eq!(n, 2, "the copies are drawn, at 0 and 500 ms");
    pass(&f.ctx, &mut f.app, vec![]);
    assert_eq!(copies(&f).0, stamp, "kept while nothing moved");
    f.app.session.motion.onion = false;
    pass(&f.ctx, &mut f.app, vec![]);
    assert_eq!(copies(&f).1, 0, "off takes them away");
}

/// Present mode draws the design, not Motion mode's playhead pose or onion
/// copies; leaving it poses the canvas again.
///
/// flip: `present_ui` not calling `unpose` → fails at "the design is
/// presented".
#[test]
fn presenting_from_motion_mode_draws_the_design() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.onion = true;
    f.app.motion_seek(250.0);
    pass(&f.ctx, &mut f.app, vec![]);
    let onion = |f: &F| f.app.session.render_inputs().2.ghosts_of(f.screen).count();
    assert_eq!(onion(&f), 2, "fixture: onion copies");
    assert!((drawn_x(&f) - 40.0).abs() < 1e-6, "fixture: posed");
    f.app.start_presenting(&f.ctx);
    assert!(f.app.presenting.is_some(), "fixture: presenting");
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(
        (drawn_x(&f) - 20.0).abs() < 1e-6,
        "the design is presented: {}",
        drawn_x(&f)
    );
    assert_eq!(onion(&f), 0, "no onion copies");
    f.app.stop_presenting(&f.ctx);
    pass(&f.ctx, &mut f.app, vec![]);
    assert!((drawn_x(&f) - 40.0).abs() < 1e-6, "posed again");
}

/// The document as the playhead draws it is copied and settled once per
/// revision, shaping and pose: a door asked again on the same frame (a resize's
/// every pointer move) reads the same copy, and a font landing, an edit or a
/// moved playhead a new one.
///
/// flip: `as_drawn` building its copy on every call → fails at "the same
/// copy"; its key without `shaped` → fails at "a new copy after a font lands";
/// without `revision` → fails at "a new copy after an edit".
#[test]
fn as_drawn_copies_the_posed_document_once_per_pose() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    let card = f.card;
    let read = |f: &F| {
        let mut seen = None;
        f.app.session.as_drawn(|doc, _| {
            let n = doc.get(card).unwrap();
            seen = Some((
                std::ptr::from_ref(n) as usize,
                n.transform().translation().x,
            ));
            Transaction::default()
        });
        seen.unwrap()
    };
    let (first, x) = read(&f);
    assert!((x - 40.0).abs() < 1e-6, "fixture: drawn at the pose: {x}");
    assert_eq!(read(&f).0, first, "the same copy");
    // A font landing re-shapes text and moves no revision: a new copy.
    f.app.session.fonts_changed();
    f.app.session.refresh_playhead();
    let reshaped = read(&f).0;
    assert_ne!(reshaped, first, "a new copy after a font lands");
    // An edit at a still playhead: a new copy.
    let opacity = Operation::SetOpacity {
        id: card,
        opacity: 0.5,
    };
    assert!(f.app.session.commit(Transaction(vec![opacity])));
    f.app.session.refresh_playhead();
    assert_ne!(read(&f).0, reshaped, "a new copy after an edit");
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    let (_, x) = read(&f);
    assert!((x - 60.0).abs() < 1e-6, "a new pose read: {x}");
}

/// A track row lights under the pointer on its key button too, which takes
/// the hover from the row.
/// flip: `timeline_body` lighting on `row_r.hovered()` → fails at "the row
/// lights under its key button".
#[test]
fn a_track_row_lights_under_its_key_button() {
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.open.push(f.card);
    let p = panel_frame(&mut f, vec![]);
    let row = p
        .texts
        .iter()
        .find(|(t, r)| t == "x" && r.left() < 200.0)
        .map(|(_, r)| r.center().y)
        .unwrap_or_else(|| panic!("the X track's row: {:?}", p.texts));
    // The key button sits 13pt in from the names column's 200pt edge.
    let at = egui::pos2(187.0, row);
    panel_frame(&mut f, vec![egui::Event::PointerMoved(at)]);
    let p = panel_frame(&mut f, vec![]);
    assert!(
        p.rects.iter().any(|r| r.width() > 1000.0
            && r.height() == crate::ui::MENU_ROW_H
            && r.y_range().contains(row)),
        "the row lights under its key button"
    );
}

/// A click on a key opens the Key popover just above it, its rows for that
/// key; `Escape` closes it and leaves the key picked; a click on the canvas
/// closes it too.
/// flip: `timeline_body` not opening the popover on a click's `Pick` → fails
/// at "the popover opens".
#[test]
fn a_click_on_a_key_opens_its_popover_above_it() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.session.motion.open.push(f.card);
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let t = texts(&out);
    // The x track's key at 500 ms: its ruler mark's tick, on the x row.
    let mark = t
        .iter()
        .find(|(s, _)| s == "0.50 s")
        .map(|(_, r)| *r)
        .expect("the ruler's 0.50 s");
    let tick = mark.left() - 3.0;
    let row = t
        .iter()
        .find(|(s, r)| s == "x" && r.top() > mark.bottom())
        .map(|(_, r)| r.center().y)
        .expect("the x track's row");
    let key = egui::pos2(tick, row);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(key)]);
    pass(&f.ctx, &mut f.app, vec![button(key, true)]);
    pass(&f.ctx, &mut f.app, vec![button(key, false)]);
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..2 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let t = texts(&out);
    let head = t
        .iter()
        .find(|(s, _)| s.starts_with("Card x · 0.50 s"))
        .map(|(_, r)| *r);
    let head = head.expect("the popover opens");
    assert!(head.bottom() < row, "above the key: {head:?}");
    assert!(
        (head.center().x - key.x).abs() < 160.0,
        "over the key: {head:?} against {key:?}"
    );
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    pass(&f.ctx, &mut f.app, vec![escape]);
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(f.app.session.motion.popover.is_none(), "Escape closes it");
    assert_eq!(
        f.app.session.motion.selected.len(),
        1,
        "and leaves the key picked"
    );
    // Open again, then a click on the canvas closes it.
    pass(&f.ctx, &mut f.app, vec![button(key, true)]);
    pass(&f.ctx, &mut f.app, vec![button(key, false)]);
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(f.app.session.motion.popover.is_some(), "open again");
    let away = egui::pos2(700.0, 60.0);
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(away)]);
    pass(&f.ctx, &mut f.app, vec![button(away, true)]);
    pass(&f.ctx, &mut f.app, vec![button(away, false)]);
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(
        f.app.session.motion.popover.is_none(),
        "a click away closes it"
    );
}

/// The Key popover closes while the timeline is hidden (focus mode, a compare),
/// so it does not come back with the timeline; the keys stay picked.
/// flip: `timeline_panel` not closing the popover after a gap in its passes →
/// fails at "closed after the timeline was hidden".
#[test]
fn the_key_popover_closes_when_the_timeline_hides() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    f.app.session.motion.selected = vec![crate::motion::KeyRef {
        node: f.card,
        track,
        ms: 500,
    }];
    f.app.session.motion.open.push(f.card);
    pass(&f.ctx, &mut f.app, vec![]);
    f.app.session.motion.popover = Some((f.card, track));
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(f.app.session.motion.popover.is_some(), "fixture: open");
    // A pass that draws no timeline, as focus mode's.
    let _ = f.ctx.run_ui(egui::RawInput::default(), |_| {});
    pass(&f.ctx, &mut f.app, vec![]);
    assert!(
        f.app.session.motion.popover.is_none(),
        "closed after the timeline was hidden"
    );
    assert_eq!(
        f.app.session.motion.selected.len(),
        1,
        "the key stays picked"
    );
}

/// A scrub of the Key popover's Time carries the key along the whole drag and
/// moves it on release, rather than snapping back to the stored time each pass.
/// flip: `key_time_value` without `scrub_held` → fails at "the key moved with
/// the whole drag".
#[test]
fn scrubbing_a_keys_time_moves_it() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    f.app.session.motion.selected = vec![crate::motion::KeyRef {
        node: f.card,
        track,
        ms: 500,
    }];
    f.app.session.motion.open.push(f.card);
    // After a first frame: a timeline drawn for the first time opens closed.
    pass(&f.ctx, &mut f.app, vec![]);
    f.app.session.motion.popover = Some((f.card, track));
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let field = texts(&out)
        .into_iter()
        .find(|(t, _)| t == "Time")
        .map(|(_, r)| r.center())
        .expect("the Key popover's Time");
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(field)]);
    pass(&f.ctx, &mut f.app, vec![button(field, true)]);
    let mut at = field;
    for _ in 0..20 {
        at.x += 4.0;
        pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(at)]);
    }
    pass(&f.ctx, &mut f.app, vec![button(at, false)]);
    pass(&f.ctx, &mut f.app, vec![]);
    let keys: Vec<u32> = f.app.session.doc.get(f.card).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| k.ms)
        .collect();
    // 80 points at 2.5 ms a point.
    assert!(
        keys[1] >= 650,
        "the key moved with the whole drag: {keys:?}"
    );
}

/// Over two picked keys that disagree, *Value* reads *Mixed*: a bare focus and
/// `Enter` changes nothing, and the first key's number typed in gives it to both.
/// flip: the Value gate without `ui::typed_commit` → fails at "both keys";
/// `note_typed_commit` arming without a keystroke → fails at "untyped: unchanged".
#[test]
fn the_first_keys_value_typed_over_mixed_reaches_every_key() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    let key = |ms| crate::motion::KeyRef {
        node: f.card,
        track,
        ms,
    };
    f.app.session.motion.selected = vec![key(0), key(500)];
    f.app.session.motion.open.push(f.card);
    pass(&f.ctx, &mut f.app, vec![]);
    f.app.session.motion.popover = Some((f.card, track));
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    // The popover's *Value* label, then the word its field reads beside it; the
    // inspector's fields read *Mixed* too.
    let runs = texts(&out);
    let label = runs
        .iter()
        .find(|(t, _)| t == "Value")
        .map(|(_, r)| *r)
        .expect("the Key popover's Value");
    let field = runs
        .iter()
        .find(|(t, r)| {
            t == crate::ui::MIXED_WORD
                && (r.center().y - label.center().y).abs() < 2.0
                && r.left() > label.right()
        })
        .map(|(_, r)| r.center())
        .expect("the Key popover's Value reads Mixed");
    let button = |pos, pressed| press(pos, pressed, Default::default());
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    };
    let values = |f: &F| -> Vec<Value> {
        f.app.session.doc.get(f.card).unwrap().tracks()[0]
            .keys
            .iter()
            .map(|k| k.value)
            .collect()
    };
    let focus = |f: &mut F| {
        for _ in 0..40 {
            pass(&f.ctx, &mut f.app, vec![]);
        }
        pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(field)]);
        pass(&f.ctx, &mut f.app, vec![button(field, true)]);
        pass(&f.ctx, &mut f.app, vec![button(field, false)]);
        pass(&f.ctx, &mut f.app, vec![]);
    };
    // A bare focus and `Enter` is no edit.
    focus(&mut f);
    pass(&f.ctx, &mut f.app, vec![key(egui::Key::Enter)]);
    for _ in 0..2 {
        pass(&f.ctx, &mut f.app, vec![]);
    }
    assert_eq!(
        values(&f),
        [Value::Number(0.0), Value::Number(40.0)],
        "untyped: unchanged"
    );
    focus(&mut f);
    pass(&f.ctx, &mut f.app, vec![egui::Event::Text("0".into())]);
    pass(&f.ctx, &mut f.app, vec![key(egui::Key::Enter)]);
    for _ in 0..2 {
        pass(&f.ctx, &mut f.app, vec![]);
    }
    assert_eq!(
        values(&f),
        [Value::Number(0.0), Value::Number(0.0)],
        "both keys"
    );
}

/// One whole app frame, as `repeat::tests::pass`, with `mods` held.
fn held_pass(f: &mut F, events: Vec<egui::Event>, mods: egui::Modifiers) -> egui::FullOutput {
    let mut frame = eframe::Frame::_new_kittest();
    let input = crate::input::with_modifiers(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1320.0, 820.0),
            )),
            events,
            ..Default::default()
        },
        mods,
    );
    f.ctx
        .run_ui(input, |ui| eframe::App::ui(&mut f.app, ui, &mut frame))
}

fn press(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    }
}

/// The card's x and y tracks, each keyed at 0 and 500 ms.
fn key_x_and_y(f: &mut F) {
    let mut ids = IdSource::new(0x7A);
    let mut track = |property| {
        Keyed::new(
            ids.mint_item(),
            Track {
                property,
                keys: [(0, 0.0), (500, 40.0)]
                    .map(|(ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    })
                    .to_vec(),
                by_parent: false,
            },
        )
    };
    let tracks = vec![track(Property::X), track(Property::Y)];
    f.app.session.commit(Transaction(vec![Operation::SetTracks {
        id: f.card,
        tracks,
    }]));
}

/// The lanes' places, after a few settled frames with the card opened: the x
/// of a key at 0 and at 500 ms, and the centre y of the card's row and its x row.
struct Lanes {
    at0: f32,
    at500: f32,
    layer: f32,
    x_row: f32,
}

fn lanes(f: &mut F) -> Lanes {
    f.app.set_motion_mode(true);
    f.app.session.motion.open.push(f.card);
    let mut out = held_pass(f, vec![], egui::Modifiers::NONE);
    for _ in 0..3 {
        out = held_pass(f, vec![], egui::Modifiers::NONE);
    }
    let t = texts(&out);
    let tick = |label: &str| {
        t.iter()
            .find(|(s, _)| s == label)
            .map(|(_, r)| (r.left() - 3.0, r.bottom()))
            .unwrap_or_else(|| panic!("the ruler's {label}"))
    };
    let ((at0, ruler), (at500, _)) = (tick("0.00 s"), tick("0.50 s"));
    let row = |name: &str| {
        t.iter()
            .find(|(s, r)| s == name && r.top() > ruler)
            .map(|(_, r)| r.center().y)
            .unwrap_or_else(|| panic!("the {name} row"))
    };
    Lanes {
        at0,
        at500,
        layer: row("Card"),
        x_row: row("x"),
    }
}

fn key_times(f: &F) -> Vec<Vec<u32>> {
    f.app
        .session
        .doc
        .get(f.card)
        .unwrap()
        .tracks()
        .iter()
        .map(|t| t.keys.iter().map(|k| k.ms).collect())
        .collect()
}

/// A drag pressed beside a key's diamond, rather than on it, takes the key:
/// the press point decides, not where the pointer is once it counts as a drag.
/// flip: `timeline_body` taking the drag's start from the pointer rather than
/// `press_origin` → fails at "the key moved".
#[test]
fn a_drag_pressed_beside_a_key_moves_it() {
    let mut f = fixture();
    let l = lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let mut at = egui::pos2(l.at500 + 6.0, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    for _ in 0..15 {
        at.x += 4.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let keys = key_times(&f);
    // 60 points on, about 80 ms at this lane's scale; a scrub would leave it.
    assert!(keys[0][1] >= 550, "the key moved: {keys:?}");
}

/// `Escape` mid-drag of a key calls the drag off: the key stays and no step is
/// made.
/// flip: `timeline_body` not holding the key drag in `held_scrub` → fails at
/// "the key stays".
#[test]
fn escape_mid_key_drag_calls_it_off() {
    let mut f = fixture();
    let l = lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let depth = f.app.session.history.undo_depth();
    let mut at = egui::pos2(l.at500 + 6.0, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    for _ in 0..15 {
        at.x += 4.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: none,
    };
    held_pass(&mut f, vec![escape], none);
    held_pass(&mut f, vec![], none);
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let keys = key_times(&f);
    assert_eq!(keys[0][1], 500, "the key stays: {keys:?}");
    assert_eq!(f.app.session.history.undo_depth(), depth, "no step");
}

/// A right-click mid-drag of a key calls the drag off as `Escape` does, and a
/// `Shift` box called off by `Escape` picks nothing on release.
///
/// flip: `called_off` not removing the box → fails at "the box picks nothing".
#[test]
fn a_right_click_or_escape_calls_off_a_key_drag_or_box() {
    let mut f = fixture();
    let l = lanes(&mut f);
    let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
    let depth = f.app.session.history.undo_depth();
    let mut at = egui::pos2(l.at500 + 6.0, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    for _ in 0..15 {
        at.x += 4.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    let right = egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: none,
    };
    held_pass(&mut f, vec![right], none);
    held_pass(&mut f, vec![], none);
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let keys = key_times(&f);
    assert_eq!(keys[0][1], 500, "the key stays: {keys:?}");
    assert_eq!(f.app.session.history.undo_depth(), depth, "no step");

    let mut f = fixture();
    let l = lanes(&mut f);
    let from = egui::pos2(l.at500 + 30.0, l.x_row + 6.0);
    let mut to = from;
    held_pass(&mut f, vec![egui::Event::PointerMoved(from)], shift);
    held_pass(&mut f, vec![press(from, true, shift)], shift);
    for _ in 0..12 {
        to.x -= 4.0;
        to.y -= 1.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(to)], shift);
    }
    assert!(to.x < l.at500, "fixture: the box spans the key");
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: shift,
    };
    held_pass(&mut f, vec![escape], shift);
    held_pass(&mut f, vec![], shift);
    held_pass(&mut f, vec![press(to, false, shift)], shift);
    held_pass(&mut f, vec![], none);
    assert!(
        f.app.session.motion.selected.is_empty(),
        "the release picks nothing"
    );
    // A plain scrub after it: a box left over would end it picking the key.
    let mut scrub = to;
    held_pass(&mut f, vec![press(scrub, true, none)], none);
    held_pass(&mut f, vec![egui::Event::PointerMoved(scrub)], none);
    for _ in 0..6 {
        scrub.x -= 4.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(scrub)], none);
    }
    held_pass(&mut f, vec![press(scrub, false, none)], none);
    held_pass(&mut f, vec![], none);
    assert!(
        f.app.session.motion.selected.is_empty(),
        "the box picks nothing: {:?}",
        f.app.session.motion.selected
    );
}

/// A group of keys dragged stops where its first would pass 0 or its last the
/// length, so the drag's ghosts and its release agree; a key past the end may
/// move left only.
///
/// flip: `group_delta` clamping each key alone → fails at "keeps its spacing".
#[test]
fn a_key_drag_stops_as_a_group() {
    let f = fixture();
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    let keys = |ms: &[u32]| -> Vec<super::KeyRef> {
        ms.iter()
            .map(|&ms| super::KeyRef {
                node: f.card,
                track,
                ms,
            })
            .collect()
    };
    assert_eq!(
        super::group_delta(&keys(&[100, 500]), -600, 1000),
        -100,
        "keeps its spacing"
    );
    assert_eq!(super::group_delta(&keys(&[200, 800]), 900, 1000), 200);
    assert_eq!(super::group_delta(&keys(&[500, 3000]), 100, 1000), 0);
    assert_eq!(super::group_delta(&keys(&[500, 3000]), -2600, 1000), -500);
}

/// A key past the length is drawn at the lane's end, on its track row and its
/// layer's row, and dragged from there it lands where the pointer points.
///
/// flip: the drag counting from the end instead of the key's stored time →
/// fails at "lands at 500".
#[test]
fn a_key_past_the_length_drags_from_its_own_time() {
    let mut f = fixture();
    let mut track = f.app.session.doc.get(f.card).unwrap().tracks()[0].clone();
    track.value.keys[1].ms = 3000;
    let id = track.id;
    assert!(f.app.session.commit(Transaction(vec![Operation::SetTracks {
        id: f.card,
        tracks: vec![track],
    }])));
    let len = mastik_core::keying::timeline_of(&f.app.session.doc, f.screen).length_ms;
    assert!(len < 3000, "fixture: the key is past the length");
    let l = lanes(&mut f);
    // With nothing selected the inspector is short and leaves the lane's end
    // open to the pointer.
    f.app.session.selection.clear();
    for _ in 0..4 {
        held_pass(&mut f, vec![], egui::Modifiers::NONE);
    }
    let px_per_ms = (l.at500 - l.at0) / 500.0;
    let end = l.at0 + px_per_ms * len as f32;
    let none = egui::Modifiers::NONE;
    let on_layer = egui::pos2(end, l.layer);
    assert_eq!(
        f.ctx.layer_id_at(on_layer).map(|l| l.order),
        Some(egui::Order::Background),
        "fixture: the lane's end is open"
    );
    held_pass(&mut f, vec![egui::Event::PointerMoved(on_layer)], none);
    held_pass(&mut f, vec![press(on_layer, true, none)], none);
    held_pass(&mut f, vec![press(on_layer, false, none)], none);
    held_pass(&mut f, vec![], none);
    assert!(
        f.app.session.motion.selected.iter().any(|k| k.ms == 3000),
        "the layer row's diamond sits at the end"
    );
    f.app.session.motion.selected.clear();
    let mut at = egui::pos2(end, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    let steps = 20;
    let dx = (l.at500 - end) / steps as f32;
    for _ in 0..steps {
        at.x += dx;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let n = f.app.session.doc.get(f.card).unwrap();
    let t = n.tracks().iter().find(|t| t.id == id).unwrap();
    let last = t.keys.last().unwrap().ms;
    assert!(last.abs_diff(500) <= 20, "lands at 500: {last}");
}

/// `Shift+F6` with no key picked clears only the scope's keys at the playhead:
/// not a selected layer's on another screen, nor an instance root's main side.
///
/// flip: `motion_clear_keys` dropping the `on_scope` filter → fails at "the
/// other screen's layer keeps its key"; dropping the side filter → fails at
/// "the main's side untouched".
#[test]
fn shift_f6_clears_only_the_scopes_own_keys() {
    let mut f = fixture();
    let page = f.app.session.doc.pages()[0].id;
    let (other, far, dot) = (
        f.app.session.ids.mint(),
        f.app.session.ids.mint(),
        f.app.session.ids.mint(),
    );
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].clone();
    let x = |ids: &mut IdSource, by_parent| {
        let mut t = track.clone();
        t.id = ids.mint_item();
        t.value.by_parent = by_parent;
        t
    };
    let far_x = x(&mut f.app.session.ids, false);
    let main_x = x(&mut f.app.session.ids, false);
    let frame = |id, parent, at: f64, name: &str| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((at, 0.0))),
        name: Some(name.into()),
    };
    assert!(f.app.session.commit(Transaction(vec![
        frame(other, page, 600.0, "Other"),
        frame(far, other, 0.0, "Far"),
        Operation::SetTracks {
            id: far,
            tracks: vec![far_x],
        },
        frame(dot, page, 1200.0, "Dot"),
        Operation::SetComponent {
            id: dot,
            component: true,
        },
        Operation::SetTracks {
            id: dot,
            tracks: vec![main_x],
        },
    ])));
    let (tx, inst) = mastik_core::build::place_instance(
        &f.app.session.doc,
        &mut f.app.session.ids,
        dot,
        f.screen,
        None,
    )
    .unwrap();
    assert!(f.app.session.commit(tx));
    let side = mastik_core::keying::by_parent_in(&f.app.session.doc, inst, f.screen);
    assert!(
        side,
        "fixture: the screen keys an instance root on its own side"
    );
    let screen_x = x(&mut f.app.session.ids, true);
    let mut both = f.app.session.doc.get(inst).unwrap().tracks().to_vec();
    both.push(screen_x);
    assert!(f.app.session.commit(Transaction(vec![Operation::SetTracks {
        id: inst,
        tracks: both,
    }])));
    f.app.session.selection.set(vec![f.card, far, inst]);
    f.app.set_motion_mode(true);
    assert_eq!(f.app.session.motion.scope, Some(f.screen), "fixture");
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.motion.selected.clear();
    f.app.motion_clear_keys();
    let at_500 = |f: &F, id: NodeId, by_parent: bool| {
        f.app.session.doc.get(id).unwrap().tracks().iter().any(|t| {
            t.by_parent == by_parent && t.property == Property::X && t.key_at(500).is_some()
        })
    };
    assert!(!at_500(&f, f.card, false), "the scope's layer is cleared");
    assert!(
        !at_500(&f, inst, true),
        "the instance's screen side is cleared"
    );
    assert!(
        at_500(&f, far, false),
        "the other screen's layer keeps its key"
    );
    assert!(at_500(&f, inst, false), "the main's side untouched");
}

/// The Key popover's *Value* refuses a value that would leave the layer off
/// its design: a scale key at the design time set off 100%.
///
/// flip: `key_value_tx` without its `breaks_design` check → fails at "refused".
#[test]
fn a_key_value_off_the_design_is_refused() {
    let mut f = fixture();
    let mut ids = IdSource::new(0x7B);
    let scale = Keyed::new(
        ids.mint_item(),
        Track {
            property: Property::ScaleX,
            keys: [(0, 1.0), (500, 1.5)]
                .map(|(ms, v)| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::default(),
                })
                .to_vec(),
            by_parent: false,
        },
    );
    let id = scale.id;
    assert!(f.app.session.commit(Transaction(vec![Operation::SetTracks {
        id: f.card,
        tracks: vec![scale],
    }])));
    let design_ms = mastik_core::keying::timeline_of(&f.app.session.doc, f.screen).design_ms;
    assert_eq!(design_ms, 0, "fixture");
    let key = super::KeyRef {
        node: f.card,
        track: id,
        ms: 0,
    };
    let got = f.app.key_value_tx(&[key], Value::Number(0.5), design_ms);
    assert!(
        got.as_ref()
            .is_err_and(|e| e.starts_with("That key cannot take this value")),
        "refused: {got:?}"
    );
    let mid = super::KeyRef { ms: 500, ..key };
    assert!(
        f.app
            .key_value_tx(&[mid], Value::Number(2.0), design_ms)
            .is_ok()
    );
}

/// A Shift+click that picks a second key puts the Key popover away.
/// flip: `LaneAct::Pick` opening the popover under Shift → fails at "no popover
/// for two keys".
#[test]
fn shift_picking_a_second_key_closes_the_popover() {
    let mut f = fixture();
    let l = lanes(&mut f);
    let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
    let a = egui::pos2(l.at500, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(a)], none);
    held_pass(&mut f, vec![press(a, true, none)], none);
    held_pass(&mut f, vec![press(a, false, none)], none);
    held_pass(&mut f, vec![], none);
    assert!(
        f.app.session.motion.popover.is_some(),
        "fixture: a click opens it"
    );
    let b = egui::pos2(l.at0, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(b)], shift);
    held_pass(&mut f, vec![press(b, true, shift)], shift);
    held_pass(&mut f, vec![press(b, false, shift)], shift);
    held_pass(&mut f, vec![], none);
    assert_eq!(f.app.session.motion.selected.len(), 2, "both picked");
    assert!(
        f.app.session.motion.popover.is_none(),
        "no popover for two keys"
    );
}

/// A layer row's diamond picks every key its tracks have at that time, opens no
/// popover, and a drag on it moves them all.
/// flip: the layer row's summary not pushing a `KeyHit` → fails at "the layer's
/// diamond picks x's and y's key".
#[test]
fn a_layer_rows_key_picks_and_moves_every_track_at_its_time() {
    let mut f = fixture();
    key_x_and_y(&mut f);
    let l = lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let k = egui::pos2(l.at500, l.layer);
    held_pass(&mut f, vec![egui::Event::PointerMoved(k)], none);
    held_pass(&mut f, vec![press(k, true, none)], none);
    held_pass(&mut f, vec![press(k, false, none)], none);
    held_pass(&mut f, vec![], none);
    let picked = &f.app.session.motion.selected;
    assert_eq!(picked.len(), 2, "the layer's diamond picks x's and y's key");
    assert!(
        picked.iter().all(|k| k.ms == 500),
        "at its time: {picked:?}"
    );
    assert!(
        f.app.session.motion.popover.is_none(),
        "and opens no popover"
    );
    let mut at = k;
    held_pass(&mut f, vec![press(at, true, none)], none);
    for _ in 0..15 {
        at.x += 4.0;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    let keys = key_times(&f);
    assert!(
        keys.iter().all(|t| t[0] == 0 && t[1] >= 550),
        "both tracks' keys moved together: {keys:?}"
    );
}

/// A drag under the command key boxes keys, a layer row's diamond taking its
/// tracks' keys; under Shift the box adds to what is picked.
/// flip: `timeline_body` starting a box only under Shift → fails at "a command
/// drag boxes the keys".
#[test]
fn a_command_drag_boxes_keys_and_shift_adds() {
    let mut f = fixture();
    key_x_and_y(&mut f);
    let l = lanes(&mut f);
    let (none, cmd, shift) = (
        egui::Modifiers::NONE,
        egui::Modifiers::COMMAND,
        egui::Modifiers::SHIFT,
    );
    let drag = |f: &mut F, from: egui::Pos2, to: egui::Pos2, m| {
        held_pass(f, vec![egui::Event::PointerMoved(from)], m);
        held_pass(f, vec![press(from, true, m)], m);
        let mid = from + (to - from) / 2.0;
        held_pass(f, vec![egui::Event::PointerMoved(mid)], m);
        held_pass(f, vec![egui::Event::PointerMoved(to)], m);
        held_pass(f, vec![press(to, false, m)], m);
        held_pass(f, vec![], none);
    };
    // Over the 500 ms column on the layer row only.
    let from = egui::pos2(l.at500 - 20.0, l.layer - 8.0);
    let to = egui::pos2(l.at500 + 20.0, l.layer + 8.0);
    drag(&mut f, from, to, cmd);
    assert_eq!(
        f.app.session.motion.selected.len(),
        2,
        "a command drag boxes the keys"
    );
    assert_eq!(f.app.session.motion.playhead, 0.0, "and does not scrub");
    // The 0 ms key on the x row, added.
    let from = egui::pos2(l.at0 + 12.0, l.x_row - 8.0);
    let to = egui::pos2(l.at0 - 12.0, l.x_row + 8.0);
    drag(&mut f, from, to, shift);
    let picked = &f.app.session.motion.selected;
    assert_eq!(picked.len(), 3, "Shift adds the box: {picked:?}");
}

/// A tap of `Space` plays and a second stops; a held `Space` with a press
/// (a pan) does neither.
/// flip: `space_tapped` ignoring a press during the hold → fails at "a pan does
/// not play".
#[test]
fn a_space_tap_plays_and_a_pan_does_not() {
    let mut f = fixture();
    // Play runs on the wall clock: repeating forever, a slow frame cannot end
    // it between the two taps.
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTimeline {
                id: f.screen,
                timeline: Some(mastik_core::motion::Timeline {
                    repeat: mastik_core::motion::Repeat::Forever,
                    ..Default::default()
                }),
            }]))
    );
    lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let space = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    held_pass(&mut f, vec![space(true)], none);
    held_pass(&mut f, vec![space(false)], none);
    assert!(f.app.session.motion.playing.is_some(), "a tap plays");
    held_pass(&mut f, vec![space(true)], none);
    held_pass(&mut f, vec![space(false)], none);
    assert!(f.app.session.motion.playing.is_none(), "a second tap stops");
    let c = egui::pos2(300.0, 200.0);
    held_pass(&mut f, vec![egui::Event::PointerMoved(c)], none);
    held_pass(&mut f, vec![space(true)], none);
    held_pass(&mut f, vec![press(c, true, none)], none);
    held_pass(&mut f, vec![press(c, false, none)], none);
    held_pass(&mut f, vec![space(false)], none);
    assert!(
        f.app.session.motion.playing.is_none(),
        "a pan does not play"
    );
}

/// With the pointer in the timeline where no card covers it, the inspector's
/// cards stop at the panel's top; outside the panel they reach down over it
/// again; and a pointer coming down the cards into the panel keeps them whole.
/// flip: `timeline_front` never setting the flag → fails at "the timeline comes
/// in front".
#[test]
fn the_timeline_comes_in_front_of_the_cards_under_the_pointer() {
    let mut f = fixture();
    lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let cards = |f: &F| {
        f.ctx
            .memory(|m| m.area_rect(egui::Id::unique("inspector")))
            .expect("the inspector drawn")
    };
    let panel = f.app.timeline_rect.expect("the timeline drawn");
    let at = |f: &mut F, p| {
        for _ in 0..3 {
            held_pass(f, vec![egui::Event::PointerMoved(p)], none);
        }
    };
    // Over the canvas: the cards in front, and reaching under the timeline.
    at(&mut f, egui::pos2(300.0, 200.0));
    let whole = cards(&f);
    assert!(
        whole.bottom() > panel.top() + 20.0,
        "fixture: the cards reach over the timeline: {whole:?} against {panel:?}"
    );
    // Down the cards into the part of them over the panel: still in front.
    at(&mut f, egui::pos2(whole.center().x, panel.top() - 10.0));
    at(&mut f, egui::pos2(whole.center().x, panel.top() + 10.0));
    assert!(
        !f.app.timeline_front,
        "a pointer down the cards keeps them in front"
    );
    // Into the lanes: the timeline in front.
    at(&mut f, egui::pos2(500.0, panel.center().y));
    assert!(f.app.timeline_front, "the timeline comes in front");
    let short = cards(&f);
    assert!(
        short.bottom() <= panel.top() + 0.5,
        "the cards stop at the timeline: {short:?}"
    );
    // Out over the canvas: the cards again.
    at(&mut f, egui::pos2(300.0, 200.0));
    assert!(cards(&f).bottom() > panel.top() + 20.0, "back in front");
}

/// The label of the last undo step.
fn last_step(f: &F) -> Option<String> {
    f.app
        .session
        .history
        .done()
        .last()
        .map(|s| s.note.label.clone())
}

/// A press of `key` under `mods` through a whole frame, then a quiet frame.
fn tap(f: &mut F, key: egui::Key, mods: egui::Modifiers) {
    let ev = egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: mods,
    };
    held_pass(f, vec![ev], mods);
    held_pass(f, vec![], egui::Modifiers::NONE);
}

/// Motion mode's keys through whole frames. With a key picked in the focused
/// panel the arrows nudge it a frame (`Shift`: ten) and leave the layer, `[`
/// and `]` jump the playhead between keys, `Home`/`End` take it to the ends,
/// `,`/`.` step a frame and `Delete` clears the picked key; with none picked,
/// `F6` keys the selection's tracks at the playhead and `Shift+F6` clears them.
///
/// flip: `motion_keys` returning before the picked keys' arrows → fails at "→
/// nudges the key a frame".
#[test]
fn motion_modes_keys_drive_the_playhead_and_the_keys() {
    use egui::Key;
    let mut f = fixture();
    let l = lanes(&mut f);
    let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
    let a = egui::pos2(l.at500, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(a)], none);
    held_pass(&mut f, vec![press(a, true, none)], none);
    held_pass(&mut f, vec![press(a, false, none)], none);
    held_pass(&mut f, vec![], none);
    assert!(
        f.app.session.motion.focused && f.app.session.motion.selected.len() == 1,
        "fixture: a key picked in the focused panel"
    );
    let design = f.app.session.doc.get(f.card).unwrap().transform();
    tap(&mut f, Key::ArrowRight, none);
    assert_eq!(
        key_times(&f),
        vec![vec![0, 517]],
        "→ nudges the key a frame"
    );
    assert_eq!(
        f.app.session.doc.get(f.card).unwrap().transform(),
        design,
        "and leaves the layer"
    );
    tap(&mut f, Key::ArrowRight, shift);
    assert_eq!(key_times(&f), vec![vec![0, 684]], "⇧→ ten frames");
    tap(&mut f, Key::ArrowLeft, none);
    assert_eq!(key_times(&f), vec![vec![0, 667]]);
    assert_eq!(last_step(&f).as_deref(), Some("Move key"));

    let playhead = |f: &F| f.app.session.motion.playhead;
    tap(&mut f, Key::Home, none);
    assert_eq!(playhead(&f), 0.0, "Home: the start");
    tap(&mut f, Key::CloseBracket, none);
    assert_eq!(playhead(&f), 667.0, "]: the next key");
    assert!(f.app.retouch.is_none(), "not the retouch brush's");
    tap(&mut f, Key::OpenBracket, none);
    assert_eq!(playhead(&f), 0.0, "[: the previous key");
    tap(&mut f, Key::End, none);
    assert_eq!(playhead(&f), 1000.0, "End: the end");
    tap(&mut f, Key::Home, none);
    tap(&mut f, Key::Period, none);
    assert_eq!(playhead(&f), 17.0, ".: a frame on");
    tap(&mut f, Key::Comma, none);
    assert_eq!(playhead(&f), 0.0, ",: a frame back");

    tap(&mut f, Key::Delete, none);
    assert_eq!(key_times(&f), vec![vec![0]], "Delete clears the picked key");
    assert!(f.app.session.doc.get(f.card).is_some(), "and not the layer");
    assert!(f.app.session.motion.selected.is_empty());

    f.app.motion_seek(250.0);
    tap(&mut f, Key::F6, none);
    assert_eq!(key_times(&f), vec![vec![0, 250]], "F6 keys the selection");
    assert_eq!(last_step(&f).as_deref(), Some("Key Card x"));
    tap(&mut f, Key::F6, shift);
    assert_eq!(key_times(&f), vec![vec![0]], "⇧F6 clears its keys there");
    assert_eq!(last_step(&f).as_deref(), Some("Clear keys"));
}

/// The 500-ms key dragged onto the design time, through the commit door: it
/// takes the design key's place, the design is re-derived from it, and the step
/// is the panel's *Move key*.
///
/// flip: `rewrite` no longer skipping a layer whose tracks the transaction
/// writes → fails at "one key, at the design time".
#[test]
fn a_key_dragged_onto_the_design_time_re_derives_the_design() {
    let mut f = fixture();
    let l = lanes(&mut f);
    let none = egui::Modifiers::NONE;
    let mut at = egui::pos2(l.at500, l.x_row);
    held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    held_pass(&mut f, vec![press(at, true, none)], none);
    // Past the start: the drag stops at 0.
    let step = (l.at500 - l.at0 + 20.0) / 15.0;
    for _ in 0..15 {
        at.x -= step;
        held_pass(&mut f, vec![egui::Event::PointerMoved(at)], none);
    }
    held_pass(&mut f, vec![press(at, false, none)], none);
    held_pass(&mut f, vec![], none);
    assert_eq!(key_times(&f), vec![vec![0]], "one key, at the design time");
    let n = f.app.session.doc.get(f.card).unwrap();
    assert_eq!(n.tracks()[0].keys[0].value.number(), Some(0.0));
    assert!(
        (n.transform().translation().x - 60.0).abs() < 1e-6,
        "the design is the key's: {:?}",
        n.transform()
    );
    assert_eq!(last_step(&f).as_deref(), Some("Move key"));
}

/// The Key popover's *Time* typed 0 over the 500-ms key: `Escape` calls the
/// typing off; `Enter` lands it through the commit door, the key taking the
/// design key's place, the design re-derived from it, the step *Move key*.
///
/// flip: `hold_scrub` holding the number only while dragged, or `rewrite` no
/// longer skipping a layer whose tracks the transaction writes → fails at "one
/// key, at the design time"; `scrub_held` ignoring `Escape` → fails at "Escape
/// lands nothing".
#[test]
fn a_keys_time_typed_to_the_design_time_re_derives_the_design() {
    use crate::cards::repeat::tests::pass;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    f.app.session.motion.selected = vec![crate::motion::KeyRef {
        node: f.card,
        track,
        ms: 500,
    }];
    f.app.session.motion.open.push(f.card);
    pass(&f.ctx, &mut f.app, vec![]);
    f.app.session.motion.popover = Some((f.card, track));
    let mut out = pass(&f.ctx, &mut f.app, vec![]);
    for _ in 0..3 {
        out = pass(&f.ctx, &mut f.app, vec![]);
    }
    let t = texts(&out);
    let label = t
        .iter()
        .find(|(s, _)| s == "Time")
        .map(|(_, r)| *r)
        .expect("the Key popover's Time");
    let field = t
        .iter()
        .find(|(s, r)| s == "500" && (r.center().y - label.center().y).abs() < 2.0)
        .map(|(_, r)| r.center())
        .expect("its 500");
    let click = |pressed| egui::Event::PointerButton {
        pos: field,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let type_0 = |f: &mut F| {
        pass(&f.ctx, &mut f.app, vec![egui::Event::PointerMoved(field)]);
        pass(&f.ctx, &mut f.app, vec![click(true)]);
        pass(&f.ctx, &mut f.app, vec![click(false)]);
        pass(&f.ctx, &mut f.app, vec![]);
        assert!(f.ctx.memory(|m| m.focused()).is_some(), "fixture: focused");
        pass(&f.ctx, &mut f.app, vec![egui::Event::Text("0".into())]);
        // A pass between the typing and its end, as a person's would be.
        pass(&f.ctx, &mut f.app, vec![]);
    };
    // `Escape` calls the typing off.
    type_0(&mut f);
    pass(&f.ctx, &mut f.app, vec![key(egui::Key::Escape)]);
    pass(&f.ctx, &mut f.app, vec![]);
    assert_eq!(key_times(&f), vec![vec![0, 500]], "Escape lands nothing");
    if f.app.session.motion.popover.is_none() {
        f.app.session.motion.popover = Some((f.card, track));
        pass(&f.ctx, &mut f.app, vec![]);
        pass(&f.ctx, &mut f.app, vec![]);
    }
    type_0(&mut f);
    pass(&f.ctx, &mut f.app, vec![key(egui::Key::Enter)]);
    pass(&f.ctx, &mut f.app, vec![]);
    assert_eq!(key_times(&f), vec![vec![0]], "one key, at the design time");
    let n = f.app.session.doc.get(f.card).unwrap();
    assert!(
        (n.transform().translation().x - 60.0).abs() < 1e-6,
        "the design is the key's: {:?}",
        n.transform()
    );
    assert_eq!(last_step(&f).as_deref(), Some("Move key"));
}

/// A field's key removed at the design time from an eased opacity track,
/// through the commit door: the key is gone, the design takes what the keys
/// left give there, and the step is *Clear keys*.
///
/// flip: `rewrite` no longer skipping a layer whose tracks the transaction
/// writes → fails at "the key at the design time is gone".
#[test]
fn a_design_time_key_removed_from_an_eased_track_re_derives_the_design() {
    use mastik_core::prototype::Easing;
    let mut f = fixture();
    let mut ids = IdSource::new(0x7B);
    let key = |ms, v, ease| Key {
        ms,
        value: Value::Number(v),
        ease: Ease::Curve(ease),
    };
    let fade = Keyed::new(
        ids.mint_item(),
        Track {
            property: Property::Opacity,
            keys: vec![
                key(0, 1.0, Easing::EaseIn),
                key(250, 0.5, Easing::EaseIn),
                key(500, 0.0, Easing::EaseIn),
            ],
            by_parent: false,
        },
    );
    assert!(f.app.session.commit(Transaction(vec![
        Operation::SetTracks {
            id: f.card,
            tracks: vec![fade],
        },
        Operation::SetOpacity {
            id: f.card,
            opacity: 0.5,
        },
        Operation::SetTimeline {
            id: f.screen,
            timeline: Some(mastik_core::motion::Timeline {
                design_ms: 250,
                ..Default::default()
            }),
        },
    ])));
    f.app.set_motion_mode(true);
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    f.app.motion_toggle_key(f.card, Property::Opacity);
    let doc = &f.app.session.doc;
    assert_eq!(
        key_times(&f),
        vec![vec![0, 500]],
        "the key at the design time is gone"
    );
    let shown = super::value_at(doc, f.screen, f.card, Property::Opacity, 250.0)
        .and_then(|v| v.number())
        .unwrap();
    let opacity = f64::from(doc.get(f.card).unwrap().opacity());
    assert!(
        (shown - 0.5).abs() > 0.01,
        "fixture: the eased keys left give another value: {shown}"
    );
    assert!(
        (opacity - shown).abs() < 1e-6,
        "the design is what the keys give there: {opacity} against {shown}"
    );
    assert_eq!(last_step(&f).as_deref(), Some("Clear keys"));
}

/// Under a scroll range longer than the stored length a frame is under 1 ms,
/// and the arrows still move a picked key by one.
/// flip: `motion_nudge_keys` without its at-least-one-ms floor → fails at
/// "the key moved".
#[test]
fn a_nudge_under_a_long_scroll_range_moves_the_key() {
    use mastik_core::motion::{Drive, Timeline};
    let mut f = fixture();
    let t = Timeline {
        length_ms: 1000,
        drive: Drive::Scroll {
            frame: None,
            from: 0.0,
            to: 2400.0,
        },
        ..mastik_core::keying::timeline_of(&f.app.session.doc, f.screen)
    };
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::SetTimeline {
                id: f.screen,
                timeline: Some(t),
            }]))
    );
    f.app.set_motion_mode(true);
    assert!(
        f.app
            .motion_timeline()
            .and_then(|t| super::panel::grid_ms(&t))
            .is_some_and(|g| g < 0.5),
        "fixture: a frame under half a ms"
    );
    let track = f.app.session.doc.get(f.card).unwrap().tracks()[0].id;
    f.app.session.motion.selected = vec![crate::motion::KeyRef {
        node: f.card,
        track,
        ms: 500,
    }];
    f.app.motion_nudge_keys(1);
    let keys: Vec<u32> = f.app.session.doc.get(f.card).unwrap().tracks()[0]
        .keys
        .iter()
        .map(|k| k.ms)
        .collect();
    assert_eq!(keys, vec![0, 501], "the key moved");
}

/// A picture dropped on a posed layer lands where the layer is drawn, not
/// where it is stored.
///
/// flip: `image_drop_target` reading the committed box → fails at "drawn".
#[test]
fn a_drop_targets_a_posed_layer_where_it_is_drawn() {
    use mastik_core::kurbo::Point;
    let mut f = fixture();
    let fill = mastik_core::Fill {
        brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::WHITE).into(),
        visible: true,
    };
    f.app
        .session
        .try_commit(Transaction(vec![Operation::SetFills {
            id: f.card,
            fills: mastik_core::item::keyed_by_position([fill]),
        }]))
        .expect("a fill to replace");
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    assert!((drawn_x(&f) - 60.0).abs() < 1e-6, "the fixture is posed");
    assert_eq!(
        f.app
            .image_drop_target(Some(Point::new(140.0, 55.0)))
            .map(|(id, _)| id),
        Some(f.card),
        "drawn"
    );
    assert_eq!(
        f.app.image_drop_target(Some(Point::new(40.0, 55.0))),
        None,
        "not where it is stored"
    );
}

/// A table file dropped on a posed layer meets it where it is drawn: the hits
/// the chart and list drop targets read.
///
/// flip: `drop_hits` as the committed `query::hit_test` → fails at "drawn".
#[test]
fn a_table_drop_meets_a_posed_layer_where_it_is_drawn() {
    use mastik_core::kurbo::Point;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    assert!((drawn_x(&f) - 60.0).abs() < 1e-6, "the fixture is posed");
    assert!(
        f.app.drop_hits(Point::new(140.0, 55.0)).contains(&f.card),
        "drawn"
    );
    assert!(
        !f.app.drop_hits(Point::new(40.0, 55.0)).contains(&f.card),
        "not where it is stored"
    );
}

/// A marquee takes a posed layer where the playhead draws it, as a click
/// does, and a lasso round the drawn layer takes it too.
///
/// flip: `apply_marquee` reading the committed bounds → fails at "selected
/// where drawn".
#[test]
fn a_marquee_selects_a_posed_layer_where_it_is_drawn() {
    use crate::gesture::MarqueeMode;
    use mastik_core::kurbo::Point;
    let mut f = fixture();
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    assert!((drawn_x(&f) - 60.0).abs() < 1e-6, "the fixture is posed");
    let base = crate::session::Selection::default();
    let band = |f: &mut F, a: (f64, f64), b: (f64, f64)| {
        f.app.session.selection.clear();
        f.app
            .apply_marquee(a.into(), b.into(), MarqueeMode::Replace, &base, None);
        f.app.session.selection.contains(f.card)
    };
    assert!(
        band(&mut f, (125.0, 40.0), (165.0, 60.0)),
        "selected where drawn"
    );
    assert!(
        !band(&mut f, (0.0, 40.0), (50.0, 60.0)),
        "not where it is stored"
    );
    let ring: Vec<Point> = [(125.0, 40.0), (175.0, 40.0), (175.0, 70.0), (125.0, 70.0)]
        .map(Point::from)
        .to_vec();
    f.app.session.selection.clear();
    f.app.apply_marquee(
        Point::new(125.0, 40.0),
        Point::new(175.0, 70.0),
        MarqueeMode::Replace,
        &base,
        Some(&ring),
    );
    assert!(
        f.app.session.selection.contains(f.card),
        "lassoed where drawn"
    );
}

/// The Align card's visual-centre mark stands where the playhead draws its
/// layer, and follows the playhead as it moves.
///
/// flip: `visual_centre_marks` leaving the committed centre where it is →
/// fails at "where drawn"; its cache keyed without the playhead → fails there
/// too, the committed mark kept.
#[test]
fn a_visual_centre_mark_stands_where_the_layer_is_drawn() {
    let mut f = fixture();
    f.app.align_visual = true;
    f.app.session.selection.set_one(f.card);
    let committed = f.app.visual_centre_marks();
    assert_eq!(committed.len(), 1, "fixture: one mark");
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    let marks = f.app.visual_centre_marks();
    assert!(
        (marks[0].x - committed[0].x - 40.0).abs() < 1e-6,
        "where drawn: {marks:?} from {committed:?}"
    );
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    let marks = f.app.visual_centre_marks();
    assert!(
        (marks[0].x - committed[0].x - 20.0).abs() < 1e-6,
        "follows the playhead: {marks:?}"
    );
}

/// The move snap's visual centres stand where the playhead draws the layer,
/// as the overlay's marks do, and follow the playhead.
///
/// flip: `visual_snap_centres` without its `unposing` carry → fails at "where
/// drawn"; its cache keyed without the pose → fails at "follows the playhead".
#[test]
fn a_visual_snap_centre_stands_where_the_layer_is_drawn() {
    let mut f = fixture();
    f.app.align_visual = true;
    f.app.session.selection.set_one(f.card);
    let committed = f.app.visual_snap_centres();
    assert_eq!(committed.len(), 1, "fixture: one centre");
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    let centres = f.app.visual_snap_centres();
    assert!(
        (centres[0].x - committed[0].x - 40.0).abs() < 1e-6,
        "where drawn: {centres:?} from {committed:?}"
    );
    f.app.motion_seek(250.0);
    f.app.session.refresh_playhead();
    f.app.session.clear_preview();
    let centres = f.app.visual_snap_centres();
    assert!(
        (centres[0].x - committed[0].x - 20.0).abs() < 1e-6,
        "follows the playhead: {centres:?}"
    );
}

/// The Loop button names an *n times* timeline's count rather than calling it
/// once. flip: `loop_tip` without its `Times` arm → fails at "three passes".
#[test]
fn the_loop_tip_names_a_repeat_count() {
    use super::panel::loop_tip;
    use mastik_core::motion::Repeat;
    assert_eq!(
        loop_tip(Repeat::Times(3)),
        "Plays 3 times — click to play forever",
        "three passes"
    );
    assert_eq!(loop_tip(Repeat::Once), "Plays once — click to play forever");
    assert_eq!(
        loop_tip(Repeat::Forever),
        "Plays forever — click to play once"
    );
}
