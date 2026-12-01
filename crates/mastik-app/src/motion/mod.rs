//! Motion mode: the playhead's render layer, and the commit-door rewrite that
//! turns an edit made at the playhead into a key edit (`docs/design/motion.md`).
//!
//! The playhead is view state. [`playhead_ops`] poses the scope's layers at its
//! time as a standing preview beneath every gesture's; [`rewrite`] reads an edit
//! of a posed layer as a change of the drawn layer and writes it as keys where
//! the property is keyed, and as a design change where it is not.

#[cfg(test)]
mod app_tests;
pub(crate) mod panel;
#[cfg(test)]
mod tests;

use mastik_core::build::Orientation;
use mastik_core::keying;
use mastik_core::kurbo::{Affine, Point, Rect, Vec2};
use mastik_core::motion::{Ease, Key, Pose, Property, Track, Value};
use mastik_core::{
    Document, GeometryPatch, ItemId, Keyed, NodeId, Operation, Resolved, Transaction,
};
use mastik_play::motion::{pose, sample};

/// What a resize at the playhead keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ResizeKeys {
    /// Scale factors, as CSS `scale` plays them: type, strokes and radii grow too.
    #[default]
    Scale,
    /// The layer's size. Size has no track yet, so the switch is shown disabled.
    Size,
}

/// One key, by its layer, its track and its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct KeyRef {
    pub node: NodeId,
    pub track: ItemId,
    pub ms: u32,
}

/// Motion mode's state for one document, kept with its session and never saved.
#[derive(Clone, Debug, Default)]
pub(crate) struct Motion {
    /// Motion mode is on.
    pub on: bool,
    /// The timeline the panel shows: the nearest owner of the selection, kept
    /// while the selection has none.
    pub scope: Option<NodeId>,
    /// The playhead, in ms on the scope's timeline.
    pub playhead: f64,
    /// Playing from `(when, the playhead then)`; `None` while stopped.
    pub playing: Option<(std::time::Instant, f64)>,
    /// An edit of a property with no track makes one.
    pub auto_key: bool,
    pub resize: ResizeKeys,
    /// The keys picked in the panel.
    pub selected: Vec<KeyRef>,
    /// The panel has keyboard focus: `Home`, `End` and the arrows are its.
    pub focused: bool,
    /// Rows opened into one row per track.
    pub open: Vec<NodeId>,
    /// Code export's refusals for the selected layers (`mastik_export::motion_blocker`),
    /// worked out once per document revision since each asks the export's walk.
    pub blocked: (u64, Vec<(NodeId, Option<String>)>),
}

impl Motion {
    /// The scope and the playhead's whole ms, while Motion mode is on.
    pub fn at(&self) -> Option<(NodeId, u32)> {
        match (self.on, self.scope) {
            (true, Some(s)) => Some((s, self.playhead.max(0.0).round() as u32)),
            _ => None,
        }
    }
}

/// The layers `owner`'s timeline animates or may animate, in the layers pane's
/// order (top of the stack first) with their depth under the owner: its own
/// subtree, short of nested owners and the inside of instances.
pub(crate) fn members(doc: &Document, owner: NodeId) -> Vec<(NodeId, usize)> {
    let mut out = Vec::new();
    fn walk(
        doc: &Document,
        id: NodeId,
        depth: usize,
        owner: NodeId,
        out: &mut Vec<(NodeId, usize)>,
    ) {
        let Some(n) = doc.get(id) else { return };
        if id != owner && keying::is_owner(doc, id) {
            return;
        }
        out.push((id, depth));
        // An instance's inside plays its main's timeline.
        if id != owner && mastik_core::component::instance_root(doc, id) == Some(id) {
            return;
        }
        for c in n.children().iter().rev() {
            walk(doc, *c, depth + 1, owner, out);
        }
    }
    walk(doc, owner, 0, owner, &mut out);
    out
}

