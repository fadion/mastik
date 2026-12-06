//! CPU backend: `vello_cpu` — deterministic output for export, CI, and headless
//! (`mastik serve`) (§6.3). No GPU. Drives all PNG export, so a raster is
//! reproducible without a device.
//!
//! Byte-comparable across machines of one architecture only because the SIMD
//! level is pinned (see [`export_settings`]): a stroked path rasterizes
//! differently under AVX2 or NEON than under SSE4.2 or the scalar fallback. Every
//! other primitive is level-invariant. The pin is on the export path alone;
//! [`rasterize_glyph_run`] keeps the detected level.
//!
//! The pin is `Level::baseline()`, which is target-derived (the fallback on
//! x86_64, NEON on aarch64), so bytes still differ between architectures; a
//! stroked path is also the only primitive a `vello_cpu` bump moves. The PNG
//! golden is compared within a tolerance for both reasons.

use crate::color;
use crate::images::ImageStore;
use crate::renderer::{RenderOverrides, Viewport};
use crate::scene::{self, ClipRule, ScenePainter, StrokePaint, TextRun};
use kurbo::{Affine, BezPath, Rect, Shape, Stroke};
use mastik_core::peniko::{
    BlendMode, Brush as BackendBrush, Color, Compose, Fill as VelloFill, ImageSampler, Mix,
};
use mastik_core::{Brush, Document, Effect, Resolved};
use rustc_hash::FxHashMap;
use std::ops::Range;
use vello_cpu::{
    Glyph, Image as CpuImage, ImageSource, Level, Pixmap, RasterizerSettings, RenderContext,
    RenderSettings, Resources,
};

/// The rasterizer settings every export uses, with the SIMD level pinned to
/// [`Level::baseline`] rather than detected (§15 D304).
///
/// A detected level would let two machines of one architecture export different
/// strokes. `baseline()` rather than `Level::fallback()`, which needs a
/// `fearless_simd` feature `vello_cpu` does not re-export and may still be
/// auto-vectorised. `num_threads` is 0, as `multithreading` is off; both fields are
/// named so a field added upstream fails to compile instead of defaulting.
///
/// Export only: [`rasterize_glyph_run`] keeps the detected level, as its strips are
/// never compared.
fn export_settings() -> RenderSettings {
    RenderSettings {
        level: Level::baseline(),
        num_threads: 0,
    }
}

/// Every rasterizer setting spelled out, so a golden cannot move on an upstream
/// default (§15 D414). Used by every path, not just export.
///
/// The values are chosen, not inherited: `OptimizeSpeed` because the speed/quality
/// `match` is behind `cfg(all(u8_pipeline, f32_pipeline))` and only `u8_pipeline`
/// is on, so the field is inert; `Replace` because a [`PlayRaster`]'s
/// [`Pixmap`] is kept from frame to frame and every pixel must be written, or a
/// transparent part shows the last frame; `Rgba8` because [`color::straight_rgba8_from_premul`] reads the
/// buffer as premultiplied RGBA8 (load-bearing); a zero `offset` because the
/// context and the pixmap are always the same size.
fn raster_settings() -> RasterizerSettings {
    RasterizerSettings {
        render_mode: vello_cpu::RenderMode::OptimizeSpeed,
        composite_mode: vello_cpu::CompositeMode::Replace,
        pixel_format: vello_cpu::PixelFormat::Rgba8,
        offset: (0, 0),
    }
}

#[derive(Default)]
pub struct VelloCpuRenderer;

impl VelloCpuRenderer {
    pub fn new() -> Self {
        Self
    }

    /// Render `page` in `vp` to a straight-alpha RGBA8 buffer, returning
    /// `(rgba, w, h)`. No GPU; used by `mastik-export` PNG. The base transform maps
    /// the world-space `vp.view` onto the pixel grid.
    pub fn render_to_rgba(
        &mut self,
        doc: &Document,
        res: &Resolved,
        vp: &Viewport,
        images: &ImageStore,
        page: mastik_core::NodeId,
    ) -> (Vec<u8>, u32, u32) {
        self.render_subtrees_to_rgba(doc, res, vp, images, &[page])
    }

    /// [`Self::render_to_rgba`] restricted to these subtrees: the raster half of
    /// `scene::build_of`, and what an export of a selection needs. The whole-page
    /// call is one call of this, so there is one spelling of the walk.
    pub fn render_subtrees_to_rgba(
        &mut self,
        doc: &Document,
        res: &Resolved,
        vp: &Viewport,
        images: &ImageStore,
        origins: &[mastik_core::NodeId],
    ) -> (Vec<u8>, u32, u32) {
        self.render_subtrees_with(doc, res, vp, images, origins, &RenderOverrides::default())
    }

    /// [`Self::render_subtrees_to_rgba`] drawn through `overrides`, as the canvas
    /// draws a preview — the contrast check's backdrop is a page with one layer
    /// hidden.
    pub fn render_subtrees_with(
        &mut self,
        doc: &Document,
        res: &Resolved,
        vp: &Viewport,
        images: &ImageStore,
        origins: &[mastik_core::NodeId],
        overrides: &RenderOverrides,
    ) -> (Vec<u8>, u32, u32) {
        Self::render_with(vp, images, |painter| {
            scene::build_of(doc, res, vp, overrides, origins, painter)
        })
    }

    /// A pattern's tiles over `cover`, a box in the filled layer's own space that
    /// `vp` views, unmasked (`scene::build_pattern`), as straight-alpha RGBA8.
    pub fn render_pattern_to_rgba(
        &mut self,
        doc: &Document,
        res: &Resolved,
        vp: &Viewport,
        images: &ImageStore,
        pattern: &mastik_core::pattern::PatternPaint,
        cover: Rect,
    ) -> (Vec<u8>, u32, u32) {
        Self::render_with(vp, images, |painter| {
            scene::build_pattern(doc, res, vp, pattern, cover, painter)
        })
    }

