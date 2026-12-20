//! The prototype model on a layer (`prototype`): its reactions through the
//! commit door, undo, the save format and a copy.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::prototype::{Action, Reaction, ReactionError, Transition, Trigger};
use mastik_core::{
    Document, History, IdSource, Keyed, NodeId, NodeKind, OpError, Operation, Transaction,
    document::remap_subtree, io,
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

/// A page holding two frames, `a` and `b`.
fn two_frames() -> (Document, IdSource, NodeId, NodeId) {
    let mut ids = IdSource::new(0x9A);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (a, b) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(a, page, 0, "A"),
        frame(b, page, 1, "B"),
    ]))
    .expect("seed");
    (doc, ids, a, b)
}

fn on(ids: &mut IdSource, trigger: Trigger, actions: Vec<Action>) -> Keyed<Reaction> {
    Keyed::new(
        ids.mint_item(),
        Reaction {
            trigger,
            actions: actions
                .into_iter()
                .map(|a| Keyed::new(ids.mint_item(), a))
                .collect(),
        },
    )
}

fn navigate(to: NodeId) -> Action {
    Action::Navigate {
        to,
        transition: Transition::default(),
        keep_scroll: false,
    }
}

fn set(id: NodeId, reactions: Vec<Keyed<Reaction>>) -> Transaction {
    Transaction(vec![Operation::SetReactions { id, reactions }])
}

fn round_trip(doc: &Document) -> Document {
    io::load(&io::save(doc).expect("saves")).expect("loads")
}

/// A layer's reactions save and load as they were.
///
/// flip: `NodeDto::from_node` writing no reactions → fails at "loaded as saved".
#[test]
fn a_layers_reactions_round_trip_through_the_file() {
    let (mut doc, mut ids, a, b) = two_frames();
    let reactions = vec![
        on(&mut ids, Trigger::Click, vec![navigate(b)]),
        on(
            &mut ids,
            Trigger::Key {
                key: "Enter".into(),
                shift: true,
            },
            vec![Action::Back],
        ),
    ];
    doc.apply(&set(a, reactions.clone())).expect("taken");
    assert_eq!(doc.get(a).unwrap().reactions(), reactions, "applied");
    let loaded = round_trip(&doc);
    assert_eq!(
        loaded.get(a).unwrap().reactions(),
        reactions,
        "loaded as saved"
    );
}

/// A file whose *Key* trigger names a key the player never sends opens, that
/// reaction dropped and the others kept.
/// flip: `into_node` keeping every reaction → fails at "loads".
#[test]
fn a_file_with_a_dead_key_opens_without_that_reaction() {
    let (mut doc, mut ids, a, b) = two_frames();
    let click = on(&mut ids, Trigger::Click, vec![navigate(b)]);
    let key = on(
        &mut ids,
        Trigger::Key {
            key: "Escape".into(),
            shift: false,
        },
        vec![Action::Back],
    );
    doc.apply(&set(a, vec![click.clone(), key])).expect("taken");
    let text = String::from_utf8(io::save(&doc).unwrap()).unwrap();
    let edited = text.replace("\"Escape\"", "\"Esc\"");
    assert_ne!(edited, text, "the fixture: the key is in the file");
    let loaded = io::load(edited.as_bytes()).expect("loads");
    assert_eq!(loaded.get(a).unwrap().reactions(), vec![click]);
}

/// Undoing a `SetReactions` puts back the list it replaced.
///
/// flip: `op_set_reactions` answering the new list as its inverse → fails at
/// "undo restores".
#[test]
fn undoing_set_reactions_restores_the_old_list() {
    let (mut doc, mut ids, a, b) = two_frames();
    let first = vec![on(&mut ids, Trigger::Click, vec![navigate(b)])];
    let second = vec![on(&mut ids, Trigger::HoverEnter, vec![Action::Back])];
    let mut history = History::new();
    history.commit(&mut doc, set(a, first.clone())).unwrap();
    history.commit(&mut doc, set(a, second.clone())).unwrap();
    assert_eq!(doc.get(a).unwrap().reactions(), second, "the second list");
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.get(a).unwrap().reactions(), first, "undo restores");
}

