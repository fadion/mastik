//! Type on a path: the [`PathWarp`] from flat text-local space onto a rail, and
//! [`bend`], which maps a finished flat layout onto it.

use super::*;

/// The accuracy asked of kurbo's arc length and its inverse, in document units.
///
/// Both are iterative; a hundredth of a unit is far below a pixel at any zoom.
const RAIL_ACCURACY: f64 = 0.01;

/// How finely a warped edge is resampled before it is mapped, in flat units.
///
/// A curvature-driven flattener would return a band's straight edge as one `LineTo`
/// and the underline would cut across a curved rail.
const RAIL_STEP: f64 = 2.0;

/// The most samples one warped segment takes. A letter spacing has no ceiling,
/// so a band may be ~10²⁰ long, and `steps as usize` saturates to a loop that
/// never ends; past this the samples are coarser than the rail can show.
const MAX_SEGMENT_STEPS: f64 = 4096.0;

/// How far inside the true swept ribbon [`bend`]'s box may fall, in document units.
/// Small because the box feeds `resize_to_handle`'s solver, which turns box noise
/// into artwork movement (`edit::tests::dragging_railed_text_scales_its_rail`).
const BOX_SAG: f64 = 0.005;

/// Selects `bend`'s curvature-aware box sweep; `false` restores the uniform sweep.
const SKETCH: bool = true;

/// The curvature of a path segment at `t`; `PathSeg` does not expose it, and a
/// line's is zero.
fn curvature_at(seg: &PathSeg, t: f64) -> f64 {
    use kurbo::ParamCurveCurvature;
    match seg {
        PathSeg::Line(_) => 0.0,
        PathSeg::Quad(q) => q.curvature(t),
        PathSeg::Cubic(c) => c.curvature(t),
    }
}

/// The map from flat text-local space onto a rail: `x` becomes distance **along**
/// the curve, `y` distance **across** it.
///
/// A glyph is carried rigidly (placed and rotated, never distorted); continuous
/// geometry running along the line, today only [`DecorationInk`], is warped point
/// by point.
#[derive(Clone, Debug, PartialEq)]
pub struct PathWarp {
    /// Each segment with the arc length at its start and its own length;
    /// cumulative, so a lookup is a binary search.
    segs: Vec<(PathSeg, f64, f64)>,
    pub(super) len: f64,
    /// The arc length flat `x = 0` maps to — alignment along the rail.
    pub(super) start: f64,
    /// The text-local `y` that maps onto the rail itself: the first line's
    /// baseline. Subtracted inside [`Self::place`] so callers hand it ordinary
    /// text-local coordinates.
    pub(super) baseline: f64,
    /// Whether the rail closes on itself. An open rail drops text past its end; a
    /// closed one wraps arc length.
    closed: bool,
    /// Traverse the rail backwards ([`TextRef::on_path_flip`]). Reversing negates
    /// the tangent and so the normal: text reverses and changes sides from this one
    /// bool.
    flip: bool,
}

impl PathWarp {
    /// The rail, measured. `None` for a path with no length, which is not a rail.
    ///
    /// The whole warp is built here, alignment included, so the live edit session
    /// and the layout agree where along the rail the text starts. `width` is the
    /// shaped content width — see [`bend`].
    fn of(
        path: &BezPath,
        flip: bool,
        offset: f64,
        baseline: f64,
        align: TextAlign,
        width: f64,
    ) -> Option<Self> {
        let mut segs: Vec<(PathSeg, f64, f64)> = Vec::new();
        let mut len = 0.0;
        for seg in path.segments() {
            let l = seg.arclen(RAIL_ACCURACY);
            // A zero-length segment has no direction and would make the binary search ambiguous.
            if l > 0.0 {
                segs.push((seg, len, l));
                len += l;
            }
        }
        // A closed rail wraps, so its offset is reduced to one lap before it is
        // scaled: a huge offset times the length would overflow to NaN glyphs.
        // An open rail lands nothing past either end, so two laps beyond the
        // text's own length suffice and move no glyph that lands.
        let closed = matches!(path.elements().last(), Some(PathEl::ClosePath));
        let laps = match len > 0.0 {
            true => (2.0 + width.abs() / len).min(1e12),
            false => 2.0,
        };
        let offset = match closed {
            true if offset.is_finite() => offset.rem_euclid(1.0),
            _ => offset.clamp(-laps, laps),
        };
        // `shape` skips alignment on a rail, so it is applied here; `Justify` acts as `Start`.
        let start = offset * len
            + match align {
                TextAlign::Center => (len - width) * 0.5,
                TextAlign::End | TextAlign::Right => len - width,
                TextAlign::Start | TextAlign::Left | TextAlign::Justify => 0.0,
            };
        (!segs.is_empty()).then_some(PathWarp {
            segs,
            len,
            start,
            baseline,
            // The last element, not any `ClosePath`: a multi-subpath rail where only
            // the first closes is not a loop.
            closed: matches!(path.elements().last(), Some(PathEl::ClosePath)),
            flip,
        })
    }

