//! Motion mode: the playhead's render layer, and the commit-door rewrite that
//! turns an edit made at the playhead into a key edit (`docs/design/motion.md`).
//!
//! The playhead is view state. [`playhead_ops`] poses the scope's layers at its
//! time as a standing preview beneath every gesture's; [`rewrite`] reads an edit
//! of a posed layer as a change of the drawn layer and writes it as keys where
//! the property is keyed, and as a design change where it is not.

#[cfg(test)]
mod app_tests;
mod key_popover;
pub(crate) mod panel;
mod path;
#[cfg(test)]
mod tests;

use crate::panels::{ClickAway, dismissed_by_click, press_began_away};
use mastik_core::build::Orientation;
use mastik_core::keying;
use mastik_core::kurbo::{Affine, Point, Rect, Vec2};
use mastik_core::motion::{Ease, Key, Pose, Property, Track, Value};
use mastik_core::{
    Document, GeometryPatch, ItemId, Keyed, NodeId, Operation, Resolved, Transaction,
};
use mastik_play::motion::{pose, sample_in_range};

/// What a resize at the playhead keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ResizeKeys {
    /// Scale factors, as CSS `scale` plays them: type, strokes and radii grow too.
    #[default]
    Scale,
    /// The layer's width and height, as CSS `width` and `height` play them: the
    /// box is laid out again, its type and strokes keeping their size.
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
/// Whether the mode is on is the session's `Workspace`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Motion {
    /// The timeline the panel shows: the nearest owner of the selection, kept
    /// while the selection has none.
    pub scope: Option<NodeId>,
    /// The playhead, in ms on the scope's timeline.
    pub playhead: f64,
    /// Playing from `(when, the ms of play already run then)`, which
    /// `panel::played_at` turns into the playhead as the timeline's direction
    /// and repeat run it; `None` while stopped.
    pub playing: Option<(std::time::Instant, f64)>,
    /// An edit of a property with no track makes one.
    pub auto_key: bool,
    /// The canvas shows the selection faded at its keys around the playhead.
    pub onion: bool,
    pub resize: ResizeKeys,
    /// The keys picked in the panel.
    pub selected: Vec<KeyRef>,
    /// The panel has keyboard focus: `Home`, `End` and the arrows are its.
    pub focused: bool,
    /// Rows opened into one row per track.
    pub open: Vec<NodeId>,
    /// How far the rows under the ruler are scrolled, in points.
    pub scroll: f32,
    /// The Key popover is open, hung from the picked key on this layer's track
    /// (`panels::keys`); `None` while it is closed.
    pub popover: Option<(NodeId, ItemId)>,
    /// Where on screen the timeline drew the key the popover hangs from this
    /// frame: that track's picked key, else the first picked key drawn.
    pub popover_at: Option<egui::Rect>,
    /// The pass the timeline panel was last drawn on: a gap means it was
    /// hidden (focus mode, a compare), which closes the popover.
    pub drawn_pass: u64,
    /// The Key popover's colour, as typed and not yet committed, for its first key.
    pub colour_draft: Option<crate::ui::Draft<KeyRef>>,
    /// Code export's refusals for the selected layers and the scope's keyed ones
    /// (`mastik_export::motion_blocker`), worked out once per document revision
    /// since each asks the export's walk.
    pub blocked: (u64, Vec<(NodeId, Option<String>)>),
}

impl Motion {
    /// The scope and the playhead's whole ms, while Motion mode is `on`.
    pub fn at(&self, on: bool) -> Option<(NodeId, u32)> {
        match (on, self.scope) {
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
    let side = keying::by_parent_in(doc, id, scope);
    Some(Transaction(settle_node(
        doc, res, id, tracks, design_ms, side,
    )))
}

/// Whether `id` keys on `scope`'s timeline: a member of an owner's, of an
/// instance's view of its main's, or the scope itself.
pub(crate) fn on_scope(doc: &Document, id: NodeId, scope: NodeId) -> bool {
    id == scope || keying::scope_of(doc, id) == Some(scope)
}

/// `tracks` of `id`'s side `by_parent` posed at `ms`, without the keys past
/// the length of the timeline that side plays on: the player and the settle
/// leave them out, so the playhead does too.
fn pose_in(doc: &Document, id: NodeId, tracks: &[Keyed<Track>], by_parent: bool, ms: f64) -> Pose {
    let length =
        keying::played_on(doc, id, by_parent).map_or(f64::INFINITY, |t| f64::from(t.length_ms));
    pose(&mastik_play::motion::played(tracks, length), by_parent, ms)
}

/// The operations that draw `id` as `tracks` pose it at `ms` on `scope`'s
/// timeline over `design`.
fn drawn(
    doc: &Document,
    res: &Resolved,
    (scope, id): (NodeId, NodeId),
    design: Affine,
    tracks: &[Keyed<Track>],
    base: &keying::Fields,
    ms: f64,
) -> Vec<Operation> {
    let bp = keying::by_parent_in(doc, id, scope);
    let p = pose_in(doc, id, tracks, bp, ms).combine(&other_pose(doc, res, scope, id, ms));
    keying::pose_ops(doc, res, id, design, &p, base)
}

/// What an instance root's other owner adds to its pose at `ms` on `scope`'s
/// timeline: its main's tracks on its own clock, as the playhead draws them; in
/// the instance's own view, the timeline around it at that timeline's design
/// time, where the rest of the canvas stands. Neutral for every other layer.
fn other_pose(doc: &Document, res: &Resolved, scope: NodeId, id: NodeId, ms: f64) -> Pose {
    if id == scope && keying::by_parent(doc, id) {
        let around = f64::from(keying::design_ms_of(doc, id, true));
        return doc.get(id).map_or_else(Pose::default, |n| {
            pose_in(doc, id, n.tracks(), true, around)
        });
    }
    if !keying::by_parent_in(doc, id, scope) {
        return Pose::default();
    }
    match (doc.get(id), instance_ms(doc, res, id, ms)) {
        (Some(n), Some(t)) => pose_in(doc, id, n.tracks(), false, t),
        _ => Pose::default(),
    }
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
            let by_parent = keying::by_parent_in(doc, id, owner);
            // A list row takes the timeline around it late by its stagger.
            let late = match by_parent {
                true => mastik_core::list::stagger_of(doc, id),
                false => 0.0,
            };
            add(id, pose_in(doc, id, n.tracks(), by_parent, ms - late));
            if id == owner {
                add(id, other_pose(doc, res, owner, id, ms));
            }
        }
    }
    // Each instance's inside, and the instances inside it, on their own clocks.
    while let Some(instance) = nested.pop() {
        let Some(t) = instance_ms(doc, res, instance, ms) else {
            continue;
        };
        for (id, _) in members(doc, instance) {
            let Some(n) = doc.get(id) else { continue };
            if id != instance && mastik_core::component::instance_root(doc, id) == Some(id) {
                nested.push(id);
                // Its own tracks from this main's timeline; the rest are its main's.
                add(id, pose_in(doc, id, n.tracks(), true, t));
                continue;
            }
            if !n.tracks().is_empty() {
                add(id, pose_in(doc, id, n.tracks(), false, t));
            }
        }
    }
    let mut ops = Vec::new();
    for (id, p) in poses {
        let Some(n) = doc.get(id) else { continue };
        // Over where layout places the layer, as the player poses it: an in-flow
        // item's stored transform is only where it returns to on leaving.
        ops.extend(keying::pose_ops(
            doc,
            res,
            id,
            res.used_local_of(n),
            &p,
            &keying::Fields::of(n),
        ));
    }
    Transaction(ops)
}