/// A script under a trigger no person fires is refused at the door, and the
/// layer keeps what it had.
///
/// flip: `op_set_reactions` without its `prototype::check` → fails at "refused".
#[test]
fn a_script_under_a_timer_is_refused_by_the_door() {
    let (mut doc, mut ids, a, _) = two_frames();
    let script = ids.mint_script();
    let timed = vec![on(
        &mut ids,
        Trigger::After { ms: 500 },
        vec![Action::RunScript { script }],
    )];
    let refused = doc.apply(&set(a, timed));
    assert!(
        matches!(
            refused,
            Err(OpError::BadReaction(ReactionError::ScriptUnasked(
                Trigger::After { ms: 500 }
            )))
        ),
        "refused: {refused:?}"
    );
    assert!(doc.get(a).unwrap().reactions().is_empty(), "unchanged");
}

/// Each rule the door holds a layer's reactions and play settings to refuses
/// its case, nested under a branch where it can be.
///
/// flip: `check_list` not recursing into a branch → fails at "a script in a
/// branch"; one id set per list instead of per layer → fails at "an id
/// repeated in a branch"; one per reaction → fails at "an id two reactions
/// share"; `LayerPlay::is_usable` not checking point ids → fails
/// at "a repeated snap point".
#[test]
fn the_door_refuses_each_unusable_reaction_and_play() {
    use mastik_core::prototype::{
        Branch, DragPoint, Easing, Follow, LayerPlay, OverlaySettings, Timing,
    };
    let (mut doc, mut ids, a, b) = two_frames();
    let refused =
        |doc: &mut Document, reactions: Vec<Keyed<Reaction>>| match doc.apply(&set(a, reactions)) {
            Err(OpError::BadReaction(why)) => Some(why),
            _ => None,
        };
    let branch = |actions: Vec<Keyed<Action>>| Action::Conditional {
        branches: vec![Branch {
            when: mastik_core::prototype::expr::Expr("true".into()),
            actions,
        }],
        otherwise: Vec::new(),
    };
    // Every action that carries a transition, timed by `timing`.
    let timed_all = |timing: Timing| {
        let t = || Transition {
            timing,
            ..Transition::default()
        };
        [
            Action::Navigate {
                to: b,
                transition: t(),
                keep_scroll: false,
            },
            Action::OpenOverlay {
                overlay: b,
                settings: OverlaySettings::default(),
                transition: t(),
            },
            Action::CloseOverlay { transition: t() },
            Action::SwapOverlay {
                overlay: b,
                settings: OverlaySettings::default(),
                transition: t(),
            },
            Action::ScrollTo {
                layer: b,
                transition: t(),
            },
            Action::ChangeState {
                instance: a,
                to: b,
                transition: t(),
            },
        ]
    };

    let script = Keyed::new(
        ids.mint_item(),
        Action::RunScript {
            script: ids.mint_script(),
        },
    );
    let nested = on(
        &mut ids,
        Trigger::After { ms: 10 },
        vec![branch(vec![script])],
    );
    assert!(
        matches!(
            refused(&mut doc, vec![nested]),
            Some(ReactionError::ScriptUnasked(_))
        ),
        "a script in a branch"
    );
    for (timing, what) in [
        (
            Timing::Ease {
                curve: Easing::Cubic([1.5, 0.0, 0.5, 1.0]),
                ms: 200,
            },
            "a cubic's x past 1",
        ),
        (
            Timing::Spring {
                mass: 0.0,
                stiffness: 100.0,
                damping: 10.0,
            },
            "a massless spring",
        ),
    ] {
        for action in timed_all(timing) {
            let kind = format!("{action:?}");
            let r = on(&mut ids, Trigger::Click, vec![action]);
            assert_eq!(
                refused(&mut doc, vec![r]),
                Some(ReactionError::BadTiming),
                "{what} on {kind}"
            );
        }
    }
    let overlay = Action::OpenOverlay {
        overlay: b,
        settings: OverlaySettings {
            backdrop: Some(mastik_core::peniko::Color::new([f32::NAN, 0.0, 0.0, 1.0])),
            ..OverlaySettings::default()
        },
        transition: Transition::default(),
    };
    let r = on(&mut ids, Trigger::Click, vec![overlay]);
    assert_eq!(refused(&mut doc, vec![r]), Some(ReactionError::BadOverlay));
    let r = on(
        &mut ids,
        Trigger::ScrollPast {
            frame: a,
            at: f64::INFINITY,
            going: Default::default(),
        },
        vec![Action::Back],
    );
    assert_eq!(
        refused(&mut doc, vec![r]),
        Some(ReactionError::BadScrollPoint)
    );
    // A key named as the web names it is one the player never sends.
    let key = |k: &str| Trigger::Key {
        key: k.into(),
        shift: false,
    };
    let r = on(&mut ids, key("ArrowLeft"), vec![Action::Back]);
    assert_eq!(
        refused(&mut doc, vec![r]),
        Some(ReactionError::UnknownKey("ArrowLeft".into()))
    );
    let r = on(&mut ids, key("left"), vec![Action::Back]);
    assert_eq!(
        refused(&mut doc, vec![r]),
        None,
        "the player's name, any case"
    );
    doc.apply(&Transaction(vec![Operation::SetReactions {
        id: a,
        reactions: Vec::new(),
    }]))
    .unwrap();
    let mut r = on(&mut ids, Trigger::Click, vec![Action::Back]);
    let again = Keyed::new(r.value.actions[0].id, Action::Back);
    r.value
        .actions
        .push(Keyed::new(ids.mint_item(), branch(vec![again])));
    assert!(
        matches!(
            refused(&mut doc, vec![r]),
            Some(ReactionError::DuplicateAction(_))
        ),
        "an id repeated in a branch"
    );
    let first = on(&mut ids, Trigger::Click, vec![Action::Back]);
    let mut second = on(&mut ids, Trigger::HoverEnter, vec![Action::Back]);
    second.value.actions[0].id = first.value.actions[0].id;
    assert!(
        matches!(
            refused(&mut doc, vec![first, second]),
            Some(ReactionError::DuplicateAction(_))
        ),
        "an id two reactions share"
    );
    assert!(
        doc.get(a).unwrap().reactions().is_empty(),
        "each refused whole"
    );

    let point = Keyed::new(
        ids.mint_item(),
        DragPoint {
            name: "End".into(),
            x: 40.0,
            y: 0.0,
        },
    );
    let play = |points, settle| LayerPlay {
        follow: Some(Follow {
            points,
            settle,
            ..Follow::default()
        }),
        ..LayerPlay::default()
    };
    let ok = Follow::default().settle;
    for (play, what) in [
        (
            play(vec![point.clone(), point.clone()], ok),
            "a repeated snap point",
        ),
        (
            play(
                vec![point],
                Timing::Spring {
                    mass: 1.0,
                    stiffness: -1.0,
                    damping: 1.0,
                },
            ),
            "an unusable settle",
        ),
    ] {
        let tx = Transaction(vec![Operation::SetPlay { id: a, play }]);
        assert!(matches!(doc.apply(&tx), Err(OpError::BadPlay)), "{what}");
    }
}