    /// The rail measured and nothing on it — no text, alignment or baseline.
    ///
    /// For purely geometric questions, such as the Text tool's click asking how far
    /// along a point is before any text exists.
    pub fn bare(path: &BezPath) -> Option<Self> {
        Self::of(path, false, 0.0, 0.0, TextAlign::Start, 0.0)
    }

    /// The point on the rail where the type starts — where a canvas puts the slide
    /// handle: the curve at flat `x = 0`, not the first glyph's origin. `None` when
    /// the text begins off the end of an open rail.
    pub fn start_point(&self) -> Option<Point> {
        self.place(0.0, self.baseline).map(|(p, _)| p)
    }

    /// The rail's own bounding box — where the layer is when nothing lands on it.
    pub fn bounds(&self) -> Rect {
        self.segs
            .iter()
            .map(|(s, _, _)| s.bounding_box())
            .reduce(|a, b| a.union(b))
            .unwrap_or_default()
    }

    /// Whether the rail closes on itself, so a stored offset can be normalised into
    /// one lap.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The rail's total length — the measure a line is broken against instead of
    /// the box's width.
    pub fn length(&self) -> f64 {
        self.len
    }

    /// Where flat `(x, y)` lands, and the rail's direction there in radians.
    ///
    /// `(x, y)` is ordinary text-local space, not baseline-relative. `None` when `x`
    /// runs off either end; the caller turns that into [`TextLayout::truncated`].
    pub fn place(&self, x: f64, y: f64) -> Option<(Point, f64)> {
        if !self.fits(x) {
            return None;
        }
        let (seg, t) = self.at(self.start + x);
        let d = self.direction(&seg, t);
        // y-down: the quarter turn taking `(1, 0)` to `(0, 1)`; the wrong sign mirrors the text.
        let n = Vec2::new(-d.y, d.x);
        Some((seg.eval(t) + n * (y - self.baseline), d.atan2()))
    }

    /// Whether flat `x` is somewhere the text may go.
    ///
    /// An open rail drops a glyph whose arc length `start + x` leaves it; a closed
    /// rail wraps, so only text longer than the whole loop outruns it. The closed
    /// bound is `|x|`, not `0..=len`: the box sweep hands `s − start`, negative
    /// before the text begins.
    fn fits(&self, x: f64) -> bool {
        match self.closed {
            true => x.abs() <= self.len,
            false => (0.0..=self.len).contains(&(self.start + x)),
        }
    }

    /// The segment holding arc length `along`, and the parameter within it.
    ///
    /// The flip is applied here so both directions of the map agree which end is which.
    fn at(&self, along: f64) -> (PathSeg, f64) {
        // A closed rail wraps.
        let along = match self.closed {
            true => along.rem_euclid(self.len),
            false => along,
        };
        let s = if self.flip { self.len - along } else { along };
        let i = self
            .segs
            .partition_point(|(_, at, _)| *at <= s)
            .saturating_sub(1);
        let (seg, at, l) = self.segs[i];
        (seg, seg.inv_arclen((s - at).clamp(0.0, l), RAIL_ACCURACY))
    }