    /// `build` driven through a CPU painter over `vp`, as straight-alpha RGBA8.
    fn render_with(
        vp: &Viewport,
        images: &ImageStore,
        build: impl FnOnce(&mut CpuPainter<'_>),
    ) -> (Vec<u8>, u32, u32) {
        let (w, h) = vp.pixel_size;
        let mut ctx = RenderContext::new_with(w as u16, h as u16, export_settings());

        // From `scene`, not rebuilt: the walk snaps boxes onto the grid this
        // transform defines, so a drifted copy would round to a grid nothing uses.
        let base = scene::device_base(vp);

        let mut resources = Resources::new();
        {
            let mut painter = CpuPainter {
                images,
                image_memo: FxHashMap::default(),
                root: &mut ctx,
                page: None,
                fx: Vec::new(),
                base,
                resources: &mut resources,
            };
            build(&mut painter);
        }

        ctx.flush();
        let mut pixmap = Pixmap::new(w as u16, h as u16);
        ctx.render_with(&mut pixmap, &mut resources, raster_settings());

        let straight = color::straight_rgba8_from_premul(pixmap.data_as_u8_slice());
        (straight, w, h)
    }

    /// One frame of a prototype's play, `scene` over the played copy, drawn at
    /// `scale` pixels per screen unit to a straight-alpha RGBA8 buffer: a video's
    /// frame from a take, and the reference the GPU shells draw the same as.
    pub fn render_play_to_rgba(
        &mut self,
        doc: &Document,
        res: &Resolved,
        images: &ImageStore,
        scene: &mastik_play::Scene,
        scale: f64,
    ) -> (Vec<u8>, u32, u32) {
        let vp = crate::play::viewport(scene, scale);
        let patches = crate::play::overrides(doc, res, scene);
        let (w, h) = vp.pixel_size;
        let mut ctx = RenderContext::new_with(w as u16, h as u16, export_settings());
        let mut resources = Resources::new();
        {
            let mut painter = CpuPainter {
                images,
                image_memo: FxHashMap::default(),
                root: &mut ctx,
                page: None,
                fx: Vec::new(),
                base: scene::device_base(&vp),
                resources: &mut resources,
            };
            crate::play::build(doc, res, &vp, &patches, scene, &mut painter);
        }
        ctx.flush();
        let mut pixmap = Pixmap::new(w as u16, h as u16);
        ctx.render_with(&mut pixmap, &mut resources, raster_settings());
        let straight = color::straight_rgba8_from_premul(pixmap.data_as_u8_slice());
        (straight, w, h)
    }
}

/// A prototype player's CPU surface, kept from frame to frame: the render
/// context, its resources and the pixmap are reused while the size holds, and the
/// pixels straightened in place, so a frame allocates nothing of its own size.
/// The pixels are [`VelloCpuRenderer::render_play_to_rgba`]'s for the same view.
pub struct PlayRaster {
    ctx: RenderContext,
    resources: Resources,
    pixmap: Pixmap,
}

impl Default for PlayRaster {
    fn default() -> Self {
        Self {
            ctx: RenderContext::new_with(1, 1, export_settings()),
            resources: Resources::new(),
            pixmap: Pixmap::new(1, 1),
        }
    }
}

impl PlayRaster {
    /// Draw `vp`'s view of `scene` over the played copy and answer its
    /// straight-alpha RGBA8 pixels, `vp.pixel_size` (each side at least 1, at
    /// most [`MAX_RASTER_SIDE`]).
    pub fn render(
        &mut self,
        doc: &Document,
        res: &Resolved,
        images: &ImageStore,
        scene: &mastik_play::Scene,
        vp: &Viewport,
    ) -> &[u8] {
        self.render_rows(doc, res, images, scene, vp, 0..vp.pixel_size.1)
    }

    /// Draw only `rows` of `vp` (at least one), as the whole of `vp` draws them:
    /// `vp.pixel_size.0` wide and `rows.len()` tall. An effect buffer is limited
    /// and budgeted by the whole window, not the strip, so a shadow or blur
    /// crossing the strip's edge is not cut there.
    pub fn render_rows(
        &mut self,
        doc: &Document,
        res: &Resolved,
        images: &ImageStore,
        scene: &mastik_play::Scene,
        vp: &Viewport,
        rows: Range<u32>,
    ) -> &[u8] {
        let side = |v: u32| v.clamp(1, MAX_RASTER_SIDE) as u16;
        let (w, whole) = (side(vp.pixel_size.0), u32::from(side(vp.pixel_size.1)));
        let top = rows.start.min(whole - 1);
        let h = side(rows.end.min(whole).saturating_sub(top));
        // The window's own edges where the strip reaches them, so a whole draw
        // keeps its view exactly.
        let y = |row: u32| match row {
            0 => vp.view.y0,
            r if r >= whole => vp.view.y1,
            r => vp.view.y0 + f64::from(r) * vp.view.height() / f64::from(whole),
        };
        let vp = Viewport {
            view: Rect::new(vp.view.x0, y(top), vp.view.x1, y(top + u32::from(h))),
            pixel_size: (u32::from(w), u32::from(h)),
        };
        let page = Rect::new(0.0, -f64::from(top), f64::from(w), f64::from(whole - top));
        self.ctx.reset_and_resize(w, h);
        if (self.pixmap.width(), self.pixmap.height()) != (w, h) {
            self.pixmap.resize(w, h);
        }
        let patches = crate::play::overrides(doc, res, scene);
        {
            let mut painter = CpuPainter {
                images,
                image_memo: FxHashMap::default(),
                root: &mut self.ctx,
                page: Some(page),
                fx: Vec::new(),
                base: scene::device_base(&vp),
                resources: &mut self.resources,
            };
            crate::play::build(doc, res, &vp, &patches, scene, &mut painter);
        }
        self.ctx.flush();
        self.ctx
            .render_with(&mut self.pixmap, &mut self.resources, raster_settings());
        let px = self.pixmap.data_as_u8_slice_mut();
        color::straighten_rgba8(px);
        px
    }
}

/// The widest or tallest buffer `vello_cpu` can be asked for, in pixels.
///
/// 65408 is `511 × 128`, both factors vello's (§15 D434, D586): the depth buffer
/// holds one bucket per `DEPTH_BUCKET_WIDTH = 128` pixels and `bucket_span`
/// computes `index as u16 * DEPTH_BUCKET_WIDTH`, so 511 is the highest bucket
/// index that cannot overflow a `u16`. It is also a multiple of 4, which
/// `snap_to_tile_coordinates` needs.
///
/// Not `u16::MAX`, the one value the backend cannot take. Neither of vello's
/// constants is public, so an upgrade can silently invalidate this; the stand-in
/// gate is a test that renders at the cap on both axes (`mastik-export`'s
/// `a_raster_at_the_cap_renders_on_either_axis`, and
/// `a_strip_too_big_for_the_backend_is_refused_rather_than_truncated` below).
/// `png::MAX_RASTER_SIDE` is an alias of this.
pub const MAX_RASTER_SIDE: u32 = 511 * 128;

/// Rasterize one glyph run into a straight-alpha RGBA8 buffer `w`×`h` pixels,
/// **white ink on transparent** — a coverage strip, not a finished drawing.
///
/// This is the font picker's preview row (§5.4a). White rather than themed
/// because the colour is the caller's (hover, disabled, theme), so one cached
/// image is tinted per draw.
///
/// `transform` maps the run's own coordinates (x along the run, y on the
/// baseline) into this buffer's pixels, so a caller working in points passes the
/// display scale in here.
///
/// `None` for a size this backend cannot hold, rather than a truncated buffer:
/// `RenderContext` and `Pixmap` take `u16` dimensions and a bare `as u16` wraps,
/// leaving a buffer that does not match the caller's `ColorImage` (§15 D586). The
/// font picker's fallback is to draw the name in the UI font.
pub fn rasterize_glyph_run(
    run: &mastik_core::GlyphRun,
    transform: Affine,
    w: u32,
    h: u32,
) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w > MAX_RASTER_SIDE || h > MAX_RASTER_SIDE {
        return None;
    }
    let (w, h) = (w as u16, h as u16);
    let mut ctx = RenderContext::new(w, h);
    let mut resources = Resources::new();
    ctx.set_transform(transform);
    ctx.set_paint(Color::WHITE);
    ctx.glyph_run(&mut resources, &run.font)
        .font_size(run.font_size)
        .normalized_coords(&run.coords)
        .fill_glyphs(run.glyphs.iter().map(|g| Glyph {
            id: g.id,
            x: g.x,
            y: g.y,
        }));
    ctx.flush();
    let mut pixmap = Pixmap::new(w, h);
    ctx.render_with(&mut pixmap, &mut resources, raster_settings());
    Some(color::straight_rgba8_from_premul(pixmap.data_as_u8_slice()))
}

