//! Glyph outlines: a laid-out node's glyphs as one filled [`BezPath`], and the
//! per-run skrifa face ([`RunFace`]) the outline and the skip-ink pass draw from.

use super::*;

/// The filled outline of a laid-out text node's glyphs, in the node's own
/// text-local space — the path a text stroke is drawn along and clipped against.
///
/// Built from the cached [`TextLayout`] at the render boundary, only for a node with
/// a visible stroke. Every contour comes back closed, forced if the face did not say so:
/// `geometry::stroke_align_applies` needs a clip with an interior (§15 D145).
pub fn outline(layout: &TextLayout) -> BezPath {
    outline_of(&layout.runs)
}

/// [`outline()`] with the layout's decoration bands ([`decoration_path`]), warped
/// onto a rail as its glyphs are: every shape the text draws, as *Convert to path*
/// keeps it. Each band is wound as the glyphs' outer contours are, so a
/// strikethrough over a letter fills under the non-zero rule rather than cutting it.
pub fn outline_with_decorations(layout: &TextLayout) -> BezPath {
    let mut out = outline(layout);
    let sign = kurbo::Shape::area(&out).signum();
    for ink in &layout.decorations {
        add_band(layout, ink, sign, &mut out);
    }
    out
}

/// [`outline_with_decorations`] split by the ink each part draws in: a run's or a
/// band's own colour, `None` for the node's paint, that first and the colours in
/// order of first appearance.
/// Each part is wound on its own, as the whole is.
pub fn outline_by_ink(layout: &TextLayout) -> Vec<(Option<Color>, BezPath)> {
    let mut parts: Vec<(Option<Color>, BezPath)> = Vec::new();
    let part = |parts: &mut Vec<(Option<Color>, BezPath)>, color: Option<Color>| {
        match parts.iter().position(|(c, _)| *c == color) {
            Some(i) => i,
            None => {
                parts.push((color, BezPath::new()));
                parts.len() - 1
            }
        }
    };
    for run in &layout.runs {
        let i = part(&mut parts, run.color);
        append_run_outline(run, &mut parts[i].1);
    }
    let signs: Vec<f64> = parts
        .iter()
        .map(|(_, p)| kurbo::Shape::area(p).signum())
        .collect();
    for ink in &layout.decorations {
        let i = part(&mut parts, ink.color);
        let sign = signs.get(i).copied().unwrap_or(0.0);
        add_band(layout, ink, sign, &mut parts[i].1);
    }
    parts.retain(|(_, p)| !p.elements().is_empty());
    parts.sort_by_key(|(c, _)| c.is_some());
    parts
}

/// One decoration band, warped onto the layout's rail, appended to `out` wound
/// as glyphs whose area has sign `sign` are.
fn add_band(layout: &TextLayout, ink: &DecorationInk, sign: f64, out: &mut BezPath) {
    let band = decoration_path(ink);
    let band = match &layout.warp {
        Some(warp) => warp.warp(&band),
        None => band,
    };
    let band = match kurbo::Shape::area(&band).signum() == -sign && sign != 0.0 {
        true => band.reverse_subpaths(),
        false => band,
    };
    out.extend(band.iter());
}

/// [`outline()`] of `runs` alone, some of a layout's.
pub fn outline_of<'a>(runs: impl IntoIterator<Item = &'a GlyphRun>) -> BezPath {
    let mut out = BezPath::new();
    for run in runs {
        append_run_outline(run, &mut out);
    }
    out
}

/// One run's glyphs as an outline — [`outline()`] for a single run.
///
/// For a bent run under a positional brush: a gradient or image is authored in
/// node-local space, and a bent glyph drawn under its own transform would restart
/// the gradient at every letter. A solid brush keeps the cheaper glyph path.
pub fn run_outline(run: &GlyphRun) -> BezPath {
    let mut out = BezPath::new();
    append_run_outline(run, &mut out);
    out
}

/// One run's glyphs, each drawn where it sits.
pub(super) fn append_run_outline(run: &GlyphRun, out: &mut BezPath) {
    let Some(face) = RunFace::of(run) else {
        return;
    };
    for g in &run.glyphs {
        face.draw(g.id, f64::from(g.x), f64::from(g.y), f64::from(g.rot), out);
    }
}