/// The tracks on `id` that play on `scope`'s timeline.
pub(crate) fn own_tracks(doc: &Document, scope: NodeId, id: NodeId) -> Vec<Keyed<Track>> {
    let bp = keying::by_parent_in(doc, id, scope);
    doc.get(id)
        .map(|n| {
            n.tracks()
                .iter()
                .filter(|t| t.by_parent == bp)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// What track `item` on the copy `id` is to its main's: following it,
/// overriding it, or the instance's own. `None` on a layer that is no copy.
pub(crate) fn track_state(
    doc: &Document,
    id: NodeId,
    item: ItemId,
) -> Option<mastik_core::reset::ItemState> {
    let src = doc.get(mastik_core::reset::source_of(doc, id)?)?;
    let cur = doc.get(id)?.tracks();
    let at = cur.iter().position(|t| t.id == item)?;
    mastik_core::reset::item_states(src.tracks(), cur)
        .get(at)
        .copied()
}

/// The copy `id`'s track `item` put back as its main has it, settled on
/// `scope`'s timeline so the fields it keys show the main's design again.
pub(crate) fn reset_track(
    doc: &Document,
    res: &Resolved,
    scope: NodeId,
    id: NodeId,
    item: ItemId,
) -> Option<Transaction> {
    let src = doc.get(mastik_core::reset::source_of(doc, id)?)?;
    let tracks = mastik_core::reset::reset_item(src.tracks(), doc.get(id)?.tracks(), item);
    let design_ms = keying::timeline_of(doc, scope).design_ms;
    Some(Transaction(settle_node(doc, res, id, tracks, design_ms)))
}

/// Whether `id` keys on `scope`'s timeline: a member of an owner's, of an
/// instance's view of its main's, or the scope itself.
pub(crate) fn on_scope(doc: &Document, id: NodeId, scope: NodeId) -> bool {
    id == scope || keying::scope_of(doc, id) == Some(scope)
}

/// The pivot `id` turns about, in its own space.
fn pivot_of(doc: &Document, res: &Resolved, id: NodeId) -> Point {
    let local = mastik_core::local_box(doc, res, id).unwrap_or(Rect::ZERO);
    let pivot = doc.get(id).and_then(|n| n.pivot());
    mastik_core::geometry::pivot_point(pivot, local)
}

/// The operations that draw `id` as `tracks` pose it at `ms` on `scope`'s
/// timeline over `design`.
fn drawn(
    doc: &Document,
    res: &Resolved,
    (scope, id): (NodeId, NodeId),
    design: Affine,
    tracks: &[Keyed<Track>],
    fills: &[Keyed<mastik_core::node::Fill>],
    ms: f64,
) -> Vec<Operation> {
    let bp = keying::by_parent_in(doc, id, scope);
    let p = pose(tracks, bp, ms).combine(&other_pose(doc, scope, id, ms));
    pose_ops(doc, res, id, design, &p, fills)
}

/// What an instance root's other owner adds to its pose at `ms` on `scope`'s
/// timeline: its main's tracks on its own clock, as the playhead draws them.
/// Neutral for every layer but an instance root keyed from around.
fn other_pose(doc: &Document, scope: NodeId, id: NodeId, ms: f64) -> Pose {
    if !keying::by_parent_in(doc, id, scope) {
        return Pose::default();
    }
    match (doc.get(id), instance_ms(doc, id, ms)) {
        (Some(n), Some(t)) => pose(n.tracks(), false, t),
        _ => Pose::default(),
    }
}

/// The operations that draw `id` under `p` over `design`.
fn pose_ops(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    design: Affine,
    p: &mastik_core::motion::Pose,
    fills: &[Keyed<mastik_core::node::Fill>],
) -> Vec<Operation> {
    let mut ops = Vec::new();
    if !p.transform_is_neutral() {
        let pivot = pivot_of(doc, res, id);
        ops.push(Operation::SetTransform {
            id,
            transform: mastik_core::motion::compose(design, pivot, p),
        });
    }
    if let Some(o) = p.opacity {
        ops.push(Operation::SetOpacity {
            id,
            opacity: o as f32,
        });
    }
    if !p.fills.is_empty() {
        let mut fills = fills.to_vec();
        let mut changed = false;
        for (item, c) in &p.fills {
            if let Some(f) = fills.iter_mut().find(|f| f.id == *item)
                && let mastik_core::BrushSource::Literal(mastik_core::Brush::Solid(old)) =
                    &mut f.brush
            {
                changed |= *old != *c;
                *old = *c;
            }
        }
        if changed {
            ops.push(Operation::SetFills { id, fills });
        }
    }
    ops
}

/// The playhead's render layer: every layer of `owner`'s timeline posed at `ms`,
/// and each nested instance's inside posed by its main's timeline on its own
/// clock, as if shown `ms` ago. Built without the follows a commit owes: it is
/// never committed.
pub(crate) fn playhead_ops(doc: &Document, res: &Resolved, owner: NodeId, ms: f64) -> Transaction {
    let mut poses: Vec<(NodeId, Pose)> = Vec::new();
    let mut add = |id: NodeId, p: Pose| match poses.iter_mut().find(|(x, _)| *x == id) {
        Some((_, was)) => *was = was.combine(&p),
        None => poses.push((id, p)),
    };
    let mut nested = Vec::new();
    for (id, _) in members(doc, owner) {
        let Some(n) = doc.get(id) else { continue };
        if id != owner && mastik_core::component::instance_root(doc, id) == Some(id) {
            nested.push(id);
        }
        if !n.tracks().is_empty() {
            add(
                id,
                pose(n.tracks(), keying::by_parent_in(doc, id, owner), ms),
            );
        }
    }
    // Each instance's inside, and the instances inside it, on their own clocks.
    while let Some(instance) = nested.pop() {
        let Some(t) = instance_ms(doc, instance, ms) else {
            continue;
        };
        for (id, _) in members(doc, instance) {
            let Some(n) = doc.get(id) else { continue };
            if id != instance && mastik_core::component::instance_root(doc, id) == Some(id) {
                nested.push(id);
                // Its own tracks from this main's timeline; the rest are its main's.
                add(id, pose(n.tracks(), true, t));
                continue;
            }
            if !n.tracks().is_empty() {
                add(id, pose(n.tracks(), false, t));
            }
        }
    }
    let mut ops = Vec::new();
    for (id, p) in poses {
        let Some(n) = doc.get(id) else { continue };
        ops.extend(pose_ops(doc, res, id, n.transform(), &p, &n.paint().fills));
    }
    Transaction(ops)
}

/// Where `instance`'s clock stands on its main's timeline `elapsed` ms after it
/// was shown; `None` while it draws its design.
pub(crate) fn instance_ms(doc: &Document, instance: NodeId, elapsed: f64) -> Option<f64> {
    let main = mastik_core::component::main_of(doc, instance)?;
    let timeline = keying::timeline_of(doc, main);
    let clock = doc.get(instance)?.clock().over(&timeline);
    match mastik_play::motion::timeline_at(&clock, f64::from(timeline.length_ms), elapsed) {
        mastik_play::motion::At::Ms(t) => Some(t),
        mastik_play::motion::At::Design => None,
    }
}

/// Where the rewrite edits: the scope, the playhead and the header's switches.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ctx {
    pub owner: NodeId,
    pub at: u32,
    pub design_ms: u32,
    pub auto_key: bool,
    pub resize_scale: bool,
}

impl Ctx {
    pub fn of(doc: &Document, motion: &Motion) -> Option<Self> {
        let (owner, at) = motion.at()?;
        Some(Ctx {
            owner,
            at,
            design_ms: keying::timeline_of(doc, owner).design_ms,
            auto_key: motion.auto_key,
            resize_scale: motion.resize == ResizeKeys::Scale,
        })
    }
}

/// An edit rewritten at the playhead: what to commit, and the properties it keyed.
#[derive(Debug, Default)]
pub(crate) struct Rewritten {
    pub tx: Transaction,
    pub keyed: Vec<(NodeId, Property)>,
}

/// Wrap `deg` to the turn nearest `near`, so a drag keeps the turns a track holds.
fn nearest_turn(deg: f64, near: f64) -> f64 {
    near + (deg - near + 180.0).rem_euclid(360.0) - 180.0
}

/// `tracks` with `property`'s key at `ms` set to `value`, the track made when
/// missing, its first key then the design's own at `design_ms`.
fn set_key(
    tracks: &mut Vec<Keyed<Track>>,
    ids: &mut mastik_core::IdSource,
    (property, by_parent): (Property, bool),
    (ms, value): (u32, Value),
    (design_ms, design): (u32, Value),
) {
    match tracks
        .iter_mut()
        .find(|t| t.property == property && t.by_parent == by_parent)
    {
        Some(t) => t.value = keying::with_key(&t.value, ms, value),
        None => {
            let mut keys = vec![Key {
                ms: design_ms,
                value: design,
                ease: Ease::default(),
            }];
            if ms != design_ms {
                keys.push(Key {
                    ms,
                    value,
                    ease: Ease::default(),
                });
                keys.sort_by_key(|k| k.ms);
            } else {
                keys[0].value = value;
            }
            tracks.push(Keyed::new(
                ids.mint_item(),
                Track {
                    property,
                    keys,
                    by_parent,
                },
            ));
        }
    }
}

/// Re-zero the offset tracks at the design time: whatever they say there moves
/// into the design, so the stored design stays the timeline at its design time.
/// Answers the translation and rotation (degrees) moved into the design.
fn normalize(tracks: &mut [Keyed<Track>], design_ms: u32) -> (Vec2, f64) {
    let mut moved = (Vec2::ZERO, 0.0);
    for t in tracks.iter_mut() {
        let at = match t.property {
            Property::X | Property::Y | Property::Rotation => {
                sample(t, f64::from(design_ms)).number().unwrap_or(0.0)
            }
            _ => continue,
        };
        if at.abs() < 1e-9 {
            continue;
        }
        for k in &mut t.value.keys {
            if let Value::Number(v) = &mut k.value {
                *v -= at;
            }
        }
        match t.property {
            Property::X => moved.0.x += at,
            Property::Y => moved.0.y += at,
            _ => moved.1 += at,
        }
    }
    moved
}

/// The box before and after the size `tx` gives `id`, when it changes it.
fn resized(doc: &Document, res: &Resolved, id: NodeId, tx: &Transaction) -> Option<(Rect, Rect)> {
    let size = tx.0.iter().rev().find_map(|op| match op {
        Operation::SetGeometry {
            id: i,
            geometry: GeometryPatch::Size(s),
        } if *i == id => Some(*s),
        _ => None,
    })?;
    let old = mastik_core::local_box(doc, res, id)?;
    let new = Rect::from_origin_size(old.origin(), size);
    ((new.width() - old.width()).abs() + (new.height() - old.height()).abs() > 1e-9)
        .then_some((old, new))
}

/// Rewrite `tx`, an edit made at the playhead, so each keyed property of a layer
/// on the scope's timeline changes its key there rather than the design.
///
/// A transform edit is read as the change it makes to the committed layer,
/// applied to the layer as drawn: the canvas's tools edit the committed layer.
/// A property with no track (and no Auto-key) changes the design, as outside
/// Motion mode; at the design time a keyed property's key and the design move
/// together.
pub(crate) fn rewrite(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    tx: Transaction,
    cx: Ctx,
) -> Rewritten {
    let mut touched: Vec<NodeId> = Vec::new();
    for op in &tx.0 {
        let id = match op {
            Operation::SetTransform { id, .. }
            | Operation::SetOpacity { id, .. }
            | Operation::SetFills { id, .. }
            | Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Size(_),
            } => *id,
            _ => continue,
        };
        if !touched.contains(&id) && on_scope(doc, id, cx.owner) {
            touched.push(id);
        }
    }
    // A layer the edit makes, or with no tracks while Auto-key is off, is a
    // plain design edit.
    touched.retain(|id| {
        doc.get(*id)
            .is_some_and(|n| cx.auto_key || !n.tracks().is_empty())
    });
    if touched.is_empty() {
        return Rewritten {
            tx,
            keyed: Vec::new(),
        };
    }
    let at = f64::from(cx.at);
    let new_tracks_allowed = cx.auto_key && cx.at != cx.design_ms;
    let mut out: Vec<Operation> = Vec::new();
    let mut extra: Vec<Operation> = Vec::new();
    let mut keyed: Vec<(NodeId, Property)> = Vec::new();
    let mut handled: Vec<(NodeId, u8)> = Vec::new();
    const TRANSFORM: u8 = 0;
    const KIND: u8 = 1;
    const OPACITY: u8 = 2;
    const FILLS: u8 = 3;
    for &id in &touched {
        let Some(n) = doc.get(id) else { continue };
        let bp = keying::by_parent_in(doc, id, cx.owner);
        let all = n.tracks().to_vec();
        let mut tracks = all.clone();
        let old = pose(&tracks, bp, at);
        // An instance root keyed by both owners is drawn with its main's pose
        // too; the edit is read off what is drawn and keyed on the scope's side.
        let other = other_pose(doc, cx.owner, id, at);
        let shown = old.combine(&other);
        let has = |tracks: &[Keyed<Track>], p: Property| {
            tracks.iter().any(|t| t.property == p && t.by_parent == bp)
        };
        let may = |p: Property| new_tracks_allowed && keying::keyable(doc, id, p).is_ok();
        let mut changed_props: Vec<Property> = Vec::new();

        // The transform, a resize at the playhead included.
        let new_t = tx.0.iter().rev().find_map(|op| match op {
            Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
            _ => None,
        });
        let size = resized(doc, res, id, &tx);
        if new_t.is_some() || size.is_some() {
            let design = n.transform();
            let pivot = pivot_of(doc, res, id);
            let edited = new_t.unwrap_or(design);
            let delta = edited * design.inverse();
            let target = delta * mastik_core::motion::compose(design, pivot, &shown);
            let scale_keyed = has(&tracks, Property::ScaleX)
                || has(&tracks, Property::ScaleY)
                || may(Property::ScaleX);
            let to_scale = size.filter(|_| cx.resize_scale && cx.at != cx.design_ms && scale_keyed);
            // The point the drawn layer turns about, after the edit.
            let (pp, ratio) = match (to_scale, size) {
                (Some((o, nw)), _) => {
                    let r = Vec2::new(
                        nw.width() / o.width().max(1e-9),
                        nw.height() / o.height().max(1e-9),
                    );
                    let p = Point::new(
                        nw.x0 + (pivot.x - o.x0) * r.x,
                        nw.y0 + (pivot.y - o.y0) * r.y,
                    );
                    (p, r)
                }
                (None, Some((_, nw))) => (
                    mastik_core::geometry::pivot_point(n.pivot(), nw),
                    Vec2::new(1.0, 1.0),
                ),
                (None, None) => (pivot, Vec2::new(1.0, 1.0)),
            };
            let angle_d = Orientation::of(design).angle;
            let [a, b, c, d, _, _] = design.as_coeffs();
            let rest = Affine::rotate(-angle_d) * Affine::new([a, b, c, d, 0.0, 0.0]);
            let theta = Orientation::of(target).angle;
            let [ta, tb, tc, td, _, _] = target.as_coeffs();
            let s =
                Affine::rotate(-theta) * Affine::new([ta, tb, tc, td, 0.0, 0.0]) * rest.inverse();
            let [sa, _, _, sd, _, _] = s.as_coeffs();
            // With a resize turned to scale, the box keeps its design size.
            let (sa, sd) = match to_scale {
                Some(_) => (sa * ratio.x, sd * ratio.y),
                None => (sa, sd),
            };
            let q = target * pp;
            let anchor = design * if to_scale.is_some() { pivot } else { pp };
            // What is drawn, less the other owner's part: offsets and turns add,
            // scales multiply (`Pose::combine`).
            let off = q - anchor - other.offset;
            let rot = nearest_turn(
                (theta - angle_d).to_degrees() - other.rotation,
                old.rotation,
            );
            let (sa, sd) = (sa / other.scale.x.max(1e-9), sd / other.scale.y.max(1e-9));
            for (p, v, was) in [
                (Property::X, off.x, old.offset.x),
                (Property::Y, off.y, old.offset.y),
                (Property::Rotation, rot, old.rotation),
                (Property::ScaleX, sa, old.scale.x),
                (Property::ScaleY, sd, old.scale.y),
            ] {
                if (v - was).abs() < 1e-6 || !(has(&tracks, p) || may(p)) {
                    continue;
                }
                let neutral = p.neutral().unwrap_or(0.0);
                set_key(
                    &mut tracks,
                    ids,
                    (p, bp),
                    (cx.at, Value::Number(v)),
                    (cx.design_ms, Value::Number(neutral)),
                );
                changed_props.push(p);
            }
            normalize(&mut tracks, cx.design_ms);
            // The design that draws `target` under the final pose.
            let fin = pose(&tracks, bp, at).combine(&other);
            // A resize turned to scale keeps the design's box, and its pivot.
            let new_pivot = if to_scale.is_some() { pivot } else { pp };
            let angle_new = theta - fin.rotation.to_radians();
            let new_anchor = q - fin.offset;
            let new_design = Affine::translate(new_anchor.to_vec2())
                * Affine::rotate(angle_new)
                * rest
                * Affine::translate(-new_pivot.to_vec2());
            let same = new_design
                .as_coeffs()
                .iter()
                .zip(design.as_coeffs())
                .all(|(x, y)| (x - y).abs() < 1e-9);
            if !same {
                extra.push(Operation::SetTransform {
                    id,
                    transform: new_design,
                });
            }
            handled.push((id, TRANSFORM));
            if to_scale.is_some() {
                handled.push((id, KIND));
            }
        }

        // Opacity, absolute.
        if let Some(o) = tx.0.iter().rev().find_map(|op| match op {
            Operation::SetOpacity { id: i, opacity } if *i == id => Some(*opacity),
            _ => None,
        }) {
            // Compared with what is drawn, keyed as the scope's factor of it.
            let was = shown.opacity.unwrap_or(f64::from(n.opacity()));
            let v = f64::from(o);
            let mine = match other.opacity {
                Some(m) if m > 1e-9 => v / m,
                _ => v,
            };
            if has(&tracks, Property::Opacity) || ((v - was).abs() > 1e-6 && may(Property::Opacity))
            {
                if (v - was).abs() > 1e-6 {
                    set_key(
                        &mut tracks,
                        ids,
                        (Property::Opacity, bp),
                        (cx.at, Value::Number(mine.clamp(0.0, 1.0))),
                        (cx.design_ms, Value::Number(f64::from(n.opacity()))),
                    );
                    changed_props.push(Property::Opacity);
                }
                let t = tracks
                    .iter()
                    .find(|t| t.property == Property::Opacity && t.by_parent == bp);
                let design = t
                    .and_then(|t| sample(t, f64::from(cx.design_ms)).number())
                    .unwrap_or(f64::from(n.opacity()));
                if (design - f64::from(n.opacity())).abs() > 1e-6 {
                    extra.push(Operation::SetOpacity {
                        id,
                        opacity: design as f32,
                    });
                }
                handled.push((id, OPACITY));
            }
        }

        // Fill colours, absolute.
        if let Some(fills) = tx.0.iter().rev().find_map(|op| match op {
            Operation::SetFills { id: i, fills } if *i == id => Some(fills.clone()),
            _ => None,
        }) {
            let mut design_fills = fills.clone();
            let mut any = false;
            for f in fills.iter() {
                let Some(c) = keying::solid(&fills, f.id) else {
                    continue;
                };
                let p = Property::Fill(f.id);
                let committed = keying::solid(&n.paint().fills, f.id);
                let was = shown
                    .fills
                    .iter()
                    .find(|(i, _)| *i == f.id)
                    .map(|(_, c)| *c)
                    .or(committed);
                let differs = was != Some(c);
                if !(has(&tracks, p) || (differs && may(p))) {
                    continue;
                }
                if differs {
                    set_key(
                        &mut tracks,
                        ids,
                        (p, bp),
                        (cx.at, Value::Color(c)),
                        (cx.design_ms, Value::Color(committed.unwrap_or(c))),
                    );
                    changed_props.push(p);
                }
                let t = tracks.iter().find(|t| t.property == p && t.by_parent == bp);
                let design = t
                    .and_then(|t| sample(t, f64::from(cx.design_ms)).color())
                    .or(committed);
                if let (Some(design), Some(df)) =
                    (design, design_fills.iter_mut().find(|d| d.id == f.id))
                {
                    df.brush = mastik_core::Brush::Solid(design).into();
                }
                any = true;
            }
            if any {
                if design_fills != n.paint().fills {
                    extra.push(Operation::SetFills {
                        id,
                        fills: design_fills,
                    });
                }
                handled.push((id, FILLS));
            }
        }

        if tracks != all {
            extra.push(Operation::SetTracks { id, tracks });
        }
        for p in changed_props {
            if !keyed.contains(&(id, p)) {
                keyed.push((id, p));
            }
        }
    }
    for op in tx.0 {
        let kind = match &op {
            Operation::SetTransform { id, .. } => Some((*id, TRANSFORM)),
            Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Size(_),
            } => Some((*id, KIND)),
            Operation::SetOpacity { id, .. } => Some((*id, OPACITY)),
            Operation::SetFills { id, .. } => Some((*id, FILLS)),
            _ => None,
        };
        if kind.is_some_and(|k| handled.contains(&k)) {
            continue;
        }
        out.push(op);
    }
    out.extend(extra);
    Rewritten {
        tx: Transaction(out),
        keyed,
    }
}

