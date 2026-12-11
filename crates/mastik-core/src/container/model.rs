//! The container model: flex and grid properties under CSS's names, a grid's
//! tracks and named areas, `Display`, an item's `LayoutItem`, and the aspect
//! ratio — the values the document stores, with their validity rules.

use super::*;

// ---------------------------------------------------------------------------
// Flexbox (build step 3, §15 D867)
// ---------------------------------------------------------------------------

/// CSS `flex-direction`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlexDirection {
    #[default]
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

impl FlexDirection {
    pub const ALL: [FlexDirection; 4] = [
        FlexDirection::Row,
        FlexDirection::Column,
        FlexDirection::RowReverse,
        FlexDirection::ColumnReverse,
    ];

    /// Whether the main axis is horizontal.
    pub fn is_row(self) -> bool {
        matches!(self, FlexDirection::Row | FlexDirection::RowReverse)
    }

    /// The word a string variable holds for it — *Row*, *Column reverse*.
    pub fn word(self) -> &'static str {
        match self {
            FlexDirection::Row => "Row",
            FlexDirection::RowReverse => "Row reverse",
            FlexDirection::Column => "Column",
            FlexDirection::ColumnReverse => "Column reverse",
        }
    }

    /// CSS's keyword.
    pub fn css(self) -> &'static str {
        match self {
            FlexDirection::Row => "row",
            FlexDirection::RowReverse => "row-reverse",
            FlexDirection::Column => "column",
            FlexDirection::ColumnReverse => "column-reverse",
        }
    }

    /// The direction a string names: its word or its CSS keyword, any case.
    pub fn from_word(s: &str) -> Option<FlexDirection> {
        let s = s.trim();
        Self::ALL
            .into_iter()
            .find(|d| d.word().eq_ignore_ascii_case(s) || d.css().eq_ignore_ascii_case(s))
    }
}

/// CSS `flex-wrap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

impl FlexWrap {
    pub const ALL: [FlexWrap; 3] = [FlexWrap::NoWrap, FlexWrap::Wrap, FlexWrap::WrapReverse];

    /// The word a string variable holds for it — *No wrap*, *Wrap*.
    pub fn word(self) -> &'static str {
        match self {
            FlexWrap::NoWrap => "No wrap",
            FlexWrap::Wrap => "Wrap",
            FlexWrap::WrapReverse => "Wrap reverse",
        }
    }

    /// CSS's keyword.
    pub fn css(self) -> &'static str {
        match self {
            FlexWrap::NoWrap => "nowrap",
            FlexWrap::Wrap => "wrap",
            FlexWrap::WrapReverse => "wrap-reverse",
        }
    }

    /// The wrap a string names: its word or its CSS keyword, any case.
    pub fn from_word(s: &str) -> Option<FlexWrap> {
        let s = s.trim();
        Self::ALL
            .into_iter()
            .find(|w| w.word().eq_ignore_ascii_case(s) || w.css().eq_ignore_ascii_case(s))
    }
}

/// CSS `justify-content` — the subset a flex container reads.
///
/// **`Start` and `End` are CSS's `flex-start` and `flex-end`**, here and in
/// [`AlignItems`] and [`AlignContent`] (§15 D909): the flow's own start, which
/// `row-reverse` puts on the right and `wrap-reverse` at the bottom of a row. The
/// cards name them so (§15 D884) and draw them so (`Orient`). They were mapped to
/// taffy's `START`/`END` — CSS's physical `start`/`end`, which ignore both
/// reversals — so under either the canvas drew the opposite of the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum JustifyContent {
    #[default]
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// CSS `align-items` / `align-self`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlignItems {
    #[default]
    Stretch,
    Start,
    End,
    Center,
    Baseline,
}

/// CSS `align-content` — how the lines of a wrapping container share its cross
/// axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlignContent {
    #[default]
    Stretch,
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// A flex container's properties — CSS's, under CSS's names (§15 D867).
///
/// **Padding and gap are world units**, not length-percentages: CSS resolves a
/// percentage padding against the container's *width* on both axes, which is a
/// rule nobody reaches for on purpose, and a percentage gap needs a definite
/// container size to mean anything. Both can grow a unit later without changing
/// what an existing file means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flex {
    #[serde(default, skip_serializing_if = "is_default")]
    pub direction: FlexDirection,
    #[serde(default, skip_serializing_if = "is_default")]
    pub wrap: FlexWrap,
    #[serde(default, skip_serializing_if = "is_default")]
    pub justify_content: JustifyContent,
    #[serde(default, skip_serializing_if = "is_default")]
    pub align_items: AlignItems,
    #[serde(default, skip_serializing_if = "is_default")]
    pub align_content: AlignContent,
    /// The **vertical** gap (CSS `row-gap`): between a wrapped row's lines, and
    /// between a column's items. These comments read *"between lines"* and
    /// *"between items on a line"* until §15 D1078, true of a row only — the
    /// engine hands Taffy `column_gap` as the width and `row_gap` as the height
    /// whatever the direction.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub row_gap: f64,
    /// The **horizontal** gap (CSS `column-gap`): between a row's items, and
    /// between a wrapped column's lines.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub column_gap: f64,
    /// Top, right, bottom, left — CSS's order.
    #[serde(default, skip_serializing_if = "is_zero4")]
    pub padding: [f64; 4],
    /// The string variable `direction` is bound to, read where it is drawn
    /// (`Document::spacing_drawn_in`); `direction` is then a placeholder. Held
    /// here, as an effect holds its bound numbers, so whatever writes the
    /// layout carries the binding with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction_var: Option<crate::variable::VarId>,
    /// The string variable `wrap` is bound to, as `direction_var`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap_var: Option<crate::variable::VarId>,
}

