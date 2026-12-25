//! The CSS animation layer code export and the animated SVG share: which tracks
//! play, the custom property each animates, its keyframes, the clock an element
//! plays on, and the stylesheet writing them under the reduced-motion wrap.
//!
//! Each track animates a registered custom property of its own (`--m-x`,
//! `--m-op`, …) through one `@keyframes` spanning the timeline, so x and y keep
//! their own keys and nothing collides with the static styles the walk writes.
//! The animation's timing is `linear`; each segment's ease sits on the keyframe
//! it starts from, a spring as a sampled `linear()`. Values come from
//! `mastik_core::motion::eval`, the evaluator the canvas and the player share.

use crate::svg::fmt;
use mastik_core::kurbo::Point;
use mastik_core::motion::eval::{sample, segment_progress, settle_ms};
use mastik_core::motion::{
    Clock, Direction, Drive, Ease, Ends, Jump, Key, Property, Repeat, Start, Timeline, Track, Value,
};
use mastik_core::peniko::Color;
use mastik_core::prototype::Easing;
use mastik_core::{Document, ItemId, Keyed, Node, NodeId, component};
use std::fmt::Write as _;

/// `12px`, `0` for zero.
pub(crate) fn px(v: f64) -> String {
    let s = fmt(v);
    if s == "0" { s } else { format!("{s}px") }
}

/// `#rrggbb`, or `#rrggbbaa` when not opaque, after multiplying in `alpha`.
pub(crate) fn color(c: Color, alpha: f32) -> String {
    let c = c.multiply_alpha(alpha.clamp(0.0, 1.0));
    let rgba = c.to_rgba8();
    if rgba.a == 255 {
        format!("#{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b)
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b, rgba.a)
    }
}

/// One frame at 60 fps, the grid keys snap to and the step a sampled stretch
/// takes.
const FRAME_MS: f64 = 1000.0 / 60.0;

/// The most stops a spring's `linear()` is given, however long it settles.
const MAX_STOPS: usize = 120;

/// The custom properties a layer's fill tracks animate, one per fill track, in
/// track order. `--m-fill` is the clock's fill mode, so colours take another name.
const COLOR_PROPS: [&str; 8] = [
    "--m-color",
    "--m-color-2",
    "--m-color-3",
    "--m-color-4",
    "--m-color-5",
    "--m-color-6",
    "--m-color-7",
    "--m-color-8",
];

/// The custom properties a layer's gradient stop colour tracks animate, one per
/// track, in track order; the animated SVG names them the same.
pub(crate) const STOP_PROPS: [&str; 8] = [
    "--m-stop-color",
    "--m-stop-color-2",
    "--m-stop-color-3",
    "--m-stop-color-4",
    "--m-stop-color-5",
    "--m-stop-color-6",
    "--m-stop-color-7",
    "--m-stop-color-8",
];

/// The custom properties a layer's blur tracks animate, one per even layer or
/// background blur, in track order.
pub(crate) const BLUR_PROPS: [&str; 4] = ["--m-blur", "--m-blur-2", "--m-blur-3", "--m-blur-4"];

/// What an element plays: its timeline's length and clock, and one animation
/// per track.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Motion {
    pub length_ms: u32,
    pub clock: Clock,
    pub anims: Vec<Anim>,
    pub reads: Reads,
    /// How long the timeline waits before its own delay starts: a list row's
    /// stagger; 0 for one that starts with it.
    pub wait_ms: u32,
    /// The wait for the *Change state* transition that switches to its
    /// variant, and the custom property its component's root sets to 1 once a
    /// variant prop has changed, so a use showing the variant from the start
    /// does not wait, as the player waits only on a switch.
    pub switch: Option<(u32, String)>,
    /// Played beside this one in the same rule: for an instance root keyed by
    /// both owners the timeline around it, its main's being this one; for a
    /// layer with a scroll effect, the effect.
    pub beside: Option<Box<Motion>>,
    /// Its `animation-trigger` when its timeline, or a use of it, starts on
    /// entering the view ([`enters_value`]); `None` where none does, and the
    /// rule is written without one.
    pub enters: Option<String>,
    /// What its progress follows: the clock, or a scroll or view timeline.
    pub follows: Follows,
    /// Kept under reduced motion, so the sheet writes it outside the wrap: a
    /// pin, which is layout, and a scroll effect, which the player plays
    /// whatever reduced motion says, as it holds only timelines.
    pub layout: bool,
}

/// What an animation's progress follows.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Follows {
    /// Time, on the clock its rule writes.
    #[default]
    Time,
    /// A scroll-driven timeline: the `animation-timeline` and `animation-range`
    /// it is played on, and the named timeline the screen brings into scope
    /// (`timeline-scope`) so layers outside its scroller can read it.
    Scroll {
        timeline: String,
        range: String,
        scope: Option<String>,
    },
}

/// Where an element's animation takes its clock from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reads {
    /// A screen's timeline: the `--m-*` properties, with the timeline's own as
    /// fallbacks; nothing sets them on a screen.
    Screen,
    /// A main's timeline inside an instance: the `--m-*` properties its
    /// instance root sets, *Hold* included (`--m-play`).
    Instance,
    /// A screen's timeline around an instance root, whose own `--m-*` are its
    /// inside's: the clock written as it is.
    Fixed,
    /// An instance's timeline around an instance root nested in it, whose own
    /// `--m-*` are its inside's: the set of [`PASSED`] properties its parent
    /// element passes down from the instance around it ([`parent_clock`]),
    /// chosen by [`passed_set`].
    Parent(usize),
}

/// The two sets of properties a parent element passes an instance clock down
/// in, by [`passed_set`]: a root reading one set from its parent writes the
/// other for the roots in it, so it never shadows what it reads itself.
const PASSED: [[&str; 6]; 2] = [
    [
        "--p-delay",
        "--p-iter",
        "--p-dir",
        "--p-speed",
        "--p-fill",
        "--p-play",
    ],
    [
        "--q-delay",
        "--q-iter",
        "--q-dir",
        "--q-speed",
        "--q-fill",
        "--q-play",
    ],
];

/// The set of [`PASSED`] properties the instance root `root` reads: `--p-*`
/// held by one instance, `--q-*` by two, and alternating deeper, so a root
/// and the roots directly in it never read the same set.
pub(crate) fn passed_set(doc: &Document, root: NodeId) -> usize {
    let outer = |id: NodeId| {
        doc.get(id)
            .and_then(Node::parent)
            .and_then(|p| component::instance_root(doc, p))
    };
    let mut held = 0;
    let mut at = outer(root);
    while let Some(r) = at {
        held += 1;
        at = outer(r);
    }
    (held + 1) % 2
}

/// The properties of set `set` ([`PASSED`]) an element sets for the instance
/// roots directly in it that set their own clock: the instance clock around
/// them, as it reads there, with the timeline's own, `clock` and `enters` (its
/// [`trigger_on`], when any use of it starts on entering the view), as fallbacks.
pub(crate) fn parent_clock(
    clock: &Clock,
    set: usize,
    enters: Option<&str>,
) -> Vec<(&'static str, String)> {
    let w = words(clock);
    let [delay, iter, dir, speed, fill, play] = PASSED[set];
    let start = enters.map(|own| (PASSED_START[set], format!("var(--m-start, {own})")));
    let mut out = vec![
        (delay, format!("var(--m-delay, {}ms)", clock.delay_ms)),
        (iter, format!("var(--m-iter, {})", w.iter)),
        (dir, format!("var(--m-dir, {})", w.dir)),
        (speed, format!("var(--m-speed, {})", fmt(w.speed))),
        (fill, format!("var(--m-fill, {})", w.fill)),
        (play, "var(--m-play, running)".into()),
    ];
    out.extend(start);
    out
}

/// The property each set of [`PASSED`] passes the start in.
const PASSED_START: [&str; 2] = ["--p-start", "--q-start"];

/// The `animation-trigger` a use of the trigger `name` plays on: once, from
/// when it enters the view, or with none, from when it is drawn.
pub(crate) fn trigger_on(name: &str, waits: bool) -> String {
    match waits {
        true => format!("{name} play-once"),
        false => "none".into(),
    }
}

