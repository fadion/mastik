//! Type: glyph runs, greeked bars at level of detail, and decoration bands.

use super::*;

/// One glyph run, in one brush.
///
/// Unrotated type is one [`ScenePainter::draw_text`]; a bent run is one call per
/// glyph under its own transform, since `draw_text` carries one transform per run.
/// A per-glyph transform moves the brush with the glyph, so a bent run under
/// anything but a solid is filled as an outline (`text::run_outline`) instead, or
/// every letter would restart the gradient.
pub(super) fn draw_run(
    painter: &mut impl ScenePainter,
    world: Affine,
    run: &mastik_core::text::GlyphRun,
    brush: &Brush,
    framing: Option<Framing>,
) {
    if run.glyphs.iter().any(|g| g.rot != 0.0) && !matches!(brush, Brush::Solid(_)) {
        // Non-zero, the font's convention; even-odd would fill every `o`'s counter.
        painter.fill_path(
            world,
            &mastik_core::text::run_outline(run),
            brush,
            framing,
            ClipRule::NonZero,
        );
        return;
    }
    if run.glyphs.iter().all(|g| g.rot == 0.0) {
        painter.draw_text(
            world,
            &TextRun {
                font: &run.font,
                font_size: run.font_size,
                coords: &run.coords,
                brush,
                framing,
                glyphs: &run.glyphs,
            },
        );
        return;
    }
    for g in &run.glyphs {
        // The placement moves into the transform: a rotation applies *about* the
        // glyph's origin, or it would swing around the node's.
        let at = world
            * Affine::translate((f64::from(g.x), f64::from(g.y)))
            * Affine::rotate(f64::from(g.rot));
        let one = [mastik_core::text::Glyph {
            id: g.id,
            x: 0.0,
            y: 0.0,
            rot: 0.0,
        }];
        painter.draw_text(
            at,
            &TextRun {
                font: &run.font,
                font_size: run.font_size,
                coords: &run.coords,
                brush,
                framing,
                glyphs: &one,
            },
        );
    }
}

/// The font size, in device pixels, under which a level-of-detail walk draws a
/// run as bars: type that small cannot be read, and its glyphs are the costliest
/// ink a zoomed-out page holds.
const GREEK_BELOW: f64 = 4.0;

/// `run` as bars when it is set under [`GREEK_BELOW`] device pixels at `stretch`
/// device pixels per local unit, or `None` when it is drawn as glyphs: always for
/// type on a path and for rotated glyphs.
///
/// One bar per span of glyphs on one baseline, over the band from 0.15 to 0.45 of
/// the font size above it: about the ink a line of lowercase lays down, so the
/// line keeps its colour, length and weight. The last glyph's advance is not
/// stored and is taken as half the font size.
pub(super) fn greeked(
    run: &mastik_core::text::GlyphRun,
    stretch: f64,
    layout: &TextLayout,
) -> Option<BezPath> {
    let size = f64::from(run.font_size);
    // Asked this way round so a `NaN` scale draws glyphs.
    let small = size * stretch < GREEK_BELOW;
    if !small || layout.warp.is_some() || run.glyphs.iter().any(|g| g.rot != 0.0) {
        return None;
    }
    let mut bars = BezPath::new();
    let mut bar = |x0: f64, x1: f64, y: f64| {
        let r = Rect::new(x0, y - 0.45 * size, x1 + 0.5 * size, y - 0.15 * size);
        bars.extend(r.path_elements(TOLERANCE));
    };
    // The span being gathered: its left edge, its last glyph and its baseline.
    let mut open: Option<(f64, f64, f64)> = None;
    for g in &run.glyphs {
        let (x, y) = (f64::from(g.x), f64::from(g.y));
        open = match open {
            Some((x0, last, at)) if at == y && x >= last => Some((x0, x, at)),
            Some((x0, last, at)) => {
                bar(x0, last, at);
                Some((x, x, y))
            }
            None => Some((x, x, y)),
        };
    }
    if let Some((x0, last, at)) = open {
        bar(x0, last, at);
    }
    Some(bars)
}

/// The share of a greeked bar's alpha that real type lays down: glyphs at these
/// sizes ink about 0.7 of the bar's area, so a bar at full alpha reads as type
/// set much bolder than it is.
const GREEK_INK: f32 = 0.7;

