//! `get_motion`: every timeline in a document as data, each said in words: its
//! settings, each keyed layer's tracks, the instances that play a main's
//! timeline on their own clock, what never plays, and the values each track
//! holds at the times asked for. An agent has no player, so this read is how
//! it checks the motion it wrote (`docs/design/mcp.md`, *Motion*).

use crate::keying;
use crate::motion::eval::sample;
use crate::motion::{
    Direction, Drive, Ease, InstanceClock, Jump, Property, Repeat, Start, Timeline, Track, Value,
};
use crate::prototype::Easing;
use crate::{Document, NodeId, Resolved};
use serde_json::{Value as Json, json};

/// The most times one read samples.
pub const MAX_AT: usize = 12;

/// The answer for the document, or for the one timeline `only` is on (its
/// owner, or an instance's main), each owner sampled at `at` ms.
pub fn read(
    doc: &Document,
    res: &Resolved,
    only: Option<NodeId>,
    at: &[u32],
) -> Result<Json, String> {
    if at.len() > MAX_AT {
        return Err(format!("`at` takes at most {MAX_AT} times"));
    }
    let scope = match only {
        Some(id) => Some(scope_of(doc, id)?),
        None => None,
    };
    let every = groups(doc);
    // Every owner that moves, not only those in scope: an instance on the
    // narrowed timeline plays a main the narrowing leaves out.
    let owners: Vec<NodeId> = every.iter().map(|(o, _)| *o).collect();
    let groups: Vec<(NodeId, Vec<NodeId>)> = every
        .into_iter()
        .filter(|(owner, _)| scope.is_none_or(|s| s == *owner))
        .collect();
    let mut notes = Vec::new();
    let timelines: Vec<Json> = groups
        .iter()
        .map(|(owner, layers)| owner_json(doc, res, *owner, layers, at, &mut notes))
        .collect();
    let moving: Vec<NodeId> = groups.iter().map(|(o, _)| *o).collect();
    let roots: Vec<(NodeId, NodeId)> = all_nodes(doc)
        .filter(|&id| crate::component::instance_root(doc, id) == Some(id))
        .filter_map(|id| Some((id, crate::component::main_of(doc, id)?)))
        .collect();
    let instances: Vec<Json> = roots
        .iter()
        .filter_map(|&(id, main)| {
            let around = keying::owner(doc, id);
            let shown = scope.is_none_or(|s| s == main || Some(s) == around);
            let moves = owners.contains(&main) || !overridden(doc, id).is_empty();
            (moves && shown).then(|| instance_json(doc, id, main, around, at, &mut notes))
        })
        .collect();
    // A main's root moves each instance within the frames around that use,
    // which the main's own read never sees.
    for &(id, main) in &roots {
        let Some(around) = keying::owner(doc, id) else {
            continue;
        };
        if !owners.contains(&main) || scope.is_some_and(|s| s != main && s != around) {
            continue;
        }
        let Some(n) = doc.get(id) else { continue };
        let tracks: Vec<&Track> = n
            .tracks()
            .iter()
            .filter(|t| !t.by_parent)
            .map(|t| &t.value)
            .collect();
        notes.extend(clipped(doc, res, around, id, &tracks));
    }
    // A main's timeline plays only through its instances; a variant's plays
    // once an instance switches to it, so only a plain main is named.
    for &main in &moving {
        let plain = doc.get(main).is_some_and(|n| n.component())
            && crate::variant::set_of(doc, main).is_none();
        if plain && !roots.iter().any(|&(_, m)| m == main) {
            notes.push(format!(
                "“{}” moves, but a main's timeline plays only through its instances, and it has none",
                name(doc, main)
            ));
        }
    }
    let mut out = json!({ "timelines": timelines });
    if !instances.is_empty() {
        out["instances"] = json!(instances);
    }
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    Ok(out)
}