/// What a preview of `tx` at the playhead draws: `tx` rewritten as its commit
/// will be, each layer it keys or moves drawn at the playhead under its new
/// tracks. Never committed, so its minted track ids are thrown away.
pub(crate) fn preview_ops(
    doc: &Document,
    res: &Resolved,
    tx: &Transaction,
    cx: Ctx,
) -> Transaction {
    let mut scratch = mastik_core::IdSource::new(u64::MAX);
    let rw = rewrite(doc, res, &mut scratch, tx.clone(), cx);
    let mut ops: Vec<Operation> = Vec::new();
    let mut posed: Vec<NodeId> = Vec::new();
    for op in &rw.tx.0 {
        match op {
            Operation::SetTracks { id, .. } => posed.push(*id),
            Operation::SetTransform { id, .. }
            | Operation::SetOpacity { id, .. }
            | Operation::SetFills { id, .. }
                if on_scope(doc, *id, cx.owner) =>
            {
                posed.push(*id);
                ops.push(op.clone());
            }
            _ => ops.push(op.clone()),
        }
    }
    posed.sort();
    posed.dedup();
    for id in posed {
        let Some(n) = doc.get(id) else { continue };
        let design = rw
            .tx
            .0
            .iter()
            .rev()
            .find_map(|op| match op {
                Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
                _ => None,
            })
            .unwrap_or_else(|| n.transform());
        let tracks = rw
            .tx
            .0
            .iter()
            .rev()
            .find_map(|op| match op {
                Operation::SetTracks { id: i, tracks } if *i == id => Some(tracks.clone()),
                _ => None,
            })
            .unwrap_or_else(|| n.tracks().to_vec());
        let fills = rw
            .tx
            .0
            .iter()
            .rev()
            .find_map(|op| match op {
                Operation::SetFills { id: i, fills } if *i == id => Some(fills.clone()),
                _ => None,
            })
            .unwrap_or_else(|| n.paint().fills.clone());
        ops.extend(drawn(
            doc,
            res,
            (cx.owner, id),
            design,
            &tracks,
            &fills,
            f64::from(cx.at),
        ));
    }
    Transaction(ops)
}