impl Flex {
    /// The direction's and the wrap's bindings, in that order.
    pub fn flow_vars(&self) -> [Option<crate::variable::VarId>; 2] {
        [self.direction_var, self.wrap_var]
    }

    fn is_finite(&self) -> bool {
        self.row_gap.is_finite()
            && self.column_gap.is_finite()
            && self.padding.iter().all(|p| p.is_finite())
    }

    fn clamp_lengths(&mut self) {
        clamp_spacing(&mut self.row_gap, &mut self.column_gap, &mut self.padding);
    }
}

/// A container's gaps and padding held to ±`limits::GEOMETRY_LIMIT`.
fn clamp_spacing(row_gap: &mut f64, column_gap: &mut f64, padding: &mut [f64; 4]) {
    for v in [row_gap, column_gap].into_iter().chain(padding.iter_mut()) {
        *v = clamp_coord(*v);
    }
}

// ---------------------------------------------------------------------------
// Grid (build step 4, §15 D913, D914)
// ---------------------------------------------------------------------------

/// CSS `grid-auto-flow` — which axis auto-placement fills first. `dense` is not
/// offered (§5.3c's property set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridAutoFlow {
    #[default]
    Row,
    Column,
}

/// One CSS `<track-breadth>`, or `auto`: what a single track, or either end of a
/// `minmax()`, sizes by.
///
/// **`Fr` is a max only**: CSS refuses `minmax(1fr, …)`, and so does
/// [`Grid::is_valid`]. Percent is stored as typed, [`LengthPct`]'s reason.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TrackBreadth {
    Px(f64),
    Percent(f64),
    Fr(f64),
    Auto,
    MinContent,
    MaxContent,
}

impl TrackBreadth {
    fn is_finite(self) -> bool {
        match self {
            TrackBreadth::Px(v) | TrackBreadth::Percent(v) | TrackBreadth::Fr(v) => v.is_finite(),
            TrackBreadth::Auto | TrackBreadth::MinContent | TrackBreadth::MaxContent => true,
        }
    }

    /// A length or percentage held to ±`limits::GEOMETRY_LIMIT`. An `fr` is a
    /// share of what is left, not a length, so it keeps any finite value.
    fn clamped(self) -> Self {
        match self {
            TrackBreadth::Px(v) => TrackBreadth::Px(clamp_coord(v)),
            TrackBreadth::Percent(v) => TrackBreadth::Percent(clamp_coord(v)),
            other => other,
        }
    }

    /// CSS's own refusal: no length, percentage or `fr` below zero.
    fn is_valid(self) -> bool {
        match self {
            TrackBreadth::Px(v) | TrackBreadth::Percent(v) | TrackBreadth::Fr(v) => v >= 0.0,
            TrackBreadth::Auto | TrackBreadth::MinContent | TrackBreadth::MaxContent => true,
        }
    }
}

/// One track's size: a breadth, or `minmax(min, max)`.
///
/// **Untagged in the file**, so a track list reads close to its CSS:
/// `{"Px":200.0}`, `"Auto"`, `{"min":{"Px":100.0},"max":{"Fr":2.0}}`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TrackSize {
    Breadth(TrackBreadth),
    MinMax {
        min: TrackBreadth,
        max: TrackBreadth,
    },
}

impl TrackSize {
    fn is_finite(self) -> bool {
        match self {
            TrackSize::Breadth(b) => b.is_finite(),
            TrackSize::MinMax { min, max } => min.is_finite() && max.is_finite(),
        }
    }

    fn clamped(self) -> Self {
        match self {
            TrackSize::Breadth(b) => TrackSize::Breadth(b.clamped()),
            TrackSize::MinMax { min, max } => TrackSize::MinMax {
                min: min.clamped(),
                max: max.clamped(),
            },
        }
    }

    fn is_valid(self) -> bool {
        match self {
            TrackSize::Breadth(b) => b.is_valid(),
            TrackSize::MinMax { min, max } => {
                min.is_valid() && max.is_valid() && !matches!(min, TrackBreadth::Fr(_))
            }
        }
    }

    /// Whether this size has a **fixed part**: a length or percentage as its
    /// breadth or at either end of its `minmax()`. CSS takes an automatic repeat
    /// only in a list where every size has one.
    pub fn is_fixed(self) -> bool {
        let fixed = |b: TrackBreadth| matches!(b, TrackBreadth::Px(_) | TrackBreadth::Percent(_));
        match self {
            TrackSize::Breadth(b) => fixed(b),
            TrackSize::MinMax { min, max } => fixed(min) || fixed(max),
        }
    }
}

/// How many times a `repeat()` repeats: a number, or as many as the container's
/// size fits — CSS's `auto-fill` and `auto-fit`.
///
/// **Untagged in the file**, so a count is the bare number it always was and an
/// older file reads unchanged: `3`, `"auto-fill"`, `"auto-fit"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RepeatCount {
    Count(u16),
    Auto(AutoRepeat),
}

/// The two automatic repeats. `Fit` closes the repeated tracks no item sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoRepeat {
    #[serde(rename = "auto-fill")]
    Fill,
    #[serde(rename = "auto-fit")]
    Fit,
}

impl AutoRepeat {
    /// The keyword as CSS writes it.
    pub fn css(self) -> &'static str {
        match self {
            AutoRepeat::Fill => "auto-fill",
            AutoRepeat::Fit => "auto-fit",
        }
    }
}

