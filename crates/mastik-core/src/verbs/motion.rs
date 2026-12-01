//! The verbs over motion (`docs/design/motion.md`): an owner's timeline settings,
//! one track of a layer, and an instance's clock. Each reads the shapes the
//! snapshot's `motion` answers in, so what an agent reads it writes back as it was.
//!
//! The stored design is the timeline at its design time, and these verbs keep it
//! so by refusing what would break it rather than moving the design: that move
//! needs the evaluator, which lives in `mastik_play`.

use super::{Args, Ctx, Done, VerbError, loose, settle};
use crate::document::Document;
use crate::id::NodeId;
use crate::item::Keyed;
use crate::keying::{self, Refusal};
use crate::motion::{
    Direction, Ends, InstanceClock, Key, Property, Repeat, Snap, Start, Timeline, Track, Value,
};
use crate::op::Operation;
use serde::{Deserialize, Deserializer};
use serde_json::Value as Json;

/// A field a patch may leave out (keep it), write `null` (back to its default)
/// or give.
fn patched<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// `set_timeline`'s `timeline`: the settings it gives, each `null` for a new
/// timeline's.
#[derive(Deserialize)]
struct TimelineIn {
    #[serde(default, deserialize_with = "patched")]
    length_ms: Option<Option<u32>>,
    #[serde(default, deserialize_with = "patched")]
    design_ms: Option<Option<u32>>,
    #[serde(default, deserialize_with = "patched")]
    snap: Option<Option<Snap>>,
    #[serde(default, deserialize_with = "patched")]
    repeat: Option<Option<Repeat>>,
    #[serde(default, deserialize_with = "patched")]
    direction: Option<Option<Direction>>,
    #[serde(default, deserialize_with = "patched")]
    start: Option<Option<Start>>,
}

/// `set_instance_motion`'s `clock`: the settings it gives, each `null` to follow
/// the timeline's own.
#[derive(Deserialize)]
struct ClockIn {
    #[serde(default, deserialize_with = "patched")]
    start: Option<Option<Start>>,
    #[serde(default, deserialize_with = "patched")]
    delay_ms: Option<Option<i32>>,
    #[serde(default, deserialize_with = "patched")]
    repeat: Option<Option<Repeat>>,
    #[serde(default, deserialize_with = "patched")]
    direction: Option<Option<Direction>>,
    #[serde(default, deserialize_with = "patched")]
    speed: Option<Option<f64>>,
    #[serde(default, deserialize_with = "patched")]
    ends: Option<Option<Ends>>,
}

/// `field` of a patch over `own`: kept when left out, `fallback` when `null`.
fn over<T: Copy>(own: T, field: Option<Option<T>>, fallback: T) -> T {
    match field {
        None => own,
        Some(None) => fallback,
        Some(Some(v)) => v,
    }
}

/// A repeat written as a count, `3`, read as `{"Times": 3}`.
fn loosen_repeat(v: &mut Json) {
    if let Some(Json::Number(n)) = v.get("repeat") {
        let n = n.clone();
        v["repeat"] = serde_json::json!({ "Times": n });
    }
}

/// `v` read as a timeline patch, its words put right; nulls kept.
pub(super) fn timeline_patch(v: &Json) -> Result<Json, String> {
    let mut v = v.clone();
    loosen_repeat(&mut v);
    settle::<TimelineIn>("Timeline", v)
}

/// `v` read as a clock patch, its words put right; nulls kept.
pub(super) fn clock_patch(v: &Json) -> Result<Json, String> {
    let mut v = v.clone();
    loosen_repeat(&mut v);
    settle::<ClockIn>("InstanceClock", v)
}

/// `v` read as one track's keys, in the snapshot's shape or the short forms: a
/// value as a number or a `"#rrggbb"` colour, an ease as a curve's name
/// (`"EaseOut"`), `{"Cubic": [x1, y1, x2, y2]}` or `"Hold"`, and a `Steps` ease
/// without its `jump` jumping at the end.
pub(super) fn keys_in(v: &Json) -> Result<Json, String> {
    let mut v = v.clone();
    let Json::Array(keys) = &mut v else {
        return Err("expected a list of keys, each `{\"ms\", \"value\", \"ease\"}`".into());
    };
    for key in keys.iter_mut() {
        let Json::Object(key) = key else { continue };
        match key.get("value") {
            Some(Json::Number(n)) => {
                let n = n.clone();
                key.insert("value".into(), serde_json::json!({ "Number": n }));
            }
            Some(Json::String(s)) => {
                let s = s.clone();
                key.insert("value".into(), serde_json::json!({ "Color": s }));
            }
            _ => {}
        }
        if let Some(ease) = key.get_mut("ease") {
            loosen_ease(ease);
        }
    }
    loose::loosen_strict("keys", &mut v)?;
    settle::<Vec<Key>>("[Key]", v)
}

