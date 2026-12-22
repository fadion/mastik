//! Keyframe timelines: motion within a screen or a variant (`docs/design/motion.md`).
//!
//! A **timeline** belongs to an owner — a top-level frame or a main — and its
//! settings ([`Timeline`]) are stored on that owner. A **track** ([`Track`]) is
//! one property of one layer, stored on the layer it animates (`Node::tracks`).
//! The stored design is the timeline at its design time, so every reader that
//! knows no time stays correct; [`eval`] evaluates a track at a time.
//!
//! Only what CSS `@keyframes` can play is keyable, so this module holds data,
//! the rules every evaluator shares ([`compose`]) and the one evaluator, never a
//! clock.

pub mod eval;
pub mod keying;
pub mod read;

use crate::id::NodeId;
use crate::item::{ItemId, Keyed};
use crate::prototype::Easing;
use kurbo::{Affine, Point, Vec2};
use peniko::Color;
use serde::{Deserialize, Serialize};

/// The longest timeline, in ms: ten minutes, past any motion inside one screen.
pub const MAX_LENGTH_MS: u32 = 600_000;

/// One animatable property of a layer.
///
/// Position, rotation and scale are **offsets** from the stored design, zero at
/// the design time; a path's distance is travelled from the design; every other
/// property is absolute, equal to the stored field there. Skew and flip are
/// never keyed. A property naming an item or a path layer may dangle: readers
/// skip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Property {
    /// Offset along the parent's x axis, in px (CSS `translate`).
    X,
    /// Offset along the parent's y axis, in px.
    Y,
    /// Offset in degrees, turns kept: 0 → 720 is two full turns.
    Rotation,
    /// Scale factor along the layer's own x axis, 1 at the design (CSS `scale`).
    /// A layer's design scale is always 1, so the factor is also the offset.
    ScaleX,
    /// Scale factor along the layer's own y axis.
    ScaleY,
    /// Opacity, 0..=1.
    Opacity,
    /// The colour of the solid fill with this item id on the same layer.
    Fill(ItemId),
    /// The colour of stop `stop` (its place along the ramp, from 0) of the
    /// gradient fill with item id `fill` on the same layer, its alpha the stop's.
    /// A stop added or removed before it moves the place it names.
    StopColor { fill: ItemId, stop: u16 },
    /// The colour of the solid stroke with this item id on the same layer.
    StrokeColor(ItemId),
    /// That stroke's width, px, `0..=MAX_STROKE_WIDTH`.
    StrokeWidth(ItemId),
    /// Where that stroke's trim starts, a fraction of the outline, `0..=1`
    /// (`Stroke::trim`).
    TrimStart(ItemId),
    /// Where that stroke's trim ends.
    TrimEnd(ItemId),
    /// A frame's or rectangle's corner radius, its four corners linked, px.
    Radius,
    /// The x offset of the drop or inner shadow with this effect id, px.
    ShadowX(ItemId),
    /// That shadow's y offset, px.
    ShadowY(ItemId),
    /// That shadow's blur radius, px, never negative.
    ShadowBlur(ItemId),
    /// That shadow's spread, px.
    ShadowSpread(ItemId),
    /// That shadow's colour, its alpha the shadow's opacity.
    ShadowColor(ItemId),
    /// The radius of the even layer or background blur with this effect id, px.
    Blur(ItemId),
    /// The layer's width, px: CSS `width`, laid out again on every frame, so
    /// keyed only through the timeline header's resize toggle set to size.
    Width,
    /// The layer's height, px.
    Height,
    /// Whether the layer is shown, 1 or 0, always held (CSS `visibility` on
    /// `steps(1)`).
    Visible,
    /// How far along the outline of `layer` the layer has travelled, 0 at its
    /// start to 1 at its end (CSS `offset-distance`): the layer travels the
    /// outline's shape from where it sits at the design time, turned with its
    /// tangent when `turn` (CSS `offset-rotate`). The reference may dangle:
    /// readers skip the track. Not `path`, which the MCP's short forms read as
    /// path data.
    Path {
        #[serde(with = "crate::prototype::wire")]
        layer: NodeId,
        #[serde(default, skip_serializing_if = "is_false")]
        turn: bool,
    },
}

impl Property {
    /// Whether this property's keys hold a colour rather than a number.
    pub fn is_colour(self) -> bool {
        matches!(
            self,
            Property::Fill(_)
                | Property::StopColor { .. }
                | Property::StrokeColor(_)
                | Property::ShadowColor(_)
        )
    }

    /// The fill, stroke or effect item this property names, if it names one.
    pub fn item(self) -> Option<ItemId> {
        match self {
            Property::Fill(i)
            | Property::StrokeColor(i)
            | Property::StrokeWidth(i)
            | Property::TrimStart(i)
            | Property::TrimEnd(i)
            | Property::ShadowX(i)
            | Property::ShadowY(i)
            | Property::ShadowBlur(i)
            | Property::ShadowSpread(i)
            | Property::ShadowColor(i)
            | Property::Blur(i)
            | Property::StopColor { fill: i, .. } => Some(i),
            _ => None,
        }
    }