/// The timeline `id` is read on: its own as an owner, its main's as an
/// instance root, else the one it is keyed on.
fn scope_of(doc: &Document, id: NodeId) -> Result<NodeId, String> {
    let wire = id.to_wire();
    if doc.get(id).is_none() {
        return Err(format!("no layer `{wire}`"));
    }
    if keying::is_owner(doc, id) {
        return Ok(id);
    }
    if crate::component::instance_root(doc, id) == Some(id)
        && let Some(main) = crate::component::main_of(doc, id)
    {
        return Ok(main);
    }
    // The inside of an instance plays its main's, its own keys included.
    keying::owner(doc, id)
        .or_else(|| {
            let root = crate::component::instance_root(doc, id)?;
            crate::component::main_of(doc, root)
        })
        .ok_or_else(|| {
            format!("`{wire}` is on no timeline: a timeline belongs to a top-level frame or a main")
        })
}

fn all_nodes(doc: &Document) -> impl Iterator<Item = NodeId> + '_ {
    doc.page_ids()
        .flat_map(|page| crate::build::subtree_nodes(doc, &[page]))
}

/// Each owner with settings of its own or a layer keyed on it, in document
/// order, with those layers. A layer inside an instance is left out: its tracks
/// are its main's, read on the main.
fn groups(doc: &Document) -> Vec<(NodeId, Vec<NodeId>)> {
    let mut out: Vec<(NodeId, Vec<NodeId>)> = Vec::new();
    let entry = |out: &mut Vec<(NodeId, Vec<NodeId>)>, owner: NodeId| -> usize {
        match out.iter().position(|(o, _)| *o == owner) {
            Some(i) => i,
            None => {
                out.push((owner, Vec::new()));
                out.len() - 1
            }
        }
    };
    for id in all_nodes(doc) {
        let Some(n) = doc.get(id) else { continue };
        if n.timeline().is_some() && keying::is_owner(doc, id) {
            entry(&mut out, id);
        }
        let side = keying::by_parent(doc, id);
        if !n.tracks().iter().any(|t| t.by_parent == side) {
            continue;
        }
        if let Some(owner) = keying::owner(doc, id) {
            let i = entry(&mut out, owner);
            out[i].1.push(id);
        }
    }
    out
}

fn named(doc: &Document, id: NodeId) -> Json {
    json!({ "id": id.to_wire(), "name": name(doc, id) })
}

fn name(doc: &Document, id: NodeId) -> String {
    doc.get(id).map(|n| n.name().to_owned()).unwrap_or_default()
}

