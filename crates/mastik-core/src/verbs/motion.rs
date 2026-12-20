//! The verbs over motion (`docs/design/motion.md`): an owner's timeline settings,
//! one track of a layer, and an instance's clock. Each reads the shapes the
//! snapshot's `motion` answers in, so what an agent reads it writes back as it was.
//!
//! The stored design is the timeline at its design time, and these verbs keep it
//! so as the editor does: a track or a design-time move that says otherwise
//! moves the design (`keying::settle_node`), and the answer says how. Only what
//! no design holds is refused at the design time: a scale off 1, and an offset
//! on a layer its parent's flex or grid places.

use super::{Args, Ctx, Done, VerbError, loose, settle};
use crate::Resolved;
use crate::document::Document;
use crate::id::NodeId;
use crate::item::Keyed;
use crate::keying::{self, Refusal, design_breaks, moves_into_design, same, shown};
use crate::motion::eval::sample_in_range;
use crate::motion::{
    Direction, Drive, Ends, InstanceClock, Key, Property, Repeat, Snap, Start, Timeline, Track,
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
    #[serde(default, deserialize_with = "patched")]
    drive: Option<Option<Drive>>,
}

/// A drive in the short forms: `"time"`, `{"scroll": {"frame", "from", "to"}}`
/// and `{"view": "enter"}` (or `cover`, `exit`, `contain`, CSS's `entry` too),
/// read as the snapshot writes them.
fn loosen_drive(v: &mut Json) {
    let Some(d) = v.get_mut("drive") else { return };
    let title = |s: &str| {
        let mut c = s.chars();
        c.next()
            .map(|f| f.to_uppercase().chain(c).collect::<String>())
            .unwrap_or_default()
    };
    match d {
        Json::String(s) => *d = Json::String(title(&s.to_lowercase())),
        Json::Object(map) if map.len() == 1 => {
            let (k, inner) = map
                .iter()
                .next()
                .map(|(k, v)| (k.clone(), v.clone()))
                .unwrap();
            let inner = match (k.to_lowercase().as_str(), inner) {
                ("view", Json::String(r)) => {
                    let r = match r.to_lowercase().as_str() {
                        "entry" => "enter".to_string(),
                        other => other.to_string(),
                    };
                    Json::String(title(&r))
                }
                (_, other) => other,
            };
            *d = serde_json::json!({ title(&k.to_lowercase()): inner });
        }
        _ => {}
    }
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
    loosen_drive(&mut v);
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

/// `v` read as a track's property, its word put right. A word naming an item
/// passes as written: `set_track` reads it as the layer's one such item
/// ([`sole_item`]), or refuses it with its form.
pub(super) fn property_in(v: &Json) -> Result<Json, String> {
    if let Some(w) = v.as_str().and_then(item_word) {
        return Ok(Json::String(w.into()));
    }
    settle::<Property>("TrackProperty", v.clone())
}

/// `word` as the [`ITEM_WORDS`] entry it names, in any case and with any
/// separators, as `settle` puts every other property word right.
fn item_word(word: &str) -> Option<&'static str> {
    let plain = super::plain(word);
    ITEM_WORDS.into_iter().find(|w| super::plain(w) == plain)
}

/// The properties naming an item that [`sole_item`] reads as a word alone.
const ITEM_WORDS: [&str; 11] = [
    "Fill",
    "StrokeColor",
    "StrokeWidth",
    "TrimStart",
    "TrimEnd",
    "ShadowX",
    "ShadowY",
    "ShadowBlur",
    "ShadowSpread",
    "ShadowColor",
    "Blur",
];