/// A target naming no layer in the document is saved and loaded as it is.
///
/// flip: the loader refusing a reaction whose target is missing → fails at
/// "loads".
#[test]
fn a_dangling_target_survives_the_file() {
    let (mut doc, mut ids, a, _) = two_frames();
    let gone = ids.mint();
    assert!(doc.get(gone).is_none(), "the target is no layer");
    let reactions = vec![on(&mut ids, Trigger::Click, vec![navigate(gone)])];
    doc.apply(&set(a, reactions.clone())).expect("taken");
    let loaded = round_trip(&doc);
    assert_eq!(loaded.get(a).unwrap().reactions(), reactions, "kept");
}

/// A copied layer's target inside the copied set names the copy; one outside it
/// keeps its id.
///
/// flip: `remap_subtree` cloning `reactions` unmapped → fails at the last
/// assertion, "follows the copy".
#[test]
fn a_copy_remaps_targets_inside_the_template_only() {
    let (mut doc, mut ids, a, b) = two_frames();
    let (button, panel) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(button, a, 0, "Button"),
        frame(panel, a, 1, "Panel"),
    ]))
    .expect("seed");
    let reactions = vec![on(
        &mut ids,
        Trigger::Click,
        vec![
            Action::ScrollTo {
                layer: panel,
                transition: Transition::INSTANT,
            },
            navigate(b),
        ],
    )];
    doc.apply(&set(button, reactions)).expect("taken");

    let template = doc.capture_subtree(a).expect("captured");
    let (copies, _) = remap_subtree(&template, &mut ids).expect("remapped");
    let new_panel = copies.iter().find(|n| n.name() == "Panel").unwrap().id();
    let new_button = copies.iter().find(|n| n.name() == "Button").unwrap();
    assert_ne!(new_panel, panel, "the panel was copied");
    let targets: Vec<NodeId> = new_button.reactions()[0]
        .actions
        .iter()
        .flat_map(|k| k.value.layer_targets())
        .collect();
    assert_eq!(
        targets,
        [new_panel, b],
        "follows the copy; outside it, kept"
    );
}

