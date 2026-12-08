//! Picture crop and repoint: the crop window a handle drag or a shape leaves, the
//! box reshape it commits, and the writes that swap one picture for another.

use super::*;

/// The frame after `handle` is dragged to `at`, bounded by the picture, in the
/// layer's local space.
///
/// `limit` is `ImageRef::picture_box`; the frame cannot reach past it, where only
/// `Extend::Pad`'s smear would show. The opposite edges are held ([`resized_box`]'s
/// rule). A handle stays on its own side rather than crossing over (a mirrored window
/// would flip the photograph), so the corner returned is the one `crop_resize_tx`
/// aims [`resize_layer`] at.
pub fn crop_resized(frame: Rect, handle: Handle, at: Point, limit: Rect) -> Rect {
    let (ux, uy) = handle.unit();
    let span = |u: f64, moved: f64, lo: f64, hi: f64, lim_lo: f64, lim_hi: f64| -> (f64, f64) {
        let (mut a, mut b) = if u == 0.0 {
            (moved, hi)
        } else if u == 1.0 {
            (lo, moved)
        } else {
            (lo, hi)
        };
        a = a.clamp(lim_lo, lim_hi);
        b = b.clamp(lim_lo, lim_hi);
        // The floor is given back to the edge that is not moving.
        if b - a < MIN_CROP {
            if u == 0.0 {
                a = b - MIN_CROP;
            } else {
                b = a + MIN_CROP;
            }
        }
        (a, b)
    };
    let (x0, x1) = span(ux, at.x, frame.x0, frame.x1, limit.x0, limit.x1);
    let (y0, y1) = span(uy, at.y, frame.y0, frame.y1, limit.y0, limit.y1);
    Rect::new(x0, y0, x1, y1)
}

/// [`crop_resized`] holding the window at `aspect` (width over height): a corner
/// holds the opposite corner and follows the pointer's larger reach, and a side
/// moves its edge while the other axis grows about the box's middle.
///
/// Bounded by `limit` as [`crop_resized`] is, the shape winning over the pointer;
/// a side drag's box is no longer reachable with one held edge, so the caller
/// writes it with [`reshape_box`]. An `aspect` that is not finite and positive
/// leaves the drag free.
pub fn crop_resized_held(frame: Rect, handle: Handle, at: Point, limit: Rect, aspect: f64) -> Rect {
    if !(aspect.is_finite() && aspect > 0.0) {
        return crop_resized(frame, handle, at, limit);
    }
    let (ux, uy) = handle.unit();
    // The far side's coordinate, the reach the pointer asks for and the room the
    // limit leaves, along one moving axis.
    let axis = |u: f64, lo: f64, hi: f64, p: f64, lim_lo: f64, lim_hi: f64| match u {
        0.0 => (hi, (hi - p).max(0.0), hi - lim_lo),
        _ => (lo, (p - lo).max(0.0), lim_hi - lo),
    };
    // The floor yields to the room, as the picture's edge wins over it.
    let floor = MIN_CROP * aspect.max(1.0);
    let place = |u: f64, anchor: f64, len: f64| match u {
        0.0 => (anchor - len, anchor),
        _ => (anchor, anchor + len),
    };
    let centred = |mid: f64, len: f64| (mid - len / 2.0, mid + len / 2.0);
    let room_about = |mid: f64, lim_lo: f64, lim_hi: f64| 2.0 * (mid - lim_lo).min(lim_hi - mid);
    let (x0, x1, y0, y1);
    if ux != 0.5 && uy != 0.5 {
        let (ax, reach_x, room_x) = axis(ux, frame.x0, frame.x1, at.x, limit.x0, limit.x1);
        let (ay, reach_y, room_y) = axis(uy, frame.y0, frame.y1, at.y, limit.y0, limit.y1);
        let w = reach_x
            .max(reach_y * aspect)
            .max(floor)
            .min(room_x)
            .min(room_y * aspect);
        (x0, x1) = place(ux, ax, w);
        (y0, y1) = place(uy, ay, w / aspect);
    } else if uy == 0.5 {
        let (ax, reach, room) = axis(ux, frame.x0, frame.x1, at.x, limit.x0, limit.x1);
        let cy = frame.center().y;
        let w = reach
            .max(floor)
            .min(room)
            .min(room_about(cy, limit.y0, limit.y1) * aspect);
        (x0, x1) = place(ux, ax, w);
        (y0, y1) = centred(cy, w / aspect);
    } else {
        let (ay, reach, room) = axis(uy, frame.y0, frame.y1, at.y, limit.y0, limit.y1);
        let cx = frame.center().x;
        let h = reach
            .max(floor / aspect)
            .min(room)
            .min(room_about(cx, limit.x0, limit.x1) / aspect);
        (y0, y1) = place(uy, ay, h);
        (x0, x1) = centred(cx, h * aspect);
    }
    Rect::new(x0, y0, x1, y1)
}

