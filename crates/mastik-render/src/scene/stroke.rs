//! A layer's fills and strokes: stroke alignment built from a doubled centred
//! stroke, per-side, profiled and dashed strokes, and wide-stroke expansion.

use super::*;

pub(super) fn paint_shape<P: ScenePainter>(
    doc: &Document,
    painted: &Painted<'_>,
    world: Affine,
    painter: &mut P,
) {
    // A frame's fills, behind its children. Its strokes paint over the children
    // and outside the clip, which only `paint_node` can do, so a frame cannot fall
    // through to the generic tail. This loop is the tail's; if one grows a rule the
    // other must.
    if let NodeKind::Artboard { size, .. } = painted.kind {
        let frame = Rect::new(0.0, 0.0, size.width, size.height);
        // The rounded outline, the same one the children are clipped to.
        let path = geometry::local_path(painted.kind).unwrap_or_else(|| frame.to_path(TOLERANCE));
        for fill in painted.paint.fills.iter().filter(|f| f.visible) {
            let framing = framing_of(doc, &*painter, fill.brush.drawn(), || frame);
            fill_or_placeholder(
                painter,
                world,
                &path,
                fill.brush.drawn(),
                framing,
                ClipRule::NonZero,
            );
        }
        return;
    }

    // Text: draw the glyph runs `Resolved` already shaped (§5.9; never shape during
    // the walk), one pass per visible fill.
    if let NodeKind::Text { .. } = painted.kind {
        let Some(layout) = painted.text else { return };
        // The fill and stroke inks are already through the folded filters; a
        // colour the layout carries goes through them here.
        let recolour = |c| Brush::Solid(through(c, &painted.filters).0);
        let fallback = recolour(mastik_core::peniko::Color::BLACK);
        let inked = painted.paint.strokes.iter().any(|s| s.visible);
        let mut inks: Vec<&Brush> = painted
            .paint
            .fills
            .iter()
            .filter(|f| f.visible)
            .map(|f| f.brush.drawn())
            .collect();
        // Black only for a node with no ink at all: outlined type has a stroke and
        // no fill and must stay hollow.
        if inks.is_empty() && !inked {
            inks.push(&fallback);
        }
        // Outlined type that is greeked fills its bars in its first stroke's ink.
        let stroke_one = painted
            .paint
            .strokes
            .iter()
            .find(|s| s.visible)
            .map(|s| [s.brush.drawn()]);
        // Which runs drew as bars, whose glyph outlines are then not stroked.
        let mut greeked_runs: Vec<bool> = Vec::with_capacity(layout.runs.len());
        // A run with its own colour draws once in it, else the node's whole fill
        // stack; paint order is per run (§15 D154).
        for run in &layout.runs {
            let bars = painted.detail.and_then(|s| greeked(run, s, layout));
            greeked_runs.push(bars.is_some());
            if !painted.runs.draws(run.color.is_some()) {
                continue;
            }
            let own: Option<Brush> = run.color.map(recolour);
            let own_one = own.as_ref().map(|b| [b]);
            let run_inks: &[&Brush] = match (&own_one, &bars, &stroke_one) {
                (Some(one), _, _) => one,
                (None, Some(_), Some(one)) if inks.is_empty() => one,
                _ => &inks,
            };
            for brush in run_inks {
                // The frame is the whole text box, not the run's advance.
                let framing = framing_of(doc, &*painter, brush, || layout.bounds());
                clipped(painter, world, framing, |p| match &bars {
                    Some(bars) => {
                        p.fill_path(world, bars, &greek_ink(brush), framing, ClipRule::NonZero)
                    }
                    None => draw_run(p, world, run, brush, framing),
                });
            }
        }
        // Type strokes along its glyph outlines (`mastik_core::text::outline`) in the
        // text box's frame; decoration bands are not stroked. A greeked run's
        // glyphs are left out: their bars stand for them, at the cost they avoid.
        if inked && greeked_runs.contains(&false) {
            let outline = mastik_core::text::outline_of(
                layout
                    .runs
                    .iter()
                    .zip(&greeked_runs)
                    .filter(|(_, g)| !**g)
                    .map(|(run, _)| run),
            );
            if !outline.is_empty() {
                paint_strokes(
                    doc,
                    painter,
                    world,
                    painted.base,
                    painted.kind,
                    &painted.paint,
                    &outline,
                    ClipRule::NonZero,
                    || layout.bounds(),
                    None,
                );
            }
        }
        // Decorations draw after the glyphs; an empty `gaps` (skip-ink off) paints
        // across descenders.
        let decorations = match painted.decorations {
            true => &layout.decorations[..],
            false => &[],
        };
        for ink in decorations
            .iter()
            .filter(|d| painted.runs.draws(d.color.is_some()))
        {
            let path = decoration_path(ink);
            // Built flat, then only the finished outline is warped (type on a path).
            let path = match &layout.warp {
                Some(warp) => warp.warp(&path),
                None => path,
            };
            // The decoration's colour, else the first ink (not one per fill, which
            // would double its opacity); black for outlined type.
            let own = ink.color.map(recolour);
            let brush = own.as_ref().or(inks.first().copied()).unwrap_or(&fallback);
            let framing = framing_of(doc, &*painter, brush, || layout.bounds());
            // Non-zero: the text node's own rule is read by its mask and hit test.
            clipped(painter, world, framing, |p| {
                p.fill_path(world, &path, brush, framing, ClipRule::NonZero)
            });
        }
        return;
    }

    // A boolean the arithmetic gave up on draws the missing-picture placeholder over
    // the operands' box (`boolean_placeholder`, which hit testing also asks),
    // instead of its own paint.
    if let Some(area) = painted.placeholder {
        paint_missing(painter, world, &area.to_path(TOLERANCE));
        return;
    }

    let path = match painted.path {
        Some(built) => std::borrow::Cow::Borrowed(built),
        None => match local_path(painted.kind) {
            Some(path) => std::borrow::Cow::Owned(path),
            None => return,
        },
    };

    // Fills then strokes, in list order (the lists are the z-order). A line has no
    // interior to fill. The image frame is this path's box, shared by both.
    let frame = || path.bounding_box();
    if !matches!(painted.kind, NodeKind::Line { .. }) {
        for fill in painted.paint.fills.iter().filter(|f| f.visible) {
            let framing = framing_of(doc, &*painter, fill.brush.drawn(), frame);
            fill_or_placeholder(
                painter,
                world,
                &path,
                fill.brush.drawn(),
                framing,
                painted.rule,
            );
        }
    }

    paint_strokes(
        doc,
        painter,
        world,
        painted.base,
        painted.kind,
        &painted.paint,
        &path,
        painted.rule,
        frame,
        painted.stroke_device,
    );
}