/// The undo step's name for a key edit: *Key Card x*, *Key Card* for several
/// properties of one layer, *Key 3 layers* for several layers.
pub(crate) fn step_name(doc: &Document, keyed: &[(NodeId, Property)]) -> Option<String> {
    let (first, prop) = *keyed.first()?;
    let name = doc
        .get(first)
        .map(|n| n.name().to_string())
        .unwrap_or_default();
    let layers = {
        let mut l: Vec<NodeId> = keyed.iter().map(|(n, _)| *n).collect();
        l.sort();
        l.dedup();
        l.len()
    };
    Some(match (layers, keyed.len()) {
        (1, 1) => format!("Key {name} {}", property_name(doc, first, prop)),
        (1, _) => format!("Key {name}"),
        (n, _) => format!("Key {n} layers"),
    })
}

/// A property's name as the panel and the undo steps write it.
pub(crate) fn property_name(doc: &Document, id: NodeId, p: Property) -> String {
    match p {
        Property::X => "x".into(),
        Property::Y => "y".into(),
        Property::Rotation => "rotation".into(),
        Property::ScaleX => "scale x".into(),
        Property::ScaleY => "scale y".into(),
        Property::Opacity => "opacity".into(),
        Property::Fill(item) => {
            let fills = doc
                .get(id)
                .map(|n| n.paint().fills.clone())
                .unwrap_or_default();
            match fills.iter().position(|f| f.id == item) {
                Some(i) if fills.len() > 1 => format!("fill {}", i + 1),
                _ => "fill".into(),
            }
        }
    }
}