    /// The unit direction the *text* runs in at `t` on `seg` — both halves of the
    /// flip, from one sign (see [`Self::flip`]).
    fn direction(&self, seg: &PathSeg, t: f64) -> Vec2 {
        let d = crate::geometry::unit_tangent_at(seg, t);
        if self.flip { -d } else { d }
    }

    /// The inverse of [`Self::place`]: the text-local `(x, y)` that lands nearest
    /// to `p`. The arc length is `subsegment(0..t).arclen()`, not `t × len`.
    /// Unclamped in `x` on purpose; `Cursor::from_point` clamps to the last cluster.
    pub fn nearest(&self, p: Point) -> (f64, f64) {
        let mut best = (f64::MAX, 0.0, self.segs[0].0, 0.0);
        for (seg, at, _) in &self.segs {
            let n = seg.nearest(p, RAIL_ACCURACY);
            if n.distance_sq < best.0 {
                best = (n.distance_sq, *at, *seg, n.t);
            }
        }
        let (_, at, seg, t) = best;
        let s = at + seg.subsegment(0.0..t).arclen(RAIL_ACCURACY);
        let along = if self.flip { self.len - s } else { s };
        // Signed across the rail in the direction `place` offsets by, so the two are inverses.
        let d = self.direction(&seg, t);
        let across = (p - seg.eval(t)).dot(Vec2::new(-d.y, d.x));
        (along - self.start, across + self.baseline)
    }

    /// `x` moved by whole laps of a closed rail into the half-turn nearest the
    /// text's own start.
    ///
    /// [`Self::nearest`] deliberately does not: a caret wants the answer near the
    /// text it is placed in, while an offset for a fresh node wants the plain
    /// distance round the rail, or a half-way click would write `−50%`.
    pub fn shortest_way_round(&self, x: f64) -> f64 {
        match self.closed {
            true => x - (x / self.len).round() * self.len,
            false => x,
        }
    }

    /// A text-local rectangle as **convex quads** following the rail.
    ///
    /// Several quads, because a band on a curve is concave and
    /// `egui::Shape::convex_polygon` misrenders a concave polygon. Empty where the
    /// rectangle is entirely off the end of the rail.
    pub fn warp_rect(&self, r: Rect) -> Vec<[Point; 4]> {
        let steps = (r.width() / RAIL_STEP).ceil().clamp(1.0, 512.0);
        let mut out = Vec::new();
        for i in 0..(steps as usize) {
            let (a, b) = (
                r.x0 + r.width() * (i as f64) / steps,
                r.x0 + r.width() * ((i + 1) as f64) / steps,
            );
            let corners = [(a, r.y0), (b, r.y0), (b, r.y1), (a, r.y1)];
            let mut quad = [Point::ZERO; 4];
            let mut ok = true;
            for (slot, (x, y)) in quad.iter_mut().zip(corners) {
                match self.place(x, y) {
                    Some((p, _)) => *slot = p,
                    None => ok = false,
                }
            }
            if ok {
                out.push(quad);
            }
        }
        out
    }