/// An ease in a short form, in its own shape.
fn loosen_ease(ease: &mut Json) {
    let steps =
        |count: Json, jump: Json| serde_json::json!({ "Steps": { "count": count, "jump": jump } });
    let read = match ease.take() {
        Json::String(s) if s.eq_ignore_ascii_case("hold") => steps(1.into(), "End".into()),
        Json::String(s) => serde_json::json!({ "Curve": s }),
        Json::Object(map) if map.len() == 1 && map.contains_key("Cubic") => {
            serde_json::json!({ "Curve": Json::Object(map) })
        }
        Json::Object(mut map) => {
            if let Some(Json::Object(s)) = map.get_mut("Steps")
                && !s.contains_key("jump")
            {
                s.insert("jump".into(), "End".into());
            }
            Json::Object(map)
        }
        other => other,
    };
    *ease = read;
}

/// `v` read as a track's property, its word put right.
pub(super) fn property_in(v: &Json) -> Result<Json, String> {
    settle::<Property>("TrackProperty", v.clone())
}

/// Why `id` owns no timeline, naming where its motion is set instead.
fn not_an_owner(doc: &Document, id: NodeId) -> String {
    let n = doc.get(id);
    if n.is_some_and(|n| n.link().is_some()) {
        return "an instance plays its main component's timeline; set how with \
                `set_instance_motion`"
            .into();
    }
    if crate::variant::is_set(doc, id) {
        return "a component set has no timeline: each variant holds its own".into();
    }
    match keying::owner(doc, id) {
        Some(o) => format!(
            "only a top-level frame or a main component holds a timeline; this layer is keyed \
             on `{}`'s",
            o.to_wire()
        ),
        None => Refusal::NoOwner.reason().into(),
    }
}

/// A value as a refusal writes it.
fn shown(v: Value) -> String {
    match v {
        Value::Number(n) => format!("{}", (n * 1000.0).round() / 1000.0),
        Value::Color(c) => loose::nearest_hex_of(c).unwrap_or_else(|| format!("{c:?}")),
    }
}

/// Whether two values are the same as a key stores them: numbers within a
/// millionth, colours within half a byte per channel.
fn same(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x - y).abs() < 1e-6,
        (Value::Color(x), Value::Color(y)) => x
            .components
            .iter()
            .zip(y.components)
            .all(|(p, q)| (p - q).abs() <= 0.5 / 255.0),
        _ => false,
    }
}

/// What `keys` give at `ms` when no ease decides it: the first key's before it,
/// the last's after it, a key's own at its time, or two neighbours' shared
/// value. `None` between two keys that differ.
fn known_at(keys: &[Key], ms: u32) -> Option<Value> {
    let first = keys.first()?;
    if ms <= first.ms {
        return Some(first.value);
    }
    let i = keys.partition_point(|k| k.ms < ms);
    let Some(b) = keys.get(i) else {
        return keys.last().map(|k| k.value);
    };
    if b.ms == ms {
        return Some(b.value);
    }
    let a = &keys[i - 1];
    same(a.value, b.value).then_some(a.value)
}

/// What the timeline must show of `property` on layer `id` at its design time:
/// the stored design. `None` for a fill that is gone or not solid.
fn design_value(doc: &Document, id: NodeId, property: Property) -> Option<Value> {
    let n = doc.get(id)?;
    Some(match property {
        Property::Opacity => Value::Number(f64::from(n.opacity())),
        Property::Fill(item) => Value::Color(keying::solid(&n.paint().fills, item)?),
        other => Value::Number(other.neutral()?),
    })
}

/// Why `track` on layer `id` would leave the stored design something other than
/// what its timeline shows at `design_ms`, or `None` when it would not.
fn breaks_design(doc: &Document, id: NodeId, track: &Track, design_ms: u32) -> Option<String> {
    let want = design_value(doc, id, track.property)?;
    let name = property_word(track.property);
    match known_at(&track.keys, design_ms) {
        Some(got) if same(got, want) => None,
        Some(got) => Some(format!(
            "at the design time, {design_ms} ms, the {name} track gives {}, where the layer's \
             design is {}: the stored design is what the timeline shows at its design time. Key \
             {} there, or move the design time with `set_timeline`'s `design_ms`",
            shown(got),
            shown(want),
            shown(want)
        )),
        None => Some(format!(
            "the design time, {design_ms} ms, falls between two {name} keys that differ: the \
             stored design is what the timeline shows there, so key it, with the layer's design \
             ({}), or move the design time onto a key with `set_timeline`'s `design_ms`",
            shown(want)
        )),
    }
}