    /// The values this property's numbers may take, `None` for a colour's and
    /// for a number any value of which plays (an offset, a shadow's offset or
    /// spread).
    pub fn range(self) -> Option<std::ops::RangeInclusive<f64>> {
        match self {
            Property::Opacity
            | Property::Visible
            | Property::Path { .. }
            | Property::TrimStart(_)
            | Property::TrimEnd(_) => Some(0.0..=1.0),
            Property::StrokeWidth(_) => Some(0.0..=crate::node::MAX_STROKE_WIDTH),
            // Each held to what its field's own door takes, so the design
            // time can always settle what the track holds.
            Property::ShadowBlur(_) | Property::Blur(_) => Some(0.0..=crate::effect::MAX_BLUR),
            Property::Radius | Property::Width | Property::Height => {
                Some(0.0..=crate::limits::GEOMETRY_LIMIT)
            }
            _ => None,
        }
    }

    /// Whether an instance root may carry this property once per owner, the two
    /// combined: transforms add and opacities multiply. Any other property may be
    /// keyed by one of them only.
    pub fn combines(self) -> bool {
        matches!(
            self,
            Property::X
                | Property::Y
                | Property::Rotation
                | Property::ScaleX
                | Property::ScaleY
                | Property::Opacity
        )
    }

    /// The value at which this property leaves the design untouched, for the
    /// offsets; `None` for the absolute properties, whose neutral value is the
    /// design's own.
    pub fn neutral(self) -> Option<f64> {
        match self {
            Property::X | Property::Y | Property::Rotation => Some(0.0),
            Property::ScaleX | Property::ScaleY => Some(1.0),
            _ => None,
        }
    }

    /// The property as a sentence and the timeline panel name it, without the
    /// item's place among its neighbours (`fill`, not `fill 2`).
    pub fn word(self) -> &'static str {
        match self {
            Property::X => "x",
            Property::Y => "y",
            Property::Rotation => "rotation",
            Property::ScaleX => "scale x",
            Property::ScaleY => "scale y",
            Property::Opacity => "opacity",
            Property::Fill(_) => "fill",
            Property::StopColor { .. } => "stop colour",
            Property::StrokeColor(_) => "stroke colour",
            Property::StrokeWidth(_) => "stroke width",
            Property::TrimStart(_) => "trim start",
            Property::TrimEnd(_) => "trim end",
            Property::Radius => "radius",
            Property::ShadowX(_) => "shadow x",
            Property::ShadowY(_) => "shadow y",
            Property::ShadowBlur(_) => "shadow blur",
            Property::ShadowSpread(_) => "shadow spread",
            Property::ShadowColor(_) => "shadow colour",
            Property::Blur(_) => "blur",
            Property::Width => "width",
            Property::Height => "height",
            Property::Visible => "visibility",
            Property::Path { .. } => "path",
        }
    }

    /// Whether this property's number is a factor or a fraction, which every
    /// reader shows as a percent: scale, opacity, a path's distance, a trim.
    pub fn is_fraction(self) -> bool {
        matches!(
            self,
            Property::ScaleX
                | Property::ScaleY
                | Property::Opacity
                | Property::Path { .. }
                | Property::TrimStart(_)
                | Property::TrimEnd(_)
        )
    }

    /// Whether this property only ever holds, jumping at each key whatever its
    /// ease says: visibility, which CSS switches at once.
    pub fn is_held(self) -> bool {
        self == Property::Visible
    }

    /// The layer whose outline a path track travels, and whether it turns with it.
    pub fn path(self) -> Option<(NodeId, bool)> {
        match self {
            Property::Path { layer, turn } => Some((layer, turn)),
            _ => None,
        }
    }

    /// This property with the path layer it names passed through `f`. A copy
    /// within a document never calls it (the copy travels the same outline);
    /// vendoring into another does, where the published id names nothing.
    pub fn map_layers(self, f: &mut impl FnMut(NodeId) -> NodeId) -> Property {
        match self {
            Property::Path { layer, turn } => Property::Path {
                layer: f(layer),
                turn,
            },
            p => p,
        }
    }

    /// The property with what it may change without becoming another left out:
    /// a path track's layer and turn. One timeline keys each slot once.
    pub fn slot(self) -> Property {
        match self {
            Property::Path { .. } => Property::Path {
                layer: NodeId::NOWHERE,
                turn: false,
            },
            p => p,
        }
    }

    /// Whether this property turns or scales the layer, which a path track
    /// refuses: CSS applies `rotate` and `scale` outside the offset, so they
    /// would turn the path.
    pub fn turns(self) -> bool {
        matches!(
            self,
            Property::Rotation | Property::ScaleX | Property::ScaleY
        )
    }
}

/// A key's value: a number for every property but a colour's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Number(f64),
    Color(Color),
}

impl Value {
    pub fn number(self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(n),
            Value::Color(_) => None,
        }
    }

    pub fn color(self) -> Option<Color> {
        match self {
            Value::Color(c) => Some(c),
            Value::Number(_) => None,
        }
    }

    fn is_finite(self) -> bool {
        match self {
            Value::Number(n) => n.is_finite(),
            Value::Color(c) => c.components.iter().all(|x| x.is_finite()),
        }
    }
}

/// Where a `steps()` ease jumps: CSS's `jump-start`, `jump-end`, `jump-none` and
/// `jump-both`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Jump {
    Start,
    #[default]
    End,
    None,
    Both,
}

/// How a property travels from one key to the next. The last key's ease is
/// never read.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ease {
    /// A CSS curve over the segment.
    Curve(Easing),
    /// A spring from this key's value to the next's. The segment plays as long as
    /// the spring takes to settle, cut at the next key if that comes first.
    Spring {
        mass: f64,
        stiffness: f64,
        damping: f64,
    },
    /// CSS `steps(count, jump)`. *Hold* is `steps(1, jump-end)`. Keys only, never
    /// a screen transition.
    Steps { count: u32, jump: Jump },
}