/// One entry of `grid-template-columns` or `-rows`: a track, or `repeat(n, …)`.
///
/// **A repeat holds sizes, not entries**, so it cannot nest — CSS's own grammar,
/// made unrepresentable rather than refused. Untagged in the file, [`TrackSize`]'s
/// reason: `{"repeat":3,"tracks":["Auto"]}`, `{"repeat":"auto-fill",…}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Track {
    Size(TrackSize),
    Repeat {
        repeat: RepeatCount,
        tracks: Vec<TrackSize>,
    },
}

impl Track {
    fn is_finite(&self) -> bool {
        match self {
            Track::Size(s) => s.is_finite(),
            Track::Repeat { tracks, .. } => tracks.iter().all(|s| s.is_finite()),
        }
    }

    fn clamp_lengths(&mut self) {
        match self {
            Track::Size(s) => *s = s.clamped(),
            Track::Repeat { tracks, .. } => tracks.iter_mut().for_each(|s| *s = s.clamped()),
        }
    }

    /// A repeat must repeat something at least once — `repeat(0, …)` and
    /// `repeat(2, )` are both refused by CSS.
    fn is_valid(&self) -> bool {
        match self {
            Track::Size(s) => s.is_valid(),
            Track::Repeat { repeat, tracks } => {
                *repeat != RepeatCount::Count(0)
                    && !tracks.is_empty()
                    && tracks.iter().all(|s| s.is_valid())
            }
        }
    }

    /// The automatic repeat this entry is, if it is one.
    pub fn auto_repeat(&self) -> Option<AutoRepeat> {
        match self {
            Track::Repeat {
                repeat: RepeatCount::Auto(a),
                ..
            } => Some(*a),
            _ => None,
        }
    }

    /// Every size this entry lays, each once.
    fn sizes(&self) -> &[TrackSize] {
        match self {
            Track::Size(s) => std::slice::from_ref(s),
            Track::Repeat { tracks, .. } => tracks,
        }
    }
}

/// Why CSS would refuse `tracks` for its automatic repeat, in the words the
/// Container card shows; `None` where it holds none or holds one CSS takes.
///
/// CSS takes **one** automatic repeat per axis, and only in a list where every
/// size, the repeat's own included, has a fixed part ([`TrackSize::is_fixed`]):
/// the repeat count is worked out from those parts. taffy drops a template that
/// breaks either rule whole, as a browser drops the declaration.
pub fn auto_repeat_refusal(tracks: &[Track]) -> Option<String> {
    let mut autos = tracks.iter().filter_map(Track::auto_repeat);
    let first = autos.next()?;
    if autos.next().is_some() {
        return Some("One repeat per axis can be automatic".into());
    }
    // Numbered by entry, as the card lists them (a repeat is one entry).
    let (n, s) = tracks
        .iter()
        .enumerate()
        .find_map(|(i, t)| t.sizes().iter().find(|s| !s.is_fixed()).map(|s| (i, s)))?;
    Some(format!(
        "{} needs every track to have a fixed size — track {}, {}, has none. Make it px, %, \
         or a minmax with a px end",
        first.css(),
        n + 1,
        track_size_css(*s),
    ))
}

/// Every entry of `tracks` one CSS accepts, as a list: each entry valid, its
/// automatic repeat allowed ([`auto_repeat_refusal`]), and no more than
/// [`MAX_TEMPLATE_TRACKS`] explicit tracks.
fn template_is_valid(tracks: &[Track]) -> bool {
    tracks.iter().all(Track::is_valid)
        && auto_repeat_refusal(tracks).is_none()
        && track_count(tracks) <= MAX_TEMPLATE_TRACKS
}

/// Whether `tracks` holds an automatic repeat, so its track count depends on
/// the container's size.
pub fn repeats_to_fit(tracks: &[Track]) -> bool {
    tracks.iter().any(|t| t.auto_repeat().is_some())
}

/// A grid container's properties — CSS's, under CSS's names (§15 D867, D914).
///
/// **Content alignment is [`AlignContent`] on both axes**, `justify-content`
/// included, because a grid container's `normal` content distribution behaves as
/// `stretch` on both axes (CSS Box Alignment; taffy's own default, too): an `auto`
/// track grows into the free space unless told otherwise, and
/// [`JustifyContent`] — flex's set — has no `stretch` to say that with. `Start`
/// and `End` are the grid's own start and end; a grid has no reversal for
/// `flex-start` to follow, so the two readings are one here (§15 D909's question
/// does not arise).
///
/// Padding and gap are world units, [`Flex`]'s reason. An empty track list is
/// CSS's `none`: every track is implicit and `auto`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    /// `grid-template-columns`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Track>,
    /// `grid-template-rows`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Track>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub auto_flow: GridAutoFlow,
    #[serde(default, skip_serializing_if = "is_default")]
    pub justify_content: AlignContent,
    /// `justify-items` — each item across its area, horizontally (§15 D914): in
    /// a grid `align-items` is the vertical axis alone, so without it the only
    /// way to stop every item stretching sideways is `justify-self` on each one.
    ///
    /// **`None` is CSS's `normal`**, and it is not `stretch` (§15 D915, CSS
    /// parity): a replaced item — a shape (§15 D872) —
    /// sits at the start of its area at its own size, and a box (text, a laid
    /// group) stretches across it. `Some(Stretch)` stretches both. Flex keeps a
    /// plain [`AlignItems`], its `normal` being `stretch` for everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify_items: Option<AlignItems>,
    /// `align-items` — vertically; `None` is `normal`, [`Self::justify_items`]'
    /// reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_items: Option<AlignItems>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub align_content: AlignContent,
    /// The gap between rows (CSS `row-gap`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub row_gap: f64,
    /// The gap between columns (CSS `column-gap`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub column_gap: f64,
    /// Top, right, bottom, left — CSS's order.
    #[serde(default, skip_serializing_if = "is_zero4")]
    pub padding: [f64; 4],
    /// `grid-template-areas`, as named rectangles of cells rather than CSS's
    /// strings, so an area is a rectangle by construction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<GridArea>,
}