/// Where `instance`'s clock stands on its main's timeline `elapsed` ms after it
/// was shown, a list row's clock late by its stagger; `None` while it draws its
/// design. A main that plays as it scrolls or comes into view stands where the
/// player has it on an unscrolled screen, whatever the playhead.
pub(crate) fn instance_ms(
    doc: &Document,
    res: &Resolved,
    instance: NodeId,
    elapsed: f64,
) -> Option<f64> {
    let main = mastik_core::component::main_of(doc, instance)?;
    let timeline = keying::timeline_of(doc, main);
    if !timeline.drive.is_time() {
        let share = unscrolled_share(doc, res, instance, timeline.drive)?;
        return Some(f64::from(timeline.length_ms) * share);
    }
    let clock = doc.get(instance)?.clock().over(&timeline);
    let elapsed = elapsed - mastik_core::list::stagger_of(doc, instance);
    match mastik_play::motion::timeline_at(&clock, f64::from(timeline.length_ms), elapsed) {
        mastik_play::motion::At::Ms(t) => Some(t),
        mastik_play::motion::At::Design => None,
    }
}

/// How far `drive` has carried the use `root` on a screen nothing has scrolled:
/// a scroll drive's share at offset 0, a view drive's progress where layout
/// places the use in its scroller's view, or the screen's. The player's reading
/// (`mastik_play`'s `scrolled_share`) at its first frame: `None`, the design,
/// when a scroll drive's named frame is gone or does not scroll.
fn unscrolled_share(
    doc: &Document,
    res: &Resolved,
    root: NodeId,
    drive: mastik_core::motion::Drive,
) -> Option<f64> {
    use mastik_core::motion::Drive;
    match drive {
        Drive::Time => None,
        Drive::Scroll { frame, from, to } => {
            if let Some(f) = frame {
                let f = mastik_core::prototype::resolve_target(doc, root, f);
                let scrolls = doc.get(f).map(|n| n.play().scroll);
                if scrolls.is_none_or(|s| s == mastik_core::prototype::ScrollAxis::None) {
                    return None;
                }
            }
            unscrolled_scroll_share(from, to)
        }
        Drive::View(range) => {
            let drawn = res.world_bounds(root)?;
            let view = match mastik_core::prototype::scroller_above(doc, root) {
                Some(f) => res.world_bounds(f)?,
                None => {
                    let screen = doc.ancestors(root).find(|a| {
                        doc.get(*a)
                            .and_then(|n| n.parent())
                            .and_then(|p| doc.get(p))
                            .is_some_and(|p| matches!(p.kind(), mastik_core::NodeKind::Root))
                    })?;
                    res.world_bounds(screen)?
                }
            };
            Some(range.progress(drawn.y0 - view.y0, drawn.height(), view.height()))
        }
    }
}

/// A scroll drive's share from `from` to `to` at offset 0.
fn unscrolled_scroll_share(from: f64, to: f64) -> Option<f64> {
    Some(match to - from {
        span if span <= f64::EPSILON => f64::from(u8::from(0.0 >= to)),
        span => ((0.0 - from) / span).clamp(0.0, 1.0),
    })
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
    pub fn of(session: &crate::session::EditorSession) -> Option<Self> {
        let (doc, motion) = (&session.doc, &session.motion);
        let (owner, at) = session.motion_at()?;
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

/// The box before and after the size `tx` gives `id`, when it changes it.
fn resized(doc: &Document, res: &Resolved, id: NodeId, tx: &Transaction) -> Option<(Rect, Rect)> {
    let size = tx.0.iter().rev().find_map(|op| match op {
        Operation::SetGeometry {
            id: i,
            geometry: GeometryPatch::Size(s),
        } if *i == id => Some(*s),
        _ => None,
    })?;
    let old = mastik_core::query::local_box(doc, res, id)?;
    let new = Rect::from_origin_size(old.origin(), size);
    ((new.width() - old.width()).abs() + (new.height() - old.height()).abs() > 1e-9)
        .then_some((old, new))
}

/// What the rewrite took over from an edit of one layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handled {
    Transform,
    /// A resize turned to scale: the box keeps its design size, and what a
    /// photographic resize scales with it its design values (`scales_with_box`).
    Size,
    /// The absolute fields, written again as the design keeps them.
    Fields,
}

/// What [`rewrite`] adds as it reads each layer: the operations after the edit's
/// own, which part of each layer's edit it took over, and the properties keyed.
#[derive(Default)]
struct Out {
    extra: Vec<Operation>,
    handled: Vec<(NodeId, Handled)>,
    keyed: Vec<(NodeId, Property)>,
}

impl Out {
    /// Note `p` of `id` keyed, once.
    fn key(&mut self, id: NodeId, p: Property) {
        if !self.keyed.contains(&(id, p)) {
            self.keyed.push((id, p));
        }
    }

    /// Whether `id` is art inside an icon's frame whose resize was turned to a scale
    /// key: the key draws the art scaled, so the art keeps its design.
    fn art_of_scaled_icon(&self, doc: &Document, id: NodeId) -> bool {
        self.handled.iter().any(|(frame, h)| {
            *h == Handled::Size
                && *frame != id
                && mastik_core::query::is_icon_frame(doc, *frame)
                && mastik_core::query::is_within(doc, id, *frame)
        })
    }
}

/// One layer [`rewrite`] keys, as the playhead draws it: its tracks' owner side,
/// its own pose, the other owner's part, and what is drawn of both.
struct Layer<'a> {
    doc: &'a Document,
    cx: Ctx,
    id: NodeId,
    n: &'a mastik_core::Node,
    bp: bool,
    old: Pose,
    other: Pose,
    shown: Pose,
    /// Auto-key may make a track here: off the design time, and not where code
    /// export could not play it.
    may_new: bool,
}

impl Layer<'_> {
    /// `tracks` has a track of `p` on this layer's owner side.
    fn has(&self, tracks: &[Keyed<Track>], p: Property) -> bool {
        tracks
            .iter()
            .any(|t| t.property == p && t.by_parent == self.bp)
    }

    /// Auto-key may make a track of `p` here.
    fn may(&self, p: Property) -> bool {
        self.may_new && keying::keyable(self.doc, self.id, p).is_ok()
    }
}

/// How a resize at the playhead keys: turned to scale where scale is keyed (or
/// Auto-key may key it) and the header's toggle says so, else width and height
/// where they have a track or, with the toggle on size, where Auto-key may make
/// one.
#[derive(Clone, Copy)]
struct Resize {
    /// The box before and after, when the edit resizes the layer.
    size: Option<(Rect, Rect)>,
    to_scale: Option<(Rect, Rect)>,
    keys: bool,
}