/// Fill `art`'s paths, bottom first, into a straight-alpha RGBA8 buffer `w`×`h`
/// pixels, one pixel per unit — a picture drawn from vector art, as *Fill with
/// content*'s avatars are. `None` for a size this backend cannot hold.
pub fn rasterize_paths(w: u32, h: u32, art: &[(BezPath, Color)]) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w > MAX_RASTER_SIDE || h > MAX_RASTER_SIDE {
        return None;
    }
    let (w, h) = (w as u16, h as u16);
    let mut ctx = RenderContext::new_with(w, h, export_settings());
    let mut resources = Resources::new();
    for (path, colour) in art {
        ctx.set_paint(*colour);
        ctx.fill_path(path);
    }
    ctx.flush();
    let mut pixmap = Pixmap::new(w, h);
    ctx.render_with(&mut pixmap, &mut resources, raster_settings());
    Some(color::straight_rgba8_from_premul(pixmap.data_as_u8_slice()))
}

struct CpuPainter<'a> {
    /// Decoded images, keyed by the id a fill refers to.
    images: &'a ImageStore,
    /// `ImageSource`s built this render, by blob — see [`CpuPainter::premultiplied`].
    image_memo: FxHashMap<u64, ImageSource>,
    /// The page. Drawing goes here whenever no effect layer is open.
    root: &'a mut RenderContext,
    /// The whole drawing's device rect when `root` holds only a strip of it,
    /// `None` when `root` is the whole: an effect buffer is limited and
    /// budgeted by this, so a strip's buffers are the whole drawing's.
    page: Option<Rect>,
    /// One frame per open effect layer, innermost last — see
    /// [`CpuPainter::push_effect_layer`].
    ///
    /// Offscreen contexts rather than `vello_cpu`'s own filter layers: those cover
    /// only two of the four effects and the GPU backend has none, so one mechanism
    /// on both backends wins (see `crate::effects`).
    fx: Vec<FxFrame>,
    /// world → pixel transform applied on top of each node's world transform.
    ///
    /// Current, not the page's: an open effect layer's buffer has its own origin,
    /// so pushing one replaces this and popping restores the saved value.
    base: Affine,
    /// Glyph atlas/scratch resources for text runs.
    resources: &'a mut Resources,
}

/// One open effect layer: where its buffer sits and what to do to it on the way
/// out.
struct FxFrame {
    ctx: RenderContext,
    /// Device-space top-left of `ctx`'s buffer, in the *enclosing* target's
    /// pixels.
    origin: (i32, i32),
    size: (u16, u16),
    effects: Vec<mastik_core::Keyed<Effect>>,
    /// The enclosing target's `base`, put back when this layer pops.
    saved_base: Affine,
    /// Buffer pixels per document unit along each axis: what turns an authored
    /// blur radius into a kernel and an offset into pixels. Device pixels divided
    /// by [`Self::downscale`].
    scale: (f64, f64),
    /// How many device pixels one buffer pixel covers (`effect::buffer_downscale`);
    /// `1.0` unless the layer is heavily blurred.
    downscale: f64,
    /// A buffer pixel's corner → the layer's own space, where noise lives.
    to_local: Affine,
    /// How many ordinary layers are open inside this one; what tells `pop_layer`
    /// which kind of layer it is closing (see [`CpuPainter::opened_ordinary`]).
    depth: usize,
    /// What is done to the buffer before it is painted back.
    pass: Pass,
}

/// What an [`FxFrame`]'s buffer goes through on the way out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// The effect stack, the layer included.
    Effects,
    /// Only the shadows the layer casts (`push_shadow_layer`).
    Shadows,
    /// A glass's passes (`effects::run_glass`) over a buffer whose bottom half,
    /// from row `top`, holds the outline; the top half alone is painted back,
    /// and drawing into it is clipped to it until the pop.
    Glass {
        part: crate::effects::GlassPart,
        top: u16,
    },
    /// Turned into its luminance as alpha and composited `DestIn`: a luminance
    /// mask, which `vello_cpu` has no drawn-layer form of.
    Luminance,
}

/// Premultiplied RGBA to a luminance mask in place: each pixel becomes black at
/// alpha `lum(rgb) × a`. On premultiplied values that is the weighted sum itself.
fn luminance_to_alpha(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let lum = 0.2125 * f32::from(px[0]) + 0.7154 * f32::from(px[1]) + 0.0721 * f32::from(px[2]);
        let a = (lum.round() as u8).min(px[3]);
        px.copy_from_slice(&[0, 0, 0, a]);
    }
}