/// A copied scroll effect naming a frame copied with it follows the copy,
/// through the file in the id's wire form; a frame outside keeps its id.
///
/// flip: `remap_subtree` cloning `play` unmapped → fails at "follows the copy".
#[test]
fn a_copied_scroll_effect_follows_the_copied_frame() {
    use mastik_core::prototype::{LayerPlay, ScrollEffect};
    let (mut doc, mut ids, a, b) = two_frames();
    let (hero, list) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(hero, a, 0, "Hero"),
        frame(list, a, 1, "List"),
    ]))
    .expect("seed");
    let follows = |frame| LayerPlay {
        scroll_effect: Some(ScrollEffect {
            frame: Some(frame),
            from: 0.0,
            to: 100.0,
            props: Vec::new(),
        }),
        ..LayerPlay::default()
    };
    doc.apply(&Transaction(vec![
        Operation::SetPlay {
            id: hero,
            play: follows(list),
        },
        Operation::SetPlay {
            id: list,
            play: follows(b),
        },
    ]))
    .expect("taken");
    let loaded = round_trip(&doc);
    assert_eq!(
        loaded.get(hero).unwrap().play().layer_target(),
        Some(list),
        "loaded as saved"
    );

    let template = doc.capture_subtree(a).expect("captured");
    let (copies, _) = remap_subtree(&template, &mut ids).expect("remapped");
    let copy = |name: &str| copies.iter().find(|n| n.name() == name).unwrap();
    let new_list = copy("List").id();
    assert_ne!(new_list, list, "the list was copied");
    assert_eq!(
        copy("Hero").play().layer_target(),
        Some(new_list),
        "follows the copy"
    );
    assert_eq!(copy("List").play().layer_target(), Some(b), "outside, kept");
}

/// A target and a flow's start are saved in the id's wire form, as every other id.
///
/// flip: `Action::Navigate`'s `to` without `serde(with = "wire")` → fails at
/// "wire form".
#[test]
fn targets_are_saved_as_wire_ids() {
    let (_, _, _, b) = two_frames();
    let json = serde_json::to_string(&navigate(b)).unwrap();
    assert!(
        json.contains(&format!("\"{}\"", b.to_wire())),
        "wire form: {json}"
    );
    assert!(json.starts_with("{\"Navigate\""), "tagged by kind: {json}");
}