    /// `path` resampled and mapped onto the rail — for geometry that runs along the
    /// line. Subpaths break wherever the geometry leaves the rail.
    pub fn warp(&self, path: &BezPath) -> BezPath {
        let mut out = BezPath::new();
        let mut cur = Point::ZERO;
        let mut sub_start = Point::ZERO;
        // A mapped point may be `None`, so this cannot be inferred from a `MoveTo`.
        let mut open = false;
        let emit = |p: Point, out: &mut BezPath, open: &mut bool| match self.place(p.x, p.y) {
            Some((q, _)) if *open => out.line_to(q),
            Some((q, _)) => {
                out.move_to(q);
                *open = true;
            }
            None => *open = false,
        };
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    open = false;
                    cur = p;
                    sub_start = p;
                    emit(p, &mut out, &mut open);
                }
                PathEl::ClosePath => {
                    resample(cur, sub_start, &mut |p| emit(p, &mut out, &mut open));
                    if open {
                        out.close_path();
                        open = false;
                    }
                    cur = sub_start;
                }
                _ => {
                    let seg = match *el {
                        PathEl::LineTo(p) => PathSeg::Line(kurbo::Line::new(cur, p)),
                        PathEl::QuadTo(a, p) => PathSeg::Quad(kurbo::QuadBez::new(cur, a, p)),
                        PathEl::CurveTo(a, b, p) => {
                            PathSeg::Cubic(kurbo::CubicBez::new(cur, a, b, p))
                        }
                        _ => unreachable!("MoveTo and ClosePath are handled above"),
                    };
                    // By length rather than curvature (`RAIL_STEP`), capped as
                    // `bend` is: a huge letter spacing makes a band ~10²⁰ long.
                    let steps = (seg.arclen(RAIL_ACCURACY) / RAIL_STEP)
                        .ceil()
                        .clamp(1.0, MAX_SEGMENT_STEPS);
                    for i in 1..=(steps as usize) {
                        emit(seg.eval(i as f64 / steps), &mut out, &mut open);
                    }
                    cur = seg.end();
                }
            }
        }
        out
    }
}

/// A straight run from `a` to `b`, resampled by length. The `ClosePath` half of
/// [`PathWarp::warp`], which has no explicit segment to subdivide.
fn resample(a: Point, b: Point, emit: &mut impl FnMut(Point)) {
    let steps = ((b - a).hypot() / RAIL_STEP)
        .ceil()
        .clamp(1.0, MAX_SEGMENT_STEPS);
    for i in 1..=(steps as usize) {
        emit(a.lerp(b, i as f64 / steps));
    }
}

/// The warp a node's parts and its shaping ask for, or `None` for flat type.
///
/// Shared by [`extract()`] and [`TextEdit`], which answers pointers against the same
/// bend without building a `TextLayout`. The baseline is the first line's.
pub(super) fn warp_for(parts: TextRef<'_>, shaped: &Shaped) -> Option<PathWarp> {
    let line = shaped.layout.lines().next()?;
    PathWarp::of(
        parts.on_path?,
        parts.on_path_flip,
        parts.on_path_offset,
        shaped
            .ymap
            .to_local_on_line(f64::from(line.metrics().baseline), 0),
        parts.paragraph.align,
        f64::from(shaped.layout.width()),
    )
}