impl Default for Ease {
    /// The curve a new prototype link takes, so the two motions start alike.
    fn default() -> Self {
        Ease::Curve(Easing::EaseOut)
    }
}

impl Ease {
    /// Whether every number is finite, a spring's positive, a cubic's x within
    /// 0..=1 and a step count at least one (two for `jump-none`, as CSS asks).
    pub fn is_usable(&self) -> bool {
        match *self {
            Ease::Curve(curve) => crate::prototype::Timing::Ease { curve, ms: 0 }.is_usable(),
            Ease::Spring {
                mass,
                stiffness,
                damping,
            } => [mass, stiffness, damping]
                .iter()
                .all(|x| x.is_finite() && *x > 0.0),
            Ease::Steps { count, jump } => count >= if jump == Jump::None { 2 } else { 1 },
        }
    }
}

/// One key: a time on its timeline, the value there, and the ease to the next.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Milliseconds from the timeline's start. May lie past the timeline's
    /// length (a layer reparented into a shorter one); such a key never plays.
    pub ms: u32,
    pub value: Value,
    #[serde(default, skip_serializing_if = "is_default_ease")]
    pub ease: Ease,
}

fn is_default_ease(e: &Ease) -> bool {
    *e == Ease::default()
}

/// One property of one layer over time: its keys, sorted by time, never two at
/// one time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub property: Property,
    pub keys: Vec<Key>,
    /// On an instance root only: whether this track belongs to the timeline
    /// around the instance rather than to its main's. Main tracks reach the root
    /// through the main; the parent's are written on the instance itself.
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_parent: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Track {
    /// The key at exactly `ms`, if there is one.
    pub fn key_at(&self, ms: u32) -> Option<&Key> {
        self.keys.iter().find(|k| k.ms == ms)
    }

    /// The time of the last key, 0 for none.
    pub fn end_ms(&self) -> u32 {
        self.keys.last().map_or(0, |k| k.ms)
    }
}

/// Why the door refuses a layer's tracks or an owner's timeline.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum MotionError {
    #[error("a track has no keys")]
    NoKeys,
    #[error("a track's keys are not in time order, or two share a time")]
    KeyOrder,
    #[error("a key's value is not finite")]
    NonFinite,
    #[error("a key holds a {0} where its property needs the other kind of value")]
    WrongValue(&'static str),
    #[error("an opacity key lies outside 0–100%")]
    OpacityRange,
    #[error("a {0} key lies outside the values it may take")]
    Range(&'static str),
    #[error("a visibility key is neither 1 (shown) nor 0 (hidden)")]
    NotOnOff,
    #[error("a key's ease is not usable")]
    BadEase,
    #[error("two tracks on one layer share the id {0:?}")]
    DuplicateTrack(ItemId),
    #[error("the {} is keyed twice by one timeline", .0.word())]
    DuplicateProperty(Property),
    #[error("the {} may be keyed by one of the instance's two timelines only", .0.word())]
    TwoOwners(Property),
    #[error(
        "a layer moving along a path keys no rotation or scale: CSS turns and scales outside \
         the path, so the path would turn with them"
    )]
    PathTurns,
    #[error("a timeline's length runs from 1 ms to 10 minutes, and its design time lies within it")]
    BadLength,
    #[error("a timeline repeats at least once, and never holds a single frame")]
    BadRepeat,
    #[error("an instance plays at a speed from 0.1× to 10×, with a delay of at most 10 minutes")]
    BadClock,
    #[error("a scroll range is two finite offsets, its end past its start")]
    BadRange,
    #[error(
        "in view follows each use of a component as it scrolls past; a screen's timeline \
         follows its scroll or the clock"
    )]
    ViewOnScreen,
    #[error(
        "each use of a component starts on entering the view; a screen's timeline starts after \
         its transition or with it"
    )]
    EntersOnScreen,
}

/// Checks a layer's tracks as the door takes them: keys present, in strict time
/// order, finite and of the property's kind, usable eases, and one track per
/// property and timeline. Fill references are never checked — they may dangle,
/// and readers skip a track whose fill is gone.
pub fn check(tracks: &[Keyed<Track>]) -> Result<(), MotionError> {
    let mut ids = rustc_hash::FxHashSet::default();
    let mut seen = rustc_hash::FxHashSet::default();
    for t in tracks {
        if !ids.insert(t.id) {
            return Err(MotionError::DuplicateTrack(t.id));
        }
        let slot = t.property.slot();
        if !seen.insert((slot, t.by_parent)) {
            return Err(MotionError::DuplicateProperty(t.property));
        }
        if !slot.combines() && seen.contains(&(slot, !t.by_parent)) {
            return Err(MotionError::TwoOwners(t.property));
        }
        if t.keys.is_empty() {
            return Err(MotionError::NoKeys);
        }
        if t.keys.windows(2).any(|w| w[0].ms >= w[1].ms) {
            return Err(MotionError::KeyOrder);
        }
        for k in &t.keys {
            if !k.value.is_finite() {
                return Err(MotionError::NonFinite);
            }
            match (t.property.is_colour(), k.value) {
                (true, Value::Number(_)) => return Err(MotionError::WrongValue("number")),
                (false, Value::Color(_)) => return Err(MotionError::WrongValue("colour")),
                _ => {}
            }
            if let (Some(range), Some(v)) = (t.property.range(), k.value.number())
                && !range.contains(&v)
            {
                return Err(match t.property {
                    Property::Opacity => MotionError::OpacityRange,
                    Property::Visible => MotionError::NotOnOff,
                    p => MotionError::Range(p.word()),
                });
            }
            if t.property == Property::Visible && !matches!(k.value.number(), Some(0.0 | 1.0)) {
                return Err(MotionError::NotOnOff);
            }
            if !k.ease.is_usable() {
                return Err(MotionError::BadEase);
            }
        }
    }
    // Either owner's: both are written on the one element.
    if tracks.iter().any(|t| t.property.path().is_some())
        && tracks.iter().any(|t| t.property.turns())
    {
        return Err(MotionError::PathTurns);
    }
    Ok(())
}