/// Draw every visible stroke of `paint` on `shape`, in list order, building
/// inside/outside alignment out of a centred stroke.
///
/// No 2D backend has stroke alignment, so: stroke at **twice** the width and clip
/// away the half not wanted. One clip per run of consecutive same-aligned strokes
/// (runs, not a sort: list order is the z-order, §5.3); the run's ring is padded
/// for its widest reach (see [`outer_bounds`]).
///
/// `shape` is both stroked and the clip's source, even for a per-side stroke.
/// Alignment applies only where the kind has an interior
/// (`geometry::stroke_align_applies`, asked of the kind since a side path is
/// open). `frame` is what an image brush is framed in: the shape's box, not the
/// ink's, and for outlined type the text box. `rule` is how `shape` decides its
/// interior, as its fill reads it. `device`, when given, snaps each centred
/// stroke's edges to device pixels ([`snapped_stroke`]). `base` is the walk's
/// world-to-device transform ([`Painted::base`]). Each centred stroke fills its
/// own markers just after its ink (`geometry::marker_ink`), in its own paint
/// framed as its ink is; an open outline is always centred.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_strokes<P: ScenePainter>(
    doc: &Document,
    painter: &mut P,
    world: Affine,
    base: Affine,
    kind: &NodeKind,
    paint: &Paint,
    shape: &BezPath,
    rule: ClipRule,
    frame: impl Fn() -> Rect,
    device: Option<(Affine, &Edges<'_>)>,
) {
    let frame = &frame;
    let visible: Vec<&Stroke> = paint
        .strokes
        .iter()
        .filter(|s| s.visible)
        .map(|s| &s.value)
        .collect();
    if visible.is_empty() {
        return;
    }
    let closed = geometry::stroke_align_applies(kind);
    let align_of = |s: &Stroke| if closed { s.align } else { StrokeAlign::Center };

    let mut at = 0usize;
    while at < visible.len() {
        let align = align_of(visible[at]);
        let mut end = at + 1;
        while end < visible.len() && align_of(visible[end]) == align {
            end += 1;
        }
        let run = &visible[at..end];
        at = end;

        if align == StrokeAlign::Center {
            for s in run {
                let framing = framing_of(doc, &*painter, s.brush.drawn(), frame);
                let heads = geometry::marker_ink(kind, shape, s.width, s.markers(), s.trim);
                // A snapped stroke is laid untrimmed, so one with heads or a
                // trim is not snapped.
                let snapped = device
                    .filter(|_| {
                        heads.is_none()
                            && s.trim.is_full()
                            && geometry::effective_sides(kind, s)
                                .per_side(s.width)
                                .is_none()
                    })
                    .and_then(|(d, edges)| snapped_stroke(shape, d, s, edges));
                match snapped {
                    Some(ink) => clipped(painter, world, framing, |p| {
                        p.fill_path(world, &ink, s.brush.drawn(), framing, ClipRule::NonZero)
                    }),
                    None => clipped(painter, world, framing, |p| {
                        lay_sides(p, (world, base), kind, s, shape, framing, false);
                        if let Some(heads) = &heads {
                            p.fill_path(world, heads, s.brush.drawn(), framing, ClipRule::NonZero);
                        }
                    }),
                }
            }
            continue;
        }
        // A non-zero path or glyph outline may cross itself, and a complement taken
        // even-odd counts the overlap as outside: the ink is drawn whole and the
        // shape's own fill erased from it instead. The other kinds never overlap
        // themselves and keep the one clip layer.
        if align == StrokeAlign::Outside
            && rule == ClipRule::NonZero
            && matches!(kind, NodeKind::Path { .. } | NodeKind::Text { .. })
        {
            painter.push_layer(world, None, ClipRule::NonZero, 1.0);
            for s in run {
                let framing = framing_of(doc, &*painter, s.brush.drawn(), frame);
                clipped(painter, world, framing, |p| {
                    lay_sides(p, (world, base), kind, s, shape, framing, true)
                });
            }
            painter.push_erase_layer();
            let opaque = Brush::Solid(mastik_core::peniko::Color::BLACK);
            painter.fill_path(world, shape, &opaque, None, ClipRule::NonZero);
            painter.pop_layer();
            painter.pop_layer();
            continue;
        }
        // "Everything but the shape": it plus a big rect, taken even-odd.
        let complement = (align == StrokeAlign::Outside).then(|| {
            let reach = run
                .iter()
                .map(|s| {
                    miter_reach(
                        geometry::effective_sides(kind, s).max_width(s.width),
                        s.miter_limit,
                    )
                })
                .fold(0.0, f64::max);
            let mut path = outer_bounds(shape, reach).to_path(TOLERANCE);
            path.extend(shape.iter());
            path
        });
        let clip_rule = match align {
            StrokeAlign::Outside => ClipRule::EvenOdd,
            _ => rule,
        };
        painter.push_layer(
            world,
            Some(complement.as_ref().unwrap_or(shape)),
            clip_rule,
            1.0,
        );
        for s in run {
            let framing = framing_of(doc, &*painter, s.brush.drawn(), frame);
            clipped(painter, world, framing, |p| {
                lay_sides(p, (world, base), kind, s, shape, framing, true)
            });
        }
        painter.pop_layer();
    }
}

