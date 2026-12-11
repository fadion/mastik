//! Absolute insets: a child's `top`/`right`/`bottom`/`left` and auto margins, the
//! used geometry they give it in a frame, the inverse an edit writes back, and the
//! stretch a pinned plain group hands its contents.

use super::*;

/// A CSS `<length-percentage>`: world units, or a percentage of the frame.
///
/// **Percent is stored as typed** — `Percent(25.0)` is `25%` — rather than as a
/// fraction, because it is a number the user reads back in a field and CSS writes
/// it that way. Horizontal insets resolve against the frame's width and vertical
/// ones against its height, which is CSS's rule for `left`/`right` and
/// `top`/`bottom` (not its rule for padding, which is width-only).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum LengthPct {
    Px(f64),
    Percent(f64),
}

impl LengthPct {
    /// This length in world units, against a container `extent` wide.
    pub fn resolve(self, extent: f64) -> f64 {
        match self {
            LengthPct::Px(v) => v,
            LengthPct::Percent(p) => extent * p / 100.0,
        }
    }

    /// `px` world units spelled in **this length's unit** — the inverse of
    /// [`Self::resolve`], which is how moving a child keeps a percentage inset a
    /// percentage. A zero `extent` has no percentage to express, so the length is
    /// kept as it was rather than divided by nothing.
    pub fn rewritten(self, px: f64, extent: f64) -> LengthPct {
        match self {
            LengthPct::Px(_) => LengthPct::Px(px),
            LengthPct::Percent(p) if extent == 0.0 => LengthPct::Percent(p),
            LengthPct::Percent(_) => LengthPct::Percent(px / extent * 100.0),
        }
    }

    fn is_finite(self) -> bool {
        match self {
            LengthPct::Px(v) | LengthPct::Percent(v) => v.is_finite(),
        }
    }

    fn clamped(self) -> Self {
        match self {
            LengthPct::Px(v) => LengthPct::Px(clamp_coord(v)),
            LengthPct::Percent(v) => LengthPct::Percent(clamp_coord(v)),
        }
    }
}

/// Which sides carry `margin: auto` — the only margin value there is yet
/// (§15 D874). A bare `bool` per side because `auto` is the whole of the vocabulary;
/// a numeric margin is deferred with the rest of §5.3c's list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMargins {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub top: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub right: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bottom: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
}

impl AutoMargins {
    pub fn is_none(&self) -> bool {
        *self == AutoMargins::default()
    }
}

/// A child's CSS insets and auto margins — its `position: absolute` properties
/// (§15 D871). All unset is the default and means *placed by its transform*.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Insets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<LengthPct>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<LengthPct>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<LengthPct>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<LengthPct>,
    #[serde(default, skip_serializing_if = "AutoMargins::is_none")]
    pub margin_auto: AutoMargins,
}

impl Insets {
    /// Nothing set at all — the default, and what the save format skips.
    pub fn is_unset(&self) -> bool {
        *self == Insets::default()
    }

    /// Whether any inset is set. **Margins alone do not count**: an auto margin
    /// only means something between two insets, so a node with margins and no
    /// insets is placed exactly as one with neither.
    pub fn is_authored(&self) -> bool {
        self.top.is_some() || self.right.is_some() || self.bottom.is_some() || self.left.is_some()
    }

    /// Every set length finite. The operation that writes these refuses anything
    /// else, as `SetTransform` refuses a non-finite matrix.
    pub fn is_finite(&self) -> bool {
        [self.top, self.right, self.bottom, self.left]
            .into_iter()
            .flatten()
            .all(LengthPct::is_finite)
    }

    /// Every set length held to ±`limits::GEOMETRY_LIMIT`, as stored geometry is.
    pub fn clamp_lengths(&mut self) {
        for side in [
            &mut self.top,
            &mut self.right,
            &mut self.bottom,
            &mut self.left,
        ] {
            *side = side.map(LengthPct::clamped);
        }
    }

    fn horizontal(&self) -> AxisInsets {
        AxisInsets {
            start: self.left,
            end: self.right,
            auto_start: self.margin_auto.left,
            auto_end: self.margin_auto.right,
        }
    }

    fn vertical(&self) -> AxisInsets {
        AxisInsets {
            start: self.top,
            end: self.bottom,
            auto_start: self.margin_auto.top,
            auto_end: self.margin_auto.bottom,
        }
    }

    /// Which axes these insets stretch a `kind` along, read from the insets
    /// rather than from a size change: both set, no auto margin between them.
    pub(crate) fn stretched_axes(&self, kind: &NodeKind) -> (bool, bool) {
        let stretchy = inset_stretch(kind);
        (
            self.horizontal().stretches(stretchy.0),
            self.vertical().stretches(stretchy.1),
        )
    }
}

/// One axis of [`Insets`]: the start and end insets and their auto margins.
#[derive(Clone, Copy)]
struct AxisInsets {
    start: Option<LengthPct>,
    end: Option<LengthPct>,
    auto_start: bool,
    auto_end: bool,
}

impl AxisInsets {
    /// Whether these insets stretch a box along this axis: both set, no auto
    /// margin between them, and a box that `can_stretch` there. Structural, so a
    /// stretch that happens to give the stored size still counts.
    fn stretches(self, can_stretch: bool) -> bool {
        can_stretch
            && self.start.is_some()
            && self.end.is_some()
            && !(self.auto_start || self.auto_end)
    }