impl CpuPainter<'_> {
    /// The context drawing currently goes to: the innermost open effect layer, or
    /// the page.
    fn ctx(&mut self) -> &mut RenderContext {
        match self.fx.last_mut() {
            Some(f) => &mut f.ctx,
            None => self.root,
        }
    }

    /// [`Self::ctx`] and the glyph resources together, for the one call that
    /// needs both at once.
    fn split(&mut self) -> (&mut RenderContext, &mut Resources) {
        let ctx = match self.fx.last_mut() {
            Some(f) => &mut f.ctx,
            None => &mut *self.root,
        };
        (ctx, &mut *self.resources)
    }

    /// Record that an ordinary layer has opened inside the innermost effect
    /// layer, so [`ScenePainter::pop_layer`] can tell the two apart.
    ///
    /// Without this the pops mis-pair, and `vello_cpu` panics at `flush`. The walk
    /// pushes an effect layer outside the clip and the opacity (§6.4), so a shadow
    /// with `opacity < 1` or `clip` opens an ordinary layer inside the effect one;
    /// closing the effect frame on that inner pop would leave the ordinary layer
    /// open forever (§15 D338).
    fn opened_ordinary(&mut self) {
        if let Some(f) = self.fx.last_mut() {
            f.depth += 1;
        }
    }

    /// Sets the paint (solid, gradient or image) and its transform; returns the
    /// opacity the draw owes as a layer ([`Self::painted`]), or `None` when the
    /// brush resolved to nothing (an image the store has no pixels for) and the
    /// caller skips the draw.
    ///
    /// An image's alpha comes back rather than going on the sampler: `vello_cpu`
    /// panics on an image paint whose sampler alpha is not 1.
    ///
    /// The paint transform is context state here, unlike vello's, so it is set on
    /// every call: left standing, an image's framing would transform the next
    /// shape's gradient. It composes as `transform * paint_transform`, as in vello.
    /// `at` is the shape's transform to the device, which sizes a mesh's picture.
    fn apply_paint(
        &mut self,
        brush: &Brush,
        framing: Option<mastik_core::Framing>,
        at: Affine,
    ) -> Option<f32> {
        // The image arm is taken from the model's brush, not the backend's: the
        // reference carries the id and adjustment the conversion memo is keyed on,
        // which the backend brush has dropped.
        if let Brush::Image(img) = brush {
            let (source, to_source) = self.image_source(&img.image)?;
            self.ctx().set_paint_transform(
                color::framed_transform(framing, to_source).unwrap_or(Affine::IDENTITY),
            );
            self.ctx().set_paint(CpuImage {
                image: source,
                sampler: ImageSampler {
                    alpha: 1.0,
                    ..color::framed_sampler(img.sampler, framing)
                },
            });
            return Some(img.sampler.alpha);
        }
        // The transform is set from the answer rather than cleared: a gradient
        // carries its own (§15 D412) and a solid answers the identity.
        // `Source`, where the GPU backend asks for `Atlas` (§15 D745): every PNG
        // export must write the picture the document holds.
        let unit = framing.map_or(at, |f| at * f.transform);
        let resolved = color::brush_to_backend(brush, self.images, color::Resolution::Source, unit);
        match resolved {
            Some((BackendBrush::Solid(c), t)) => {
                self.ctx().set_paint_transform(t);
                self.ctx().set_paint(c);
            }
            Some((BackendBrush::Gradient(g), t)) => {
                self.ctx().set_paint_transform(t);
                self.ctx().set_paint(g);
            }
            // A mesh's picture (a model picture returned above), cached in
            // `crate::mesh`, so its blob id is stable across draws.
            Some((BackendBrush::Image(img), to_unit)) => {
                self.ctx().set_paint_transform(
                    color::framed_transform(framing, to_unit).unwrap_or(to_unit),
                );
                let image = self.premultiplied(&img.image);
                self.ctx().set_paint(CpuImage {
                    image,
                    sampler: ImageSampler {
                        alpha: 1.0,
                        ..color::framed_sampler(img.sampler, framing)
                    },
                });
                return Some(img.sampler.alpha);
            }
            None => return None,
        }
        Some(1.0)
    }

    /// Run `draw` at `alpha`: directly when opaque, else inside an opacity layer,
    /// which is how an image paint's alpha reaches the raster here.
    fn painted(&mut self, alpha: f32, draw: impl FnOnce(&mut Self)) {
        if alpha >= 1.0 {
            draw(self);
            return;
        }
        // Pushed and popped on the context directly, inside one draw: the walk's
        // own layer bookkeeping (`opened_ordinary`) never sees it.
        self.ctx().push_layer(None, None, Some(alpha), None, None);
        draw(self);
        self.ctx().pop_layer();
    }

    /// The premultiplied pixmap `r` paints from, built at most once per render,
    /// with the map from its pixel grid onto the source's.
    ///
    /// The memo is per render, not per store: the conversion allocates a buffer
    /// the size of the image, and caching it on the store would make the GPU canvas
    /// carry premultiplied buffers it never paints with.
    ///
    /// Keyed by the buffer the store answers with (its blob), so two exposures of
    /// one photograph or two posters of one GIF are two sources. The store is
    /// asked every time: its answer is a lookup, and asking is what records a
    /// moving picture as on show.
    fn image_source(&mut self, r: &mastik_core::ImageRef) -> Option<(ImageSource, Affine)> {
        let px = self.images.pixels(r)?;
        Some((self.premultiplied(&px.data), px.to_source))
    }

    /// `data` as the premultiplied source `vello_cpu` paints from, converted at
    /// most once per render per blob: a store's picture or a mesh's.
    fn premultiplied(&mut self, data: &mastik_core::peniko::ImageData) -> ImageSource {
        self.image_memo
            .entry(data.data.id())
            .or_insert_with(|| ImageSource::from_peniko_image_data(data))
            .clone()
    }
}