/// The frame grid keys and the playhead snap to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Snap {
    #[default]
    Fps60,
    Fps30,
    Off,
}

impl Snap {
    /// One frame in ms, `None` when snapping is off.
    pub fn frame_ms(self) -> Option<f64> {
        match self {
            Snap::Fps60 => Some(1000.0 / 60.0),
            Snap::Fps30 => Some(1000.0 / 30.0),
            Snap::Off => None,
        }
    }

    /// `ms` on the nearest frame, rounded to whole ms as keys store them.
    pub fn snap(self, ms: f64) -> u32 {
        let ms = match self.frame_ms() {
            Some(f) => (ms / f).round() * f,
            None => ms,
        };
        ms.round().clamp(0.0, f64::from(u32::MAX)) as u32
    }
}

/// How many times a timeline plays (CSS `animation-iteration-count`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Once,
    Times(u32),
    Forever,
    /// One frame, still: the delay picks it (`animation-play-state: paused`).
    /// An instance's clock only.
    Hold,
}

/// Which way each pass runs (CSS `animation-direction`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

/// When a timeline's clock starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Start {
    /// Once the transition or morph has ended; until then the owner shows the
    /// first key, so the move carries that pose.
    #[default]
    AfterTransition,
    /// Together with the transition.
    WithTransition,
    /// Once the transition has ended and the use shows in its scroller's view
    /// ([`shows`]), then over time to the end wherever it scrolls: an
    /// instance's only. Until then it stands at its clock's start.
    InView,
}

impl Start {
    /// Every start, in the order the menus list them.
    pub const ALL: [Start; 3] = [Start::AfterTransition, Start::WithTransition, Start::InView];

    /// How the menus name it.
    pub fn label(self) -> &'static str {
        match self {
            Start::AfterTransition => "After the transition",
            Start::WithTransition => "With the transition",
            Start::InView => "On entering the view",
        }
    }
}

/// How much of a use must show for [`Start::InView`], px. Not 0: a box flush
/// with the fold, as each screen-tall section is, would play before it is seen.
pub const SHOWS_PX: f64 = 1.0;

/// Whether a use `top` px from the top of a view `view` tall, `height` tall
/// itself, shows in it, as [`ViewRange::progress`] measures them.
pub fn shows(top: f64, height: f64, view: f64) -> bool {
    let risen = view - top;
    risen >= SHOWS_PX && risen <= view + height
}

/// What shows before a timeline starts and after it ends (CSS
/// `animation-fill-mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ends {
    /// The stored design (`none`).
    Design,
    /// The first key before, the design after (`backwards`).
    First,
    /// The design before, the last key after (`forwards`).
    Last,
    /// The first key before and the last key after (`both`).
    #[default]
    Both,
}

/// A timeline's settings, stored on its owner.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub length_ms: u32,
    /// The time the stored design shows. An entrance whose first key is hidden
    /// puts it at the settled end, which PNG export and reduced motion show.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub design_ms: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub snap: Snap,
    #[serde(default, skip_serializing_if = "is_default")]
    pub repeat: Repeat,
    #[serde(default, skip_serializing_if = "is_default")]
    pub direction: Direction,
    #[serde(default, skip_serializing_if = "is_default")]
    pub start: Start,
    /// What its time follows: the clock, a scroller's offset, or each use's
    /// way through the view. `start` is read only over time; it stays a field
    /// of its own because an instance's clock shares [`Start`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub drive: Drive,
}

/// What a timeline's time follows. The keys keep their milliseconds either way:
/// a scroll range is laid over the length as CSS lays keyframe percentages over
/// `animation-range`, so a range change stretches the keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Drive {
    /// The clock, from when its owner is shown.
    #[default]
    Time,
    /// A scroller's offset from `from` to `to` px, down, or across for a frame
    /// that scrolls only sideways. `frame` names one of the screen's scrolling
    /// frames; `None` is the screen's own scroll, or on a main the nearest
    /// scrolling frame above each use. A named frame gone or no longer
    /// scrolling holds the design, as a scroll effect's does.
    Scroll {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "crate::prototype::wire_opt"
        )]
        frame: Option<NodeId>,
        from: f64,
        to: f64,
    },
    /// Each use of a main, as it crosses its scroller's view over `ViewRange`:
    /// a main's timeline only.
    View(ViewRange),
}

impl Drive {
    /// Whether the timeline plays over time.
    pub fn is_time(&self) -> bool {
        matches!(self, Drive::Time)
    }