impl Grid {
    fn is_finite(&self) -> bool {
        self.row_gap.is_finite()
            && self.column_gap.is_finite()
            && self.padding.iter().all(|p| p.is_finite())
            && self.columns.iter().chain(&self.rows).all(Track::is_finite)
    }

    fn clamp_lengths(&mut self) {
        clamp_spacing(&mut self.row_gap, &mut self.column_gap, &mut self.padding);
        self.columns
            .iter_mut()
            .chain(&mut self.rows)
            .for_each(Track::clamp_lengths);
    }

    /// Every track one CSS accepts. The operation that writes a grid refuses
    /// anything else (`OpError::BadLayout`); a file that carries one anyway opens,
    /// and is laid as [`style_of`] reads it — read around at layout, **kept as
    /// stored** and saved back as written. §15 D492's asymmetry (refused at the
    /// operation, not at the door) without its repair: D492's loader drops a bad
    /// export spec, and nothing here is rewritten at load.
    ///
    /// **And no more than [`MAX_TEMPLATE_TRACKS`] explicit tracks on an axis**
    /// (§15 D919), and areas CSS would draw ([`areas_are_valid`]).
    pub fn is_valid(&self) -> bool {
        template_is_valid(&self.columns)
            && template_is_valid(&self.rows)
            && areas_are_valid(&self.areas)
    }

    /// The area called `name`, if this grid has one.
    pub fn area(&self, name: AreaName) -> Option<&GridArea> {
        self.areas.iter().find(|a| a.name == name)
    }
}

/// The name of a grid area — a CSS `<custom-ident>`, **interned** so that
/// [`LayoutItem`], which names the area it sits in, stays `Copy`.
///
/// Each distinct name is kept for the life of the process: names are few and
/// short, and a document's are bounded by its size.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AreaName(&'static str);

impl AreaName {
    /// The interned name for `name`, as typed.
    pub fn new(name: &str) -> Self {
        use std::collections::BTreeSet;
        use std::sync::{LazyLock, Mutex};
        static NAMES: LazyLock<Mutex<BTreeSet<&'static str>>> = LazyLock::new(Default::default);
        let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = names.get(name) {
            return AreaName(n);
        }
        let n: &'static str = Box::leak(name.to_owned().into_boxed_str());
        names.insert(n);
        AreaName(n)
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }

    /// Whether CSS reads this as an area name: letters, digits, `-` and `_`, not
    /// starting with a digit (or `-` and a digit), and not one of the keywords a
    /// grid placement already spells or a CSS-wide keyword.
    pub fn is_valid(self) -> bool {
        let s = self.0;
        let mut chars = s.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        let second = chars.next();
        let starts = first.is_alphabetic()
            || first == '_'
            || (first == '-' && second.is_some_and(|c| !c.is_ascii_digit()));
        starts
            && s.chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            && ![
                "auto",
                "span",
                "none",
                "inherit",
                "initial",
                "unset",
                "revert",
                "revert-layer",
                "default",
            ]
            .iter()
            .any(|k| s.eq_ignore_ascii_case(k))
    }
}

impl std::fmt::Debug for AreaName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.0, f)
    }
}

impl std::fmt::Display for AreaName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl Serialize for AreaName {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for AreaName {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
        Ok(AreaName::new(&s))
    }
}

/// One named area of a grid: its column and row lines, start and end, as CSS
/// numbers them from 1. `{"name":"head","columns":[1,4],"rows":[1,2]}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridArea {
    pub name: AreaName,
    pub columns: [u16; 2],
    pub rows: [u16; 2],
}

impl GridArea {
    /// A name CSS reads, and at least one cell inside [`MAX_TEMPLATE_TRACKS`].
    pub fn is_valid(&self) -> bool {
        let span = |[a, b]: [u16; 2]| a >= 1 && a < b && usize::from(b) <= MAX_TEMPLATE_TRACKS + 1;
        self.name.is_valid() && span(self.columns) && span(self.rows)
    }

    /// Whether this area shares a cell with `other`.
    pub fn overlaps(&self, other: &GridArea) -> bool {
        let meet = |[a, b]: [u16; 2], [c, d]: [u16; 2]| a < d && c < b;
        meet(self.columns, other.columns) && meet(self.rows, other.rows)
    }

    /// Whether the cell at 1-based track `column`, `row` is in this area.
    pub fn holds(&self, column: u16, row: u16) -> bool {
        (self.columns[0]..self.columns[1]).contains(&column)
            && (self.rows[0]..self.rows[1]).contains(&row)
    }

    /// This area's lines as an item's `grid-column` and `grid-row`.
    pub fn lines(&self) -> (GridLines, GridLines) {
        let l = |[a, b]: [u16; 2]| GridLines {
            start: GridPlacement::Line(a.min(i16::MAX as u16) as i16),
            end: GridPlacement::Line(b.min(i16::MAX as u16) as i16),
        };
        (l(self.columns), l(self.rows))
    }
}

