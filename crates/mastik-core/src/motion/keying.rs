//! Where a track may go, and what keeps the stored design equal to its timeline
//! at its design time (`docs/design/motion.md`).
//!
//! [`owner`] names the timeline a layer belongs to, [`keyable`] answers whether
//! one property of it may carry a track (and, when not, why, in the words the
//! tooltip shows), and [`settle`] is the commit pass every door runs
//! (`propagate::owed`): an edit of a keyed absolute field moves its track with it.

use crate::id::NodeId;
use crate::item::{ItemId, Keyed};
use crate::motion::eval::{played, sample, sample_in_range};
use crate::motion::{Ease, Key, Pose, Property, Timeline, Track, Value};
use crate::op::{Operation, Transaction};
use crate::variable::BrushSource;
use crate::{Brush, Document, Resolved};
use kurbo::{Affine, Point, Vec2};
use std::rc::Rc;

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
    let mut first = true;
    for n in doc.self_and_ancestors(id).filter_map(|a| doc.get(a)) {
        if is_owner(doc, n.id()) {
            return Some(n.id());
        }
        // The inside of an instance is its main's; the root is keyed from around.
        let inside = n.link().is_some() && crate::component::instance_root(doc, n.id()).is_some();
        if inside && !(first && is_instance_root(doc, n.id())) {
            return None;
        }
        first = false;
    }
    None
}

fn is_instance_root(doc: &Document, id: NodeId) -> bool {
    crate::component::instance_root(doc, id) == Some(id)
}

/// The scrolling frames inside `owner`, in layer order: what its timeline's
/// scroll drive may name.
pub fn scrolling_frames_in(doc: &Document, owner: NodeId) -> Vec<NodeId> {
    crate::build::subtree_nodes(doc, &[owner])
        .into_iter()
        .filter(|x| *x != owner)
        .filter(|x| {
            doc.get(*x).is_some_and(|n| {
                matches!(n.kind(), crate::NodeKind::Artboard { .. })
                    && n.play().scroll != crate::prototype::ScrollAxis::None
            })
        })
        .collect()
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
    /// Only a solid fill's or stroke's colour is keyed.
    NotSolid,
    /// The fill is gone from the layer.
    NoFill,
    /// The stroke is gone from the layer.
    NoStroke,
    /// The shadow is gone from the layer, or the effect is no shadow.
    NoShadow,
    /// The blur is gone from the layer, or the effect is no layer or background blur.
    NoBlur,
    /// A progressive blur's radius runs across the layer; CSS blurs evenly.
    Ramp,
    /// Only a frame's or rectangle's four corners are keyed.
    NoCorners,
    /// The corners are split; one radius keys all four.
    SplitCorners,
    /// Only a frame's or shape's own box has a width and height to key.
    NoSize,
    /// The path layer is gone, is the layer itself, or has no outline.
    NoPath,
    /// The layer moves along a path, which a turn or scale would turn with it.
    OnPath,
    /// The layer turns or scales, which would turn a path it moved along.
    Turned,
    /// The stroke is dashed, and CSS trims with the dash pattern.
    Dashed,
    /// The stroke is laid side by side, with no one outline to trim.
    PerSide,
    /// The stroke draws a width per side and none of its own width.
    OwnSides,
    /// The fill is no linear, radial or sweep gradient.
    NoGradient,
    /// The gradient has no stop at that place.
    NoStop,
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
            Refusal::NotSolid => "only a solid colour can be keyed",
            Refusal::NoFill => "the fill is gone",
            Refusal::NoStroke => "the stroke is gone",
            Refusal::NoShadow => "the shadow is gone",
            Refusal::NoBlur => "the blur is gone",
            Refusal::Ramp => "a progressive blur varies across the layer; CSS blurs evenly",
            Refusal::NoCorners => "only a frame's or rectangle's corners can be keyed",
            Refusal::SplitCorners => "the corners are split; link them to key one radius",
            Refusal::NoSize => "only a frame's or shape's own box has a size to key",
            Refusal::NoPath => "a layer travels another layer's outline: a path or a shape",
            Refusal::OnPath => {
                "the layer moves along a path; CSS turns and scales outside it, so the path \
                 would turn too"
            }
            Refusal::Turned => {
                "the layer's rotation or scale is keyed; CSS turns and scales outside a path, \
                 so the path would turn too"
            }
            Refusal::Dashed => {
                "CSS trims a stroke with its dash pattern, so a dashed stroke's trim cannot be \
                 keyed"
            }
            Refusal::PerSide => "a stroke laid side by side has no one outline to trim",
            Refusal::OwnSides => {
                "the stroke has a width per side; give every side one width to key it"
            }
            Refusal::NoGradient => "only a gradient fill has stops to key",
            Refusal::NoStop => "the stop is gone",
        }
    }

    /// Whether the property is still there to let go of: a removal of its track
    /// is allowed past this refusal, which says the field changed since.
    pub fn lets_go(self) -> bool {
        !matches!(
            self,
            Refusal::NoOwner | Refusal::Mask | Refusal::ChartPart | Refusal::ListCopy
        )
    }
}

/// The stroke with item id `item` in `strokes`.
fn stroke_of(strokes: &[Keyed<crate::node::Stroke>], item: ItemId) -> Option<&crate::node::Stroke> {
    strokes.iter().find(|s| s.id == item).map(|s| &s.value)
}

/// The drop or inner shadow with effect id `item` in `effects`, with its
/// bindings.
fn shadow_of(
    effects: &[Keyed<crate::effect::Effect>],
    item: ItemId,
) -> Option<(&crate::effect::Shadow, &crate::effect::EffectVars)> {
    use crate::effect::EffectKind;
    let e = effects.iter().find(|e| e.id == item)?;
    match &e.kind {
        EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => Some((s, &e.vars)),
        _ => None,
    }
}

/// The radius and ramp of the layer or background blur with effect id `item`
/// in `effects`, with its radius's binding.
fn blur_of(
    effects: &[Keyed<crate::effect::Effect>],
    item: ItemId,
) -> Option<(f64, bool, Option<crate::variable::VarId>)> {
    use crate::effect::{EFFECT_BLUR, EffectKind};
    let e = effects.iter().find(|e| e.id == item)?;
    match &e.kind {
        EffectKind::LayerBlur { radius, ramp } | EffectKind::BackgroundBlur { radius, ramp } => {
            Some((*radius, ramp.is_some(), e.vars[EFFECT_BLUR]))
        }
        _ => None,
    }
}

/// `kind`'s one corner radius: a frame's or rectangle's, its four corners equal.
fn radius_of(kind: &crate::NodeKind) -> Result<f64, Refusal> {
    if !kind.has_four_corners() {
        return Err(Refusal::NoCorners);
    }
    let r = kind.corner_radii().ok_or(Refusal::NoCorners)?;
    match r.top_left == r.top_right && r.top_left == r.bottom_right && r.top_left == r.bottom_left {
        true => Ok(r.top_left),
        false => Err(Refusal::SplitCorners),
    }
}