/// What `property` of `id` shows at `ms` on `scope`'s timeline: its track's
/// value, or the design's own (`None` for a fill that is not solid).
pub(crate) fn value_at(
    doc: &Document,
    scope: NodeId,
    id: NodeId,
    property: Property,
    ms: f64,
) -> Option<Value> {
    let n = doc.get(id)?;
    let bp = keying::by_parent_in(doc, id, scope);
    if let Some(t) = n
        .tracks()
        .iter()
        .find(|t| t.property == property && t.by_parent == bp)
    {
        return Some(sample(t, ms));
    }
    Some(match property {
        Property::Opacity => Value::Number(f64::from(n.opacity())),
        Property::Fill(item) => Value::Color(keying::solid(&n.paint().fills, item)?),
        p => Value::Number(p.neutral().unwrap_or(0.0)),
    })
}

/// The track of `property` on `id` that plays on `scope`'s timeline.
pub(crate) fn track_of(
    doc: &Document,
    scope: NodeId,
    id: NodeId,
    property: Property,
) -> Option<Keyed<Track>> {
    let bp = keying::by_parent_in(doc, id, scope);
    doc.get(id)?
        .tracks()
        .iter()
        .find(|t| t.property == property && t.by_parent == bp)
        .cloned()
}

/// `id` with its tracks replaced by `tracks`, settled: empty tracks dropped, the
/// offsets re-zeroed at the design time with the design moved to match, and the
/// absolute fields set to what their tracks say there.
pub(crate) fn settle_node(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    mut tracks: Vec<Keyed<Track>>,
    design_ms: u32,
) -> Vec<Operation> {
    let Some(n) = doc.get(id) else {
        return Vec::new();
    };
    tracks.retain(|t| !t.keys.is_empty());
    let (moved, turned) = normalize(&mut tracks, design_ms);
    let mut ops = Vec::new();
    if moved != Vec2::ZERO || turned != 0.0 {
        let design = n.transform();
        let pivot = pivot_of(doc, res, id);
        let angle = Orientation::of(design).angle;
        let [a, b, c, d, _, _] = design.as_coeffs();
        let rest = Affine::rotate(-angle) * Affine::new([a, b, c, d, 0.0, 0.0]);
        let at = design * pivot + moved;
        ops.push(Operation::SetTransform {
            id,
            transform: Affine::translate(at.to_vec2())
                * Affine::rotate(angle + turned.to_radians())
                * rest
                * Affine::translate(-pivot.to_vec2()),
        });
    }
    let ms = f64::from(design_ms);
    let mut fills = n.paint().fills.clone();
    let mut fills_changed = false;
    for t in &tracks {
        match (t.property, sample(t, ms)) {
            (Property::Opacity, Value::Number(v)) if (v - f64::from(n.opacity())).abs() > 1e-6 => {
                ops.push(Operation::SetOpacity {
                    id,
                    opacity: v.clamp(0.0, 1.0) as f32,
                });
            }
            (Property::Fill(item), Value::Color(c)) => {
                if let Some(f) = fills.iter_mut().find(|f| f.id == item)
                    && keying::solid(std::slice::from_ref(f), item).is_some_and(|old| old != c)
                {
                    f.brush = mastik_core::Brush::Solid(c).into();
                    fills_changed = true;
                }
            }
            _ => {}
        }
    }
    if fills_changed {
        ops.push(Operation::SetFills { id, fills });
    }
    if tracks != n.tracks() {
        ops.push(Operation::SetTracks { id, tracks });
    }
    ops
}