/// [`Motion::enters`] for a timeline read by `reads`, whose own [`trigger_on`]
/// is `own`: what the use sets, else the timeline's. `None` for a screen's,
/// which never waits.
pub(crate) fn enters_value(reads: Reads, own: &str) -> Option<String> {
    let set = match reads {
        Reads::Instance => "--m-start",
        Reads::Parent(set) => PASSED_START[set],
        Reads::Screen | Reads::Fixed => return None,
    };
    Some(format!("var({set}, {own})"))
}

/// One track as one `@keyframes`, named by the element's class and `suffix`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Anim {
    pub suffix: &'static str,
    /// The registered custom property it animates.
    pub property: &'static str,
    /// The keyframe blocks, each on its own line.
    pub frames: String,
}

/// The tracks of a layer that play, the timeline they play on, and why any
/// others are left out.
pub(crate) struct Scope<'a> {
    /// The owner whose timeline plays them: a top-level frame, or the instance
    /// root that plays its shown main's timeline on its own clock.
    pub screen: Option<NodeId>,
    /// The main whose timeline an instance plays; `None` for a frame's.
    pub main: Option<NodeId>,
    pub tracks: Vec<&'a Keyed<Track>>,
    pub left_out: Option<String>,
    /// An instance root keyed by both owners: the main whose timeline its own
    /// tracks play on its own clock, beside [`Self::tracks`] on the one around it.
    pub own_main: Option<NodeId>,
    pub own: Vec<&'a Keyed<Track>>,
}

/// Which of `node`'s tracks play, and on which timeline. A layer inside an
/// instance plays the main it shows; an instance root's `by_parent` tracks play
/// on the timeline around it, and when it has both kinds its main's are
/// [`Scope::own`]. Tracks under a main on the page play nowhere and are left out, but for
/// `shown`'s: the main written as a component, whose tree plays its own
/// timeline on its use's clock.
pub(crate) fn scope<'a>(doc: &Document, node: &'a Node, shown: Option<NodeId>) -> Scope<'a> {
    let id = node.id();
    let mut out = Scope {
        screen: None,
        main: None,
        tracks: Vec::new(),
        left_out: None,
        own_main: None,
        own: Vec::new(),
    };
    if node.tracks().is_empty() {
        return out;
    }
    let inside = component::instance_root(doc, id);
    let around: Vec<&Keyed<Track>> = match inside {
        Some(root) if root == id => node.tracks().iter().filter(|t| t.by_parent).collect(),
        _ => Vec::new(),
    };
    if let Some(root) = inside.filter(|_| around.is_empty()) {
        let main = component::main_of(doc, root);
        if under_main(doc, root, shown) || main.is_none() {
            out.left_out = Some(UNSHOWN.into());
            return out;
        }
        out.screen = Some(root);
        out.main = main;
        out.tracks = node.tracks().iter().collect();
        return out;
    }
    // Keyed by both owners: its main's tracks play on its own clock beside them.
    if let Some(root) = inside.filter(|r| *r == id)
        && node.tracks().iter().any(|t| !t.by_parent)
        && !under_main(doc, root, shown)
        && let Some(main) = component::main_of(doc, root)
    {
        out.own_main = Some(main);
        out.own = node.tracks().iter().filter(|t| !t.by_parent).collect();
    }
    let start = match inside {
        Some(_) => node.parent(),
        None => Some(id),
    };
    let mine = match inside {
        Some(_) => around,
        None => node.tracks().iter().collect(),
    };
    for n in start
        .into_iter()
        .flat_map(|a| doc.self_and_ancestors(a))
        .filter_map(|a| doc.get(a))
    {
        if n.component() {
            if shown == Some(n.id()) {
                out.screen = Some(n.id());
                out.main = Some(n.id());
                out.tracks = mine;
                return out;
            }
            out.left_out = Some(UNSHOWN.into());
            return out;
        }
        // A nested instance root's own tracks play on the instance around it.
        if n.link().is_some() && component::instance_root(doc, n.id()) == Some(n.id()) {
            if under_main(doc, n.id(), shown) {
                out.left_out = Some(UNSHOWN.into());
                return out;
            }
            out.screen = Some(n.id());
            out.main = component::main_of(doc, n.id());
            out.tracks = mine;
            return out;
        }
        if mastik_core::query::is_top_frame(doc, n.id()) {
            out.screen = Some(n.id());
            out.tracks = mine;
            return out;
        }
    }
    out.left_out = Some("it sits in no frame on its page, so no timeline plays its keys".into());
    out
}

/// Why keys under a main on the page play nowhere.
const UNSHOWN: &str = "its keys play on its component's timeline, which shows only through an \
                       instance on a screen";

/// Whether `id` sits under a main component (itself not counted) other than
/// `shown`, the main being written as a component.
fn under_main(doc: &Document, id: NodeId, shown: Option<NodeId>) -> bool {
    doc.ancestors(id)
        .filter_map(|a| doc.get(a))
        .find(|n| n.component())
        .is_some_and(|n| shown != Some(n.id()))
}

/// The clock an instance root sets on its element for the main timeline its
/// inside plays: every `--m-*` property, resolved, so an instance nested in
/// another never inherits the outer one's. `None` when nothing inside plays, or
/// when the main's timeline follows the scroll or the view, where the scroll is
/// the clock. `shown` is the main being written as a component, as [`scope`]
/// takes it.
///
/// A component's use (`uses`) may show any variant of its set, so it sets
/// the clock when any variant plays, and a setting that follows the timeline
/// is `initial`, which sends each variant's `var()` to its own timeline's
/// fallback while still shutting out an outer use's value.
///
/// `trigger` names the main's trigger, or for a component's use its set's, when any
/// use of it starts on entering the view, and the use says in `--m-start` whether it
/// is one that waits.
pub(crate) fn instance_clock(
    doc: &Document,
    root: NodeId,
    shown: Option<NodeId>,
    uses: bool,
    trigger: Option<&str>,
) -> Option<Vec<(&'static str, String)>> {
    let main = component::main_of(doc, root)?;
    if under_main(doc, root, shown) {
        return None;
    }
    let over_time = |m: NodeId| {
        doc.get(m)
            .and_then(Node::timeline)
            .is_none_or(|t| t.drive == Drive::Time)
    };
    if uses {
        let mains = match mastik_core::variant::set_of(doc, main) {
            Some(set) => mastik_core::variant::variants(doc, set),
            None => vec![main],
        };
        if !mains.iter().copied().any(over_time) {
            return None;
        }
        let keyed = mastik_core::build::subtree_nodes(doc, &mains)
            .into_iter()
            .filter_map(|x| doc.get(x))
            .any(|n| !n.tracks().is_empty());
        if !keyed {
            return None;
        }
        let own = doc.get(root)?.clock();
        let w = words(&own.over(&Timeline::default()));
        let or_initial = |set: bool, v: String| if set { v } else { "initial".into() };
        let late = stagger_ms(doc, root, own.repeat == Some(Repeat::Hold));
        let held = own.repeat == Some(Repeat::Hold);
        let start = trigger.map(|name| {
            let waits = own.start == Some(Start::InView) && !held;
            let v = trigger_on(name, waits);
            ("--m-start", or_initial(own.start.is_some() || held, v))
        });
        let mut out = vec![
            (
                "--m-delay",
                or_initial(
                    own.delay_ms.is_some() || late != 0,
                    format!("{}ms", i64::from(own.delay_ms.unwrap_or(0)) + late),
                ),
            ),
            ("--m-iter", or_initial(own.repeat.is_some(), w.iter)),
            ("--m-dir", or_initial(own.direction.is_some(), w.dir.into())),
            ("--m-speed", or_initial(own.speed.is_some(), fmt(w.speed))),
            ("--m-fill", or_initial(own.ends.is_some(), w.fill.into())),
            ("--m-play", or_initial(held, "paused".into())),
        ];
        out.extend(start);
        return Some(out);
    }
    if !over_time(main) {
        return None;
    }
    // What plays on this clock: the root's main tracks, the layers inside it,
    // and the own tracks of the instances directly inside.
    let keyed = mastik_core::build::subtree_nodes(doc, &[root])
        .into_iter()
        .filter_map(|x| doc.get(x))
        .any(|n| {
            let id = n.id();
            let owner = component::instance_root(doc, id);
            match () {
                _ if id == root => n.tracks().iter().any(|t| !t.by_parent),
                _ if owner == Some(root) => !n.tracks().is_empty(),
                _ if owner == Some(id) => {
                    n.tracks().iter().any(|t| t.by_parent)
                        && n.parent().and_then(|p| component::instance_root(doc, p)) == Some(root)
                }
                _ => false,
            }
        });
    if !keyed {
        return None;
    }
    let timeline = doc
        .get(main)
        .and_then(Node::timeline)
        .copied()
        .filter(|t| t.check().is_ok())
        .unwrap_or_default();
    let own = doc.get(root)?.clock();
    let c = own.over(&timeline);
    let words = words(&c);
    let late = stagger_ms(doc, root, c.repeat == Repeat::Hold);
    let mut out = vec![
        ("--m-delay", format!("{}ms", i64::from(c.delay_ms) + late)),
        ("--m-iter", words.iter.to_string()),
        ("--m-dir", words.dir.to_string()),
        ("--m-speed", fmt(words.speed)),
        ("--m-fill", words.fill.to_string()),
    ];
    if c.repeat == Repeat::Hold {
        out.push(("--m-play", "paused".into()));
    }
    if let Some(name) = trigger {
        out.push(("--m-start", trigger_on(name, own.waits_for_view(&timeline))));
    }
    Some(out)
}