/// A property naming an item, written as its bare word, read as the layer's
/// one item of that kind; `None` where `word` names no item or the layer has
/// none or several, which the refusal then shows the form of.
fn sole_item(n: &crate::Node, word: &str) -> Option<Property> {
    use crate::effect::EffectKind;
    let one = |ids: Vec<crate::item::ItemId>| match ids.as_slice() {
        [id] => Some(*id),
        _ => None,
    };
    let fills = || one(n.paint().fills.iter().map(|f| f.id).collect());
    let strokes = || one(n.paint().strokes.iter().map(|s| s.id).collect());
    let effects = |shadow: bool| {
        one(n
            .effects()
            .iter()
            .filter(|e| match e.kind {
                EffectKind::DropShadow(_) | EffectKind::InnerShadow(_) => shadow,
                EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } => !shadow,
                _ => false,
            })
            .map(|e| e.id)
            .collect())
    };
    Some(match word {
        "Fill" => Property::Fill(fills()?),
        "StrokeColor" => Property::StrokeColor(strokes()?),
        "StrokeWidth" => Property::StrokeWidth(strokes()?),
        "TrimStart" => Property::TrimStart(strokes()?),
        "TrimEnd" => Property::TrimEnd(strokes()?),
        "ShadowX" => Property::ShadowX(effects(true)?),
        "ShadowY" => Property::ShadowY(effects(true)?),
        "ShadowBlur" => Property::ShadowBlur(effects(true)?),
        "ShadowSpread" => Property::ShadowSpread(effects(true)?),
        "ShadowColor" => Property::ShadowColor(effects(true)?),
        "Blur" => Property::Blur(effects(false)?),
        _ => return None,
    })
}

/// How a property that names an item or a layer is written, for a refusal of
/// one written without it; `None` for a bare word or no property at all.
pub(super) fn property_form(name: &str) -> Option<&'static str> {
    Some(match name {
        "Fill" => "`{\"Fill\": <a solid fill's id>}`",
        "StopColor" => {
            "`{\"StopColor\": {\"fill\": <a gradient fill's id>, \"stop\": 0}}`, the stop counted from 0"
        }
        "StrokeColor" | "StrokeWidth" => {
            "`{\"StrokeColor\": <a stroke's id>}`, a stroke's id from `get_node`'s `strokes`"
        }
        "TrimStart" | "TrimEnd" => {
            "`{\"TrimEnd\": <a stroke's id>}`, 0–1 of the outline, a stroke's id from `get_node`'s `strokes`"
        }
        "ShadowX" | "ShadowY" | "ShadowBlur" | "ShadowSpread" | "ShadowColor" => {
            "`{\"ShadowBlur\": <a shadow's id>}`, an effect's id from `get_node`'s `effects`"
        }
        "Blur" => "`{\"Blur\": <a blur's id>}`, an effect's id from `get_node`'s `effects`",
        "Path" => "`{\"Path\": {\"layer\": <the path layer's id>, \"turn\": false}}`",
        _ => return None,
    })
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