/// Duplicating two frames together, a link from one to the other names the
/// other's copy.
///
/// flip: `insert_subtrees_as` without its cross-template pass → fails at "the
/// copy of B".
#[test]
fn duplicating_two_frames_links_the_copies_to_each_other() {
    let (mut doc, mut ids, a, b) = two_frames();
    doc.apply(&set(
        a,
        vec![on(&mut ids, Trigger::Click, vec![navigate(b)])],
    ))
    .expect("taken");
    let (tx, created) =
        mastik_core::build::duplicate(&doc, &mut ids, &[a, b], mastik_core::kurbo::Vec2::ZERO);
    doc.apply(&tx).expect("duplicated");
    let [a2, b2] = created[..] else {
        panic!("two copies: {created:?}")
    };
    let (a2, b2) = if doc.get(a2).unwrap().name().starts_with('A') {
        (a2, b2)
    } else {
        (b2, a2)
    };
    let targets = doc.get(a2).unwrap().reactions()[0].actions[0].layer_targets();
    assert_eq!(targets, [b2], "the copy of B");
    assert_eq!(
        doc.get(a).unwrap().reactions()[0].actions[0].layer_targets(),
        [b],
        "the original keeps B"
    );
}

/// A fresh instance holds its main's reactions as they are, so none is an
/// override, and a target inside the main reads as the instance's own layer.
///
/// flip: `Node::make_copy_of` not restoring the source's reactions → fails at
/// "the main's own list".
#[test]
fn an_instance_holds_its_mains_targets_and_reads_its_own_layers() {
    let (mut doc, mut ids, a, _) = two_frames();
    let page = doc.pages()[0].id;
    let (button, panel) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(button, a, 0, "Button"),
        frame(panel, a, 1, "Panel"),
        Operation::SetComponent {
            id: a,
            component: true,
        },
    ]))
    .expect("a main");
    let reactions = vec![on(
        &mut ids,
        Trigger::Click,
        vec![Action::ScrollTo {
            layer: panel,
            transition: Transition::INSTANT,
        }],
    )];
    doc.apply(&set(button, reactions.clone())).expect("taken");
    let (tx, instance) =
        mastik_core::build::place_instance(&doc, &mut ids, a, page, None).expect("placed");
    doc.apply(&tx).expect("instance");
    let copy = |name: &str| {
        mastik_core::build::subtree_nodes(&doc, &[instance])
            .into_iter()
            .find(|id| doc.get(*id).unwrap().name() == name)
            .unwrap()
    };
    let (copy_button, copy_panel) = (copy("Button"), copy("Panel"));
    assert_eq!(
        doc.get(copy_button).unwrap().reactions(),
        reactions,
        "the main's own list"
    );
    assert_eq!(
        mastik_core::prototype::resolve_target(&doc, copy_button, panel),
        copy_panel,
        "read as the instance's panel"
    );
    assert_eq!(
        mastik_core::prototype::resolve_target(&doc, button, panel),
        panel,
        "the main reads its own"
    );
}

/// A detached instance's reactions name its own layers, which they read as
/// while linked, not the main's, which a target in the main's form would read
/// as once the link is cut.
///
/// flip: `propagate::owed` without the `rehomed_cuts` pass → fails at "its own
/// panel".
#[test]
fn a_detached_instance_keeps_its_targets_on_its_own_layers() {
    let (mut doc, mut ids, a, _) = two_frames();
    let page = doc.pages()[0].id;
    let (button, panel) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(button, a, 0, "Button"),
        frame(panel, a, 1, "Panel"),
        Operation::SetComponent {
            id: a,
            component: true,
        },
    ]))
    .expect("a main");
    let reactions = vec![on(
        &mut ids,
        Trigger::Click,
        vec![Action::ScrollTo {
            layer: panel,
            transition: Transition::INSTANT,
        }],
    )];
    doc.apply(&set(button, reactions)).expect("taken");
    let (tx, instance) =
        mastik_core::build::place_instance(&doc, &mut ids, a, page, None).expect("placed");
    doc.apply(&tx).expect("instance");
    let copy = |doc: &Document, name: &str| {
        mastik_core::build::subtree_nodes(doc, &[instance])
            .into_iter()
            .find(|id| doc.get(*id).unwrap().name() == name)
            .unwrap()
    };
    let (copy_button, copy_panel) = (copy(&doc, "Button"), copy(&doc, "Panel"));
    let res = mastik_core::Resolved::rebuild(&doc);
    let mut tx = mastik_core::component::detach(&doc, &res, instance).expect("detaches");
    mastik_core::propagate::owed(&doc, &mut tx, &mut ids);
    doc.apply(&tx).expect("detached");
    assert_eq!(doc.get(copy_button).unwrap().link(), None, "fixture: cut");
    let scrolls_to = match &doc.get(copy_button).unwrap().reactions()[0].actions[0].value {
        Action::ScrollTo { layer, .. } => *layer,
        other => panic!("not a scroll: {other:?}"),
    };
    assert_eq!(scrolls_to, copy_panel, "its own panel");
}