    /// This drive with the scrolling frame it names passed through `f`.
    pub fn map_layers(self, f: &mut impl FnMut(NodeId) -> NodeId) -> Drive {
        match self {
            Drive::Scroll {
                frame: Some(fr),
                from,
                to,
            } => Drive::Scroll {
                frame: Some(f(fr)),
                from,
                to,
            },
            d => d,
        }
    }
}

/// Which stretch of a use's way through the view a timeline spans: CSS's view
/// timeline ranges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewRange {
    /// From its top edge reaching the bottom of the view to its whole height
    /// inside (`entry`).
    #[default]
    Enter,
    /// From first showing to last showing (`cover`).
    Cover,
    /// From its top edge reaching the top of the view until it has gone (`exit`).
    Exit,
    /// While all of it is inside the view (`contain`).
    Contain,
}

impl ViewRange {
    /// Every range, in the order the header lists them.
    pub const ALL: [ViewRange; 4] = [
        ViewRange::Enter,
        ViewRange::Cover,
        ViewRange::Exit,
        ViewRange::Contain,
    ];

    /// CSS's name for the range.
    pub fn css(self) -> &'static str {
        match self {
            ViewRange::Enter => "entry",
            ViewRange::Cover => "cover",
            ViewRange::Exit => "exit",
            ViewRange::Contain => "contain",
        }
    }

    /// How the header and the diff name it.
    pub fn label(self) -> &'static str {
        match self {
            ViewRange::Enter => "As it enters",
            ViewRange::Cover => "While it crosses",
            ViewRange::Exit => "As it leaves",
            ViewRange::Contain => "While fully in view",
        }
    }

    /// The share of the range a subject `top` px from the top of a view
    /// `view` tall, `height` tall itself, has crossed, 0–1, the view's top at
    /// 0. The subject comes in at the view's bottom and leaves at its top, as
    /// CSS measures a block view timeline.
    pub fn progress(self, top: f64, height: f64, view: f64) -> f64 {
        // Each range as (start, end) on how far the subject's top has risen
        // from the view's bottom.
        let risen = view - top;
        let (start, end) = match self {
            ViewRange::Enter => (0.0, height.min(view)),
            ViewRange::Cover => (0.0, view + height),
            ViewRange::Exit => (view.max(height), view + height),
            ViewRange::Contain => (height.min(view), view.max(height)),
        };
        match end - start {
            span if span <= f64::EPSILON => f64::from(u8::from(risen >= end)),
            span => ((risen - start) / span).clamp(0.0, 1.0),
        }
    }
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl Default for Timeline {
    /// What a first key makes: one second, designed at its start.
    fn default() -> Self {
        Timeline {
            length_ms: 1000,
            design_ms: 0,
            snap: Snap::default(),
            repeat: Repeat::default(),
            direction: Direction::default(),
            start: Start::default(),
            drive: Drive::Time,
        }
    }
}

impl Timeline {
    /// Checks a timeline as the door takes it.
    pub fn check(&self) -> Result<(), MotionError> {
        if self.length_ms == 0 || self.length_ms > MAX_LENGTH_MS || self.design_ms > self.length_ms
        {
            return Err(MotionError::BadLength);
        }
        if let Drive::Scroll { from, to, .. } = self.drive
            && !(from.is_finite() && to.is_finite() && to > from)
        {
            return Err(MotionError::BadRange);
        }
        match self.repeat {
            Repeat::Times(0) | Repeat::Hold => Err(MotionError::BadRepeat),
            _ => Ok(()),
        }
    }

    /// Checks a timeline against its owner, a main or a screen: only a main's
    /// has uses that cross a view.
    pub fn check_owner(&self, main: bool) -> Result<(), MotionError> {
        match (main, self.drive, self.start) {
            (false, Drive::View(_), _) => Err(MotionError::ViewOnScreen),
            (false, _, Start::InView) => Err(MotionError::EntersOnScreen),
            _ => Ok(()),
        }
    }

    /// How this timeline plays with no instance clock over it.
    pub fn clock(&self) -> Clock {
        Clock {
            delay_ms: 0,
            repeat: self.repeat,
            direction: self.direction,
            speed: 1.0,
            ends: Ends::default(),
        }
    }
}

/// How one run of a timeline plays: what CSS's `animation-*` properties say.
/// A screen's comes from its [`Timeline`]; an instance's adds its own settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    /// May be negative, to start part-way in.
    pub delay_ms: i32,
    pub repeat: Repeat,
    pub direction: Direction,
    /// Positive; 2 plays twice as fast.
    pub speed: f64,
    pub ends: Ends,
}

/// The slowest and fastest an instance may play its main's timeline.
pub const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.1..=10.0;

/// How an instance plays its main's timeline, whichever of its variants it
/// shows: the instance's *Motion* card. Each field left `None` follows the
/// timeline's own, as each `var(--m-*, …)` in code export falls back to it.
/// Inert on a layer that is not an instance root.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InstanceClock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    /// May be negative, to start part-way in; with *Hold*, the frame shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<i32>,
    /// *Hold* is an instance's only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    /// Within [`SPEED_RANGE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<Ends>,
}

impl InstanceClock {
    /// Every field follows the timeline.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Checks a clock as the door takes it: a speed within [`SPEED_RANGE`], a
    /// delay within a timeline's longest either way, and at least one pass.
    pub fn check(&self) -> Result<(), MotionError> {
        if self
            .speed
            .is_some_and(|s| !s.is_finite() || !SPEED_RANGE.contains(&s))
        {
            return Err(MotionError::BadClock);
        }
        if self
            .delay_ms
            .is_some_and(|d| d.unsigned_abs() > MAX_LENGTH_MS)
        {
            return Err(MotionError::BadClock);
        }
        match self.repeat {
            Some(Repeat::Times(0)) => Err(MotionError::BadRepeat),
            _ => Ok(()),
        }
    }