impl ScenePainter for CpuPainter<'_> {
    /// The store, exactly as the GPU painter answers it — the placeholder must
    /// appear in `mastik export --png` and on the canvas from one decision.
    fn has_image(&self, id: &mastik_core::ImageId) -> bool {
        self.images.get(id).is_some()
    }

    fn fill_path(
        &mut self,
        transform: Affine,
        path: &BezPath,
        brush: &Brush,
        framing: Option<mastik_core::Framing>,
        rule: ClipRule,
    ) {
        let base = self.base;
        self.ctx().set_transform(base * transform);
        let Some(alpha) = self.apply_paint(brush, framing, base * transform) else {
            return;
        };
        // Set and restored around the one call: this context keeps the rule until
        // something changes it, and a fill left in even-odd would re-read every
        // later shape on this backend and not on the GPU one.
        self.ctx().set_fill_rule(match rule {
            ClipRule::NonZero => VelloFill::NonZero,
            ClipRule::EvenOdd => VelloFill::EvenOdd,
        });
        self.painted(alpha, |p| p.ctx().fill_path(path));
        self.ctx().set_fill_rule(VelloFill::NonZero);
    }

    fn stroke_path(&mut self, transform: Affine, path: &BezPath, stroke: &StrokePaint<'_>) {
        let base = self.base;
        self.ctx().set_transform(base * transform);
        let Some(alpha) = self.apply_paint(stroke.brush, stroke.framing, base * transform) else {
            return;
        };
        let mut k = Stroke::new(stroke.width)
            .with_join(stroke.join)
            .with_start_cap(stroke.cap)
            .with_end_cap(stroke.end_cap)
            .with_miter_limit(stroke.miter_limit);
        if !stroke.dashes.is_empty() {
            k = k.with_dashes(stroke.dash_offset, stroke.dashes.iter().copied());
        }
        self.ctx().set_stroke(k);
        self.painted(alpha, |p| p.ctx().stroke_path(path));
    }

    fn draw_text(&mut self, transform: Affine, run: &TextRun<'_>) {
        let base = self.base;
        self.ctx().set_transform(base * transform);
        // The `None` return must be honoured: paint is context state, so ignoring
        // it would draw the text in whatever the last `set_paint` left (the previous
        // node's colour) rather than nothing (§15 D437, D179).
        let Some(alpha) = self.apply_paint(run.brush, run.framing, base * transform) else {
            return;
        };
        self.painted(alpha, |p| {
            // Split: the glyph run needs the context and the resources at once.
            let (ctx, resources) = p.split();
            ctx.glyph_run(resources, run.font)
                .font_size(run.font_size)
                .normalized_coords(run.coords)
                .fill_glyphs(run.glyphs.iter().map(|g| Glyph {
                    id: g.id,
                    x: g.x,
                    y: g.y,
                }));
        });
    }

    fn push_layer(
        &mut self,
        transform: Affine,
        clip: Option<&BezPath>,
        rule: ClipRule,
        opacity: f32,
    ) {
        self.opened_ordinary();
        // The clip is in the node's local space, so the transform goes first.
        // `vello_cpu` takes the clip's fill rule from the context; restore it
        // after, or it leaks into the next `fill_path`.
        let base = self.base;
        self.ctx().set_transform(base * transform);
        self.ctx().set_fill_rule(match rule {
            ClipRule::NonZero => VelloFill::NonZero,
            ClipRule::EvenOdd => VelloFill::EvenOdd,
        });
        self.ctx().push_layer(clip, None, Some(opacity), None, None);
        self.ctx().set_fill_rule(VelloFill::NonZero);
    }

    fn push_mask_layer(&mut self) {
        self.opened_ordinary();
        // No transform, clip or opacity: the mask's own drawing carries its
        // transform, and this layer only sets how it composites.
        self.ctx().push_layer(
            None,
            Some(BlendMode::new(Mix::Normal, Compose::DestIn)),
            None,
            None,
            None,
        );
    }

    /// The enclosing target pixel for pixel, the box `push_luminance_mask_layer`
    /// sizes its buffer to.
    fn fill_cover(&mut self) {
        let (w, h) = match self.fx.last() {
            Some(f) => f.size,
            None => (self.root.width(), self.root.height()),
        };
        let ctx = self.ctx();
        ctx.set_transform(Affine::IDENTITY);
        ctx.set_paint(BackendBrush::Solid(Color::WHITE));
        ctx.fill_rect(&Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
    }

    fn push_erase_layer(&mut self) {
        self.opened_ordinary();
        self.ctx().push_layer(
            None,
            Some(BlendMode::new(Mix::Normal, Compose::DestOut)),
            None,
            None,
            None,
        );
    }

    fn push_add_layer(&mut self) {
        self.opened_ordinary();
        self.ctx().push_layer(
            None,
            Some(BlendMode::new(Mix::Normal, Compose::Plus)),
            None,
            None,
            None,
        );
    }

    fn push_blend_layer(&mut self, mode: mastik_core::BlendMode) {
        self.opened_ordinary();
        self.ctx().push_layer(
            None,
            Some(BlendMode::new(scene::mix(mode), Compose::SrcOver)),
            None,
            None,
            None,
        );
    }

    /// Redirect drawing into a buffer of its own, to be filtered on the way out.
    ///
    /// The buffer is clamped to the enclosing target, so an effect on a mostly
    /// off-screen layer costs only the visible part; that is also the only bound
    /// on the allocation.
    ///
    /// An empty intersection still pushes a layer (a 1×1 buffer), because the walk
    /// owes [`Self::pop_layer`] a pop either way.
    fn push_effect_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
    ) {
        self.open_fx(transform, bounds, effects, false);
    }

    /// The effect layer, twice as tall ([`crate::effects::glass_buffer`]): the
    /// outline filled opaque into the bottom half now, and what is drawn until
    /// the pop clipped to the top half.
    fn push_glass_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
        part: crate::effects::GlassPart,
        outline: &BezPath,
        rule: ClipRule,
    ) {
        let top = self.open_fx(transform, bounds, effects, true);
        let base = self.base;
        let Some(f) = self.fx.last_mut() else {
            return;
        };
        f.pass = Pass::Glass { part, top };
        let w = f64::from(f.size.0);
        let ctx = &mut f.ctx;
        ctx.set_transform(Affine::translate((0.0, f64::from(top))) * base * transform);
        ctx.set_fill_rule(match rule {
            ClipRule::NonZero => VelloFill::NonZero,
            ClipRule::EvenOdd => VelloFill::EvenOdd,
        });
        ctx.set_paint(BackendBrush::Solid(Color::WHITE));
        ctx.fill_path(outline);
        ctx.set_fill_rule(VelloFill::NonZero);
        ctx.set_transform(Affine::IDENTITY);
        let head = Rect::new(0.0, 0.0, w, f64::from(top)).to_path(0.1);
        ctx.push_layer(Some(&head), None, None, None, None);
    }

    /// Redirect the mask's drawing into a buffer the size of the enclosing target,
    /// pixel for pixel, so `base` stands; [`Self::pop_layer`] turns it into alpha.
    fn push_luminance_mask_layer(&mut self) {
        let size = match self.fx.last() {
            Some(f) => f.size,
            None => (self.root.width(), self.root.height()),
        };
        self.fx.push(FxFrame {
            ctx: RenderContext::new_with(size.0, size.1, export_settings()),
            origin: (0, 0),
            size,
            effects: Vec::new(),
            saved_base: self.base,
            scale: (1.0, 1.0),
            downscale: 1.0,
            to_local: Affine::IDENTITY,
            depth: 0,
            pass: Pass::Luminance,
        });
    }

    fn push_shadow_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
    ) {
        self.push_effect_layer(transform, bounds, effects);
        if let Some(f) = self.fx.last_mut() {
            f.pass = Pass::Shadows;
        }
    }

    fn pop_layer(&mut self) {
        // An ordinary layer opened inside this effect layer closes first.
        match self.fx.last() {
            Some(f) if f.depth > 0 => {
                if let Some(f) = self.fx.last_mut() {
                    f.depth -= 1;
                }
                self.ctx().pop_layer();
                return;
            }
            Some(_) => {}
            None => {
                self.root.pop_layer();
                return;
            }
        }
        let mut frame = self.fx.pop().expect("an effect frame, checked above");
        self.base = frame.saved_base;
        if matches!(frame.pass, Pass::Glass { .. }) {
            // The top half's clip, which `push_glass_layer` opened uncounted.
            frame.ctx.pop_layer();
        }

        // Rasterize the layer, run the passes over it, and paint the result back.
        frame.ctx.flush();
        let mut pixmap = Pixmap::new(frame.size.0, frame.size.1);
        frame
            .ctx
            .render_with(&mut pixmap, &mut *self.resources, raster_settings());
        // `Pixmap` is already premultiplied sRGB, which the passes want: a borrow,
        // not a conversion, so the backends cannot round differently.
        let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
        let data = pixmap.data_as_u8_slice_mut();
        let mut shown = h;
        match frame.pass {
            Pass::Effects => {
                let mut surface = crate::effects::Surface::new(data, w, h);
                crate::effects::run(&mut surface, &frame.effects, frame.scale, frame.to_local);
            }
            Pass::Shadows => {
                let mut surface = crate::effects::Surface::new(data, w, h);
                crate::effects::run_shadows(
                    &mut surface,
                    &frame.effects,
                    frame.scale,
                    frame.to_local,
                );
            }
            Pass::Glass { part, top } => {
                shown = usize::from(top);
                crate::effects::run_glass(
                    data,
                    w,
                    shown,
                    &frame.effects,
                    part,
                    frame.scale,
                    frame.to_local,
                );
            }
            Pass::Luminance => luminance_to_alpha(data),
        }

        let mask = frame.pass == Pass::Luminance;
        let ctx = self.ctx();
        if mask {
            ctx.push_layer(
                None,
                Some(BlendMode::new(Mix::Normal, Compose::DestIn)),
                None,
                None,
                None,
            );
        }
        // Buffer → device: the origin and the buffer's resolution.
        ctx.set_transform(
            Affine::translate((frame.origin.0 as f64, frame.origin.1 as f64))
                * Affine::scale(frame.downscale),
        );
        ctx.reset_paint_transform();
        ctx.set_paint(CpuImage {
            image: ImageSource::Pixmap(std::sync::Arc::new(pixmap)),
            sampler: Default::default(),
        });
        ctx.fill_rect(&Rect::new(0.0, 0.0, frame.size.0 as f64, shown as f64));
        if mask {
            ctx.pop_layer();
        }
    }
}

