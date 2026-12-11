//! Skip-ink: breaking an underline band around the glyph ink it would cross, like
//! CSS `text-decoration-skip-ink: auto` ([`skip_ink()`]).

use super::*;

/// The clearance a broken band leaves either side of the ink it steps around, as a
/// multiple of the band's thickness (see [`skip_ink()`]).
const SKIP_CLEARANCE: f64 = 1.0;

/// How short a fragment of rule has to be to count as dirt rather than underline,
/// as a share of the band's thickness (see [`absorb_specks`]).
const SKIP_SPECK: f64 = 0.5;

/// Flattening tolerance for the glyph outlines [`skip_ink()`] measures, in
/// text-local units. Coarser than the render boundary's `TOLERANCE`: the result is
/// an x-interval widened by a thickness each side.
const SKIP_TOLERANCE: f64 = 0.125;

#[cfg(test)]
thread_local! {
    /// How many placed glyphs [`raw_crossings`] has tested against a band on
    /// this thread, so a test can pin that each band reads only its neighbours.
    pub(super) static GLYPHS_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Break each underline band around the glyph ink it would otherwise cross, like
/// CSS `text-decoration-skip-ink: auto`. Underlines only: [`extract()`] passes the
/// indices of the bands that skip. The gaps are x-intervals cached in the layout, so
/// no boolean subtract runs uncached on the frame path.
pub(super) fn skip_ink(runs: &[GlyphRun], decorations: &mut [DecorationInk], underlines: &[usize]) {
    if underlines.is_empty() {
        return;
    }
    // The bands' vertical reach, so a whole run can be rejected without outlining it.
    let mut reach = (f64::INFINITY, f64::NEG_INFINITY);
    for &i in underlines {
        let (top, bottom) = ink_extent(&decorations[i]);
        reach = (reach.0.min(top), reach.1.max(bottom));
    }

    // The distinct glyph inks, and one entry per drawn glyph pointing into them.
    // `sigs` is the (face, instance, size) per run; an index keeps the memo key exact.
    let mut inks: Vec<GlyphInk> = Vec::new();
    let mut sigs: Vec<(*const u8, u32, u32, &[i16])> = Vec::new();
    let mut memo: rustc_hash::FxHashMap<(usize, u32), usize> = Default::default();
    let mut placed: Vec<(usize, f64, f64)> = Vec::new();
    let mut path = BezPath::new();
    for run in runs {
        let Some(first) = run.glyphs.first() else {
            continue;
        };
        // Ink stays within two ems of the baseline in any sane face; past that a gap is lost.
        let span = f64::from(run.font_size) * 2.0;
        let y = f64::from(first.y);
        if y + span <= reach.0 || y - span >= reach.1 {
            continue;
        }
        let Some(face) = RunFace::of(run) else {
            continue;
        };
        // The blob's address stands for the face: `FontData` is a shared handle.
        let sig = (
            run.font.data.as_ref().as_ptr(),
            run.font.index,
            run.font_size.to_bits(),
            run.coords.as_slice(),
        );
        let at = sigs.iter().position(|s| *s == sig).unwrap_or_else(|| {
            sigs.push(sig);
            sigs.len() - 1
        });
        for g in &run.glyphs {
            let next = inks.len();
            let ink = *memo.entry((at, g.id)).or_insert(next);
            if ink == next {
                path.truncate(0);
                // Upright: `skip_ink` runs before `bend`, so every `rot` is still zero.
                face.draw(g.id, 0.0, 0.0, 0.0, &mut path);
                inks.push(GlyphInk::of(&path));
            }
            placed.push((ink, f64::from(g.x), f64::from(g.y)));
        }
    }
    if placed.is_empty() {
        return;
    }
    // By placed left edge, so each band reads only the glyphs that can reach it:
    // a text of many short underlined runs would otherwise test every band
    // against every glyph.
    let left = |&(i, dx, _): &(usize, f64, f64)| inks[i].bounds.x0 + dx;
    placed.sort_by(|a, b| left(a).total_cmp(&left(b)));
    let widest = inks
        .iter()
        .map(|g| g.bounds.width())
        .filter(|w| w.is_finite())
        .fold(0.0, f64::max);
    for &i in underlines {
        let band = decorations[i].band;
        let from = placed.partition_point(|p| left(p) < band.x0 - widest);
        let to = placed.partition_point(|p| left(p) < band.x1);
        let gaps = crossings(&inks, &placed[from..to.max(from)], &decorations[i]);
        decorations[i].gaps = gaps;
    }
}

/// One glyph's flattened ink in glyph-local space — the outline with the pen at the
/// origin, so placing it is an addition and one ink serves every occurrence.
pub(super) struct GlyphInk {
    /// Flattened edges as `[x0, y0, x1, y1]`, y already mirrored.
    edges: Vec<[f64; 4]>,
    /// The box those edges cover, so a band rejects a glyph on four comparisons.
    /// Empty for a glyph with no ink, in the form that fails every overlap test.
    bounds: Rect,
}

impl GlyphInk {
    fn of(path: &BezPath) -> Self {
        let mut edges = Vec::new();
        flatten_edges(path, &mut edges);
        let bounds = edges.iter().fold(
            Rect::new(
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ),
            |b, &[ax, ay, bx, by]| {
                Rect::new(
                    b.x0.min(ax).min(bx),
                    b.y0.min(ay).min(by),
                    b.x1.max(ax).max(bx),
                    b.y1.max(ay).max(by),
                )
            },
        );
        Self { edges, bounds }
    }
}

/// The band's true vertical extent — what the render boundary paints: the band
/// itself, except a wavy ribbon, whose ink reaches `1.5t` from the centre. The one
/// number core borrows from the render boundary;
/// `scene::tests::a_wavy_ribbon_stays_inside_the_reach_core_assumes` pins the pair.
fn ink_extent(ink: &DecorationInk) -> (f64, f64) {
    let t = ink.band.height();
    match ink.style {
        LineStyle::Wavy => {
            let mid = ink.band.center().y;
            (mid - t * 1.5, mid + t * 1.5)
        }
        _ => (ink.band.y0, ink.band.y1),
    }
}

/// Every flattened edge of `path` as `[x0, y0, x1, y1]`, appended to `out`.
///
/// The closing edge is emitted by hand: `kurbo::flatten` passes `ClosePath` through,
/// and in a glyph that edge is often a stem's flat side.
pub(super) fn flatten_edges(path: &BezPath, out: &mut Vec<[f64; 4]>) {
    let mut start = Point::ZERO;
    let mut last = Point::ZERO;
    kurbo::flatten(path, SKIP_TOLERANCE, |el| match el {
        PathEl::MoveTo(p) => {
            start = p;
            last = p;
        }
        PathEl::LineTo(p) => {
            out.push([last.x, last.y, p.x, p.y]);
            last = p;
        }
        PathEl::ClosePath => {
            out.push([last.x, last.y, start.x, start.y]);
            last = start;
        }
        // `flatten`'s output is polylines by construction.
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
}

/// Where the band is interrupted, clearance included, so `scene::kept_spans` is a
/// plain complement. Structure is decided first with no clearance, and only then
/// does [`give_air`] widen gaps, or the drawing pops at some size. A band with no
/// qualifying fragment keeps its widest. Clearance is horizontal only: vertical
/// padding would break the rule under every `o`.
pub(super) fn crossings(
    inks: &[GlyphInk],
    placed: &[(usize, f64, f64)],
    ink: &DecorationInk,
) -> Vec<(f64, f64)> {
    let t = ink.band.height();
    if t <= 0.0 || ink.band.width() <= 0.0 {
        return Vec::new();
    }
    let (bare, letters) = raw_crossings(inks, placed, ink, 0.0);
    let structure = absorb_specks(&bare, ink.band, t, &letters);
    if fragments(&structure, ink.band).is_empty() {
        // Keep the widest raw fragment, or nothing if the ink covers the band end to end.
        return match fragments(&bare, ink.band)
            .into_iter()
            .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
        {
            Some(widest) => complement(&[widest], ink.band),
            None => bare,
        };
    }
    give_air(&structure, ink.band, t * SKIP_CLEARANCE, t)
}

/// Grow every gap by up to `clear` on each side, taking only what the bar it eats
/// into can spare above `floor`.
///
/// Air second makes the drawing continuous: a marginal bar stops getting air instead
/// of ceasing to exist. A bar with two gaps beside it gives each at most half of its
/// spare; a bar against the band's edge spends it all on its one gap.
fn give_air(gaps: &[(f64, f64)], band: Rect, clear: f64, floor: f64) -> Vec<(f64, f64)> {
    if clear <= 0.0 || gaps.is_empty() {
        return gaps.to_vec();
    }
    let mut segs: Vec<(bool, f64, f64)> = Vec::with_capacity(gaps.len() * 2 + 1);
    let mut x = band.x0;
    for &(a, b) in gaps {
        if a > x {
            segs.push((false, x, a));
        }
        segs.push((true, a, b));
        x = b;
    }
    if x < band.x1 {
        segs.push((false, x, band.x1));
    }
    let eat: Vec<f64> = segs
        .iter()
        .map(|&(is_gap, a, b)| {
            if is_gap {
                return 0.0;
            }
            let spare = (b - a - floor).max(0.0);
            let sides = usize::from(a > band.x0) + usize::from(b < band.x1);
            match sides {
                0 => 0.0,
                n => clear.min(spare / n as f64),
            }
        })
        .collect();
    segs.iter()
        .enumerate()
        .filter(|(_, s)| s.0)
        .map(|(i, &(_, a, b))| {
            let left = i.checked_sub(1).map_or(0.0, |j| eat[j]);
            let right = segs.get(i + 1).map_or(0.0, |_| eat[i + 1]);
            ((a - left).max(band.x0), (b + right).min(band.x1))
        })
        .collect()
}

/// What [`raw_crossings`] answers: the x-spans of the band that glyph ink crosses,
/// and the x-box of every letter that crossed it, as `(x0, x1)` intervals.
type Crossings = (Vec<(f64, f64)>, Vec<(f64, f64)>);

/// One crossing, widened by the clearance and clamped to the band — `None` if
/// nothing of it lands inside.
fn widened(x0: f64, x1: f64, band: Rect, clear: f64) -> Option<(f64, f64)> {
    let (a, b) = ((x0 - clear).max(band.x0), (x1 + clear).min(band.x1));
    (b > a).then_some((a, b))
}

/// The clearance-widened, merged x-spans of `ink`'s band that glyph ink crosses,
/// and the placed x-box of every letter that contributed one.
///
/// The boxes tell a fragment of rule showing through a hole inside a letter from one
/// in the bearing beside it ([`absorb_specks`]).
///
/// Three scanlines give the filled ink and every edge's x-extent catches thin
/// features between the rows. Edge extents alone are wrong: a vertical edge has zero
/// x-extent, so a stem wider than `2 · clear` would be struck through
/// (`tests::a_bold_stem_is_one_gap_and_not_two`).
fn raw_crossings(
    inks: &[GlyphInk],
    placed: &[(usize, f64, f64)],
    ink: &DecorationInk,
    clear: f64,
) -> Crossings {
    let band = ink.band;
    let (top, bottom) = ink_extent(ink);
    let mut letters: Vec<(f64, f64)> = Vec::new();
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut hits: Vec<f64> = Vec::new();
    for &(i, dx, dy) in placed {
        #[cfg(test)]
        GLYPHS_TESTED.with(|n| n.set(n.get() + 1));
        let glyph = &inks[i];
        let (gx0, gy0) = (glyph.bounds.x0 + dx, glyph.bounds.y0 + dy);
        let (gx1, gy1) = (glyph.bounds.x1 + dx, glyph.bounds.y1 + dy);
        if gy1 <= top || gy0 >= bottom || gx1 + clear <= band.x0 || gx0 - clear >= band.x1 {
            continue;
        }
        let before = spans.len();
        for row in [top, (top + bottom) * 0.5, bottom] {
            hits.clear();
            for &[ex, ey, fx, fy] in &glyph.edges {
                let (ax, ay, bx, by) = (ex + dx, ey + dy, fx + dx, fy + dy);
                // Half-open in y, so a shared vertex counts once and a closed contour crosses evenly.
                if (ay <= row) == (by <= row) {
                    continue;
                }
                hits.push(ax + (bx - ax) * (row - ay) / (by - ay));
            }
            hits.sort_by(f64::total_cmp);
            for pair in hits.as_chunks::<2>().0 {
                if let Some(s) = widened(pair[0], pair[1], band, clear) {
                    spans.push(s);
                }
            }
        }
        for &[ex, ey, fx, fy] in &glyph.edges {
            let (ax, ay, bx, by) = (ex + dx, ey + dy, fx + dx, fy + dy);
            let (ymin, ymax) = if ay <= by { (ay, by) } else { (by, ay) };
            // Strict, so ink that merely touches the band's edge does not break it.
            if ymax <= top || ymin >= bottom {
                continue;
            }
            // The x extent of the part of this edge inside the band's rows.
            let (x0, x1) = if (by - ay).abs() <= f64::EPSILON {
                (ax.min(bx), ax.max(bx))
            } else {
                let at = |y: f64| ax + (bx - ax) * ((y - ay) / (by - ay)).clamp(0.0, 1.0);
                let (p, q) = (at(top), at(bottom));
                (p.min(q), p.max(q))
            };
            if let Some(s) = widened(x0, x1, band, clear) {
                spans.push(s);
            }
        }
        // Only a letter that actually broke the band.
        if spans.len() > before {
            letters.push((gx0, gx1));
        }
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut gaps: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
    for (x0, x1) in spans {
        match gaps.last_mut() {
            Some(last) if x0 <= last.1 => last.1 = last.1.max(x1),
            _ => gaps.push((x0, x1)),
        }
    }
    (gaps, letters)
}

/// What is left of `band` once `gaps` are taken out of it — the complement
/// `scene::kept_spans` takes. `gaps` must be sorted and non-overlapping, as the
/// merge at the end of [`raw_crossings`] guarantees.
pub(super) fn fragments(gaps: &[(f64, f64)], band: Rect) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(gaps.len() + 1);
    let mut x = band.x0;
    for &(a, b) in gaps {
        if a > x {
            out.push((x, a.min(band.x1)));
        }
        x = x.max(b);
    }
    if x < band.x1 {
        out.push((x, band.x1));
    }
    out
}

/// The gaps that leave exactly `keep` showing — [`fragments`] the other way round.
fn complement(keep: &[(f64, f64)], band: Rect) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(keep.len() + 1);
    let mut x = band.x0;
    for &(a, b) in keep {
        if a > x {
            out.push((x, a));
        }
        x = b;
    }
    if x < band.x1 {
        out.push((x, band.x1));
    }
    out
}

/// `gaps`, grown to swallow every fragment of rule that is not a rule:
///
/// 1. A fragment inside one letter's ink box is a hole in the letter (the band
///    showing through a `g`'s loop), whatever its width.
/// 2. A fragment shorter than [`SKIP_SPECK`] of the band's thickness is too short to
///    read, such as what a clamp leaves when a word opens with a descender.
///
/// The share is a half because real bearings run `0.75t` to `1.23t` and dirt sits at
/// `0.07t` to `0.19t`; a whole thickness flipped an underlined Inter `g` in and out.
/// Applying this before clearance is what stops the pop (see [`give_air`]).
fn absorb_specks(
    gaps: &[(f64, f64)],
    band: Rect,
    thickness: f64,
    letters: &[(f64, f64)],
) -> Vec<(f64, f64)> {
    let least = thickness * SKIP_SPECK;
    let mut keep = fragments(gaps, band);
    keep.retain(|&(a, b)| b - a >= least && !letters.iter().any(|&(l, r)| a >= l && b <= r));
    complement(&keep, band)
}
