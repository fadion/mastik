//! Pixel snapping: boxes and centred strokes rounded onto whole device pixels.

use super::*;

/// Whether axis-aligned boxes and centred strokes snap to whole device pixels
/// (see [`snapped_box_world`] and [`snapped_stroke`]).
const SNAP_BOXES_TO_DEVICE_PIXELS: bool = true;

/// World → device pixels, the transform both painters apply on top of the world
/// transform this walk hands them; it must stay in step with `cpu::CpuPainter::base`
/// and `gpu::GpuScenePainter::base`.
pub(crate) fn device_base(vp: &Viewport) -> Affine {
    let sx = vp.pixel_size.0 as f64 / vp.view.width();
    let sy = vp.pixel_size.1 as f64 / vp.view.height();
    Affine::scale_non_uniform(sx, sy) * Affine::translate((-vp.view.min_x(), -vp.view.min_y()))
}

/// `world`, adjusted so a local `size` box lands on whole device pixels.
///
/// Kills the seam between shapes sharing an edge: vello blends each path's partial
/// coverage independently, so a mid-pixel shared edge leaks the backdrop (the
/// "conflation artifact", vello issue #49; no antialiasing setting helps). Both
/// shapes round the edge to the same integer on one global grid, so they meet
/// exactly.
///
/// Only for a box whose device transform is a pure scale and translate; a rotated
/// or skewed shape is returned untouched (a mitigation, not a fix).
///
/// Displacement is under half a pixel except where the collapse floor fires (a box
/// thinner than a pixel keeps one), which also scales ink measured in the node's
/// own space. Rounding changes as the view pans, so edges step rather than glide.
pub(super) fn snapped_box_world(
    world: Affine,
    base: Affine,
    size: mastik_core::kurbo::Size,
) -> Affine {
    if !SNAP_BOXES_TO_DEVICE_PIXELS {
        return world;
    }
    let device = base * world;
    let [a, b, c, d, e, f] = device.as_coeffs();
    // Rotated, skewed or degenerate: nothing axis-aligned to round.
    const EPS: f64 = 1e-9;
    if b.abs() > EPS || c.abs() > EPS || a.abs() < EPS || d.abs() < EPS {
        return world;
    }
    // Round both edges, rebuild the scale from the span. A non-empty box must not
    // round away to nothing (a hairline would vanish), so a zero span keeps one
    // pixel in the axis's direction.
    let axis = |scale: f64, origin: f64, extent: f64| -> (f64, f64) {
        if extent.abs() < EPS {
            return (scale, origin);
        }
        let (near, far) = (origin, origin + scale * extent);
        let (rn, mut rf) = (snap_round(near), snap_round(far));
        if (rf - rn).abs() < 1.0 {
            rf = rn + (far - near).signum();
        }
        ((rf - rn) / extent, rn)
    };
    let (sa, se) = axis(a, e, size.width);
    let (sd, sf) = axis(d, f, size.height);
    // A box already on the grid keeps its exact transform: the matrix inverse below
    // perturbs it in the fourteenth decimal, which `assert_preview_matches_commit`
    // sees.
    if sa == a && sd == d && se == e && sf == f {
        return world;
    }
    // Back into world space: the painters re-apply `base`.
    base.inverse() * Affine::new([sa, b, c, sd, se, sf])
}

/// `v` rounded to a whole device pixel, a tie always up. A tie is decided past
/// the noise the view's origin leaves in a device coordinate, so a whole-pixel
/// pan rounds every edge as a fresh frame there does; `f64::round` let that
/// noise pick.
fn snap_round(v: f64) -> f64 {
    /// Far above the noise in a device coordinate, far below a visible distance.
    const TIE: f64 = 1e-7;
    (v + 0.5 + TIE).floor()
}

/// The local box of a kind whose geometry *is* an axis-aligned box, so it can snap.
/// Not an ellipse or polygon: their box edges are not ink, so rounding would move
/// the drawing without making shapes meet.
pub(super) fn snappable_box(kind: &NodeKind) -> Option<mastik_core::kurbo::Size> {
    match kind {
        NodeKind::Rect { size, .. } | NodeKind::Artboard { size, .. } => Some(*size),
        _ => None,
    }
}