/// The layer whose absolute fields `op` writes (`keying::Fields::with`'s
/// operations): opacity, visibility, fills, strokes, effects, size or corners.
fn field_op(op: &Operation) -> Option<NodeId> {
    match op {
        Operation::SetOpacity { id, .. }
        | Operation::SetVisible { id, .. }
        | Operation::SetFills { id, .. }
        | Operation::SetStrokes { id, .. }
        | Operation::SetEffects { id, .. }
        | Operation::SetGeometry {
            id,
            geometry:
                GeometryPatch::Size(_) | GeometryPatch::CornerRadii(_) | GeometryPatch::CornerRadius(_),
        } => Some(*id),
        _ => None,
    }
}

fn is_size(op: &Operation) -> bool {
    matches!(
        op,
        Operation::SetGeometry {
            geometry: GeometryPatch::Size(_),
            ..
        }
    )
}

/// Whether `op` is a side edit of `id` a photographic resize writes with its
/// box (`Scaling::Photographic`): its strokes, effects, radius, type, layout
/// and guides. A resize turned to a scale key drops them, since the key draws
/// all of them scaled already.
fn scales_with_box(doc: &Document, id: NodeId, op: &Operation) -> bool {
    match op {
        Operation::SetStrokes { id: i, .. }
        | Operation::SetEffects { id: i, .. }
        | Operation::SetGeometry {
            id: i,
            geometry: GeometryPatch::CornerRadii(_) | GeometryPatch::CornerRadius(_),
        }
        | Operation::SetTextStyle { id: i, .. }
        | Operation::SetTextSpans { id: i, .. }
        | Operation::SetParagraphStyle { id: i, .. }
        | Operation::SetParagraphSpans { id: i, .. }
        | Operation::SetDisplay { id: i, .. } => *i == id,
        Operation::SetGuidePosition { id: g, .. } => doc.guides_owned_by(id).any(|x| x.id == *g),
        _ => false,
    }
}

/// Whether `n`'s fields take `op` in: a size needs a box of its own, a radius
/// corners. An operation they do not take is never dropped for [`field_diff`]'s.
fn folds(n: &mastik_core::Node, op: &Operation) -> bool {
    match op {
        Operation::SetGeometry {
            geometry: GeometryPatch::Size(_),
            ..
        } => n.kind().box_size().is_some(),
        Operation::SetGeometry { .. } => n.kind().corner_radii().is_some(),
        _ => true,
    }
}

/// The absolute properties of layer `id` that `ops` reach, over its fields
/// after them: each fill's colour and each gradient stop's, each stroke's colour, width and trim, each
/// effect's shadow numbers and colour or blur radius, the radius, the size,
/// opacity and visibility. A property of another kind than its item is skipped
/// by `design_value`.
fn written_properties(id: NodeId, ops: &[Operation], f: &keying::Fields) -> Vec<Property> {
    let mut out = Vec::new();
    for op in ops {
        match op {
            Operation::SetOpacity { id: i, .. } if *i == id => out.push(Property::Opacity),
            Operation::SetVisible { id: i, .. } if *i == id => out.push(Property::Visible),
            Operation::SetFills { id: i, .. } if *i == id => {
                for x in &f.fills {
                    out.push(Property::Fill(x.id));
                    out.extend(panel::stop_properties(x));
                }
            }
            Operation::SetStrokes { id: i, .. } if *i == id => {
                for s in &f.strokes {
                    out.extend([
                        Property::StrokeColor(s.id),
                        Property::StrokeWidth(s.id),
                        Property::TrimStart(s.id),
                        Property::TrimEnd(s.id),
                    ]);
                }
            }
            Operation::SetEffects { id: i, .. } if *i == id => {
                for e in &f.effects {
                    out.extend([
                        Property::ShadowX(e.id),
                        Property::ShadowY(e.id),
                        Property::ShadowBlur(e.id),
                        Property::ShadowSpread(e.id),
                        Property::ShadowColor(e.id),
                        Property::Blur(e.id),
                    ]);
                }
            }
            Operation::SetGeometry { id: i, geometry } if *i == id => match geometry {
                GeometryPatch::Size(_) => out.extend([Property::Width, Property::Height]),
                _ => out.push(Property::Radius),
            },
            _ => {}
        }
    }
    let mut seen = Vec::new();
    out.retain(|p| {
        let first = !seen.contains(p);
        seen.push(*p);
        first
    });
    out
}

/// Whether `a` shows `b`: numbers within a millionth, colours exactly.
fn same_value(a: Option<Value>, b: Value) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Value::Number(y)) => (x - y).abs() < 1e-6,
        (a, b) => a == Some(b),
    }
}

/// The operations that take layer `id`'s absolute fields from `from` to `to`.
fn field_diff(id: NodeId, from: &keying::Fields, to: &keying::Fields) -> Vec<Operation> {
    let mut ops = Vec::new();
    if to.opacity != from.opacity {
        ops.push(Operation::SetOpacity {
            id,
            opacity: to.opacity,
        });
    }
    if to.visible != from.visible {
        ops.push(Operation::SetVisible {
            id,
            visible: to.visible,
        });
    }
    if to.fills != from.fills {
        ops.push(Operation::SetFills {
            id,
            fills: to.fills.clone(),
        });
    }
    if to.strokes != from.strokes {
        ops.push(Operation::SetStrokes {
            id,
            strokes: to.strokes.clone(),
        });
    }
    if to.effects != from.effects {
        ops.push(Operation::SetEffects {
            id,
            effects: to.effects.clone(),
        });
    }
    if let Some(s) = to.kind.box_size()
        && from.kind.box_size() != Some(s)
    {
        ops.push(Operation::SetGeometry {
            id,
            geometry: GeometryPatch::Size(s),
        });
    }
    if let Some(r) = to.kind.corner_radii()
        && from.kind.corner_radii() != Some(r)
    {
        ops.push(Operation::SetGeometry {
            id,
            geometry: GeometryPatch::CornerRadii(r),
        });
    }
    ops
}