/// A detached instance's nested copy, which the detach re-links past the main
/// rather than cuts, keeps its targets on the detached copy's own layers: the
/// first tab of a detached tab bar scrolls to its own second tab, not the
/// main's.
///
/// flip: `rehomed_cuts` re-homing cut layers alone → fails at "its own tab".
#[test]
fn a_detached_instances_nested_copy_keeps_its_targets() {
    let (mut doc, mut ids, a, b) = two_frames();
    let page = doc.pages()[0].id;
    doc.apply(&Transaction(vec![Operation::SetComponent {
        id: b,
        component: true,
    }]))
    .expect("Tab");
    let mut tab = |doc: &mut Document, name: &str| {
        let (tx, made) =
            mastik_core::build::place_instance(doc, &mut ids, b, a, None).expect("placed");
        doc.apply(&tx).expect("nested");
        doc.apply(&Transaction(vec![Operation::SetName {
            id: made,
            name: name.into(),
        }]))
        .expect("named");
        made
    };
    let tab1 = tab(&mut doc, "Tab1");
    let tab2 = tab(&mut doc, "Tab2");
    doc.apply(&Transaction(vec![Operation::SetComponent {
        id: a,
        component: true,
    }]))
    .expect("Card");
    let reactions = vec![on(
        &mut ids,
        Trigger::Click,
        vec![Action::ScrollTo {
            layer: tab2,
            transition: Transition::INSTANT,
        }],
    )];
    doc.apply(&set(tab1, reactions)).expect("taken");
    let (tx, instance) =
        mastik_core::build::place_instance(&doc, &mut ids, a, page, None).expect("placed");
    doc.apply(&tx).expect("instance");
    let copy = |doc: &Document, name: &str| {
        mastik_core::build::subtree_nodes(doc, &[instance])
            .into_iter()
            .find(|id| doc.get(*id).unwrap().name() == name)
            .unwrap()
    };
    let (copy_tab1, copy_tab2) = (copy(&doc, "Tab1"), copy(&doc, "Tab2"));
    let res = mastik_core::Resolved::rebuild(&doc);
    let mut tx = mastik_core::component::detach(&doc, &res, instance).expect("detaches");
    mastik_core::propagate::owed(&doc, &mut tx, &mut ids);
    doc.apply(&tx).expect("detached");
    assert_eq!(
        doc.get(copy_tab1).unwrap().link(),
        Some(b),
        "fixture: re-linked to Tab"
    );
    let scrolls_to = match &doc.get(copy_tab1).unwrap().reactions()[0].actions[0].value {
        Action::ScrollTo { layer, .. } => *layer,
        other => panic!("not a scroll: {other:?}"),
    };
    assert_eq!(scrolls_to, copy_tab2, "its own tab");
}