/// How settling `track` on layer `id` at `design_ms` moves the stored design,
/// in words, or `None` when the track already shows the design there. The stored
/// design is what the timeline shows at its design time, so a track that says
/// otherwise moves the design, and an offset track is re-zeroed there.
fn design_moves(doc: &Document, id: NodeId, track: &Track, design_ms: u32) -> Option<String> {
    let n = doc.get(id)?;
    let want = keying::design_value(n, track.property)?;
    // Held within its range, as `settle_node` writes it.
    let got = sample_in_range(track, f64::from(design_ms));
    if same(got, want) {
        return None;
    }
    let name = track.property.word();
    // Named with its id, since a batch's steps answer in a list an agent matches by eye.
    let layer = format!("“{}” ({})", n.name(), id.to_wire());
    Some(match track.property.neutral() {
        Some(_) if !moves_into_design(track.property) => return None,
        Some(_) => format!(
            "the {name} track gives {} at the design time, {design_ms} ms, so {layer}'s \
             design moved by that and the track was re-zeroed there: the stored design is what \
             the timeline shows at its design time",
            shown(got)
        ),
        None => format!(
            "the {name} track gives {} at the design time, {design_ms} ms, so {layer}'s \
             {name} is now {} (it was {}): the stored design is what the timeline shows at its \
             design time",
            shown(got),
            shown(got),
            shown(want)
        ),
    })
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

/// Why moving `owner`'s design time to `design_ms` would leave a keyed layer
/// with a scale off 1 or a laid-out offset there, which no design can hold, or
/// `None`. Read on the timeline `length` ms long the step leaves.
fn retime_breaks(doc: &Document, owner: NodeId, design_ms: u32, length: u32) -> Option<String> {
    keyed_members(doc, owner)
        .into_iter()
        .find_map(|(id, tracks)| {
            tracks.iter().find_map(|t| {
                keying::design_breaks_in(doc, id, t, design_ms, length).map(|why| {
                    let name = doc
                        .get(id)
                        .map(|n| n.name().to_string())
                        .unwrap_or_default();
                    format!(
                        "moving the design time would leave “{name}” (`{}`) off its design: \
                     {why}",
                        id.to_wire()
                    )
                })
            })
        })
}

/// Every keyed layer of `owner`'s timeline settled at `design_ms`, its design
/// becoming what the timeline shows there, as the editor's design-time move
/// does, a main's instances carried with it; with the number of layers whose
/// design moved. Read on the timeline `length` ms long the step leaves, since
/// `doc` still holds the old one.
fn retime_ops(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    design_ms: u32,
    length: u32,
) -> Result<(Vec<Operation>, usize), keying::Broken> {
    let mut ops = Vec::new();
    let mut moved = 0;
    for (id, _) in keyed_members(doc, owner) {
        let Some(n) = doc.get(id) else { continue };
        let side = id != owner && keying::by_parent(doc, id);
        let tracks = n.tracks().to_vec();
        let settled = keying::settle_checked_in(doc, res, id, tracks, design_ms, length, side)?;
        if !settled.is_empty() {
            moved += 1;
        }
        ops.extend(settled);
    }
    Ok((ops, moved))
}

/// What an answer says when `owner` is a plain main with no instance: its
/// timeline plays only through its instances, so nothing plays it yet. A
/// variant's plays once an instance switches to it, so it is not named.
fn unplaced(doc: &Document, owner: NodeId) -> Option<String> {
    let n = doc.get(owner)?;
    let plain = n.component() && crate::variant::set_of(doc, owner).is_none();
    (plain && crate::component::instances_of(doc, owner).is_empty()).then(|| {
        format!(
            "“{}” is a main with no instance, and a main's timeline plays only through its \
             instances: place one where it should play",
            n.name()
        )
    })
}

/// `done` saying each of `said`, joined, where there is any.
fn saying_all(done: Done, said: &[String]) -> Done {
    match said.is_empty() {
        true => done,
        false => done.saying(said.join(". ")),
    }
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
                drive: over(base.drive, patch.drive, new.drive),
            })
        }
    };
    if next == own {
        return Err(VerbError::Unchanged(
            "Those are its timeline settings already",
        ));
    }
    if let Some(t) = &next {
        t.check().map_err(|e| a.invalid("timeline", e))?;
        let main = ctx.doc.get(id).is_some_and(|n| n.component());
        if matches!(t.drive, Drive::View(_)) && !main {
            return Err(a.invalid("timeline", crate::motion::MotionError::ViewOnScreen));
        }
        // A named scroller is one of the owner's, as the editor's menu offers;
        // a drive already written stands, though its frame stopped scrolling.
        if let Drive::Scroll { frame: Some(f), .. } = t.drive
            && own.map(|o| o.drive) != Some(t.drive)
        {
            let frames = keying::scrolling_frames_in(ctx.doc, id);
            if !frames.contains(&f) {
                let named: Vec<String> = frames
                    .iter()
                    .filter_map(|x| ctx.doc.get(*x))
                    .map(|n| format!("“{}” ({})", n.name(), n.id().to_wire()))
                    .collect();
                let offer = match named.is_empty() {
                    true => "none; omit `frame` to follow the screen's own scroll".to_string(),
                    false => named.join(", "),
                };
                return Err(a.invalid(
                    "timeline",
                    format!(
                        "`frame` names no scrolling frame inside this timeline's owner; \
                         the ones there: {offer}"
                    ),
                ));
            }
        }
    }
    let (design_ms, length) = (
        next.unwrap_or_default().design_ms,
        next.unwrap_or_default().length_ms,
    );
    let mut ops = vec![Operation::SetTimeline { id, timeline: next }];
    let mut said: Vec<String> = next
        .and_then(|_| unplaced(ctx.doc, id))
        .into_iter()
        .collect();
    said.extend(stops_playing(
        ctx.doc,
        id,
        own.unwrap_or_default(),
        next.unwrap_or_default(),
    ));
    if design_ms == own.unwrap_or_default().design_ms {
        return Ok(saying_all(Done::ops(ops), &said));
    }
    if let Some(why) = retime_breaks(ctx.doc, id, design_ms, length) {
        return Err(a.invalid("timeline", why));
    }
    let (settled, moved) = retime_ops(ctx.doc, ctx.res, id, design_ms, length)
        .map_err(|b| a.invalid("timeline", b.why))?;
    ops.extend(settled);
    if moved > 0 {
        said.insert(
            0,
            format!(
                "{} now what the timeline shows at {design_ms} ms, the new design time",
                super::plural(
                    moved,
                    "keyed layer's design is",
                    "keyed layers' designs are"
                ),
            ),
        );
    }
    Ok(saying_all(Done::ops(ops), &said))
}