/// Rewrite `tx`, an edit made at the playhead, so each keyed property of a layer
/// on the scope's timeline changes its key there rather than the design.
///
/// A transform edit is read as the change it makes to the committed layer,
/// applied to the layer as drawn: the canvas's tools edit the committed layer.
/// An absolute field (opacity, a colour, a width, a shadow, a blur, the radius,
/// the size, visibility) is compared with what the playhead draws and keyed
/// where it differs. A property with no track (and no Auto-key) changes the
/// design, as outside Motion mode; at the design time a keyed property's key
/// and the design move together.
pub(crate) fn rewrite(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    tx: Transaction,
    cx: Ctx,
) -> Rewritten {
    // A transaction that writes a layer's tracks, or the scope's timeline, is
    // the panel's own key edit or re-derivation and states both sides already
    // (the rule `keying::settle` keeps); rewriting it would key its settle.
    let wrote_timeline =
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetTimeline { id, .. } if *id == cx.owner));
    let wrote_tracks = |id: NodeId| {
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetTracks { id: i, .. } if *i == id))
    };
    let mut touched: Vec<NodeId> = Vec::new();
    for op in &tx.0 {
        let id = match op {
            Operation::SetTransform { id, .. } => *id,
            op => match field_op(op) {
                Some(id) => id,
                None => continue,
            },
        };
        if !wrote_timeline
            && !wrote_tracks(id)
            && !touched.contains(&id)
            && on_scope(doc, id, cx.owner)
        {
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
    // Per layer: its transform rewritten, its resize turned to scale, its
    // absolute fields rewritten.
    let mut out = Out::default();
    for &id in &touched {
        let Some(n) = doc.get(id) else { continue };
        // The Scale tool writes an icon's frame before its art, so by here the
        // frame's own turn has said whether the scale key draws the art.
        if out.art_of_scaled_icon(doc, id) {
            continue;
        }
        let bp = keying::by_parent_in(doc, id, cx.owner);
        let all = n.tracks().to_vec();
        let mut tracks = all.clone();
        let old = pose_in(doc, id, &tracks, bp, at);
        // An instance root keyed by both owners is drawn with its main's pose
        // too, and a layer on a path where its path track puts it; the edit is
        // read off what is drawn and keyed on the scope's side.
        let mut other = other_pose(doc, res, cx.owner, id, at);
        let along = keying::along(doc, res, id, &tracks, &old);
        other.offset += along.0;
        other.rotation += along.1;
        let shown = old.combine(&other);
        // Auto-key makes no track code export could not play: a mask, or a
        // layer it draws inside one picture.
        let exported =
            !new_tracks_allowed || mastik_export::code::motion_blocker(doc, res, id).is_none();
        let l = Layer {
            doc,
            cx,
            id,
            n,
            bp,
            old,
            other,
            shown,
            may_new: new_tracks_allowed && exported,
        };

        // The transform, a resize at the playhead included.
        let new_t = tx.0.iter().rev().find_map(|op| match op {
            Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
            _ => None,
        });
        let resize = rewrite_resize(&l, res, &tx, &tracks);
        if new_t.is_some() || resize.size.is_some() {
            rewrite_transform(&l, res, ids, &mut tracks, new_t, resize, &mut out);
        }
        rewrite_fields(&l, ids, &mut tracks, &tx, resize, &mut out);

        if tracks != all {
            out.extra.push(Operation::SetTracks { id, tracks });
        }
    }
    // A resize turned to scale: the box and what scaled with it.
    let handled = &out.handled;
    let scaled = |op: &Operation| {
        handled.iter().any(|(id, h)| {
            *h == Handled::Size
                && ((is_size(op) && field_op(op) == Some(*id)) || scales_with_box(doc, *id, op))
        }) || op
            .overwrites()
            .is_some_and(|id| out.art_of_scaled_icon(doc, id))
    };
    let mut ops: Vec<Operation> = Vec::new();
    for op in tx.0 {
        let dropped = scaled(&op)
            || match &op {
                Operation::SetTransform { id, .. } => handled.contains(&(*id, Handled::Transform)),
                op => field_op(op).is_some_and(|id| {
                    handled.contains(&(id, Handled::Fields))
                        && doc.get(id).is_some_and(|n| folds(n, op))
                }),
            };
        if !dropped {
            ops.push(op);
        }
    }
    ops.extend(out.extra);
    Rewritten {
        tx: Transaction(ops),
        keyed: out.keyed,
    }
}

/// The resize `tx` makes of `l`'s layer, and how it keys.
fn rewrite_resize(
    l: &Layer<'_>,
    res: &Resolved,
    tx: &Transaction,
    tracks: &[Keyed<Track>],
) -> Resize {
    let (doc, cx, id) = (l.doc, l.cx, l.id);
    let has = |tracks: &[Keyed<Track>], p: Property| l.has(tracks, p);
    let may = |p: Property| l.may(p);
    let size = resized(doc, res, id, tx);
    let scale_keyed =
        has(tracks, Property::ScaleX) || has(tracks, Property::ScaleY) || may(Property::ScaleX);
    let to_scale = size.filter(|_| cx.resize_scale && cx.at != cx.design_ms && scale_keyed);
    // Otherwise a resize keys width and height where they have a track, or,
    // with the header's resize toggle on size, where Auto-key may make one.
    let keys = size.is_some()
        && to_scale.is_none()
        && (has(tracks, Property::Width)
            || has(tracks, Property::Height)
            || (!cx.resize_scale && may(Property::Width)));
    Resize {
        size,
        to_scale,
        keys,
    }
}

/// `l`'s transform edit `new_t` (or its design transform under a resize), read
/// as the change it makes to the committed layer applied to the layer as drawn:
/// keyed on X, Y, rotation and scale where they have or may make a track, and
/// the design rewritten to draw the same under the new pose.
fn rewrite_transform(
    l: &Layer<'_>,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    tracks: &mut Vec<Keyed<Track>>,
    new_t: Option<Affine>,
    resize: Resize,
    out: &mut Out,
) {
    let (doc, cx, id, n, bp) = (l.doc, l.cx, l.id, l.n, l.bp);
    let (old, other) = (&l.old, &l.other);
    let at = f64::from(cx.at);
    let has = |tracks: &[Keyed<Track>], p: Property| l.has(tracks, p);
    let may = |p: Property| l.may(p);
    let Resize {
        size,
        to_scale,
        keys: size_keys,
    } = resize;
    let design = n.transform();
    let pivot = keying::pivot_of(doc, res, id);
    let edited = new_t.unwrap_or(design);
    let delta = edited * design.inverse();
    let target = delta * mastik_core::motion::compose(design, pivot, &l.shown);
    // Size keyed off the design time leaves the design's box, and its
    // pivot, as they are.
    let keeps_box = size_keys && cx.at != cx.design_ms;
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
        (None, Some((_, nw))) if !keeps_box => (
            mastik_core::geometry::pivot_point(n.pivot(), nw),
            Vec2::new(1.0, 1.0),
        ),
        (None, _) => (pivot, Vec2::new(1.0, 1.0)),
    };
    let angle_d = Orientation::of(design).angle;
    let [a, b, c, d, _, _] = design.as_coeffs();
    let rest = Affine::rotate(-angle_d) * Affine::new([a, b, c, d, 0.0, 0.0]);
    let theta = Orientation::of(target).angle;
    let [ta, tb, tc, td, _, _] = target.as_coeffs();
    let s = Affine::rotate(-theta) * Affine::new([ta, tb, tc, td, 0.0, 0.0]) * rest.inverse();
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
    // Divided by the signed scale: a flip on the other side is a scale of −1.
    // Over a vanishing one, the own scale stays as it was.
    let over = |s: f64, other: f64, was: f64| match other.abs() < 1e-9 {
        true => was,
        false => s / other,
    };
    let (sa, sd) = (
        over(sa, other.scale.x, old.scale.x),
        over(sd, other.scale.y, old.scale.y),
    );
    for (p, v, was) in [
        (Property::X, off.x, old.offset.x),
        (Property::Y, off.y, old.offset.y),
        (Property::Rotation, rot, old.rotation),
        (Property::ScaleX, sa, old.scale.x),
        (Property::ScaleY, sd, old.scale.y),
    ] {
        if (v - was).abs() < 1e-6 || !(has(tracks, p) || may(p)) {
            continue;
        }
        let neutral = p.neutral().unwrap_or(0.0);
        set_key(
            tracks,
            ids,
            (p, bp),
            (cx.at, Value::Number(v)),
            (cx.design_ms, Value::Number(neutral)),
        );
        out.key(id, p);
    }
    let length = keying::played_on(doc, id, bp).map_or(u32::MAX, |t| t.length_ms);
    keying::normalize(tracks, cx.design_ms, length, bp);
    // The design that draws `target` under the final pose.
    let fin = pose_in(doc, id, tracks, bp, at).combine(other);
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
        out.extra.push(Operation::SetTransform {
            id,
            transform: new_design,
        });
    }
    out.handled.push((id, Handled::Transform));
    if to_scale.is_some() {
        out.handled.push((id, Handled::Size));
    }
}