impl CpuPainter<'_> {
    /// Open an effect frame for `effects` over `bounds` under `transform`; `glass`
    /// makes its buffer twice as tall ([`crate::effects::glass_buffer`]). Returns
    /// the height drawing goes into: the buffer's, or its top half's.
    fn open_fx(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
        glass: bool,
    ) -> u16 {
        let device = (self.base * transform).transform_rect_bbox(bounds);
        let page = self.page.unwrap_or(Rect::new(
            0.0,
            0.0,
            self.root.width() as f64,
            self.root.height() as f64,
        ));
        let limit = match self.fx.last() {
            Some(f) => crate::effects::drawing_area(
                f.size.0.into(),
                match f.pass {
                    Pass::Glass { top, .. } => top,
                    _ => f.size.1,
                }
                .into(),
            ),
            None => page,
        };
        // The target grown by the escape: the silhouette is read from this buffer,
        // so clipping at the target's edge would cast a shadow from the visible
        // sliver of a half-scrolled layer (§15 D342).
        // The same budget the GPU backend holds a buffer to
        // (`effect::buffer_box_within`, §15 D402), so the two backends cannot
        // choose different buffer boxes for one drawing.
        let clipped = mastik_core::effect::buffer_box_within(
            device,
            limit,
            mastik_core::effect::buffer_escape(effects),
            self.base * transform,
            page.area(),
        );
        // Rounded outward, so a fractional edge keeps the pixel it touches.
        let (x0, y0) = (clipped.x0.floor(), clipped.y0.floor());

        // The scale the passes work in: from the composed device transform, so a
        // layer in a skewed ancestor blurs by how far its pixels are stretched.
        let m = (self.base * transform).as_coeffs();
        let scale = (
            (m[0] * m[0] + m[1] * m[1]).sqrt(),
            (m[2] * m[2] + m[3] * m[3]).sqrt(),
        );

        // The buffer is not always at device resolution (`effect::buffer_downscale`),
        // and `GpuScenePainter::push_effect_layer` must choose identically or the
        // backends blur by different amounts (§15 D395). Both go through
        // `crate::effects::effect_buffer` rather than hand-kept copies; a layer past
        // `MAX_EFFECT_BUFFER_SIDE` is resampled into the cap, not truncated (§15 D744).
        let k = crate::effects::fx_downscale(effects, scale, glass);
        let extent = (clipped.x1.ceil() - x0, clipped.y1.ceil() - y0);
        let ((w, top), k) = match glass {
            true => crate::effects::glass_buffer(extent, k),
            false => crate::effects::effect_buffer(extent, k),
        };
        let h = if glass { 2 * top } else { top };
        // Both sides are inside `MAX_EFFECT_BUFFER_SIDE`, well inside a `u16`.
        let (w, h, top) = (w as u16, h as u16, top as u16);

        let ctx = RenderContext::new_with(w, h, export_settings());
        let saved_base = self.base;
        // Drawing inside is shifted to the buffer's top-left and scaled to its resolution.
        self.base = Affine::scale(1.0 / k) * Affine::translate((-x0, -y0)) * saved_base;
        self.fx.push(FxFrame {
            ctx,
            origin: (x0 as i32, y0 as i32),
            size: (w, h),
            effects: effects.to_vec(),
            saved_base,
            // Buffer pixels per document unit — see the `scale` field.
            scale: (scale.0 / k, scale.1 / k),
            downscale: k,
            to_local: crate::effects::buffer_to_local(saved_base * transform, (x0, y0), k),
            depth: 0,
            pass: Pass::Effects,
        });
        top
    }
}