/// A property as a refusal names it, the timeline panel's word.
fn property_word(p: Property) -> &'static str {
    match p {
        Property::X => "x",
        Property::Y => "y",
        Property::Rotation => "rotation",
        Property::ScaleX => "scale x",
        Property::ScaleY => "scale y",
        Property::Opacity => "opacity",
        Property::Fill(_) => "fill",
    }
}

/// Every layer whose tracks play on `owner`'s timeline, with those tracks: its
/// subtree short of nested owners and the inside of instances.
fn keyed_members(doc: &Document, owner: NodeId) -> Vec<(NodeId, Vec<Track>)> {
    let mut out = Vec::new();
    let mut stack = vec![owner];
    // Bounded by the node count, as every walk is.
    for _ in 0..=doc.len() {
        let Some(id) = stack.pop() else { break };
        let Some(n) = doc.get(id) else { continue };
        if id != owner && keying::is_owner(doc, id) {
            continue;
        }
        let bp = keying::by_parent(doc, id);
        let tracks: Vec<Track> = n
            .tracks()
            .iter()
            .filter(|t| t.by_parent == bp)
            .map(|t| t.value.clone())
            .collect();
        if !tracks.is_empty() {
            out.push((id, tracks));
        }
        if id != owner && bp {
            continue;
        }
        stack.extend(n.children().iter().copied());
    }
    out
}

/// Why moving `owner`'s design time to `design_ms` would leave a keyed layer's
/// design off its timeline, or `None`.
fn retime_breaks(doc: &Document, owner: NodeId, design_ms: u32) -> Option<String> {
    keyed_members(doc, owner)
        .into_iter()
        .find_map(|(id, tracks)| {
            tracks.iter().find_map(|t| {
                breaks_design(doc, id, t, design_ms).map(|why| {
                let name = doc.get(id).map(|n| n.name().to_string()).unwrap_or_default();
                format!(
                    "moving the design time keeps no keyed layer's design: “{name}” (`{}`): {why}",
                    id.to_wire()
                )
            })
            })
        })
}

/// `set_timeline`: an owner's timeline settings, given in part over its own, or
/// cleared with `null`.
pub(super) fn set_timeline(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    super::node(ctx, id)?;
    if !keying::is_owner(ctx.doc, id) {
        return Err(a.invalid("node", not_an_owner(ctx.doc, id)));
    }
    let own = ctx.doc.get(id).and_then(|n| n.timeline().copied());
    let next = match (a.nulled("timeline"), a.get("timeline")) {
        (true, _) => None,
        (false, None) => {
            return Err(a.invalid("timeline", "give the settings, or null to clear them"));
        }
        (false, Some(_)) => {
            let patch: TimelineIn = a.model("timeline")?;
            let base = own.unwrap_or_default();
            let new = Timeline::default();
            Some(Timeline {
                length_ms: over(base.length_ms, patch.length_ms, new.length_ms),
                design_ms: over(base.design_ms, patch.design_ms, new.design_ms),
                snap: over(base.snap, patch.snap, new.snap),
                repeat: over(base.repeat, patch.repeat, new.repeat),
                direction: over(base.direction, patch.direction, new.direction),
                start: over(base.start, patch.start, new.start),
            })
        }
    };
    if next == own {
        return Err(VerbError::Nothing(
            "Those are its timeline settings already",
        ));
    }
    if let Some(t) = &next {
        t.check().map_err(|e| a.invalid("timeline", e))?;
    }
    let design_ms = next.unwrap_or_default().design_ms;
    if design_ms != own.unwrap_or_default().design_ms
        && let Some(why) = retime_breaks(ctx.doc, id, design_ms)
    {
        return Err(a.invalid("timeline", why));
    }
    Ok(Done::ops(vec![Operation::SetTimeline {
        id,
        timeline: next,
    }]))
}

