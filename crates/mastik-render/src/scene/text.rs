//! Type: glyph runs, and greeked bars at level of detail. A decoration band's
//! outline is core's (`mastik_core::text::decoration_path`).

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