#[cfg(test)]
mod alpha_mask_tests {
    use super::*;
    use kurbo::{Rect, Shape};
    use mastik_core::peniko::{BlendMode, Compose, Mix};

    /// The export path pins the SIMD level rather than taking the CPU's (§15 D304);
    /// guards a one-word revert (`new_with` back to `new`) that would silently
    /// unpin every golden.
    ///
    /// `Level` is `#[non_exhaustive]` with no `PartialEq`, so the variant is read
    /// through `Debug`; `vello_cpu` is pinned at `=0.2.0`, so that spelling is stable.
    ///
    /// Vacuous on a machine whose detected level already is the baseline; the
    /// printed note says which case ran.
    #[test]
    fn export_pins_the_simd_level_rather_than_detecting_it() {
        let pinned = format!("{:?}", export_settings().level);
        let baseline = format!("{:?}", Level::baseline());
        let detected = format!("{:?}", Level::try_detect().expect("std is on"));

        assert_eq!(
            pinned, baseline,
            "the export path must pin the level, not take whatever this CPU has"
        );
        if detected == baseline {
            eprintln!(
                "note: this CPU detects {detected}, which IS the baseline — \
                 the test cannot distinguish a pin from a detect here"
            );
        } else {
            eprintln!("note: detected {detected} vs pinned {baseline} — the test bites");
        }
    }

    /// `Compose::DestIn` makes a per-pixel soft alpha mask: the content survives at
    /// the mask's alpha (128) and the mask's colour is not read (drawn black here,
    /// which a luminance mask would have erased). Pins a dependency's behaviour.
    #[test]
    fn dest_in_composites_a_soft_alpha_mask_and_ignores_its_colour() {
        let mut ctx = RenderContext::new(40, 40);
        ctx.set_transform(Affine::IDENTITY);
        // Isolation layer, then the content: a red square over the whole canvas.
        ctx.push_layer(None, None, None, None, None);
        ctx.set_paint(BackendBrush::Solid(Color::from_rgba8(220, 30, 40, 255)));
        ctx.fill_path(&Rect::new(0.0, 0.0, 40.0, 40.0).to_path(0.1));
        // The mask: a half-transparent square over the left half only.
        ctx.push_layer(
            None,
            Some(BlendMode::new(Mix::Normal, Compose::DestIn)),
            None,
            None,
            None,
        );
        ctx.set_paint(BackendBrush::Solid(Color::from_rgba8(0, 0, 0, 128)));
        ctx.fill_path(&Rect::new(0.0, 0.0, 20.0, 40.0).to_path(0.1));
        ctx.pop_layer();
        ctx.pop_layer();
        ctx.flush();

        let mut pixmap = Pixmap::new(40, 40);
        let mut resources = Resources::new();
        ctx.render_with(&mut pixmap, &mut resources, raster_settings());
        let data = color::straight_rgba8_from_premul(pixmap.data_as_u8_slice());
        let px = |x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        assert_eq!(
            px(10, 20),
            [219, 30, 40, 128],
            "under a half-alpha mask the content survives at the mask's alpha, \
             and keeps its own colour — the mask was drawn black"
        );
        assert_eq!(
            px(30, 20),
            [0, 0, 0, 0],
            "and outside the mask nothing is left"
        );
    }
}

#[cfg(test)]
mod memo_tests {
    use super::*;
    use mastik_core::mesh::MeshGradient;

    /// A mesh's picture is premultiplied once per render, however many draws
    /// paint with it (a paragraph calls `apply_paint` once per glyph run).
    /// flip: the mesh arm in `apply_paint` converting without `premultiplied`
    /// → fails at the memo's length.
    #[test]
    fn a_mesh_drawn_twice_is_premultiplied_once() {
        let images = ImageStore::new();
        let mut ctx = RenderContext::new_with(64, 64, export_settings());
        let mut resources = Resources::new();
        let mut painter = CpuPainter {
            images: &images,
            image_memo: FxHashMap::default(),
            root: &mut ctx,
            page: None,
            fx: Vec::new(),
            base: Affine::IDENTITY,
            resources: &mut resources,
        };
        let mesh = Brush::Mesh(MeshGradient::grid(2, 2, |u, _| {
            Color::from_rgb8((u * 255.0) as u8, 0, 128)
        }));
        let square = Rect::new(0.0, 0.0, 40.0, 40.0).to_path(0.1);
        for at in [0.0, 20.0] {
            let t = Affine::translate((at, at));
            painter.fill_path(t, &square, &mesh, None, ClipRule::NonZero);
        }
        assert_eq!(painter.image_memo.len(), 1, "one conversion for two draws");
    }

