//! A screen's keyframe timeline as CSS (`docs/design/motion.md`, *Export*), and
//! the main's timeline each instance on it plays on its own clock, which the
//! instance's rule sets as the `--m-*` properties its inside reads. In React
//! and Vue each component's file holds its variants' timelines, a variant's
//! under the root class it wears there or under its interaction state's
//! selectors, and the use sets the clock.
//!
//! The keyframes, clocks and stylesheet are [`crate::css_motion`]'s, which the
//! animated SVG shares; this module places them on the walk's elements.

use super::css::{self, px};
use super::dom::{Alt, Child, Classes, Element, When};
use crate::css_motion::{self, Rule, spring, timing};
pub(crate) use crate::css_motion::{
    Anim, BLUR_PROPS, Follows, Motion, Reads, TRIM_END, TRIM_START, all_shown, css_path,
    custom_property, enters_value, instance_clock, keyframes, parent_clock, parent_property,
    passed_set, percent, property_word, scope, stagger_ms, suffix, trigger_on, trim_blocker,
    value_props, visibility_fold,
};
use crate::svg::fmt;
use mastik_core::kurbo::{Affine, Point, Vec2};
use mastik_core::motion::eval::settle_ms;
use mastik_core::motion::{Drive, Ease, Property, Start};
use mastik_core::prototype::{Action, Timing, Transition, TransitionKind};
use mastik_core::{Document, Keyed, Node, NodeId, component};