/// How late the list row `id` starts what it plays, ms (`list::stagger_of`):
/// added to its delay, but never to a held clock's, whose negative delay picks
/// the frame it shows.
pub(crate) fn stagger_ms(doc: &Document, id: NodeId, held: bool) -> i64 {
    match held {
        true => 0,
        false => mastik_core::list::stagger_of(doc, id).round() as i64,
    }
}

/// A clock's `animation-*` words.
struct Words {
    iter: String,
    dir: &'static str,
    fill: &'static str,
    speed: f64,
}

fn words(c: &Clock) -> Words {
    Words {
        iter: match c.repeat {
            Repeat::Once | Repeat::Hold => "1".to_string(),
            Repeat::Times(n) => n.max(1).to_string(),
            Repeat::Forever => "infinite".into(),
        },
        dir: match c.direction {
            Direction::Normal => "normal",
            Direction::Reverse => "reverse",
            Direction::Alternate => "alternate",
            Direction::AlternateReverse => "alternate-reverse",
        },
        fill: match c.ends {
            Ends::Design => "none",
            Ends::First => "backwards",
            Ends::Last => "forwards",
            Ends::Both => "both",
        },
        speed: if c.speed.is_finite() && c.speed > 0.0 {
            c.speed
        } else {
            1.0
        },
    }
}

/// The custom property each of `tracks`' fill tracks animates, by fill item, for
/// the fills `node` still has. A track whose fill is gone gets none, nor does one
/// keyed before its fill was bound to a variable, which the player leaves still.
pub(crate) fn fill_props(node: &Node, tracks: &[&Keyed<Track>]) -> Vec<(ItemId, &'static str)> {
    let mut out = Vec::new();
    for t in tracks {
        let Property::Fill(item) = t.property else {
            continue;
        };
        if !node.paint().fills.iter().any(|f| f.id == item)
            || mastik_core::motion::keying::bound(node, t.property)
        {
            continue;
        }
        let Some(name) = COLOR_PROPS.get(out.len()) else {
            break;
        };
        out.push((item, *name));
    }
    out
}

/// The custom property each of `tracks`' absolute tracks but opacity animates,
/// for a field `node` can draw through one: its fills ([`fill_props`]), up to
/// eight gradient stop colours, its
/// first drawn stroke's colour, width and trim, its first drop shadow's offset, blur
/// and colour, each even blur's radius, its corners, its size and its
/// visibility. A track given none is left out; a shadow's spread always is.
pub(crate) fn value_props(node: &Node, tracks: &[&Keyed<Track>]) -> Vec<(Property, &'static str)> {
    use mastik_core::effect::EffectKind;
    let mut out: Vec<(Property, &'static str)> = fill_props(node, tracks)
        .into_iter()
        .map(|(item, name)| (Property::Fill(item), name))
        .collect();
    let stroke = node
        .paint()
        .strokes
        .iter()
        .find(|s| s.visible && s.width > 0.0)
        .map(|s| s.id);
    let effects = node.effects();
    let shadow = effects
        .iter()
        .find(|e| e.visible && matches!(e.kind, EffectKind::DropShadow(_)))
        .map(|e| e.id);
    let even_blur = |item: ItemId| {
        effects.iter().any(|e| {
            e.id == item
                && e.visible
                && matches!(
                    e.kind,
                    EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. }
                )
                && !e.kind.is_progressive()
        })
    };
    let mut blurs = BLUR_PROPS.iter();
    let mut stops = STOP_PROPS.iter();
    for t in tracks {
        let name = match t.property {
            Property::StopColor { fill, .. } if node.paint().fills.iter().any(|f| f.id == fill) => {
                match stops.next() {
                    Some(name) => name,
                    None => continue,
                }
            }
            Property::StrokeColor(i) if Some(i) == stroke => STROKE_COLOR,
            Property::StrokeWidth(i) if Some(i) == stroke => STROKE_WIDTH,
            Property::TrimStart(i) if Some(i) == stroke => TRIM_START,
            Property::TrimEnd(i) if Some(i) == stroke => TRIM_END,
            Property::ShadowX(i) if Some(i) == shadow => "--m-shadow-x",
            Property::ShadowY(i) if Some(i) == shadow => "--m-shadow-y",
            Property::ShadowBlur(i) if Some(i) == shadow => "--m-shadow-blur",
            Property::ShadowColor(i) if Some(i) == shadow => "--m-shadow-color",
            Property::Blur(i) if even_blur(i) => match blurs.next() {
                Some(name) => name,
                None => continue,
            },
            Property::Radius => "--m-radius",
            Property::Width => "--m-w",
            Property::Height => "--m-h",
            Property::Visible => VIS,
            _ => continue,
        };
        out.push((t.property, name));
    }
    out
}

/// The custom property and keyframe suffix `property` animates; a fill's comes
/// from [`fill_props`].
pub(crate) fn custom_property(property: Property) -> Option<&'static str> {
    Some(match property {
        Property::X => "--m-x",
        Property::Y => "--m-y",
        Property::Rotation => "--m-r",
        Property::ScaleX => "--m-sx",
        Property::ScaleY => "--m-sy",
        Property::Opacity => "--m-op",
        _ => return None,
    })
}

/// The custom properties a layer's visibility, first stroke and its trim
/// animate through, which the animated SVG names as code export does.
pub(crate) const VIS: &str = "--m-vis";
pub(crate) const STROKE_COLOR: &str = "--m-stroke-color";
pub(crate) const STROKE_WIDTH: &str = "--m-stroke-width";
pub(crate) const TRIM_START: &str = "--m-trim-start";
pub(crate) const TRIM_END: &str = "--m-trim-end";

/// The custom property the timeline around an instance root keyed by both
/// owners animates `property` through, beside its main's `--m-*`; `None` for
/// a property only one owner may key.
pub(crate) fn parent_property(property: Property) -> Option<&'static str> {
    Some(match property {
        Property::X => "--p-x",
        Property::Y => "--p-y",
        Property::Rotation => "--p-r",
        Property::ScaleX => "--p-sx",
        Property::ScaleY => "--p-sy",
        Property::Opacity => "--p-op",
        _ => return None,
    })
}

/// How the report names a track's property.
pub(crate) fn property_word(property: Property) -> &'static str {
    match property {
        Property::Fill(_) => "fill colour",
        p => p.word(),
    }
}