/// What a frame that clips cuts of `layer`'s x and y keys: the first clipping
/// frame between it and `owner` (the owner too when it is a main, a screen's
/// edge being where an entrance comes from) that its keyed offsets carry it
/// past, by how far. `None` where it stays inside, or starts outside already.
fn clipped(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    layer: NodeId,
    tracks: &[&Track],
) -> Option<String> {
    let reach = |p: Property| {
        let values = tracks
            .iter()
            .filter(|t| t.property == p)
            .flat_map(|t| t.keys.iter().filter_map(|k| k.value.number()));
        values.fold((0.0_f64, 0.0_f64), |(lo, hi), v| (lo.min(v), hi.max(v)))
    };
    let ((x_lo, x_hi), (y_lo, y_hi)) = (reach(Property::X), reach(Property::Y));
    // How far a scale track grows the layer past its design, about its pivot.
    let grows = |p: Property| {
        tracks
            .iter()
            .filter(|t| t.property == p)
            .flat_map(|t| t.keys.iter().filter_map(|k| k.value.number()))
            .fold(1.0_f64, f64::max)
    };
    let (sx, sy) = (grows(Property::ScaleX), grows(Property::ScaleY));
    let still = x_lo == 0.0 && x_hi == 0.0 && y_lo == 0.0 && y_hi == 0.0;
    // The owner itself moves within whatever holds it, which is no frame of its timeline's.
    if layer == owner || (still && sx <= 1.0 && sy <= 1.0) {
        return None;
    }
    let owner_clips = doc.get(owner).is_some_and(|n| n.component());
    let mut at = doc.get(layer)?.parent();
    let frame = loop {
        let n = doc.get(at?)?;
        let last = n.id() == owner;
        if n.clip() && n.kind().clips_children() && (!last || owner_clips) {
            break n.id();
        }
        if last {
            return None;
        }
        at = n.parent();
    };
    let (b, clip) = (res.world_bounds(layer)?, res.world_bounds(frame)?);
    if b.x0 < clip.x0 - 0.5 || b.x1 > clip.x1 + 0.5 || b.y0 < clip.y0 - 0.5 || b.y1 > clip.y1 + 0.5
    {
        return None;
    }
    // Grown about its pivot, in the world, as far as its scale keys reach.
    let p = res.world_transform(layer)? * keying::pivot_of(doc, res, layer);
    let b = crate::kurbo::Rect::new(
        p.x - (p.x - b.x0) * sx,
        p.y - (p.y - b.y0) * sy,
        p.x + (b.x1 - p.x) * sx,
        p.y + (b.y1 - p.y) * sy,
    );
    // The keys offset the layer in its parent's space; in the world a turned or
    // flipped parent sends them along other axes.
    let linear = doc
        .get(layer)?
        .parent()
        .and_then(|p| res.world_transform(p))
        .map_or(crate::kurbo::Affine::IDENTITY, |t| {
            t.with_translation(crate::kurbo::Vec2::ZERO)
        });
    let corners = [(x_lo, y_lo), (x_lo, y_hi), (x_hi, y_lo), (x_hi, y_hi)]
        .map(|(x, y)| linear * crate::kurbo::Point::new(x, y));
    let (dx_lo, dx_hi, dy_lo, dy_hi) = corners
        .iter()
        .fold((0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64), |(a, b, c, d), p| {
            (a.min(p.x), b.max(p.x), c.min(p.y), d.max(p.y))
        });
    let past = [
        clip.x0 - (b.x0 + dx_lo),
        b.x1 + dx_hi - clip.x1,
        clip.y0 - (b.y0 + dy_lo),
        b.y1 + dy_hi - clip.y1,
    ]
    .into_iter()
    .fold(0.0_f64, f64::max);
    (past > 0.5).then(|| {
        format!(
            "“{}” moves up to {} px outside “{}”, which clips it there: keep the motion inside, \
             or turn the frame's clipping off",
            name(doc, layer),
            number(past),
            name(doc, frame)
        )
    })
}

fn owner_json(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    layers: &[NodeId],
    at: &[u32],
    notes: &mut Vec<String>,
) -> Json {
    let own = doc.get(owner).and_then(|n| n.timeline().copied());
    let timeline = own.unwrap_or_default();
    let set = crate::variant::set_of(doc, owner);
    let kind = match (set, doc.get(owner).is_some_and(|n| n.component())) {
        (Some(_), _) => "variant",
        (None, true) => "component",
        (None, false) => "screen",
    };
    let mut says = timeline_words(doc, &timeline);
    if own.is_none() {
        says.push_str(" (no settings of its own: the default)");
    }
    let mut out = named(doc, owner);
    out["kind"] = json!(kind);
    if let Some(set) = set {
        out["set"] = named(doc, set);
    }
    out["says"] = json!(says);
    let mut rows = Vec::new();
    for &layer in layers {
        let Some(n) = doc.get(layer) else { continue };
        let side = keying::by_parent(doc, layer);
        let tracks: Vec<&Track> = n
            .tracks()
            .iter()
            .filter(|t| t.by_parent == side)
            .map(|t| &t.value)
            .collect();
        let mut row = named(doc, layer);
        if side {
            row["by_parent"] = json!(true);
        }
        if tracks.iter().any(|t| {
            matches!(
                t.property,
                Property::Rotation | Property::ScaleX | Property::ScaleY
            )
        }) {
            row["pivot"] = json!(pivot_words(n.pivot()));
        }
        row["tracks"] = json!(
            tracks
                .iter()
                .map(|t| {
                    let track = keying::track_name(n, t.property);
                    for note in track_notes(t, &timeline) {
                        notes.push(format!("“{}” {track}: {note}", n.name()));
                    }
                    json!({
                        "property": serde_json::to_value(t.property).unwrap_or_default(),
                        "track": track,
                        "says": keys_words(t),
                    })
                })
                .collect::<Vec<_>>()
        );
        notes.extend(clipped(doc, res, owner, layer, &tracks));
        rows.push((row, n, tracks));
    }
    if !at.is_empty() {
        out["at"] = json!(
            at.iter()
                .map(|&ms| {
                    let on = on_timeline(&timeline, ms, 0.0);
                    let layers: Vec<Json> = rows
                        .iter()
                        .map(|(row, n, tracks)| {
                            // A list row plays late by its stagger, as the
                            // player poses it.
                            let stagger = |x| crate::list::stagger_of(doc, x);
                            let late = stagger(owner)
                                + match row["by_parent"] == true {
                                    true => stagger(n.id()),
                                    false => 0.0,
                                };
                            let here = on_timeline(&timeline, ms, late);
                            let mut values = serde_json::Map::new();
                            for t in tracks {
                                values.insert(
                                    keying::track_name(n, t.property),
                                    json!(value_words(t.property, sampled(n, t, &timeline, here))),
                                );
                            }
                            let mut layer =
                                json!({ "id": row["id"], "name": row["name"], "values": values });
                            if (here - on).abs() > 0.5 {
                                layer["on_timeline_ms"] = json!(here.round());
                            }
                            layer
                        })
                        .collect();
                    let mut sample = json!({ "ms": ms, "layers": layers });
                    if (on - f64::from(ms)).abs() > 0.5 {
                        sample["on_timeline_ms"] = json!(on.round());
                    }
                    sample
                })
                .collect::<Vec<_>>()
        );
    }
    out["layers"] = json!(rows.into_iter().map(|(row, ..)| row).collect::<Vec<_>>());
    out
}