impl Follows {
    /// What `drive` follows for a layer in a timeline: `main` when the owner is
    /// a main, whose scroll is each use's nearest scroller and whose view is
    /// the use's own, by that main's name. `named` gives a frame's scroll
    /// timeline its name and axis, or `None` when that frame is gone or does
    /// not scroll.
    pub(crate) fn of(
        doc: &Document,
        drive: Drive,
        main: Option<NodeId>,
        named: impl Fn(NodeId) -> Option<(String, &'static str)>,
    ) -> Option<Follows> {
        // Units on both ends, a zero included: a range reads as two offsets.
        let px = |from: f64, to: f64| format!("{}px {}px", fmt(from), fmt(to));
        Some(match drive {
            Drive::Time => Follows::Time,
            Drive::Scroll {
                frame: None,
                from,
                to,
            } => Follows::Scroll {
                // A main's reads the scroller above each use, which the use
                // names as `--m-scroll` (`use_scroller`).
                timeline: match main {
                    Some(_) => "var(--m-scroll, scroll(nearest block))".into(),
                    None => "scroll(root block)".into(),
                },
                range: px(from, to),
                scope: None,
            },
            Drive::Scroll {
                frame: Some(f),
                from,
                to,
            } => {
                let (name, _) = named(f)?;
                Follows::Scroll {
                    timeline: name.clone(),
                    range: px(from, to),
                    scope: Some(name),
                }
            }
            Drive::View(r) => Follows::Scroll {
                timeline: view_timeline_name(doc, main?),
                range: format!("{0} 0% {0} 100%", r.css()),
                scope: None,
            },
        })
    }
}

/// The view timeline an in-view main's root names, which the layers inside it
/// read: `--m-view-`, the main's name and its id. One name per main, so the
/// tracks an in-view root nested in another use takes from that use's
/// timeline read the outer name, not the one its own element declares.
pub(crate) fn view_timeline_name(doc: &Document, main: NodeId) -> String {
    let slug = doc
        .get(main)
        .map_or_else(String::new, |n| super::dom::slug(n.name()));
    let serial = main.to_wire().replace(':', "-");
    format!("--m-view-{slug}-{serial}")
}

/// Whether any timeline or use in `doc` starts on entering the view.
pub(crate) fn any_enters(doc: &Document) -> bool {
    doc.node_ids().filter_map(|id| doc.get(id)).any(|n| {
        n.clock().start == Some(Start::InView)
            || n.timeline().is_some_and(|t| t.start == Start::InView)
    })
}

/// The trigger the root of `main` names for its timeline to start on entering the
/// view: `None` when no timeline of its set, nor any use of one, starts so. Named
/// for the one variant, as [`view_timeline_name`] is: a variant may hold a sibling
/// but never itself, so no root inside it takes the name over.
pub(crate) fn trigger_name(doc: &Document, main: NodeId) -> Option<String> {
    let set = mastik_core::variant::set_of(doc, main);
    let mains = set.map_or_else(|| vec![main], |s| mastik_core::variant::variants(doc, s));
    let starts = |m: &NodeId| {
        doc.get(*m)
            .and_then(Node::timeline)
            .is_some_and(|t| t.drive.is_time() && t.start == Start::InView)
    };
    let used = || {
        doc.node_ids().any(|id| {
            doc.get(id)
                .is_some_and(|n| n.clock().start == Some(Start::InView))
                && component::main_of(doc, id).is_some_and(|m| mains.contains(&m))
        })
    };
    if !mains.iter().any(starts) && !used() {
        return None;
    }
    named_trigger(doc, main)
}

/// The second trigger the root of a variant names in its component's file: the
/// set's, which a use that starts on entering the view asks for, since it may show
/// any variant. `None` for a main in no set, whose own name serves.
pub(crate) fn set_trigger_name(doc: &Document, main: NodeId) -> Option<String> {
    named_trigger(doc, mastik_core::variant::set_of(doc, main)?)
}

fn named_trigger(doc: &Document, of: NodeId) -> Option<String> {
    let of = doc.get(of)?;
    let serial = of.id().to_wire().replace(':', "-");
    Some(format!(
        "--m-enter-{}-{serial}",
        super::dom::slug(of.name())
    ))
}

/// The scroller an instance root's main timeline follows when that timeline
/// follows the scroll, as the player picks it: the nearest scrolling frame
/// above the use, `Some(None)` for the page's own scroll. `None` when neither
/// the main nor a use inside it with no scroller between follows the scroll
/// ([`needs_scroller`]), or when a main encloses the use before any scroller
/// does, so the use inherits the `--m-scroll` its enclosing use sets.
pub(crate) fn use_scroller(doc: &Document, root: NodeId) -> Option<Option<NodeId>> {
    if component::instance_root(doc, root) != Some(root) {
        return None;
    }
    let main = component::main_of(doc, root)?;
    if !needs_scroller(doc, main, 0) {
        return None;
    }
    for n in doc.ancestors(root).filter_map(|a| doc.get(a)) {
        if n.component() {
            return None;
        }
        if n.play().scroll != mastik_core::prototype::ScrollAxis::None {
            return Some(Some(n.id()));
        }
    }
    Some(None)
}

/// Whether a use of `main` must name a scroller for what it holds: `main`'s
/// timeline follows the scroll, or a use inside it with no scrolling frame
/// between holds such a main, since that inner use inherits the name rather
/// than setting one. `depth` stops a nesting deeper than any real document.
fn needs_scroller(doc: &Document, main: NodeId, depth: usize) -> bool {
    let Some(n) = doc.get(main) else {
        return false;
    };
    if n.timeline()
        .is_some_and(|t| matches!(t.drive, Drive::Scroll { .. }))
    {
        return true;
    }
    if depth > 32 {
        return false;
    }
    let mut stack: Vec<NodeId> = n.children().to_vec();
    while let Some(id) = stack.pop() {
        let Some(c) = doc.get(id) else { continue };
        if component::instance_root(doc, id) == Some(id)
            && component::main_of(doc, id).is_some_and(|m| needs_scroller(doc, m, depth + 1))
        {
            return true;
        }
        if c.play().scroll == mastik_core::prototype::ScrollAxis::None {
            stack.extend_from_slice(c.children());
        }
    }
    false
}

/// The name a scrolling frame's scroll timeline takes: `--m-` and the frame's
/// name, with its id so two frames of one name keep theirs.
pub(crate) fn scroll_timeline_name(doc: &Document, frame: NodeId) -> Option<String> {
    let n = doc.get(frame)?;
    let slug = super::dom::slug(n.name());
    let serial = frame.to_wire().replace(':', "-");
    Some(format!("--m-{slug}-{serial}"))
}

/// A keyed element's transform split the way the custom properties compose with
/// it: CSS's `translate`, then `rotate` and `scale` about `origin`, then the
/// static `transform` (`rest`, skew and flip), as `motion::compose` orders them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Split {
    /// `transform-origin`, from the element's top-left: the layer's pivot.
    pub origin: Point,
    /// Added to `translate`, so moving the origin to the pivot leaves the
    /// design where it was.
    pub shift: Vec2,
    /// The design's rotation, in degrees.
    pub degrees: f64,
    pub rest: Affine,
}

