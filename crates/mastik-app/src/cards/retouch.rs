//! *Retouch picture…*: spot heal and clone, baked into the picture's pixels. A
//! mode of image editing (`docs/design/app-image-editing.md`, *Retouch*): dabs
//! draw live under a stand-in picture the document never carries, the mode has
//! its own undo, and *Apply* writes one new picture through the rewrite every
//! other pixel action uses, as one *Retouch* step.
//!
//! The brush works on the original pixels, under the adjustments, the crop and
//! the orientation: a press is mapped through the layer and the picture's framing
//! back to a source pixel.

use crate::app::MastikApp;
use eframe::egui;
use image::RgbaImage;
use mastik_core::kurbo::{Affine, Point};
use mastik_core::{ImageFit, ImageId, NodeId};

/// Which of the two brushes paints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Brush {
    /// Paint over a spot; it is rebuilt from what surrounds it.
    #[default]
    Heal,
    /// Copy pixels from a source the person sets with Alt-click.
    Clone,
}

impl Brush {
    pub(crate) const ALL: [Brush; 2] = [Brush::Heal, Brush::Clone];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Brush::Heal => "Spot heal",
            Brush::Clone => "Clone",
        }
    }
}

/// The least and most a brush's size may be, in source pixels across.
pub(crate) const SIZE_RANGE: std::ops::RangeInclusive<f32> = 2.0..=500.0;

/// What one `[` or `]` multiplies or divides the size by.
const SIZE_STEP: f32 = 1.2;

/// A dab: one press to release, the region it changed and the pixels it found
/// there, so the mode's undo puts them back.
struct Dab {
    x: u32,
    y: u32,
    before: RgbaImage,
}

/// A stroke in flight: where the last stamp went, the pixels at the press (clone
/// copies from them, so a stroke never copies its own paint), the clone offset in
/// force, and the region touched so far.
struct Stroke {
    last: [f32; 2],
    start: RgbaImage,
    offset: Option<[f32; 2]>,
    dirty: Option<[u32; 4]>,
    /// The pointer left the picture since the last stamp: the stroke picks up
    /// again where it comes back, rather than streaking across from where it left.
    outside: bool,
}

/// What one frame's primary button did on the canvas while retouching:
/// `pressed` only when the press landed on the canvas, `at` the pointer in
/// world space.
#[derive(Clone, Copy)]
pub(crate) struct PointerFrame {
    pub(crate) pressed: bool,
    pub(crate) released: bool,
    pub(crate) down: bool,
    pub(crate) alt: bool,
    pub(crate) at: Option<Point>,
}

/// The mode's state, open while [`MastikApp::retouch`] holds it.
pub(crate) struct Retouch {
    /// The layer and image fill it was opened on, and the picture they show.
    pub(crate) layer: NodeId,
    pub(crate) fill: usize,
    pub(crate) picture: ImageId,
    /// The document's revision at entry: an edit under the mode ends it.
    pub(crate) revision: u64,
    pub(crate) brush: Brush,
    /// Across, in source pixels.
    pub(crate) size: f32,
    /// `0..=1`: how much of the radius paints at full strength.
    pub(crate) hardness: f32,
    /// Clone: whether the source travels with the brush from stroke to stroke.
    pub(crate) aligned: bool,
    /// Clone's source, in source pixels, once set.
    pub(crate) source: Option<[f32; 2]>,
    /// Aligned clone's offset, fixed by the first stroke after the source is set.
    offset: Option<[f32; 2]>,
    /// The picture as the dabs leave it.
    pixels: RgbaImage,
    dabs: Vec<Dab>,
    stroke: Option<Stroke>,
    /// The stand-in's id, and whether `pixels` changed since it was shown.
    stand_in: ImageId,
    stale: bool,
    /// The revision and stand-in the canvas preview was built for.
    shown: Option<(u64, ImageId)>,
    /// How many layers show the picture, which the card says.
    pub(crate) layers: usize,
}

impl Retouch {
    pub(crate) fn dabs(&self) -> usize {
        self.dabs.len()
    }

    /// The stand-in's id: the picture's own, marked so no content hash meets it.
    fn stand_in_id(picture: &ImageId, n: u64) -> ImageId {
        ImageId(format!("retouch:{}:{n}", picture.0))
    }

    /// `[` (`false`) or `]` (`true`): the size a step smaller or larger, and at
    /// least a whole pixel, or a small brush would round back to where it was.
    pub(crate) fn step_size(&mut self, larger: bool) {
        let s = if larger {
            (self.size * SIZE_STEP).round().max(self.size + 1.0)
        } else {
            (self.size / SIZE_STEP).round().min(self.size - 1.0)
        };
        self.size = s.clamp(*SIZE_RANGE.start(), *SIZE_RANGE.end());
    }
}

// --- pixels -------------------------------------------------------------------

/// How much of a dab of `radius` paints at distance `d` from its centre: full
/// inside `hardness · radius`, then a smoothstep down to nothing at the edge.
pub(crate) fn falloff(d: f32, radius: f32, hardness: f32) -> f32 {
    // The edge first: a hard brush's core reaches it, and paints nothing there.
    if d >= radius {
        return 0.0;
    }
    let core = radius * hardness.clamp(0.0, 1.0);
    if d <= core {
        return 1.0;
    }
    let t = 1.0 - (d - core) / (radius - core).max(f32::EPSILON);
    t * t * (3.0 - 2.0 * t)
}

/// The square a dab at `c` of `radius` touches, cut to the picture, as
/// `[x0, y0, x1, y1)`; `None` when it misses.
fn dab_box(img: &RgbaImage, c: [f32; 2], radius: f32) -> Option<[u32; 4]> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let x0 = (c[0] - radius - 1.0).floor().max(0.0);
    let y0 = (c[1] - radius - 1.0).floor().max(0.0);
    let x1 = (c[0] + radius + 1.0).ceil().min(w);
    let y1 = (c[1] + radius + 1.0).ceil().min(h);
    (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, x1 as u32, y1 as u32])
}

fn union(a: Option<[u32; 4]>, b: [u32; 4]) -> [u32; 4] {
    match a {
        None => b,
        Some(a) => [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ],
    }
}

/// Copy `from`'s pixels at `offset` from each pixel of a dab at `c` onto `img`,
/// blended by the dab's falloff. Source pixels off the picture are skipped.
pub(crate) fn clone_dab(
    img: &mut RgbaImage,
    from: &RgbaImage,
    c: [f32; 2],
    radius: f32,
    hardness: f32,
    offset: [f32; 2],
) -> Option<[u32; 4]> {
    let b = dab_box(img, c, radius)?;
    let (ox, oy) = (offset[0].round() as i64, offset[1].round() as i64);
    for y in b[1]..b[3] {
        for x in b[0]..b[2] {
            let d = ((x as f32 + 0.5 - c[0]).powi(2) + (y as f32 + 0.5 - c[1]).powi(2)).sqrt();
            let a = falloff(d, radius, hardness);
            let (sx, sy) = (i64::from(x) + ox, i64::from(y) + oy);
            if a <= 0.0
                || sx < 0
                || sy < 0
                || sx >= i64::from(from.width())
                || sy >= i64::from(from.height())
            {
                continue;
            }
            let s = *from.get_pixel(sx as u32, sy as u32);
            let p = img.get_pixel_mut(x, y);
            p.0 = blend(p.0, s.0, a);
        }
    }
    Some(b)
}