/// `set_track`: one property's track on a layer, written whole or removed with
/// `keys: null`.
pub(super) fn set_track(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let doc = ctx.doc;
    let id = a.layer(doc, "node")?;
    let n = super::node(ctx, id)?;
    // A bare word naming an item is the layer's one item of that kind.
    let word = a.get("property").and_then(Json::as_str).and_then(item_word);
    let property: Property = match word {
        Some(w) => sole_item(n, w).ok_or_else(|| {
            a.invalid(
                "property",
                format!(
                    "`{w}` alone names the layer's only item of its kind, and this layer has \
                     none or several: write it as {}",
                    property_form(w).unwrap_or_default()
                ),
            )
        })?,
        None => a.model("property")?,
    };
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
        // A field bound since, or gone or changed in kind, still lets go.
        Err(why) if removing && why.lets_go() => id,
        Err(why) => return Err(a.invalid("node", format!("Not keyable: {}", why.reason()))),
    };
    let own = n.tracks();
    let at = own
        .iter()
        .position(|t| t.property == property && t.by_parent == by_parent);
    if removing {
        let Some(at) = at else {
            return Err(VerbError::Unchanged(
                "The layer has no such track to remove",
            ));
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
            return Err(VerbError::Unchanged("That is its track already"));
        }
        Some(at) => tracks[at].value = track.clone(),
        None => tracks.push(Keyed::new(ctx.ids.mint_item(), track.clone())),
    }
    crate::motion::check(&tracks).map_err(|e| a.invalid("keys", e))?;
    let timeline = keying::timeline_of(doc, owner);
    let own_timeline = main_in_screen(doc, id);
    if let Some(why) = design_breaks(doc, id, &track, timeline.design_ms) {
        let why = match &own_timeline {
            Some(own) => format!("{why}. {own}"),
            None => why,
        };
        return Err(a.invalid("keys", why));
    }
    let moved = design_moves(doc, id, &track, timeline.design_ms);
    let mut ops = keying::settle_checked(doc, ctx.res, id, tracks, timeline.design_ms, by_parent)
        .map_err(|b| a.invalid("keys", b.why))?;
    let boarded = onto_path(doc, ctx.res, id, &track, own, timeline.design_ms, &mut ops);
    let past = track
        .keys
        .iter()
        .filter(|k| k.ms > timeline.length_ms)
        .count();
    let past = (past > 0).then(|| {
        format!(
            "{} past the timeline's length, {} ms, and never {}: lengthen it with \
             `set_timeline`'s `length_ms`",
            super::plural(past, "key lies", "keys lie"),
            timeline.length_ms,
            if past == 1 { "plays" } else { "play" },
        )
    });
    // Under a scroll each key's place is said in px of the scroller's offset,
    // so an agent can check where it lands.
    let places = match timeline.drive {
        Drive::Scroll { from, to, .. } => {
            let len = f64::from(timeline.length_ms.max(1));
            let at: Vec<String> = track
                .keys
                .iter()
                .map(|k| {
                    let px = from + f64::from(k.ms) / len * (to - from);
                    format!("{} ms at {} px", k.ms, px.round())
                })
                .collect();
            Some(format!(
                "The timeline follows the scroll: {}",
                at.join(", ")
            ))
        }
        _ => None,
    };
    let said: Vec<String> = [
        moved,
        boarded,
        past,
        cut_spring(&track),
        places,
        own_timeline,
        unplaced(doc, owner),
    ]
    .into_iter()
    .flatten()
    .collect();
    Ok(saying_all(Done::ops(ops), &said))
}

/// What an answer says when `id` is a main's root sitting inside a screen: its
/// keys play on its own timeline, never the screen's, which an agent that made
/// the component in place reads as the screen's.
fn main_in_screen(doc: &Document, id: NodeId) -> Option<String> {
    let n = doc.get(id).filter(|n| n.component())?;
    let screen = keying::owner(doc, n.parent()?)?;
    Some(format!(
        "“{}” is a main, so its keys play on its own timeline through its instances, not on \
         “{}”'s: to move it there, place an instance and key that",
        n.name(),
        doc.get(screen)?.name()
    ))
}