/// The largest window of `aspect` (width over height) inside both `frame` and
/// `limit`, centred on `frame`'s centre as far as `limit` allows: what picking a
/// crop shape does to the box. `None` when the two do not overlap or `aspect` is
/// not finite and positive.
pub fn crop_shaped(frame: Rect, limit: Rect, aspect: f64) -> Option<Rect> {
    let room = frame.intersect(limit);
    if !(aspect.is_finite() && aspect > 0.0) || room.width() <= 0.0 || room.height() <= 0.0 {
        return None;
    }
    let w = room.width().min(room.height() * aspect);
    let size = Size::new(w, (w / aspect).min(room.height()));
    let c = frame.center();
    // `max` then `min`, not `clamp`: the two bounds can round an ulp apart, and
    // `f64::clamp` panics when they cross.
    let within = |v: f64, lo: f64, hi: f64| v.max(lo).min(hi);
    let cx = within(c.x, room.x0 + size.width / 2.0, room.x1 - size.width / 2.0);
    let cy = within(
        c.y,
        room.y0 + size.height / 2.0,
        room.y1 - size.height / 2.0,
    );
    Some(Rect::from_center_size(Point::new(cx, cy), size))
}

/// Put `id`'s box at `to`, a rectangle in its local space, with no edge or centre
/// held: a bottom-right drag to `to`'s size, then the move to `to`'s corner.
///
/// For the box changes a handle drag cannot make in one go: a crop held to a
/// shape by a side handle, and a picture's quarter turn swapping the box about
/// its centre.
pub fn reshape_box(doc: &Document, res: &Resolved, id: NodeId, to: Rect) -> Transaction {
    let (Some(node), Some(from), Some(world)) = (
        doc.get(id),
        crate::query::local_box(doc, res, id),
        res.world_transform(id),
    ) else {
        return Transaction::default();
    };
    let corner = world * Point::new(from.x0 + to.width(), from.y0 + to.height());
    let mut tx = resize_layer(
        doc,
        res,
        id,
        Handle::BottomRight,
        corner,
        Resize::geometry(false, false),
    );
    let shift = to.origin() - from.origin();
    if shift.hypot2() > f64::EPSILON * f64::EPSILON {
        // The resize may have moved the node itself (a path's correction); the
        // move composes onto the transform it left.
        let before =
            tx.0.iter()
                .rev()
                .find_map(|op| match op {
                    Operation::SetTransform { id: o, transform } if *o == id => Some(*transform),
                    _ => None,
                })
                .unwrap_or_else(|| res.used_local_of(node));
        tx.0.push(Operation::SetTransform {
            id,
            transform: before * Affine::translate(shift),
        });
    }
    tx
}

/// The smallest a crop window gets: [`resized_box`]'s own floor, so [`crop_resized`]
/// matches what [`resize_layer`] writes.
pub(super) const MIN_CROP: f64 = 1.0;