    /// Where the box starts and how long it is along this axis, in a container
    /// `extent` long, for a box `size` long whose position with no insets would
    /// be `implicit`. The whole of CSS's absolute-positioning rule for one axis,
    /// with §15 D874's two rulings in it: both insets stretch when `can_stretch`,
    /// and auto margins between two insets centre or push instead.
    fn resolve(self, extent: f64, size: f64, implicit: f64, can_stretch: bool) -> (f64, f64) {
        match (self.start, self.end) {
            (None, None) => (implicit, size),
            (Some(start), None) => (start.resolve(extent), size),
            (None, Some(end)) => (extent - end.resolve(extent) - size, size),
            (Some(start), Some(end)) => {
                let (s, e) = (start.resolve(extent), end.resolve(extent));
                if self.auto_start || self.auto_end {
                    let free = extent - s - e - size;
                    let share = match (self.auto_start, self.auto_end) {
                        (true, true) => free / 2.0,
                        (true, false) => free,
                        _ => 0.0,
                    };
                    (s + share, size)
                } else if can_stretch {
                    // Clamped at zero: insets wider than the frame leave nothing
                    // to stretch into, and a negative size is an inside-out box.
                    (s, (extent - s - e).max(0.0))
                } else {
                    // Over-constrained the CSS way: the end inset is ignored.
                    (s, size)
                }
            }
        }
    }

    /// The insets that put this axis's box at `pos`, `size` long — the inverse of
    /// [`Self::resolve`], each inset kept in its own unit.
    ///
    /// An axis with no insets is left alone: its position is the transform's, and
    /// [`crate::build::keep_insets`] writes that. Between two auto-margined insets
    /// the move is taken up by shifting **both** insets the same way, which keeps
    /// the box centred (or pushed) in a region that moved with it — the one reading
    /// of "drag a centred thing" that leaves it centred.
    fn inverse(self, extent: f64, pos: f64, size: f64, can_stretch: bool) -> AxisInsets {
        // **An axis the edit did not move comes back untouched**, not rewritten
        // through a divide and a multiply: a nudge along x must not turn a `33.3%`
        // top inset into its float-noise neighbour and commit that as a change.
        let (now, now_size) = self.resolve(extent, size, pos, can_stretch);
        // ⚠️ **A box that cannot stretch, between two plain insets, ignores its
        // end inset when placed — so that inset is checked here on its own**
        // (§15 D938): it decides nothing while the start inset is there, and
        // becomes the box's whole position the moment the start is unpinned or
        // auto margins go on. `with_edge` pins a second edge as a `0` placeholder
        // for this function to rewrite, and the early return below handed it back
        // untouched, so a path pinned on both sides stored `right: 0` 180 px from
        // the edge — and un-pinning its left jumped it there.
        let end_stale = !can_stretch
            && !(self.auto_start || self.auto_end)
            && matches!((self.start, self.end), (Some(_), Some(e))
                if (e.resolve(extent) - (extent - pos - size)).abs() > 1e-9);
        if (now - pos).abs() < 1e-9 && (now_size - size).abs() < 1e-9 && !end_stale {
            return self;
        }
        let mut out = self;
        match (self.start, self.end) {
            (None, None) => {}
            (Some(start), None) => out.start = Some(start.rewritten(pos, extent)),
            (None, Some(end)) => out.end = Some(end.rewritten(extent - pos - size, extent)),
            (Some(start), Some(end)) => {
                if self.auto_start || self.auto_end {
                    let (now, _) = self.resolve(extent, size, 0.0, can_stretch);
                    let delta = pos - now;
                    let s = start.resolve(extent) + delta;
                    let e = end.resolve(extent) - delta;
                    out.start = Some(start.rewritten(s, extent));
                    out.end = Some(end.rewritten(e, extent));
                } else if can_stretch {
                    out.start = Some(start.rewritten(pos, extent));
                    out.end = Some(end.rewritten(extent - pos - size, extent));
                } else {
                    // The end inset is ignored on this axis when placing — but it
                    // is still written true, since it is the position the moment
                    // the start goes (§15 D938). This rewrote the start alone.
                    out.start = Some(start.rewritten(pos, extent));
                    out.end = Some(end.rewritten(extent - pos - size, extent));
                }
            }
        }
        out
    }
}

/// Whether `kind` has a size of its own to stretch — see the module doc.
pub fn can_stretch(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Rect { .. }
            | NodeKind::Ellipse { .. }
            | NodeKind::Polygon { .. }
            | NodeKind::Star { .. }
            | NodeKind::Spiral { .. }
            | NodeKind::Artboard { .. }
            | NodeKind::Text { .. }
    )
}

/// Which axes `kind` stretches on when pinned on both edges of one: both for a
/// kind [`can_stretch`] says has a size, and for a path or a line each axis its
/// box has length on. A flat axis has nothing to scale, so a horizontal rule
/// pinned top and bottom keeps its place by its top inset, as an arc does.
pub fn inset_stretch(kind: &NodeKind) -> (bool, bool) {
    if can_stretch(kind) {
        return (true, true);
    }
    match kind {
        NodeKind::Path { .. } | NodeKind::Line { .. } => geometry::local_bounds(kind, None)
            .map_or((false, false), |b| {
                (b.width() > FLAT_EXTENT, b.height() > FLAT_EXTENT)
            }),
        // Stretched by their contents ([`place_group`]).
        NodeKind::Group | NodeKind::Boolean { .. } => (true, true),
        _ => (false, false),
    }
}

/// The insets that scale a layer with its container: every side pinned at
/// its current distance as a percentage of `frame`, for the box `bx` that
/// `local` draws — the Position card's *Scale*.
pub fn scale_pins(frame: Size, local: Affine, bx: Rect) -> Insets {
    share_of(
        Rect::from_origin_size(Point::ZERO, frame),
        slot_of(local, bx),
        bx.size(),
    )
}

/// The extent below which a path's axis is flat and does not stretch: scaling
/// from a box this thin multiplies its float noise into the drawing.
pub(crate) const FLAT_EXTENT: f64 = 1e-6;

/// Whether `kind` can be placed by insets at all — every kind with a box of its
/// own. A group and a boolean take their box from their children and are not
/// (see the module doc).
pub fn takes_insets(kind: &NodeKind) -> bool {
    !matches!(
        kind,
        NodeKind::Group | NodeKind::Root | NodeKind::Boolean { .. }
    )
}