/// Whether `property`'s field on `n` is bound to a variable, which a track
/// keyed before the binding must not write over.
pub fn bound(n: &crate::Node, property: Property) -> bool {
    field_keyable(n, property) == Err(Refusal::Bound)
}

/// Whether `property` of `n` itself may carry a track, past where its layer
/// may: the field is there, of the kind keyed, and bound to no variable.
fn field_keyable(n: &crate::Node, property: Property) -> Result<(), Refusal> {
    use crate::effect::{EFFECT_BLUR, EFFECT_SPREAD, EFFECT_X, EFFECT_Y};
    let unbound = |v: Option<crate::variable::VarId>| match v {
        Some(_) => Err(Refusal::Bound),
        None => Ok(()),
    };
    match property {
        Property::Opacity => unbound(n.opacity_var()),
        Property::Fill(item) => {
            let fill = n
                .paint()
                .fills
                .iter()
                .find(|f| f.id == item)
                .ok_or(Refusal::NoFill)?;
            solid_brush(&fill.brush)
        }
        Property::StopColor { fill, stop } => {
            let fill = n
                .paint()
                .fills
                .iter()
                .find(|f| f.id == fill)
                .ok_or(Refusal::NoFill)?;
            match &fill.brush {
                BrushSource::Bound { .. } => Err(Refusal::Bound),
                BrushSource::Literal(Brush::Gradient(g))
                    if usize::from(stop) < g.gradient.stops.len() =>
                {
                    Ok(())
                }
                BrushSource::Literal(Brush::Gradient(_)) => Err(Refusal::NoStop),
                BrushSource::Literal(_) => Err(Refusal::NoGradient),
            }
        }
        Property::StrokeColor(item) => {
            let s = stroke_of(&n.paint().strokes, item).ok_or(Refusal::NoStroke)?;
            solid_brush(&s.brush)
        }
        Property::StrokeWidth(item) => {
            let s = stroke_of(&n.paint().strokes, item).ok_or(Refusal::NoStroke)?;
            if crate::build::draws_own_sides(n.kind(), s) {
                return Err(Refusal::OwnSides);
            }
            unbound(s.width_var)
        }
        Property::TrimStart(item) | Property::TrimEnd(item) => {
            let s = stroke_of(&n.paint().strokes, item).ok_or(Refusal::NoStroke)?;
            if !s.dashes.is_empty() {
                return Err(Refusal::Dashed);
            }
            match crate::geometry::effective_sides(n.kind(), s).is_all() {
                true => Ok(()),
                false => Err(Refusal::PerSide),
            }
        }
        Property::Radius => {
            radius_of(n.kind())?;
            match n.corner_vars().iter().all(Option::is_none) {
                true => Ok(()),
                false => Err(Refusal::Bound),
            }
        }
        Property::ShadowX(item)
        | Property::ShadowY(item)
        | Property::ShadowBlur(item)
        | Property::ShadowSpread(item) => {
            let (_, vars) = shadow_of(n.effects(), item).ok_or(Refusal::NoShadow)?;
            let slot = match property {
                Property::ShadowX(_) => EFFECT_X,
                Property::ShadowY(_) => EFFECT_Y,
                Property::ShadowBlur(_) => EFFECT_BLUR,
                _ => EFFECT_SPREAD,
            };
            unbound(vars[slot])
        }
        Property::ShadowColor(item) => shadow_of(n.effects(), item)
            .map(|_| ())
            .ok_or(Refusal::NoShadow),
        Property::Blur(item) => {
            let (_, ramp, var) = blur_of(n.effects(), item).ok_or(Refusal::NoBlur)?;
            if ramp {
                return Err(Refusal::Ramp);
            }
            unbound(var)
        }
        Property::Width | Property::Height => {
            n.kind().box_size().ok_or(Refusal::NoSize)?;
            let v = n.size_vars();
            unbound(match property {
                Property::Width => v[0],
                _ => v[1],
            })
        }
        Property::Visible => unbound(n.visible_var()),
        Property::X | Property::Y => Ok(()),
        Property::Rotation | Property::ScaleX | Property::ScaleY => {
            match n.tracks().iter().any(|t| t.property.path().is_some()) {
                true => Err(Refusal::OnPath),
                false => Ok(()),
            }
        }
        Property::Path { .. } => match n.tracks().iter().any(|t| t.property.turns()) {
            true => Err(Refusal::Turned),
            false => Ok(()),
        },
    }
}

/// Whether `brush` is a literal solid colour, the only paint a colour track keys.
fn solid_brush(brush: &BrushSource) -> Result<(), Refusal> {
    match brush {
        BrushSource::Bound { .. } => Err(Refusal::Bound),
        BrushSource::Literal(Brush::Solid(_)) => Ok(()),
        BrushSource::Literal(_) => Err(Refusal::NotSolid),
    }
}

/// A track's property as the timeline's row names it: *x*, *scale y*, *fill 2*,
/// *shadow 2 blur*. An item's place is named only when the layer has several
/// of its kind.
pub fn track_name(n: &crate::Node, property: Property) -> String {
    use crate::effect::EffectKind;
    let place = |at: Option<usize>, count: usize| match at {
        Some(i) if count > 1 => format!(" {}", i + 1),
        _ => String::new(),
    };
    let fills = &n.paint().fills;
    let strokes = &n.paint().strokes;
    let shadows: Vec<ItemId> = n
        .effects()
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EffectKind::DropShadow(_) | EffectKind::InnerShadow(_)
            )
        })
        .map(|e| e.id)
        .collect();
    let blurs: Vec<ItemId> = n
        .effects()
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. }
            )
        })
        .map(|e| e.id)
        .collect();
    let among =
        |ids: &[ItemId], item: ItemId| place(ids.iter().position(|i| *i == item), ids.len());
    match property {
        Property::Fill(item) => {
            format!(
                "fill{}",
                place(fills.iter().position(|f| f.id == item), fills.len())
            )
        }
        Property::StopColor { fill, stop } => {
            format!(
                "fill{} stop {}",
                place(fills.iter().position(|f| f.id == fill), fills.len()),
                u32::from(stop) + 1
            )
        }
        Property::StrokeColor(item)
        | Property::StrokeWidth(item)
        | Property::TrimStart(item)
        | Property::TrimEnd(item) => {
            let at = place(strokes.iter().position(|s| s.id == item), strokes.len());
            let what = match property {
                Property::StrokeColor(_) => "colour",
                Property::TrimStart(_) => "trim start",
                Property::TrimEnd(_) => "trim end",
                _ => "width",
            };
            format!("stroke{at} {what}")
        }
        Property::ShadowX(item)
        | Property::ShadowY(item)
        | Property::ShadowBlur(item)
        | Property::ShadowSpread(item)
        | Property::ShadowColor(item) => {
            let what = &property.word()["shadow ".len()..];
            format!("shadow{} {what}", among(&shadows, item))
        }
        Property::Blur(item) => format!("blur{}", among(&blurs, item)),
        p => p.word().into(),
    }
}