/// Every area valid, no two sharing a name or a cell — CSS's own rules, since a
/// `grid-template-areas` string can say neither.
pub fn areas_are_valid(areas: &[GridArea]) -> bool {
    areas_are_valid_over(areas, None)
}

/// [`areas_are_valid`], **tolerating what `was` already held**: an area carried
/// forward unchanged is not the edit's to answer for, nor a clash between two
/// such — [`Display::is_valid_over`]'s rule, so one bad area a file carries does
/// not refuse every later rename, new area or track removal on its grid.
fn areas_are_valid_over(areas: &[GridArea], was: Option<&[GridArea]>) -> bool {
    let held = |a: &GridArea| was.is_some_and(|w| w.contains(a));
    areas.iter().all(|a| held(a) || a.is_valid())
        && areas.iter().enumerate().all(|(i, a)| {
            areas[i + 1..]
                .iter()
                .all(|b| (held(a) && held(b)) || (a.name != b.name && !a.overlaps(b)))
        })
}

/// `areas` after removing tracks `from..to` (0-based) on one axis, `rows` naming
/// which: every area crossing them shrinks, those after move back, and one left
/// with no cells is gone.
pub fn areas_without_tracks(
    areas: &[GridArea],
    rows: bool,
    from: usize,
    to: usize,
) -> Vec<GridArea> {
    let gone = to.saturating_sub(from);
    // A 1-based line past the removed tracks moves back by them; one inside them
    // lands on the line they started at.
    let line = |l: u16| -> u16 {
        let l = usize::from(l);
        let out = if l <= from + 1 {
            l
        } else if l <= to + 1 {
            from + 1
        } else {
            l - gone
        };
        out as u16
    };
    areas
        .iter()
        .filter_map(|a| {
            let mut a = *a;
            let span = if rows { &mut a.rows } else { &mut a.columns };
            *span = [line(span[0]), line(span[1])];
            (span[0] < span[1]).then_some(a)
        })
        .collect()
}

/// The lines an item naming an area is placed by in `grid`: the area's, or
/// `auto` on both axes for a name the grid does not have — CSS's `grid-area`
/// sets all four lines, so the item's own are not read either way.
pub fn area_lines(name: AreaName, grid: &Grid) -> (GridLines, GridLines) {
    grid.area(name).map_or(
        (GridLines::default(), GridLines::default()),
        GridArea::lines,
    )
}

/// The most explicit tracks a template makes on one axis (§15 D919). CSS lets a
/// user agent clamp an overly large grid (*"Clamping Overly Large Grids"*), and
/// browsers do; a thousand is far past any layout drawn by hand and far short of
/// what a `repeat(65535, …)` — the most a `u16` count asks for — times a few
/// entries would make taffy allocate. The operation refuses a template over it;
/// a file's is laid to it ([`template`]).
///
/// **Not `layout::MAX_TRACKS`**, the most bands one of §5.3b's layout grids
/// draws (§15 D488). This was called `MAX_TRACKS` too until §15 D924 — two
/// unrelated caps, one name, in the one project where "grid" already means two
/// things.
pub const MAX_TEMPLATE_TRACKS: usize = 1000;

/// How many explicit tracks `tracks` makes, saturating — a repeat counts its
/// tracks `repeat` times, and an automatic repeat once, the fewest it lays. The
/// Container card's *N tracks*.
pub fn track_count(tracks: &[Track]) -> usize {
    tracks
        .iter()
        .map(|t| match t {
            Track::Size(_) => 1,
            Track::Repeat {
                repeat: RepeatCount::Count(n),
                tracks,
            } => usize::from(*n).saturating_mul(tracks.len()),
            Track::Repeat { tracks, .. } => tracks.len(),
        })
        .fold(0usize, usize::saturating_add)
}

/// One end of an item's `grid-column` or `grid-row`: `auto`, a line number, or
/// `span n`. Line numbers count from 1, and from −1 at the far end, as CSS's do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridPlacement {
    #[default]
    Auto,
    Line(i16),
    Span(u16),
}

impl GridPlacement {
    /// CSS refuses line 0 and `span 0`.
    fn is_valid(self) -> bool {
        match self {
            GridPlacement::Auto => true,
            GridPlacement::Line(n) => n != 0,
            GridPlacement::Span(n) => n != 0,
        }
    }
}

/// An item's `grid-column` or `grid-row`: its start and end, CSS's `start / end`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridLines {
    #[serde(default, skip_serializing_if = "is_default")]
    pub start: GridPlacement,
    #[serde(default, skip_serializing_if = "is_default")]
    pub end: GridPlacement,
}

impl GridLines {
    fn is_valid(self) -> bool {
        self.start.is_valid() && self.end.is_valid()
    }
}

/// How a container lays out its children — CSS `display`. **`None` on the node
/// is not CSS's `display: none`** (which hides): it is a container with no layout
/// of its own, whose children are placed by their transforms and insets, which is
/// what every frame was before this and what a group has always been.
///
/// **Not `Copy` since grid** (§15 D914): a track list is a `Vec`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Display {
    Flex(Flex),
    Grid(Grid),
}

impl Display {
    pub fn is_finite(&self) -> bool {
        match self {
            Display::Flex(f) => f.is_finite(),
            Display::Grid(g) => g.is_finite(),
        }
    }

    /// Gaps, padding and track lengths held to ±`limits::GEOMETRY_LIMIT`, as
    /// stored geometry is; `fr` shares keep their value.
    pub fn clamp_lengths(&mut self) {
        match self {
            Display::Flex(f) => f.clamp_lengths(),
            Display::Grid(g) => g.clamp_lengths(),
        }
    }

