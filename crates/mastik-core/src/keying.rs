//! Where a track may go, and what keeps the stored design equal to its timeline
//! at its design time (`docs/design/motion.md`).
//!
//! [`owner`] names the timeline a layer belongs to, [`keyable`] answers whether
//! one property of it may carry a track (and, when not, why, in the words the
//! tooltip shows), and [`settle`] is the commit pass every door runs
//! (`propagate::owed`): an edit of a keyed absolute field moves its track with it.

use crate::id::NodeId;
use crate::item::{ItemId, Keyed};
use crate::motion::{Ease, Key, Property, Timeline, Track, Value};
use crate::op::{Operation, Transaction};
use crate::variable::BrushSource;
use crate::{Brush, Document};

/// Whether `id` owns a timeline: a top-level frame, or a main (a plain
/// component, or one variant of a set). Never a set, never a nested frame.
pub fn is_owner(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.get(id) else {
        return false;
    };
    if crate::variant::is_set(doc, id) || n.link().is_some() {
        return false;
    }
    if n.component() {
        return true;
    }
    matches!(n.kind(), crate::NodeKind::Artboard { .. })
        && n.parent().is_some_and(|p| doc.is_page(p))
}

/// The timeline `id` belongs to: its nearest owner at or above it. `None` for a
/// layer under no owner, and for a layer inside an instance, whose motion is its
/// main's. An instance root itself belongs to the timeline around it.
pub fn owner(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut at = Some(id);
    let mut first = true;
    // Bounded by the node count, as every ancestor walk is.
    for _ in 0..=doc.len() {
        let n = doc.get(at?)?;
        if is_owner(doc, n.id()) {
            return Some(n.id());
        }
        // The inside of an instance is its main's; the root is keyed from around.
        let inside = n.link().is_some() && crate::component::instance_root(doc, n.id()).is_some();
        if inside && !(first && is_instance_root(doc, n.id())) {
            return None;
        }
        first = false;
        at = n.parent();
    }
    None
}

fn is_instance_root(doc: &Document, id: NodeId) -> bool {
    crate::component::instance_root(doc, id) == Some(id)
}

/// The instance whose inside `id` is: the nearest instance root above it, or
/// at it for a layer that is not a root itself. Its tracks there are copies of
/// its main's, played on that instance's clock, and editing one overrides it.
pub fn inside_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let from = match is_instance_root(doc, id) {
        true => doc.get(id)?.parent()?,
        false => id,
    };
    crate::component::instance_root(doc, from)
}

/// The scope `id`'s own keys sit on: its owner, else the instance whose inside
/// it is ([`inside_of`]), which plays its main's timeline.
pub fn scope_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    owner(doc, id).or_else(|| inside_of(doc, id))
}

/// Whether the timeline panel can show `id`: an owner, or an instance root
/// whose main is there, shown as its view of that main's timeline.
pub fn is_scope(doc: &Document, id: NodeId) -> bool {
    is_owner(doc, id) || (is_instance_root(doc, id) && crate::component::main_of(doc, id).is_some())
}

/// The timeline settings `scope` plays: its own, or the default a first key
/// makes. An instance root's are its shown main's.
pub fn timeline_of(doc: &Document, scope: NodeId) -> Timeline {
    let at = match is_instance_root(doc, scope) {
        true => crate::component::main_of(doc, scope).unwrap_or(scope),
        false => scope,
    };
    doc.get(at)
        .and_then(|n| n.timeline().copied())
        .unwrap_or_default()
}

/// Whether tracks written on `id` belong to the timeline around it rather than
/// its main's: true on an instance root.
pub fn by_parent(doc: &Document, id: NodeId) -> bool {
    is_instance_root(doc, id)
}

/// [`by_parent`] seen from `scope`'s timeline: an instance root that is itself
/// the scope shows its main's side.
pub fn by_parent_in(doc: &Document, id: NodeId, scope: NodeId) -> bool {
    id != scope && by_parent(doc, id)
}