/// One stroke's ink: the whole outline, or one open path per side it occupies.
///
/// `doubled` is the aligned construction's twice-width stroke. `at` is the node's
/// world transform and the walk's world-to-device base. The whole outline is cut
/// back under the stroke's heads that trim; the heads are the caller's.
fn lay_sides<P: ScenePainter>(
    painter: &mut P,
    at: (Affine, Affine),
    kind: &NodeKind,
    s: &Stroke,
    shape: &BezPath,
    framing: Option<Framing>,
    doubled: bool,
) {
    match geometry::effective_sides(kind, s).per_side(s.width) {
        None => {
            let laid = geometry::stroked_path(kind, shape, s.width, s.markers(), s.trim);
            match s.drawn_profile(kind) {
                Some(profile) => lay_profiled(painter, at, &laid, s, profile, framing, doubled),
                None => lay_dashed(painter, at, &laid, s, s.width, framing, doubled),
            }
        }
        Some(sides) => {
            for (side, width) in sides {
                let Some(edge) = geometry::side_path(kind, side) else {
                    continue;
                };
                lay_dashed(painter, at, &edge, s, width, framing, doubled);
            }
        }
    }
}

/// Lay `s`, whose width runs by `profile`, along `path`: no backend strokes a
/// varying width, so its ink (`mastik_core::profile::ink`) is filled, flattened
/// through `world` and the painter's [`ScenePainter::flatten_base`] so its facets
/// stay under a tenth of a device pixel at any zoom. Doubled under an inside or
/// outside alignment, as an even stroke is.
fn lay_profiled<P: ScenePainter>(
    painter: &mut P,
    (world, base): (Affine, Affine),
    path: &BezPath,
    s: &Stroke,
    profile: &mastik_core::profile::WidthProfile,
    framing: Option<Framing>,
    doubled: bool,
) {
    let dashes = geometry::resolved_dashes(s, s.width, path);
    let laid = mastik_core::profile::Laid {
        width: if doubled { s.width * 2.0 } else { s.width },
        profile,
        caps: s.caps(),
        join: s.join,
        miter_limit: s.miter_limit,
        dashes: &dashes,
        dash_offset: s.dash_offset,
    };
    let to_device = painter.flatten_base(base) * world;
    let tolerance = crate::tight_stroke::tolerance_through(to_device, TOLERANCE);
    let ink = mastik_core::profile::ink(path, &laid, tolerance);
    painter.fill_path(world, &ink, s.brush.drawn(), framing, ClipRule::NonZero);
}