/// Whether the centred strokes of node `id` of `kind` go through the
/// [`snapped_stroke`] rounding: not for a box, whose whole transform snaps
/// instead, nor type, nor a layer exempt from snapping
/// (`RenderOverrides::unsnapped`). Not in outline mode either, which traces a
/// stroke's centre line and would trace the snapped ink's rectangles instead.
pub(super) fn strokes_snap(kind: &NodeKind, ov: &RenderOverrides, id: NodeId) -> bool {
    ov.outline().is_none()
        && !ov.unsnapped(id)
        && snappable_box(kind).is_none()
        && !matches!(kind, NodeKind::Text { .. })
}

/// The ink of the centred stroke `s` along `path`, in local space, with every
/// edge on a whole device pixel through `device`, to fill in the stroke's brush.
/// `None` unless every segment is a horizontal or vertical line, `device` scales
/// both axes alike, and the stroke is undashed with butt or square caps and,
/// where the path turns, mitred joins, and it never doubles back on itself.
///
/// Built as one rectangle per segment, reaching over a join by half the width and
/// past an end by its cap, so a right-angle mitre comes out square. **Each edge
/// rounds on its own, as a box edge does** ([`snapped_box_world`]): a stroke and a
/// box ending at the same world edge end on the same pixel. Rounding a centre
/// line and a width instead puts one edge a pixel off whenever the width rounds,
/// leaving a sliver of stroke under a box that covered it.
///
/// A stroke under a pixel wide keeps its width, centred in the one row its edges
/// round into, so a zoomed-out grid of hairlines stays as light. When both edges
/// round to one pixel boundary, it is laid against that boundary on the side the
/// box edges rounding there put it ([`Edges`]), or where it lies when none does.
pub(super) fn snapped_stroke(
    path: &BezPath,
    device: Affine,
    s: &Stroke,
    edges: &Edges<'_>,
) -> Option<BezPath> {
    use kurbo::{Cap, Join};
    if !SNAP_BOXES_TO_DEVICE_PIXELS
        || s.width.is_nan()
        || s.width <= 0.0
        || !s.dashes.is_empty()
        || s.has_cap(Cap::Round)
        || s.two_caps()
        || s.profile.is_some()
    {
        return None;
    }
    // Device pixels within which two coordinates count as one.
    const SAME: f64 = 1e-3;
    let [a, b, c, d, _, _] = device.as_coeffs();
    let scale = a.abs();
    if b.abs() > 1e-9 || c.abs() > 1e-9 || scale < 1e-9 || (d.abs() - scale).abs() > 1e-9 * scale {
        return None;
    }
    let aligned = |p: Point, q: Point| (p.x - q.x).abs() < SAME || (p.y - q.y).abs() < SAME;
    // Each subpath's corners on the device, and whether it closes.
    let mut subpaths: Vec<(Vec<Point>, bool)> = Vec::new();
    for el in (device * path.clone()).elements() {
        match *el {
            PathEl::MoveTo(p) => subpaths.push((vec![p], false)),
            PathEl::LineTo(p) => {
                let (pts, _) = subpaths.last_mut()?;
                let last = *pts.last()?;
                if !aligned(last, p) {
                    return None;
                }
                if (p - last).hypot() >= SAME {
                    pts.push(p);
                }
            }
            PathEl::ClosePath => {
                let (pts, closed) = subpaths.last_mut()?;
                if !aligned(*pts.last()?, pts[0]) {
                    return None;
                }
                if pts.len() > 1 && (*pts.last()? - pts[0]).hypot() < SAME {
                    pts.pop();
                }
                *closed = true;
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => return None,
        }
    }
    // A bevel or round join, or a mitre cut short of a right angle, does not
    // square the corner a rectangle per segment gives.
    let squared = s.join == Join::Miter && s.miter_limit >= std::f64::consts::SQRT_2;
    if !squared
        && subpaths
            .iter()
            .any(|(pts, closed)| *closed || pts.len() > 2)
    {
        return None;
    }
    // A path doubling back on itself has no mitre for the rectangles to
    // imitate: the backends bevel a 180° turn flat at the vertex.
    let reverses = subpaths.iter().any(|(pts, closed)| {
        let n = pts.len();
        let turns = if *closed { n } else { n.saturating_sub(2) };
        (0..turns).any(|i| {
            let (p, q, r) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
            (q - p).dot(r - q) < 0.0
        })
    });
    if reverses {
        return None;
    }
    let laid = s.width * scale;
    let half = laid / 2.0;
    let cap = if s.cap == Cap::Square { half } else { 0.0 };
    // Which side of the pixel boundary `at` a segment across `c`, running over
    // `along`, belongs on: before it (`Some(true)`) when every box edge rounding
    // to `at` alongside it has the line before it, after it when every one has it
    // after, `None` when none decides or two disagree.
    let side = |c: f64, along: (f64, f64), horizontal: bool, at: f64| {
        let mut vote = None;
        for r in edges.boxes() {
            let (span, sides) = if horizontal {
                ((r.x0, r.x1), [r.y0, r.y1])
            } else {
                ((r.y0, r.y1), [r.x0, r.x1])
            };
            if span.1 <= along.0 || span.0 >= along.1 {
                continue;
            }
            for e in sides.into_iter().filter(|e| snap_round(*e) == at) {
                let before = if c + half <= e + SAME {
                    true
                } else if c - half >= e - SAME {
                    false
                } else {
                    continue;
                };
                if vote.is_some_and(|v| v != before) {
                    return None;
                }
                vote = Some(before);
            }
        }
        vote
    };
    // Across a segment: its two edges rounded. Under a pixel wide, its own width
    // centred in the row they round to, so the row carries exactly its ink; where
    // they round together, against that boundary on the side [`side`] gives, as a
    // box edge there rounds to it too.
    let across = |c: f64, along: (f64, f64), horizontal: bool| {
        let (near, far) = (snap_round(c - half), snap_round(c + half));
        if far <= near {
            match side(c, along, horizontal, near) {
                Some(true) => (near - laid, near),
                Some(false) => (near, near + laid),
                None => (c - half, c + half),
            }
        } else if laid < 1.0 {
            let mid = (near + far) / 2.0;
            (mid - half, mid + half)
        } else {
            (near, far)
        }
    };
    // Along a segment: its ends rounded, at least one pixel apart.
    let along = |lo: f64, hi: f64| {
        let (lo, hi) = (snap_round(lo), snap_round(hi));
        (lo, hi.max(lo + 1.0))
    };
    let mut ink = BezPath::new();
    for (pts, closed) in &subpaths {
        let n = pts.len();
        let segments = if *closed && n > 2 { n } else { n - 1 };
        for i in 0..segments {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            let reach_p = if *closed || i > 0 { half } else { cap };
            let reach_q = if *closed || i + 1 < segments {
                half
            } else {
                cap
            };
            let span = |u: f64, v: f64| {
                if u <= v {
                    along(u - reach_p, v + reach_q)
                } else {
                    along(v - reach_q, u + reach_p)
                }
            };
            let r = if (p.y - q.y).abs() < SAME {
                let (x0, x1) = span(p.x, q.x);
                let (y0, y1) = across((p.y + q.y) / 2.0, (p.x.min(q.x), p.x.max(q.x)), true);
                Rect::new(x0, y0, x1, y1)
            } else {
                let (y0, y1) = span(p.y, q.y);
                let (x0, x1) = across((p.x + q.x) / 2.0, (p.y.min(q.y), p.y.max(q.y)), false);
                Rect::new(x0, y0, x1, y1)
            };
            ink.extend(r.path_elements(TOLERANCE));
        }
    }
    Some(device.inverse() * ink)
}

/// The axis-aligned boxes a walk draws, on the device as laid before rounding,
/// for [`snapped_stroke`] to keep a hairline on its side of a box edge both of its
/// edges round onto. Gathered from `Resolved` on first use, so a frame drawing no
/// such line pays nothing. A box a gesture moves or reshapes is left out: its
/// cached geometry is stale.
pub(crate) struct Edges<'a> {
    from: Option<EdgeSource<'a>>,
    boxes: std::cell::OnceCell<Vec<Rect>>,
}