/// `set_track`: one property's track on a layer, written whole or removed with
/// `keys: null`.
pub(super) fn set_track(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let doc = ctx.doc;
    let id = a.layer(doc, "node")?;
    let n = super::node(ctx, id)?;
    let property: Property = a.model("property")?;
    let root = keying::by_parent(doc, id);
    let by_parent = a.bool("by_parent").unwrap_or(root);
    if by_parent && !root {
        return Err(a.invalid(
            "by_parent",
            "only an instance root is keyed by the timeline around it; this layer plays one \
             timeline",
        ));
    }
    let main = (root && !by_parent)
        .then(|| crate::component::main_of(doc, id))
        .flatten();
    let removing = a.nulled("keys");
    let owner = match keying::keyable(doc, id, property) {
        Ok(owner) => main.unwrap_or(owner),
        Err(Refusal::NoOwner) if main.is_some() => main.unwrap_or(id),
        // A field bound since, or a fill gone or no longer solid, still lets go.
        Err(Refusal::Bound | Refusal::NotSolid | Refusal::NoFill) if removing => id,
        Err(why) => return Err(a.invalid("node", format!("Not keyable: {}", why.reason()))),
    };
    let own = n.tracks();
    let at = own
        .iter()
        .position(|t| t.property == property && t.by_parent == by_parent);
    if removing {
        let Some(at) = at else {
            return Err(VerbError::Nothing("The layer has no such track to remove"));
        };
        let mut tracks = own.to_vec();
        tracks.remove(at);
        return Ok(Done::ops(vec![Operation::SetTracks { id, tracks }]));
    }
    if a.get("keys").is_none() {
        return Err(a.invalid("keys", "give the keys, or null to remove the track"));
    }
    let mut keys: Vec<Key> = a.model("keys")?;
    keys.sort_by_key(|k| k.ms);
    let track = Track {
        property,
        keys,
        by_parent,
    };
    let mut tracks = own.to_vec();
    match at {
        Some(at) if tracks[at].value == track => {
            return Err(VerbError::Nothing("That is its track already"));
        }
        Some(at) => tracks[at].value = track.clone(),
        None => tracks.push(Keyed::new(ctx.ids.mint_item(), track.clone())),
    }
    crate::motion::check(&tracks).map_err(|e| a.invalid("keys", e))?;
    let timeline = keying::timeline_of(doc, owner);
    if let Some(why) = breaks_design(doc, id, &track, timeline.design_ms) {
        return Err(a.invalid("keys", why));
    }
    let done = Done::ops(vec![Operation::SetTracks { id, tracks }]);
    let past = track
        .keys
        .iter()
        .filter(|k| k.ms > timeline.length_ms)
        .count();
    Ok(match past {
        0 => done,
        n => done.saying(format!(
            "{} past the timeline's length, {} ms, and never {}: lengthen it with \
             `set_timeline`'s `length_ms`",
            super::plural(n, "key lies", "keys lie"),
            timeline.length_ms,
            if n == 1 { "plays" } else { "play" },
        )),
    })
}

/// `set_instance_motion`: how an instance root plays its main's timeline, given
/// in part over its own clock, or every setting back to the timeline's with
/// `null`.
pub(super) fn set_instance_motion(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let n = super::node(ctx, id)?;
    if !keying::by_parent(ctx.doc, id) {
        return Err(a.invalid(
            "node",
            "not an instance: a clock sets how an instance plays its main component's timeline",
        ));
    }
    let own = *n.clock();
    let next = match (a.nulled("clock"), a.get("clock")) {
        (true, _) => InstanceClock::default(),
        (false, None) => {
            return Err(a.invalid(
                "clock",
                "give the settings, or null to play as the timeline does",
            ));
        }
        (false, Some(_)) => {
            // Left out keeps the instance's own; `null` follows the timeline's.
            let patch: ClockIn = a.model("clock")?;
            InstanceClock {
                start: patch.start.unwrap_or(own.start),
                delay_ms: patch.delay_ms.unwrap_or(own.delay_ms),
                repeat: patch.repeat.unwrap_or(own.repeat),
                direction: patch.direction.unwrap_or(own.direction),
                speed: patch.speed.unwrap_or(own.speed),
                ends: patch.ends.unwrap_or(own.ends),
            }
        }
    };
    if next == own {
        return Err(VerbError::Nothing("That is how it plays already"));
    }
    next.check().map_err(|e| a.invalid("clock", e))?;
    Ok(Done::ops(vec![Operation::SetClock { id, clock: next }]))
}

/// The settings a patch model's example gives.
pub(super) fn timeline_example() -> Json {
    serde_json::json!({ "length_ms": 1200, "design_ms": 1200, "repeat": "Forever" })
}

/// A clock's example: a quarter second late, twice as fast, back and forth.
pub(super) fn clock_example() -> Json {
    serde_json::json!({ "delay_ms": 250, "speed": 2, "direction": "Alternate", "ends": null })
}

/// One track's keys' example: a fade in over 400 ms, settling on a spring.
pub(super) fn keys_example() -> Json {
    serde_json::json!([
        { "ms": 0, "value": 0, "ease": { "Spring": { "mass": 1, "stiffness": 170, "damping": 26 } } },
        { "ms": 400, "value": 1 },
    ])
}