/// `brush` at [`GREEK_INK`] of its alpha, for a greeked run's bars.
pub(super) fn greek_ink(brush: &Brush) -> Brush {
    let mut out = brush.clone();
    match &mut out {
        Brush::Solid(c) => *c = c.multiply_alpha(GREEK_INK),
        Brush::Gradient(g) => g.opacity *= GREEK_INK,
        Brush::Image(i) => i.sampler.alpha *= GREEK_INK,
        Brush::Pattern(p) => p.opacity *= GREEK_INK,
        Brush::Mesh(m) => m.opacity *= GREEK_INK,
    }
    out
}

/// The filled outline of one decoration band, in the text node's local space.
///
/// Built here (parley draws no decoration) and filled rather than stroked, so all
/// four styles share one path (§6.3). Periods are multiples of the thickness.
/// Skip-ink is interval arithmetic on `DecorationInk::gaps`: dash and dot runs are
/// generated over the whole band then clipped, and the ribbon's phase is the
/// band's, so the rhythm survives a gap. Public for the SVG writer's outlined text.
pub fn decoration_path(ink: &mastik_core::DecorationInk) -> BezPath {
    use mastik_core::LineStyle;
    let band = ink.band;
    let t = band.height();
    if t <= 0.0 || band.width() <= 0.0 {
        return BezPath::new();
    }
    let kept = kept_spans(band, &ink.gaps);
    match ink.style {
        LineStyle::Solid => bars(band, &kept),
        LineStyle::Dashed => bars(band, &overlap(&dash_spans(band, t * 3.0, t * 2.0), &kept)),
        LineStyle::Dotted => bars(band, &overlap(&dash_spans(band, t, t), &kept)),
        LineStyle::Wavy => {
            let mut path = BezPath::new();
            for &(x0, x1) in &kept {
                wave(band, x0, x1, &mut path);
            }
            path
        }
    }
}

/// What is left of `band`'s width once the skipped spans are removed.
///
/// `gaps` arrives sorted and merged (core's `crossings`). A plain complement:
/// fragment width and gap air are decided once, in `mastik_core::text::crossings`.
fn kept_spans(band: Rect, gaps: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if gaps.is_empty() {
        return vec![(band.x0, band.x1)];
    }
    let mut kept = Vec::with_capacity(gaps.len() + 1);
    let mut x = band.x0;
    for &(a, b) in gaps {
        if a > x {
            kept.push((x, a.min(band.x1)));
        }
        x = x.max(b);
    }
    if x < band.x1 {
        kept.push((x, band.x1));
    }
    kept
}