/// Straight-alpha pixel `p` moved `t` of the way to `s`, blended premultiplied
/// so a transparent pixel's colour (often black) leaves no dark fringe.
fn blend(p: [u8; 4], s: [u8; 4], t: f32) -> [u8; 4] {
    let (pa, sa) = (f32::from(p[3]) / 255.0, f32::from(s[3]) / 255.0);
    let a = pa + (sa - pa) * t;
    let mut out = [0u8; 4];
    for k in 0..3 {
        let c = f32::from(p[k]) * pa + (f32::from(s[k]) * sa - f32::from(p[k]) * pa) * t;
        out[k] = match a > 0.0 {
            true => (c / a).round().clamp(0.0, 255.0) as u8,
            false => 0,
        };
    }
    out[3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    out
}

/// Heal a dab at `c` of `radius`: pick the patch nearby whose surroundings
/// match the dab's best, then paste its texture with its tones bent to meet the
/// dab's edge (a Poisson blend: the difference along the edge, carried inward
/// smoothly), blended in by the falloff.
///
/// Answers the region it changed; `None` when the dab misses or no patch fits
/// inside the picture.
pub(crate) fn heal_dab(
    img: &mut RgbaImage,
    c: [f32; 2],
    radius: f32,
    hardness: f32,
) -> Option<[u32; 4]> {
    let b = dab_box(img, c, radius)?;
    let offset = heal_source(img, c, radius)?;
    let (w, h) = ((b[2] - b[0]) as usize, (b[3] - b[1]) as usize);
    let inside = |x: usize, y: usize| {
        let (px, py) = (
            (b[0] as usize + x) as f32 + 0.5,
            (b[1] as usize + y) as f32 + 0.5,
        );
        ((px - c[0]).powi(2) + (py - c[1]).powi(2)).sqrt() < radius
    };
    // The dab's pixels are unknown; the ring round them is the edge.
    let unknown: Vec<bool> = (0..w * h).map(|i| inside(i % w, i / w)).collect();
    let at = |img: &RgbaImage, x: usize, y: usize, dx: i64, dy: i64| {
        let gx = (b[0] as i64 + x as i64 + dx) as u32;
        let gy = (b[1] as i64 + y as i64 + dy) as u32;
        img.get_pixel(gx, gy).0
    };
    let (ox, oy) = offset;
    // Premultiplied, so a transparent pixel's colour (often black) does not
    // bleed into the field as a dark fringe.
    let at = |img: &RgbaImage, x: usize, y: usize, dx: i64, dy: i64| {
        let p = at(img, x, y, dx, dy);
        let a = f32::from(p[3]) / 255.0;
        [
            f32::from(p[0]) * a,
            f32::from(p[1]) * a,
            f32::from(p[2]) * a,
            f32::from(p[3]),
        ]
    };
    // δ = target − source on the edge, harmonic inside; the healed pixel is
    // source + δ.
    let mut delta = vec![[0f32; 4]; w * h];
    let mut mean = [0f32; 4];
    let mut edge = 0usize;
    for y in 0..h {
        for x in 0..w {
            if unknown[y * w + x] {
                continue;
            }
            let t = at(img, x, y, 0, 0);
            let s = at(img, x, y, ox, oy);
            for k in 0..4 {
                delta[y * w + x][k] = t[k] - s[k];
                mean[k] += delta[y * w + x][k];
            }
            edge += 1;
        }
    }
    if edge == 0 {
        return None;
    }
    for m in &mut mean {
        *m /= edge as f32;
    }
    for (i, d) in delta.iter_mut().enumerate() {
        if unknown[i] {
            *d = mean;
        }
    }
    // Successive over-relaxation on the five-point Laplacian. The box's border
    // is never unknown (it is a pixel past the radius), so every neighbour read
    // is in bounds.
    // Enough sweeps to carry the edge across the dab; capped so a large brush
    // stays a fraction of a second.
    let iterations = ((radius * 3.0) as usize).clamp(30, 200);
    const OMEGA: f32 = 1.85;
    for _ in 0..iterations {
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let i = y * w + x;
                if !unknown[i] {
                    continue;
                }
                let (l, r, u, d) = (delta[i - 1], delta[i + 1], delta[i - w], delta[i + w]);
                for (k, v) in delta[i].iter_mut().enumerate() {
                    let n = l[k] + r[k] + u[k] + d[k];
                    *v += OMEGA * (n / 4.0 - *v);
                }
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !unknown[i] {
                continue;
            }
            let (gx, gy) = (b[0] + x as u32, b[1] + y as u32);
            let d = ((gx as f32 + 0.5 - c[0]).powi(2) + (gy as f32 + 0.5 - c[1]).powi(2)).sqrt();
            let a = falloff(d, radius, hardness);
            let s = at(img, x, y, ox, oy);
            let p = img.get_pixel_mut(gx, gy);
            let alpha = (s[3] + delta[i][3]).clamp(0.0, 255.0);
            let healed: [u8; 4] = std::array::from_fn(|k| match (k, alpha > 0.0) {
                (3, _) => alpha.round() as u8,
                (_, true) => ((s[k] + delta[i][k]) * 255.0 / alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                (_, false) => 0,
            });
            p.0 = blend(p.0, healed, a);
        }
    }
    Some(b)
}

/// Where a dab at `c` heals from: of eight patches round it, 1.6 radii away
/// (then 2.4 when none of those fits), the one whose ring best matches the dab's
/// own, as a whole-pixel offset. `None` when none fits inside the picture.
fn heal_source(img: &RgbaImage, c: [f32; 2], radius: f32) -> Option<(i64, i64)> {
    let (w, h) = (i64::from(img.width()), i64::from(img.height()));
    let reach = radius as i64 + 2;
    let ring = |cx: i64, cy: i64| -> Vec<[u8; 4]> {
        let mut out = Vec::new();
        let n = ((radius * 2.0) as usize).clamp(12, 64);
        for i in 0..n {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            let (x, y) = (
                cx + ((radius + 1.0) * t.cos()).round() as i64,
                cy + ((radius + 1.0) * t.sin()).round() as i64,
            );
            if x >= 0 && y >= 0 && x < w && y < h {
                out.push(img.get_pixel(x as u32, y as u32).0);
            } else {
                out.push([0; 4]);
            }
        }
        out
    };
    let (cx, cy) = (c[0].floor() as i64, c[1].floor() as i64);
    let own = ring(cx, cy);
    let mut best: Option<((i64, i64), u64)> = None;
    for far in [1.6f32, 2.4] {
        for k in 0..8 {
            let t = k as f32 / 8.0 * std::f32::consts::TAU;
            let o = (
                (far * 2.0 * radius * t.cos() / 2.0).round() as i64,
                (far * 2.0 * radius * t.sin() / 2.0).round() as i64,
            );
            let (sx, sy) = (cx + o.0, cy + o.1);
            // The patch and the ring round the dab's box must lie inside.
            if sx - reach - 1 < 0
                || sy - reach - 1 < 0
                || sx + reach + 1 >= w
                || sy + reach + 1 >= h
            {
                continue;
            }
            let theirs = ring(sx, sy);
            let score: u64 = own
                .iter()
                .zip(&theirs)
                .map(|(a, b)| {
                    (0..4)
                        .map(|i| (i64::from(a[i]) - i64::from(b[i])).pow(2) as u64)
                        .sum::<u64>()
                })
                .sum();
            if best.is_none_or(|(_, s)| score < s) {
                best = Some((o, score));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(o, _)| o)
}

/// Where world point `at` lands on the picture, in source pixels, for a layer
/// at `world` whose picture maps onto its box by `framing`. A tiled picture
/// wraps; any other is `None` off the picture.
pub(crate) fn to_source(
    world: Affine,
    framing: Affine,
    fit: ImageFit,
    (w, h): (u32, u32),
    at: Point,
) -> Option<[f32; 2]> {
    let m = world * framing;
    if m.determinant().abs() < 1e-12 {
        return None;
    }
    let p = m.inverse() * at;
    let (fw, fh) = (f64::from(w), f64::from(h));
    let (x, y) = match fit {
        ImageFit::Tile => (p.x.rem_euclid(fw), p.y.rem_euclid(fh)),
        _ if p.x < 0.0 || p.y < 0.0 || p.x >= fw || p.y >= fh => return None,
        _ => (p.x, p.y),
    };
    Some([x as f32, y as f32])
}

// --- the mode ----------------------------------------------------------------

/// The card's status line while the mode is open.
pub(crate) const HINT: &str = "Retouching: paint over a spot to heal it · Alt+click to set a \
                               clone source · Enter to finish · Esc to discard";

impl MastikApp {
    /// Why *Retouch picture…* cannot open on fill `fill` of `id`, or `None` when it
    /// can: the reasons the other pixel actions give for a missing picture, a
    /// locked layer, a moving one and a rewrite still on its worker.
    pub(crate) fn retouch_refusal(&self, id: NodeId, fill: usize) -> Option<&'static str> {
        if mastik_core::query::is_effectively_locked(&self.session.doc, id) {
            return Some("This layer is locked");
        }
        let node = self.session.doc.get(id)?;
        let Some(mastik_core::Brush::Image(b)) = node.paint().fills.get(fill)?.brush.literal()
        else {
            return Some("Needs one layer with a picture");
        };
        let Some(entry) = self.session.doc.image(&b.image.id) else {
            return Some(MISSING);
        };
        if !matches!(entry.source, mastik_core::ImageSource::Embedded(_)) {
            return Some(MISSING);
        }
        if crate::pictures::moves(entry) {
            return Some(crate::pictures::MOVING);
        }
        // Opened now, it would paint on the pixels the rewrite is replacing.
        if self.picture_job.is_some() {
            return Some(crate::pictures::STILL_REWRITING);
        }
        None
    }

    /// Open the retouch mode on fill `fill` of `id`, entering image editing first
    /// when the door was the context menu. Already open there, it keeps its dabs;
    /// open on another picture, that one's are discarded and said so first.
    pub(crate) fn begin_retouch(&mut self, id: NodeId, fill: usize) {
        if let Some(why) = self.retouch_refusal(id, fill) {
            return self.session.info(why);
        }
        if let Some(r) = &self.retouch {
            if r.layer == id && r.fill == fill {
                return self.session.info(ALREADY_RETOUCHING);
            }
            self.discard_retouch();
        }
        if self.edited_image() != Some((id, fill)) {
            self.begin_image_edit(id);
            if self.edited_image().is_none() {
                return;
            }
        }
        let Some(node) = self.session.doc.get(id) else {
            return;
        };
        let Some(mastik_core::Brush::Image(b)) =
            node.paint().fills.get(fill).and_then(|f| f.brush.literal())
        else {
            return;
        };
        let picture = b.image.id.clone();
        let Some(entry) = self.session.doc.image(&picture).cloned() else {
            return;
        };
        // The decode the canvas already holds, else the bytes read here.
        let pixels = match self.canvas.images().get(&picture) {
            Some(d) => RgbaImage::from_raw(d.width, d.height, d.data.data().to_vec()),
            None => crate::pictures::decode_rgba(&entry),
        };
        let Some(pixels) = pixels else {
            return self.session.fail("This picture cannot be read to retouch");
        };
        let layers = self.picture_weight(&picture).layers;
        let size = (pixels.width().min(pixels.height()) as f32 / 40.0)
            .round()
            .clamp(*SIZE_RANGE.start(), 80.0);
        self.retouch = Some(Retouch {
            layer: id,
            fill,
            stand_in: Retouch::stand_in_id(&picture, 0),
            picture,
            revision: self.session.revision(),
            brush: Brush::Heal,
            size,
            hardness: 0.4,
            aligned: true,
            source: None,
            offset: None,
            pixels,
            dabs: Vec::new(),
            stroke: None,
            stale: true,
            shown: None,
            layers,
        });
        self.session.info(HINT);
    }

    /// The open mode, when it is on layer `id`. [`Self::tend_retouch`] ends it
    /// when the document or image editing moves on.
    pub(crate) fn retouch_on(&self, id: NodeId) -> Option<&Retouch> {
        self.retouch.as_ref().filter(|r| r.layer == id)
    }

    /// Keep the mode honest each frame: end it when the document moved under it
    /// or image editing ended, and show the dabs on the canvas.
    pub(crate) fn tend_retouch(&mut self) {
        let Some(r) = &self.retouch else { return };
        let gone =
            r.revision != self.session.revision() || self.edited_image() != Some((r.layer, r.fill));
        if gone {
            match r.dabs.is_empty() {
                true => self.drop_retouch(None),
                false => self.discard_retouch(),
            }
            return;
        }
        self.refresh_retouch_preview();
    }

    /// Whether the mode's preview is what the gesture preview holds, so a cancel
    /// leaves it standing.
    pub(crate) fn retouch_preview_standing(&self) -> bool {
        self.retouch.as_ref().is_some_and(|r| r.stroke.is_none())
    }

    /// Put the working pixels under a fresh stand-in when they changed, and
    /// point every layer that shows the picture at it in the preview.
    fn refresh_retouch_preview(&mut self) {
        let revision = self.session.revision();
        let Some(r) = self.retouch.as_mut() else {
            return;
        };
        if r.stale {
            let n = r
                .stand_in
                .0
                .rsplit(':')
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let next = Retouch::stand_in_id(&r.picture, n + 1);
            let data = mastik_core::peniko::ImageData {
                data: mastik_core::peniko::Blob::new(std::sync::Arc::new(
                    r.pixels.as_raw().clone(),
                )),
                format: mastik_core::peniko::ImageFormat::Rgba8,
                alpha_type: mastik_core::peniko::ImageAlphaType::Alpha,
                width: r.pixels.width(),
                height: r.pixels.height(),
            };
            let old = std::mem::replace(&mut r.stand_in, next.clone());
            r.stale = false;
            let images = self.canvas.images_mut();
            images.forget(&old);
            images.stand_in(&next, data);
        } else {
            // Touched, so no eviction takes it while the mode is open.
            let id = r.stand_in.clone();
            if let Some(data) = self.canvas.images().get(&id).cloned() {
                self.canvas.images_mut().adopt(&id, data);
            }
        }
        let Some(r) = self.retouch.as_mut() else {
            return;
        };
        let key = (revision, r.stand_in.clone());
        if r.shown.as_ref() != Some(&key) || !self.session.has_gesture_preview() {
            let ops =
                mastik_core::edit::repoint_image(&self.session.doc, &r.picture, &r.stand_in, 1.0);
            r.shown = Some(key);
            self.session.set_preview(&mastik_core::Transaction(ops));
        }
    }

    /// Close the mode, the stand-in and its preview, saying `said` when given.
    fn drop_retouch(&mut self, said: Option<String>) {
        let Some(r) = self.retouch.take() else { return };
        self.canvas.images_mut().forget(&r.stand_in);
        self.session.clear_gesture_preview();
        if let Some(s) = said {
            self.session.info(s);
        }
    }

    /// Escape, the ✕ or *Discard dabs*: throw the dabs away and say how many went.
    pub(crate) fn discard_retouch(&mut self) {
        let n = self.retouch.as_ref().map_or(0, Retouch::dabs);
        let said = match n {
            0 => "Left retouching".to_string(),
            n => format!("Discarded {}", crate::ui::count_as(n, "dab", "dabs")),
        };
        self.drop_retouch(Some(said));
    }

    /// *Apply* (the pill, the card's row) or Enter: write the retouched picture on a worker, one *Retouch*
    /// step, or just leave when nothing was painted.
    pub(crate) fn finish_retouch(&mut self) {
        let Some(r) = &self.retouch else { return };
        if r.dabs.is_empty() {
            return self.drop_retouch(Some("Left retouching".into()));
        }
        // Before the mode closes: a refusal must leave the dabs where they are.
        if self.picture_busy() {
            return;
        }
        let Some(r) = self.retouch.take() else { return };
        self.canvas.images_mut().forget(&r.stand_in);
        self.session.clear_gesture_preview();
        let n = r.dabs.len();
        self.write_retouched(r.layer, r.fill, r.picture, r.revision, r.pixels, n);
    }

    /// The mode's own undo: take back the last dab. Answers whether one went.
    pub(crate) fn undo_dab(&mut self) -> bool {
        let Some(r) = self.retouch.as_mut() else {
            return false;
        };
        let Some(d) = r.dabs.pop() else {
            self.session.info("No dabs to take back");
            return true;
        };
        image::imageops::replace(&mut r.pixels, &d.before, i64::from(d.x), i64::from(d.y));
        r.stale = true;
        true
    }

    /// Source pixels → world for the open mode's layer, and the picture's fit.
    fn retouch_mapping(&self) -> Option<(Affine, ImageFit)> {
        let r = self.retouch.as_ref()?;
        let (world, frame) = self.crop_frame(r.layer)?;
        let node = self.session.doc.get(r.layer)?;
        let mastik_core::Brush::Image(b) = node.paint().fills.get(r.fill)?.brush.literal()? else {
            return None;
        };
        let framing = b.image.framing(frame, r.pixels.width(), r.pixels.height());
        Some((world * framing.transform, b.image.fit))
    }

    /// The source pixel world point `at` lands on, for the open mode's layer.
    pub(crate) fn retouch_source_at(&self, at: Point) -> Option<[f32; 2]> {
        let r = self.retouch.as_ref()?;
        let (m, fit) = self.retouch_mapping()?;
        to_source(
            m,
            Affine::IDENTITY,
            fit,
            (r.pixels.width(), r.pixels.height()),
            at,
        )
    }

    /// Screen points per source pixel at the layer, for the brush ring.
    pub(crate) fn retouch_scale(&self, rect: egui::Rect, ppp: f32) -> Option<f32> {
        let (m, _) = self.retouch_mapping()?;
        let a = self.to_screen(m * Point::ZERO, rect, ppp);
        let x = self.to_screen(m * Point::new(1.0, 0.0), rect, ppp);
        let y = self.to_screen(m * Point::new(0.0, 1.0), rect, ppp);
        Some(((a.distance(x) + a.distance(y)) / 2.0).max(1e-3))
    }

    /// The screen point source pixel `p` is drawn at.
    pub(crate) fn retouch_screen_of(
        &self,
        p: [f32; 2],
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<egui::Pos2> {
        let (m, _) = self.retouch_mapping()?;
        Some(self.to_screen(m * Point::new(f64::from(p[0]), f64::from(p[1])), rect, ppp))
    }

    /// Alt-click: set clone's source at world point `at`.
    pub(crate) fn set_clone_source(&mut self, at: Point) {
        let Some(p) = self.retouch_source_at(at) else {
            return;
        };
        if let Some(r) = self.retouch.as_mut() {
            r.source = Some(p);
            r.offset = None;
            r.brush = Brush::Clone;
        }
    }

    /// A press at world point `at`: start a dab. Clone with no source says how to
    /// set one instead.
    pub(crate) fn begin_dab(&mut self, at: Point) {
        let Some(p) = self.retouch_source_at(at) else {
            return;
        };
        let Some(r) = self.retouch.as_mut() else {
            return;
        };
        let offset = match r.brush {
            Brush::Heal => None,
            Brush::Clone => {
                let Some(src) = r.source else {
                    self.session
                        .info("Alt+click the picture to set where to copy from first");
                    return;
                };
                let o = match (r.aligned, r.offset) {
                    (true, Some(o)) => o,
                    _ => [src[0] - p[0], src[1] - p[1]],
                };
                if r.aligned {
                    r.offset = Some(o);
                }
                Some(o)
            }
        };
        r.stroke = Some(Stroke {
            last: p,
            start: r.pixels.clone(),
            offset,
            dirty: None,
            outside: false,
        });
        stamp(r, p);
    }

    /// The pointer moved to world point `at` with the button held: stamp along
    /// the way, a quarter of the size apart.
    pub(crate) fn continue_dab(&mut self, at: Point) {
        let Some(p) = self.retouch_source_at(at) else {
            if let Some(s) = self.retouch.as_mut().and_then(|r| r.stroke.as_mut()) {
                s.outside = true;
            }
            return;
        };
        let tiled = self
            .retouch_mapping()
            .is_some_and(|(_, fit)| fit == ImageFit::Tile);
        let Some(r) = self.retouch.as_mut() else {
            return;
        };
        let Some((last, outside)) = r.stroke.as_ref().map(|s| (s.last, s.outside)) else {
            return;
        };
        if outside {
            if let Some(s) = r.stroke.as_mut() {
                s.outside = false;
            }
            stamp(r, p);
            return;
        }
        let spacing = (r.size * 0.25).max(1.0);
        let wrap = tiled.then(|| (r.pixels.width() as f32, r.pixels.height() as f32));
        for q in dab_steps(last, p, spacing, wrap) {
            stamp(r, q);
        }
    }

    /// The release: the stroke becomes one dab, with the pixels it covered.
    pub(crate) fn end_dab(&mut self) {
        let Some(r) = self.retouch.as_mut() else {
            return;
        };
        let Some(s) = r.stroke.take() else { return };
        if let Some([x0, y0, x1, y1]) = s.dirty {
            let before = image::imageops::crop_imm(&s.start, x0, y0, x1 - x0, y1 - y0).to_image();
            r.dabs.push(Dab {
                x: x0,
                y: y0,
                before,
            });
        }
    }

    /// A cancel mid-dab: the stroke is dropped and the pixels go back to its
    /// press. Answers whether there was one.
    pub(crate) fn cancel_dab(&mut self) -> bool {
        let Some(r) = self.retouch.as_mut() else {
            return false;
        };
        let Some(s) = r.stroke.take() else {
            return false;
        };
        r.pixels = s.start;
        r.stale = true;
        true
    }

    /// Whether a dab is being painted.
    pub(crate) fn dabbing(&self) -> bool {
        self.retouch.as_ref().is_some_and(|r| r.stroke.is_some())
    }

    /// The canvas's press, drag and release while retouching: Alt-click sets
    /// clone's source, a press starts a dab, a drag paints it on, the release
    /// files it.
    pub(crate) fn retouch_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let frame = ui.input(|i| PointerFrame {
            pressed: i.pointer.primary_pressed() && resp.contains_pointer(),
            released: i.pointer.primary_released(),
            down: i.pointer.primary_down(),
            alt: i.modifiers.alt,
            at: i.pointer.latest_pos().map(|p| self.to_world(p, rect, ppp)),
        });
        self.retouch_pointer(frame);
    }

    /// One frame of [`Self::retouch_input`], in world space.
    pub(crate) fn retouch_pointer(&mut self, f: PointerFrame) {
        let mut released = f.released;
        // With a stroke open, a press in the same frame as a release is the
        // next stroke: the release files the open one first, and the new one
        // stays open while the button is down.
        if f.pressed && released && self.dabbing() {
            self.end_dab();
            released = false;
        }
        if f.pressed
            && let Some(w) = f.at
        {
            match f.alt {
                true => self.set_clone_source(w),
                false => self.begin_dab(w),
            }
        } else if self.dabbing()
            && f.down
            && let Some(w) = f.at
        {
            self.continue_dab(w);
        }
        // A stroke with no button down is over, whether or not its release was seen.
        if released || !f.down {
            self.end_dab();
        }
    }

    /// The brush on the canvas: a ring at its size, a white line over a dark
    /// one so it reads on any photograph, and in Clone the source as a dashed
    /// ring with a cross, travelling with the brush while Aligned holds. Only
    /// while the canvas is under the pointer, or a dab is being painted: over
    /// a card or a pill the pointer is the card's.
    pub(crate) fn draw_retouch_brush(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let Some(r) = &self.retouch else { return };
        let Some(scale) = self.retouch_scale(rect, ppp) else {
            return;
        };
        let held = r
            .stroke
            .is_some()
            .then(|| resp.interact_pointer_pos())
            .flatten();
        let Some(pointer) = resp.hover_pos().or(held).filter(|p| rect.contains(*p)) else {
            return;
        };
        let radius = (r.size / 2.0 * scale).max(2.0);
        let under = egui::Stroke::new(2.5, egui::Color32::from_black_alpha(160));
        let over = egui::Stroke::new(1.0, egui::Color32::WHITE);
        painter.circle_stroke(pointer, radius, under);
        painter.circle_stroke(pointer, radius, over);
        if r.brush != Brush::Clone {
            return;
        }
        let here = self.retouch_source_at(self.to_world(pointer, rect, ppp));
        let source = match (r.aligned, r.offset, here) {
            (true, Some(o), Some(h)) => Some([h[0] + o[0], h[1] + o[1]]),
            _ => r.source,
        };
        let Some(at) = source.and_then(|s| self.retouch_screen_of(s, rect, ppp)) else {
            return;
        };
        let ring: Vec<egui::Pos2> = (0..=48)
            .map(|i| {
                let t = i as f32 / 48.0 * std::f32::consts::TAU;
                at + egui::vec2(t.cos(), t.sin()) * radius
            })
            .collect();
        for stroke in [under, over] {
            crate::ui::dashed_poly(painter, &ring, stroke, crate::ui::Dash::Outline);
            let arm = (radius * 0.4).clamp(3.0, 8.0);
            painter.line_segment(
                [at - egui::vec2(arm, 0.0), at + egui::vec2(arm, 0.0)],
                stroke,
            );
            painter.line_segment(
                [at - egui::vec2(0.0, arm), at + egui::vec2(0.0, arm)],
                stroke,
            );
        }
    }
}

/// The stamps from `last` to `p`, `spacing` apart, `last` itself left out. On a
/// tiled picture (`wrap`, its size) the way runs the short way across a seam
/// and each stamp wraps back onto the picture, so a crossing is a short run,
/// not a streak back across the whole tile.
fn dab_steps(last: [f32; 2], p: [f32; 2], spacing: f32, wrap: Option<(f32, f32)>) -> Vec<[f32; 2]> {
    let (mut dx, mut dy) = (p[0] - last[0], p[1] - last[1]);
    if let Some((w, h)) = wrap {
        dx -= w * (dx / w).round();
        dy -= h * (dy / h).round();
    }
    let len = (dx * dx + dy * dy).sqrt();
    let steps = (len / spacing).floor() as usize;
    (1..=steps)
        .map(|i| {
            let t = i as f32 * spacing / len;
            let q = [last[0] + dx * t, last[1] + dy * t];
            match wrap {
                Some((w, h)) => [q[0].rem_euclid(w), q[1].rem_euclid(h)],
                None => q,
            }
        })
        .collect()
}

/// One stamp of the open stroke at source pixel `p`.
fn stamp(r: &mut Retouch, p: [f32; 2]) {
    let radius = r.size / 2.0;
    let Some(s) = r.stroke.as_mut() else { return };
    let touched = match (r.brush, s.offset) {
        (Brush::Clone, Some(o)) => clone_dab(&mut r.pixels, &s.start, p, radius, r.hardness, o),
        _ => heal_dab(&mut r.pixels, p, radius, r.hardness),
    };
    s.last = p;
    if let Some(b) = touched {
        s.dirty = Some(union(s.dirty, b));
        r.stale = true;
    }
}

/// Why *Retouch picture…* does nothing on the picture the mode is open on.
pub(crate) const ALREADY_RETOUCHING: &str = "Already retouching this picture";

/// Why an act that would move the document, or lose the dabs, waits while the
/// mode is open.
pub(crate) const FINISH_RETOUCH_FIRST: &str = "Apply or discard the retouch first";

/// The reason every pixel rewrite gives for a picture whose bytes are not here.
const MISSING: &str = "The picture's pixels are missing — replace it first";

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A grey field with a dark speck in the middle.
    fn specked() -> RgbaImage {
        let mut img = RgbaImage::from_pixel(64, 64, image::Rgba([180, 170, 160, 255]));
        for y in 30..34 {
            for x in 30..34 {
                img.put_pixel(x, y, image::Rgba([20, 20, 20, 255]));
            }
        }
        img
    }

    /// `]` and `[` move a small brush by at least a pixel, and stop at the ends.
    /// flip: `step_size` rounding the scaled size alone → fails at "2 grows".
    #[test]
    fn a_size_step_moves_a_small_brush_a_whole_pixel() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        let r = app.retouch.as_mut().expect("retouching");
        r.size = 2.0;
        r.step_size(true);
        assert_eq!(r.size, 3.0, "2 grows");
        r.step_size(false);
        assert_eq!(r.size, 2.0, "3 shrinks");
        r.step_size(false);
        assert_eq!(r.size, 2.0, "the floor holds");
        r.size = 500.0;
        r.step_size(true);
        assert_eq!(r.size, 500.0, "the ceiling holds");
    }

    /// A headless app in the retouch mode on a 40 × 20 rect showing a 4 × 2
    /// picture, red then blue, under Fill: ten units a pixel from (10, 10).
    pub(crate) fn retouching(ctx: &egui::Context) -> (MastikApp, NodeId) {
        use mastik_core::kurbo::Size;
        use mastik_core::{
            Document, Fill, IdSource, ImageEntry, ImageFormat, ImageSource, NodeKind, Operation,
            Transaction,
        };
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x9E7);
        let mut doc = Document::new(ids.mint());
        let page = doc.first_page();
        let rect = ids.mint();
        let px = RgbaImage::from_fn(4, 2, |x, _| match x < 2 {
            true => image::Rgba([255, 0, 0, 255]),
            false => image::Rgba([0, 0, 255, 255]),
        });
        let bytes = crate::pictures::encode(&px, crate::pictures::Out::Png)
            .expect("encodes")
            .bytes;
        let picture = crate::app::content_hash(&bytes);
        doc.apply(&Transaction(vec![
            Operation::AddImage {
                id: picture.clone(),
                entry: ImageEntry {
                    source: ImageSource::Embedded(bytes.into()),
                    format: ImageFormat::Png,
                    width: 4,
                    height: 2,
                },
            },
            Operation::CreateNode {
                id: rect,
                parent: page,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((10.0, 10.0))),
                name: None,
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::image::image_brush(picture).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.begin_retouch(rect, 0);
        let r = app.retouch.as_mut().expect("the mode opens");
        r.size = 2.0;
        r.hardness = 1.0;
        (app, rect)
    }

    /// The middle of source pixel `(x, y)` in world space, for `retouching`.
    fn pixel_at(x: u32, y: u32) -> Point {
        Point::new(15.0 + 10.0 * f64::from(x), 15.0 + 10.0 * f64::from(y))
    }

    /// A clone source on the red half and a dab started on the blue, held.
    fn dab_held(app: &mut MastikApp) {
        app.set_clone_source(pixel_at(0, 0));
        app.begin_dab(pixel_at(3, 0));
        assert!(app.dabbing(), "fixture: a dab held");
    }

    fn pixels(app: &MastikApp) -> RgbaImage {
        app.retouch.as_ref().expect("the mode").pixels.clone()
    }

    /// Escape (or a right-click) mid-dab drops the stroke and puts its pixels
    /// back, so nothing is left to paint on hover and the next Escape leaves.
    /// flip: `cancel_gesture` without `cancel_dab` → fails at "a gesture to cancel".
    #[test]
    fn a_cancel_mid_dab_puts_its_pixels_back() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        let before = pixels(&app);
        dab_held(&mut app);
        assert_ne!(pixels(&app), before, "fixture: the dab painted");
        assert!(app.cancel_gesture(&ctx), "a gesture to cancel");
        assert!(!app.dabbing(), "no stroke left");
        assert_eq!(pixels(&app), before, "the pixels as at the press");
        assert_eq!(app.retouch.as_ref().map(Retouch::dabs), Some(0));
    }

    /// The picture's fill names the image `fill` of `id` is drawn with now.
    fn shown_picture(app: &MastikApp, id: NodeId) -> mastik_core::ImageId {
        let node = app.session.display_node(id).expect("shown");
        match node.paint().fills.first().and_then(|f| f.brush.literal()) {
            Some(mastik_core::Brush::Image(b)) => b.image.id.clone(),
            _ => panic!("an image fill"),
        }
    }

    /// The preview repoints the layer at a stand-in holding the working pixels,
    /// moves to a fresh one after a dab, and comes back when another preview
    /// cleared it. flip: `refresh_retouch_preview` without its
    /// `!has_gesture_preview()` test → fails at "re-installed".
    #[test]
    fn the_preview_shows_the_working_pixels() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = retouching(&ctx);
        app.tend_retouch();
        let first = app.retouch.as_ref().expect("the mode").stand_in.clone();
        assert_eq!(
            shown_picture(&app, id),
            first,
            "the layer shows the stand-in"
        );
        dab_held(&mut app);
        app.end_dab();
        app.tend_retouch();
        let r = app.retouch.as_ref().expect("the mode");
        assert_ne!(r.stand_in, first, "a dab moves to a fresh stand-in");
        assert_eq!(shown_picture(&app, id), r.stand_in);
        let held = app.canvas.images().get(&r.stand_in).expect("cached");
        assert_eq!(held.data.data(), r.pixels.as_raw().as_slice(), "the dab");
        app.session.clear_gesture_preview();
        app.tend_retouch();
        assert!(app.session.has_gesture_preview(), "re-installed");
        assert_eq!(
            shown_picture(&app, id),
            app.retouch.as_ref().unwrap().stand_in
        );
    }

    /// The preview draws the working pixels framed over the layer's box: the
    /// cloned red lands at source pixel (3, 0), world (45, 15), and (3, 1) below
    /// it stays blue. flip: the scene's `framing_of` reading only the document's
    /// table (the stand-in drawn unframed) → fails at "the dab, where its pixel
    /// is drawn".
    #[test]
    fn the_preview_draws_the_dab_where_its_pixel_is() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        let vp = mastik_render::Viewport {
            view: mastik_core::kurbo::Rect::new(0.0, 0.0, 60.0, 40.0),
            pixel_size: (60, 40),
        };
        let drawn = |app: &MastikApp, x: usize, y: usize| {
            let (doc, res, overrides) = app.session.render_inputs();
            let (rgba, w, _) = mastik_render::VelloCpuRenderer::new().render_subtrees_with(
                doc,
                res,
                &vp,
                app.canvas.images(),
                &[app.session.page],
                overrides,
            );
            // Which of red and blue it is, past the sampler's blend at an edge.
            let i = (y * w as usize + x) * 4;
            match (rgba[i], rgba[i + 2]) {
                (r, b) if r > 200 && b < 55 => "red",
                (r, b) if b > 200 && r < 55 => "blue",
                _ => "neither",
            }
        };
        app.tend_retouch();
        assert_eq!(drawn(&app, 45, 15), "blue", "fixture: blue before");
        dab_held(&mut app);
        app.end_dab();
        assert_eq!(
            pixels(&app).get_pixel(3, 0).0,
            [255, 0, 0, 255],
            "fixture: the dab cloned red"
        );
        app.tend_retouch();
        assert_eq!(
            drawn(&app, 45, 15),
            "red",
            "the dab, where its pixel is drawn"
        );
        assert_eq!(drawn(&app, 45, 25), "blue", "the row below untouched");
    }

    /// With no dab held, a right-click leaves the mode's preview standing.
    /// flip: `retouch_preview_standing` answering `false` → fails at "nothing
    /// was in flight".
    #[test]
    fn a_right_click_leaves_the_retouch_preview_standing() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        app.tend_retouch();
        assert!(
            app.session.has_gesture_preview(),
            "fixture: the preview is up"
        );
        assert!(!app.cancel_gesture(&ctx), "nothing was in flight");
        assert!(app.session.has_gesture_preview(), "the preview stays");
        assert!(app.retouch.is_some(), "the mode stays open");
    }

    /// Ctrl+Z and Enter with a dab still held do nothing to it: the dab files
    /// whole on release and the mode's history stays whole.
    /// flip: `dispatch` answering Undo and Enter while `dabbing` → fails at "Enter
    /// left the mode open".
    #[test]
    fn undo_and_enter_wait_for_the_dab_being_painted() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        let original = pixels(&app);
        app.set_clone_source(pixel_at(0, 0));
        app.begin_dab(pixel_at(2, 0));
        app.end_dab();
        dab_held(&mut app);
        app.dispatch(&ctx, crate::input::Action::Undo);
        app.dispatch(&ctx, crate::input::Action::Enter);
        assert!(app.retouch.is_some(), "Enter left the mode open");
        app.end_dab();
        assert_eq!(
            app.retouch.as_ref().map(Retouch::dabs),
            Some(2),
            "the filed dab kept"
        );
        app.undo_dab();
        app.undo_dab();
        assert_eq!(pixels(&app), original, "every dab taken back");
    }

    /// The top bar's Undo takes back a dab, as `Ctrl+Z` does, and its Redo and a
    /// History row's click wait: none moves the document under the mode.
    /// flip: `MastikApp::undo` without its retouch arm → fails at "a dab taken
    /// back".
    #[test]
    fn the_buttons_and_history_rows_leave_the_document_while_retouching() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = retouching(&ctx);
        // A step to undo, taken with the mode set aside and then caught up to it.
        let mode = app.retouch.take();
        assert!(app.session.commit(mastik_core::Transaction(vec![
            mastik_core::Operation::SetName {
                id: rect,
                name: "Photo".into(),
            }
        ])));
        app.retouch = mode;
        if let Some(r) = app.retouch.as_mut() {
            r.revision = app.session.revision();
        }
        let depth = app.session.history.done().count();
        assert!(depth > 0, "fixture: a step to undo");
        app.set_clone_source(pixel_at(0, 0));
        app.begin_dab(pixel_at(2, 0));
        app.end_dab();
        app.begin_dab(pixel_at(3, 0));
        app.end_dab();
        app.undo();
        assert_eq!(
            app.retouch.as_ref().map(Retouch::dabs),
            Some(1),
            "a dab taken back"
        );
        app.redo();
        app.jump_history(None);
        assert_eq!(
            app.session.history.done().count(),
            depth,
            "the document stays"
        );
        assert_eq!(app.session.status().text, FINISH_RETOUCH_FIRST);
        app.tend_retouch();
        assert_eq!(
            app.retouch.as_ref().map(Retouch::dabs),
            Some(1),
            "the dab kept"
        );
    }

    /// *Retouch picture…* again on the picture being retouched keeps its dabs.
    /// flip: `begin_retouch` opening afresh over the mode → fails at "kept".
    #[test]
    fn retouch_again_on_the_same_picture_keeps_the_dabs() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = retouching(&ctx);
        dab_held(&mut app);
        app.end_dab();
        app.begin_retouch(rect, 0);
        assert_eq!(app.retouch.as_ref().map(Retouch::dabs), Some(1), "kept");
    }

    /// A release and the next press in one frame file the open stroke, then
    /// start the next, which paints on while the button stays down.
    ///
    /// flip: `retouch_pointer` without its release-first arm → fails at "the
    /// second still painting" (the first was overwritten unfiled, the second
    /// filed at once).
    #[test]
    fn a_release_and_a_press_in_one_frame_are_two_strokes() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        app.set_clone_source(pixel_at(0, 0));
        let frame = |pressed, released, down, at| PointerFrame {
            pressed,
            released,
            down,
            alt: false,
            at: Some(at),
        };
        app.retouch_pointer(frame(true, false, true, pixel_at(2, 0)));
        assert!(app.dabbing(), "fixture: a stroke open");
        app.retouch_pointer(frame(true, true, true, pixel_at(3, 0)));
        assert_eq!(
            app.retouch.as_ref().map(Retouch::dabs),
            Some(1),
            "the first stroke filed"
        );
        assert!(app.dabbing(), "the second still painting");
        app.retouch_pointer(frame(false, true, false, pixel_at(3, 1)));
        assert_eq!(
            app.retouch.as_ref().map(Retouch::dabs),
            Some(2),
            "both filed"
        );
    }

    /// *Retouch picture…* stays shut while the last Apply is still encoding, so
    /// no dabs are painted on the pixels that rewrite replaces.
    /// flip: `retouch_refusal` without its `picture_job` term → fails at "refused".
    #[test]
    fn retouch_waits_for_the_last_apply() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = retouching(&ctx);
        dab_held(&mut app);
        app.end_dab();
        app.finish_retouch();
        assert!(app.retouch.is_none(), "fixture: applied");
        assert!(app.picture_job.is_some(), "fixture: encoding");
        assert_eq!(
            app.retouch_refusal(rect, 0),
            Some(crate::pictures::STILL_REWRITING),
            "refused"
        );
        app.begin_retouch(rect, 0);
        assert!(app.retouch.is_none(), "not opened");
    }

    /// Dabs not yet applied, and an applied retouch still encoding, are unsaved
    /// work, and a window close waits for them with a status: the card's *Save*
    /// could not keep them.
    /// flip: `any_unsaved` without `retouch_unsaved` → fails at "dabs count";
    /// `handle_close_request` without its retouch arm → fails at "held, not asked".
    #[test]
    fn retouching_holds_a_window_close() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = retouching(&ctx);
        app.session.mark_clean();
        assert!(!app.any_unsaved(), "fixture: nothing painted");
        dab_held(&mut app);
        app.end_dab();
        assert!(app.any_unsaved(), "dabs count");
        let close = |app: &mut MastikApp| {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .events = vec![egui::ViewportEvent::Close];
            let _ = ctx.run_ui(input, |ui| app.handle_close_request(ui.ctx()));
        };
        close(&mut app);
        assert!(!app.modals.confirming_close, "held, not asked");
        assert_eq!(
            app.session.status().text,
            "Apply or discard the retouch first"
        );
        assert!(app.retouch.is_some(), "the dabs kept");
        app.finish_retouch();
        assert!(app.any_unsaved(), "an encode pending counts");
        close(&mut app);
        assert!(!app.modals.confirming_close, "held while it encodes");
        assert_eq!(app.session.status().text, crate::pictures::STILL_REWRITING);
    }

    /// Cloning a transparent black pixel half onto opaque white leaves white at
    /// half its opacity, not grey.
    /// flip: `blend` lerping each straight-alpha channel → fails at "no fringe".
    #[test]
    fn a_soft_clone_from_transparency_leaves_no_dark_fringe() {
        let half = blend([255, 255, 255, 255], [0, 0, 0, 0], 0.5);
        assert_eq!(&half[..3], &[255, 255, 255], "no fringe: {half:?}");
        assert_eq!(half[3], 128);
        assert_eq!(
            blend([10, 20, 30, 255], [200, 100, 50, 255], 1.0),
            [200, 100, 50, 255]
        );
    }

    /// On a tiled picture a drag across the seam stamps a short run either side
    /// of it, wrapped onto the picture, not a streak back across the tile.
    /// flip: `dab_steps` stepping the raw source delta → fails at "nowhere mid-tile".
    #[test]
    fn a_seam_crossing_on_a_tile_stamps_only_near_the_seam() {
        let steps = dab_steps([398.0, 10.0], [2.0, 10.0], 1.0, Some((400.0, 400.0)));
        assert!(!steps.is_empty(), "the crossing stamps");
        assert!(
            steps.iter().all(|q| q[0] < 5.0 || q[0] > 395.0),
            "nowhere mid-tile: {steps:?}"
        );
        assert!(
            steps.iter().all(|q| (0.0..400.0).contains(&q[0])),
            "on the picture"
        );
        let plain = dab_steps([10.0, 10.0], [20.0, 10.0], 5.0, None);
        assert_eq!(plain, vec![[15.0, 10.0], [20.0, 10.0]]);
    }

    /// Healing over a speck on an even ground takes the speck out and leaves
    /// what is past the dab alone.
    #[test]
    fn healing_takes_a_speck_out() {
        let mut img = specked();
        let b = heal_dab(&mut img, [32.0, 32.0], 6.0, 0.6).expect("heals");
        let p = img.get_pixel(32, 32).0;
        assert!(
            (i32::from(p[0]) - 180).abs() <= 3,
            "the speck is gone: {p:?}"
        );
        assert_eq!(
            img.get_pixel(2, 2).0,
            [180, 170, 160, 255],
            "far pixels untouched"
        );
        assert!(b[0] <= 26 && b[2] >= 38, "the region covers the dab: {b:?}");
    }

    /// Healing beside transparency fades white toward clear, never through
    /// grey: every pixel the dab leaves visible is still white.
    ///
    /// flip: `heal_dab` solving on straight colour → fails at "no fringe".
    #[test]
    fn healing_beside_transparency_leaves_no_dark_fringe() {
        // White, with its lower right quarter clear: every patch round the dab
        // has less of the clear corner on its ring than the dab has.
        let mut img = RgbaImage::from_fn(64, 64, |x, y| match x < 32 || y < 32 {
            true => image::Rgba([255, 255, 255, 255]),
            false => image::Rgba([0, 0, 0, 0]),
        });
        let b = heal_dab(&mut img, [30.0, 30.0], 4.0, 0.6).expect("heals");
        let mut faded = 0;
        for y in b[1]..b[3] {
            for x in b[0]..b[2] {
                let p = img.get_pixel(x, y).0;
                if p[3] > 0 {
                    assert!(
                        p[..3].iter().all(|c| *c >= 254),
                        "no fringe at {x},{y}: {p:?}"
                    );
                }
                faded += usize::from(p[3] > 0 && p[3] < 255);
            }
        }
        assert!(faded > 0, "fixture: the dab took in the clear side");
    }

    /// On a ramp the healed pixel meets its own surroundings, not the patch's:
    /// the Poisson blend carries the edge's difference inward.
    ///
    /// flip: dropping `delta` from the healed pixel → fails at "meets the ramp".
    #[test]
    fn healing_on_a_ramp_meets_the_surroundings() {
        // Rising both ways at different rates, so no patch in any of the eight
        // directions has the dab's own tones.
        let ramp = |x: u32, y: u32| (x + 2 * y + 20) as u8;
        let mut img = RgbaImage::from_fn(96, 64, |x, y| image::Rgba([ramp(x, y), 100, 100, 255]));
        img.put_pixel(48, 32, image::Rgba([0, 0, 0, 255]));
        heal_dab(&mut img, [48.5, 32.5], 5.0, 0.8).expect("heals");
        let got = i32::from(img.get_pixel(48, 32).0[0]);
        assert!(
            (got - i32::from(ramp(48, 32))).abs() <= 3,
            "meets the ramp: {got}"
        );
    }

    /// Clone copies from the offset, softly at the edge, and stops at the
    /// picture's edge.
    #[test]
    fn cloning_copies_from_the_offset() {
        let from = RgbaImage::from_fn(40, 40, |x, _| {
            image::Rgba([if x < 10 { 255 } else { 0 }, 0, 0, 255])
        });
        let mut img = from.clone();
        clone_dab(&mut img, &from, [30.0, 20.0], 4.0, 1.0, [-25.0, 0.0]).expect("clones");
        assert_eq!(
            img.get_pixel(30, 20).0[0],
            255,
            "copied from ten left of the edge"
        );
        assert_eq!(img.get_pixel(20, 20).0[0], 0, "outside the dab untouched");
    }

    /// The falloff is full in the core, nothing at the edge, and falls between.
    #[test]
    fn the_falloff_runs_from_the_core_to_the_edge() {
        assert_eq!(falloff(1.0, 10.0, 0.5), 1.0);
        assert_eq!(falloff(10.0, 10.0, 0.5), 0.0);
        let mid = falloff(7.5, 10.0, 0.5);
        assert!(mid > 0.0 && mid < 1.0);
        assert_eq!(
            falloff(9.99, 10.0, 1.0),
            1.0,
            "a hard brush paints to its edge"
        );
    }

    /// A world point maps through the layer and the framing to a source pixel;
    /// off the picture is nothing, except on a tile, which wraps.
    #[test]
    fn a_press_maps_to_a_source_pixel() {
        let world = Affine::translate((100.0, 50.0));
        let framing = Affine::scale(2.0);
        let at = Point::new(120.0, 70.0);
        assert_eq!(
            to_source(world, framing, ImageFit::Fill, (40, 40), at),
            Some([10.0, 10.0])
        );
        let off = Point::new(300.0, 70.0);
        assert_eq!(
            to_source(world, framing, ImageFit::Fill, (40, 40), off),
            None
        );
        assert_eq!(
            to_source(world, framing, ImageFit::Tile, (40, 40), off),
            Some([20.0, 10.0])
        );
    }
}