/// The split of a box the walk placed with linear transform `linear` turning
/// about `center`, its top-left at `top_left`, all in the layer's own space.
pub(super) fn split_box(linear: Affine, center: Point, top_left: Point, pivot: Point) -> Split {
    let angle = mastik_core::build::Orientation::of(linear).angle;
    let off = pivot - center;
    Split {
        origin: (pivot - top_left).to_point(),
        shift: (linear * off.to_point()).to_vec2() - off,
        degrees: angle.to_degrees(),
        rest: Affine::rotate(-angle) * linear,
    }
}

/// The split of a picture drawn by `to_parent` (its own pixels into the parent
/// element, its origin at its top-left) whose pixels map into the layer's space
/// by `to_layer`.
pub(super) fn split_picture(to_parent: Affine, to_layer: Affine, pivot: Point) -> Split {
    let at = to_layer.inverse() * pivot;
    let local = to_parent * to_layer.inverse();
    let angle = mastik_core::build::Orientation::of(local).angle;
    Split {
        origin: at,
        shift: (to_parent * at) - at,
        degrees: angle.to_degrees(),
        rest: Affine::rotate(-angle) * css::linear(to_parent),
    }
}

/// `terms` joined by `op` in one `calc()`, or the one term, or `none`.
fn joined(terms: Vec<String>, op: &str, none: &str) -> String {
    match terms.len() {
        0 => none.into(),
        1 => terms.into_iter().next().expect("one"),
        _ => format!("calc({})", terms.join(op)),
    }
}

/// One axis of `translate`: the terms the walk wrote, the split's shift and
/// each owner's custom property, summed.
fn axis(existing: Option<&str>, shift: f64, vars: &[&str]) -> String {
    let mut terms: Vec<String> = Vec::new();
    if let Some(e) = existing.filter(|e| *e != "0") {
        terms.push(e.to_string());
    }
    let s = px(shift);
    if s != "0" {
        terms.push(s);
    }
    for v in vars {
        terms.push(format!("var({v}, 0px)"));
    }
    joined(terms, " + ", "0")
}

/// Writes `el`'s transform for its tracks: the split (when rotation or scale is
/// keyed) into `transform-origin`, `rotate`, `scale` and what is left in
/// `transform`, and every offset into `translate`. `has` names the properties
/// its `--m-*` tracks key and `parent` those the timeline around a root keyed
/// by both owners keys through `--p-*`: offsets and turns add, scales multiply,
/// as `Pose::combine` composes them.
pub(super) fn write_transform(
    el: &mut Element,
    split: Option<Split>,
    has: impl Fn(Property) -> bool,
    parent: impl Fn(Property) -> bool,
) {
    let vars = |p: Property| -> Vec<&'static str> {
        let mut out = Vec::new();
        if parent(p) {
            out.extend(parent_property(p));
        }
        if has(p) {
            out.extend(custom_property(p));
        }
        out
    };
    let shift = split.map_or(Vec2::ZERO, |s| s.shift);
    if let Some(s) = split {
        el.set(
            "transform-origin",
            format!("{} {}", px(s.origin.x), px(s.origin.y)),
        );
        let deg = fmt(s.degrees);
        let mut turns: Vec<String> = Vec::new();
        if deg != "0" {
            turns.push(format!("{deg}deg"));
        }
        for v in vars(Property::Rotation) {
            turns.push(format!("var({v}, 0deg)"));
        }
        if !turns.is_empty() {
            el.set("rotate", joined(turns, " + ", "0deg"));
        }
        let (sx, sy) = (vars(Property::ScaleX), vars(Property::ScaleY));
        if !sx.is_empty() || !sy.is_empty() {
            let f = |vs: Vec<&str>| {
                let factors = vs.iter().map(|v| format!("var({v}, 1)")).collect();
                joined(factors, " * ", "1")
            };
            el.set("scale", format!("{} {}", f(sx), f(sy)));
        }
        el.style.retain(|(p, _)| *p != "transform");
        // Taking a rotation off leaves rounding behind, which is no skew or flip.
        let plain = s
            .rest
            .as_coeffs()
            .iter()
            .zip(Affine::IDENTITY.as_coeffs())
            .all(|(a, b)| (a - b).abs() < 1e-9);
        if let Some(m) = css::matrix(s.rest).filter(|_| !plain) {
            el.set("transform", m);
        }
    }
    let existing = el
        .style
        .iter()
        .find(|(p, _)| *p == "translate")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let mut parts = existing.split_whitespace();
    let (ex, ey) = (parts.next(), parts.next());
    let x = axis(ex, shift.x, &vars(Property::X));
    let y = axis(ey, shift.y, &vars(Property::Y));
    if x != "0" || y != "0" {
        el.set("translate", format!("{x} {y}"));
    } else {
        el.style.retain(|(p, _)| *p != "translate");
    }
}