/// Lay `s` along `path` at `width`, its dash pattern resolved against the path and
/// the **nominal** width, not the doubled one. A fitted pattern on a multi-subpath
/// path is laid subpath by subpath (`geometry::dash_fit_pieces`).
fn lay_dashed<P: ScenePainter>(
    painter: &mut P,
    at: (Affine, Affine),
    path: &BezPath,
    s: &Stroke,
    width: f64,
    framing: Option<Framing>,
    doubled: bool,
) {
    let laid = if doubled { width * 2.0 } else { width };
    let paint = |dashes: Vec<f64>| StrokePaint {
        brush: s.brush.drawn(),
        framing,
        width: laid,
        join: s.join,
        cap: s.caps().0,
        end_cap: s.caps().1,
        miter_limit: s.miter_limit,
        dashes,
        dash_offset: s.dash_offset,
    };
    match geometry::dash_fit_pieces(s, width, path, geometry::Dots::Substitute) {
        Some(pieces) => {
            for (sub, dashes) in pieces {
                lay_stroke(painter, at, &sub, &paint(dashes));
            }
        }
        None => {
            let dashes = geometry::resolved_dashes(s, width, path);
            lay_stroke(painter, at, path, &paint(dashes));
        }
    }
}

/// Lay a stroke's ink along `path`: normally by asking the backend to stroke it,
/// but for ink so wide that stroking comes out wrong, by expanding the outline and
/// filling the result.
///
/// A very wide stroke leaves a hole in its own ink: the inner offset of a closed
/// contour turns inside out and nets to winding zero, and `kurbo::stroke` inverts
/// in the same place as the backend. So the expansion is taken apart: keep the
/// outer contours, add the outline's own interior, wind all alike, fill non-zero.
///
/// Gated, since this gives up the backend's expander: the ink must be at least as
/// wide as the shape is thin, which fires before the bug starts, never after.
/// `node::MAX_STROKE_WIDTH` is 10 000, so such widths must work. Closed paths only
/// (read off the path: per-side strokes lie along open edges of a closed kind) and
/// solid strokes only (the plug would fill a dashed shape solid).
///
/// A solid stroke along an **open** curve tighter than half its width is filled as
/// the union of its pieces instead (`tight_stroke`): the backend folds the inner
/// edge there, and next to a cap a notch of ground shows through. Open only: a
/// closed outline's band covers its own folds, and glyphs and small rounded
/// corners under thick strokes would leave the backend's stroker for nothing. The
/// union is flattened through `world` and the painter's
/// [`ScenePainter::flatten_base`], so its facets stay under a tenth of a device
/// pixel at any zoom.
fn lay_stroke<P: ScenePainter>(
    painter: &mut P,
    (world, base): (Affine, Affine),
    path: &BezPath,
    paint: &StrokePaint<'_>,
) {
    let box_ = path.bounding_box();
    let closed = matches!(path.elements().last(), Some(kurbo::PathEl::ClosePath));
    if !closed || paint.width < box_.width().min(box_.height()) || !paint.dashes.is_empty() {
        if !closed
            && paint.dashes.is_empty()
            && crate::tight_stroke::bends_too_tight(path, paint.width)
        {
            let to_device = painter.flatten_base(base) * world;
            let tolerance = crate::tight_stroke::tolerance_through(to_device, TOLERANCE);
            let ink = crate::tight_stroke::union_outline(path, paint, tolerance);
            #[cfg(test)]
            super::tests::UNION_ELEMENTS.with(|n| n.set(n.get() + ink.elements().len()));
            painter.fill_path(world, &ink, paint.brush, paint.framing, ClipRule::NonZero);
            return;
        }
        painter.stroke_path(world, path, paint);
        return;
    }
    let style = kurbo::Stroke {
        width: paint.width,
        join: paint.join,
        miter_limit: paint.miter_limit,
        start_cap: paint.cap,
        end_cap: paint.end_cap,
        dash_pattern: paint.dashes.iter().copied().collect(),
        dash_offset: paint.dash_offset,
    };
    let expanded = kurbo::stroke(path, &style, &kurbo::StrokeOpts::default(), TOLERANCE);
    let mut ink = outermost_subpaths(&expanded);
    // Both halves are load-bearing: the outline's interior goes in, and every
    // contour is wound alike. The expansion alone reproduces the hole, and
    // flo_curves interior removal or union drops ink at some widths.
    ink.extend(path.iter());
    // Non-zero, not the node's rule: `wound_alike` arranged the winding so a
    // non-zero fill reads one solid band.
    let ink = wound_alike(&ink);
    painter.fill_path(world, &ink, paint.brush, paint.framing, ClipRule::NonZero);
}