/// Bend a finished flat layout onto its rail.
///
/// A pass over the output rather than a mode inside the shaper: everything computes
/// in flat space, then the whole plane is mapped. The `width` passed to
/// [`PathWarp::of`] is the shaped content width, not `layout.size`.
pub(super) fn bend(layout: &mut TextLayout, warp: PathWarp) {
    // Each glyph is placed by its own midpoint (SVG's rule): rotating about the left
    // edge fans wide glyphs outward on a tight curve. `GlyphRun` carries no advances
    // (§15 D489), so one is read from the next glyph on the same line, across run
    // boundaries; the last glyph of a line borrows its predecessor's. The same-line
    // test matters: under right or centre alignment the next line's first `x` can
    // exceed this line's last.
    let flat: Vec<(usize, usize, Glyph)> = layout
        .runs
        .iter()
        .enumerate()
        .flat_map(|(r, run)| run.glyphs.iter().enumerate().map(move |(g, s)| (r, g, *s)))
        .collect();
    let mut advances: Vec<Vec<f64>> = layout
        .runs
        .iter()
        .map(|run| vec![0.0; run.glyphs.len()])
        .collect();
    let mut last = 0.0_f64;
    for (k, (r, g, this)) in flat.iter().enumerate() {
        let next = flat
            .get(k + 1)
            .filter(|(_, _, n)| n.x > this.x && (n.y - this.y).abs() < 1e-4);
        let a = match next {
            Some((_, _, n)) => f64::from(n.x - this.x),
            None => last,
        };
        last = a;
        advances[*r][*g] = a;
    }

    let before: usize = layout.runs.iter().map(|r| r.glyphs.len()).sum();
    for (run, advances) in layout.runs.iter_mut().zip(&advances) {
        run.glyphs = run
            .glyphs
            .iter()
            .zip(advances)
            .filter_map(|(g, &adv)| {
                let flat = f64::from(g.x);
                let (p, angle) = warp.place(flat + adv * 0.5, f64::from(g.y))?;
                let origin = p - Vec2::from_angle(angle) * (adv * 0.5);
                Some(Glyph {
                    id: g.id,
                    x: origin.x as f32,
                    y: origin.y as f32,
                    rot: angle as f32,
                })
            })
            .collect();
    }
    let after: usize = layout.runs.iter().map(|r| r.glyphs.len()).sum();
    layout.runs.retain(|r| !r.glyphs.is_empty());
    // Text that outran the rail is truncated, reported by the same field.
    layout.truncated |= after < before;

    // The box is the whole rail swept end to end with the flat box's two verticals
    // carried along it; a box over the glyphs would move as the string is typed.
    let top = layout.origin.y;
    let bottom = layout.origin.y + layout.size.height;
    // Swept in arc length so `warp.start` (alignment) stays out of the box.
    let mut bbox: Option<Rect> = None;
    let sample = |s: f64, bbox: &mut Option<Rect>| {
        for v in [top, bottom] {
            if let Some((p, _)) = warp.place(s - warp.start, v) {
                *bbox = Some(match *bbox {
                    Some(b) => b.union_pt(p),
                    None => Rect::from_points(p, p),
                });
            }
        }
    };
    // Behind [`SKETCH`]: every segment is sampled at both ends (cusps), nudged inward
    // because `place` resolves a corner to one segment; inside a segment the step
    // follows curvature, `h = sqrt(8·BOX_SAG/κ)`.
    let reach = (top - warp.baseline)
        .abs()
        .max((bottom - warp.baseline).abs());
    let want: Vec<f64> = warp
        .segs
        .iter()
        .map(|(seg, _, slen)| {
            let kappa = [0.0, 0.25, 0.5, 0.75, 1.0]
                .into_iter()
                .map(|t| curvature_at(seg, t).abs())
                .fold(0.0_f64, f64::max);
            // Offsetting toward the centre of curvature takes a radius `ρ` to `ρ − v`.
            let kappa = kappa / (1.0 - (kappa * reach).min(0.5));
            let h = match kappa > 0.0 {
                true => (8.0 * BOX_SAG / kappa).sqrt(),
                false => f64::INFINITY,
            };
            (slen / h).ceil().max(1.0)
        })
        .collect();
    let total: f64 = want.iter().sum();
    let budget = match total > 4096.0 {
        true => 4096.0 / total,
        false => 1.0,
    };
    if SKETCH {
        for ((_, s0, slen), want) in warp.segs.iter().zip(&want) {
            let n = (want * budget).ceil().max(1.0);
            // Mirrored under the flip (`PathWarp::at`), so `s0` is the segment's end
            // there; read the wrong way, the nudges land in the next segment
            // (`a_flipped_rails_box_clears_the_rail_on_every_side`).
            let a0 = match warp.flip {
                true => warp.len - s0 - slen,
                false => *s0,
            };
            for i in 0..(n as usize) {
                sample(a0 + slen * (i as f64) / n, &mut bbox);
            }
            // Both ends nudged inward, so the result is independent of traversal.
            sample(a0 + slen * 1e-9, &mut bbox);
            sample(a0 + slen * (1.0 - 1e-9), &mut bbox);
        }
        sample(warp.len, &mut bbox);
    } else {
        let steps = (warp.len / RAIL_STEP).ceil().clamp(1.0, 4096.0);
        for i in 0..=(steps as usize) {
            sample(warp.len * (i as f64) / steps, &mut bbox);
        }
    }
    // Floating point can leave a too-short rail unsampled; fall back to the rail's
    // own box, since a node with no box has no handles.
    let b = bbox.unwrap_or_else(|| warp.bounds());
    layout.origin = b.origin().to_vec2();
    layout.size = b.size();
    layout.untrimmed = b.size();
    layout.baselines.clear();
    layout.warp = Some(warp);
}