/// `kind` resized to `size` on the axes that `stretched` says moved.
///
/// A size kind takes the size whole. **Text keeps its sizing mode's meaning** as
/// far as it can: a stretched width is a wrap width, so auto-width text wraps at
/// it (`AutoHeight`); a stretched height has nowhere to go but a fixed box, so the
/// node becomes `Fixed` at its current width and the stretched height. A path or
/// a line has its points scaled about its box's origin on each stretched axis, so
/// its corner radii and its stroke stay in units. Anything else comes back
/// unchanged — [`can_stretch`] and [`inset_stretch`] are the gates, and this is
/// only asked behind one.
pub fn resized(kind: &NodeKind, size: Size, stretched: (bool, bool)) -> NodeKind {
    let mut out = kind.clone();
    if matches!(kind, NodeKind::Path { .. } | NodeKind::Line { .. }) {
        let Some(b) = geometry::local_bounds(kind, None) else {
            return out;
        };
        let scale = |on: bool, from: f64, to: f64| {
            if on && from > FLAT_EXTENT {
                to / from
            } else {
                1.0
            }
        };
        let (sx, sy) = (
            scale(stretched.0, b.width(), size.width),
            scale(stretched.1, b.height(), size.height),
        );
        match &mut out {
            // A rounded path's box is its rounded outline's, a little inside the
            // points', so the scaled box can miss `size` by a fraction of a radius;
            // `place` measures the result again rather than assuming it.
            NodeKind::Path { path, .. } => path.apply_affine(
                Affine::translate(b.origin().to_vec2())
                    * Affine::scale_non_uniform(sx, sy)
                    * Affine::translate(-b.origin().to_vec2()),
            ),
            // A line starts at its origin, so it scales about that.
            NodeKind::Line { end } => *end = Point::new(end.x * sx, end.y * sy),
            _ => {}
        }
        return out;
    }
    match &mut out {
        NodeKind::Rect { size: s, .. }
        | NodeKind::Ellipse { size: s, .. }
        | NodeKind::Polygon { size: s, .. }
        | NodeKind::Star { size: s, .. }
        | NodeKind::Spiral { size: s, .. }
        | NodeKind::Artboard { size: s, .. }
        | NodeKind::Slice { size: s } => *s = size,
        NodeKind::Text { sizing, .. } => {
            *sizing = match (*sizing, stretched) {
                (_, (false, false)) => *sizing,
                (TextSizing::Fixed(s), (true, false)) => {
                    TextSizing::Fixed(Size::new(size.width, s.height))
                }
                (_, (true, false)) => TextSizing::AutoHeight(size.width),
                (_, (_, true)) => TextSizing::Fixed(size),
            };
        }
        _ => {}
    }
    out
}

