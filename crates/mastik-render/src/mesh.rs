//! A mesh gradient's picture for the backends: the patches evaluated by
//! [`mastik_core::mesh::MeshGradient::picture`] at a size taken from the device,
//! kept in a small cache so a zoom or a redraw does not evaluate them again.
//!
//! The picture covers the mesh's unit box, which the scene walk's framing maps
//! onto the paint's frame (`scene::framing_of`), so both backends draw it as an
//! image brush clipped to the shape.

use mastik_core::kurbo::{Affine, Vec2};
use mastik_core::mesh::MeshGradient;
use mastik_core::peniko::{self, Blob, ImageAlphaType, ImageData, ImageFormat};
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};

/// The longest side a picture is evaluated at for an export, where nothing
/// shares its memory.
pub const SOURCE_SIDE: u32 = 2048;
/// The longest side on the canvas, where every picture shares vello's one
/// 8192-pixel atlas sheet with the photographs on the page; smaller once the
/// document holds more meshes than a quarter of the sheet takes at it
/// (`ImageStore::mesh_side`).
pub const ATLAS_SIDE: u32 = 1024;
/// The step between picture sizes: a zoom within one step reuses a picture.
const SIZE_STEP: f64 = 1.25;
/// The smallest side evaluated, below which a picture is all one blur anyway.
const MIN_SIDE: u32 = 8;
/// The most bytes the cache holds, past which the oldest pictures go.
const CACHE_BYTES: usize = 64 << 20;

/// Pictures by the mesh's [`MeshGradient::picture_key`] and their size.
type Pictures = VecDeque<(u64, u32, u32, ImageData)>;

/// The pictures evaluated lately, newest last.
static CACHE: LazyLock<Mutex<Pictures>> = LazyLock::new(Default::default);

/// The picture size for a unit box that `to_device` maps onto the device: its
/// side lengths in pixels, each rounded up to a [`SIZE_STEP`] and held between
/// [`MIN_SIDE`] and `cap`.
pub fn picture_size(to_device: Affine, cap: u32) -> (u32, u32) {
    let [a, b, c, d, _, _] = to_device.as_coeffs();
    let side = |v: Vec2| {
        let px = v.hypot();
        if !px.is_finite() || px <= f64::from(MIN_SIDE) {
            return MIN_SIDE.min(cap);
        }
        let k = (px.ln() / SIZE_STEP.ln()).ceil();
        (SIZE_STEP.powf(k).round() as u32).clamp(MIN_SIDE.min(cap), cap)
    };
    (side(Vec2::new(a, b)), side(Vec2::new(c, d)))
}

/// `mesh`'s picture at `width` × `height`, from the cache when it holds one.
pub fn picture(mesh: &MeshGradient, width: u32, height: u32) -> ImageData {
    let key = mesh.picture_key();
    let hit = |q: &Pictures| {
        q.iter()
            .position(|(k, w, h, _)| (*k, *w, *h) == (key, width, height))
    };
    {
        let mut q = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = hit(&q) {
            let entry = q.remove(i).expect("the position was found");
            let image = entry.3.clone();
            q.push_back(entry);
            return image;
        }
    }
    // Evaluated outside the lock: two threads may both build one picture, which
    // costs time but never a wrong answer.
    let image = ImageData {
        data: Blob::new(Arc::new(mesh.picture(width, height))),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    };
    let mut q = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if hit(&q).is_none() {
        q.push_back((key, width, height, image.clone()));
        let bytes = |q: &Pictures| {
            q.iter()
                .map(|(_, w, h, _)| (*w as usize) * (*h as usize) * 4)
                .sum::<usize>()
        };
        while q.len() > 1 && bytes(&q) > CACHE_BYTES {
            q.pop_front();
        }
    }
    image
}

/// `mesh` as an image brush for a unit box `to_device` maps onto the device, and
/// the map from the picture's pixels onto the unit box, which the caller composes
/// under the framing as it does a picture's `to_source`. The mesh's opacity rides
/// on the sampler.
pub fn to_backend(mesh: &MeshGradient, to_device: Affine, cap: u32) -> (peniko::Brush, Affine) {
    let (w, h) = picture_size(to_device, cap);
    let image = picture(mesh, w, h);
    let brush = peniko::Brush::Image(peniko::ImageBrush {
        image,
        sampler: peniko::ImageSampler {
            quality: peniko::ImageQuality::Medium,
            alpha: mesh.opacity.clamp(0.0, 1.0),
            ..Default::default()
        },
    });
    (
        brush,
        Affine::scale_non_uniform(1.0 / f64::from(w), 1.0 / f64::from(h)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box's picture size follows its device size in steps and stops at the cap.
    #[test]
    fn the_picture_size_steps_with_the_zoom_and_stops_at_the_cap() {
        let (w, h) = picture_size(Affine::scale_non_uniform(100.0, 40.0), SOURCE_SIDE);
        assert!(
            (100..=125).contains(&w) && (40..=50).contains(&h),
            "{w} × {h}"
        );
        let (w2, _) = picture_size(Affine::scale_non_uniform(101.0, 40.0), SOURCE_SIDE);
        assert_eq!(w, w2, "a small zoom keeps the picture");
        let (big, _) = picture_size(Affine::scale(1e6), ATLAS_SIDE);
        assert_eq!(big, ATLAS_SIDE);
        let (tiny, _) = picture_size(Affine::scale(0.0), SOURCE_SIDE);
        assert_eq!(tiny, MIN_SIDE);
    }

    /// A second ask for one picture is the first's pixels, not a new evaluation.
    #[test]
    fn a_picture_is_cached() {
        let m = MeshGradient::grid(2, 2, |u, _| {
            if u < 0.5 {
                peniko::Color::BLACK
            } else {
                peniko::Color::WHITE
            }
        });
        let (a, b) = (picture(&m, 16, 16), picture(&m, 16, 16));
        assert_eq!(a.data.id(), b.data.id());
    }
}