#[cfg(test)]
mod rail_session_tests {
    //! A live edit session on type that is set along a path; its own module because
    //! every fixture needs a rail on the parts.

    use super::*;
    use crate::typography::TextAlign;

    /// A rail from `(0, 0)` running right, `len` long, so a point's `x` is its
    /// distance along the curve and its `y` its distance across.
    fn straight(len: f64) -> BezPath {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((len, 0.0));
        p
    }

    /// A band ~10²⁰ long, as a huge letter spacing makes, warps in a bounded
    /// number of samples instead of a loop that never ends.
    /// flip: `warp` without `MAX_SEGMENT_STEPS` → the test does not return.
    #[test]
    fn a_band_of_any_length_warps_in_bounded_samples() {
        let warp = PathWarp::of(&straight(100.0), false, 0.0, 0.0, TextAlign::Start, 10.0)
            .expect("a rail");
        let band = Rect::new(0.0, -1.0, 1e20, 1.0).to_path(0.1);
        let out = warp.warp(&band);
        assert!(
            out.elements().len() <= 4 * 4096 + 16,
            "{}",
            out.elements().len()
        );
    }

    /// A huge offset on a closed rail warps as its remainder within one lap, every
    /// point finite.
    /// flip: `PathWarp::of` scaling the offset unreduced → fails at "finite".
    #[test]
    fn a_huge_offset_on_a_closed_rail_wraps() {
        let mut square = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
        if !matches!(square.elements().last(), Some(PathEl::ClosePath)) {
            square.close_path();
        }
        let band = Rect::new(0.0, -1.0, 10.0, 1.0).to_path(0.1);
        let warped = |offset: f64| {
            PathWarp::of(&square, false, offset, 0.0, TextAlign::Start, 10.0)
                .expect("a rail")
                .warp(&band)
        };
        let huge = warped(1e307);
        let points: Vec<Point> = huge
            .elements()
            .iter()
            .filter_map(|e| e.end_point())
            .collect();
        assert!(points.iter().all(|p| p.is_finite()), "finite");
        assert_eq!(huge, warped(0.0), "1e307 laps is a whole number of them");
    }

    /// An open rail's offset is held only past where it could move a landing
    /// glyph: text three laps long at −2.5 laps lands its x 260 at arc 10, as
    /// the SVG export's `startOffset` places it; a huge offset stays finite.
    /// flip: `PathWarp::of` clamping an open rail's offset to ±2 → fails at "arc 10".
    #[test]
    fn an_open_rails_offset_moves_no_landing_glyph() {
        let warp = PathWarp::of(&straight(100.0), false, -2.5, 0.0, TextAlign::Start, 300.0)
            .expect("a rail");
        let (p, _) = warp.place(260.0, 0.0).expect("it lands");
        assert!((p.x - 10.0).abs() < 1e-6, "arc 10: {p:?}");
        let far = PathWarp::of(
            &straight(100.0),
            false,
            -1e300,
            0.0,
            TextAlign::Start,
            300.0,
        )
        .expect("a rail");
        assert!(far.start.is_finite(), "finite");
    }

    /// The centre of the first quad a caret draws as.
    fn caret_at(e: &TextEdit) -> Point {
        let q = e.caret_quads(1.0);
        let c = q.first().expect("a caret is drawn");
        (c.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / 4.0).to_point()
    }

    fn railed(content: &str, rail: BezPath, align: TextAlign) -> TextEdit {
        railed_at(content, rail, align, 0.0)
    }