/// A text node's kind at the `size` a flex or grid container gave it, **each
/// sizing mode keeping its meaning** (§15 D875; D913 for grid): auto width stays
/// auto (one line) unless the container stretched or grew it, when it becomes a
/// fixed box at that size — **never narrower than its line**, so it cannot wrap
/// (§15 D917: a stretch can give less room as well as more); auto height wraps at
/// the width it was given, becoming
/// fixed only if the container also made it taller than its lines; a fixed box
/// takes the size whole.
///
/// `measure` is the box of a kind — [`LayoutView::measured`] from the pass, so a
/// view that remembers text boxes does not re-shape the text here (§15 D936).
pub fn flexed_text(
    kind: &NodeKind,
    size: Size,
    measure: &dyn Fn(&NodeKind) -> Option<Rect>,
) -> NodeKind {
    let NodeKind::Text { sizing, .. } = kind else {
        return kind.clone();
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1.0 / 128.0;
    let with = |s: TextSizing| {
        let mut k = kind.clone();
        if let NodeKind::Text { sizing, .. } = &mut k {
            *sizing = s;
        }
        k
    };
    match sizing {
        // `local_bounds` answers for every text kind (`TextRef::of` refuses only
        // a kind that is not text), so the floor below always applies; the
        // fallback is the size whole and is unreachable.
        TextSizing::Auto => match measure(kind) {
            Some(b) if near(b.width(), size.width) && near(b.height(), size.height) => kind.clone(),
            // 🚨 **Never narrower than its line** (§15 D917): a stretch can hand an
            // auto-width label *less* room than its line — a flex column or a grid
            // column narrower than the text — and a fixed box that narrow wraps it,
            // which auto width never does (D875, D913's first ruling). The box keeps
            // the line's width and overflows its slot, `white-space: nowrap`'s CSS
            // reading. The sentence above said a stretched box "cannot wrap", true
            // only of one the container made *wider*.
            Some(b) => with(TextSizing::Fixed(Size::new(
                size.width.max(b.width()),
                size.height,
            ))),
            None => with(TextSizing::Fixed(size)),
        },
        TextSizing::AutoHeight(_) => {
            let k = with(TextSizing::AutoHeight(size.width));
            match measure(&k) {
                Some(b) if near(b.height(), size.height) => k,
                _ => with(TextSizing::Fixed(size)),
            }
        }
        TextSizing::Fixed(_) => with(TextSizing::Fixed(size)),
    }
}

/// The linear part of `a` — its rotation, skew, flip and any scale, with the
/// translation taken out.
fn linear(a: Affine) -> Affine {
    let [xx, yx, xy, yy, _, _] = a.as_coeffs();
    Affine::new([xx, yx, xy, yy, 0.0, 0.0])
}

/// Where a box's **slot** starts — the top-left of the unrotated box — for a
/// node drawn with local transform `local` whose box in its own space is `bx`.
///
/// The rotation-about-the-centre rule read backwards: the centre of the box is
/// where the transform puts it, and the slot is half the box up and left of that.
/// For an unrotated node this is simply the translation, which is why a document
/// with no rotation sees no difference at all.
pub fn slot_of(local: Affine, bx: Rect) -> Point {
    let half = Vec2::new(bx.width() / 2.0, bx.height() / 2.0);
    local * (bx.origin() + half) - half
}

/// The local transform that draws a box `bx` (in the node's own space) in the
/// slot starting at `slot`, turned by `linear_of`'s linear part about the box's
/// centre — [`slot_of`]'s inverse.
pub(crate) fn placed_at(slot: Point, bx: Rect, linear_of: Affine) -> Affine {
    let half = Vec2::new(bx.width() / 2.0, bx.height() / 2.0);
    Affine::translate((slot + half).to_vec2())
        * linear(linear_of)
        * Affine::translate(-(bx.origin() + half).to_vec2())
}

/// A child's used geometry under its insets, in a frame `frame` big — or `None`
/// when the insets leave it where its transform puts it.
///
/// `stored` and `kind` are the node's specified transform and kind; the result is
/// the used local transform and, when a stretch changed its size, the used kind.
/// `None` for a kind that takes no insets, for insets that set nothing, and for a
/// kind with no box to place (an empty text node measures to nothing).
///
/// A valid `ratio` derives its side from the other when the insets stretch
/// only that other one, as a browser derives an `auto` side under
/// `aspect-ratio`; stretched on both axes, the insets win.
pub fn place(
    insets: &Insets,
    frame: Size,
    stored: Affine,
    kind: &NodeKind,
    ratio: Option<AspectRatio>,
) -> Option<(Affine, Option<NodeKind>)> {
    if !insets.is_authored() || !takes_insets(kind) {
        return None;
    }
    let bx = geometry::local_bounds(kind, None)?;
    let implicit = slot_of(stored, bx);
    let stretchy = inset_stretch(kind);
    let (mut x, mut w) =
        insets
            .horizontal()
            .resolve(frame.width, bx.width(), implicit.x, stretchy.0);
    let (mut y, mut h) =
        insets
            .vertical()
            .resolve(frame.height, bx.height(), implicit.y, stretchy.1);
    // Which axes the insets stretch, read from the insets rather than from a
    // size change: a stretch that lands on the stored size still sets the ratio
    // aside, as the export's `aspect-ratio` does.
    let by_insets = insets.stretched_axes(kind);
    // The derived side placed again at its new size: an end inset reads it.
    match ratio.filter(|r| r.is_valid()).map(|r| (r, r.side)) {
        Some((r, RatioSide::Height)) if by_insets.0 && !by_insets.1 => {
            h = r.applied(Size::new(w, h)).height;
            y = insets
                .vertical()
                .resolve(frame.height, h, implicit.y, false)
                .0;
        }
        Some((r, RatioSide::Width)) if by_insets.1 && !by_insets.0 => {
            w = r.applied(Size::new(w, h)).width;
            x = insets
                .horizontal()
                .resolve(frame.width, w, implicit.x, false)
                .0;
        }
        _ => {}
    }
    let stretched = (w != bx.width(), h != bx.height());
    let (used_kind, used_box) = if stretched.0 || stretched.1 {
        let k = resized(kind, Size::new(w, h), stretched);
        // Measured again rather than assumed: a text node's box after a new
        // wrap width is whatever the lines come to, and its origin need not be 0.
        let b = geometry::local_bounds(&k, None)?;
        (Some(k), b)
    } else {
        (None, bx)
    };
    Some((placed_at(Point::new(x, y), used_box, stored), used_kind))
}

/// The insets that draw a child where `local` puts a box `bx` (both **used**:
/// the placement an edit wants), in a frame `frame` big — each inset kept in its
/// own unit, and an axis with no insets left to the transform.
///
/// [`place`] read backwards, and what [`crate::build::keep_insets`] calls. `kind`
/// decides only whether the child can stretch, which decides how two insets on one
/// axis are rewritten.
pub fn inverse(insets: &Insets, frame: Size, local: Affine, bx: Rect, kind: &NodeKind) -> Insets {
    let slot = slot_of(local, bx);
    let stretchy = inset_stretch(kind);
    let h = insets
        .horizontal()
        .inverse(frame.width, slot.x, bx.width(), stretchy.0);
    let v = insets
        .vertical()
        .inverse(frame.height, slot.y, bx.height(), stretchy.1);
    Insets {
        left: h.start,
        right: h.end,
        top: v.start,
        bottom: v.end,
        margin_auto: insets.margin_auto,
    }
}

/// A plain group stretched by its insets: the box its contents span as
/// specified (`from`) and the box its insets give it (`to`), both in the
/// group's own space and sharing an origin. Every child keeps its share of
/// `from` inside `to` ([`place_in_stretch`]), so a pinned icon's paths, rects
/// and nested groups follow the frame, each stretching as a pinned layer of its
/// kind does: a stroke keeps its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub from: Rect,
    pub to: Rect,
}

impl Stretch {
    /// Whether the group's box is the size its contents are.
    pub fn is_identity(&self) -> bool {
        near(self.from.width(), self.to.width()) && near(self.from.height(), self.to.height())
    }
}

/// Whether a node of `kind` with `display` has no box of its own but its
/// children's: a plain group (one without a layout) or a boolean, whose result
/// is drawn from its operands. Insets place and stretch one by its contents
/// ([`place_group`]), and a stretched one hands the stretch on to them.
pub fn placed_by_contents(kind: &NodeKind, display: Option<&Display>) -> bool {
    match kind {
        NodeKind::Group => display.is_none(),
        NodeKind::Boolean { .. } => true,
        _ => false,
    }
}

/// A plain group's used placement under `insets` in a box `frame` big: where
/// its contents' box `contents` (its children's specified union, in its own
/// space) lands and the [`Stretch`] its children follow. `None` when the insets
/// set nothing. An axis the contents have no extent on is positioned, as a flat
/// path's is.
pub fn place_group(
    insets: &Insets,
    frame: Size,
    stored: Affine,
    contents: Rect,
) -> Option<(Affine, Stretch)> {
    if !insets.is_authored() {
        return None;
    }
    let implicit = slot_of(stored, contents);
    let stretchy = (
        contents.width() > FLAT_EXTENT,
        contents.height() > FLAT_EXTENT,
    );
    let (x, w) = insets
        .horizontal()
        .resolve(frame.width, contents.width(), implicit.x, stretchy.0);
    let (y, h) = insets
        .vertical()
        .resolve(frame.height, contents.height(), implicit.y, stretchy.1);
    let to = Rect::from_origin_size(contents.origin(), Size::new(w, h));
    Some((
        placed_at(Point::new(x, y), to, stored),
        Stretch { from: contents, to },
    ))
}