struct EdgeSource<'a> {
    doc: &'a Document,
    res: &'a Resolved,
    ov: &'a RenderOverrides,
    origins: &'a [NodeId],
    cull: &'a [Rect],
    base: Affine,
}

impl<'a> Edges<'a> {
    pub(super) fn of(
        doc: &'a Document,
        res: &'a Resolved,
        ov: &'a RenderOverrides,
        origins: &'a [NodeId],
        cull: &'a [Rect],
        base: Affine,
    ) -> Self {
        Self {
            from: Some(EdgeSource {
                doc,
                res,
                ov,
                origins,
                cull,
                base,
            }),
            boxes: std::cell::OnceCell::new(),
        }
    }

    /// No boxes, for a walk measuring ink, where a hairline's place within its
    /// pixel is moot.
    pub(super) fn none() -> Self {
        Self {
            from: None,
            boxes: std::cell::OnceCell::new(),
        }
    }

    fn boxes(&self) -> &[Rect] {
        self.boxes.get_or_init(|| {
            let mut out = Vec::new();
            if let Some(s) = &self.from {
                for id in s.origins {
                    gather_boxes(s, *id, &mut out);
                }
            }
            out
        })
    }
}

/// Push the device box of every snapping box under `id` that the walk would draw
/// inside `s.cull` — the view's two endless strips, so a walk culled to a patch, or
/// panned along a line, votes as the full frame does. A box under a device pixel
/// in either axis is skipped: the collapse floor moves its far edge off the
/// rounding rule.
fn gather_boxes(s: &EdgeSource<'_>, id: NodeId, out: &mut Vec<Rect>) {
    let Some(node) = s.doc.get(id) else { return };
    if matches!(node.kind(), NodeKind::Slice { .. })
        || node.mask()
        || !s.doc.shown_node(node)
        || s.ov.moved(id)
    {
        return;
    }
    let covers_subtree = node.children().is_empty()
        || node.clip()
        || matches!(
            node.kind(),
            NodeKind::Boolean { .. } | NodeKind::Group | NodeKind::Root
        );
    if covers_subtree
        && let Some(bounds) = s.res.ink_bounds(id)
        && !s.cull.iter().any(|v| intersects(bounds, *v))
    {
        return;
    }
    if s.ov.get(id).is_none()
        && !s.ov.unsnapped(id)
        && let Some(size) = snappable_box(s.res.used_kind_of(node))
        && let Some(world) = s.res.world_transform(id)
    {
        let device = s.base * world;
        let [_, b, c, _, _, _] = device.as_coeffs();
        if b.abs() < 1e-9 && c.abs() < 1e-9 {
            let r = device.transform_rect_bbox(Rect::from_origin_size(Point::ORIGIN, size));
            if r.width() >= 1.0 && r.height() >= 1.0 {
                out.push(r);
            }
        }
    }
    if matches!(node.kind(), NodeKind::Boolean { .. }) {
        return;
    }
    for child in node.children() {
        gather_boxes(s, *child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line closed on itself, or a polyline doubling back, is left to the
    /// backend's stroke, which bevels the reversal at the vertex; an L still snaps.
    ///
    /// flip: `snapped_stroke` without its reversal test → fails at "closed on
    /// itself", the ink reaching half a width past each end.
    #[test]
    fn a_path_doubling_back_is_not_snapped() {
        let stroke = Stroke {
            width: 10.0,
            ..Stroke::default()
        };
        let snapped = |svg: &str| {
            let path = BezPath::from_svg(svg).unwrap();
            snapped_stroke(&path, Affine::IDENTITY, &stroke, &Edges::none())
        };
        assert!(snapped("M0,0 L100,0 Z").is_none(), "closed on itself");
        assert!(snapped("M0,0 L100,0 L50,0").is_none(), "doubling back");
        assert!(snapped("M0,0 L100,0 L100,50").is_some(), "an L still snaps");
    }
}