    /// `railed` with an `on_path_offset`, the fraction of the rail the type starts at.
    fn railed_at(content: &str, rail: BezPath, align: TextAlign, offset: f64) -> TextEdit {
        let paragraph = ParagraphStyle {
            align,
            ..ParagraphStyle::default()
        };
        TextEdit::new(
            content,
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.2)),
                    ..TextStyle::default()
                },
                paragraph,
                on_path: Some(rail),
                on_path_offset: offset,
                ..TextParts::default()
            },
        )
    }

    /// The caret is drawn where the bent ink is, not at parley's flat position;
    /// asserted against the glyphs rather than a hand-derived coordinate.
    #[test]
    fn the_caret_sits_on_the_bent_ink() {
        // `TextEdit::new` leaves the caret at the end of the content.
        let e = railed("Hamburgefonstiv", straight(600.0), TextAlign::Center);
        let layout = e.text_layout();
        let last = layout
            .runs
            .last()
            .and_then(|r| r.glyphs.last())
            .expect("the fixture shapes");
        let mid = caret_at(&e);

        assert!(
            (mid.x - f64::from(last.x)).abs() < 25.0,
            "the caret is beside the last glyph, not at the flat position: caret \
             {mid:?}, last glyph ({}, {})",
            last.x,
            last.y
        );
        assert!(
            (mid.y - f64::from(last.y)).abs() < layout.line_height,
            "and on the same line of it: caret {mid:?}, last glyph ({}, {})",
            last.x,
            last.y
        );
    }

    /// Clicking the bent ink puts the caret in the character under the pointer,
    /// round-tripped through the caret's own drawn position so both directions are
    /// tested together.
    #[test]
    fn clicking_bent_ink_lands_on_the_character_under_it() {
        for at in [1_usize, 5, 9, 14] {
            let mut e = railed("Hamburgefonstiv", straight(600.0), TextAlign::Center);
            while e.selected_range().start > at {
                e.move_left(false, false);
            }
            let want = e.selected_range().start;
            assert_eq!(want, at, "the fixture must reach the byte it names");
            let mid = caret_at(&e);
            e.click(mid);
            assert_eq!(
                e.selected_range().start,
                want,
                "clicking the caret's own drawn position must not move it (byte {want})"
            );
        }
    }

    /// A flat session is the control: `caret_quads` on ordinary type is the four
    /// corners of `caret_rect`, so a warp is never built for a node with no rail.
    #[test]
    fn a_flat_session_gets_exactly_its_own_rectangle() {
        let e = TextEdit::new(
            "hello",
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    ..TextStyle::default()
                },
                ..TextParts::default()
            },
        );
        let r = e.caret_rect(2.0);
        let quads = e.caret_quads(2.0);
        assert_eq!(quads.len(), 1, "one quad for flat type");
        assert_eq!(
            quads[0],
            [
                Point::new(r.x0, r.y0),
                Point::new(r.x1, r.y0),
                Point::new(r.x1, r.y1),
                Point::new(r.x0, r.y1),
            ]
        );
    }

    /// A click past the wrap point of a closed rail lands under the pointer, not at
    /// character 0 (`shortest_way_round` normalises the negative arc length). The
    /// non-zero `on_path_offset` moves the wrap point into the middle of the text.
    ///
    /// flip: `shortest_way_round` reduced to `x` → fails at the `"D"` click (caret 0 against 3)
    #[test]
    fn clicking_bent_ink_on_a_closed_rail_lands_on_the_character_under_it() {
        let rail = kurbo::Circle::new((0.0, 0.0), 120.0).to_path(0.01);
        assert!(
            matches!(rail.elements().last(), Some(PathEl::ClosePath)),
            "the fixture must be a closed rail, which is what `PathWarp::of` reads"
        );

        let content = "ABCDEFGH";
        let mut e = railed_at(content, rail, TextAlign::Start, 0.95);
        let origins: Vec<Point> = e
            .text_layout()
            .runs
            .iter()
            .flat_map(|r| r.glyphs.iter())
            .map(|g| Point::new(f64::from(g.x), f64::from(g.y)))
            .collect();
        assert_eq!(
            origins.len(),
            content.len(),
            "fixture: one glyph per letter, so a glyph index is a byte index"
        );

        for (byte, origin) in origins.iter().enumerate() {
            e.click(*origin);
            assert_eq!(
                e.selected_range().start,
                byte,
                "clicking the ink of {:?} puts the caret in it, not at 0 \
                 (glyph origin {origin:?})",
                &content[byte..=byte]
            );
        }
    }
}