/// Why a property cannot carry a track. [`Self::reason`] is the tooltip's text
/// after *Not keyable:*.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The layer is under no top-level frame, no main and no instance.
    NoOwner,
    /// A mask has no element of its own.
    Mask,
    /// A chart's parts are generated again from its description.
    ChartPart,
    /// A list's copies are made again from its template.
    ListCopy,
    /// The field is bound to a variable; a track would hide the binding.
    Bound,
    /// Only a solid fill's colour is keyed.
    NotSolid,
    /// The fill is gone from the layer.
    NoFill,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::NoOwner => {
                "only layers in a top-level frame or a main component have a timeline"
            }
            Refusal::Mask => "a mask has no element of its own to animate",
            Refusal::ChartPart => "a chart's parts are made again from its data",
            Refusal::ListCopy => "a list's copies are made again from its template",
            Refusal::Bound => "the field is bound to a variable; detach it first",
            Refusal::NotSolid => "only a solid fill's colour can be keyed",
            Refusal::NoFill => "the fill is gone",
        }
    }
}

/// Whether `property` of layer `id` may carry a track, and on which timeline:
/// its scope's id when it may ([`scope_of`]), so a layer inside an instance
/// keys an override of its main's track. The editor adds code export's own
/// refusal (a layer drawn inside a group written as one picture), which it alone
/// can judge.
pub fn keyable(doc: &Document, id: NodeId, property: Property) -> Result<NodeId, Refusal> {
    let n = doc.get(id).ok_or(Refusal::NoOwner)?;
    if n.mask() {
        return Err(Refusal::Mask);
    }
    if crate::chart::owner(doc, id).is_some() {
        return Err(Refusal::ChartPart);
    }
    if crate::list::copy_owner(doc, id).is_some() {
        return Err(Refusal::ListCopy);
    }
    let owner = scope_of(doc, id)
        .filter(|s| is_scope(doc, *s))
        .ok_or(Refusal::NoOwner)?;
    match property {
        Property::Opacity if n.opacity_var().is_some() => Err(Refusal::Bound),
        Property::Fill(item) => {
            let fill = n
                .paint()
                .fills
                .iter()
                .find(|f| f.id == item)
                .ok_or(Refusal::NoFill)?;
            match &fill.brush {
                BrushSource::Bound { .. } => Err(Refusal::Bound),
                BrushSource::Literal(Brush::Solid(_)) => Ok(owner),
                BrushSource::Literal(_) => Err(Refusal::NotSolid),
            }
        }
        _ => Ok(owner),
    }
}

/// The solid colour of fill `item` in `fills`, if it is one.
pub fn solid(fills: &[Keyed<crate::node::Fill>], item: ItemId) -> Option<peniko::Color> {
    match &fills.iter().find(|f| f.id == item)?.brush {
        BrushSource::Literal(Brush::Solid(c)) => Some(*c),
        _ => None,
    }
}

/// `track` with its key at `ms` set to `value`, one added there if none is.
pub fn with_key(track: &Track, ms: u32, value: Value) -> Track {
    let mut t = track.clone();
    match t.keys.iter_mut().find(|k| k.ms == ms) {
        Some(k) => k.value = value,
        None => {
            let at = t.keys.partition_point(|k| k.ms < ms);
            t.keys.insert(
                at,
                Key {
                    ms,
                    value,
                    ease: Ease::default(),
                },
            );
        }
    }
    t
}

/// What the edit in `tx` owes the tracks of the absolute fields it changes, so
/// the stored design stays the timeline at its design time. An opacity's track
/// shifts by the change; a fill colour's takes it as its design-time key.
/// Offsets (position, rotation, scale) need nothing: they ride on the design.
///
/// A layer whose tracks `tx` writes itself, or whose owner's timeline it writes,
/// is the editor's key edit or re-derivation, which states both sides already.
pub fn settle(doc: &Document, tx: &Transaction) -> Vec<Operation> {
    let mut out: Vec<(NodeId, Vec<Keyed<Track>>)> = Vec::new();
    let wrote_tracks = |id: NodeId| {
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetTracks { id: i, .. } if *i == id))
    };
    let wrote_timeline = |id: NodeId| {
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetTimeline { id: i, .. } if *i == id))
    };
    for op in &tx.0 {
        let (id, opacity, fills) = match op {
            Operation::SetOpacity { id, opacity } => (*id, Some(*opacity), None),
            Operation::SetFills { id, fills } => (*id, None, Some(fills)),
            _ => continue,
        };
        let Some(n) = doc.get(id) else { continue };
        if n.tracks().is_empty() || wrote_tracks(id) {
            continue;
        }
        let Some(own) = scope_of(doc, id) else {
            continue;
        };
        if wrote_timeline(own) {
            continue;
        }
        let design_ms = timeline_of(doc, own).design_ms;
        let at = match out.iter().position(|(i, _)| *i == id) {
            Some(i) => i,
            None => {
                out.push((id, n.tracks().to_vec()));
                out.len() - 1
            }
        };
        let tracks = &mut out[at].1;
        if let Some(o) = opacity {
            let delta = f64::from(o) - f64::from(n.opacity());
            if delta != 0.0 {
                for t in tracks
                    .iter_mut()
                    .filter(|t| t.property == Property::Opacity)
                {
                    for k in &mut t.value.keys {
                        if let Value::Number(v) = &mut k.value {
                            *v = (*v + delta).clamp(0.0, 1.0);
                        }
                    }
                }
            }
        }
        if let Some(fills) = fills {
            for t in tracks.iter_mut() {
                let Property::Fill(item) = t.property else {
                    continue;
                };
                let (Some(new), old) = (solid(fills, item), solid(&n.paint().fills, item)) else {
                    continue;
                };
                if old != Some(new) {
                    t.value = with_key(&t.value, design_ms, Value::Color(new));
                }
            }
        }
    }
    out.into_iter()
        .filter(|(id, tracks)| {
            doc.get(*id)
                .is_some_and(|n| n.tracks() != tracks.as_slice())
        })
        .map(|(id, tracks)| Operation::SetTracks { id, tracks })
        .collect()
}