/// The insets a plain group pinned in `frame` needs to draw where `local`
/// puts its box `bx` — [`place_group`] read backwards, each inset in its unit.
pub fn inverse_group(insets: &Insets, frame: Size, local: Affine, bx: Rect) -> Insets {
    let slot = slot_of(local, bx);
    let stretchy = (bx.width() > FLAT_EXTENT, bx.height() > FLAT_EXTENT);
    let h = insets
        .horizontal()
        .inverse(frame.width, slot.x, bx.width(), stretchy.0);
    let v = insets
        .vertical()
        .inverse(frame.height, slot.y, bx.height(), stretchy.1);
    Insets {
        left: h.start,
        right: h.end,
        top: v.start,
        bottom: v.end,
        margin_auto: insets.margin_auto,
    }
}

/// The insets that hold a box `size` big at `slot` at its share of `within`:
/// percentages of it on every side, or a start inset in units on an axis
/// `within` has no extent on.
fn share_of(within: Rect, slot: Point, size: Size) -> Insets {
    let axis = |lo: f64, extent: f64, at: f64, len: f64| {
        if extent > FLAT_EXTENT {
            (
                Some(LengthPct::Percent((at - lo) / extent * 100.0)),
                Some(LengthPct::Percent(
                    (lo + extent - at - len) / extent * 100.0,
                )),
            )
        } else {
            (Some(LengthPct::Px(at - lo)), None)
        }
    };
    let (left, right) = axis(within.x0, within.width(), slot.x, size.width);
    let (top, bottom) = axis(within.y0, within.height(), slot.y, size.height);
    Insets {
        top,
        right,
        bottom,
        left,
        margin_auto: AutoMargins::default(),
    }
}

/// Where a box in `from` goes when it is mapped into `to`: an unrotated box
/// `bx` placed by `stored`, at its share of `from`, laid in `to` — the box's
/// slot and size in `to`'s space. The arithmetic every stretched child, and an
/// edit read back out of one, goes through.
fn shared_box(
    from: Rect,
    to: Rect,
    stored: Affine,
    bx: Rect,
    stretchy: (bool, bool),
) -> (Point, Size) {
    let share = share_of(from, slot_of(stored, bx), bx.size());
    let local = Affine::translate(-from.origin().to_vec2()) * stored;
    let implicit = slot_of(local, bx);
    let (x, w) = share
        .horizontal()
        .resolve(to.width(), bx.width(), implicit.x, stretchy.0);
    let (y, h) = share
        .vertical()
        .resolve(to.height(), bx.height(), implicit.y, stretchy.1);
    (Point::new(to.x0 + x, to.y0 + y), Size::new(w, h))
}

/// A child's used geometry inside a stretched group: the child at `stored` with
/// `kind` keeps its share of `stretch.from` inside `stretch.to`, stretching as a
/// pinned layer of its kind does ([`inset_stretch`]). A plain group's contents
/// are its box (`contents`, [`atomic_box`]), and it hands its own [`Stretch`]
/// on. `None` for a child with no box.
pub fn place_in_stretch(
    stretch: &Stretch,
    stored: Affine,
    kind: &NodeKind,
    contents: Option<Rect>,
) -> Option<(Affine, Option<NodeKind>, Option<Stretch>)> {
    if let Some(c) = contents {
        let stretchy = (c.width() > FLAT_EXTENT, c.height() > FLAT_EXTENT);
        let (slot, size) = shared_box(stretch.from, stretch.to, stored, c, stretchy);
        let to = Rect::from_origin_size(c.origin(), size);
        return Some((
            placed_at(slot, to, stored),
            None,
            Some(Stretch { from: c, to }),
        ));
    }
    let bx = geometry::local_bounds(kind, None)?;
    let stretchy = inset_stretch(kind);
    let (slot, size) = shared_box(stretch.from, stretch.to, stored, bx, stretchy);
    let stretched = (
        !near(size.width, bx.width()),
        !near(size.height, bx.height()),
    );
    let (used_kind, used_box) = if stretched.0 || stretched.1 {
        let k = resized(kind, size, stretched);
        let b = geometry::local_bounds(&k, None)?;
        (Some(k), b)
    } else {
        (None, bx)
    };
    Some((placed_at(slot, used_box, stored), used_kind, None))
}

/// [`place_in_stretch`] read backwards: the specified placement and kind that
/// draw a child where an edit left it, `drawn` with `kind` inside the stretched
/// group's `to` — its share of `to` laid back in `from`. What an edit to a
/// layer inside a stretched group commits (`build::keep_insets`).
pub fn unstretched(
    stretch: &Stretch,
    drawn: Affine,
    kind: &NodeKind,
    contents: Option<Rect>,
) -> Option<(Affine, Option<NodeKind>)> {
    let back = Stretch {
        from: stretch.to,
        to: stretch.from,
    };
    let (local, kind, _) = place_in_stretch(&back, drawn, kind, contents)?;
    Some((local, kind))
}

/// One edge of a box, as the inspector's pin diagram names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