/// `@property`'s `syntax` and `initial-value` for one of the custom properties.
/// Visibility's two keywords are not interpolable, so it switches at once.
fn registration(property: &str) -> (&'static str, &'static str) {
    match property {
        "--m-r" | "--p-r" => ("<angle>", "0deg"),
        "--m-sx" | "--m-sy" | "--m-op" | "--p-sx" | "--p-sy" | "--p-op" => ("<number>", "1"),
        "--m-vis" => ("visible | hidden", "visible"),
        "--m-path" => ("<percentage>", "0%"),
        "--m-trim-start" => ("<number>", "0"),
        "--m-trim-end" => ("<number>", "1"),
        p if p.contains("color") => ("<color>", "transparent"),
        _ => ("<length>", "0px"),
    }
}

/// A key's value as the custom property takes it: degrees with the turns kept,
/// factors, opacity 0–1, visibility as its keyword, a colour in sRGB, and
/// every other number in px.
pub(crate) fn css_value(property: Property, value: Value) -> String {
    match (property, value) {
        (_, Value::Color(c)) => color(c, 1.0),
        (Property::Rotation, Value::Number(v)) => format!("{}deg", fmt(v)),
        (
            Property::ScaleX
            | Property::ScaleY
            | Property::Opacity
            | Property::TrimStart(_)
            | Property::TrimEnd(_),
            Value::Number(v),
        ) => crate::svg::fmt_unit(v),
        (Property::Visible, Value::Number(v)) => match v >= 0.5 {
            true => "visible".into(),
            false => "hidden".into(),
        },
        (Property::Path { .. }, Value::Number(v)) => percent(v),
        (_, Value::Number(v)) => px(v),
    }
}

/// Why the trim of `node`'s stroke `item` cannot be written as a dash pattern
/// its keyframes animate, or `None`: code export's and an animated SVG's rule.
/// CSS restarts a dash pattern on every subpath and leaves an SVG marker where
/// it is.
pub(crate) fn trim_blocker(
    res: &mastik_core::Resolved,
    node: &Node,
    item: ItemId,
) -> Option<&'static str> {
    let strokes = &node.paint().strokes;
    let s = strokes.iter().find(|s| s.id == item)?;
    let first = strokes.iter().find(|s| s.visible && s.width > 0.0);
    if first.is_none_or(|f| f.id != item) {
        return Some("code export animates the trim of the first drawn stroke only");
    }
    if !s.dashes.is_empty() {
        return Some("CSS trims a stroke with its dash pattern, and this one is dashed");
    }
    let kind = res.used_kind_of(node);
    if !mastik_core::geometry::effective_sides(kind, s).is_all() {
        return Some("a stroke laid side by side has no one outline to trim");
    }
    if !s.markers().is_none() && mastik_core::marker::drawn_on(kind) {
        return Some("its heads would stay where the design puts them");
    }
    let outline =
        mastik_core::geometry::local_path(kind).or_else(|| res.boolean_path(node.id()).cloned());
    match outline {
        Some(p) if mastik_core::geometry::subpaths(&p).len() == 1 => None,
        _ => Some("CSS trims each of its outline's subpaths on its own"),
    }
}

/// A path's distance, 0–1, as `offset-distance` takes it.
pub(crate) fn percent(v: f64) -> String {
    format!("{}%", num(v * 100.0, 4))
}

/// `path` as the data of CSS `path()`, in px to two places. A close is written
/// as a line back to the start, or nothing where the path is already there: on
/// a closed path CSS wraps 100% to 0% and turns by the first segment, where the
/// player stops at the end of the closing one.
pub(crate) fn css_path(path: &mastik_core::kurbo::BezPath) -> String {
    use mastik_core::kurbo::PathEl;
    let p = |p: Point| format!("{} {}", num(p.x, 2), num(p.y, 2));
    let mut out: Vec<String> = Vec::new();
    let (mut start, mut at) = (Point::ZERO, Point::ZERO);
    for el in path.elements() {
        out.push(match *el {
            PathEl::MoveTo(a) => {
                (start, at) = (a, a);
                format!("M {}", p(a))
            }
            PathEl::LineTo(a) => {
                at = a;
                format!("L {}", p(a))
            }
            PathEl::QuadTo(a, b) => {
                at = b;
                format!("Q {} {}", p(a), p(b))
            }
            PathEl::CurveTo(a, b, c) => {
                at = c;
                format!("C {} {} {}", p(a), p(b), p(c))
            }
            PathEl::ClosePath if at == start => continue,
            PathEl::ClosePath => {
                at = start;
                format!("L {}", p(start))
            }
        });
    }
    out.join(" ")
}

/// `v` with at most `places` decimals, trailing zeros trimmed.
fn num(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = match s.contains('.') {
        true => s.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => s,
    };
    if s == "-0" { "0".into() } else { s }
}

/// A time on a timeline of `length` ms as a keyframe selector.
fn pct(ms: f64, length: f64) -> String {
    format!("{}%", num(ms / length * 100.0, 4))
}

/// A curve or `steps()` ease as `animation-timing-function` writes it; `None`
/// for `linear`, the animation's own, and for a spring, written by [`spring`].
pub(crate) fn timing(ease: &Ease) -> Option<String> {
    match *ease {
        Ease::Curve(Easing::Linear) | Ease::Spring { .. } => None,
        Ease::Curve(Easing::Ease) => Some("ease".into()),
        Ease::Curve(Easing::EaseIn) => Some("ease-in".into()),
        Ease::Curve(Easing::EaseOut) => Some("ease-out".into()),
        Ease::Curve(Easing::EaseInOut) => Some("ease-in-out".into()),
        Ease::Curve(Easing::Cubic([a, b, c, d])) => Some(format!(
            "cubic-bezier({}, {}, {}, {})",
            num(a, 4),
            num(b, 4),
            num(c, 4),
            num(d, 4)
        )),
        Ease::Steps { count, jump } => Some(format!(
            "steps({count}, {})",
            match jump {
                Jump::Start => "jump-start",
                Jump::End => "jump-end",
                Jump::None => "jump-none",
                Jump::Both => "jump-both",
            }
        )),
    }
}

/// A spring segment `span` ms long (its settle time, or less when the next key
/// cuts it) as `linear()`, sampled every frame from the shared evaluator, and
/// how many stops it took. Progress stays within `bounds`, where the evaluator
/// clamps the value: 0–1 for a colour, which it mixes, and a bounded number's
/// range carried into progress.
pub(crate) fn spring(
    ease: &Ease,
    span: f64,
    gap: f64,
    bounds: Option<(f64, f64)>,
) -> (String, usize) {
    // `n` intervals, so `n + 1` stops.
    let n = ((span / FRAME_MS).ceil() as usize).clamp(2, MAX_STOPS - 1);
    let stops: Vec<String> = (0..=n)
        .map(|i| {
            let p = segment_progress(ease, span * i as f64 / n as f64, gap);
            num(bounds.map_or(p, |(lo, hi)| p.clamp(lo, hi)), 4)
        })
        .collect();
    (format!("linear({})", stops.join(", ")), n + 1)
}

/// Whether a cubic curve `ease` over a segment `gap` ms long takes progress
/// outside `bounds`, where the evaluator clamps the value.
fn overshoots(ease: &Ease, gap: f64, bounds: Option<(f64, f64)>) -> bool {
    let Some((lo, hi)) = bounds else {
        return false;
    };
    let Ease::Curve(Easing::Cubic([_, y1, _, y2])) = *ease else {
        return false;
    };
    if (0.0..=1.0).contains(&y1) && (0.0..=1.0).contains(&y2) {
        return false;
    }
    (0..=64).any(|i| {
        let p = segment_progress(ease, gap * f64::from(i) / 64.0, gap);
        p < lo - 1e-9 || p > hi + 1e-9
    })
}

