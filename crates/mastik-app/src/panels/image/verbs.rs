//! What the image card does to a picture as one undo step: resize the box to the
//! picture's pixels, turn it a quarter, reset the crop, hold the crop to a shape.

use crate::app::MastikApp;
use crate::panels::paint::{self, PaintSlot};
use crate::theme::icon;
use mastik_core::edit;
use mastik_core::kurbo::Size;
use mastik_core::{Brush, NodeId, OrientOp, Transaction};

impl MastikApp {
    /// The intrinsic pixel size of the picture on this row, for *original size*.
    ///
    /// Declines on a selection slot, which would resize every member to one
    /// picture. Unoriented: the caller applies [`mastik_core::ImageRef::orient`].
    pub(crate) fn image_pixels(&self, slot: paint::PaintSlot, brush: &Brush) -> Option<(u32, u32)> {
        if matches!(
            slot,
            paint::PaintSlot::Selection(..) | paint::PaintSlot::SelectionAll(..)
        ) {
            return None;
        }
        let img = paint::image_of(brush)?;
        let e = self.session.doc.image(&img.id)?;
        Some((e.width, e.height))
    }

    /// Put `id`'s box at `w` × `h`, the picture's own pixels, through
    /// `edit::resize_to` (a text a drop or paste put a picture on included).
    pub(crate) fn resize_to_original(&mut self, id: NodeId, w: f64, h: f64) {
        let size = Size::new(w, h);
        let tx = edit::resize_to(&self.session.doc, &self.session.resolved, id, size);
        self.commit_edit(tx);
    }

    /// Turn `id`'s picture a quarter in its frame, clockwise or not, as one undo
    /// step. Counter-clockwise is three clockwise quarters, the one turn the model has.
    ///
    /// A box that showed the whole picture at its own shape turns with it, its
    /// width and height swapped about its centre: the sideways photo just placed.
    /// Any other box is a framing someone chose, so it stays and the picture
    /// re-frames inside it, as a replacement does.
    pub(crate) fn turn_picture(
        &mut self,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        clockwise: bool,
    ) {
        let quarters = if clockwise { 1 } else { 3 };
        let turned = paint::map_image(brush, |r| {
            for _ in 0..quarters {
                *r = r.reoriented(OrientOp::Turn);
            }
        });
        let mut tx = Transaction::default();
        if let Some((frame, w, h)) = self.crop_seed(id, slot, brush)
            && paint::image_of(brush).is_some_and(|r| r.frames_whole_picture(frame, w, h))
        {
            let to = mastik_core::kurbo::Rect::from_center_size(
                frame.center(),
                Size::new(frame.height(), frame.width()),
            );
            tx = edit::reshape_box(&self.session.doc, &self.session.resolved, id, to);
        }
        tx.0.extend(self.slot_transaction(id, slot, turned).0);
        self.session.name_step("Turn picture", icon::IMAGE);
        self.commit_edit(tx);
    }

    /// *Reset crop*'s transaction: the picture back as it was placed, or `None`
    /// when it already is. The framing fields go to their defaults (mode, crop,
    /// tile scale, orientation); the adjustments are another tab's and stay. The
    /// box becomes the whole picture where it is drawn now, at its own shape, so
    /// nothing is cut or stretched and the picture does not jump; under Tile,
    /// which draws no one picture, the box keeps its centre and width.
    pub(crate) fn crop_reset_tx(
        &self,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
    ) -> Option<Transaction> {
        let img = paint::image_of(brush)?;
        // A moving picture's poster is a Settings choice, not framing.
        let placed = mastik_core::ImageRef {
            adjust: img.adjust,
            poster: img.poster,
            ..mastik_core::ImageRef::new(img.id.clone())
        };
        let mut tx = Transaction::default();
        if let Some((frame, w, h)) = self.crop_seed(id, slot, brush) {
            let drawn = match img.fit {
                mastik_core::ImageFit::Tile => None,
                _ => img.picture_box(frame, w, h),
            };
            let (centre, scale) = match drawn {
                Some(b) => (b.center(), b.width() / img.oriented_size(w, h).0),
                None => (frame.center(), frame.width() / f64::from(w)),
            };
            let to = mastik_core::kurbo::Rect::from_center_size(
                centre,
                Size::new(f64::from(w) * scale, f64::from(h) * scale),
            );
            let moved = [
                to.x0 - frame.x0,
                to.y0 - frame.y0,
                to.x1 - frame.x1,
                to.y1 - frame.y1,
            ]
            .iter()
            .any(|d| d.abs() > 1e-6);
            if scale.is_finite() && scale > 0.0 && moved {
                tx = edit::reshape_box(&self.session.doc, &self.session.resolved, id, to);
            }
        }
        if tx.0.is_empty() && *img == placed {
            return None;
        }
        tx.0.extend(
            self.slot_transaction(id, slot, paint::map_image(brush, |r| *r = placed.clone()))
                .0,
        );
        Some(tx)
    }

    /// Hold `id`'s crop window to `ratio` (width over height): the largest box of
    /// that shape inside the one shown, about its centre, with the picture left
    /// where it is and the mode forced to Crop. One undo step, as a crop drag is,
    /// and named as one.
    pub(crate) fn shape_crop(&mut self, id: NodeId, slot: PaintSlot, brush: &Brush, ratio: f64) {
        let Some(seed) = self.crop_seed(id, slot, brush) else {
            return;
        };
        let (frame, w, h) = seed;
        // Seeded as the Mode strip seeds Crop, so nothing moves before the reshape.
        let seeded = paint::with_fit(brush, mastik_core::ImageFit::Crop, Some(seed));
        let Some(img) = paint::image_of(&seeded) else {
            return;
        };
        let Some(next) = img
            .picture_box(frame, w, h)
            .and_then(|limit| edit::crop_shaped(frame, limit, ratio))
        else {
            return;
        };
        let crop = mastik_core::image::crop_reframed(img.crop, frame, next);
        let shaped = paint::map_image(&seeded, |r| r.crop = crop);
        let mut tx = edit::reshape_box(&self.session.doc, &self.session.resolved, id, next);
        tx.0.extend(self.slot_transaction(id, slot, shaped).0);
        self.session.name_step("Crop", icon::CROP);
        self.commit_edit(tx);
    }
}