/// Copying a frame holding a main and an instance of it leaves the instance
/// copy holding the main's reactions as they are, not pointed at the main's
/// copy, so they are no override and read as its own layers.
///
/// flip: `mains_inside_to_instances` not restoring a linked layer's reactions
/// → fails at "the main's own list".
#[test]
fn a_copied_instance_beside_its_main_keeps_the_mains_targets() {
    let (mut doc, mut ids, a, _) = two_frames();
    let page = doc.pages()[0].id;
    let (main, button, panel) = (ids.mint(), ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(main, a, 0, "Accordion"),
        frame(button, main, 0, "Button"),
        frame(panel, main, 1, "Panel"),
        Operation::SetComponent {
            id: main,
            component: true,
        },
    ]))
    .expect("a main");
    let reactions = vec![on(
        &mut ids,
        Trigger::Click,
        vec![Action::ScrollTo {
            layer: panel,
            transition: Transition::INSTANT,
        }],
    )];
    doc.apply(&set(button, reactions.clone())).expect("taken");
    let (tx, instance) =
        mastik_core::build::place_instance(&doc, &mut ids, main, a, None).expect("placed");
    doc.apply(&tx).expect("instance");
    doc.apply(&Transaction(vec![Operation::SetName {
        id: instance,
        name: "Placed".into(),
    }]))
    .expect("named");

    let (tx, made) = mastik_core::build::insert_subtrees(
        &doc,
        &mut ids,
        &[mastik_core::Placement {
            nodes: doc.capture_subtree(a).unwrap(),
            parent: page,
            index: None,
        }],
        mastik_core::kurbo::Vec2::ZERO,
    );
    doc.apply(&tx).expect("copied");
    let under = |root: NodeId, name: &str| {
        mastik_core::build::subtree_nodes(&doc, &[root])
            .into_iter()
            .find(|id| doc.get(*id).unwrap().name() == name)
            .unwrap()
    };
    let placed = under(made[0], "Placed");
    let (copy_button, copy_panel) = (under(placed, "Button"), under(placed, "Panel"));
    assert_eq!(
        doc.get(copy_button).unwrap().reactions(),
        reactions,
        "the main's own list"
    );
    assert_eq!(
        mastik_core::prototype::resolve_target(&doc, copy_button, panel),
        copy_panel,
        "read as the instance's panel"
    );
}

/// A fresh instance holds its main's scroll effect as it is, naming the main's
/// frame, so it is no override; read, it is the instance's own frame.
///
/// flip: `Node::make_copy_of` not restoring the source's `play` → fails at
/// "the main's own frame".
#[test]
fn an_instances_scroll_effect_names_its_mains_frame() {
    use mastik_core::prototype::{LayerPlay, ScrollEffect};
    let (mut doc, mut ids, a, _) = two_frames();
    let page = doc.pages()[0].id;
    let (hero, list) = (ids.mint(), ids.mint());
    doc.apply(&Transaction(vec![
        frame(hero, a, 0, "Hero"),
        frame(list, a, 1, "List"),
        Operation::SetComponent {
            id: a,
            component: true,
        },
        Operation::SetPlay {
            id: hero,
            play: LayerPlay {
                scroll_effect: Some(ScrollEffect {
                    frame: Some(list),
                    from: 0.0,
                    to: 100.0,
                    props: Vec::new(),
                }),
                ..LayerPlay::default()
            },
        },
    ]))
    .expect("a main");
    let (tx, instance) =
        mastik_core::build::place_instance(&doc, &mut ids, a, page, None).expect("placed");
    doc.apply(&tx).expect("instance");
    let copy = |name: &str| {
        mastik_core::build::subtree_nodes(&doc, &[instance])
            .into_iter()
            .find(|id| doc.get(*id).unwrap().name() == name)
            .unwrap()
    };
    let (copy_hero, copy_list) = (copy("Hero"), copy("List"));
    assert_eq!(
        doc.get(copy_hero).unwrap().play().layer_target(),
        Some(list),
        "the main's own frame"
    );
    assert_eq!(
        mastik_core::prototype::resolve_target(&doc, copy_hero, list),
        copy_list,
        "read as the instance's list"
    );
}

/// A transaction refused after a `SetPlayExport` leaves the export settings as
/// they were.
///
/// flip: `InPlace`'s tables without `play_export` → fails at "rolled back" (or
/// the debug rollback check panics first).
#[test]
fn a_refused_transaction_rolls_back_the_export_settings() {
    let (mut doc, mut ids, a, _) = two_frames();
    let script = ids.mint_script();
    let settings = mastik_core::prototype::PlayExport {
        player_bar: false,
        ..Default::default()
    };
    let refused = doc.apply(&Transaction(vec![
        Operation::SetPlayExport { settings },
        set(
            a,
            vec![on(
                &mut ids,
                Trigger::FrameOpens,
                vec![Action::RunScript { script }],
            )],
        )
        .0
        .remove(0),
    ]));
    assert!(refused.is_err(), "the second op is refused");
    assert!(doc.play_export().player_bar, "rolled back");
}