    /// Inside a glass frame a nested effect buffer is clamped to the glass's top
    /// half grown by its escape, as the GPU backend clamps it, not to the whole
    /// double-height buffer.
    /// flip: `open_fx` taking the enclosing frame's whole `size` as its limit →
    /// fails at the nested height.
    #[test]
    fn a_nested_buffer_inside_a_glass_is_clamped_to_its_top_half() {
        let images = ImageStore::new();
        let mut ctx = RenderContext::new_with(100, 100, export_settings());
        let mut resources = Resources::new();
        let mut painter = CpuPainter {
            images: &images,
            image_memo: FxHashMap::default(),
            root: &mut ctx,
            page: None,
            fx: Vec::new(),
            base: Affine::IDENTITY,
            resources: &mut resources,
        };
        let glass = mastik_core::keyed_by_position([Effect::new(mastik_core::EffectKind::Glass(
            mastik_core::Glass::default(),
        ))]);
        let card = Rect::new(0.0, 0.0, 100.0, 100.0);
        painter.push_glass_layer(
            Affine::IDENTITY,
            card,
            &glass,
            crate::effects::GlassPart::Backdrop,
            &card.to_path(0.1),
            ClipRule::NonZero,
        );
        let Pass::Glass { top, .. } = painter.fx[0].pass else {
            panic!("a glass frame is open");
        };
        assert_eq!(
            painter.fx[0].size.1,
            2 * top,
            "the glass buffer is double height"
        );
        let shadow = mastik_core::keyed_by_position([Effect::new(
            mastik_core::EffectKind::DropShadow(mastik_core::effect::Shadow::default()),
        )]);
        let escape = mastik_core::effect::buffer_escape(&shadow);
        painter.push_effect_layer(
            Affine::IDENTITY,
            Rect::new(0.0, 0.0, 100.0, 1000.0),
            &shadow,
        );
        let nested = f64::from(painter.fx[1].size.1);
        assert!(
            nested <= f64::from(top) + escape.y1.ceil() + 1.0,
            "nested height {nested} against a top half of {top} and an escape of {}",
            escape.y1
        );
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    use mastik_core::text;

    /// The strip a picker row draws, at `ppp`: `(rgba, w, h)`.
    fn strip(ppp: f64) -> (Vec<u8>, u32, u32) {
        let preview = text::family_preview("Inter", "Inter", 15.0).expect("Inter is bundled");
        let w = (preview.width * ppp).ceil() as u32 + 2;
        let h = (preview.height * ppp).ceil() as u32 + 2;
        let transform = Affine::translate((1.0, 1.0)) * Affine::scale(ppp);
        (
            rasterize_glyph_run(&preview.run, transform, w, h)
                .expect("Inter's own strip is a size this backend can hold"),
            w,
            h,
        )
    }

    /// A size this backend cannot hold is refused, not truncated (§15 D586): a
    /// wrapped `as u16` once returned a buffer that did not match the caller's
    /// `ColorImage`. The legal sizes are checked against `w × h × 4` in the same
    /// test, since `None` for everything would satisfy the refusals;
    /// `MAX_RASTER_SIDE × 1` is included because the bound is inclusive, and
    /// rendering at the cap re-measures that constant against the dependency.
    ///
    /// flip: `u16::try_from` back to `as u16` → fails at "a size past the
    /// backend's u16 must be refused".
    #[test]
    fn a_strip_too_big_for_the_backend_is_refused_rather_than_truncated() {
        let preview = text::family_preview("Inter", "Inter", 15.0).expect("Inter is bundled");
        let go = |w, h| rasterize_glyph_run(&preview.run, Affine::IDENTITY, w, h);

        assert!(
            go(8, 70_000).is_none(),
            "a size past the backend's u16 must be refused"
        );
        assert!(go(70_000, 8).is_none(), "on the other axis too");
        assert!(go(8, 0).is_none(), "and an empty buffer is not a strip");

        // The control: the largest legal size still rasterizes, and the buffer it
        // answers with is the one the caller's dimensions describe.
        let big = go(MAX_RASTER_SIDE, 1).expect("the cap is inside the bound, not past it");
        assert_eq!(big.len(), MAX_RASTER_SIDE as usize * 4);
        let ordinary = go(40, 20).expect("an ordinary strip");
        assert_eq!(ordinary.len(), 40 * 20 * 4);
    }

    /// The strip is white ink whose alpha is the drawing, so a row can tint it per
    /// state without rasterizing again.
    #[test]
    fn a_preview_strip_is_white_ink_with_the_drawing_in_its_alpha() {
        let (rgba, w, h) = strip(1.0);
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        let inked: Vec<&[u8]> = rgba.chunks(4).filter(|px| px[3] > 0).collect();
        assert!(
            inked.len() > 20,
            "expected the name to leave ink, got {} covered pixels in {w}x{h}",
            inked.len()
        );
        assert!(
            inked
                .iter()
                .all(|px| px[0] == 255 && px[1] == 255 && px[2] == 255),
            "ink must be white so the row can tint it"
        );
    }

    /// The ink sits on the baseline the strip reports, which the picker aligns
    /// every row by. "Inter" has no descender, so all ink is above the baseline and
    /// inside the buffer. (The one-pixel margin is insurance for faces whose ink
    /// leans past the advance width; this test does not exercise that.)
    #[test]
    fn the_ink_sits_on_the_baseline_the_strip_reports() {
        let ppp = 2.0;
        let preview = text::family_preview("Inter", "Inter", 15.0).expect("Inter is bundled");
        let (rgba, w, h) = strip(ppp);
        let px = |x: u32, y: u32| rgba[((y * w + x) * 4 + 3) as usize];
        let inked_rows: Vec<u32> = (0..h).filter(|y| (0..w).any(|x| px(x, *y) > 0)).collect();
        let (&top, &bottom) = (
            inked_rows.first().expect("some ink"),
            inked_rows.last().unwrap(),
        );

        // The transform `strip` applied, and the baseline the app derives from it.
        let baseline = preview.baseline * ppp + 1.0;
        assert!(
            f64::from(bottom) <= baseline,
            "'Inter' has no descender, so its lowest ink (row {bottom}) must not \
             fall below the baseline at {baseline}"
        );
        assert!(
            f64::from(bottom) > baseline - 2.0,
            "and it must reach it: row {bottom} against a baseline at {baseline}"
        );
        assert!(
            top >= 1,
            "the top of the ink is inside the buffer, not clipped"
        );
        assert!(
            (0..h).all(|y| px(w - 1, y) == 0),
            "and the right edge has room too"
        );
    }

    /// Rasterized in device pixels: a higher display scale gives a bigger strip with
    /// more coverage, not a stretched bitmap.
    #[test]
    fn a_higher_display_scale_rasterizes_a_bigger_strip() {
        let (low, lw, lh) = strip(1.0);
        let (high, hw, hh) = strip(2.0);
        assert!(hw > lw && hh > lh, "{hw}x{hh} should exceed {lw}x{lh}");
        let ink = |rgba: &[u8]| rgba.chunks(4).filter(|px| px[3] > 0).count();
        assert!(
            ink(&high) > ink(&low),
            "2x should carry more coverage: {} vs {}",
            ink(&high),
            ink(&low)
        );
    }
}