/// `path` with every subpath another subpath's box swallows thrown away.
///
/// [`lay_stroke`] wants only an expansion's outer contours: a far-inset inner one
/// becomes a figure-eight with both windings, which [`wound_alike`] cannot
/// correct. Boxes are coarse and enough, since the contours are concentric.
fn outermost_subpaths(path: &BezPath) -> BezPath {
    let subs = geometry::subpaths(path);
    let boxes: Vec<Rect> = subs.iter().map(|s| s.bounding_box()).collect();
    let swallows = |big: &Rect, small: &Rect| {
        big.area() > small.area()
            && big.x0 <= small.x0
            && big.y0 <= small.y0
            && big.x1 >= small.x1
            && big.y1 >= small.y1
    };
    let mut out = BezPath::new();
    for (i, sub) in subs.iter().enumerate() {
        if !boxes
            .iter()
            .enumerate()
            .any(|(j, b)| j != i && swallows(b, &boxes[i]))
        {
            out.extend(sub.iter());
        }
    }
    out
}

/// `path`'s subpaths, every one wound positively, so a non-zero fill is the union
/// of the regions they enclose. It cannot express a hole.
fn wound_alike(path: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut sub = BezPath::new();
    // `Shape::area` is signed, so its sign *is* the direction.
    let flush = |sub: &mut BezPath, out: &mut BezPath| {
        if sub.elements().is_empty() {
            return;
        }
        if sub.area() < 0.0 {
            out.extend(sub.reverse_subpaths().iter());
        } else {
            out.extend(sub.iter());
        }
        *sub = BezPath::new();
    };
    for el in path.elements() {
        if matches!(el, kurbo::PathEl::MoveTo(_)) {
            flush(&mut sub, &mut out);
        }
        sub.push(*el);
    }
    flush(&mut sub, &mut out);
    out
}