/// `insets` with `edge` pinned or unpinned **without moving the layer** — the
/// pin diagram's click (§15 D874).
///
/// Pinning sets the edge at the distance it is at now, in px, by marking it and
/// then reading every inset back from where the layer is drawn (`local`, `bx` —
/// its used placement) through [`inverse`]. So pinning the second edge of an axis
/// stretches the layer at the size it already has, and nothing on the canvas
/// jumps. Unpinning clears the edge and, when that leaves its axis with one inset,
/// drops the axis's auto margins, which only mean anything between two.
#[allow(clippy::too_many_arguments)]
pub fn with_edge(
    insets: &Insets,
    edge: Edge,
    pinned: bool,
    frame: Size,
    local: Affine,
    bx: Rect,
    kind: &NodeKind,
) -> Insets {
    let mut out = *insets;
    let slot = match edge {
        Edge::Top => &mut out.top,
        Edge::Right => &mut out.right,
        Edge::Bottom => &mut out.bottom,
        Edge::Left => &mut out.left,
    };
    if !pinned {
        *slot = None;
        if out.left.is_none() || out.right.is_none() {
            out.margin_auto.left = false;
            out.margin_auto.right = false;
        }
        if out.top.is_none() || out.bottom.is_none() {
            out.margin_auto.top = false;
            out.margin_auto.bottom = false;
        }
        return out;
    }
    if slot.is_some() {
        return out;
    }
    // Marking the edge set is what makes `inverse` compute it, and it computes it
    // from the placement. `Px(0)` is a safe placeholder: the one way it survives
    // the inverse unrewritten is that the edge really is at 0.
    *slot = Some(LengthPct::Px(0.0));
    let read = inverse(&out, frame, local, bx, kind);
    // Only the new edge's axis is the placement's to rewrite — the new edge, and
    // its partner if the axis now has two, since a second inset changes how the
    // first is read (stretch, or centre). The other axis keeps exactly what it had.
    match edge {
        Edge::Left | Edge::Right => {
            out.left = read.left;
            out.right = read.right;
        }
        Edge::Top | Edge::Bottom => {
            out.top = read.top;
            out.bottom = read.bottom;
        }
    }
    out
}