    /// Every value one CSS accepts — [`Grid::is_valid`]'s tracks, and padding and
    /// gaps that are not negative.
    ///
    /// ⚠️ **The negatives arrived with §15 D937.** This said *"a flex container has
    /// no value CSS refuses that is not also non-finite"*, and CSS refuses a
    /// negative `padding` or `gap` outright: a file or a writer outside the cards
    /// (which clamp at zero) laid a row's first item outside its frame and the
    /// next over it. A file that carries one is laid as zero ([`style_of`]).
    pub fn is_valid(&self) -> bool {
        self.is_valid_over(None)
    }

    /// [`Self::is_valid`], **tolerating a refused part `was` already holds** —
    /// what an operation asks of a value replacing `was` (§15 D937). An edit to
    /// one property of a grid whose template a file carries refused writes the
    /// whole layout back, template and all, and was refused whole: changing the
    /// gap of such a grid was impossible. A part the edit carries forward
    /// unchanged is not the edit's to answer for; a part it changes is.
    pub fn is_valid_over(&self, was: Option<&Display>) -> bool {
        let padding = self.padding();
        let (column_gap, row_gap) = self.gaps();
        let held = was.map(|w| (w.padding(), w.gaps()));
        // Each side on its own, as the gaps are: a side carried forward from a
        // file is not this edit's to answer for.
        let padding_ok =
            (0..4).all(|i| held.is_some_and(|(p, _)| p[i] == padding[i]) || padding[i] >= 0.0);
        let gaps_ok = (held.is_some_and(|(_, (c, _))| c == column_gap) || column_gap >= 0.0)
            && (held.is_some_and(|(_, (_, r))| r == row_gap) || row_gap >= 0.0);
        let tracks_ok = match self {
            Display::Flex(_) => true,
            Display::Grid(g) => {
                let old = match was {
                    Some(Display::Grid(w)) => Some(w),
                    _ => None,
                };
                let axis = |now: &[Track], then: Option<&[Track]>| {
                    then.is_some_and(|t| t == now) || template_is_valid(now)
                };
                axis(&g.columns, old.map(|w| w.columns.as_slice()))
                    && axis(&g.rows, old.map(|w| w.rows.as_slice()))
                    && areas_are_valid_over(&g.areas, old.map(|w| w.areas.as_slice()))
            }
        };
        padding_ok && gaps_ok && tracks_ok
    }

    /// Top, right, bottom, left — either layout's.
    pub fn padding(&self) -> [f64; 4] {
        match self {
            Display::Flex(f) => f.padding,
            Display::Grid(g) => g.padding,
        }
    }

    /// Either layout's padding, to write.
    pub fn padding_mut(&mut self) -> &mut [f64; 4] {
        match self {
            Display::Flex(f) => &mut f.padding,
            Display::Grid(g) => &mut g.padding,
        }
    }

    /// Either layout's `column-gap` and `row-gap`, to write — the two properties
    /// flex and grid share by name (the Container card's gap row serves both).
    pub fn gaps_mut(&mut self) -> (&mut f64, &mut f64) {
        match self {
            Display::Flex(f) => (&mut f.column_gap, &mut f.row_gap),
            Display::Grid(g) => (&mut g.column_gap, &mut g.row_gap),
        }
    }

    /// `(column-gap, row-gap)`.
    pub fn gaps(&self) -> (f64, f64) {
        match self {
            Display::Flex(f) => (f.column_gap, f.row_gap),
            Display::Grid(g) => (g.column_gap, g.row_gap),
        }
    }

    /// The six numbers a variable can bind (§15 D1058), in a `SpacingVars`'
    /// order: column gap, row gap, then padding top, right, bottom, left.
    pub fn spacing(&self) -> [f64; 6] {
        let (c, r) = self.gaps();
        let [t, rt, b, l] = self.padding();
        [c, r, t, rt, b, l]
    }

    /// Write [`Self::spacing`]'s six numbers back, in its order.
    pub fn set_spacing(&mut self, s: [f64; 6]) {
        let (c, r) = self.gaps_mut();
        (*c, *r) = (s[0], s[1]);
        *self.padding_mut() = [s[2], s[3], s[4], s[5]];
    }
}

/// A CSS size: `auto`, a length, a percentage of the container, or `fit-content`
/// (hug the content — a container's shrink-wrap).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Dimension {
    #[default]
    Auto,
    Px(f64),
    Percent(f64),
    FitContent,
}

impl Dimension {
    fn is_finite(self) -> bool {
        match self {
            Dimension::Px(v) | Dimension::Percent(v) => v.is_finite(),
            Dimension::Auto | Dimension::FitContent => true,
        }
    }

    fn clamped(self) -> Self {
        match self {
            Dimension::Px(v) => Dimension::Px(clamp_coord(v)),
            Dimension::Percent(v) => Dimension::Percent(clamp_coord(v)),
            other => other,
        }
    }

    /// Not a negative length or percentage — CSS refuses both for every size
    /// property and for `flex-basis` (§15 D937).
    fn is_valid(self) -> bool {
        match self {
            Dimension::Px(v) | Dimension::Percent(v) => v >= 0.0,
            Dimension::Auto | Dimension::FitContent => true,
        }
    }

    /// This dimension as the engine reads it: a negative one, which only a file
    /// can carry, as zero (§15 D937).
    pub(super) fn read(self) -> Self {
        match self {
            Dimension::Px(v) => Dimension::Px(v.max(0.0)),
            Dimension::Percent(v) => Dimension::Percent(v.max(0.0)),
            d => d,
        }
    }
}