/// What `property` of `n` stores ([`Fields::design_value`]).
pub fn design_value(n: &crate::Node, property: Property) -> Option<Value> {
    Fields::of(n).design_value(property)
}

impl Fields {
    /// What `property` of these fields stores: the value its track shows at the
    /// design time, an offset's neutral. `None` where the field is gone or no
    /// longer of the kind keyed (a fill turned gradient, corners split), which
    /// readers skip.
    pub fn design_value(&self, property: Property) -> Option<Value> {
        if let Some(v) = property.neutral() {
            return Some(Value::Number(v));
        }
        let num = |v: f64| Some(Value::Number(v));
        let shadow = |item| shadow_of(&self.effects, item).map(|(s, _)| s);
        match property {
            Property::Opacity => num(f64::from(self.opacity)),
            Property::Fill(item) => solid(&self.fills, item).map(Value::Color),
            Property::StopColor { fill, stop } => {
                stop_colour(&self.fills, fill, stop).map(Value::Color)
            }
            Property::StrokeColor(item) => match &stroke_of(&self.strokes, item)?.brush {
                BrushSource::Literal(Brush::Solid(c)) => Some(Value::Color(*c)),
                _ => None,
            },
            Property::StrokeWidth(item) => num(stroke_of(&self.strokes, item)?.width),
            Property::TrimStart(item) => num(stroke_of(&self.strokes, item)?.trim.start),
            Property::TrimEnd(item) => num(stroke_of(&self.strokes, item)?.trim.end),
            Property::Radius => radius_of(&self.kind).ok().map(Value::Number),
            Property::ShadowX(item) => num(shadow(item)?.offset.x),
            Property::ShadowY(item) => num(shadow(item)?.offset.y),
            Property::ShadowBlur(item) => num(shadow(item)?.blur),
            Property::ShadowSpread(item) => num(shadow(item)?.spread),
            Property::ShadowColor(item) => Some(Value::Color(shadow(item)?.color)),
            Property::Blur(item) => match blur_of(&self.effects, item)? {
                (r, false, _) => num(r),
                _ => None,
            },
            Property::Width => num(self.kind.box_size()?.width),
            Property::Height => num(self.kind.box_size()?.height),
            Property::Visible => num(if self.visible { 1.0 } else { 0.0 }),
            // No field stores a path's distance: the design is wherever the
            // track's own value at the design time puts the layer.
            Property::Path { .. } => None,
            Property::X
            | Property::Y
            | Property::Rotation
            | Property::ScaleX
            | Property::ScaleY => None,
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
    field_keyable(n, property)?;
    if let Some((path, _)) = property.path()
        && (path == id || !is_route(doc, path))
    {
        return Err(Refusal::NoPath);
    }
    Ok(owner)
}

/// Whether layer `path` has an outline a layer may travel: a path or a shape.
pub fn is_route(doc: &Document, path: NodeId) -> bool {
    doc.get(path)
        .is_some_and(|n| crate::geometry::local_path(n.kind()).is_some())
}

/// The design time of the timeline layer `id`'s tracks of side `by_parent`
/// play on: the timeline around an instance root for its own, its main's for
/// the rest, else its scope's.
pub fn design_ms_of(doc: &Document, id: NodeId, by_parent: bool) -> u32 {
    played_on(doc, id, by_parent).map_or(0, |t| t.design_ms)
}

/// The timeline layer `id`'s tracks of side `by_parent` play on, as
/// [`design_ms_of`] finds it; `None` when no scope holds it.
pub fn played_on(doc: &Document, id: NodeId, by_parent: bool) -> Option<Timeline> {
    let scope = match by_parent {
        true => owner(doc, id),
        false if is_instance_root(doc, id) => Some(id),
        false => scope_of(doc, id),
    };
    scope.map(|s| timeline_of(doc, s))
}

/// The route layer `id` travels along layer `path`'s outline, in `id`'s
/// parent's space: where layout put both. `None` when the path is gone or has
/// no outline, or the parent's transform is singular and has no inverse to
/// read the path through; readers skip it.
pub fn route(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    path: NodeId,
) -> Option<Rc<crate::motion::Route>> {
    let outline = res.shape_path(path)?;
    let parent = doc.get(id)?.parent()?;
    let parent_world = res
        .world_transform(parent)
        .filter(|t| crate::build::affine_is_invertible(*t))?;
    let to_parent = parent_world.inverse() * res.world_transform(path)?;
    // Measuring a long route is the cost of every frame a layer travels it:
    // keep the last measure of each, reused while its outline and transform
    // stand as they were.
    ROUTES.with_borrow_mut(|routes| {
        let key = (parent, path);
        if let Some((t, o, r)) = routes.get(&key)
            && *t == to_parent
            && o == outline
        {
            return r.clone();
        }
        let route = crate::motion::Route::new(&(to_parent * outline.clone())).map(Rc::new);
        if routes.len() >= ROUTES_KEPT {
            routes.clear();
        }
        routes.insert(key, (to_parent, outline.clone(), route.clone()));
        route
    })
}

/// How many measured routes [`route`] keeps per thread before starting over.
const ROUTES_KEPT: usize = 256;

type RouteCache = rustc_hash::FxHashMap<
    (NodeId, NodeId),
    (Affine, kurbo::BezPath, Option<Rc<crate::motion::Route>>),
>;

thread_local! {
    /// [`route`]'s measures, by the follower's parent and the route layer.
    static ROUTES: std::cell::RefCell<RouteCache> = std::cell::RefCell::default();
}

/// `pose` with its path track, if it has one, folded into its offset and turn
/// ([`along`]).
pub fn follow(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: &[Keyed<Track>],
    pose: &mut Pose,
) {
    let (offset, turn) = along(doc, res, id, tracks, pose);
    pose.offset += offset;
    pose.rotation += turn;
}

/// What `pose`'s path distance adds to layer `id`'s offset and turn
/// ([`crate::motion::Pose::follow`]), the path track's own design distance
/// read from `tracks` at its timeline's design time; nothing without one, or
/// with its path gone.
pub fn along(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: &[Keyed<Track>],
    pose: &Pose,
) -> (Vec2, f64) {
    let none = (Vec2::ZERO, 0.0);
    let Some(t) = tracks.iter().find(|t| t.property.path().is_some()) else {
        return none;
    };
    let Some((path, _)) = t.property.path() else {
        return none;
    };
    let Some(route) = route(doc, res, id, path) else {
        return none;
    };
    let timeline = played_on(doc, id, t.by_parent);
    let design = f64::from(timeline.map_or(0, |t| t.design_ms));
    // Read as the timeline plays it: a key past its end draws nothing.
    let length = f64::from(timeline.map_or(u32::MAX, |t| t.length_ms));
    let shown = played(std::slice::from_ref(t), length);
    let Some(d) = shown
        .first()
        .and_then(|t| sample_in_range(t, design).number())
    else {
        return none;
    };
    let mut only = Pose {
        values: pose.values.clone(),
        ..Pose::default()
    };
    only.follow(&route, d);
    (only.offset, only.rotation)
}

/// The solid colour of fill `item` in `fills`, if it is one.
pub fn solid(fills: &[Keyed<crate::node::Fill>], item: ItemId) -> Option<peniko::Color> {
    match &fills.iter().find(|f| f.id == item)?.brush {
        BrushSource::Literal(Brush::Solid(c)) => Some(*c),
        _ => None,
    }
}

/// The colour of stop `stop` of the literal gradient fill `item` in `fills`.
pub fn stop_colour(
    fills: &[Keyed<crate::node::Fill>],
    item: ItemId,
    stop: u16,
) -> Option<peniko::Color> {
    match &fills.iter().find(|f| f.id == item)?.brush {
        BrushSource::Literal(Brush::Gradient(g)) => g
            .gradient
            .stops
            .get(usize::from(stop))
            .map(|s| s.color.to_alpha_color::<peniko::color::Srgb>()),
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

/// The pivot `id` turns about, in its own space.
pub fn pivot_of(doc: &Document, res: &Resolved, id: NodeId) -> Point {
    let local = crate::query::local_box(doc, res, id).unwrap_or(kurbo::Rect::ZERO);
    let pivot = doc.get(id).and_then(|n| n.pivot());
    crate::geometry::pivot_point(pivot, local)
}

/// The fields a layer's absolute values land on: its own, or the ones an edit
/// in flight is about to give it ([`Self::with`]).
#[derive(Clone, Debug)]
pub struct Fields {
    pub opacity: f32,
    pub visible: bool,
    pub fills: Vec<Keyed<crate::node::Fill>>,
    pub strokes: Vec<Keyed<crate::node::Stroke>>,
    pub effects: Vec<Keyed<crate::effect::Effect>>,
    pub kind: crate::NodeKind,
}

impl Fields {
    pub fn of(n: &crate::Node) -> Self {
        Fields {
            opacity: n.opacity(),
            visible: n.visible(),
            fills: n.paint().fills.clone(),
            strokes: n.paint().strokes.clone(),
            effects: n.effects().to_vec(),
            kind: n.kind().clone(),
        }
    }

    /// These fields with what `ops` write to layer `id`'s, in order.
    pub fn with(mut self, id: NodeId, ops: &[Operation]) -> Self {
        use crate::op::GeometryPatch;
        for op in ops {
            match op {
                Operation::SetOpacity { id: i, opacity } if *i == id => self.opacity = *opacity,
                Operation::SetVisible { id: i, visible } if *i == id => self.visible = *visible,
                Operation::SetFills { id: i, fills } if *i == id => self.fills = fills.clone(),
                Operation::SetStrokes { id: i, strokes } if *i == id => {
                    self.strokes = strokes.clone();
                }
                Operation::SetEffects { id: i, effects } if *i == id => {
                    self.effects = effects.clone();
                }
                Operation::SetGeometry { id: i, geometry } if *i == id => match geometry {
                    GeometryPatch::Size(s) => {
                        if let Some(size) = self.kind.box_size_mut() {
                            *size = *s;
                        }
                    }
                    GeometryPatch::CornerRadii(r) => {
                        self.kind.set_corner_radii(*r);
                    }
                    GeometryPatch::CornerRadius(r) => {
                        self.kind
                            .set_corner_radii(kurbo::RoundedRectRadii::from_single_radius(*r));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        self
    }
}

/// The operations that give layer `id` the absolute `values` over `base`: its
/// opacity, colours, widths, radius, shadows, blurs, size and visibility. A
/// value whose field is gone or no longer of its kind is skipped, as is one the
/// field already holds.
pub fn value_ops(
    id: NodeId,
    base: &Fields,
    opacity: Option<f64>,
    values: &[(Property, Value)],
) -> Vec<Operation> {
    use crate::effect::EffectKind;
    use crate::op::GeometryPatch;
    let mut ops = Vec::new();
    if let Some(o) = opacity.map(|o| o.clamp(0.0, 1.0) as f32)
        && o != base.opacity
    {
        ops.push(Operation::SetOpacity { id, opacity: o });
    }
    let (mut fills, mut strokes, mut effects) = (
        base.fills.clone(),
        base.strokes.clone(),
        base.effects.clone(),
    );
    let (mut fills_changed, mut strokes_changed, mut effects_changed) = (false, false, false);
    let mut size = base.kind.box_size();
    let mut radius: Option<f64> = None;
    let mut visible = base.visible;
    let set = |slot: &mut f64, v: f64, changed: &mut bool| {
        *changed |= *slot != v;
        *slot = v;
    };
    let paint = |brush: &mut BrushSource, c: peniko::Color, changed: &mut bool| {
        if let BrushSource::Literal(Brush::Solid(old)) = brush {
            *changed |= *old != c;
            *old = c;
        }
    };
    for &(property, value) in values {
        match (property, value) {
            (Property::Fill(item), Value::Color(c)) => {
                if let Some(f) = fills.iter_mut().find(|f| f.id == item) {
                    paint(&mut f.value.brush, c, &mut fills_changed);
                }
            }
            (Property::StopColor { fill, stop }, Value::Color(c)) => {
                if let Some(f) = fills.iter_mut().find(|f| f.id == fill)
                    && let BrushSource::Literal(Brush::Gradient(g)) = &mut f.value.brush
                    && let Some(s) = g.gradient.stops.get_mut(usize::from(stop))
                {
                    let next = peniko::color::DynamicColor::from_alpha_color(c);
                    fills_changed |= s.color != next;
                    s.color = next;
                }
            }
            (Property::StrokeColor(item), Value::Color(c)) => {
                if let Some(s) = strokes.iter_mut().find(|s| s.id == item) {
                    paint(&mut s.value.brush, c, &mut strokes_changed);
                }
            }
            (Property::StrokeWidth(item), Value::Number(v)) => {
                if let Some(s) = strokes
                    .iter_mut()
                    .find(|s| s.id == item && s.width_var.is_none())
                {
                    set(&mut s.value.width, v, &mut strokes_changed);
                }
            }
            (Property::TrimStart(item) | Property::TrimEnd(item), Value::Number(v)) => {
                if let Some(s) = strokes.iter_mut().find(|s| s.id == item) {
                    let v = v.clamp(0.0, 1.0);
                    match property {
                        Property::TrimStart(_) => {
                            set(&mut s.value.trim.start, v, &mut strokes_changed)
                        }
                        _ => set(&mut s.value.trim.end, v, &mut strokes_changed),
                    }
                }
            }
            (
                Property::ShadowX(item)
                | Property::ShadowY(item)
                | Property::ShadowBlur(item)
                | Property::ShadowSpread(item)
                | Property::ShadowColor(item),
                _,
            ) => {
                let Some(e) = effects.iter_mut().find(|e| e.id == item) else {
                    continue;
                };
                let (EffectKind::DropShadow(s) | EffectKind::InnerShadow(s)) = &mut e.value.kind
                else {
                    continue;
                };
                match (property, value) {
                    (Property::ShadowX(_), Value::Number(v)) => {
                        set(&mut s.offset.x, v, &mut effects_changed);
                    }
                    (Property::ShadowY(_), Value::Number(v)) => {
                        set(&mut s.offset.y, v, &mut effects_changed);
                    }
                    (Property::ShadowBlur(_), Value::Number(v)) => {
                        set(&mut s.blur, v, &mut effects_changed);
                    }
                    (Property::ShadowSpread(_), Value::Number(v)) => {
                        set(&mut s.spread, v, &mut effects_changed);
                    }
                    (Property::ShadowColor(_), Value::Color(c)) => {
                        effects_changed |= s.color != c;
                        s.color = c;
                    }
                    _ => {}
                }
            }
            (Property::Blur(item), Value::Number(v)) => {
                if let Some(e) = effects.iter_mut().find(|e| e.id == item)
                    && let EffectKind::LayerBlur { radius, ramp: None }
                    | EffectKind::BackgroundBlur { radius, ramp: None } = &mut e.value.kind
                {
                    set(radius, v, &mut effects_changed);
                }
            }
            (Property::Radius, Value::Number(v)) => radius = Some(v),
            (Property::Width, Value::Number(v)) => {
                if let Some(s) = &mut size {
                    s.width = v;
                }
            }
            (Property::Height, Value::Number(v)) => {
                if let Some(s) = &mut size {
                    s.height = v;
                }
            }
            (Property::Visible, Value::Number(v)) => visible = v >= 0.5,
            _ => {}
        }
    }
    if fills_changed {
        ops.push(Operation::SetFills { id, fills });
    }
    if strokes_changed {
        ops.push(Operation::SetStrokes { id, strokes });
    }
    if effects_changed {
        ops.push(Operation::SetEffects { id, effects });
    }
    if let Some(s) = size
        && Some(s) != base.kind.box_size()
    {
        ops.push(Operation::SetGeometry {
            id,
            geometry: GeometryPatch::Size(s),
        });
    }
    // A radius keys linked corners only; split since, the track is skipped.
    if let (Some(r), Some(old)) = (radius, base.kind.corner_radii())
        && base.kind.has_four_corners()
        && old.top_left == old.top_right
        && old.top_left == old.bottom_right
        && old.top_left == old.bottom_left
        && old.top_left != r
    {
        ops.push(Operation::SetGeometry {
            id,
            geometry: GeometryPatch::CornerRadii(kurbo::RoundedRectRadii::from_single_radius(r)),
        });
    }
    if visible != base.visible {
        ops.push(Operation::SetVisible { id, visible });
    }
    ops
}

/// The operations that draw `id` under `pose` over `design`, its absolute
/// values landing on `base` and its path distance folded into its transform
/// ([`follow`]).
pub fn pose_ops(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    design: Affine,
    pose: &Pose,
    base: &Fields,
) -> Vec<Operation> {
    let mut ops = Vec::new();
    let mut pose = pose.clone();
    if let Some(n) = doc.get(id) {
        follow(doc, res, id, n.tracks(), &mut pose);
    }
    if !pose.transform_is_neutral() {
        ops.push(Operation::SetTransform {
            id,
            transform: crate::motion::compose(design, pivot_of(doc, res, id), &pose),
        });
    }
    ops.extend(value_ops(id, base, pose.opacity, &pose.values));
    ops
}

/// Re-zero the offset tracks at the design time: whatever they say there moves
/// into the design, so the stored design stays the timeline at its design time.
/// Answers the translation and rotation (degrees) moved into the design. Only
/// the tracks of side `by_parent` play on the timeline `design_ms` is of: an
/// instance root's other side keeps its own design time. Keys past that
/// timeline's `length_ms` are left out of the reading, as they never play.
pub fn normalize(
    tracks: &mut [Keyed<Track>],
    design_ms: u32,
    length_ms: u32,
    by_parent: bool,
) -> (Vec2, f64) {
    let mut moved = (Vec2::ZERO, 0.0);
    let length = f64::from(length_ms);
    for t in tracks.iter_mut().filter(|t| t.by_parent == by_parent) {
        // Read as the timeline plays it: a key past its end draws nothing.
        let shown = played(std::slice::from_ref(&*t), length);
        let at = match (t.property, shown.first()) {
            (Property::X | Property::Y | Property::Rotation, Some(s)) => {
                sample(s, f64::from(design_ms)).number().unwrap_or(0.0)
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

/// `id` with its tracks replaced by `tracks`, settled: empty tracks dropped, the
/// offsets re-zeroed at the design time with the design moved to match, and the
/// absolute fields set to what their tracks say there. What the editor's key
/// edits, a design time's move and the MCP verbs all commit. `design_ms` is the
/// design time of side `by_parent`'s timeline ([`by_parent_in`] of the scope),
/// and only that side's tracks are settled.
pub fn settle_node(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: Vec<Keyed<Track>>,
    design_ms: u32,
    by_parent: bool,
) -> Vec<Operation> {
    let length = length_of(doc, id, by_parent);
    settle_node_in(doc, res, id, tracks, design_ms, length, by_parent)
}

/// The length of the timeline layer `id`'s side `by_parent` plays on: keys past
/// it never play. Unbounded when no scope holds the layer.
fn length_of(doc: &Document, id: NodeId, by_parent: bool) -> u32 {
    played_on(doc, id, by_parent).map_or(u32::MAX, |t| t.length_ms)
}

/// [`settle_node`] on a timeline `length` ms long, for a step that changes the
/// length too: the document still holds the old one.
pub fn settle_node_in(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    mut tracks: Vec<Keyed<Track>>,
    design_ms: u32,
    length: u32,
    by_parent: bool,
) -> Vec<Operation> {
    let Some(n) = doc.get(id) else {
        return Vec::new();
    };
    tracks.retain(|t| !t.keys.is_empty());
    let (moved, turned) = normalize(&mut tracks, design_ms, length, by_parent);
    let mut ops = Vec::new();
    if moved != Vec2::ZERO || turned != 0.0 {
        ops.push(Operation::SetTransform {
            id,
            transform: rezeroed(n.transform(), pivot_of(doc, res, id), moved, turned),
        });
    }
    let ms = f64::from(design_ms);
    let mut opacity = None;
    let mut values = Vec::new();
    // A field bound since it was keyed keeps its binding: the track writes
    // nothing over it, as `field_keyable` keys nothing over one.
    let shown = played(&tracks, f64::from(length));
    for t in shown.iter().filter(|t| {
        t.by_parent == by_parent && t.property.neutral().is_none() && !bound(n, t.property)
    }) {
        match (t.property, sample_in_range(t, ms)) {
            (Property::Opacity, Value::Number(v)) if (v - f64::from(n.opacity())).abs() > 1e-6 => {
                opacity = Some(v);
            }
            (Property::Opacity, _) => {}
            (p, v) => values.push((p, v)),
        }
    }
    ops.extend(value_ops(id, &Fields::of(n), opacity, &values));
    if tracks != n.tracks() {
        ops.push(Operation::SetTracks { id, tracks });
    }
    ops
}

/// `design` with `moved` and `turned` (degrees) taken in about `pivot`: the
/// offsets live in the parent's space, so the move is added there and the turn
/// is about the layer's own pivot, as `motion::compose` adds them.
fn rezeroed(design: Affine, pivot: kurbo::Point, moved: Vec2, turned: f64) -> Affine {
    let angle = crate::build::Orientation::of(design).angle;
    let [a, b, c, d, _, _] = design.as_coeffs();
    let rest = Affine::rotate(-angle) * Affine::new([a, b, c, d, 0.0, 0.0]);
    let at = design * pivot + moved;
    Affine::translate(at.to_vec2())
        * Affine::rotate(angle + turned.to_radians())
        * rest
        * Affine::translate(-pivot.to_vec2())
}

/// A value as a refusal writes it.
pub(crate) fn shown(v: Value) -> String {
    match v {
        Value::Number(n) => format!("{}", (n * 1000.0).round() / 1000.0),
        Value::Color(c) => crate::words::nearest_hex_of(c).unwrap_or_else(|| format!("{c:?}")),
    }
}

/// Whether two values are the same as a key stores them: numbers within a
/// millionth, colours within half a byte per channel.
pub(crate) fn same(a: Value, b: Value) -> bool {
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

/// Whether settling moves what `property` says at the design time into the
/// design. A scale cannot: a layer's design scale is always 1, so its track
/// must show 1 there ([`scale_breaks`]).
pub(crate) fn moves_into_design(property: Property) -> bool {
    !matches!(property, Property::ScaleX | Property::ScaleY)
}

/// What `track` plays at `design_ms` on a timeline `length` ms long: keys past
/// the length left out, as the player leaves them; `None` when none is left.
fn played_at(track: &Track, design_ms: u32, length: u32) -> Option<Value> {
    let within: Vec<_> = (track.keys.iter())
        .filter(|k| k.ms <= length)
        .cloned()
        .collect();
    if within.is_empty() {
        return None;
    }
    let track = Track {
        keys: within,
        ..track.clone()
    };
    Some(sample(&track, f64::from(design_ms)))
}

/// Why a scale `track` cannot be settled at `design_ms`: it shows other than
/// 1 there, which no design can hold. `None` for any other track.
fn scale_breaks(track: &Track, design_ms: u32, length: u32) -> Option<String> {
    if moves_into_design(track.property) {
        return None;
    }
    let got = played_at(track, design_ms, length)?;
    if same(got, Value::Number(1.0)) {
        return None;
    }
    Some(format!(
        "at the design time, {design_ms} ms, the {} track gives {}, where a layer's design \
         scale is always 1: key 1 there, or move the design time with `set_timeline`'s \
         `design_ms`",
        track.property.word(),
        shown(got)
    ))
}

/// Why an x or y `track` of `id` cannot be settled at `design_ms`: it gives an
/// offset there, which settling would move into the design, but its parent's
/// flex or grid places it and keeps no design position of its own. `None` for
/// any other track or layer.
fn layout_breaks(
    doc: &Document,
    id: NodeId,
    track: &Track,
    design_ms: u32,
    length: u32,
) -> Option<String> {
    if !matches!(track.property, Property::X | Property::Y) {
        return None;
    }
    if !crate::build::is_flex_item(doc, id) {
        return None;
    }
    let got = played_at(track, design_ms, length)?;
    if same(got, Value::Number(0.0)) {
        return None;
    }
    Some(format!(
        "at the design time, {design_ms} ms, the {} track gives {} px, but its parent's layout \
         places this layer, so no design holds an offset: key 0 there, the offsets counted from \
         where the layout puts it, or move the design time with `set_timeline`'s `design_ms`",
        track.property.word(),
        shown(got)
    ))
}

/// Why `track` of `id` cannot be settled at `design_ms`: a scale off 1 or a
/// laid-out layer's offset there, neither of which a design holds. The one rule
/// every door that settles a track refuses by, worded for an agent. Read as the
/// timeline plays it: a key past its length is no value there.
pub fn design_breaks(doc: &Document, id: NodeId, track: &Track, design_ms: u32) -> Option<String> {
    let length = length_of(doc, id, track.by_parent);
    design_breaks_in(doc, id, track, design_ms, length)
}

/// [`design_breaks`] on a timeline `length` ms long ([`settle_node_in`]).
pub fn design_breaks_in(
    doc: &Document,
    id: NodeId,
    track: &Track,
    design_ms: u32,
    length: u32,
) -> Option<String> {
    scale_breaks(track, design_ms, length)
        .or_else(|| layout_breaks(doc, id, track, design_ms, length))
}

/// A track a door's settle refuses: one that would leave layer `id` off any
/// design at the design time, `why` worded for an agent
/// ([`design_breaks`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Broken {
    pub id: NodeId,
    pub property: Property,
    pub why: String,
}

/// [`settle_node`] as every door that settles a layer commits it: refused where
/// a track of side `by_parent` would leave `id` off any design at `design_ms` (a
/// scale off 1, a laid-out layer's offset), and with a main root's instances
/// carried by what the re-zeroing moved into its design ([`carried_to_instances`]).
/// A track already standing at the design time it stands at is not asked again.
pub fn settle_checked(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: Vec<Keyed<Track>>,
    design_ms: u32,
    by_parent: bool,
) -> Result<Vec<Operation>, Broken> {
    let length = length_of(doc, id, by_parent);
    settle_checked_in(doc, res, id, tracks, design_ms, length, by_parent)
}

/// [`settle_checked`] on a timeline `length` ms long ([`settle_node_in`]).
pub fn settle_checked_in(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: Vec<Keyed<Track>>,
    design_ms: u32,
    length: u32,
    by_parent: bool,
) -> Result<Vec<Operation>, Broken> {
    let Some(n) = doc.get(id) else {
        return Ok(Vec::new());
    };
    let standing = design_ms == design_ms_of(doc, id, by_parent);
    for t in tracks
        .iter()
        .filter(|t| t.by_parent == by_parent && !t.keys.is_empty())
    {
        if standing && n.tracks().contains(t) {
            continue;
        }
        if let Some(why) = design_breaks_in(doc, id, t, design_ms, length) {
            return Err(Broken {
                id,
                property: t.property,
                why,
            });
        }
    }
    let carried = carried_to_instances(doc, res, id, &tracks, design_ms, length, by_parent);
    let mut ops = settle_node_in(doc, res, id, tracks, design_ms, length, by_parent);
    ops.extend(carried);
    Ok(ops)
}

/// The instances of the main root `id` moved by what settling its main-side
/// `tracks` at `design_ms` re-zeroes into its design, each by the offsets and
/// rotation it follows or gains and no other, in its own parent's space and about its own
/// pivot. The re-zeroed tracks reach each instance over its placement, which
/// never follows its main's, so without this every instance would play
/// displaced. A nested copy is not moved: its place follows its source's. Read
/// on a timeline `length` ms long, as [`normalize`] reads it.
pub fn carried_to_instances(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    tracks: &[Keyed<Track>],
    design_ms: u32,
    length: u32,
    by_parent: bool,
) -> Vec<Operation> {
    if by_parent || !doc.get(id).is_some_and(|n| n.component()) {
        return Vec::new();
    }
    let zeroed: Vec<(crate::ItemId, Property, f64)> = tracks
        .iter()
        .filter(|t| !t.by_parent && !t.keys.is_empty())
        .filter(|t| matches!(t.property, Property::X | Property::Y | Property::Rotation))
        .filter_map(|t| {
            let at = played_at(t, design_ms, length)?.number()?;
            (at.abs() >= 1e-9).then_some((t.id, t.property, at))
        })
        .collect();
    if zeroed.is_empty() {
        return Vec::new();
    }
    let Some(main) = doc.get(id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for inst in crate::component::instances_of(doc, id) {
        let Some(n) = doc.get(inst) else { continue };
        if !crate::reset::placement_is_own(doc, inst) {
            continue;
        }
        let states = crate::reset::item_states(main.tracks(), n.tracks());
        let follows = |item: crate::ItemId| {
            n.tracks()
                .iter()
                .position(|t| t.id == item)
                .and_then(|at| states.get(at))
                == Some(&crate::reset::ItemState::Follows)
        };
        // A track the main gains reaches every instance with no main-side
        // track of that property of its own, as propagation gives it.
        let gains = |item: crate::ItemId, property: Property| {
            !main.tracks().iter().any(|t| t.id == item)
                && !n
                    .tracks()
                    .iter()
                    .any(|t| !t.by_parent && t.property == property)
        };
        let (mut moved, mut turned) = (Vec2::ZERO, 0.0);
        for (item, property, at) in &zeroed {
            if !follows(*item) && !gains(*item, *property) {
                continue;
            }
            match property {
                Property::X => moved.x += at,
                Property::Y => moved.y += at,
                _ => turned += at,
            }
        }
        if moved == Vec2::ZERO && turned == 0.0 {
            continue;
        }
        out.push(Operation::SetTransform {
            id: inst,
            transform: rezeroed(n.transform(), pivot_of(doc, res, inst), moved, turned),
        });
    }
    out
}

/// What the edit in `tx` owes the tracks of the absolute fields it changes, so
/// the stored design stays the timeline at its design time. A number's track
/// shifts by the change, clamped to its range; a colour's or visibility's takes
/// the new value as its design-time key. Offsets (position, rotation, scale)
/// need nothing: they ride on the design.
///
/// A layer whose tracks `tx` writes itself, or whose owner's timeline it writes,
/// is the editor's key edit or re-derivation, which states both sides already.
pub fn settle(doc: &Document, tx: &Transaction) -> Vec<Operation> {
    settle_tracks(doc, tx, false)
}

/// [`settle`] over the follows a main's edit writes onto its copies: only a
/// copy's own, overridden, track settles. One still equal to its source's
/// follows the main, whose field moved because its track says so (a design time
/// moved), so shifting it would override it with the main's change counted twice.
pub fn settle_follows(doc: &Document, follows: &Transaction) -> Vec<Operation> {
    settle_tracks(doc, follows, true)
}

fn settle_tracks(doc: &Document, tx: &Transaction, follows: bool) -> Vec<Operation> {
    let mut out = Vec::new();
    let wrote_tracks = |id: NodeId| {
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetTracks { id: i, .. } if *i == id))
    };
    let wrote_timeline = |id: NodeId| {
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetTimeline { id: i, .. } if *i == id))
    };
    let mut seen: Vec<NodeId> = Vec::new();
    for op in &tx.0 {
        let id = match op {
            Operation::SetOpacity { id, .. }
            | Operation::SetVisible { id, .. }
            | Operation::SetFills { id, .. }
            | Operation::SetStrokes { id, .. }
            | Operation::SetEffects { id, .. }
            | Operation::SetGeometry { id, .. } => *id,
            _ => continue,
        };
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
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
        let before = Fields::of(n);
        let after = before.clone().with(id, &tx.0);
        let source = follows
            .then(|| crate::reset::source_of(doc, id))
            .flatten()
            .and_then(|s| doc.get(s));
        let mut tracks = n.tracks().to_vec();
        for t in tracks.iter_mut() {
            if t.property.neutral().is_some() {
                continue;
            }
            let following = source.is_some_and(|s| {
                s.tracks()
                    .iter()
                    .any(|m| m.by_parent == t.by_parent && m.value == t.value)
            });
            if following {
                continue;
            }
            let (old, Some(new)) = (
                before.design_value(t.property),
                after.design_value(t.property),
            ) else {
                continue;
            };
            if old.is_some_and(|o| o == new) {
                continue;
            }
            match (old, new) {
                (Some(Value::Number(o)), Value::Number(v)) if !t.property.is_held() => {
                    let delta = v - o;
                    let range = t.property.range();
                    for k in &mut t.value.keys {
                        if let Value::Number(x) = &mut k.value {
                            *x += delta;
                            if let Some(r) = &range {
                                *x = x.clamp(*r.start(), *r.end());
                            }
                        }
                    }
                }
                (_, Value::Number(_)) if !t.property.is_held() => {}
                // At the design time of the timeline the track plays on: an
                // instance root's main side plays its main's.
                _ => {
                    let design_ms = design_ms_of(doc, id, t.by_parent);
                    t.value = with_key(&t.value, design_ms, new);
                }
            }
        }
        if tracks != n.tracks() {
            out.push(Operation::SetTracks { id, tracks });
        }
    }
    out
}

/// The motion `tx` owes the instance roots it cuts loose and keeps — a main
/// deleted or ungrouped under them — written on as a detach writes it
/// ([`detach_tracks`]), with what of it could not be carried, each phrase once.
/// A root is cut loose when the last link `tx` writes it is none: an update that
/// clears a link and points it again later keeps it. A root `tx` detaches itself
/// (its `SetDetachedFrom`) has had it written already.
pub fn stranded(doc: &Document, tx: &Transaction) -> (Vec<Operation>, Vec<String>) {
    let deleted: Vec<NodeId> =
        tx.0.iter()
            .filter_map(|op| match op {
                Operation::DeleteNode { id } => Some(*id),
                _ => None,
            })
            .collect();
    let gone: rustc_hash::FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &deleted)
        .into_iter()
        .collect();
    let detached = |id: NodeId| {
        tx.0.iter()
            .any(|op| matches!(op, Operation::SetDetachedFrom { id: d, .. } if *d == id))
    };
    let last_link = |id: NodeId| {
        tx.0.iter().rev().find_map(|op| match op {
            Operation::SetLink { id: at, link } if *at == id => Some(*link),
            _ => None,
        })
    };
    let mut roots: Vec<NodeId> = Vec::new();
    for op in &tx.0 {
        if let Operation::SetLink { id, link: None } = *op
            && !gone.contains(&id)
            && !roots.contains(&id)
            && last_link(id) == Some(None)
            && is_instance_root(doc, id)
            && !detached(id)
        {
            roots.push(id);
        }
    }
    // Only a root with motion to carry is worth a layout.
    roots.retain(|r| {
        doc.get(*r).is_some_and(|n| !n.clock().is_empty())
            || crate::build::subtree_nodes(doc, &[*r])
                .iter()
                .any(|id| doc.get(*id).is_some_and(|n| !n.tracks().is_empty()))
    });
    if roots.is_empty() {
        return Default::default();
    }
    let res = Resolved::rebuild(doc);
    let (mut ops, mut dropped) = (Vec::new(), Vec::new());
    for r in roots {
        let (o, d) = detach_tracks(doc, &res, r);
        // A member the edit deletes takes nothing.
        ops.extend(
            o.into_iter()
                .filter(|op| op.overwrites().is_none_or(|id| !gone.contains(&id))),
        );
        for p in d {
            if !dropped.contains(&p) {
                dropped.push(p);
            }
        }
    }
    (ops, dropped)
}

/// What of the motion [`stranded`] writes on the edit `tx` would cut loose
/// could not be carried, before the commit: `tx` with the links it owes
/// (`component::settle_links`), as the commit's passes see it. For the doors that
/// delete or ungroup, to say it.
pub fn stranded_dropped(doc: &Document, tx: &Transaction) -> Vec<String> {
    let mut tx = tx.clone();
    let cuts = crate::component::settle_links(doc, &tx);
    tx.0.extend(cuts);
    stranded(doc, &tx).1
}

/// What detaching the instance `root` does to the tracks in it. Its main's
/// tracks, which played on the instance's clock, are written onto the timeline
/// around it, each key's time retimed by the clock's delay and speed; the
/// root's own tracks keep playing there. A main whose timeline follows a scroll
/// or the view never read the clock: its keys keep their times, and the drive
/// is what goes. Answers the operations and what could not be carried, one
/// phrase each: the drive; a repeat, a direction, a start or ends the timeline
/// around plays its own way; a negative delay; keys the speed puts at one time;
/// keys moved past the end of the timeline around; a root property both
/// owners key, whose main's track goes; and a track no design holds at the new
/// design time (`design_breaks`), whose stored design then differs from what the
/// track plays there. Each layer is settled at the design time of the timeline
/// around, which its tracks now play on.
pub fn detach_tracks(
    doc: &Document,
    res: &Resolved,
    root: NodeId,
) -> (Vec<Operation>, Vec<String>) {
    use crate::motion::{Direction, Drive, Ends, InstanceClock, Repeat};
    let mut ops = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let (Some(main), Some(r)) = (crate::component::main_of(doc, root), doc.get(root)) else {
        return (ops, dropped);
    };
    let played = timeline_of(doc, main);
    let mut clock = r.clock().over(&played);
    let around = r.parent().and_then(|p| scope_of(doc, p));
    let landing = match around {
        Some(a) => timeline_of(doc, a),
        None => r.timeline().copied().unwrap_or_default(),
    };
    let design_ms = landing.design_ms;
    let mut drop = |what: String| {
        if !dropped.contains(&what) {
            dropped.push(what);
        }
    };
    match played.drive {
        Drive::Time => {}
        Drive::Scroll { .. } => drop("following the scroll".into()),
        Drive::View(_) => drop("playing in view".into()),
    }
    let over_time = played.drive.is_time();
    if !over_time {
        clock = InstanceClock::default().over(&Timeline::default());
    }
    let delay = match clock.delay_ms {
        d if d < 0 => {
            drop("its negative delay".into());
            0.0
        }
        d => f64::from(d),
    };
    let (mut merged, mut past) = (false, false);
    let mut retime = |t: &Track| {
        let mut keys: Vec<Key> = Vec::with_capacity(t.keys.len());
        for k in &t.keys {
            let ms = (delay + f64::from(k.ms) / clock.speed)
                .round()
                .clamp(0.0, f64::from(u32::MAX)) as u32;
            let before = keys.len();
            keys.retain(|o| o.ms != ms);
            merged |= keys.len() != before;
            // A key already past the main's length never played.
            past |= ms > landing.length_ms && k.ms <= played.length_ms;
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
                        t.property.word()
                    ));
                }
                _ => {
                    moved = true;
                    tracks.push(Keyed::new(t.id, retime(&t.value)));
                }
            }
        }
        // A detach cannot be refused, so a track no design could hold at the
        // design time it lands at (a scale off 1, a laid-out offset) is said.
        for t in tracks.iter().filter(|t| t.by_parent == nested) {
            if design_breaks(doc, id, t, design_ms).is_some() {
                drop(format!(
                    "{}'s {} at the design time",
                    n.name(),
                    t.property.word()
                ));
            }
        }
        // A nested root's own side is the one on the timeline around.
        ops.extend(settle_node(doc, res, id, tracks, design_ms, nested));
    }
    if moved {
        if clock.repeat != Repeat::Once {
            drop("its repeat".into());
        }
        if clock.direction != Direction::Normal {
            drop("its direction".into());
        }
        if over_time && r.clock().start_over(&played) != landing.start {
            drop("its start".into());
        }
        // The timeline around shows its first key before and its last after.
        if clock.ends != Ends::Both {
            drop("what it shows before and after".into());
        }
    }
    if merged {
        drop("keys its speed put at one time".into());
    }
    if past {
        let owner = around
            .and_then(|a| doc.get(a))
            .map_or(String::new(), |a| format!(" of “{}”'s timeline", a.name()));
        drop(format!("what runs past the end{owner}"));
    }
    if *r.clock() != InstanceClock::default() {
        ops.push(Operation::SetClock {
            id: root,
            clock: InstanceClock::default(),
        });
    }
    (ops, dropped)
}