/// A new path track's layer moved so its pivot sits on the path where the
/// design time puts it, as the editor's *Motion path* card does, since the layer
/// travels the path's shape from where it stands; what the answer says of it. A
/// layer its container lays out keeps its place.
fn onto_path(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    track: &Track,
    own: &[Keyed<Track>],
    design_ms: u32,
    ops: &mut Vec<Operation>,
) -> Option<String> {
    let (path, _) = track.property.path()?;
    let already = own
        .iter()
        .any(|t| t.by_parent == track.by_parent && t.property.path().is_some_and(|p| p.0 == path));
    if already || crate::build::is_flex_item(doc, id) {
        return None;
    }
    let d = sample_in_range(track, f64::from(design_ms)).number()?;
    let (on, _) = keying::route(doc, res, id, path)?.at(d);
    let design = ops
        .iter()
        .rev()
        .find_map(|op| match op {
            Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
            _ => None,
        })
        .unwrap_or_else(|| {
            doc.get(id)
                .map_or(kurbo::Affine::IDENTITY, |n| n.transform())
        });
    let pivot = design * keying::pivot_of(doc, res, id);
    let shift = on - pivot;
    if shift.hypot() < 0.01 {
        return None;
    }
    ops.retain(|op| !matches!(op, Operation::SetTransform { id: i, .. } if *i == id));
    ops.insert(
        0,
        Operation::SetTransform {
            id,
            transform: kurbo::Affine::translate(shift) * design,
        },
    );
    Some(format!(
        "the layer moved onto the path, its pivot at {}% along it at the design time ({}, {} \
         in its parent)",
        (d * 100.0).round(),
        on.x.round(),
        on.y.round()
    ))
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
        return Err(VerbError::Unchanged("That is how it plays already"));
    }
    next.check().map_err(|e| a.invalid("clock", e))?;
    let done = Done::ops(vec![Operation::SetClock { id, clock: next }]);
    // Under a scroll or view drive the player reads no clock.
    let timeline = keying::timeline_of(ctx.doc, id);
    Ok(match timeline.drive.is_time() || next.is_empty() {
        true => done,
        false => done.saying(
            "Its main's timeline follows a scroll or the view, not time, so this clock is not \
             read there: its delay, speed and passes do nothing until the timeline plays over time"
                .to_owned(),
        ),
    })
}

/// What `owner`'s timeline going from `was` to `now` stops playing, one
/// sentence each: keys a shorter length leaves past its end, and the instance
/// clocks a scroll or view drive stops reading.
fn stops_playing(doc: &Document, owner: NodeId, was: Timeline, now: Timeline) -> Vec<String> {
    let mut out = Vec::new();
    let past = keyed_members(doc, owner)
        .iter()
        .flat_map(|(_, tracks)| tracks.iter().flat_map(|t| &t.keys))
        .filter(|k| k.ms > now.length_ms && k.ms <= was.length_ms)
        .count();
    if past > 0 {
        out.push(format!(
            "{} now past the timeline's length, {} ms, and never {}",
            super::plural(past, "key lies", "keys lie"),
            now.length_ms,
            if past == 1 { "plays" } else { "play" },
        ));
    }
    if was.drive.is_time() && !now.drive.is_time() {
        let clocked = crate::component::instances_of(doc, owner)
            .into_iter()
            .filter(|i| doc.get(*i).is_some_and(|n| !n.clock().is_empty()))
            .count();
        if clocked > 0 {
            out.push(format!(
                "{} a clock of its own, which a timeline following a scroll or the view does not \
                 read: its delay, speed and passes do nothing until the timeline plays over time",
                super::plural(clocked, "instance sets", "instances set"),
            ));
        }
    }
    out
}

/// What `track` says of a spring that the next key cuts short: the first key
/// whose spring settles after the next key starts, which ends it with a jump.
fn cut_spring(track: &Track) -> Option<String> {
    track.keys.windows(2).find_map(|pair| {
        let settles = crate::motion::eval::settle_ms(&pair[0].ease)?;
        let span = f64::from(pair[1].ms - pair[0].ms);
        (settles > span + 1.0).then(|| {
            format!(
                "the spring from {} ms settles in {} ms, but the next key, at {} ms, cuts it \
                 there with a jump: put the next key at {} ms or later, or stiffen or damp the \
                 spring",
                pair[0].ms,
                settles.round(),
                pair[1].ms,
                (f64::from(pair[0].ms) + settles).ceil()
            )
        })
    })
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