/// A key on `property` of `id` at `cx.at`, or none: a click on a field's key. A
/// property with no track starts one, keyed at the design time and the playhead
/// with what it shows now; a key at the playhead is removed; otherwise one is
/// added there with the value the track gives.
pub(crate) fn toggle_key(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    cx: Ctx,
    id: NodeId,
    property: Property,
) -> Option<Transaction> {
    keying::keyable(doc, id, property).ok()?;
    let n = doc.get(id)?;
    let bp = keying::by_parent_in(doc, id, cx.owner);
    let mut tracks = n.tracks().to_vec();
    // A linked pair keys together, as it edits together; the one clicked decides.
    let pair: &[Property] = match property {
        Property::ScaleX | Property::ScaleY => &[Property::ScaleX, Property::ScaleY],
        _ => std::slice::from_ref(&property),
    };
    let removing = tracks
        .iter()
        .find(|t| t.property == property && t.by_parent == bp)
        .is_some_and(|t| t.key_at(cx.at).is_some());
    for &p in pair {
        let now = value_at(doc, cx.owner, id, p, f64::from(cx.at))?;
        match tracks
            .iter_mut()
            .position(|t| t.property == p && t.by_parent == bp)
        {
            Some(i) if removing => tracks[i].value.keys.retain(|k| k.ms != cx.at),
            Some(i) => tracks[i].value = keying::with_key(&tracks[i].value, cx.at, now),
            None if removing => {}
            None => {
                let design = value_at(doc, cx.owner, id, p, f64::from(cx.design_ms))?;
                set_key(
                    &mut tracks,
                    ids,
                    (p, bp),
                    (cx.at, now),
                    (cx.design_ms, design),
                );
            }
        }
    }
    Some(Transaction(settle_node(doc, res, id, tracks, cx.design_ms)))
}