    /// How `timeline` plays under this clock.
    pub fn over(&self, timeline: &Timeline) -> Clock {
        let own = timeline.clock();
        Clock {
            delay_ms: self.delay_ms.unwrap_or(own.delay_ms),
            repeat: self.repeat.unwrap_or(own.repeat),
            direction: self.direction.unwrap_or(own.direction),
            speed: self.speed.unwrap_or(own.speed),
            ends: self.ends.unwrap_or(own.ends),
        }
    }

    /// When `timeline` starts under this clock.
    pub fn start_over(&self, timeline: &Timeline) -> Start {
        self.start.unwrap_or(timeline.start)
    }

    /// Whether an instance on this clock waits to enter the view before
    /// `timeline` starts: never under a scroll, which reads no start, nor
    /// under *Hold*, whose one frame shows from the first.
    pub fn waits_for_view(&self, timeline: &Timeline) -> bool {
        timeline.drive.is_time()
            && self.start_over(timeline) == Start::InView
            && self.over(timeline).repeat != Repeat::Hold
    }
}

/// The animated state of one layer at one time, from one timeline or two.
/// Offsets are neutral where no track keys them.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// Offset in the parent's space, px.
    pub offset: Vec2,
    /// Offset in degrees.
    pub rotation: f64,
    pub scale: Vec2,
    /// Absolute opacity, `None` where no track keys it.
    pub opacity: Option<f64>,
    /// Every other absolute property a track keys (colours, widths, radius,
    /// shadows, blurs, size, visibility), each once, with its value.
    pub values: Vec<(Property, Value)>,
}

impl Default for Pose {
    fn default() -> Self {
        Pose {
            offset: Vec2::ZERO,
            rotation: 0.0,
            scale: Vec2::new(1.0, 1.0),
            opacity: None,
            values: Vec::new(),
        }
    }
}

impl Pose {
    /// Whether this pose leaves the transform as designed.
    pub fn transform_is_neutral(&self) -> bool {
        self.offset == Vec2::ZERO && self.rotation == 0.0 && self.scale == Vec2::new(1.0, 1.0)
    }

    /// The colour this pose gives fill `item`, if it keys it.
    pub fn fill(&self, item: ItemId) -> Option<Color> {
        self.values.iter().find_map(|(p, v)| match p {
            Property::Fill(i) if *i == item => v.color(),
            _ => None,
        })
    }

    /// Two owners' poses on one instance root: transforms add (scales
    /// multiply), opacities multiply, and any other property comes from
    /// whichever keys it.
    pub fn combine(&self, other: &Pose) -> Pose {
        let opacity = match (self.opacity, other.opacity) {
            (Some(a), Some(b)) => Some(a * b),
            (a, b) => a.or(b),
        };
        let mut values = self.values.clone();
        values.extend(
            other
                .values
                .iter()
                .filter(|(p, _)| !self.values.iter().any(|(s, _)| s == p)),
        );
        Pose {
            offset: self.offset + other.offset,
            rotation: self.rotation + other.rotation,
            scale: Vec2::new(self.scale.x * other.scale.x, self.scale.y * other.scale.y),
            opacity,
            values,
        }
    }
}

/// A layer's local transform under `pose`, in CSS's order: `translate`, then
/// `rotate` and `scale` about the pivot, then the static skew and flip.
///
/// `design` is the stored local transform (translation, rotation, skew, flip,
/// never scale) and `pivot` the point in the layer's own space it turns about.
/// The design's rotation joins the pose's, so a neutral pose returns `design`.
pub fn compose(design: Affine, pivot: Point, pose: &Pose) -> Affine {
    if pose.transform_is_neutral() {
        return design;
    }
    let angle = crate::build::Orientation::of(design).angle;
    let [a, b, c, d, _, _] = design.as_coeffs();
    // What is left once the rotation is taken off: the skew and flip.
    let rest = Affine::rotate(-angle) * Affine::new([a, b, c, d, 0.0, 0.0]);
    let at = design * pivot;
    Affine::translate(at.to_vec2() + pose.offset)
        * Affine::rotate(angle + pose.rotation.to_radians())
        * Affine::scale_non_uniform(pose.scale.x, pose.scale.y)
        * rest
        * Affine::translate(-pivot.to_vec2())
}

/// The outline a path track travels, in the keyed layer's parent space,
/// measured by arc length as CSS's `offset-distance` is. Only its first
/// subpath, which is all code export writes.
pub struct Route {
    /// The first subpath, as code export writes it.
    pub path: kurbo::BezPath,
    measured: crate::profile::Measured,
}

impl Route {
    /// `path`'s first subpath, or `None` when it has no length.
    pub fn new(path: &kurbo::BezPath) -> Option<Route> {
        let path = crate::geometry::subpaths(path).into_iter().next()?;
        let measured = crate::profile::Measured::new(&path);
        measured.point_at(0.0)?;
        Some(Route { path, measured })
    }