/// The side an [`AspectRatio`] sizes from the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RatioSide {
    Width,
    Height,
}

/// CSS `aspect-ratio` on one side: `ratio` is width over height, and `side` is
/// the side it derives — that side's size is `auto` and the ratio sets it from
/// the other. `{"ratio":1.7777777777777777,"side":"Height"}`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AspectRatio {
    pub ratio: f64,
    pub side: RatioSide,
}

impl AspectRatio {
    /// A ratio CSS accepts: finite and above zero.
    pub fn is_valid(self) -> bool {
        self.ratio.is_finite() && self.ratio > 0.0
    }

    /// The ratio as layout reads it, in `f32`: held to 1e-6..1e6, as a ratio
    /// past that turns an ordinary side into an infinite or a zero one, and a
    /// layer laid infinite has no bounds to hit or frame.
    pub fn laid(self) -> f32 {
        self.ratio.clamp(1e-6, 1e6) as f32
    }

    /// `size` with its derived side following the other.
    pub fn applied(self, size: Size) -> Size {
        match self.side {
            RatioSide::Height => Size::new(size.width, size.width / self.ratio),
            RatioSide::Width => Size::new(size.height * self.ratio, size.height),
        }
    }

    /// `aspect-ratio` as CSS writes it — `16 / 9`, or `1.85` where no small
    /// fraction is the ratio.
    pub fn css(self) -> String {
        match small_fraction(self.ratio) {
            Some((w, h)) => format!("{w} / {h}"),
            None => css_number(self.ratio),
        }
    }
}

/// `ratio` as the cards show it — `16 : 9`, or `1.85` where no small fraction
/// is the ratio.
pub fn ratio_words(ratio: f64) -> String {
    match small_fraction(ratio) {
        Some((w, h)) => format!("{w} : {h}"),
        None => css_number((ratio * 100.0).round() / 100.0),
    }
}

/// A ratio typed as `16:9`, `16/9`, `16 / 9` or `1.78`; `None` for anything
/// else, a zero or a negative.
pub fn parse_ratio(text: &str) -> Option<f64> {
    let t = text.trim();
    let r = match t.split_once([':', '/']) {
        Some((w, h)) => w.trim().parse::<f64>().ok()? / h.trim().parse::<f64>().ok()?,
        None => t.parse::<f64>().ok()?,
    };
    (r.is_finite() && r > 0.0).then_some(r)
}

/// `r` as the smallest whole `w / h` with `h` up to 32 that names it to within
/// a ten-thousandth — how a typed `16:9` comes back out of the stored quotient,
/// tight enough that π is not `22 : 7`.
fn small_fraction(r: f64) -> Option<(u32, u32)> {
    (1..=32u32).find_map(|h| {
        let w = (r * f64::from(h)).round();
        ((1.0..=10_000.0).contains(&w) && (w / f64::from(h) - r).abs() <= r * 1e-4)
            .then_some((w as u32, h))
    })
}

/// Whether a layer of `kind` can hold an aspect ratio: one whose size is a
/// stored field the ratio can keep — not text, whose size is its content's.
pub fn holds_ratio(kind: &NodeKind) -> bool {
    !matches!(kind, NodeKind::Text { .. }) && crate::edit::resizable_size(kind).is_some()
}

/// A layer's properties **as an item of a layout** — CSS's size properties,
/// `flex-*`, `grid-column`/`grid-row` and the self-alignments (§15 D867, D914).
///
/// **One record for both layouts, as CSS keeps them on the element**: which fields
/// are read depends on the parent's `display` — `grow`, `shrink` and `basis` under
/// flex, `grid_column`, `grid_row` and `justify_self` under grid, the sizes and
/// `align_self` under both — so a layer whose container turns from flex to grid
/// keeps its grid placement, and back. It was `FlexItem` until grid (§15 D914).
///
/// **A shape's or a frame's own stored size is its CSS width and height** — the
/// replaced-element reading §15 D872 decided — so `width`/`height` stay `Auto`
/// for them and resizing one goes on writing its geometry. The two fields exist
/// for what has no size of its own: a group with `display`, whose box is `Auto`
/// (hug) until a size is typed, and a frame asked to hug with `FitContent`.
///
/// **`flex-shrink` defaults to 1, CSS's default**, and does not squeeze a shape
/// below its own size, because a replaced element's automatic minimum is its
/// intrinsic size — the §15 D872 spike's 40-stays-40.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutItem {
    #[serde(default, skip_serializing_if = "is_default")]
    pub width: Dimension,
    #[serde(default, skip_serializing_if = "is_default")]
    pub height: Dimension,
    #[serde(default, skip_serializing_if = "is_default")]
    pub min_width: Dimension,
    #[serde(default, skip_serializing_if = "is_default")]
    pub min_height: Dimension,
    #[serde(default, skip_serializing_if = "is_default")]
    pub max_width: Dimension,
    #[serde(default, skip_serializing_if = "is_default")]
    pub max_height: Dimension,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub grow: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub shrink: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub basis: Dimension,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_self: Option<AlignItems>,
    /// `justify-self`, read under grid; `None` is `auto` — the container's
    /// `justify-items` ([`Grid::justify_items`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify_self: Option<AlignItems>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub grid_column: GridLines,
    #[serde(default, skip_serializing_if = "is_default")]
    pub grid_row: GridLines,
    /// `grid-area`, read under grid: the parent's area this item fills, which
    /// places it in place of [`Self::grid_column`] and [`Self::grid_row`]
    /// ([`area_lines`]). Those two are kept, for *None* to give back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_area: Option<AreaName>,
    /// `aspect-ratio`, read under any layout and outside one: the side it
    /// derives is laid `auto`, and `build::keep_ratios` keeps the stored size
    /// to it on every edit, which is what a layer no layout sizes is drawn by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<AspectRatio>,
    /// The number variables the four limits are bound to, in
    /// `variable::LimitVars`' order — beside the values as an effect's bindings
    /// are, so every door that writes the item from the stored one carries them.
    /// A bound limit's literal is `Px(0)` and is never laid out: every layout
    /// view reads the item through `Document::resolved_item`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub limit_vars: crate::variable::LimitVars,
}