/// The writes that make every layer, style and table picture column showing the
/// picture `from` show `to` instead, framing and adjustments kept: what *Reduce
/// picture…*, *Retouch* and *Apply crop* commit, and the prototype export's downscale,
/// since a reduce that left the other layers on the original would not make
/// the file any smaller. A vendored main in the kit vault and a kit's style keep
/// `from`: only a kit verb edits them, and an instance's new picture then stands
/// as an override a kit update keeps.
///
/// `scale` is the old picture's width over the new one's. Every mode but Tile is
/// framed in fractions of the picture, while `tile_scale` is units per source
/// pixel, so it is multiplied by `scale` (in every mode, since it is kept while
/// the mode is not Tile) to keep each tile the size it was drawn.
pub fn repoint_image(
    doc: &Document,
    from: &crate::ImageId,
    to: &crate::ImageId,
    scale: f64,
) -> Vec<Operation> {
    let swap = |b: &mut crate::BrushSource| match b.literal_mut() {
        Some(Brush::Image(img)) if img.image.id == *from => {
            img.image.id = to.clone();
            if scale.is_finite() && scale > 0.0 {
                img.image.tile_scale *= scale;
            }
            true
        }
        _ => false,
    };
    let mut ops = Vec::new();
    for id in doc.node_ids() {
        if doc.in_vault(id) {
            continue;
        }
        let Some(node) = doc.get(id) else { continue };
        let mut fills = node.paint().fills.clone();
        if fills
            .iter_mut()
            .fold(false, |a, f| swap(&mut f.value.brush) | a)
        {
            ops.push(Operation::SetFills { id, fills });
        }
        let mut strokes = node.paint().strokes.clone();
        if strokes
            .iter_mut()
            .fold(false, |a, s| swap(&mut s.value.brush) | a)
        {
            ops.push(Operation::SetStrokes { id, strokes });
        }
    }
    // A kit's style is the kit's, rewritten only by accepting an update, as a
    // vault node is: its users outside the vault take the new picture as their own.
    for style in doc.styles().iter().filter(|s| s.origin.is_none()) {
        let mut value = style.value.clone();
        let changed = match &mut value {
            crate::style::StyleValue::Fills(f) => f
                .iter_mut()
                .fold(false, |a, f| swap(&mut f.value.brush) | a),
            crate::style::StyleValue::Strokes(s) => s
                .iter_mut()
                .fold(false, |a, s| swap(&mut s.value.brush) | a),
            _ => false,
        };
        if changed {
            ops.push(Operation::SetStyleValue {
                id: style.id,
                value,
            });
        }
    }
    // A table's picture column too: its rows draw the picture when a list
    // refills, and naming the old one would keep it in the file.
    for set in doc.data_sets() {
        if set.pictures.iter().any(|(_, p)| p == from) {
            let mut next = set.clone();
            for (_, p) in &mut next.pictures {
                if p == from {
                    *p = to.clone();
                }
            }
            ops.push(Operation::SetDataSet {
                id: set.id,
                set: Some(Box::new(next)),
            });
        }
    }
    ops
}

/// The rectangle of source pixels `img`'s crop shows, as `(x, y, width, height)`
/// in the stored picture's own pixel space: the crop is kept in the oriented
/// picture's space, so it is mapped back through the orientation. What *Apply
/// crop* cuts, leaving the orientation to go on applying. Rounded outward to
/// whole pixels and held inside the picture; `None` for an empty cut.
pub fn crop_source_px(
    img: &crate::ImageRef,
    width: u32,
    height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (f64::from(width), f64::from(height));
    let (ow, oh) = img.orient.oriented_size(w, h);
    let c = img.crop;
    let shown = Rect::new(c.x0 * ow, c.y0 * oh, c.x1 * ow, c.y1 * oh);
    let source = img.orient.affine(w, h).inverse().transform_rect_bbox(shown);
    let x0 = source.x0.floor().clamp(0.0, w);
    let y0 = source.y0.floor().clamp(0.0, h);
    let x1 = source.x1.ceil().clamp(0.0, w);
    let y1 = source.y1.ceil().clamp(0.0, h);
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// The crop that shows, on the picture [`crop_source_px`] cuts out of a `width` by
/// `height` one, exactly what `img`'s crop showed: the whole picture unless the cut
/// was rounded outward, else the fraction of it that was on screen. With the mode
/// left Crop, *Apply crop* then maps the same pixels onto the same box.
pub fn crop_after_cut(img: &crate::ImageRef, width: u32, height: u32) -> Option<Rect> {
    let (x, y, cw, ch) = crop_source_px(img, width, height)?;
    let (w, h) = (f64::from(width), f64::from(height));
    let (ow, oh) = img.orient.oriented_size(w, h);
    let c = img.crop;
    let shown = Rect::new(c.x0 * ow, c.y0 * oh, c.x1 * ow, c.y1 * oh);
    let source = img.orient.affine(w, h).inverse().transform_rect_bbox(shown);
    let (cw, ch) = (f64::from(cw), f64::from(ch));
    let local = source - Vec2::new(f64::from(x), f64::from(y));
    let oriented = img.orient.affine(cw, ch).transform_rect_bbox(local);
    let (nw, nh) = img.orient.oriented_size(cw, ch);
    let crop = Rect::new(
        oriented.x0 / nw,
        oriented.y0 / nh,
        oriented.x1 / nw,
        oriented.y1 / nh,
    );
    let whole = crate::image::whole_crop();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    Some(
        if near(crop.x0, whole.x0)
            && near(crop.y0, whole.y0)
            && near(crop.x1, whole.x1)
            && near(crop.y1, whole.y1)
        {
            whole
        } else {
            crop
        },
    )
}

/// Which fill of `paint` image editing acts on: the first visible image
/// ([`crate::Paint::image_fill`], shared with `build::mask_target`).
pub fn croppable_fill(paint: &crate::Paint) -> Option<usize> {
    paint.image_fill()
}