/// The timing a *Change state* into a variant of `set` animates with: the
/// first such action's that is not instant, by its holder's id, and whether
/// another animates with other timing. `None` when every switch is instant,
/// as the player shows them.
pub(super) fn state_transition(doc: &Document, set: NodeId) -> Option<(Timing, bool)> {
    let timings: Vec<Timing> = change_states(doc)
        .into_iter()
        .filter(|(_, to, t)| {
            t.kind != TransitionKind::Instant && mastik_core::variant::set_of(doc, *to) == Some(set)
        })
        .map(|(_, _, t)| t.timing)
        .collect();
    let first = *timings.first()?;
    Some((first, timings.iter().any(|t| *t != first)))
}

/// Every *Change state* in the document, conditional branches included, as
/// its instance, the variant main it switches to and its transition, by its
/// holder's id.
fn change_states(doc: &Document) -> Vec<(NodeId, NodeId, Transition)> {
    fn gather(list: &[Keyed<Action>], out: &mut Vec<(NodeId, NodeId, Transition)>) {
        for a in list {
            match &**a {
                Action::ChangeState {
                    instance,
                    to,
                    transition,
                } => out.push((*instance, *to, *transition)),
                Action::Conditional {
                    branches,
                    otherwise,
                } => {
                    for b in branches {
                        gather(&b.actions, out);
                    }
                    gather(otherwise, out);
                }
                _ => {}
            }
        }
    }
    let mut holders: Vec<NodeId> = doc.node_ids().collect();
    holders.sort();
    let mut out = Vec::new();
    for id in holders {
        for r in doc.get(id).map(Node::reactions).unwrap_or_default() {
            gather(&r.actions, &mut out);
        }
    }
    out
}