/// Where on `timeline` it stands `ms` after it starts over time: through its
/// repeat and direction, as the player plays it, the design once a single pass
/// has ended without filling. Under a scroll or view drive `ms` is the place on
/// the timeline itself. Over time, a layer `late` ms behind (a list row's
/// stagger) stands that much earlier; a scroll carries no stagger.
fn on_timeline(timeline: &Timeline, ms: u32, late: f64) -> f64 {
    use crate::motion::eval::{At, timeline_at};
    let ms = f64::from(ms);
    if !timeline.drive.is_time() {
        return ms;
    }
    match timeline_at(&timeline.clock(), f64::from(timeline.length_ms), ms - late) {
        At::Ms(t) => t,
        At::Design => f64::from(timeline.design_ms),
    }
}

/// `track`'s value `ms` into `timeline`, held within the property's range as
/// the player holds a spring's overshoot. Keys past the length are left out as
/// the player leaves them; a track with none left shows `n`'s design, or, for
/// a property no field stores (a path's distance), the whole track at the
/// design time, where the player leaves the layer.
fn sampled(n: &crate::Node, track: &Track, timeline: &Timeline, ms: f64) -> Value {
    let length_ms = timeline.length_ms;
    let whole = track;
    let cut;
    let track = match track.keys.iter().any(|k| k.ms > length_ms) {
        false => track,
        true => {
            cut = Track {
                keys: track
                    .keys
                    .iter()
                    .filter(|k| k.ms <= length_ms)
                    .cloned()
                    .collect(),
                ..track.clone()
            };
            &cut
        }
    };
    if track.keys.is_empty() {
        return keying::design_value(n, track.property)
            .unwrap_or_else(|| sample(whole, f64::from(timeline.design_ms)));
    }
    match sample(track, ms) {
        Value::Number(v) => Value::Number(
            track
                .property
                .range()
                .map_or(v, |r| v.clamp(*r.start(), *r.end())),
        ),
        c => c,
    }
}

/// What in `track` never plays on `timeline`: a key past its length, and a
/// track whose keys all hold one value.
fn track_notes(track: &Track, timeline: &Timeline) -> Vec<String> {
    let mut out = Vec::new();
    for k in track.keys.iter().filter(|k| k.ms > timeline.length_ms) {
        out.push(format!(
            "the key at {} ms is past the timeline's {} ms and never plays",
            k.ms, timeline.length_ms
        ));
    }
    if let Some(first) = track.keys.first()
        && track.keys.iter().all(|k| k.value == first.value)
    {
        out.push(format!(
            "never changes: every key is {}",
            value_words(track.property, first.value)
        ));
    }
    out
}

