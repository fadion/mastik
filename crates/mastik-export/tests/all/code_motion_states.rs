//! Code export of a component's timelines: each variant's in the component's
//! own stylesheet, played on the clock its use sets, under the class or the
//! state selector that shows the variant; the switches between variants as CSS
//! transitions; and what plain HTML leaves out.

use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::motion::{Direction, Ease, Key, Property, Repeat, Timeline, Track, Value};
use mastik_core::peniko::Color;
use mastik_core::prototype::{
    Action, Easing, Reaction, Timing, Transition, TransitionKind, Trigger,
};
use mastik_core::variant::{self, Interaction, VariantProp, VariantSet};
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    item::keyed_by_position,
};
use mastik_export::code::{CodeExport, Target};

fn frame(w: f64, h: f64) -> NodeKind {
    NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

fn create(id: NodeId, parent: NodeId, kind: NodeKind, at: (f64, f64), name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    }
}

fn paint(id: NodeId, rgb: (u8, u8, u8)) -> Operation {
    Operation::SetFills {
        id,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(Color::from_rgba8(rgb.0, rgb.1, rgb.2, 255)).into(),
            visible: true,
        }]),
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

fn file(out: &CodeExport, path: &str) -> String {
    let bytes = out.file(path).unwrap_or_else(|| {
        let paths: Vec<&str> = out.files.iter().map(|f| f.path.as_str()).collect();
        panic!("no {path} among {paths:?}")
    });
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// A *Like button* set, *State* (Default, Hover, Liked), each variant a 40 px
/// frame holding a *Heart*. Hover is tied to `:hover`, darkens the heart and
/// bobs it on a 700 ms timeline, forever, alternating; Liked is a plain value,
/// paints the frame pink and grows the heart on a 600 ms timeline. An instance
/// of Default sits on the *Screen*, and a click on the screen changes its state
/// to Liked with a 200 ms dissolve.
struct Fixture {
    doc: Document,
    res: Resolved,
    screen: NodeId,
    inst: NodeId,
    rest: NodeId,
    liked: NodeId,
    ids: IdSource,
}

impl Fixture {
    /// Applies `ops`, with what they owe the instances, and resolves again.
    fn apply(&mut self, ops: Vec<Operation>) {
        let mut tx = Transaction(ops);
        mastik_core::propagate::owed(&self.doc, &mut tx, &mut self.ids);
        self.doc.apply(&tx).unwrap();
        self.res = Resolved::rebuild(&self.doc);
    }
}

fn fixture() -> Fixture {
    let mut ids = IdSource::new(0x61);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let [set, rest, heart, screen] = [(); 4].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        create(screen, root, frame(200.0, 200.0), (700.0, 0.0), "Screen"),
        create(set, root, frame(600.0, 600.0), (0.0, 0.0), "Like button"),
        create(rest, set, frame(40.0, 40.0), (10.0, 10.0), "Default"),
        create(heart, rest, frame(20.0, 20.0), (10.0, 10.0), "Heart"),
        paint(rest, (240, 240, 240)),
        paint(heart, (220, 30, 60)),
        Operation::SetComponent {
            id: rest,
            component: true,
        },
        Operation::SetVariantSet {
            id: set,
            set: Some(VariantSet {
                props: vec![VariantProp::new(
                    "State",
                    vec!["Default".into(), "Hover".into(), "Liked".into()],
                )],
            }),
        },
        Operation::SetVariant {
            id: rest,
            values: vec!["Default".into()],
        },
    ]))
    .expect("a set of one variant");
    let mut variants = Vec::new();
    for value in ["Hover", "Liked"] {
        let res = Resolved::rebuild(&doc);
        let (tx, v) = variant::add_variant(&doc, &res, &mut ids, set, Some(rest)).unwrap();
        doc.apply(&tx).unwrap();
        doc.apply(&variant::set_values(&doc, v, vec![value.into()]).unwrap())
            .unwrap();
        variants.push(v);
    }
    let [hover, liked] = [variants[0], variants[1]];
    let heart_of = |doc: &Document, v: NodeId| doc.get(v).unwrap().children()[0];
    let (hover_heart, liked_heart) = (heart_of(&doc, hover), heart_of(&doc, liked));
    doc.apply(&Transaction(vec![
        paint(hover_heart, (160, 0, 30)),
        Operation::SetTimeline {
            id: hover,
            timeline: Some(Timeline {
                length_ms: 700,
                repeat: Repeat::Forever,
                direction: Direction::Alternate,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: hover_heart,
            tracks: keyed_by_position([track(Property::Y, &[(0, 0.0), (700, -4.0)])]),
        },
        paint(liked, (255, 220, 230)),
        Operation::SetTimeline {
            id: liked,
            timeline: Some(Timeline {
                length_ms: 600,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: liked_heart,
            tracks: keyed_by_position([track(Property::ScaleX, &[(0, 1.0), (600, 1.3)])]),
        },
    ]))
    .unwrap();
    let tie = variant::tie_state(&doc, set, 0, 1, Some(Interaction::Hover));
    doc.apply(&tie.unwrap()).unwrap();
    let (tx, inst) =
        mastik_core::build::place_instance(&doc, &mut ids, rest, screen, None).unwrap();
    doc.apply(&tx).unwrap();
    doc.apply(&Transaction(vec![Operation::SetReactions {
        id: screen,
        reactions: keyed_by_position([Reaction {
            trigger: Trigger::Click,
            actions: keyed_by_position([Action::ChangeState {
                instance: inst,
                to: liked,
                transition: Transition {
                    kind: TransitionKind::Dissolve,
                    timing: Timing::Ease {
                        curve: Easing::EaseOut,
                        ms: 200,
                    },
                    ..Transition::default()
                },
            }]),
        }]),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    Fixture {
        doc,
        res,
        screen,
        inst,
        rest,
        liked,
        ids,
    }
}

/// The fixture is what it says: Hover is tied to `:hover`, Liked is not, and
/// the instance on the screen shows Default.
#[test]
fn the_fixture_ties_hover_only() {
    let f = fixture();
    let set = variant::set_of(&f.doc, f.liked).unwrap();
    let vs = f.doc.get(set).unwrap().set().unwrap();
    assert_eq!(vs.props[0].state_of("Hover"), Some(Interaction::Hover));
    assert_eq!(vs.props[0].state_of("Liked"), None);
    assert!(f.doc.get(f.inst).unwrap().link().is_some());
}

/// The rule for `selector` in `css`, from its brace to the next closing one.
fn rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let at = css
        .find(&format!("{selector} {{"))
        .unwrap_or_else(|| panic!("no rule {selector}: {css}"));
    let end = css[at..].find('}').unwrap();
    &css[at..at + end]
}

/// A component's file holds its own timelines: a plain variant's plays under
/// the class its root wears for that variant, on the clock the use sets, whose
/// settings that follow the timeline are `initial` so each variant falls back
/// to its own.
///
/// flip: `Walk::animate` asking `instance_clock` for an inlined instance's
/// clock (`uses` false) → fails at "follows each variant's timeline".
#[test]
fn a_variants_timeline_plays_under_its_class() {
    let f = fixture();
    let out = Target::React.export(&f.doc, &f.res, &[f.screen]);
    let css = file(&out, "components/LikeButton.module.css");
    let liked = rule(&css, "  .liked .heart-2");
    assert!(
        liked.contains("animation-name: liked-heart-2-sx;"),
        "{liked}"
    );
    assert!(
        liked.contains("animation-duration: calc(600ms / var(--m-speed, 1));"),
        "Liked's own length: {liked}"
    );
    assert!(
        css.contains(
            "@keyframes liked-heart-2-sx {\n  0% { --m-sx: 1; }\n  100% { --m-sx: 1.3; }\n}"
        ),
        "{css}"
    );
    assert!(css.contains("@property --m-sx {"), "{css}");
    let app = file(&out, "App.module.css");
    let use_rule = rule(&app, ".default.default");
    assert!(
        use_rule.contains("--m-iter: initial;"),
        "follows each variant's timeline: {use_rule}"
    );
    assert!(use_rule.contains("--m-play: initial;"), "{use_rule}");
    assert_eq!(
        out.motion[0],
        "main “Liked”: 1 track, written as 1 @keyframes, played on each use's clock"
    );

    // A setting of the instance's own is written as it is.
    let mut doc = f.doc.clone();
    doc.apply(&Transaction(vec![Operation::SetClock {
        id: f.inst,
        clock: mastik_core::motion::InstanceClock {
            delay_ms: Some(270),
            ..Default::default()
        },
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = Target::React.export(&doc, &res, &[f.screen]);
    let app = file(&out, "App.module.css");
    assert!(
        rule(&app, ".default.default").contains("--m-delay: 270ms;"),
        "{app}"
    );
}

/// An interaction state's timeline plays under the selectors its state's
/// rules use, live and forced, reading the use's clock; React's module and
/// Vue's scoped style alike.
///
/// flip: `states::diff` recording no motion → fails finding the hover rule.
#[test]
fn a_states_timeline_plays_under_its_selectors() {
    let f = fixture();
    for (target, path) in [
        (Target::React, "components/LikeButton.module.css"),
        (Target::Vue, "components/LikeButton.vue"),
    ] {
        let out = target.export(&f.doc, &f.res, &[f.screen]);
        let css = file(&out, path);
        let hover = rule(
            &css,
            "  .default:hover:not([data-state]):not(:disabled) .heart,\n  \
             .default[data-state=\"Hover\"] .heart",
        );
        assert!(
            hover.contains("animation-name: default-hover-heart-y;"),
            "{}: the hover rule plays: {css}",
            target.label()
        );
        assert!(
            hover.contains("animation-iteration-count: var(--m-iter, infinite);"),
            "Hover's own repeat: {hover}"
        );
        assert!(
            hover.contains("animation-direction: var(--m-dir, alternate);"),
            "{hover}"
        );
        assert!(
            css.contains(
                "@keyframes default-hover-heart-y {\n  0% { --m-y: 0; }\n  100% { --m-y: -4px; }\n}"
            ),
            "{css}"
        );
        // Every animation rule sits inside the reduced-motion query.
        let query = css.find("@media (prefers-reduced-motion").unwrap();
        assert!(css.find("animation-name").unwrap() > query, "{css}");
    }
}

/// A *Change state* switch between merged variants is a CSS transition on
/// what their rules set differently, with the action's timing, on every rule
/// the element may wear; the switched-to variant's timeline waits for it, and
/// an interaction state's, which the player shows at once, does not.
///
/// flip: `motion::write_transitions` writing no `transition` → fails at "the
/// root's background fades"; `Walk::component` waiting on every variant →
/// fails at "Hover starts at once".
#[test]
fn a_change_of_state_is_a_transition() {
    let f = fixture();
    let out = Target::React.export(&f.doc, &f.res, &[f.screen]);
    let css = file(&out, "components/LikeButton.module.css");
    for class in [".default", ".liked"] {
        assert!(
            rule(&css, class).contains("transition: background 200ms ease-out;"),
            "the root's background fades: {css}"
        );
    }
    assert!(
        !rule(&css, ".heart").contains("transition"),
        "the heart's drawing does not change: {css}"
    );
    assert!(
        rule(&css, "  .liked .heart-2").contains(
            "animation-delay: calc(var(--m-switched-likebutton, 0) * 200ms + var(--m-delay, 0ms));"
        ),
        "Liked waits for the switch: {css}"
    );
    let hover = rule(
        &css,
        "  .default:hover:not([data-state]):not(:disabled) .heart,\n  \
         .default[data-state=\"Hover\"] .heart",
    );
    assert!(
        hover.contains("animation-delay: var(--m-delay, 0ms);"),
        "Hover starts at once: {hover}"
    );
}

/// The wait for a switch applies only once a variant prop has changed since
/// the component mounted, as the player waits only on a switch: a use showing
/// Liked from the start plays at once. React and Vue each watch the *State*
/// prop and set the gating property on the root once switched.
///
/// flip: `Element::open` writing no switched style → fails at "React sets it
/// once switched"; `Walk::component` collecting no choice props → fails at
/// "React watches the state".
#[test]
fn a_variant_shown_from_the_start_waits_for_no_switch() {
    let f = fixture();
    let out = Target::React.export(&f.doc, &f.res, &[f.screen]);
    let tsx = file(&out, "components/LikeButton.tsx");
    assert!(
        tsx.contains("const mShown = JSON.stringify([state]);"),
        "React watches the state: {tsx}"
    );
    assert!(
        tsx.contains("if (mShown !== mShownFirst.current) mSwitched.current = true;"),
        "React notes a switch: {tsx}"
    );
    assert!(
        tsx.contains(
            "style={mSwitched.current ? ({ ...rest.style, \"--m-switched-likebutton\": 1 } as \
             CSSProperties) : rest.style}"
        ),
        "React sets it once switched: {tsx}"
    );
    let out = Target::Vue.export(&f.doc, &f.res, &[f.screen]);
    let vue = file(&out, "components/LikeButton.vue");
    assert!(
        vue.contains("const props = withDefaults(") && vue.contains("mSwitched.value = true;"),
        "Vue notes a switch: {vue}"
    );
    assert!(
        vue.contains("() => JSON.stringify([props.state]),"),
        "Vue watches the state: {vue}"
    );
    assert!(
        vue.contains(":style=\"mSwitched ? { '--m-switched-likebutton': 1 } : undefined\""),
        "Vue sets it once switched: {vue}"
    );
}

/// A timeline that starts with the transition does not wait for it.
///
/// flip: `Walk::component` ignoring the timeline's start → fails at "starts
/// with the switch".
#[test]
fn a_timeline_starting_with_the_switch_does_not_wait() {
    let mut f = fixture();
    let timeline = Timeline {
        length_ms: 600,
        start: mastik_core::motion::Start::WithTransition,
        ..Timeline::default()
    };
    f.apply(vec![Operation::SetTimeline {
        id: f.liked,
        timeline: Some(timeline),
    }]);
    let out = Target::React.export(&f.doc, &f.res, &[f.screen]);
    let css = file(&out, "components/LikeButton.module.css");
    assert!(
        rule(&css, "  .liked .heart-2").contains("animation-delay: var(--m-delay, 0ms);"),
        "starts with the switch: {css}"
    );
}

/// A *Change state* of the fixture's instance to Liked with `kind` and `timing`.
fn change(f: &Fixture, kind: TransitionKind, timing: Timing) -> Action {
    Action::ChangeState {
        instance: f.inst,
        to: f.liked,
        transition: Transition {
            kind,
            timing,
            ..Transition::default()
        },
    }
}

/// The fixture with the screen's click running `actions` instead, exported
/// as React: the component's stylesheet and the report.
fn switched(mut f: Fixture, actions: Vec<Action>) -> (String, Vec<String>) {
    f.apply(vec![Operation::SetReactions {
        id: f.screen,
        reactions: keyed_by_position([Reaction {
            trigger: Trigger::Click,
            actions: keyed_by_position(actions),
        }]),
    }]);
    let out = Target::React.export(&f.doc, &f.res, &[f.screen]);
    (file(&out, "components/LikeButton.module.css"), out.motion)
}

const DISSOLVE_200: Timing = Timing::Ease {
    curve: Easing::EaseOut,
    ms: 200,
};

/// An *Instant* switch, which the player shows at once whatever timing the
/// action still stores, writes no transition and the switched-to timeline
/// does not wait.
///
/// flip: `state_transition` keeping an instant switch → fails at "no
/// transition".
#[test]
fn an_instant_switch_writes_no_transition() {
    let f = fixture();
    let action = change(&f, TransitionKind::Instant, DISSOLVE_200);
    let (css, _) = switched(f, vec![action]);
    assert!(
        !rule(&css, ".default").contains("transition"),
        "no transition: {css}"
    );
    assert!(
        rule(&css, "  .liked .heart-2").contains("animation-delay: var(--m-delay, 0ms);"),
        "Liked starts at once: {css}"
    );
}

/// A *Change state* inside a conditional is a switch like any other.
///
/// flip: `change_states` not looking inside a conditional → fails at "the
/// conditional's switch fades".
#[test]
fn a_switch_inside_a_conditional_is_a_transition() {
    let f = fixture();
    let inner = change(&f, TransitionKind::Dissolve, DISSOLVE_200);
    let (css, _) = switched(
        f,
        vec![Action::Conditional {
            branches: Vec::new(),
            // Its own id: an action's id is unique across the whole reaction.
            otherwise: vec![mastik_core::Keyed::new(
                mastik_core::ItemId::positional(1),
                inner,
            )],
        }],
    );
    assert!(
        rule(&css, ".default").contains("transition: background 200ms ease-out;"),
        "the conditional's switch fades: {css}"
    );
}

/// Two switches with different timing write the first's and say so; a spring
/// switch alone is written as its settle time and a sampled `linear()`.
///
/// flip: `Walk::component` never reporting mixed timing → fails at "reported";
/// `transition_timing` taking a spring for 0 ms → fails at "the spring's
/// settle time".
#[test]
fn switches_with_different_timing_keep_the_first() {
    let spring = Timing::Spring {
        mass: 1.0,
        stiffness: 170.0,
        damping: 26.0,
    };
    let f = fixture();
    let actions = vec![
        change(&f, TransitionKind::Dissolve, DISSOLVE_200),
        change(&f, TransitionKind::Dissolve, spring),
    ];
    let (css, report) = switched(f, actions);
    assert!(
        rule(&css, ".default").contains("transition: background 200ms ease-out;"),
        "the first's timing: {css}"
    );
    assert!(
        report.iter().any(|l| l
            == "LikeButton: its Change state actions switch with different timing; written \
                with the first's, 200 ms"),
        "reported: {report:?}"
    );

    let f = fixture();
    let action = change(&f, TransitionKind::Dissolve, spring);
    let (css, _) = switched(f, vec![action]);
    let root = rule(&css, ".default");
    let ms = root
        .split("transition: background ")
        .nth(1)
        .and_then(|t| t.split("ms ").next())
        .and_then(|ms| ms.parse::<u32>().ok())
        .unwrap_or_else(|| panic!("a transition: {root}"));
    assert!(ms > 100, "the spring's settle time: {root}");
    assert!(root.contains(&format!("{ms}ms linear(")), "{root}");
}

/// A layer only some variants draw fades in from `@starting-style`, its
/// `display` through `allow-discrete`.
///
/// flip: `write_transitions` leaving out a guarded element's fade → fails at
/// the sparkle's `transition`.
#[test]
fn a_layer_one_variant_draws_fades_in() {
    let mut f = fixture();
    let sparkle = f.ids.mint();
    f.apply(vec![create(
        sparkle,
        f.liked,
        frame(6.0, 6.0),
        (2.0, 2.0),
        "Sparkle",
    )]);
    for (target, path) in [
        (Target::React, "components/LikeButton.module.css"),
        (Target::Vue, "components/LikeButton.vue"),
    ] {
        let out = target.export(&f.doc, &f.res, &[f.screen]);
        let css = file(&out, path);
        let own = rule(&css, ".sparkle");
        assert!(
            own.contains("transition: opacity 200ms ease-out, display 200ms ease-out;"),
            "{}: {css}",
            target.label()
        );
        assert!(
            own.contains("transition-behavior: allow-discrete;"),
            "{own}"
        );
        assert!(
            css.contains("@starting-style {\n  .sparkle {\n    opacity: 0;\n  }\n}"),
            "starts transparent: {css}"
        );
    }
}

/// A switch to a variant that keeps a tree of its own jumps, and the Motion
/// list says so.
///
/// flip: `Walk::component` reporting no tree of its own → fails at the report.
#[test]
fn a_switch_to_a_tree_of_its_own_jumps() {
    let mut f = fixture();
    // A dot each tree orders its own way round keeps Liked apart.
    let (a, b) = (f.ids.mint(), f.ids.mint());
    f.apply(vec![
        create(a, f.rest, frame(4.0, 4.0), (0.0, 0.0), "Dot"),
        Operation::CreateNode {
            id: b,
            parent: f.liked,
            index: 1,
            kind: frame(4.0, 4.0),
            transform: None,
            name: Some("Dot".into()),
        },
    ]);
    let out = Target::React.export(&f.doc, &f.res, &[f.screen]);
    assert!(
        out.motion
            .iter()
            .any(|m| m == "LikeButton · Liked: it keeps a tree of its own, so a switch to it jumps"),
        "{:?}",
        out.motion
    );
}

/// Plain HTML has no script to change an instance's state, so a variant only
/// *Change state* reaches is left out, and the Motion list says so; a variant
/// an instance shows plays and is not reported.
///
/// flip: `motion::unswitched` ignoring an instance that shows the variant →
/// fails at "Liked is written once shown".
#[test]
fn plain_html_reports_a_variant_reached_only_by_change_state() {
    let mut f = fixture();
    let line = "Like button: Liked is reached only by Change state; its timeline is left out \
                of plain HTML";
    let out = Target::Html.export(&f.doc, &f.res, &[f.screen]);
    assert!(out.motion.iter().any(|m| m == line), "{:?}", out.motion);
    for target in [Target::React, Target::Vue] {
        let out = target.export(&f.doc, &f.res, &[f.screen]);
        assert!(!out.motion.iter().any(|m| m == line), "{:?}", out.motion);
    }
    // A second instance showing Liked plays its timeline.
    let (tx, _) =
        mastik_core::build::place_instance(&f.doc, &mut f.ids, f.liked, f.screen, None).unwrap();
    f.apply(tx.0);
    let out = Target::Html.export(&f.doc, &f.res, &[f.screen]);
    assert!(
        !out.motion.iter().any(|m| m == line),
        "Liked is written once shown: {:?}",
        out.motion
    );
}

/// An instance holding the *Change state* that switches it stays a use of its
/// component in React and Vue: code export writes no reaction, so one is no
/// override that would inline it.
///
/// flip: `Walk::why_inline` refusing a `SetReactions` override → fails at "a
/// use".
#[test]
fn an_instance_holding_its_own_reaction_stays_a_use() {
    let mut f = fixture();
    let reactions = f.doc.get(f.screen).unwrap().reactions().to_vec();
    f.apply(vec![
        Operation::SetReactions {
            id: f.screen,
            reactions: Vec::new(),
        },
        Operation::SetReactions {
            id: f.inst,
            reactions,
        },
    ]);
    assert!(
        !f.doc.get(f.inst).unwrap().reactions().is_empty(),
        "the fixture moved the reaction onto the instance"
    );
    for target in [Target::React, Target::Vue] {
        let out = target.export(&f.doc, &f.res, &[f.screen]);
        assert!(out.inlined.is_empty(), "a use: {:?}", out.inlined);
    }
}

/// A variant whose rule differs from the default's but whose timeline is the
/// default's plays it under the class its root wears, in React and Vue alike.
///
/// flip: `motion::rules_of` writing the default's motion under its own class
/// alone → fails at "Primary's root class animates".
#[test]
fn a_variant_with_the_defaults_motion_plays_under_its_own_class() {
    let mut ids = IdSource::new(0x71);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let [set, rest, screen] = [(); 3].map(|_| ids.mint());
    doc.apply(&Transaction(vec![
        create(screen, root, frame(200.0, 200.0), (700.0, 0.0), "Screen"),
        create(set, root, frame(600.0, 600.0), (0.0, 0.0), "Button"),
        create(rest, set, frame(80.0, 40.0), (10.0, 10.0), "Default"),
        paint(rest, (240, 240, 240)),
        Operation::SetComponent {
            id: rest,
            component: true,
        },
        Operation::SetVariantSet {
            id: set,
            set: Some(VariantSet {
                props: vec![VariantProp::new(
                    "Kind",
                    vec!["Default".into(), "Primary".into()],
                )],
            }),
        },
        Operation::SetVariant {
            id: rest,
            values: vec!["Default".into()],
        },
        Operation::SetTimeline {
            id: rest,
            timeline: Some(Timeline {
                length_ms: 600,
                ..Timeline::default()
            }),
        },
        Operation::SetTracks {
            id: rest,
            tracks: keyed_by_position([track(Property::Opacity, &[(0, 0.0), (600, 1.0)])]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let (tx, primary) = variant::add_variant(&doc, &res, &mut ids, set, Some(rest)).unwrap();
    doc.apply(&tx).unwrap();
    doc.apply(&variant::set_values(&doc, primary, vec!["Primary".into()]).unwrap())
        .unwrap();
    doc.apply(&Transaction(vec![paint(primary, (30, 90, 220))]))
        .unwrap();
    assert_eq!(
        doc.get(primary).unwrap().tracks().len(),
        1,
        "Primary took the default's track"
    );
    let (tx, _) =
        mastik_core::build::place_instance(&doc, &mut ids, primary, screen, None).unwrap();
    doc.apply(&tx).unwrap();
    let res = Resolved::rebuild(&doc);
    for (target, path) in [
        (Target::React, "components/Button.module.css"),
        (Target::Vue, "components/Button.vue"),
    ] {
        let out = target.export(&doc, &res, &[screen]);
        let css = file(&out, path);
        assert!(
            css.contains(".primary"),
            "Primary wears its own class: {css}"
        );
        let animated = css.split('}').any(|r| {
            r.contains("animation-name")
                && r.rsplit('{')
                    .nth(1)
                    .is_some_and(|s| s.split(',').any(|s| s.trim() == ".primary"))
        });
        assert!(animated, "Primary's root class animates: {css}");
    }
}