/// A duplicated page's flows start on the page's own copies.
///
/// flip: `page::duplicate` without remapping `start` → fails at "starts on the
/// copy".
#[test]
fn a_duplicated_pages_flow_starts_on_its_copy() {
    let (mut doc, mut ids, a, _) = two_frames();
    let page = doc.pages()[0].id;
    let flow = mastik_core::prototype::Flow {
        name: "Checkout".into(),
        start: a,
        modes: Vec::new(),
        values: Vec::new(),
    };
    doc.apply(&Transaction(vec![Operation::SetFlows {
        id: page,
        flows: vec![Keyed::new(ids.mint_item(), flow)],
    }]))
    .expect("flows");
    let (tx, copy) = mastik_core::page::duplicate(&doc, &mut ids, page).expect("a page");
    doc.apply(&tx).expect("duplicated");
    let start = doc.page(copy).unwrap().flows[0].start;
    assert_ne!(start, a, "starts on the copy");
    assert_eq!(
        doc.get(start).unwrap().parent(),
        Some(copy),
        "on the new page"
    );
}

/// The size a page's screen plays at: a device's size under every scaling,
/// turned when turned; the room under *Responsive* with no device; else as
/// drawn. A device the list has retired is still sized.
///
/// flip: `PagePlay::play_size` not swapping a turned device's sides → fails at
/// "the phone on its side"; giving a device's size under *Responsive* only →
/// fails at "the device's size under Fit".
#[test]
fn a_page_plays_at_its_device_turned_or_its_room() {
    use mastik_core::prototype::{PagePlay, Scaling};
    let room = Size::new(1000.4, 700.0);
    let phone = PagePlay {
        device: Some("iPhone 16".into()),
        ..PagePlay::default()
    };
    assert!(phone.can_turn());
    assert_eq!(
        phone.play_size(Scaling::Fit, false, room),
        Some(Size::new(393.0, 852.0)),
        "the device's size under Fit"
    );
    assert_eq!(
        phone.play_size(Scaling::ActualSize, false, room),
        Some(Size::new(393.0, 852.0)),
        "and under Actual size"
    );
    assert_eq!(
        phone.play_size(Scaling::Fit, true, room),
        Some(Size::new(852.0, 393.0)),
        "the phone on its side"
    );
    assert_eq!(
        phone.play_size(Scaling::Responsive, false, room),
        Some(Size::new(393.0, 852.0)),
        "the phone's size"
    );
    let bare = PagePlay::default();
    assert!(!bare.can_turn());
    assert_eq!(
        bare.play_size(Scaling::Responsive, true, room),
        Some(Size::new(1000.0, 700.0)),
        "the room, in whole units; nothing to turn"
    );
    assert_eq!(bare.play_size(Scaling::FillWidth, false, room), None);
    let unknown = PagePlay {
        device: Some("Phone from the future".into()),
        ..PagePlay::default()
    };
    assert!(!unknown.can_turn(), "a device no preset names");
}

/// `device_size` finds the phones and tablets the *Device* dropdown offers and
/// the retired ones, and no other preset.
///
/// flip: `device_size` searching the retired devices alone → fails at "an
/// offered phone"; dropping its device-group filter → fails at "not a device".
#[test]
fn a_device_is_sized_from_the_offered_list_and_the_retired() {
    use mastik_core::presets::device_size;
    assert_eq!(
        device_size("iPhone 18 Pro"),
        Some(Size::new(402.0, 874.0)),
        "an offered phone"
    );
    assert_eq!(
        device_size("iPad mini"),
        Some(Size::new(744.0, 1133.0)),
        "an offered tablet"
    );
    assert_eq!(device_size("iPhone 16"), Some(Size::new(393.0, 852.0)));
    assert_eq!(device_size("Desktop"), None, "not a device");
}