/// The keys as a sentence: *−40 px at 0 ms, ease out to 0 px at 400 ms*; a
/// stretch where nothing changes reads *held until 200 ms*.
fn keys_words(track: &Track) -> String {
    let mut out = String::new();
    for (i, k) in track.keys.iter().enumerate() {
        let here = format!("{} at {} ms", value_words(track.property, k.value), k.ms);
        if i == 0 {
            out.push_str(&here);
        } else if track.keys[i - 1].value == k.value {
            out.push_str(&format!(", held until {} ms", k.ms));
        } else {
            let ease = &track.keys[i - 1].ease;
            let how = match track.property.is_held() {
                true => "jumping".to_owned(),
                false => ease_words(ease),
            };
            out.push_str(&format!(", {how} to {here}"));
        }
    }
    if track.keys.len() == 1 {
        out.push_str(", its only key");
    }
    out
}

fn ease_words(ease: &Ease) -> String {
    match *ease {
        Ease::Curve(c) => match c {
            Easing::Linear => "linear".into(),
            Easing::Ease => "ease".into(),
            Easing::EaseIn => "ease in".into(),
            Easing::EaseOut => "ease out".into(),
            Easing::EaseInOut => "ease in and out".into(),
            Easing::Cubic([a, b, c, d]) => format!(
                "cubic-bezier({}, {}, {}, {})",
                number(a),
                number(b),
                number(c),
                number(d)
            ),
        },
        Ease::Spring { .. } => match crate::motion::eval::settle_ms(ease) {
            Some(ms) => format!("a spring that settles in {} ms", ms.round()),
            None => "a spring".into(),
        },
        Ease::Steps {
            count: 1,
            jump: Jump::End,
        } => "holding, then jumping".into(),
        Ease::Steps { count, jump } => {
            let jump = match jump {
                Jump::Start => "start",
                Jump::End => "end",
                Jump::None => "none",
                Jump::Both => "both",
            };
            format!("steps({count}, jump-{jump})")
        }
    }
}

/// A key's value as the panels show it: a fraction as a percent, a length in
/// px, a turn in degrees, visibility in words, a colour as hex.
fn value_words(property: Property, value: Value) -> String {
    match value {
        Value::Color(c) => {
            let [r, g, b, a] = c.to_rgba8().to_u8_array();
            match a {
                255 => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
            }
        }
        Value::Number(v) => match property {
            Property::Visible => match v >= 0.5 {
                true => "shown".into(),
                false => "hidden".into(),
            },
            Property::Rotation => format!("{}°", number(v)),
            p if p.is_fraction() => format!("{}%", number(v * 100.0)),
            _ => format!("{} px", number(v)),
        },
    }
}

/// A timeline's settings as a sentence: *1200 ms, forever, alternating, after
/// the transition, designed at 0 ms*.
fn timeline_words(doc: &Document, t: &Timeline) -> String {
    let mut parts = vec![format!("{} ms", t.length_ms)];
    match &t.drive {
        Drive::Time => {
            parts.push(repeat_words(t.repeat));
            if let Some(d) = direction_words(t.direction) {
                parts.push(d.into());
            }
            parts.push(start_words(t.start).into());
        }
        drive => parts.extend(drive_words(doc, drive)),
    }
    parts.push(format!("designed at {} ms", t.design_ms));
    parts.join(", ")
}

/// What a scroll- or view-driven timeline's time follows, in words; `None`
/// over time.
fn drive_words(doc: &Document, drive: &Drive) -> Option<String> {
    match drive {
        Drive::Time => None,
        Drive::Scroll { frame, from, to } => {
            let scroller = match frame {
                Some(f) => format!("“{}”", name(doc, *f)),
                None => "its scroller".into(),
            };
            Some(format!(
                "following the scroll of {scroller} from {} to {} px",
                number(*from),
                number(*to)
            ))
        }
        Drive::View(range) => Some(format!(
            "following each use through the view: {}",
            range.label().to_lowercase()
        )),
    }
}