/// What layer `node`'s own visibility track `own` folds with, since CSS and
/// SVG both draw a visible element inside a hidden one: the tracks to fold,
/// `own` first, from every ancestor `within` admits that plays on the same
/// timeline at the same delay; the ancestors folded in; and the nearest one
/// keying visibility on another clock, which cannot be folded. Under
/// `main_side` (a root's track on its main's side, its own clock) no ancestor
/// shares the clock. Code export and the animated SVG both fold through this.
pub(crate) fn visibility_fold<'a>(
    doc: &'a Document,
    node: &'a Node,
    shown: Option<NodeId>,
    own: &'a Track,
    main_side: bool,
    within: impl Fn(NodeId) -> bool,
) -> (Vec<&'a Track>, Vec<NodeId>, Option<NodeId>) {
    let scope = scope(doc, node, shown);
    let late = mastik_core::list::stagger_of(doc, node.id());
    let mut folded: Vec<&Track> = vec![own];
    let mut nodes = Vec::new();
    let mut apart = None;
    let mut at = node.parent().filter(|p| within(*p));
    while let Some(n) = at.and_then(|a| doc.get(a)) {
        if n.tracks().iter().any(|t| t.property == Property::Visible) {
            let theirs = self::scope(doc, n, shown);
            // The instance root whose clock the layer plays on keys that clock
            // on its main's side, the stagger already on it; what the root
            // takes from the timeline around it plays apart.
            let clock_root = scope.screen == Some(n.id());
            let beside = clock_root && theirs.screen != Some(n.id());
            let same = !main_side
                && (clock_root
                    || (theirs.screen == scope.screen
                        && theirs.main == scope.main
                        && mastik_core::list::stagger_of(doc, n.id()) == late));
            let tracks = if beside { &theirs.own } else { &theirs.tracks };
            if beside
                && theirs
                    .tracks
                    .iter()
                    .any(|t| t.property == Property::Visible)
            {
                apart.get_or_insert(n.id());
            }
            match tracks.iter().find(|t| t.property == Property::Visible) {
                Some(t) if same => {
                    folded.push(&t.value);
                    nodes.push(n.id());
                }
                _ => {
                    apart.get_or_insert(n.id());
                }
            }
        }
        at = n.parent().filter(|p| within(*p));
    }
    (folded, nodes, apart)
}

/// Visibility tracks on one timeline `length_ms` long folded into one, shown
/// only while every one of them shows: a key wherever any of them changes.
///
/// Each is read as the player plays it: its keys past the length dropped, and
/// one with none left folded as its layer's design, `designs` in the same order
/// (`true` where the layer shows), since its layer then draws that. With none
/// left in any, the fold has no keys either and the design shows.
pub(crate) fn all_shown(tracks: &[&Track], designs: &[bool], length_ms: u32) -> Track {
    let by_parent = tracks.first().is_some_and(|t| t.by_parent);
    let mut any_played = false;
    let played: Vec<Track> = (tracks.iter().enumerate())
        .map(|(i, t)| {
            let mut keys: Vec<Key> = (t.keys.iter())
                .filter(|k| k.ms <= length_ms)
                .cloned()
                .collect();
            any_played |= !keys.is_empty();
            if keys.is_empty() {
                let shows = designs.get(i).copied().unwrap_or(true);
                keys.push(Key {
                    ms: 0,
                    value: Value::Number(if shows { 1.0 } else { 0.0 }),
                    ease: Ease::default(),
                });
            }
            Track {
                keys,
                ..(*t).clone()
            }
        })
        .collect();
    if !any_played {
        return Track {
            property: Property::Visible,
            keys: Vec::new(),
            by_parent,
        };
    }
    let tracks: Vec<&Track> = played.iter().collect();
    let mut times: Vec<u32> = tracks
        .iter()
        .flat_map(|t| t.keys.iter().map(|k| k.ms))
        .collect();
    times.sort_unstable();
    times.dedup();
    let mut keys: Vec<Key> = Vec::new();
    for ms in times {
        let shown = tracks
            .iter()
            .all(|t| sample(t, f64::from(ms)).number().unwrap_or(1.0) >= 0.5);
        let value = Value::Number(if shown { 1.0 } else { 0.0 });
        if keys.last().is_some_and(|k| k.value == value) {
            continue;
        }
        keys.push(Key {
            ms,
            value,
            ease: Ease::default(),
        });
    }
    Track {
        property: Property::Visible,
        keys,
        by_parent,
    }
}

/// One keyframe block.
struct Stop {
    at: Vec<String>,
    value: String,
    timing: Option<String>,
}

/// `track` as the keyframe blocks of a timeline `length_ms` long animating
/// `property`, and what the report should say of it. Keys past the length never
/// play, as the player leaves them out: the last key within it holds to the
/// end, and a track with none within it writes no stop, so the design shows. A
/// held property's keyframes all step at their end, whatever the keys' eases say.
pub(crate) fn keyframes(
    track: &Track,
    property: &str,
    length_ms: u32,
    notes: &mut Vec<String>,
) -> String {
    let length = f64::from(length_ms.max(1));
    let value = |v: Value| css_value(track.property, v);
    let colour = track.property.is_colour();
    let held = track.property.is_held();
    let keys = &track.keys;
    let mut stops = Vec::new();
    let past = keys.iter().filter(|k| k.ms > length_ms).count();
    if past > 0 {
        notes.push(match past {
            1 => "1 key past the timeline's end never plays".into(),
            n => format!("{n} keys past the timeline's end never play"),
        });
    }
    let playing = keys.len() - past;
    for (i, a) in keys[..playing].iter().enumerate() {
        let mut at = Vec::new();
        if i == 0 && a.ms > 0 {
            at.push("0%".to_string());
        }
        at.push(pct(f64::from(a.ms), length));
        let next: Option<&Key> = keys[..playing].get(i + 1);
        match next {
            None => {
                if a.ms < length_ms {
                    at.push("100%".into());
                }
                stops.push(Stop {
                    at,
                    value: value(a.value),
                    timing: None,
                });
            }
            Some(b) => {
                let gap = f64::from(b.ms - a.ms);
                // The evaluator clamps a bounded number; a colour mixes 0–1.
                let bounds = match (track.property.range(), a.value, b.value) {
                    _ if colour => Some((0.0, 1.0)),
                    (Some(r), Value::Number(x), Value::Number(y)) if x != y => {
                        let (lo, hi) = ((r.start() - x) / (y - x), (r.end() - x) / (y - x));
                        Some((lo.min(hi), lo.max(hi)))
                    }
                    _ => None,
                };
                match settle_ms(&a.ease).filter(|_| !held) {
                    Some(settle) => {
                        let span = settle.min(gap);
                        let (linear, count) = spring(&a.ease, span, gap, bounds);
                        stops.push(Stop {
                            at,
                            value: value(a.value),
                            timing: Some(linear),
                        });
                        if settle < gap {
                            stops.push(Stop {
                                at: vec![pct(f64::from(a.ms) + settle, length)],
                                value: value(b.value),
                                timing: None,
                            });
                        }
                        let cut = match settle > gap {
                            true => ", cut at the next key before it settles",
                            false => "",
                        };
                        notes.push(format!(
                            "spring at {} ms written as linear() with {count} stops{cut}",
                            a.ms
                        ));
                    }
                    // A curve overshooting past where the evaluator clamps would
                    // have CSS extrapolate a value it voids or wraps; it is
                    // written as `linear()`, clamped as a spring's is.
                    None if !held && overshoots(&a.ease, gap, bounds) => {
                        let (linear, count) = spring(&a.ease, gap, gap, bounds);
                        stops.push(Stop {
                            at,
                            value: value(a.value),
                            timing: Some(linear),
                        });
                        notes.push(format!(
                            "curve at {} ms overshoots the property's range, written as \
                             linear() with {count} stops held within it",
                            a.ms
                        ));
                    }
                    None => stops.push(Stop {
                        at,
                        value: value(a.value),
                        timing: timing(&a.ease),
                    }),
                }
            }
        }
    }
    if held && let Some((_, rest)) = stops.split_last_mut() {
        for s in rest {
            s.timing = Some("steps(1, jump-end)".into());
        }
    }
    let mut out = String::new();
    for s in stops {
        let _ = write!(out, "  {} {{ {property}: {};", s.at.join(", "), s.value);
        if let Some(t) = s.timing {
            let _ = write!(out, " animation-timing-function: {t};");
        }
        out.push_str(" }\n");
    }
    out
}