/// Collects one glyph's outline into a shared [`BezPath`], baseline-mirrored and
/// translated to the caller's glyph origin.
///
/// `down` guards kurbo's assertion that a path starts with a `MoveTo`, and tells
/// [`RunFace::draw`] whether a contour is left to close.
struct Pen<'a> {
    out: &'a mut BezPath,
    dx: f64,
    dy: f64,
    /// `(cos, sin)` of the glyph's rotation, precomputed because [`Self::at`] runs
    /// per control point; `(1.0, 0.0)` keeps flat type on plain arithmetic.
    rot: (f64, f64),
    down: bool,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Point {
        // Mirror about the baseline first; rotating a y-up point then mirroring turns it the wrong way.
        let (x, y) = (f64::from(x), -f64::from(y));
        let (c, s) = self.rot;
        if s == 0.0 && c == 1.0 {
            return Point::new(self.dx + x, self.dy + y);
        }
        Point::new(self.dx + x * c - y * s, self.dy + x * s + y * c)
    }
}

impl skrifa::outline::OutlinePen for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.out.move_to(p);
        self.down = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        if self.down {
            self.out.line_to(p);
        } else {
            self.out.move_to(p);
            self.down = true;
        }
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, p) = (self.at(cx, cy), self.at(x, y));
        if self.down {
            self.out.quad_to(c, p);
        } else {
            self.out.move_to(p);
            self.down = true;
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (c0, c1, p) = (self.at(cx0, cy0), self.at(cx1, cy1), self.at(x, y));
        if self.down {
            self.out.curve_to(c0, c1, p);
        } else {
            self.out.move_to(p);
            self.down = true;
        }
    }

    fn close(&mut self) {
        if self.down {
            self.out.close_path();
            self.down = false;
        }
    }
}

/// The skrifa side of one [`GlyphRun`] — the face, instance and size, resolved once
/// per run. Shared by [`append_run_outline`] and [`skip_ink()`].
pub(super) struct RunFace<'a> {
    pub(super) glyphs: skrifa::outline::OutlineGlyphCollection<'a>,
    pub(super) coords: Vec<skrifa::instance::NormalizedCoord>,
    pub(super) size: skrifa::instance::Size,
}

impl<'a> RunFace<'a> {
    pub(super) fn of(run: &'a GlyphRun) -> Option<Self> {
        use skrifa::MetadataProvider as _;
        let font = skrifa::FontRef::from_index(run.font.data.as_ref(), run.font.index).ok()?;
        Some(Self {
            glyphs: font.outline_glyphs(),
            // Already normalized F2Dot14 bits: a re-wrap, not a conversion.
            coords: run
                .coords
                .iter()
                .map(|c| skrifa::instance::NormalizedCoord::from_bits(*c))
                .collect(),
            size: skrifa::instance::Size::new(run.font_size),
        })
    }

    /// Append glyph `id`'s outline to `out`, with its origin at `(dx, dy)` and
    /// turned `rot` radians about that origin — [`Glyph`]'s own three numbers.
    pub(super) fn draw(&self, id: u32, dx: f64, dy: f64, rot: f64, out: &mut BezPath) {
        let Some(glyph) = self.glyphs.get(skrifa::GlyphId::new(id)) else {
            return;
        };
        // The pen borrows `out`, so whether a contour is still open is carried out of the block.
        let open = {
            let mut pen = Pen {
                out,
                dx,
                dy,
                rot: if rot == 0.0 {
                    (1.0, 0.0)
                } else {
                    (rot.cos(), rot.sin())
                },
                down: false,
            };
            // A fresh `DrawSettings` per glyph because `draw` consumes it.
            let settings =
                skrifa::outline::DrawSettings::unhinted(self.size, self.coords.as_slice());
            let _ = glyph.draw(settings, &mut pen);
            pen.down
        };
        if open && !matches!(out.elements().last(), Some(PathEl::ClosePath)) {
            out.close_path();
        }
    }

    /// Glyph `id`'s outline box with its origin at zero, or `None` for a glyph
    /// that draws nothing (a space).
    pub(super) fn outline_box(&self, id: u32) -> Option<Rect> {
        let mut path = BezPath::new();
        self.draw(id, 0.0, 0.0, 0.0, &mut path);
        (!path.is_empty()).then(|| path.bounding_box())
    }
}