impl Default for LayoutItem {
    fn default() -> Self {
        LayoutItem {
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            min_height: Dimension::Auto,
            max_width: Dimension::Auto,
            max_height: Dimension::Auto,
            grow: 0.0,
            shrink: 1.0,
            basis: Dimension::Auto,
            align_self: None,
            justify_self: None,
            grid_column: GridLines::default(),
            grid_row: GridLines::default(),
            grid_area: None,
            aspect_ratio: None,
            limit_vars: Default::default(),
        }
    }
}

impl LayoutItem {
    /// Limit `k` of `variable::LimitVars`' order — min width, max width, min
    /// height, max height.
    pub fn limit(&self, k: usize) -> Dimension {
        [
            self.min_width,
            self.max_width,
            self.min_height,
            self.max_height,
        ][k]
    }

    /// The field limit `k` is stored in.
    pub fn limit_mut(&mut self, k: usize) -> &mut Dimension {
        match k {
            0 => &mut self.min_width,
            1 => &mut self.max_width,
            2 => &mut self.min_height,
            _ => &mut self.max_height,
        }
    }

    /// Whether a frame laid by this item takes its width from its content: a
    /// fit-content width, or, where a ratio derives the width (its own `width`
    /// is then never read), a fit-content height, which CSS and taffy both lay
    /// shrink-to-fit across. A frame's `Auto` width is its stored size, whatever
    /// its parent's layout.
    pub fn width_from_content(&self) -> bool {
        let derived = self
            .aspect_ratio
            .is_some_and(|r| r.is_valid() && r.side == RatioSide::Width);
        match derived {
            true => self.height == Dimension::FitContent,
            false => self.width == Dimension::FitContent,
        }
    }

    /// All at CSS's defaults — what the save format skips.
    pub fn is_default(&self) -> bool {
        *self == LayoutItem::default()
    }

    /// Every number finite; the operation that writes this refuses anything else.
    pub fn is_finite(&self) -> bool {
        [
            self.width,
            self.height,
            self.min_width,
            self.min_height,
            self.max_width,
            self.max_height,
            self.basis,
        ]
        .into_iter()
        .all(Dimension::is_finite)
            && self.grow.is_finite()
            && self.shrink.is_finite()
            && self.aspect_ratio.is_none_or(|r| r.ratio.is_finite())
    }

    /// Sizes, limits and basis held to ±`limits::GEOMETRY_LIMIT`, as stored
    /// geometry is. Grow, shrink and the aspect ratio are ratios and keep theirs.
    pub fn clamp_lengths(&mut self) {
        for d in [
            &mut self.width,
            &mut self.height,
            &mut self.min_width,
            &mut self.min_height,
            &mut self.max_width,
            &mut self.max_height,
            &mut self.basis,
        ] {
            *d = d.clamped();
        }
    }

    /// Every value one CSS accepts: no grid line 0 and no `span 0`, and — since
    /// §15 D937 — no negative `flex-grow`, `flex-shrink`, size, limit or basis. The
    /// operation that writes this refuses anything else; the engine reads one from
    /// a file around it ([`style_of`]: a bad line as `auto`, a negative as zero).
    pub fn is_valid(&self) -> bool {
        self.is_valid_over(&Self::default())
    }

    /// [`Self::is_valid`], tolerating a refused value `was` already holds in the
    /// same field — [`Display::is_valid_over`]'s rule, for an edit to one item
    /// property that writes the whole record back (§15 D937).
    pub fn is_valid_over(&self, was: &LayoutItem) -> bool {
        let dims = |i: &LayoutItem| {
            [
                i.width,
                i.height,
                i.min_width,
                i.min_height,
                i.max_width,
                i.max_height,
                i.basis,
            ]
        };
        dims(self)
            .into_iter()
            .zip(dims(was))
            .all(|(d, w)| d == w || d.is_valid())
            && (self.grow == was.grow || self.grow >= 0.0)
            && (self.shrink == was.shrink || self.shrink >= 0.0)
            && (self.grid_column == was.grid_column || self.grid_column.is_valid())
            && (self.grid_row == was.grid_row || self.grid_row.is_valid())
            && (self.grid_area == was.grid_area || self.grid_area.is_none_or(AreaName::is_valid))
            && (self.aspect_ratio == was.aspect_ratio
                || self.aspect_ratio.is_none_or(AspectRatio::is_valid))
    }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_zero4(v: &[f64; 4]) -> bool {
    v.iter().all(|x| *x == 0.0)
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

/// Round a length taffy computed in `f32` onto the 1/64 px grid (§15 D873, the
/// maintainer's ruling) — Chrome's own layout unit, so what comes back is
/// CSS-faithful and no float-noise digit reaches a field or a file.
pub fn quantize(v: f32) -> f64 {
    (f64::from(v) * 64.0).round() / 64.0
}