fn repeat_words(r: Repeat) -> String {
    match r {
        Repeat::Once => "once".into(),
        Repeat::Times(n) => format!("{n} times"),
        Repeat::Forever => "forever".into(),
        Repeat::Hold => "held".into(),
    }
}

fn direction_words(d: Direction) -> Option<&'static str> {
    match d {
        Direction::Normal => None,
        Direction::Reverse => Some("reversed"),
        Direction::Alternate => Some("alternating"),
        Direction::AlternateReverse => Some("alternating, from the end"),
    }
}

fn start_words(s: Start) -> &'static str {
    match s {
        Start::AfterTransition => "after the transition",
        Start::WithTransition => "with the transition",
        Start::InView => "on entering the view",
    }
}

/// An instance that plays its main's timeline: which, how its clock plays it,
/// and the timeline it sits on, so a stagger reads in one place. Under a scroll
/// or view drive the clock is not read, which a clock of its own is noted for.
/// Tracks the copy overrides are its `layers`, sampled at `at` on its clock.
fn instance_json(
    doc: &Document,
    id: NodeId,
    main: NodeId,
    around: Option<NodeId>,
    at: &[u32],
    notes: &mut Vec<String>,
) -> Json {
    let timeline = keying::timeline_of(doc, id);
    let own: &InstanceClock = doc.get(id).map(|n| n.clock()).unwrap_or(&EMPTY_CLOCK);
    let clock = own.over(&timeline);
    let mut parts = vec![format!(
        "plays “{}” ({} ms)",
        name(doc, main),
        timeline.length_ms
    )];
    if let Some(follows) = drive_words(doc, &timeline.drive) {
        parts.push(follows);
        if !own.is_empty() {
            notes.push(format!(
                "“{}”'s clock is not read, so its delay and speed do nothing, since “{}” {}",
                name(doc, id),
                name(doc, main),
                drive_words(doc, &timeline.drive)
                    .unwrap_or_default()
                    .replacen("following", "follows", 1)
            ));
        }
    } else if clock.repeat == Repeat::Hold {
        // The frame the evaluator shows, through the speed and the length.
        use crate::motion::eval::{At, timeline_at};
        parts.push(
            match timeline_at(&clock, f64::from(timeline.length_ms), 0.0) {
                At::Ms(t) => format!("held at {} ms", number(t)),
                At::Design => "held at its design".into(),
            },
        );
    } else {
        parts.push(repeat_words(clock.repeat));
        if let Some(d) = direction_words(clock.direction) {
            parts.push(d.into());
        }
        match clock.delay_ms {
            0 => {}
            d if d > 0 => parts.push(format!("{d} ms late")),
            d => parts.push(format!("starting {} ms in", -d)),
        }
        let late = crate::list::stagger_of(doc, id);
        if late > 0.0 {
            parts.push(format!(
                "{} ms late, by its place in the list",
                number(late)
            ));
        }
        if (clock.speed - 1.0).abs() > f64::EPSILON {
            parts.push(format!("at {}× speed", number(clock.speed)));
        }
        parts.push(start_words(own.start_over(&timeline)).into());
    }
    let mut out = named(doc, id);
    out["main"] = named(doc, main);
    if let Some(around) = around {
        out["on"] = named(doc, around);
    }
    out["says"] = json!(parts.join(", "));
    if !own.is_empty() {
        out["clock"] = serde_json::to_value(own).unwrap_or_default();
    }
    let overridden = overridden(doc, id);
    if overridden.is_empty() {
        return out;
    }
    // What the copy keys for itself, which it plays in place of its main's.
    out["layers"] = json!(
        overridden
            .iter()
            .filter_map(|(layer, tracks)| {
                let n = doc.get(*layer)?;
                let mut row = named(doc, *layer);
                row["tracks"] = json!(
                    tracks
                        .iter()
                        .map(|t| json!({
                            "property": serde_json::to_value(t.property).unwrap_or_default(),
                            "track": keying::track_name(n, t.property),
                            "says": keys_words(t),
                        }))
                        .collect::<Vec<_>>()
                );
                Some(row)
            })
            .collect::<Vec<_>>()
    );
    if !at.is_empty() {
        use crate::motion::eval::{At, timeline_at};
        let length = f64::from(timeline.length_ms);
        let late = crate::list::stagger_of(doc, id);
        out["at"] = json!(
            at.iter()
                .map(|&ms| {
                    let here = match timeline.drive.is_time() {
                        false => f64::from(ms),
                        true => match timeline_at(&clock, length, f64::from(ms) - late) {
                            At::Ms(t) => t,
                            At::Design => f64::from(timeline.design_ms),
                        },
                    };
                    let layers: Vec<Json> = overridden
                        .iter()
                        .filter_map(|(layer, tracks)| {
                            let n = doc.get(*layer)?;
                            let values: serde_json::Map<String, Json> = tracks
                                .iter()
                                .map(|t| {
                                    let v = sampled(n, t, &timeline, here);
                                    (
                                        keying::track_name(n, t.property),
                                        json!(value_words(t.property, v)),
                                    )
                                })
                                .collect();
                            Some(json!({ "id": layer.to_wire(), "name": n.name(), "values": values }))
                        })
                        .collect();
                    let mut sample = json!({ "ms": ms, "layers": layers });
                    if (here - f64::from(ms)).abs() > 0.5 {
                        sample["on_timeline_ms"] = json!(here.round());
                    }
                    sample
                })
                .collect::<Vec<_>>()
        );
    }
    out
}