/// How far past the outline a stroke of `width` reaches at a mitre: `width · limit`
/// from the vertex (the doubled stroke lays `width` either side of the flat).
pub(super) fn miter_reach(width: f64, miter_limit: f64) -> f64 {
    width * miter_limit.max(1.0)
}

/// A box containing `path` and any stroke on it, for the outside clip's outer
/// ring. `reach` (see [`miter_reach`]) is required: the ring must clear the
/// stroke, not the shape, or it bites chunks out of a wide outside stroke.
fn outer_bounds(path: &BezPath, reach: f64) -> Rect {
    let b = path.bounding_box();
    let pad = (b.width() + b.height()).max(1.0) + reach;
    b.inflate(pad, pad)
}

/// Local-space outline for a node kind. Defined in `mastik_core::geometry` so the
/// SVG writer clips aligned strokes against the exact path this walk strokes.
pub(super) fn local_path(kind: &NodeKind) -> Option<BezPath> {
    geometry::local_path(kind)
}

pub(super) fn intersects(a: Rect, b: Rect) -> bool {
    a.min_x() <= b.max_x()
        && a.max_x() >= b.min_x()
        && a.min_y() <= b.max_y()
        && a.max_y() >= b.min_y()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An outside stroke's clip ring encloses the widest mitre ink, not just the
    /// shape plus its own size.
    #[test]
    fn an_outside_clip_clears_the_widest_mitre_it_could_have_to() {
        let shape = Rect::new(0.0, 0.0, 142.0, 142.0).to_path(TOLERANCE);
        for (width, limit) in [
            (1.0, 4.0),
            (10.0, 4.0),
            (241.0, 4.0),
            (241.0, 1.0),
            (600.0, 8.0),
        ] {
            let reach = miter_reach(width, limit);
            let ring = outer_bounds(&shape, reach);
            let ink = shape.bounding_box().inflate(reach, reach);
            assert!(
                ring.contains(ink.origin()) && ring.contains(Point::new(ink.x1, ink.y1)),
                "width {width} limit {limit}: the ring {ring:?} has to enclose everything \
                 the stroke can paint ({ink:?}) or it clips its own ink"
            );
        }
    }

    /// The mitre allowance is `width · limit`, floored at `width` (kurbo ignores a
    /// limit below 1).
    #[test]
    fn the_mitre_allowance_is_the_limit_times_the_width() {
        assert_eq!(miter_reach(10.0, 4.0), 40.0);
        assert_eq!(miter_reach(10.0, 1.0), 10.0);
        assert_eq!(
            miter_reach(10.0, 0.25),
            10.0,
            "a limit under 1 cannot shrink it"
        );
    }
}