/// The inset arithmetic, one rule per test (§15 D871, D874).
///
/// Every fixture is a 100×50 rect in a 300×200 frame, so each rule's answer is a
/// number a reader can check by hand, and each assertion sits where the plausible
/// wrong rule gives a different one.
#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::RoundedRectRadii;

    const FRAME: Size = Size::new(300.0, 200.0);

    fn rect(w: f64, h: f64) -> NodeKind {
        NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        }
    }

    fn px(v: f64) -> Option<LengthPct> {
        Some(LengthPct::Px(v))
    }

    fn pct(v: f64) -> Option<LengthPct> {
        Some(LengthPct::Percent(v))
    }

    /// The slot the used transform puts the box's top-left in, and the used size.
    fn placed(insets: Insets, stored: Affine, kind: &NodeKind) -> (Point, Size) {
        let (local, used) = place(&insets, FRAME, stored, kind, None).expect("placed");
        let k = used.unwrap_or_else(|| kind.clone());
        let bx = geometry::local_bounds(&k, None).unwrap();
        (slot_of(local, bx), bx.size())
    }

    /// One inset on each axis pins that edge; none leaves the axis where the
    /// transform puts it. `right: 10` in a 300 frame puts a 100-wide box at 190.
    #[test]
    fn a_single_inset_pins_its_edge_and_an_unset_axis_keeps_the_transform() {
        let insets = Insets {
            right: px(10.0),
            ..Default::default()
        };
        let (slot, size) = placed(insets, Affine::translate((40.0, 70.0)), &rect(100.0, 50.0));
        assert_eq!(
            slot,
            Point::new(190.0, 70.0),
            "pinned right; y is the transform's"
        );
        assert_eq!(size, Size::new(100.0, 50.0));
    }

    fn path_of(points: &[(f64, f64)]) -> NodeKind {
        let mut path = kurbo::BezPath::new();
        path.move_to(points[0]);
        for p in &points[1..] {
            path.line_to(*p);
        }
        NodeKind::Path {
            path,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: crate::symmetry::PathMirror::NONE,
        }
    }

    /// Both insets on an axis stretch a kind with a size, and a path or a line
    /// too, by its points; an arc is over-constrained and its end inset ignored,
    /// CSS's rule.
    #[test]
    fn two_insets_stretch_a_sized_kind_a_path_and_a_line_and_not_an_arc() {
        let insets = Insets {
            left: px(10.0),
            right: px(20.0),
            ..Default::default()
        };
        let (slot, size) = placed(insets, Affine::IDENTITY, &rect(100.0, 50.0));
        assert_eq!((slot.x, size.width), (10.0, 270.0), "300 less 10 less 20");

        let path = path_of(&[(0.0, 0.0), (100.0, 50.0)]);
        let (slot, size) = placed(insets, Affine::IDENTITY, &path);
        assert_eq!((slot.x, size.width), (10.0, 270.0), "a path stretches");
        assert_eq!(size.height, 50.0, "on the pinned axis only");

        let line = NodeKind::Line {
            end: Point::new(100.0, 50.0),
        };
        let (slot, size) = placed(insets, Affine::IDENTITY, &line);
        assert_eq!((slot.x, size.width), (10.0, 270.0), "a line stretches");

        let arc = NodeKind::Arc {
            end: Point::new(100.0, 0.0),
            sweep: 90.0,
        };
        let (slot, size) = placed(insets, Affine::IDENTITY, &arc);
        assert_eq!(
            (slot.x, size.width),
            (10.0, 100.0),
            "an arc cannot stretch: its left holds and its right is ignored"
        );
    }

    /// A stretched path's points are scaled into the used box, each keeping its
    /// place as a share of the box, so its stroke (on the transform) keeps its
    /// width. A path offset from its origin and pinned in percent lands its box
    /// on the percentages.
    #[test]
    fn a_stretched_path_scales_its_points_into_the_used_box() {
        let kind = path_of(&[(20.0, 10.0), (60.0, 30.0), (120.0, 10.0)]);
        let insets = Insets {
            left: pct(10.0),
            right: pct(30.0),
            top: px(0.0),
            bottom: px(0.0),
            ..Default::default()
        };
        let (local, used) = place(&insets, FRAME, Affine::IDENTITY, &kind, None).expect("placed");
        let Some(NodeKind::Path { path, .. }) = used else {
            panic!("a stretched path has a used kind");
        };
        let world: Vec<Point> = path
            .elements()
            .iter()
            .filter_map(|e| e.end_point())
            .map(|p| local * p)
            .collect();
        let near = |a: Point, b: Point| (a - b).hypot() < 1e-9;
        assert!(
            near(world[0], Point::new(30.0, 0.0)),
            "left 10% of 300, top 0: {world:?}"
        );
        assert!(
            near(world[1], Point::new(102.0, 200.0)),
            "40% across 180 from 30, the bottom"
        );
        assert!(
            near(world[2], Point::new(210.0, 0.0)),
            "right 30% leaves 210"
        );
        assert_eq!(
            local.as_coeffs()[..4],
            [1.0, 0.0, 0.0, 1.0],
            "the transform is not scaled"
        );
    }

    /// An axis a path has no length on does not stretch: a horizontal rule pinned
    /// on all four edges stretches across and keeps its place by its top inset.
    #[test]
    fn a_flat_axis_does_not_stretch() {
        let rule = path_of(&[(0.0, 0.0), (100.0, 0.0)]);
        assert_eq!(inset_stretch(&rule), (true, false));
        let insets = Insets {
            left: px(0.0),
            right: px(0.0),
            top: px(40.0),
            bottom: px(40.0),
            ..Default::default()
        };
        let (slot, size) = placed(insets, Affine::IDENTITY, &rule);
        assert_eq!((slot, size), (Point::new(0.0, 40.0), Size::new(300.0, 0.0)));
    }

    /// `margin: auto` between two insets centres at the box's own size, and one
    /// auto side pushes the box against the other (§15 D874's centring ruling).
    #[test]
    fn auto_margins_between_two_insets_centre_or_push_instead_of_stretching() {
        let both = Insets {
            left: px(0.0),
            right: px(0.0),
            margin_auto: AutoMargins {
                left: true,
                right: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let (slot, size) = placed(both, Affine::IDENTITY, &rect(100.0, 50.0));
        assert_eq!((slot.x, size.width), (100.0, 100.0), "(300 - 100) / 2");

        let pushed = Insets {
            margin_auto: AutoMargins {
                left: true,
                ..Default::default()
            },
            ..both
        };
        let (slot, _) = placed(pushed, Affine::IDENTITY, &rect(100.0, 50.0));
        assert_eq!(slot.x, 200.0, "the auto left side takes all the room");
    }

    /// Percentages resolve against the axis they are on — width for left/right,
    /// height for top/bottom — so `25%`/`25%` is Figma's *scale*.
    #[test]
    fn percent_insets_resolve_against_their_own_axis() {
        let insets = Insets {
            left: Some(LengthPct::Percent(25.0)),
            right: Some(LengthPct::Percent(25.0)),
            top: Some(LengthPct::Percent(10.0)),
            ..Default::default()
        };
        let (slot, size) = placed(insets, Affine::IDENTITY, &rect(100.0, 50.0));
        assert_eq!(slot, Point::new(75.0, 20.0), "25% of 300; 10% of 200");
        assert_eq!(size.width, 150.0);
    }

    /// A rotated child is placed by its **unrotated** box and turned about that
    /// box's centre (§15 D874's rotation ruling): pinned `right: 10`, a 100×50
    /// rect's centre lands at x 240 whatever its angle.
    ///
    /// **Flip:** dropping the half-box from `placed_at`, so the rotation turns
    /// about the box's top-left, fails here with the centre at (217.2, 68.9) — and
    /// **only** here: for an unrotated box the half cancels, which is why no other
    /// test in this module notices and why a document with no rotation cannot.
    #[test]
    fn a_rotated_child_turns_about_the_centre_of_the_box_its_insets_place() {
        let insets = Insets {
            right: px(10.0),
            top: px(20.0),
            ..Default::default()
        };
        let turned = Affine::translate((5.0, 5.0)) * Affine::rotate(0.6);
        let kind = rect(100.0, 50.0);
        let (local, _) = place(&insets, FRAME, turned, &kind, None).unwrap();
        let centre = local * Point::new(50.0, 25.0);
        assert!(
            (centre.x - 240.0).abs() < 1e-9 && (centre.y - 45.0).abs() < 1e-9,
            "centre at {centre:?}, not (240, 45)"
        );
        let [xx, yx, xy, yy, _, _] = local.as_coeffs();
        let [rx, ry, rxy, ryy, _, _] = Affine::rotate(0.6).as_coeffs();
        assert_eq!(
            [xx, yx, xy, yy],
            [rx, ry, rxy, ryy],
            "and the angle is kept"
        );
    }

    /// A stretched width is a wrap width for text; a stretched height makes the
    /// box fixed. The mode is kept wherever it can be.
    #[test]
    fn stretched_text_wraps_at_the_width_and_fixes_only_for_a_height() {
        let text = |sizing| NodeKind::Text {
            content: "x".into(),
            style: Box::default(),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let sizing = |k: NodeKind| match k {
            NodeKind::Text { sizing, .. } => sizing,
            _ => unreachable!(),
        };
        let to = Size::new(120.0, 80.0);
        assert_eq!(
            sizing(resized(&text(TextSizing::Auto), to, (true, false))),
            TextSizing::AutoHeight(120.0)
        );
        assert_eq!(
            sizing(resized(
                &text(TextSizing::Fixed(Size::new(50.0, 30.0))),
                to,
                (true, false)
            )),
            TextSizing::Fixed(Size::new(120.0, 30.0)),
            "a fixed box keeps its height when only its width stretches"
        );
        assert_eq!(
            sizing(resized(&text(TextSizing::Auto), to, (false, true))),
            TextSizing::Fixed(to)
        );
    }

    /// `inverse` undoes `place`, and a move rewrites each inset **in its own
    /// unit**: dragging a right-pinned child 30 left adds 30 to `right`, and a
    /// percentage stays a percentage.
    ///
    /// **Flip:** `LengthPct::rewritten` writing px for a percentage fails the
    /// move, `Px(40.0)` against `Percent(20.0)`. ⚠️ **It failed the round trip
    /// instead until the unmoved-axis guard went into `AxisInsets::inverse`** —
    /// before it, reading an unmoved child back rewrote every inset — so the round
    /// trip now passes by returning early, and it is the guard's own assertion
    /// rather than the unit's.
    #[test]
    fn the_inverse_rewrites_each_inset_in_its_own_unit() {
        let insets = Insets {
            right: px(10.0),
            top: Some(LengthPct::Percent(10.0)),
            ..Default::default()
        };
        let kind = rect(100.0, 50.0);
        let bx = geometry::local_bounds(&kind, None).unwrap();
        let (local, _) = place(&insets, FRAME, Affine::IDENTITY, &kind, None).unwrap();
        assert_eq!(
            inverse(&insets, FRAME, local, bx, &kind),
            insets,
            "placing and reading back changes nothing"
        );

        let moved = Affine::translate((-30.0, 20.0)) * local;
        let back = inverse(&insets, FRAME, moved, bx, &kind);
        assert_eq!(back.right, px(40.0));
        assert_eq!(
            back.top,
            Some(LengthPct::Percent(20.0)),
            "20 + 20 down is 40 of 200"
        );
        assert_eq!(back.left, None, "an axis's unset side stays unset");
    }

    /// Pinning an edge from the diagram never moves the layer: each pin is set at
    /// the distance the edge is at, and pinning the second edge of an axis stretches
    /// the layer at the size it already has.
    ///
    /// **Asserted as "`place` draws it where it was"**, after every click, rather
    /// than as the inset values — the values are the means, not being moved is the
    /// promise.
    #[test]
    fn pinning_from_the_diagram_never_moves_the_layer() {
        let kind = rect(100.0, 50.0);
        let bx = geometry::local_bounds(&kind, None).unwrap();
        let at = Affine::translate((40.0, 30.0));
        let mut insets = Insets::default();
        for edge in [Edge::Right, Edge::Left, Edge::Bottom] {
            insets = with_edge(&insets, edge, true, FRAME, at, bx, &kind);
            let (slot, size) = placed(insets, at, &kind);
            assert_eq!(
                (slot, size),
                (Point::new(40.0, 30.0), Size::new(100.0, 50.0)),
                "pinning {edge:?} moved it"
            );
        }
        assert_eq!(insets.right, px(160.0), "300 - 40 - 100");
        assert_eq!(insets.left, px(40.0));
        assert_eq!(insets.bottom, px(120.0), "200 - 30 - 50");
        assert_eq!(insets.top, None, "an edge never clicked stays unpinned");

        // Unpinning one of two drops the pair's auto margins with it.
        let centred = Insets {
            margin_auto: AutoMargins {
                left: true,
                right: true,
                ..Default::default()
            },
            ..insets
        };
        let out = with_edge(&centred, Edge::Left, false, FRAME, at, bx, &kind);
        assert_eq!(out.left, None);
        assert!(out.margin_auto.is_none());
    }

    /// **A kind that cannot stretch, pinned on both sides of an axis, stores its
    /// true end distance**: its end inset is ignored when placing, and
    /// `with_edge`'s `0` placeholder for the second edge must not survive
    /// `inverse`. Stored `right: 0`, 180 px from the edge, un-pinning the left
    /// would jump the arc flush right, and centring would move it to x 110.
    ///
    /// flip: `inverse`'s end check dropped → fails at *"the true distance"*.
    #[test]
    fn an_arc_pinned_on_both_sides_stores_its_true_end_distance() {
        let kind = NodeKind::Arc {
            end: Point::new(100.0, 0.0),
            sweep: 90.0,
        };
        assert_eq!(
            inset_stretch(&kind),
            (false, false),
            "the fixture: an arc keeps its size"
        );
        let bx = geometry::local_bounds(&kind, None).unwrap();
        let at = Affine::translate((20.0, 10.0));
        let mut insets = Insets::default();
        for edge in [Edge::Left, Edge::Right] {
            insets = with_edge(&insets, edge, true, FRAME, at, bx, &kind);
        }
        assert_eq!(insets.right, px(180.0), "the true distance, 300 - 20 - 100");
        let unpinned = with_edge(&insets, Edge::Left, false, FRAME, at, bx, &kind);
        assert_eq!(
            placed(unpinned, at, &kind).0.x,
            20.0,
            "un-pinning the left leaves it where it was"
        );
        let centred = Insets {
            margin_auto: AutoMargins {
                left: true,
                right: true,
                ..Default::default()
            },
            ..insets
        };
        assert_eq!(
            placed(centred, at, &kind).0.x,
            20.0,
            "and centring between its distances keeps it put"
        );
    }

    /// A group and a boolean take no insets — their box is their children's,
    /// measured after placement — and `place` leaves them where they are even with
    /// insets set; every kind with a box of its own takes them.
    #[test]
    fn a_group_or_a_boolean_takes_no_insets() {
        let pinned = Insets {
            right: px(10.0),
            ..Default::default()
        };
        for kind in [
            NodeKind::Group,
            NodeKind::Boolean {
                op: crate::node::BoolOp::Union,
            },
        ] {
            assert!(!takes_insets(&kind), "{kind:?} takes insets");
            assert!(
                place(&pinned, FRAME, Affine::IDENTITY, &kind, None).is_none(),
                "{kind:?} was placed"
            );
        }
        assert!(takes_insets(&rect(1.0, 1.0)));
    }

    /// Between two auto-margined insets a move shifts both, so the child stays
    /// centred in a region that moved with it.
    #[test]
    fn moving_a_centred_child_shifts_both_insets() {
        let insets = Insets {
            left: px(0.0),
            right: px(0.0),
            margin_auto: AutoMargins {
                left: true,
                right: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let kind = rect(100.0, 50.0);
        let bx = geometry::local_bounds(&kind, None).unwrap();
        let moved = Affine::translate((130.0, 0.0));
        let back = inverse(&insets, FRAME, moved, bx, &kind);
        assert_eq!((back.left, back.right), (px(30.0), px(-30.0)));
        let (slot, _) = placed(back, Affine::IDENTITY, &kind);
        assert_eq!(slot.x, 130.0, "and it is still centred between them");
    }
}