/// The layers of the instance `root` whose tracks on its main's timeline are
/// its own, overriding its main's, with those tracks: an inside layer whose
/// track list differs from its source's, and the root's main-side tracks where
/// they differ from its main's root. A layer inside a nested copy plays on
/// that copy's clock and is listed under it; of the nested copy root, only
/// the tracks it takes from `root`'s timeline (`by_parent`) are listed here.
fn overridden(doc: &Document, root: NodeId) -> Vec<(NodeId, Vec<&Track>)> {
    use crate::component::instance_root;
    let main_side = |id: NodeId| -> Vec<&Track> {
        doc.get(id)
            .map(|n| {
                n.tracks()
                    .iter()
                    .filter(|t| !t.by_parent)
                    .map(|t| &t.value)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for id in crate::reset::scope_nodes(doc, root) {
        let Some(n) = doc.get(id) else { continue };
        let tracks = match id == root {
            true => {
                let mine = main_side(root);
                let source = crate::reset::source_of(doc, root).map(main_side);
                if source.unwrap_or_default() == mine {
                    continue;
                }
                mine
            }
            false => {
                let nested = instance_root(doc, id) == Some(id);
                let owner = match nested {
                    true => n.parent().and_then(|p| instance_root(doc, p)),
                    false => instance_root(doc, id),
                };
                if owner != Some(root) {
                    continue;
                }
                let own = crate::reset::overrides(doc, id)
                    .iter()
                    .any(|o| matches!(o.reset, crate::Operation::SetTracks { .. }));
                if !own {
                    continue;
                }
                let tracks: Vec<&Track> = n
                    .tracks()
                    .iter()
                    .filter(|t| !nested || t.by_parent)
                    .map(|t| &t.value)
                    .collect();
                if nested && tracks.is_empty() {
                    continue;
                }
                tracks
            }
        };
        out.push((id, tracks));
    }
    out
}

/// The point a layer's rotation and scale turn about, which `set_pivot` moves.
fn pivot_words(pivot: Option<crate::Pivot>) -> String {
    match pivot {
        None => "its centre".to_owned(),
        Some(crate::Pivot::Normalized(f)) => format!(
            "{}% across and {}% down its box",
            number(f.x * 100.0),
            number(f.y * 100.0)
        ),
        Some(crate::Pivot::Local(p)) => {
            format!("{}, {} px in its own space", number(p.x), number(p.y))
        }
    }
}

static EMPTY_CLOCK: InstanceClock = InstanceClock {
    start: None,
    delay_ms: None,
    repeat: None,
    direction: None,
    speed: None,
    ends: None,
};

/// A number written whole or with at most two decimals, never `-0`.
fn number(n: f64) -> String {
    let s = format!("{n:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s {
        "-0" => "0".into(),
        s => s.into(),
    }
}