/// What detaching the instance `root` does to the tracks in it. Its main's
/// tracks, which played on the instance's clock, are written onto the timeline
/// around it, each key's time retimed by the clock's delay and speed; the
/// root's own tracks keep playing there. Answers the operations and what could
/// not be carried, one phrase each: a repeat or a direction the timeline around
/// plays its own way, a negative delay, and a root property both owners key,
/// whose main's track goes.
pub fn detach_tracks(doc: &Document, root: NodeId) -> (Vec<Operation>, Vec<String>) {
    use crate::motion::{Direction, InstanceClock, Repeat};
    let mut ops = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let (Some(main), Some(r)) = (crate::component::main_of(doc, root), doc.get(root)) else {
        return (ops, dropped);
    };
    let clock = r.clock().over(&timeline_of(doc, main));
    let mut drop = |what: String| {
        if !dropped.contains(&what) {
            dropped.push(what);
        }
    };
    let delay = match clock.delay_ms {
        d if d < 0 => {
            drop("its negative delay".into());
            0.0
        }
        d => f64::from(d),
    };
    let retime = |t: &Track| {
        let mut keys: Vec<Key> = Vec::with_capacity(t.keys.len());
        for k in &t.keys {
            let ms = (delay + f64::from(k.ms) / clock.speed)
                .round()
                .clamp(0.0, f64::from(u32::MAX)) as u32;
            keys.retain(|o| o.ms != ms);
            keys.push(Key { ms, ..*k });
        }
        Track { keys, ..t.clone() }
    };
    let mut moved = false;
    for id in crate::build::subtree_nodes(doc, &[root]) {
        let Some(n) = doc.get(id) else { continue };
        // This instance's own members only: a nested instance's inside plays its
        // own main's timeline still.
        if !(id == root || inside_of(doc, id) == Some(root)) || n.tracks().is_empty() {
            continue;
        }
        let nested = id != root && is_instance_root(doc, id);
        let mut tracks: Vec<Keyed<Track>> = Vec::with_capacity(n.tracks().len());
        for t in n.tracks() {
            match (id == root, nested, t.by_parent) {
                // A nested root's main side is its own main's.
                (_, true, false) => tracks.push(t.clone()),
                // The root's own side keeps its times, no longer a root's.
                (true, _, true) => tracks.push(Keyed::new(
                    t.id,
                    Track {
                        by_parent: false,
                        ..t.value.clone()
                    },
                )),
                (true, _, false)
                    if n.tracks()
                        .iter()
                        .any(|o| o.by_parent && o.property == t.property) =>
                {
                    drop(format!(
                        "{}'s {} from its main",
                        n.name(),
                        property_word(t.property)
                    ));
                }
                _ => {
                    moved = true;
                    tracks.push(Keyed::new(t.id, retime(&t.value)));
                }
            }
        }
        if tracks != n.tracks() {
            ops.push(Operation::SetTracks { id, tracks });
        }
    }
    if moved {
        if clock.repeat != Repeat::Once {
            drop("its repeat".into());
        }
        if clock.direction != Direction::Normal {
            drop("its direction".into());
        }
    }
    if *r.clock() != InstanceClock::default() {
        ops.push(Operation::SetClock {
            id: root,
            clock: InstanceClock::default(),
        });
    }
    (ops, dropped)
}

/// A property as a sentence names it.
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