/// The overlap of two sorted, non-overlapping span lists.
fn overlap(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let lo = a[i].0.max(b[j].0);
        let hi = a[i].1.min(b[j].1);
        if hi > lo {
            out.push((lo, hi));
        }
        // Retire whichever span ends first; the other may still meet the next one.
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// One band-height rectangle per span.
fn bars(band: Rect, spans: &[(f64, f64)]) -> BezPath {
    let mut path = BezPath::new();
    for &(x0, x1) in spans {
        path.extend(
            Rect::new(x0, band.y0, x1, band.y1)
                .to_path(TOLERANCE)
                .iter(),
        );
    }
    path
}

/// The most marks [`dash_spans`] lays along one band, as `wave` caps its steps.
const MAX_DASHES: f64 = 4096.0;

/// `on`-long marks separated by `off`-long gaps, filling `band` from its left
/// edge. The final mark is clipped to the band rather than overhanging it. Past
/// [`MAX_DASHES`] marks the band is drawn solid: a thickness from a file or an
/// agent may be any positive size, a mark that small reads as a tint anyway, and
/// one rectangle a mark would otherwise allocate without bound.
fn dash_spans(band: Rect, on: f64, off: f64) -> Vec<(f64, f64)> {
    let period = on + off;
    if period <= 0.0 || band.width() / period > MAX_DASHES {
        return vec![(band.x0, band.x1)];
    }
    let mut spans = Vec::new();
    let mut x = band.x0;
    while x < band.x1 {
        spans.push((x, (x + on).min(band.x1)));
        x += period;
    }
    spans
}

/// The most samples a wavy ribbon takes along one run: some 49,000 thicknesses
/// at eight a wave, beyond which it is drawn as a bar.
const MAX_WAVE_STEPS: usize = 1 << 16;

/// A sine ribbon along `from..to` of `band`, appended to `path`: a polyline offset
/// half a thickness each way. One wavelength is six thicknesses, amplitude one.
///
/// The phase is measured from `band.x0`, not `from`, so the ribbon stays in step
/// across gaps. Its reach is `1.5t` from the band's middle, the number
/// `text::ink_extent` in core measures gaps against;
/// `tests::a_wavy_ribbon_stays_inside_the_reach_core_assumes` keeps them in step.
/// Plain backticks, not a link: the target is in a `#[cfg(test)]` module.
fn wave(band: Rect, from: f64, to: f64, path: &mut BezPath) {
    let t = band.height();
    let width = to - from;
    if width <= 0.0 {
        return;
    }
    let wavelength = t * 6.0;
    let amplitude = t;
    let mid = band.center().y;
    // Eight samples a wave however long the run; past what a ribbon is worth
    // drawing point by point the waves are too fine to see, and it is a bar.
    let wanted = (width / (wavelength / 8.0)).ceil();
    if wanted.is_nan() || wanted > MAX_WAVE_STEPS as f64 {
        path.extend(Rect::new(from, mid - t * 0.5, to, mid + t * 0.5).path_elements(0.1));
        return;
    }
    let steps = (wanted as usize).max(4);
    let dx = width / steps as f64;
    let at = |i: usize| {
        let x = from + dx * i as f64;
        let phase = (x - band.x0) / wavelength * std::f64::consts::TAU;
        (x, mid + phase.sin() * amplitude)
    };
    let (x0, y0) = at(0);
    path.move_to((x0, y0 - t * 0.5));
    for i in 1..=steps {
        let (x, y) = at(i);
        path.line_to((x, y - t * 0.5));
    }
    for i in (0..=steps).rev() {
        let (x, y) = at(i);
        path.line_to((x, y + t * 0.5));
    }
    path.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- decoration bands and skip-ink -------------------------------------

    /// A dotted band far thinner than it is long is one solid bar, not a mark
    /// per period: 1e-6 thick over 1,000 would be 5×10⁸ rectangles.
    /// flip: `dash_spans` without its `MAX_DASHES` term → fails at "solid".
    #[test]
    fn a_hairline_dotted_band_is_drawn_solid_not_per_dot() {
        let band = Rect::new(0.0, 0.0, 1000.0, 0.01);
        assert_eq!(dash_spans(band, 0.01, 0.01), [(0.0, 1000.0)], "solid");
        let ordinary = Rect::new(0.0, 0.0, 100.0, 2.0);
        assert_eq!(dash_spans(ordinary, 2.0, 2.0).len(), 25, "control: dotted");
    }

    /// A band 100 long and 2 thick, middle at y 11: dash period 10, wavelength 12.
    fn band(style: mastik_core::LineStyle, gaps: Vec<(f64, f64)>) -> mastik_core::DecorationInk {
        mastik_core::DecorationInk {
            band: Rect::new(0.0, 10.0, 100.0, 12.0),
            style,
            color: None,
            gaps,
        }
    }

    /// The x range of every subpath in a path of axis-aligned rectangles, in order.
    fn bars_of(path: &BezPath) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for el in path {
            let p = match el {
                PathEl::MoveTo(p) => {
                    out.push((p.x, p.x));
                    continue;
                }
                PathEl::LineTo(p) => p,
                _ => continue,
            };
            if let Some(last) = out.last_mut() {
                last.0 = last.0.min(p.x);
                last.1 = last.1.max(p.x);
            }
        }
        out
    }

    /// A gap is a hole in the band, not a shortened band.
    ///
    /// flip: `kept_spans` returns the whole band → fails at the two-bars length.
    #[test]
    fn a_skipped_span_leaves_a_hole_in_a_solid_band() {
        let ink = band(mastik_core::LineStyle::Solid, vec![(40.0, 60.0)]);
        let bars = bars_of(&decoration_path(&ink));
        assert_eq!(bars.len(), 2, "a hole makes two bars: {bars:?}");
        assert_eq!(bars[0], (0.0, 40.0));
        assert_eq!(bars[1], (60.0, 100.0));
        // A band with nothing in its way is whole.
        let whole = bars_of(&decoration_path(&band(
            mastik_core::LineStyle::Solid,
            vec![],
        )));
        assert_eq!(whole, vec![(0.0, 100.0)]);
    }

    /// A sliver fragment is drawn: whether it is worth drawing is core's call
    /// (`mastik_core::text::crossings`, §15 D356), so this pins the boundary.
    ///
    /// flip: a width `retain` in `kept_spans` → fails at the `(18.0, 19.5)` bar.
    #[test]
    fn a_sliver_is_drawn_because_the_judgement_is_cores() {
        let ink = band(
            mastik_core::LineStyle::Solid,
            vec![(10.0, 18.0), (19.5, 30.0), (33.0, 90.0)],
        );
        let bars = bars_of(&decoration_path(&ink));
        assert_eq!(
            bars,
            vec![(0.0, 10.0), (18.0, 19.5), (30.0, 33.0), (90.0, 100.0)],
            "every gap is a hole and every hole's complement is a bar: {bars:?}"
        );
    }

    /// The dash phase belongs to the band, not the fragment: a dash `20..26` cut by
    /// a gap `13..22` resumes as `22..26`, not a fresh dash at the gap's edge.
    ///
    /// flip: generate `dash_spans` per kept fragment → fails at the `22..26` bar
    /// (the right edge; the left is the gap boundary either way).
    #[test]
    fn a_dashed_band_keeps_the_bands_phase_across_a_gap() {
        let ink = band(mastik_core::LineStyle::Dashed, vec![(13.0, 22.0)]);
        let bars = bars_of(&decoration_path(&ink));
        assert!(
            bars.contains(&(10.0, 13.0)),
            "the dash the gap opens into is cut at the gap: {bars:?}"
        );
        assert!(
            bars.contains(&(22.0, 26.0)),
            "and the one it closes in resumes on the band's grid, not the gap's: \
             {bars:?}"
        );
        // The fixture is a dash run at all: 6 on, 4 off, ten periods.
        assert!(
            bars.contains(&(0.0, 6.0)) && bars.contains(&(90.0, 96.0)),
            "{bars:?}"
        );
    }

    /// The wave's phase belongs to the band too: a fragment starting at x 3 begins
    /// a quarter wavelength in, at the crest (upper edge 12).
    ///
    /// flip: measure the phase from `from` in `wave` → fails at the y 12 assertion
    /// (y comes back 10).
    #[test]
    fn a_wavy_band_keeps_the_bands_phase_across_a_gap() {
        let ink = band(mastik_core::LineStyle::Wavy, vec![(0.0, 3.0)]);
        let path = decoration_path(&ink);
        let Some(PathEl::MoveTo(start)) = path.elements().first().copied() else {
            panic!("a ribbon starts with a move: {:?}", path.elements().first());
        };
        assert!(
            (start.x - 3.0).abs() < 1e-9,
            "the fragment starts where the gap ended: {start:?}"
        );
        assert!(
            (start.y - 12.0).abs() < 0.01,
            "a quarter wavelength in is the crest, so the upper edge is 12: {start:?}"
        );
    }

    /// A wavy ribbon reaches exactly 1.5 thicknesses either side of the band's
    /// middle, the number `mastik_core::text`'s `ink_extent` cuts gaps against;
    /// tight in both directions.
    #[test]
    fn a_wavy_ribbon_stays_inside_the_reach_core_assumes() {
        let ink = band(mastik_core::LineStyle::Wavy, vec![]);
        let bounds = decoration_path(&ink).bounding_box();
        let (mid, t) = (ink.band.center().y, ink.band.height());
        assert!(
            (bounds.y0 - (mid - 1.5 * t)).abs() < 0.05
                && (bounds.y1 - (mid + 1.5 * t)).abs() < 0.05,
            "the ribbon must reach 1.5 thicknesses either side of {mid} at t {t}, \
             and no further: {bounds:?}"
        );
    }

    /// A long wavy run keeps eight samples a wave, and one past any count worth
    /// drawing is a bar.
    ///
    /// flip: `wave` capping its steps at 4,096 again → fails at "a long run".
    #[test]
    fn a_long_wavy_run_keeps_its_waves() {
        let points = |band: Rect| {
            let mut path = BezPath::new();
            wave(band, band.x0, band.x1, &mut path);
            path.elements().len()
        };
        // 13,000 thicknesses at eight samples a six-thickness wave, both edges.
        let samples = (13_000.0_f64 / 0.75).ceil() as usize + 1;
        assert!(
            points(Rect::new(0.0, 0.0, 13_000.0, 1.0)) >= 2 * samples,
            "a long run"
        );
        assert_eq!(
            points(Rect::new(0.0, 0.0, 1000.0, 1e-6)),
            Rect::ZERO.path_elements(0.1).count(),
            "a bar"
        );
    }
}