    /// The point `d` of the way along, clamped to the ends, and the angle in
    /// radians the route runs there.
    pub fn at(&self, d: f64) -> (Point, f64) {
        let (p, dir) = self
            .measured
            .point_at(d)
            .unwrap_or((Point::ORIGIN, Vec2::new(1.0, 0.0)));
        (p, dir.y.atan2(dir.x))
    }
}

impl Pose {
    /// Folds this pose's path distance into its offset and turn: the layer moves
    /// by how far the route's point there lies from its point at `design`, the
    /// distance the design shows, and turns by the difference of their tangents
    /// when its track turns with the path. The distance stays in `values`.
    pub fn follow(&mut self, route: &Route, design: f64) {
        let Some((turn, d)) = self.values.iter().find_map(|(p, v)| {
            let (_, turn) = p.path()?;
            Some((turn, v.number()?))
        }) else {
            return;
        };
        let ((at, a), (from, a0)) = (route.at(d), route.at(design));
        self.offset += at - from;
        if turn {
            self.rotation += (a - a0).to_degrees();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Affine, b: Affine) -> bool {
        a.as_coeffs()
            .iter()
            .zip(b.as_coeffs())
            .all(|(x, y)| (x - y).abs() < 1e-9)
    }

    fn track(property: Property, keys: &[(u32, f64)]) -> Keyed<Track> {
        Keyed::new(
            ItemId::positional(0),
            Track {
                property,
                keys: keys
                    .iter()
                    .map(|&(ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    })
                    .collect(),
                by_parent: false,
            },
        )
    }

    /// A neutral pose gives back the design, rotated, skewed and flipped alike.
    #[test]
    fn a_neutral_pose_is_the_design() {
        let design = Affine::translate((40.0, 10.0))
            * Affine::rotate(0.6)
            * crate::build::skew_x(0.2)
            * Affine::FLIP_X;
        let p = Pose::default();
        assert!(close(compose(design, Point::new(5.0, 7.0), &p), design));
        // Not the early return: a zero offset through the full path agrees too.
        let tiny = Pose {
            rotation: 1e-300,
            ..Pose::default()
        };
        assert!(close(compose(design, Point::new(5.0, 7.0), &tiny), design));
    }

    /// Rotation turns about the pivot, which stays where the design put it.
    #[test]
    fn rotation_turns_about_the_pivot() {
        let design = Affine::translate((100.0, 50.0)) * Affine::rotate(0.3);
        let pivot = Point::new(20.0, 10.0);
        let pose = Pose {
            rotation: 90.0,
            ..Pose::default()
        };
        let m = compose(design, pivot, &pose);
        let at = design * pivot;
        assert!((m * pivot - at).hypot() < 1e-9);
        let want = Affine::translate(at.to_vec2())
            * Affine::rotate(0.3 + std::f64::consts::FRAC_PI_2)
            * Affine::translate(-pivot.to_vec2());
        assert!(close(m, want));
    }

    /// Scale sits inside the rotation and outside the skew and flip, as CSS's
    /// `rotate`, `scale`, `transform` order puts it; the offset is in the parent.
    #[test]
    fn scale_lies_between_the_rotation_and_the_skew() {
        let design = Affine::rotate(0.5) * crate::build::skew_x(0.25) * Affine::FLIP_Y;
        let pose = Pose {
            offset: Vec2::new(3.0, -4.0),
            scale: Vec2::new(2.0, 0.5),
            ..Pose::default()
        };
        let m = compose(design, Point::ORIGIN, &pose);
        let want = Affine::translate((3.0, -4.0))
            * Affine::rotate(0.5)
            * Affine::scale_non_uniform(2.0, 0.5)
            * crate::build::skew_x(0.25)
            * Affine::FLIP_Y;
        assert!(close(m, want));
    }

    /// Two owners add their offsets and rotations and multiply scale and opacity.
    #[test]
    fn two_owners_add_transforms_and_multiply_opacity() {
        let fill = ItemId(NodeId { actor: 1, seq: 9 });
        let a = Pose {
            offset: Vec2::new(10.0, 0.0),
            rotation: 30.0,
            scale: Vec2::new(2.0, 2.0),
            opacity: Some(0.5),
            values: vec![(Property::Fill(fill), Value::Color(Color::BLACK))],
        };
        let b = Pose {
            offset: Vec2::new(0.0, 5.0),
            rotation: 15.0,
            scale: Vec2::new(0.5, 3.0),
            opacity: Some(0.5),
            values: vec![
                (Property::Fill(fill), Value::Color(Color::WHITE)),
                (Property::Radius, Value::Number(8.0)),
            ],
        };
        let c = a.combine(&b);
        assert_eq!(c.offset, Vec2::new(10.0, 5.0));
        assert_eq!(c.rotation, 45.0);
        assert_eq!(c.scale, Vec2::new(1.0, 6.0));
        assert_eq!(c.opacity, Some(0.25));
        assert_eq!(c.fill(fill), Some(Color::BLACK));
        assert_eq!(c.values.len(), 2, "the radius only the other keys");
        assert_eq!(Pose::default().combine(&a).opacity, Some(0.5));
    }

    /// The door's refusals: no keys, unsorted keys, the wrong kind of value, an
    /// opacity past 100%, a bad ease, and a property keyed twice by one timeline.
    #[test]
    fn check_refuses_what_no_timeline_could_play() {
        assert_eq!(
            check(&[track(Property::X, &[(0, 0.0), (500, 10.0)])]),
            Ok(())
        );
        assert_eq!(check(&[track(Property::X, &[])]), Err(MotionError::NoKeys));
        assert_eq!(
            check(&[track(Property::X, &[(500, 0.0), (500, 1.0)])]),
            Err(MotionError::KeyOrder)
        );
        assert_eq!(
            check(&[track(Property::X, &[(0, f64::NAN)])]),
            Err(MotionError::NonFinite)
        );
        let fill = Property::Fill(ItemId::positional(3));
        assert_eq!(
            check(&[track(fill, &[(0, 1.0)])]),
            Err(MotionError::WrongValue("number"))
        );
        assert_eq!(
            check(&[track(Property::Opacity, &[(0, 1.5)])]),
            Err(MotionError::OpacityRange)
        );
        let mut steps = track(Property::Y, &[(0, 0.0)]);
        steps.value.keys[0].ease = Ease::Steps {
            count: 1,
            jump: Jump::None,
        };
        assert_eq!(check(&[steps]), Err(MotionError::BadEase));

        let mut second = track(Property::X, &[(0, 0.0)]);
        second.id = ItemId::positional(1);
        let first = track(Property::X, &[(0, 0.0)]);
        assert_eq!(
            check(&[first.clone(), second.clone()]),
            Err(MotionError::DuplicateProperty(Property::X))
        );
        // The same property once per owner is how an instance root combines.
        second.value.by_parent = true;
        assert_eq!(check(&[first, second]), Ok(()));
    }

    /// A fill may be keyed by one of an instance root's two timelines only.
    #[test]
    fn a_colour_is_keyed_by_one_owner_only() {
        let fill = Property::Fill(ItemId::positional(3));
        let key = |by_parent, id| {
            Keyed::new(
                ItemId::positional(id),
                Track {
                    property: fill,
                    keys: vec![Key {
                        ms: 0,
                        value: Value::Color(Color::WHITE),
                        ease: Ease::default(),
                    }],
                    by_parent,
                },
            )
        };
        assert_eq!(
            check(&[key(false, 0), key(true, 1)]),
            Err(MotionError::TwoOwners(fill))
        );
    }

    /// Each bounded property's keys stay in its range, and visibility is 0 or 1.
    ///
    /// flip: `check` without its range test → fails at "a negative width".
    #[test]
    fn check_holds_each_property_to_its_range() {
        let s = ItemId::positional(4);
        assert_eq!(
            check(&[track(Property::StrokeWidth(s), &[(0, -1.0)])]),
            Err(MotionError::Range("stroke width")),
            "a negative width"
        );
        assert_eq!(
            check(&[track(Property::Radius, &[(0, -2.0)])]),
            Err(MotionError::Range("radius"))
        );
        // A blur past what an effect may hold, and a size past the geometry
        // limit, are refused as their own doors refuse them.
        let past = crate::effect::MAX_BLUR + 1.0;
        assert_eq!(
            check(&[track(Property::Blur(s), &[(0, past)])]),
            Err(MotionError::Range(Property::Blur(s).word())),
            "a blur past the cap"
        );
        let wide = crate::limits::GEOMETRY_LIMIT * 2.0;
        assert!(check(&[track(Property::Width, &[(0, wide)])]).is_err());
        assert_eq!(
            check(&[track(Property::Visible, &[(0, 0.5)])]),
            Err(MotionError::NotOnOff)
        );
        assert_eq!(
            check(&[track(Property::ShadowX(s), &[(0, -40.0), (300, 40.0)])]),
            Ok(()),
            "an offset may go either way"
        );
        assert_eq!(
            check(&[track(Property::StrokeColor(s), &[(0, 1.0)])]),
            Err(MotionError::WrongValue("number"))
        );
    }

    /// A timeline's length is bounded, its design time lies in it, and only an
    /// instance's clock may hold a frame.
    #[test]
    fn timeline_check_bounds_length_and_repeat() {
        assert_eq!(Timeline::default().check(), Ok(()));
        let t = |f: fn(&mut Timeline)| {
            let mut t = Timeline::default();
            f(&mut t);
            t.check()
        };
        assert_eq!(t(|t| t.length_ms = 0), Err(MotionError::BadLength));
        assert_eq!(t(|t| t.design_ms = 1001), Err(MotionError::BadLength));
        assert_eq!(
            t(|t| t.length_ms = MAX_LENGTH_MS + 1),
            Err(MotionError::BadLength)
        );
        assert_eq!(t(|t| t.repeat = Repeat::Hold), Err(MotionError::BadRepeat));
        assert_eq!(
            t(|t| t.repeat = Repeat::Times(0)),
            Err(MotionError::BadRepeat)
        );
    }

    /// The 60 fps grid rounds to whole ms the way keys store them.
    #[test]
    fn snapping_lands_on_the_frame_grid() {
        assert_eq!(Snap::Fps60.snap(25.0), 33);
        assert_eq!(Snap::Fps30.snap(25.0), 33);
        assert_eq!(Snap::Fps60.snap(1000.0), 1000);
        assert_eq!(Snap::Off.snap(25.4), 25);
    }

    /// A track saves compactly: the default ease and the main's scope are left
    /// out, and it reads back the same.
    #[test]
    fn a_track_round_trips_through_json() {
        let t = track(Property::Rotation, &[(0, 0.0), (800, 720.0)]);
        let json = serde_json::to_string(&t).unwrap();
        assert!(
            !json.contains("ease") && !json.contains("by_parent"),
            "{json}"
        );
        let back: Keyed<Track> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
    }
}