/// The Transform card's *Scale* in Motion mode: scale x and y keyed together at
/// the playhead to `factor`, the linked pair editing as one.
pub(crate) fn scale_keys(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    cx: Ctx,
    id: NodeId,
    factor: f64,
) -> Transaction {
    let Some(n) = doc.get(id) else {
        return Transaction::default();
    };
    let bp = keying::by_parent_in(doc, id, cx.owner);
    let mut tracks = n.tracks().to_vec();
    for p in [Property::ScaleX, Property::ScaleY] {
        set_key(
            &mut tracks,
            ids,
            (p, bp),
            (cx.at, Value::Number(factor)),
            (cx.design_ms, Value::Number(1.0)),
        );
    }
    Transaction(settle_node(doc, res, id, tracks, cx.design_ms))
}

/// `F6`: a key at the playhead on every track the layers `ids` have there, with
/// the value each shows. Empty when they have no track to key.
pub(crate) fn key_tracks(doc: &Document, res: &Resolved, cx: Ctx, ids: &[NodeId]) -> Transaction {
    let mut ops = Vec::new();
    for &id in ids {
        if !on_scope(doc, id, cx.owner) {
            continue;
        }
        let Some(n) = doc.get(id) else { continue };
        let bp = keying::by_parent_in(doc, id, cx.owner);
        let mut tracks = n.tracks().to_vec();
        for t in tracks.iter_mut().filter(|t| t.by_parent == bp) {
            if t.key_at(cx.at).is_none() {
                let v = sample(t, f64::from(cx.at));
                t.value = keying::with_key(&t.value, cx.at, v);
            }
        }
        ops.extend(settle_node(doc, res, id, tracks, cx.design_ms));
    }
    Transaction(ops)
}