/// The `animation-*` values of `clock`, each reading the clock's custom
/// property on the use (`--m-delay`, `--m-iter`, `--m-dir`, `--m-speed`,
/// `--m-fill`) with the timeline's own as the fallback.
fn clock_decls(m: &Motion) -> Vec<(&'static str, String)> {
    // A scroll is the clock: no length, delay or repeat, the range laid over
    // the keyframes' percentages.
    if let Follows::Scroll {
        timeline, range, ..
    } = &m.follows
    {
        return vec![
            ("animation-duration", "auto".into()),
            ("animation-timing-function", "linear".into()),
            ("animation-fill-mode", "both".into()),
            ("animation-timeline", timeline.clone()),
            ("animation-range", range.clone()),
        ];
    }
    let c = &m.clock;
    let Words {
        iter,
        dir,
        fill,
        speed,
    } = words(c);
    if m.reads == Reads::Fixed {
        let mut out = vec![
            (
                "animation-duration",
                format!("{}ms", fmt(f64::from(m.length_ms) / speed)),
            ),
            ("animation-timing-function", "linear".into()),
            (
                "animation-delay",
                match &m.switch {
                    None => format!("{}ms", i64::from(c.delay_ms) + i64::from(m.wait_ms)),
                    Some((ms, by)) => format!(
                        "calc({}ms + var({by}, 0) * {ms}ms)",
                        i64::from(c.delay_ms) + i64::from(m.wait_ms)
                    ),
                },
            ),
            ("animation-iteration-count", iter),
            ("animation-direction", dir.into()),
            ("animation-fill-mode", fill.into()),
        ];
        if c.repeat == Repeat::Hold {
            out.push(("animation-play-state", "paused".into()));
        }
        return out;
    }
    let p = match m.reads {
        Reads::Parent(set) => PASSED[set][0].trim_end_matches("-delay"),
        _ => "--m",
    };
    let mut out = vec![
        (
            "animation-duration",
            format!("calc({}ms / var({p}-speed, {}))", m.length_ms, fmt(speed)),
        ),
        ("animation-timing-function", "linear".into()),
        (
            "animation-delay",
            match (m.wait_ms, &m.switch) {
                (0, None) => format!("var({p}-delay, {}ms)", c.delay_ms),
                (w, None) => format!("calc({w}ms + var({p}-delay, {}ms))", c.delay_ms),
                (0, Some((s, by))) => {
                    format!(
                        "calc(var({by}, 0) * {s}ms + var({p}-delay, {}ms))",
                        c.delay_ms
                    )
                }
                (w, Some((s, by))) => format!(
                    "calc({w}ms + var({by}, 0) * {s}ms + var({p}-delay, {}ms))",
                    c.delay_ms
                ),
            },
        ),
        (
            "animation-iteration-count",
            format!("var({p}-iter, {iter})"),
        ),
        ("animation-direction", format!("var({p}-dir, {dir})")),
        ("animation-fill-mode", format!("var({p}-fill, {fill})")),
    ];
    if matches!(m.reads, Reads::Instance | Reads::Parent(_)) {
        out.push(("animation-play-state", format!("var({p}-play, running)")));
    }
    // A browser that knows no triggers drops it and plays as the page loads.
    out.extend(m.enters.clone().map(|t| ("animation-trigger", t)));
    out
}