/// What plain HTML, which has no script to switch an instance's variant,
/// leaves out: each variant with a timeline that a *Change state* switches an
/// instance under `origins` to and no instance there shows.
pub(super) fn unswitched(doc: &Document, origins: &[NodeId]) -> Vec<String> {
    let under = mastik_core::build::subtree_nodes(doc, origins);
    let shown = |main: NodeId| {
        under.iter().any(|x| {
            component::instance_root(doc, *x) == Some(*x)
                && component::main_of(doc, *x) == Some(main)
        })
    };
    let mut out = Vec::new();
    for (instance, to, _) in change_states(doc) {
        let keyed = mastik_core::build::subtree_nodes(doc, &[to])
            .into_iter()
            .any(|x| doc.get(x).is_some_and(|n| !n.tracks().is_empty()));
        if !under.contains(&instance) || !keyed || shown(to) {
            continue;
        }
        let Some(main) = doc.get(to) else { continue };
        let set = mastik_core::variant::set_of(doc, to)
            .and_then(|s| doc.get(s))
            .map_or_else(|| main.name().to_string(), |s| s.name().to_string());
        let line = format!(
            "{set}: {} is reached only by Change state; its timeline is left out of plain HTML",
            main.variant().join(", ")
        );
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// `timing` as a CSS transition's length in ms and its timing function; a
/// spring is its settle time and a sampled `linear()`.
pub(super) fn transition_timing(timing: &Timing) -> (u32, String) {
    match *timing {
        Timing::Ease { curve, ms } => (
            ms,
            self::timing(&Ease::Curve(curve)).unwrap_or_else(|| "linear".into()),
        ),
        Timing::Spring {
            mass,
            stiffness,
            damping,
        } => {
            let ease = Ease::Spring {
                mass,
                stiffness,
                damping,
            };
            let settle = settle_ms(&ease).unwrap_or(0.0);
            (settle.round() as u32, spring(&ease, settle, settle, None).0)
        }
    }
}

/// Writes CSS transitions over a set's merged tree `el` for a switch of
/// `ms` with timing function `ease`: on every rule of each element, the
/// properties its variants' rules set differently; and an element only some
/// variants draw fades in from `@starting-style`'s `opacity: 0`, its
/// `display` switched through `transition-behavior: allow-discrete`.
pub(super) fn write_transitions(el: &mut Element, ms: u32, ease: &str) {
    let mut props: Vec<&'static str> = Vec::new();
    let rules: Vec<&Vec<(&'static str, String)>> = std::iter::once(&el.style)
        .chain(el.alts.iter().map(|a| &a.style))
        .collect();
    for style in &rules {
        for (p, v) in style.iter() {
            let moved = rules
                .iter()
                .any(|o| !o.iter().any(|(q, w)| q == p && w == v));
            // A property a timeline drives, or the split it rides on, is the
            // animation's to move.
            let keyed = rules.iter().any(|o| {
                o.iter()
                    .any(|(q, w)| q == p && (w.contains("var(--m-") || *q == "transform-origin"))
            });
            let own = keyed
                || p.starts_with("--")
                || p.starts_with("animation")
                || p.starts_with("transition")
                || *p == "display";
            if moved && !own && !props.contains(p) {
                props.push(p);
            }
        }
    }
    let fades = el.shown_when.is_some();
    if fades {
        for p in ["opacity", "display"] {
            if !props.contains(&p) {
                props.push(p);
            }
        }
        el.starting = vec![("opacity", "0".into())];
    }
    if !props.is_empty() {
        let value = props
            .iter()
            .map(|p| format!("{p} {ms}ms {ease}"))
            .collect::<Vec<_>>()
            .join(", ");
        for style in std::iter::once(&mut el.style).chain(el.alts.iter_mut().map(|a| &mut a.style))
        {
            style.retain(|(p, _)| !p.starts_with("transition"));
            style.push(("transition", value.clone()));
            if fades {
                style.push(("transition-behavior", "allow-discrete".into()));
            }
        }
    }
    for c in &mut el.children {
        if let Child::Element(e) = c {
            write_transitions(e, ms, ease);
        }
    }
}

/// Give each variant of a set's merged tree `one` whose motion differs from
/// another's wearing the same root class a root class of its own, so a rule
/// naming the root's class reaches only the variants that play it. `joined` is
/// every variant the merged tree draws.
pub(super) fn split_roots(one: &mut Element, joined: &[When], classes: &mut Classes) {
    let signature = |one: &Element, w: &When| {
        let mut sig = Vec::new();
        one.each(&mut |e| sig.push(format!("{:?}", e.motion_under(w))));
        sig
    };
    // The variants by the root class they wear, in the order met.
    let mut groups: Vec<(String, Vec<&When>)> = Vec::new();
    for w in joined {
        let class = one.class_under(w).to_string();
        match groups.iter_mut().find(|(c, _)| *c == class) {
            Some((_, g)) => g.push(w),
            None => groups.push((class, vec![w])),
        }
    }
    for (base, members) in groups {
        // The default keeps the class, as it wears it with no condition.
        let keeper = members.iter().position(|w| w.is_empty()).unwrap_or(0);
        let kept = signature(one, members[keeper]);
        let mut apart: Vec<(Vec<String>, Vec<When>)> = Vec::new();
        for w in &members {
            let sig = signature(one, w);
            if sig == kept {
                continue;
            }
            match apart.iter_mut().find(|(s, _)| *s == sig) {
                Some((_, ws)) => ws.push((*w).clone()),
                None => apart.push((sig, vec![(*w).clone()])),
            }
        }
        for (_, whens) in apart {
            let style = match one.alts.iter().position(|a| a.when.contains(&whens[0])) {
                Some(i) => {
                    one.alts[i].when.retain(|x| !whens.contains(x));
                    one.alts[i].style.clone()
                }
                None => one.style.clone(),
            };
            let class = classes.mint(&base, "layer");
            one.alts.push(Alt {
                when: whens,
                class,
                style,
            });
        }
    }
}

/// The rules of `el` and its subtree, under the tree's `root`, `depth` levels
/// below it.
fn rules_of(root: &Element, el: &Element, depth: usize, out: &mut Vec<Rule>) {
    let own = |class: &str| match el.instance.is_some() {
        true => format!(".{class}.{class}"),
        false => format!(".{class}"),
    };
    if let Some(m) = &el.motion {
        // A variant with no motion of its own plays the default's, under
        // whichever class it wears; a class worn only by variants with motion
        // of their own is left to their rules, written after.
        let mut selectors = vec![own(&el.class)];
        for a in &el.alts {
            let defaults = a
                .when
                .iter()
                .any(|w| !el.motion_alts.iter().any(|(ws, _)| ws.contains(w)));
            let s = own(&a.class);
            if defaults && !selectors.contains(&s) {
                selectors.push(s);
            }
        }
        out.push(Rule {
            selector: selectors.join(",\n"),
            name: el.class.clone(),
            motion: Some((**m).clone()),
        });
    }
    for (whens, m) in &el.motion_alts {
        let mut selectors: Vec<String> = Vec::new();
        let mut name = String::new();
        for w in whens {
            let (r, e) = (root.class_under(w), el.class_under(w));
            let (selector, n) = match depth {
                0 => (own(r), r.to_string()),
                _ => (format!(".{r} {}", own(e)), format!("{r}-{e}")),
            };
            if name.is_empty() {
                name = n;
            }
            if !selectors.contains(&selector) {
                selectors.push(selector);
            }
        }
        out.push(Rule {
            selector: selectors.join(",\n"),
            name,
            motion: m.as_deref().cloned(),
        });
    }
    for c in &el.children {
        if let Child::Element(e) = c {
            rules_of(root, e, depth + 1, out);
        }
    }
}

/// The motion of every element under `roots`: the custom properties
/// registered, each element's animations (inside `@media
/// (prefers-reduced-motion: no-preference)` when `wrap`), then the keyframes.
/// Empty when nothing under them moves.
pub(crate) fn stylesheet<'a>(roots: impl IntoIterator<Item = &'a Element>, wrap: bool) -> String {
    let mut rules: Vec<Rule> = Vec::new();
    // Each root bringing its frames' named scroll timelines into scope.
    let mut scopes: Vec<(String, Vec<String>)> = Vec::new();
    for root in roots {
        let first = rules.len();
        rules_of(root, root, 0, &mut rules);
        let names = css_motion::scroll_scopes(&rules[first..]);
        if !names.is_empty() {
            scopes.push((root.class.clone(), names));
        }
        // An interaction state's timeline plays under the state's selector.
        for r in root.state_rules() {
            let Some(m) = &r.state.motion else { continue };
            let state = super::dom::slug(&r.state.value);
            rules.push(Rule {
                selector: r.selector.clone(),
                name: match r.at_root {
                    true => format!("{}-{state}", r.root),
                    false => format!("{}-{state}-{}", r.root, r.class),
                },
                motion: m.as_deref().cloned(),
            });
        }
    }
    css_motion::sheet(rules, scopes, wrap, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::build::skew_x;
    use mastik_core::motion::{Pose, Timeline, compose};

    /// Where CSS puts the element point `u`: placed at `at`, then `translate`,
    /// `rotate` and `scale` about the origin, then `transform`, the pose's
    /// offsets added as the custom properties add them.
    fn css_point(at: Vec2, s: &Split, pose: &Pose, u: Point) -> Point {
        let o = s.origin.to_vec2();
        let m = Affine::translate(at + o + s.shift + pose.offset)
            * Affine::rotate((s.degrees + pose.rotation).to_radians())
            * Affine::scale_non_uniform(pose.scale.x, pose.scale.y)
            * s.rest
            * Affine::translate(-o);
        m * u
    }

    fn turned() -> (Affine, Point, Pose) {
        let design =
            Affine::translate((120.0, 64.0)) * Affine::rotate(0.4) * skew_x(0.3) * Affine::FLIP_X;
        let pose = Pose {
            offset: Vec2::new(7.0, -3.0),
            rotation: 385.0,
            scale: Vec2::new(1.5, 0.8),
            ..Pose::default()
        };
        (design, Point::new(10.0, 30.0), pose)
    }

    /// A box turned about its centre, split about the pivot, lands every point
    /// where `motion::compose` puts it, for a box whose corner is not the origin.
    ///
    /// flip: `split_box`'s shift as `off - linear * off` → fails at the
    /// composed point.
    #[test]
    fn a_split_box_composes_as_the_evaluator_does() {
        let (design, pivot, pose) = turned();
        for bx in [
            mastik_core::kurbo::Rect::new(0.0, 0.0, 80.0, 40.0),
            mastik_core::kurbo::Rect::new(-10.0, -5.0, 70.0, 35.0),
        ] {
            let (center, top_left) = (bx.center(), bx.origin());
            // The walk's placement: turned about the centre, it draws the design.
            let at = (design * center).to_vec2() - (center - top_left);
            let s = split_box(css::linear(design), center, top_left, pivot);
            for p in [
                Point::new(0.0, 0.0),
                Point::new(80.0, 40.0),
                Point::new(13.0, -7.0),
            ] {
                let want = compose(design, pivot, &pose) * p;
                let got = css_point(at, &s, &pose, p - top_left.to_vec2());
                assert!(
                    (want - got).hypot() < 1e-9,
                    "the composed point: {want:?} {got:?}"
                );
                // At rest the split draws the design.
                let rest = css_point(at, &s, &Pose::default(), p - top_left.to_vec2());
                assert!((design * p - rest).hypot() < 1e-9);
            }
        }
    }

    /// A picture placed by a whole matrix, split about the pivot, composes as
    /// the evaluator does.
    ///
    /// flip: `split_picture`'s origin as the pivot itself, not taken into the
    /// picture's pixels → fails at the composed point.
    #[test]
    fn a_split_picture_composes_as_the_evaluator_does() {
        let (design, pivot, pose) = turned();
        let to_layer = Affine::translate((-5.0, -2.0)) * Affine::rotate(-0.2);
        let s = split_picture(design * to_layer, to_layer, pivot);
        for p in [
            Point::new(0.0, 0.0),
            Point::new(80.0, 40.0),
            Point::new(13.0, -7.0),
        ] {
            let want = compose(design, pivot, &pose) * p;
            let got = css_point(Vec2::ZERO, &s, &pose, to_layer.inverse() * p);
            assert!(
                (want - got).hypot() < 1e-9,
                "the composed point: {want:?} {got:?}"
            );
        }
    }

    /// Two variants wearing one root class but playing different timelines are
    /// split, so the variant's rule names a root class only it wears; a variant
    /// playing nothing where the first tree plays writes `animation-name: none`.
    ///
    /// flip: `split_roots` keeping every variant on its shared class → fails
    /// at "a class of its own".
    #[test]
    fn variants_playing_apart_wear_root_classes_of_their_own() {
        let when = |v: &str| vec![("state".to_string(), v.to_string())];
        let motion = |ms| Motion {
            length_ms: ms,
            clock: Timeline::default().clock(),
            anims: vec![Anim {
                suffix: "y",
                property: "--m-y",
                frames: "  0%, 100% { --m-y: 0; }\n".into(),
            }],
            reads: Reads::Instance,
            wait_ms: 0,
            switch: None,
            beside: None,
            enters: None,
            follows: Follows::Time,
            layout: false,
        };
        let mut dot = Element::new("div", "dot".into());
        dot.motion = Some(Box::new(motion(500)));
        dot.motion_alts = vec![
            (vec![when("Busy")], Some(Box::new(motion(900)))),
            (vec![when("Off")], None),
        ];
        let mut root = Element::new("div", "card".into());
        root.children.push(Child::Element(Box::new(dot)));
        let joined = [Vec::new(), when("Busy"), when("Off")];
        let taken = ["card".to_string(), "dot".to_string()];
        split_roots(&mut root, &joined, &mut Classes::reserving(&taken));
        assert_eq!(
            root.class_under(&when("Busy")),
            "card-2",
            "a class of its own"
        );
        assert_eq!(root.class_under(&when("Off")), "card-3");
        assert_eq!(root.class_under(&Vec::new()), "card");
        let css = stylesheet([&root], false);
        assert!(css.contains(".dot {\n  animation-name: dot-y;"), "{css}");
        assert!(
            css.contains(
                ".card-2 .dot {\n  animation-name: card-2-dot-y;\n  animation-duration: calc(900ms"
            ),
            "{css}"
        );
        assert!(
            css.contains(".card-3 .dot {\n  animation-name: none;\n}"),
            "{css}"
        );
    }
}