/// The keys `keys` removed, each layer settled.
pub(crate) fn clear_keys(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    design_ms: u32,
) -> Transaction {
    let mut ops = Vec::new();
    let mut nodes: Vec<NodeId> = keys.iter().map(|k| k.node).collect();
    nodes.sort();
    nodes.dedup();
    for id in nodes {
        let Some(n) = doc.get(id) else { continue };
        let mut tracks = n.tracks().to_vec();
        for t in tracks.iter_mut() {
            let item = t.id;
            t.value.keys.retain(|k| {
                !keys.contains(&KeyRef {
                    node: id,
                    track: item,
                    ms: k.ms,
                })
            });
        }
        ops.extend(settle_node(doc, res, id, tracks, design_ms));
    }
    Transaction(ops)
}

/// The keys `keys` moved by `delta` ms (copied, when `copy`), kept at 0 or
/// later. A key landing on another takes its place, the moved one winning.
/// Answers the edit and where the keys now are.
pub(crate) fn move_keys(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    delta: i64,
    copy: bool,
    design_ms: u32,
) -> (Transaction, Vec<KeyRef>) {
    shift_keys(doc, res, keys, copy, design_ms, |ms| i64::from(ms) + delta)
}

/// The keys `keys` all moved to `to` ms: the Key card's *Time* over keys that
/// differ. Picked keys on one track land on one another, the last one winning.
pub(crate) fn set_key_times(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    to: u32,
    design_ms: u32,
) -> (Transaction, Vec<KeyRef>) {
    shift_keys(doc, res, keys, false, design_ms, |_| i64::from(to))
}

/// [`move_keys`] and [`set_key_times`]: each picked key taken to `to(its ms)`.
fn shift_keys(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    copy: bool,
    design_ms: u32,
    to: impl Fn(u32) -> i64,
) -> (Transaction, Vec<KeyRef>) {
    let mut ops = Vec::new();
    let mut moved = Vec::new();
    let mut nodes: Vec<NodeId> = keys.iter().map(|k| k.node).collect();
    nodes.sort();
    nodes.dedup();
    for id in nodes {
        let Some(n) = doc.get(id) else { continue };
        let mut tracks = n.tracks().to_vec();
        for t in tracks.iter_mut() {
            let item = t.id;
            let picked: Vec<Key> = t
                .keys
                .iter()
                .filter(|k| {
                    keys.contains(&KeyRef {
                        node: id,
                        track: item,
                        ms: k.ms,
                    })
                })
                .copied()
                .collect();
            if picked.is_empty() {
                continue;
            }
            if !copy {
                t.value.keys.retain(|k| {
                    !keys.contains(&KeyRef {
                        node: id,
                        track: item,
                        ms: k.ms,
                    })
                });
            }
            for k in picked {
                let ms = to(k.ms).clamp(0, i64::from(u32::MAX)) as u32;
                t.value.keys.retain(|o| o.ms != ms);
                let at = t.keys.partition_point(|o| o.ms < ms);
                t.value.keys.insert(at, Key { ms, ..k });
                let r = KeyRef {
                    node: id,
                    track: item,
                    ms,
                };
                if !moved.contains(&r) {
                    moved.push(r);
                }
            }
        }
        ops.extend(settle_node(doc, res, id, tracks, design_ms));
    }
    (Transaction(ops), moved)
}

/// The timeline of `owner` with its design time moved to `design_ms`, every
/// keyed value in its scope re-derived in the same step, so the stored design
/// becomes what the timeline shows there.
pub(crate) fn retime_design(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    design_ms: u32,
) -> Transaction {
    let timeline = mastik_core::motion::Timeline {
        design_ms,
        ..keying::timeline_of(doc, owner)
    };
    let mut ops = vec![Operation::SetTimeline {
        id: owner,
        timeline: Some(timeline),
    }];
    for (id, _) in members(doc, owner) {
        let Some(n) = doc.get(id) else { continue };
        if n.tracks().is_empty() {
            continue;
        }
        ops.extend(settle_node(doc, res, id, n.tracks().to_vec(), design_ms));
    }
    Transaction(ops)
}

/// Every key time on the scope's timeline, sorted and once each: what `[` and
/// `]` step through and the playhead snaps to.
pub(crate) fn key_times(doc: &Document, owner: NodeId) -> Vec<u32> {
    let mut out: Vec<u32> = members(doc, owner)
        .into_iter()
        .filter_map(|(id, _)| doc.get(id))
        .flat_map(|n| {
            let bp = keying::by_parent_in(doc, n.id(), owner);
            n.tracks()
                .iter()
                .filter(move |t| t.by_parent == bp)
                .flat_map(|t| t.keys.iter().map(|k| k.ms))
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}