/// The `animation-*` declarations of `m` and of the timeline played beside
/// it: each list holds one value per animation, in `animation-name`'s order,
/// since CSS repeats a shorter list from its start.
fn all_decls(m: &Motion) -> Vec<(&'static str, String)> {
    let mine = clock_decls(m);
    let Some(b) = &m.beside else { return mine };
    let theirs = clock_decls(b);
    let mut names: Vec<&'static str> = mine.iter().map(|(n, _)| *n).collect();
    for (n, _) in &theirs {
        if !names.contains(n) {
            names.push(n);
        }
    }
    // A longhand one side leaves out takes its initial value for that side.
    let value = |decls: &[(&'static str, String)], n: &str| {
        decls.iter().find(|(q, _)| *q == n).map_or_else(
            || {
                match n {
                    "animation-timeline" => "auto",
                    "animation-range" => "normal",
                    "animation-delay" => "0s",
                    "animation-iteration-count" => "1",
                    "animation-direction" => "normal",
                    "animation-trigger" => "none",
                    _ => "running",
                }
                .to_string()
            },
            |(_, v)| v.clone(),
        )
    };
    let mut decls: Vec<(&'static str, String)> = names
        .into_iter()
        .map(|n| {
            let a = std::iter::repeat_n(value(&mine, n), m.anims.len());
            let b = std::iter::repeat_n(value(&theirs, n), b.anims.len());
            (n, a.chain(b).collect::<Vec<_>>().join(", "))
        })
        .collect();
    // A pin beside a scroll effect undoes the scroll on top of the effect's
    // move, as the player adds them: a later `translate` animation replaces an
    // earlier one unless it composites by adding.
    if b.anims.iter().any(|a| a.suffix == "pin") {
        let a = std::iter::repeat_n("replace", m.anims.len());
        let b = std::iter::repeat_n("add", b.anims.len());
        decls.push((
            "animation-composition",
            a.chain(b).collect::<Vec<_>>().join(", "),
        ));
    }
    decls
}

/// One animation rule: its selector, the base its keyframes are named from,
/// and what it plays (`None`: nothing, over a rule another variant's wins).
pub(crate) struct Rule {
    pub selector: String,
    pub name: String,
    pub motion: Option<Motion>,
}

/// The named scroll timelines `rules` follow, each once in the order met: what
/// the root they came from brings into scope (`timeline-scope`).
pub(crate) fn scroll_scopes(rules: &[Rule]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for m in rules.iter().filter_map(|r| r.motion.as_ref()) {
        for f in std::iter::once(&m.follows).chain(m.beside.iter().map(|b| &b.follows)) {
            if let Follows::Scroll { scope: Some(n), .. } = f
                && !names.contains(n)
            {
                names.push(n.clone());
            }
        }
    }
    names
}

/// What `rules` play: the custom properties registered, each rule's animations
/// (inside `@media (prefers-reduced-motion: no-preference)` when `wrap`), then
/// the keyframes; `scopes` is each root's class and the named scroll timelines
/// it brings into scope. Every custom property is registered to inherit when
/// `inherit_all`: an animated SVG sets them on a layer's group, and the group's
/// painted elements read them. Empty when no rule plays anything.
pub(crate) fn sheet(
    mut rules: Vec<Rule>,
    scopes: Vec<(String, Vec<String>)>,
    wrap: bool,
    inherit_all: bool,
) -> String {
    if rules.iter().all(|r| r.motion.is_none()) {
        return String::new();
    }
    // Keyframe names are unique in the file: a name met twice takes a suffix.
    let mut taken: Vec<String> = Vec::new();
    for r in &mut rules {
        let Some(m) = &r.motion else { continue };
        let base = r.name.clone();
        let mut n = 1;
        while m
            .all_anims()
            .any(|a| taken.contains(&format!("{}-{}", r.name, a.suffix)))
        {
            n += 1;
            r.name = format!("{base}-{n}");
        }
        taken.extend(m.all_anims().map(|a| format!("{}-{}", r.name, a.suffix)));
    }
    let mut out = String::new();
    let mut registered: Vec<&str> = Vec::new();
    for m in rules.iter().filter_map(|r| r.motion.as_ref()) {
        for a in m.all_anims() {
            // A scroll effect animates CSS's own properties, which take no rule.
            if a.property.starts_with("--") && !registered.contains(&a.property) {
                registered.push(a.property);
            }
        }
    }
    for p in &registered {
        let (syntax, initial) = registration(p);
        // A trim is read by the stroke inside the picture's `<svg>`.
        let inherits = inherit_all || p.starts_with("--m-trim");
        let _ = writeln!(
            out,
            "@property {p} {{\n  syntax: '{syntax}';\n  inherits: {inherits};\n  initial-value: {initial};\n}}"
        );
    }
    let outer = if wrap { "  " } else { "" };
    let scrolled = |r: &Rule| {
        r.motion.as_ref().is_some_and(|m| {
            std::iter::once(&m.follows)
                .chain(m.beside.iter().map(|b| &b.follows))
                .any(|f| matches!(f, Follows::Scroll { .. }))
        })
    };
    let write_rule = |out: &mut String, r: &Rule, indent: &str| {
        let selector = r.selector.replace('\n', &format!("\n{indent}"));
        let _ = writeln!(out, "{indent}{selector} {{");
        let Some(m) = &r.motion else {
            let _ = writeln!(out, "{indent}  animation-name: none;\n{indent}}}");
            return;
        };
        let names: Vec<String> = m
            .all_anims()
            .map(|a| format!("{}-{}", r.name, a.suffix))
            .collect();
        let _ = writeln!(out, "{indent}  animation-name: {};", names.join(", "));
        for (p, v) in all_decls(m) {
            let _ = writeln!(out, "{indent}  {p}: {v};");
        }
        let _ = writeln!(out, "{indent}}}");
    };
    // What reduced motion keeps (`Motion::layout`): its part of a rule is
    // written alone outside the wrap, before the wrapped whole that overrides it.
    let layout_part = |r: &Rule| -> Option<Rule> {
        let m = r.motion.as_ref()?;
        let part = match (m.layout, &m.beside) {
            (true, Some(b)) if b.layout => m.clone(),
            (true, _) => Motion {
                beside: None,
                ..m.clone()
            },
            (false, Some(b)) if b.layout => (**b).clone(),
            _ => return None,
        };
        Some(Rule {
            selector: r.selector.clone(),
            name: r.name.clone(),
            motion: Some(part),
        })
    };
    let only_layout = |r: &Rule| {
        r.motion
            .as_ref()
            .is_some_and(|m| m.layout && m.beside.as_ref().is_none_or(|b| b.layout))
    };
    let wrapped: Vec<&Rule> = rules.iter().filter(|r| !(wrap && only_layout(r))).collect();
    let wrap = wrap && !wrapped.is_empty();
    if wrap || wrapped.len() < rules.len() {
        let pins: Vec<Rule> = rules.iter().filter_map(layout_part).collect();
        if !pins.is_empty() {
            out.push_str("@supports (animation-timeline: scroll()) {\n");
            // The named timelines these parts follow, in scope outside the wrap.
            let named: Vec<&String> = pins
                .iter()
                .filter_map(|r| r.motion.as_ref())
                .flat_map(|m| {
                    std::iter::once(&m.follows).chain(m.beside.iter().map(|b| &b.follows))
                })
                .filter_map(|f| match f {
                    Follows::Scroll { scope: Some(n), .. } => Some(n),
                    _ => None,
                })
                .collect();
            for (class, names) in &scopes {
                let names: Vec<&str> = names
                    .iter()
                    .filter(|n| named.contains(n))
                    .map(String::as_str)
                    .collect();
                if !names.is_empty() {
                    let _ = writeln!(
                        out,
                        "  .{class} {{\n    timeline-scope: {};\n  }}",
                        names.join(", ")
                    );
                }
            }
            for r in &pins {
                write_rule(&mut out, r, "  ");
            }
            out.push_str("}\n");
        }
    }
    if wrap {
        out.push_str("@media (prefers-reduced-motion: no-preference) {\n");
    }
    for r in wrapped.iter().filter(|r| !scrolled(r)) {
        write_rule(&mut out, r, outer);
    }
    // A browser without scroll-driven animations keeps the design.
    if wrapped.iter().any(|r| scrolled(r)) {
        let inner = format!("{outer}  ");
        let _ = writeln!(out, "{outer}@supports (animation-timeline: scroll()) {{");
        for (class, names) in &scopes {
            let _ = writeln!(
                out,
                "{inner}.{class} {{\n{inner}  timeline-scope: {};\n{inner}}}",
                names.join(", ")
            );
        }
        for r in wrapped.iter().filter(|r| scrolled(r)) {
            write_rule(&mut out, r, &inner);
        }
        let _ = writeln!(out, "{outer}}}");
    }
    if wrap {
        out.push_str("}\n");
    }
    for r in &rules {
        let Some(m) = &r.motion else { continue };
        for a in m.all_anims() {
            let _ = write!(
                out,
                "@keyframes {}-{} {{\n{}}}\n",
                r.name, a.suffix, a.frames
            );
        }
    }
    out
}

/// The keyframe suffix for a custom property: the name less its `--m-`, or
/// less its `--` for the timeline around a root keyed by both owners (`p-x`).
pub(crate) fn suffix(property: &'static str) -> &'static str {
    match property.strip_prefix("--m-") {
        Some(s) => s,
        None => property.trim_start_matches("--"),
    }
}

impl Motion {
    /// Its animations, then those of the timeline played beside it.
    fn all_anims(&self) -> impl Iterator<Item = &Anim> {
        self.anims
            .iter()
            .chain(self.beside.iter().flat_map(|b| b.anims.iter()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(property: Property, keys: &[(u32, Value, Ease)]) -> Track {
        Track {
            property,
            keys: keys
                .iter()
                .map(|&(ms, value, ease)| Key { ms, value, ease })
                .collect(),
            by_parent: false,
        }
    }

    /// Keys land at their time over the length, held from 0% to the first and
    /// from the last to 100%; each segment's ease sits on the keyframe it starts.
    ///
    /// flip: `keyframes` leaving out the leading `0%` → fails at "held from 0%".
    #[test]
    fn keys_span_the_timeline_with_their_eases() {
        let n = Value::Number;
        let t = track(
            Property::Y,
            &[
                (200, n(-80.0), Ease::Curve(Easing::EaseOut)),
                (
                    1000,
                    n(0.0),
                    Ease::Steps {
                        count: 4,
                        jump: Jump::Start,
                    },
                ),
                (1600, n(12.5), Ease::default()),
            ],
        );
        let mut notes = Vec::new();
        let f = keyframes(&t, "--m-y", 2400, &mut notes);
        assert!(
            f.contains("  0%, 8.3333% { --m-y: -80px; animation-timing-function: ease-out; }"),
            "held from 0%: {f}"
        );
        assert!(
            f.contains("  41.6667% { --m-y: 0; animation-timing-function: steps(4, jump-start); }"),
            "{f}"
        );
        assert!(f.contains("  66.6667%, 100% { --m-y: 12.5px; }"), "{f}");
        assert!(notes.is_empty(), "{notes:?}");
    }

    /// A spring is a sampled `linear()` from the evaluator: one that settles
    /// before the next key reaches its value at its settle time; one the next
    /// key cuts ends short of 1 and is reported.
    ///
    /// flip: `spring` sampling over the gap instead of `span` → fails at "the
    /// evaluator's progress one stop in".
    #[test]
    fn a_spring_is_a_sampled_linear_cut_at_the_next_key() {
        let spring = Ease::Spring {
            mass: 1.0,
            stiffness: 170.0,
            damping: 26.0,
        };
        let settle = settle_ms(&spring).unwrap();
        let n = Value::Number;
        let long = track(
            Property::X,
            &[(0, n(0.0), spring), (4000, n(100.0), spring)],
        );
        let mut notes = Vec::new();
        let f = keyframes(&long, "--m-x", 4000, &mut notes);
        let line = f.lines().next().unwrap();
        assert!(line.contains("linear(0, "), "{f}");
        assert!(line.ends_with(", 1); }"), "ends settled: {f}");
        // Stops are even over the settle time, each the evaluator's progress.
        let inner = &line[line.find("linear(").unwrap() + 7..line.rfind(')').unwrap()];
        let stops: Vec<&str> = inner.split(", ").collect();
        let at = settle / (stops.len() - 1) as f64;
        assert_eq!(
            stops[1],
            num(segment_progress(&spring, at, 4000.0), 4),
            "the evaluator's progress one stop in: {f}"
        );
        assert!(
            f.contains(&format!("  {} {{ --m-x: 100px; }}", pct(settle, 4000.0))),
            "reaches its value at its settle time: {f}"
        );
        assert!(
            notes[0].starts_with("spring at 0 ms written as linear() with "),
            "{notes:?}"
        );

        let cut = track(Property::X, &[(0, n(0.0), spring), (100, n(100.0), spring)]);
        let mut notes = Vec::new();
        let f = keyframes(&cut, "--m-x", 1000, &mut notes);
        let first = f.lines().next().unwrap();
        assert!(!first.ends_with(", 1); }"), "cut short of 1: {f}");
        assert!(
            notes[0].ends_with("cut at the next key before it settles"),
            "{notes:?}"
        );
    }

    /// Keys past the length never play, as the player leaves them out: the last
    /// key within it holds to the end, a track with none within it writes no
    /// stop, and the report says so.
    ///
    /// flip: `keyframes` heading for the first key past the end → fails at "the
    /// last key within it holds".
    #[test]
    fn keys_past_the_end_never_play() {
        let n = Value::Number;
        let lin = Ease::Curve(Easing::Linear);
        let t = track(
            Property::Opacity,
            &[(0, n(0.0), lin), (300, n(1.0), lin), (1000, n(0.0), lin)],
        );
        let mut notes = Vec::new();
        let f = keyframes(&t, "--m-op", 500, &mut notes);
        assert!(
            f.ends_with("  60%, 100% { --m-op: 1; }\n"),
            "the last key within it holds: {f}"
        );
        assert!(!f.contains("--m-op: 0;\n"), "{f}");
        assert_eq!(notes, ["1 key past the timeline's end never plays"]);

        let all_past = track(
            Property::Opacity,
            &[(1500, n(0.2), lin), (2000, n(1.0), lin)],
        );
        let mut notes = Vec::new();
        let f = keyframes(&all_past, "--m-op", 1000, &mut notes);
        assert_eq!(f, "", "no stop, so the design shows");
        assert_eq!(notes, ["2 keys past the timeline's end never play"]);
    }

    /// A spring on a bounded number stops at its bound, as the evaluator clamps
    /// it: a blur springing to 0 never asks CSS for a negative radius, which
    /// would void the whole `filter`.
    ///
    /// flip: `keyframes` passing no bounds to `spring` → fails at "never past 0".
    #[test]
    fn a_spring_on_a_bounded_number_stops_at_its_bound() {
        let bouncy = Ease::Spring {
            mass: 1.0,
            stiffness: 300.0,
            damping: 8.0,
        };
        let n = Value::Number;
        let item = ItemId::positional(0);
        let t = track(
            Property::Blur(item),
            &[(0, n(8.0), bouncy), (2000, n(0.0), Ease::default())],
        );
        let mut notes = Vec::new();
        let f = keyframes(&t, "--m-blur", 2000, &mut notes);
        let line = f.lines().next().unwrap();
        let inner = &line[line.find("linear(").unwrap() + 7..line.rfind(')').unwrap()];
        let stops: Vec<f64> = inner.split(", ").map(|s| s.parse().unwrap()).collect();
        assert!(stops.iter().all(|p| *p <= 1.0), "never past 0: {line}");
        // The same spring on an offset overshoots, as the evaluator lets it.
        let x = track(
            Property::ShadowX(item),
            &[(0, n(8.0), bouncy), (2000, n(0.0), Ease::default())],
        );
        let f = keyframes(&x, "--m-shadow-x", 2000, &mut notes);
        let line = f.lines().next().unwrap();
        let inner = &line[line.find("linear(").unwrap() + 7..line.rfind(')').unwrap()];
        assert!(
            inner.split(", ").any(|s| s.parse::<f64>().unwrap() > 1.0),
            "the fixture overshoots: {line}"
        );
    }

    /// An overshooting curve on a bounded number stops at its bound, as the
    /// evaluator clamps it: a height eased out-back to 0 never asks CSS for a
    /// negative length, which would void the declaration.
    ///
    /// flip: `keyframes` writing every curve as `cubic-bezier()` → fails at "no
    /// cubic-bezier past 1".
    #[test]
    fn an_overshooting_curve_on_a_bounded_number_stops_at_its_bound() {
        let back = Ease::Curve(Easing::Cubic([0.18, 0.89, 0.32, 1.28]));
        let n = Value::Number;
        let t = track(
            Property::Height,
            &[(0, n(180.0), back), (400, n(0.0), Ease::default())],
        );
        let mut notes = Vec::new();
        let f = keyframes(&t, "--m-h", 400, &mut notes);
        assert!(!f.contains("cubic-bezier"), "no cubic-bezier past 1: {f}");
        let line = f.lines().next().unwrap();
        let inner = &line[line.find("linear(").unwrap() + 7..line.rfind(')').unwrap()];
        let stops: Vec<f64> = inner.split(", ").map(|s| s.parse().unwrap()).collect();
        assert!(stops.iter().all(|p| *p <= 1.0), "never past 0: {line}");
        assert!(
            notes[0].starts_with("curve at 0 ms overshoots"),
            "{notes:?}"
        );
        // The same curve on an offset overshoots, as the evaluator lets it.
        let x = track(
            Property::X,
            &[(0, n(180.0), back), (400, n(0.0), Ease::default())],
        );
        let f = keyframes(&x, "--m-x", 400, &mut notes);
        assert!(f.contains("cubic-bezier(0.18, 0.89, 0.32, 1.28)"), "{f}");
    }

    /// A closed route is written open, its close a line back to the start, so
    /// CSS ends on the closing segment's tangent as the player does rather than
    /// wrapping 100% to the first segment's.
    ///
    /// flip: `css_path` writing `Z` → fails at "no close".
    #[test]
    fn a_closed_route_is_written_open() {
        use mastik_core::kurbo::Shape;
        let square = mastik_core::kurbo::Rect::new(0.0, 0.0, 40.0, 20.0).to_path(0.1);
        assert_eq!(
            css_path(&square),
            "M 0 0 L 40 0 L 40 20 L 0 20 L 0 0",
            "no close"
        );
        let mut back = mastik_core::kurbo::BezPath::new();
        back.move_to((0.0, 0.0));
        back.line_to((10.0, 0.0));
        back.line_to((0.0, 0.0));
        back.close_path();
        assert_eq!(css_path(&back), "M 0 0 L 10 0 L 0 0", "already there");
    }

    /// A clock's `animation-*` words say what the evaluator plays: the fill
    /// mode shows a frame before the run and after it exactly where
    /// `timeline_at` does, the direction starts at the end it starts from, and
    /// the speed is written as a plain factor.
    ///
    /// flip: `words` swapping `backwards` and `forwards` → fails at "before the
    /// run".
    #[test]
    fn a_clocks_words_say_what_the_evaluator_plays() {
        use mastik_core::motion::Ends;
        use mastik_core::motion::eval::{At, timeline_at};
        for ends in [Ends::Design, Ends::First, Ends::Last, Ends::Both] {
            let c = Clock {
                delay_ms: 100,
                repeat: Repeat::Once,
                direction: Direction::Normal,
                speed: 1.0,
                ends,
            };
            let fill = words(&c).fill;
            let before = matches!(timeline_at(&c, 1000.0, 50.0), At::Ms(_));
            let after = matches!(timeline_at(&c, 1000.0, 5000.0), At::Ms(_));
            assert_eq!(
                before,
                matches!(fill, "backwards" | "both"),
                "before the run: {ends:?} is {fill}"
            );
            assert_eq!(
                after,
                matches!(fill, "forwards" | "both"),
                "after the run: {ends:?} is {fill}"
            );
        }
        for direction in [
            Direction::Normal,
            Direction::Reverse,
            Direction::Alternate,
            Direction::AlternateReverse,
        ] {
            let c = Clock {
                delay_ms: 0,
                repeat: Repeat::Forever,
                direction,
                speed: 2.0,
                ends: Ends::Both,
            };
            let w = words(&c);
            let from_end = matches!(timeline_at(&c, 1000.0, 10.0), At::Ms(t) if t > 500.0);
            assert_eq!(
                from_end,
                w.dir.starts_with("reverse") || w.dir == "alternate-reverse",
                "{direction:?} is {}",
                w.dir
            );
            assert_eq!(fmt(w.speed), "2");
        }
    }
}