/// The absolute fields `tx` writes of `l`'s layer: each compared with what is
/// drawn and keyed where it differs, the design kept at its design-time value.
fn rewrite_fields(
    l: &Layer<'_>,
    ids: &mut mastik_core::IdSource,
    tracks: &mut Vec<Keyed<Track>>,
    tx: &Transaction,
    resize: Resize,
    out: &mut Out,
) {
    let (doc, cx, id, n, bp) = (l.doc, l.cx, l.id, l.n, l.bp);
    let (shown, other) = (&l.shown, &l.other);
    let has = |tracks: &[Keyed<Track>], p: Property| l.has(tracks, p);
    let may = |p: Property| l.may(p);
    let Resize {
        to_scale,
        keys: size_keys,
        ..
    } = resize;
    let ops: Vec<Operation> =
        tx.0.iter()
            .filter(|op| field_op(op) == Some(id))
            .filter(|op| to_scale.is_none() || !(is_size(op) || scales_with_box(doc, id, op)))
            .cloned()
            .collect();
    if !ops.is_empty() {
        let base = keying::Fields::of(n);
        let edited = base.clone().with(id, &ops);
        let mut opacity_design = None;
        let mut design_values: Vec<(Property, Value)> = Vec::new();
        let mut any = false;
        for p in written_properties(id, &ops, &edited) {
            let Some(v) = edited.design_value(p) else {
                continue;
            };
            let committed = base.design_value(p);
            let drawn = match p {
                Property::Opacity => shown.opacity.map(Value::Number),
                _ => shown.values.iter().find(|(q, _)| *q == p).map(|(_, v)| *v),
            };
            let differs = !same_value(drawn.or(committed), v);
            let sized = matches!(p, Property::Width | Property::Height);
            // A size the resize turned to scale, or left to the design.
            if sized && !size_keys {
                continue;
            }
            // The other owner's own property, which this timeline may not key.
            let theirs = !p.combines() && other.values.iter().any(|(q, _)| *q == p);
            let new_track = differs && may(p) && !(sized && cx.resize_scale);
            if theirs || !(has(tracks, p) || new_track) {
                continue;
            }
            if differs {
                // Keyed as the scope's factor of what the other owner draws.
                let mine = match (p, v, other.opacity) {
                    (Property::Opacity, Value::Number(o), Some(m)) if m > 1e-9 => {
                        Value::Number(o / m)
                    }
                    _ => v,
                };
                let mine = match (mine, p.range()) {
                    (Value::Number(x), Some(r)) => Value::Number(x.clamp(*r.start(), *r.end())),
                    (m, _) => m,
                };
                set_key(
                    tracks,
                    ids,
                    (p, bp),
                    (cx.at, mine),
                    (cx.design_ms, committed.unwrap_or(v)),
                );
                out.key(id, p);
            }
            let design = tracks
                .iter()
                .find(|t| t.property == p && t.by_parent == bp)
                .and_then(|t| sample_played(doc, id, bp, t, f64::from(cx.design_ms)))
                .or(committed)
                .unwrap_or(v);
            match (p, design) {
                (Property::Opacity, Value::Number(o)) => opacity_design = Some(o),
                _ => design_values.push((p, design)),
            }
            any = true;
        }
        if any {
            let fix = keying::value_ops(id, &edited, opacity_design, &design_values);
            let design = edited.clone().with(id, &fix);
            out.extra.extend(field_diff(id, &base, &design));
            out.handled.push((id, Handled::Fields));
        }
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
            op => {
                let id = match op {
                    Operation::SetTransform { id, .. } => Some(*id),
                    op => field_op(op),
                };
                if let Some(id) = id.filter(|id| on_scope(doc, *id, cx.owner)) {
                    posed.push(id);
                }
                ops.push(op.clone());
            }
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
            .unwrap_or_else(|| res.used_local_of(n));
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
        let base = keying::Fields::of(n).with(id, &rw.tx.0);
        ops.extend(drawn(
            doc,
            res,
            (cx.owner, id),
            design,
            &tracks,
            &base,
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
    match doc.get(id) {
        Some(n) => keying::track_name(n, p),
        None => p.word().into(),
    }
}

/// What `property` of `id` shows at `ms` on `scope`'s timeline: its track's
/// value, or the design's own (`None` for a field gone or not of its kind).
pub(crate) fn value_at(
    doc: &Document,
    scope: NodeId,
    id: NodeId,
    property: Property,
    ms: f64,
) -> Option<Value> {
    let n = doc.get(id)?;
    let bp = keying::by_parent_in(doc, id, scope);
    // Read as `pose_in` draws it: keys past the timeline's end never play.
    let length = keying::played_on(doc, id, bp).map_or(f64::INFINITY, |t| f64::from(t.length_ms));
    let played = mastik_play::motion::played(n.tracks(), length);
    if let Some(t) = played
        .iter()
        .find(|t| t.property == property && t.by_parent == bp)
    {
        return Some(sample_in_range(t, ms));
    }
    keying::design_value(n, property)
}

/// `t`, one of `id`'s tracks on side `bp`, at `ms` as it plays: its keys past
/// the timeline's end left out. `None` when none is left.
fn sample_played(doc: &Document, id: NodeId, bp: bool, t: &Track, ms: f64) -> Option<Value> {
    let length = keying::played_on(doc, id, bp).map_or(f64::INFINITY, |t| f64::from(t.length_ms));
    let keys: Vec<Key> = (t.keys.iter())
        .filter(|k| f64::from(k.ms) <= length)
        .cloned()
        .collect();
    (!keys.is_empty()).then(|| sample_in_range(&Track { keys, ..t.clone() }, ms))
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

pub(crate) use keying::settle_node;

/// The side (`by_parent`) of `n`'s tracks that `refs` name: the timeline their
/// design time is of when the tracks are settled.
pub(crate) fn side_of(n: &mastik_core::Node, refs: &[KeyRef]) -> bool {
    n.tracks()
        .iter()
        .any(|t| t.by_parent && refs.iter().any(|r| r.node == n.id() && r.track == t.id))
}

/// A key on `property` of `id` at `cx.at`, or none: a click on a field's key. A
/// property with no track starts one, keyed at the design time and the playhead
/// with what it shows now; a key at the playhead is removed; otherwise one is
/// added there with the value the track gives. Settled through [`settled`]: the
/// status line's refusal when that would leave the layer off any design.
pub(crate) fn toggle_key(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    cx: Ctx,
    id: NodeId,
    property: Property,
) -> Option<Result<Transaction, String>> {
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
    let side = keying::by_parent_in(doc, id, cx.owner);
    Some(
        settled(doc, res, id, tracks, cx.design_ms, side)
            .map(Transaction)
            .map_err(|why| format!("That key cannot change: {why}")),
    )
}

/// The layers `id` may travel along on `scope`'s timeline: every member with
/// an outline but `id`, the layers under it and those it sits in, in the
/// panel's order.
pub(crate) fn path_choices(doc: &Document, scope: NodeId, id: NodeId) -> Vec<NodeId> {
    // Whether `a` is `b` or sits under it.
    let under = |a: NodeId, b: NodeId| doc.self_and_ancestors(a).any(|x| x == b);
    members(doc, scope)
        .into_iter()
        .map(|(m, _)| m)
        .filter(|m| !under(*m, id) && !under(id, *m) && keying::is_route(doc, *m))
        .collect()
}

/// Where the view stands at `ms` on a timeline that follows the scroll: the
/// scroller and the view's rect in its own space, at the offset the playhead
/// reads, as tall as the page's device on the screen's own scroll (else the
/// screen) and as the frame on a scrolling frame. `None` over time, in view,
/// on a main's nearest scroller (each use has its own), or when the named
/// frame is gone or no longer scrolls.
pub(crate) fn scroll_view(doc: &Document, scope: NodeId, ms: f64) -> Option<(NodeId, Rect)> {
    use mastik_core::motion::Drive;
    use mastik_core::prototype::ScrollAxis;
    let owner = doc.get(scope)?;
    let t = owner.timeline().filter(|t| t.check().is_ok())?;
    let Drive::Scroll { frame, from, to } = t.drive else {
        return None;
    };
    let scroller = match frame {
        Some(f) => f,
        None if owner.component() => return None,
        None => scope,
    };
    let node = doc.get(scroller)?;
    let size = node.kind().box_size()?;
    let axis = match frame {
        Some(_) => node.play().scroll,
        None => ScrollAxis::Vertical,
    };
    let share = (ms / f64::from(t.length_ms.max(1))).clamp(0.0, 1.0);
    let offset = from + share * (to - from);
    match axis {
        ScrollAxis::None => None,
        ScrollAxis::Horizontal => Some((
            scroller,
            Rect::new(offset, 0.0, offset + size.width, size.height),
        )),
        ScrollAxis::Vertical | ScrollAxis::Both => {
            let view = match frame {
                Some(_) => size.height,
                None => device_height(doc, scope).unwrap_or(size.height),
            };
            Some((scroller, Rect::new(0.0, offset, size.width, offset + view)))
        }
    }
}

/// The height of the device `screen`'s page plays on, turned when the page is
/// landscape; `None` with no device.
pub(crate) fn device_height(doc: &Document, screen: NodeId) -> Option<f64> {
    let play = &doc.page(doc.page_of(screen)?)?.play;
    let d = mastik_core::presets::device_size(play.device.as_deref()?)?;
    Some(match play.landscape {
        true => d.width,
        false => d.height,
    })
}

/// How many keys onion skin shows each side of the playhead.
pub(crate) const ONION_KEYS: usize = 2;

/// How strongly onion skin draws a copy, the nearest key's first: faint
/// enough that the layer at the playhead stays the one that reads.
pub(crate) const ONION_ALPHA: [f32; ONION_KEYS] = [0.3, 0.15];

/// The actor onion skin's copies mint their ids under, one apart per copy,
/// so no lookup by id reaches a layer and no two copies share an id.
const ONION_ACTOR: u64 = 0x0410_0000;

/// Onion skin's copies, kept with what they were built from, so a frame
/// that changes none of it reuses them.
pub(crate) struct Onion {
    /// The document's revision, the scope, the playhead and the selection.
    from: (u64, NodeId, u32, Vec<NodeId>),
    /// Changed whenever the copies are, for the canvas to tell them apart.
    pub(crate) stamp: u64,
    pub(crate) ghosts: std::sync::Arc<[mastik_render::Ghost]>,
}

impl Onion {
    /// The copies for `from`: these, when they were built from it, else built
    /// again ([`onion_ghosts`]).
    pub(crate) fn of(
        kept: Option<Onion>,
        doc: &Document,
        res: &Resolved,
        revision: u64,
        (scope, at): (NodeId, u32),
        selection: &[NodeId],
    ) -> Onion {
        let from = (revision, scope, at, selection.to_vec());
        match kept {
            Some(o) if o.from == from => o,
            _ => Onion {
                ghosts: onion_ghosts(doc, res, scope, at, selection).into(),
                stamp: crate::session::next_revision(),
                from,
            },
        }
    }
}

/// Onion skin as the canvas draws it: each layer of `selection` on `scope`'s
/// timeline copied whole where the playhead would draw it at each of its
/// [`onion_times`], its children posed too, faded by [`ONION_ALPHA`] the
/// farther the key. Each copy hangs under the layer's parent just below the
/// layer, the farthest first so the nearer draw over it, and under the parent
/// as it is drawn now, so a posed parent carries its copies.
pub(crate) fn onion_ghosts(
    doc: &Document,
    res: &Resolved,
    scope: NodeId,
    at: u32,
    selection: &[NodeId],
) -> Vec<mastik_render::Ghost> {
    let mut poses: Vec<(u32, mastik_render::RenderOverrides)> = Vec::new();
    let mut out = Vec::new();
    for &id in selection {
        if !on_scope(doc, id, scope) {
            continue;
        }
        let Some(parent) = doc.get(id).and_then(|n| n.parent()) else {
            continue;
        };
        let Some(index) = doc
            .get(parent)
            .and_then(|p| p.children().iter().position(|c| *c == id))
        else {
            continue;
        };
        let [before, after] = onion_times(doc, scope, id, at);
        let mut times: Vec<(usize, u32)> = before
            .into_iter()
            .enumerate()
            .chain(after.into_iter().enumerate())
            .collect();
        times.sort_by_key(|(far, _)| std::cmp::Reverse(*far));
        for (far, ms) in times {
            if !poses.iter().any(|(t, _)| *t == ms) {
                let tx = playhead_ops(doc, res, scope, f64::from(ms));
                let posed =
                    tx.0.iter()
                        .filter_map(|op| match op {
                            Operation::SetTransform { id, .. } => Some(*id),
                            _ => None,
                        })
                        .collect();
                let pose = mastik_render::RenderOverrides::from_transaction_posed(
                    doc,
                    res,
                    &tx,
                    &Transaction::default(),
                    None,
                    &posed,
                )
                .unwrap_or_default();
                poses.push((ms, pose));
            }
            let Some((_, pose)) = poses.iter().find(|(t, _)| *t == ms) else {
                continue;
            };
            let actor = ONION_ACTOR + out.len() as u64;
            let Some(mut node) = mastik_render::ghost_posed(doc, res, id, actor, pose) else {
                continue;
            };
            // The root as the playhead would place it there, its path included.
            if let Some(local) = local_at(doc, res, scope, id, f64::from(ms)) {
                node.transform = local;
            }
            node.opacity *= ONION_ALPHA[far.min(ONION_KEYS - 1)];
            out.push(mastik_render::Ghost {
                parent,
                index,
                node,
            });
        }
    }
    out
}

/// The key times onion skin shows `id` at on `scope`'s timeline: the
/// nearest [`ONION_KEYS`] before the playhead `at` and after it, over every
/// track of its side, each list nearest first. A key at the playhead is drawn
/// already.
pub(crate) fn onion_times(doc: &Document, scope: NodeId, id: NodeId, at: u32) -> [Vec<u32>; 2] {
    let mut times: Vec<u32> = own_tracks(doc, scope, id)
        .iter()
        .flat_map(|t| t.keys.iter().map(|k| k.ms))
        .collect();
    times.sort_unstable();
    times.dedup();
    let before = times
        .iter()
        .rev()
        .filter(|ms| **ms < at)
        .take(ONION_KEYS)
        .copied()
        .collect();
    let after = times
        .iter()
        .filter(|ms| **ms > at)
        .take(ONION_KEYS)
        .copied()
        .collect();
    [before, after]
}

/// `id`'s local transform as `scope`'s timeline draws it `ms` in, its path and
/// the other owner's pose included: what the playhead would draw there.
pub(crate) fn local_at(
    doc: &Document,
    res: &Resolved,
    scope: NodeId,
    id: NodeId,
    ms: f64,
) -> Option<Affine> {
    let n = doc.get(id)?;
    let placed = res.used_local_of(n);
    let ops = drawn(
        doc,
        res,
        (scope, id),
        placed,
        n.tracks(),
        &keying::Fields::of(n),
        ms,
    );
    Some(
        ops.iter()
            .find_map(|op| match op {
                Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
                _ => None,
            })
            .unwrap_or(placed),
    )
}

/// The path track `id` has on `scope`'s timeline, if any.
pub(crate) fn path_track(doc: &Document, scope: NodeId, id: NodeId) -> Option<Keyed<Track>> {
    own_tracks(doc, scope, id)
        .into_iter()
        .find(|t| t.property.path().is_some())
}

/// `id` set to travel along layer `path`, turning with it when `turn`, or its
/// path track removed with `None`. A new track keys 0% at the timeline's start
/// and 100% at its end; a changed one keeps its keys. A new or changed path
/// moves the design so the layer's pivot sits on the path where the design time
/// puts it, since the layer travels the path's shape from where it stands.
pub(crate) fn set_path(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    cx: Ctx,
    id: NodeId,
    to: Option<(NodeId, bool)>,
) -> Option<Transaction> {
    let n = doc.get(id)?;
    let bp = keying::by_parent_in(doc, id, cx.owner);
    let mut tracks = n.tracks().to_vec();
    let at = tracks
        .iter()
        .position(|t| t.property.path().is_some() && t.by_parent == bp);
    let Some((path, turn)) = to else {
        tracks.remove(at?);
        return Some(Transaction(settle_node(
            doc,
            res,
            id,
            tracks,
            cx.design_ms,
            bp,
        )));
    };
    let property = Property::Path { layer: path, turn };
    keying::keyable(doc, id, property).ok()?;
    let was = at.and_then(|i| tracks[i].property.path());
    if was == Some((path, turn)) {
        return None;
    }
    match at {
        Some(i) => tracks[i].value.property = property,
        None => {
            let key = |ms, v| Key {
                ms,
                value: Value::Number(v),
                ease: Ease::default(),
            };
            let length = keying::timeline_of(doc, cx.owner).length_ms;
            tracks.push(Keyed::new(
                ids.mint_item(),
                Track {
                    property,
                    keys: vec![key(0, 0.0), key(length, 1.0)],
                    by_parent: bp,
                },
            ));
        }
    }
    let d = tracks
        .iter()
        .find(|t| t.property == property && t.by_parent == bp)
        .and_then(|t| sample_played(doc, id, bp, t, f64::from(cx.design_ms)))
        .and_then(|v| v.number());
    let mut ops = settle_node(doc, res, id, tracks, cx.design_ms, bp);
    // A track whose keys all lie past the timeline's end never plays, so the
    // design stays where it stands.
    let Some(d) = d.filter(|_| !was.is_some_and(|(p, _)| p == path)) else {
        return Some(Transaction(ops));
    };
    // Onto the path: the pivot, where the design draws it, to the path's point.
    let (on, _) = keying::route(doc, res, id, path)?.at(d);
    let design = ops
        .iter()
        .rev()
        .find_map(|op| match op {
            Operation::SetTransform { id: i, transform } if *i == id => Some(*transform),
            _ => None,
        })
        .unwrap_or_else(|| n.transform());
    let pivot = design * keying::pivot_of(doc, res, id);
    let moved = Affine::translate(on - pivot) * design;
    ops.retain(|op| !matches!(op, Operation::SetTransform { id: i, .. } if *i == id));
    ops.insert(
        0,
        Operation::SetTransform {
            id,
            transform: moved,
        },
    );
    Some(Transaction(ops))
}

/// The Transform card's *Scale* in Motion mode: scale x and y keyed together at
/// the playhead to `factor` (x, y), the linked pair editing as one; the status
/// line's refusal when that would leave the layer off any design ([`settled`]).
pub(crate) fn scale_keys(
    doc: &Document,
    res: &Resolved,
    ids: &mut mastik_core::IdSource,
    cx: Ctx,
    id: NodeId,
    factor: [f64; 2],
) -> Result<Transaction, String> {
    let Some(n) = doc.get(id) else {
        return Ok(Transaction::default());
    };
    let bp = keying::by_parent_in(doc, id, cx.owner);
    let mut tracks = n.tracks().to_vec();
    for (p, f) in [Property::ScaleX, Property::ScaleY].into_iter().zip(factor) {
        set_key(
            &mut tracks,
            ids,
            (p, bp),
            (cx.at, Value::Number(f)),
            (cx.design_ms, Value::Number(1.0)),
        );
    }
    let side = keying::by_parent_in(doc, id, cx.owner);
    settled(doc, res, id, tracks, cx.design_ms, side)
        .map(Transaction)
        .map_err(|why| format!("That scale cannot be keyed: {why}"))
}

/// `F6`: a key at the playhead on every track the layers `ids` have there, with
/// the value each shows. Empty when they have no track to key; the status line's
/// refusal when a layer would be left off any design ([`settled`]).
pub(crate) fn key_tracks(
    doc: &Document,
    res: &Resolved,
    cx: Ctx,
    ids: &[NodeId],
) -> Result<Transaction, String> {
    let mut ops = Vec::new();
    for &id in ids {
        if !on_scope(doc, id, cx.owner) {
            continue;
        }
        let Some(n) = doc.get(id) else { continue };
        let bp = keying::by_parent_in(doc, id, cx.owner);
        let mut tracks = n.tracks().to_vec();
        for t in tracks.iter_mut().filter(|t| t.by_parent == bp) {
            // What the canvas draws there: a key past the timeline's end
            // never plays.
            if t.key_at(cx.at).is_none()
                && let Some(v) = value_at(doc, cx.owner, id, t.property, f64::from(cx.at))
            {
                t.value = keying::with_key(&t.value, cx.at, v);
            }
        }
        ops.extend(
            settled(doc, res, id, tracks, cx.design_ms, bp)
                .map_err(|why| format!("Those keys cannot be set: {why}"))?,
        );
    }
    Ok(Transaction(ops))
}

/// The keys `keys` removed, each layer settled ([`settled`]); the status line's
/// refusal when that would leave a layer off any design.
pub(crate) fn clear_keys(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    design_ms: u32,
) -> Result<Transaction, String> {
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
        let side = side_of(n, keys);
        ops.extend(
            settled(doc, res, id, tracks, design_ms, side)
                .map_err(|why| format!("Those keys cannot be cleared: {why}"))?,
        );
    }
    Ok(Transaction(ops))
}

/// The keys `keys` moved by `delta` ms (copied, when `copy`), as a group: the
/// delta stops where the earliest would pass 0 or the latest `length_ms`, so
/// the group keeps its spacing and never lands on itself. A key landing on an
/// unpicked one takes its place. Answers the edit and where the keys now are, or
/// the status line's refusal when a layer would be left off any design.
pub(crate) fn move_keys(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    delta: i64,
    copy: bool,
    design_ms: u32,
    length_ms: u32,
) -> Result<(Transaction, Vec<KeyRef>), String> {
    let delta = group_delta(keys, delta, length_ms);
    shift_keys(doc, res, keys, copy, design_ms, |ms| i64::from(ms) + delta)
}

/// `delta` stopped where the earliest of `keys` would pass 0 or the latest
/// `length_ms`: [`move_keys`]' group bound, shared with the lanes' drag ghosts
/// so the preview shows where the release lands.
pub(crate) fn group_delta(keys: &[KeyRef], delta: i64, length_ms: u32) -> i64 {
    let first = keys.iter().map(|k| i64::from(k.ms)).min().unwrap_or(0);
    let last = keys.iter().map(|k| i64::from(k.ms)).max().unwrap_or(0);
    // A key already past the end may still move left, never further right.
    let hi = (i64::from(length_ms) - last).max(0);
    delta.clamp(-first, hi.max(-first))
}

/// The keys `keys` all moved to `to` ms: the Key popover's *Time* over keys that
/// differ. Picked keys on one track land on one another, the last one winning.
pub(crate) fn set_key_times(
    doc: &Document,
    res: &Resolved,
    keys: &[KeyRef],
    to: u32,
    design_ms: u32,
) -> Result<(Transaction, Vec<KeyRef>), String> {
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
) -> Result<(Transaction, Vec<KeyRef>), String> {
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
        let side = side_of(n, keys);
        ops.extend(
            settled(doc, res, id, tracks, design_ms, side)
                .map_err(|why| format!("The keys cannot move there: {why}"))?,
        );
    }
    Ok((Transaction(ops), moved))
}

/// The timeline of `owner` with its design time moved to `design_ms`, every
/// keyed value in its scope re-derived in the same step, so the stored design
/// becomes what the timeline shows there.
pub(crate) fn retime_design(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    design_ms: u32,
) -> Result<Transaction, String> {
    let timeline = mastik_core::motion::Timeline {
        design_ms,
        ..keying::timeline_of(doc, owner)
    };
    retimed(doc, res, owner, timeline)
}

/// The step giving `owner` the timeline `next` from the header's menus: the
/// timeline alone, or [`retimed`] when it moves the design time, as a length
/// short of it does, so the stored design stays what the timeline shows there.
pub(crate) fn timeline_change(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    next: mastik_core::motion::Timeline,
) -> Result<Transaction, String> {
    match next.design_ms == keying::timeline_of(doc, owner).design_ms {
        true => Ok(Transaction(vec![Operation::SetTimeline {
            id: owner,
            timeline: Some(next),
        }])),
        false => retimed(doc, res, owner, next),
    }
}

/// `owner` given `timeline`, every keyed value in its scope re-derived at its
/// design time in the same step: [`retime_design`] for a change that moves the
/// design time with something else, as a length short of it does. Read on
/// `timeline`'s length, since `doc` still holds the old one.
pub(crate) fn retimed(
    doc: &Document,
    res: &Resolved,
    owner: NodeId,
    timeline: mastik_core::motion::Timeline,
) -> Result<Transaction, String> {
    let (design_ms, length) = (timeline.design_ms, timeline.length_ms);
    if let Some(why) = members(doc, owner).into_iter().find_map(|(id, _)| {
        let n = doc.get(id)?;
        let side = keying::by_parent_in(doc, id, owner);
        breaks_design(doc, id, n.tracks(), side, (design_ms, length))
    }) {
        return Err(format!("The design time cannot move there: {why}"));
    }
    let mut ops = vec![Operation::SetTimeline {
        id: owner,
        timeline: Some(timeline),
    }];
    for (id, _) in members(doc, owner) {
        let Some(n) = doc.get(id) else { continue };
        if n.tracks().is_empty() {
            continue;
        }
        let side = keying::by_parent_in(doc, id, owner);
        let tracks = n.tracks().to_vec();
        ops.extend(
            keying::settle_checked_in(doc, res, id, tracks, design_ms, length, side).map_err(
                |b| {
                    let why = broken_words(doc, b.id, b.property);
                    format!("The design time cannot move there: {why}")
                },
            )?,
        );
    }
    Ok(Transaction(ops))
}

/// `id` with its tracks replaced by `tracks`, settled as every key door commits
/// it (`keying::settle_checked`): a main root's instances carried with it, and
/// refused, in the status line's words, where a track would leave the layer off
/// any design at `design_ms`.
pub(crate) fn settled(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: Vec<Keyed<Track>>,
    design_ms: u32,
    side: bool,
) -> Result<Vec<Operation>, String> {
    keying::settle_checked(doc, res, id, tracks, design_ms, side)
        .map_err(|b| broken_words(doc, b.id, b.property))
}

/// Why `side`'s `tracks` of `id`, settled at `design_ms`, would leave the layer
/// off its design on a timeline `length` ms long, in the status line's words: a
/// scale off 100% there, or an offset on a layer its parent's layout places. The
/// rule `set_track` and `set_timeline` refuse by (`keying::design_breaks`).
fn breaks_design(
    doc: &Document,
    id: NodeId,
    tracks: &[Keyed<Track>],
    side: bool,
    (design_ms, length): (u32, u32),
) -> Option<String> {
    let t = tracks
        .iter()
        .filter(|t| t.by_parent == side)
        .find(|t| keying::design_breaks_in(doc, id, t, design_ms, length).is_some())?;
    Some(broken_words(doc, id, t.property))
}

/// The status line's words for `id`'s `property` track breaking its design.
fn broken_words(doc: &Document, id: NodeId, property: Property) -> String {
    let name = doc
        .get(id)
        .map(|n| n.name().to_string())
        .unwrap_or_default();
    let prop = property_name(doc, id, property);
    match property {
        Property::X | Property::Y => {
            format!("its layout places “{name}”, so its {prop} must be 0 at the design time")
        }
        _ => format!("“{name}”'s {prop} must be 100% at the design time"),
    }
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
