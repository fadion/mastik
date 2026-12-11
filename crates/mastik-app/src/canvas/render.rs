//! The canvas's GPU half: the wgpu texture Vello draws into and egui composites,
//! what a frame was drawn from, and the eyedropper's readback.

use super::*;

/// The offscreen texture the Vello canvas renders into, exposed to egui.
struct CanvasTexture {
    /// Kept alive for as long as `view` is registered, and the eyedropper's
    /// readback copies out of it.
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    id: egui::TextureId,
}

/// What one canvas frame is drawn from, for the `Gpu` methods that draw part of it.
struct Inputs<'a> {
    doc: &'a Document,
    res: &'a Resolved,
    overrides: &'a RenderOverrides,
    vp: &'a mastik_render::Viewport,
    backdrop: Color,
    images: &'a mastik_render::ImageStore,
    page: NodeId,
}

/// How far damage is grown before it is redrawn, in device pixels: a snapped box
/// moves by up to a pixel and antialiasing reaches past its edge.
const DAMAGE_MARGIN: f64 = 2.0;

/// The canvas pixels covering `damage`, device boxes on a canvas of `size`;
/// `None` from half the canvas up, where a patch is most of a frame anyway.
fn patch_regions(damage: &[KRect], size: (u32, u32)) -> Option<Vec<Region>> {
    let regions: Vec<Region> = damage
        .iter()
        .filter_map(|r| Region::covering(*r, DAMAGE_MARGIN, size))
        .collect();
    let area: u64 = regions
        .iter()
        .map(|r| u64::from(r.size.0) * u64::from(r.size.1))
        .sum();
    (area * 2 < u64::from(size.0) * u64::from(size.1)).then_some(regions)
}

/// The device boxes a frame drawn under the preview `before`, whose changes
/// covered `before_ink` there, has to redraw to show `at` after the document
/// changed by `edit`: the old ink `edit` recorded, `before_ink`, and what every
/// top-level layer the edit or either preview touched draws now. `None` in
/// `scene::top_level_ink`'s cases. `users` is `pattern::users` of `at.doc`.
fn edit_damage(
    at: &Inputs<'_>,
    users: &mastik_core::pattern::Users,
    before: &RenderOverrides,
    before_ink: &[KRect],
    edit: EditInk,
) -> Option<Vec<KRect>> {
    let named = edit
        .tops
        .into_iter()
        .chain(before.touched())
        .chain(at.overrides.touched());
    let tops = mastik_render::scene::tops_of(at.doc, users, at.page, named);
    let mut out =
        mastik_render::scene::top_level_ink(at.doc, at.res, at.vp, at.overrides, at.page, &tops)?;
    out.extend_from_slice(before_ink);
    out.extend(
        edit.was
            .iter()
            .map(|r| mastik_render::scene::device_box(at.vp, *r)),
    );
    Some(out)
}

/// `pattern::users` of `doc`, the document at `revision`, scanned once per
/// revision and kept in `kept`: a drag's frames all draw one document, and a
/// commit, giving the next, drops it.
fn users_at<'a>(
    kept: &'a mut Option<(u64, mastik_core::pattern::Users)>,
    doc: &Document,
    revision: u64,
) -> &'a mastik_core::pattern::Users {
    if kept.as_ref().is_none_or(|(at, _)| *at != revision) {
        *kept = Some((revision, mastik_core::pattern::users(doc)));
    }
    &kept.as_ref().expect("just kept").1
}

/// Everything about the canvas that needs a GPU. Only [`CanvasRenderer::render`]
/// and `ensure_target` touch it, so making it an `Option` is what lets the app
/// run headless in tests.
struct Gpu {
    render_state: RenderState,
    vello: VelloGpuRenderer,
    target: Option<CanvasTexture>,
    /// The texture a pan draws its next frame into, swapped with `target` once
    /// drawn; made on the first pan.
    spare: Option<CanvasTexture>,
    /// Whether `target`'s frame is `VelloGpuRenderer::pinned`, and so cannot be
    /// moved by a pan.
    pinned: bool,
    /// The eyedropper's copy of the pixels round its hotspot, in flight.
    readback: Option<Readback>,
    /// What the vision simulation shows: `target` seen through it, so the
    /// texture panning and patching keep and the eyedropper reads stays true.
    seen: Option<CanvasTexture>,
    /// The simulation's compute pass, built on first use.
    vision: Option<mastik_render::vision::VisionPass>,
    /// What is shown with the adaptive pixel grid shaded in: `target` or `seen`
    /// copied with its lines inked, so neither of those is touched.
    gridded: Option<CanvasTexture>,
    /// The grid's compute pass, built on first use.
    grid_ink: Option<mastik_render::grid_ink::GridInkPass>,
}

/// How many device pixels the eyedropper's loupe shows on a side; odd, so one
/// of them is the hotspot.
pub(crate) const LOUPE_SIDE: u32 = 11;

/// What a [`Sample`] was read against. A sample whose key still matches is
/// what the canvas shows now, so it is neither read again nor stale for a pick.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SampleKey {
    /// The hotspot, in canvas device pixels.
    pub at: (u32, u32),
    pub revision: u64,
    /// The page drawn, which a switch changes without moving the revision.
    pub page: NodeId,
    pub center: Point,
    pub zoom: f64,
    pub size: (u32, u32),
    /// The canvas draw the hover read ([`CanvasRenderer::frame`]): a redraw under a
    /// still pointer (a playing video, the outline view) reads it once more.
    pub frame: u64,
    /// A click's own number, 0 for the hover. A pick always reads afresh:
    /// uncommitted changes move pixels without moving the revision, and a stale
    /// pick is a wrong write.
    pub pick: u64,
}

/// The canvas's rendered pixels round the eyedropper's hotspot: composited over the canvas ground and opaque, overlays never in it,
/// since egui paints those over this texture.
pub(crate) struct Sample {
    pub key: SampleKey,
    /// [`LOUPE_SIDE`]² pixels, row-major, sRGB; `None` past the canvas's edge.
    pub pixels: Vec<Option<[u8; 3]>>,
}

impl Sample {
    /// The hotspot's colour.
    pub fn center(&self) -> Option<[u8; 3]> {
        self.pixels[(LOUPE_SIDE * LOUPE_SIDE / 2) as usize]
    }
}

/// A copy of the texture round a hotspot, waiting on the GPU.
struct Readback {
    buf: wgpu::Buffer,
    key: SampleKey,
    /// The copied region's corner and size in device pixels — the loupe clipped
    /// to the texture.
    origin: (u32, u32),
    extent: (u32, u32),
    bytes_per_row: u32,
    /// 0 while mapping, 1 once mapped, 2 if mapping failed.
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
}

/// The texture region the loupe round `at` covers, clipped to `size`: its
/// corner and extent.
fn loupe_region(at: (u32, u32), size: (u32, u32)) -> ((u32, u32), (u32, u32)) {
    let half = LOUPE_SIDE / 2;
    let x0 = at.0.saturating_sub(half);
    let y0 = at.1.saturating_sub(half);
    let x1 = (at.0 + half + 1).min(size.0);
    let y1 = (at.1 + half + 1).min(size.1);
    ((x0, y0), (x1.saturating_sub(x0), y1.saturating_sub(y0)))
}

/// Lay a region's straight-alpha RGBA out as a loupe round `at`, compositing
/// each pixel over `ground`. `pixel(x, y)` reads the region at offset `(x, y)`.
fn loupe_pixels(
    at: (u32, u32),
    origin: (u32, u32),
    extent: (u32, u32),
    ground: [u8; 3],
    pixel: impl Fn(u32, u32) -> [u8; 4],
) -> Vec<Option<[u8; 3]>> {
    let half = (LOUPE_SIDE / 2) as i64;
    let mut out = Vec::with_capacity((LOUPE_SIDE * LOUPE_SIDE) as usize);
    for dy in -half..=half {
        for dx in -half..=half {
            let x = at.0 as i64 + dx - origin.0 as i64;
            let y = at.1 as i64 + dy - origin.1 as i64;
            if x < 0 || y < 0 || x >= extent.0 as i64 || y >= extent.1 as i64 {
                out.push(None);
                continue;
            }
            let [r, g, b, a] = pixel(x as u32, y as u32);
            let over = |c: u8, bg: u8| {
                ((c as u32 * a as u32 + bg as u32 * (255 - a as u32) + 127) / 255) as u8
            };
            out.push(Some([
                over(r, ground[0]),
                over(g, ground[1]),
                over(b, ground[2]),
            ]));
        }
    }
    out
}

/// Everything a canvas texture was drawn from. A frame whose key matches the
/// texture's keeps it instead of drawing the page again: a caret blink or a hover
/// over a panel repaints egui, not the document.
#[derive(Clone, PartialEq, Debug)]
struct DrawnKey {
    /// The document and `Resolved` (`EditorSession::revision`).
    revision: u64,
    /// The preview and re-shaped text (`EditorSession::drawn`).
    drawn: u64,
    /// Re-shaped text alone (`EditorSession::shaped`).
    shaped: u64,
    images: u64,
    camera: Camera,
    size: (u32, u32),
    backdrop: Color,
    page: NodeId,
    /// The view fields of `RenderOverrides`, re-installed every frame and so
    /// compared by value rather than stamped.
    outline: Option<Color>,
    detail: bool,
    chrome: Option<(NodeId, mastik_render::Ghost)>,
    /// The onion skin's copies, by their stamp (`RenderOverrides::onion_stamp`).
    onion: u64,
}

impl DrawnKey {
    /// How many device pixels the drawing moved between a frame drawn from
    /// `self` and one drawn from `next`, when that is all that changed and the
    /// move is by whole pixels — a pan, which the canvas answers by moving its
    /// last frame and drawing only what came into view.
    fn pan_to(&self, next: &DrawnKey) -> Option<(i32, i32)> {
        let mut same = self.clone();
        same.camera.center = next.camera.center;
        if same != *next {
            return None;
        }
        let (a, b) = (
            self.camera.viewport(self.size).view,
            next.camera.viewport(next.size).view,
        );
        let whole = |from: f64, to: f64| {
            let d = (from - to) * next.camera.zoom;
            let r = d.round();
            ((d - r).abs() < 1e-6 && r.abs() < f64::from(i32::MAX)).then_some(r as i32)
        };
        Some((whole(a.x0, b.x0)?, whole(a.y0, b.y0)?))
    }

    /// Whether a frame drawn from `next` differs from one drawn from `self` only
    /// by the preview — whose damage `mastik_render::scene::damage` can bound.
    fn previews_to(&self, next: &DrawnKey) -> bool {
        let mut same = self.clone();
        same.drawn = next.drawn;
        same.chrome.clone_from(&next.chrome);
        same.onion = next.onion;
        same == *next
    }

    /// Whether a frame drawn from `next` differs from one drawn from `self` only
    /// by the document and the preview, outline mode off — what an edit's damage
    /// can be bounded for. Outline mode draws a clipping frame's children past
    /// the box `Resolved` keeps for it.
    fn edits_to(&self, next: &DrawnKey) -> bool {
        let mut same = self.clone();
        same.revision = next.revision;
        same.drawn = next.drawn;
        same.chrome.clone_from(&next.chrome);
        same.onion = next.onion;
        same == *next && next.outline.is_none()
    }
}

pub struct CanvasRenderer {
    /// `None` in a headless build (`CanvasRenderer::headless`), where there is no
    /// device to draw with.
    gpu: Option<Gpu>,
    /// What the texture holds now; `None` before the first draw and after a failed
    /// one.
    shown: Option<DrawnKey>,
    /// The preview the texture was drawn under, for the damage the next one does.
    shown_preview: Option<RenderOverrides>,
    /// The device ink, in the texture, of what that preview changed
    /// (`mastik_render::scene::preview_ink`), never smaller: what a commit ending
    /// it has to redraw. `None` when it could not be measured.
    shown_ink: Option<Vec<KRect>>,
    /// Who tiles what in the document at a revision, for damage (`users_at`).
    users: Option<(u64, mastik_core::pattern::Users)>,
    /// How many times the page has been drawn, for the tests that pin when it is
    /// not. Headless counts the draws it would have made.
    #[cfg(test)]
    draws: u64,
    /// The regions the last draw patched, `None` for a whole one or a pan.
    #[cfg(test)]
    patched: Option<Vec<Region>>,
    /// Bumped by every draw into the texture, whole, panned or patched.
    frame: u64,
    /// The frame and the simulation `seen` holds, so a repaint that changed
    /// neither (a caret blink, a hover) does not run the pass again.
    seen_from: Option<(u64, crate::modes::vision::Seen)>,
    /// How many times `Self::seen_through` has run the pass, or would have
    /// headless.
    #[cfg(test)]
    vision_runs: u64,
    /// Decoded images (§5.5a), kept across frames. Lives on the canvas because
    /// it is renderer state derived from the document, never edited.
    images: mastik_render::ImageStore,
    /// The eyedropper's last sample, kept until a newer one arrives.
    sample: Option<Sample>,
}

impl CanvasRenderer {
    pub fn new(render_state: RenderState) -> Self {
        let vello = VelloGpuRenderer::new(&render_state.device).expect("create vello renderer");
        Self {
            gpu: Some(Gpu {
                render_state,
                vello,
                target: None,
                spare: None,
                pinned: false,
                readback: None,
                seen: None,
                vision: None,
                gridded: None,
                grid_ink: None,
            }),
            shown: None,
            shown_preview: None,
            shown_ink: None,
            users: None,
            #[cfg(test)]
            draws: 0,
            #[cfg(test)]
            patched: None,
            frame: 0,
            seen_from: None,
            #[cfg(test)]
            vision_runs: 0,
            // The one store that may answer a moving adjustment with a reduced
            // picture; export takes `ImageStore::new`, which never previews.
            images: mastik_render::ImageStore::interactive(),
            sample: None,
        }
    }

    /// A second canvas on this one's device, with its own texture and decode cache:
    /// what a compare draws the version through, so switching sides redraws
    /// neither. `None` with no device.
    pub(crate) fn another(&self) -> Option<Self> {
        let mut next = self
            .gpu
            .as_ref()
            .map(|gpu| Self::new(gpu.render_state.clone()))?;
        next.images.set_video(self.images.video_codec());
        Some(next)
    }

    /// Lend this canvas's decode cache a video codec whose decoder threads wake
    /// `ctx` when a frame is ready, so a video plays without the frame waiting.
    pub(crate) fn lend_video(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        let codec = mastik_export::media::feed::Codec::threaded(move || ctx.request_repaint());
        self.images.set_video(Some(codec.shared()));
    }

    /// A canvas with no device behind it, for `MastikApp::headless`. The decode
    /// cache stays real, since the layers panel and the placeholder rule read it.
    #[cfg(test)]
    pub(crate) fn headless() -> Self {
        Self {
            gpu: None,
            shown: None,
            shown_preview: None,
            shown_ink: None,
            users: None,
            draws: 0,
            patched: None,
            frame: 0,
            seen_from: None,
            vision_runs: 0,
            images: mastik_render::ImageStore::interactive(),
            sample: None,
        }
    }

    /// How many times the page has been drawn — see the field.
    #[cfg(test)]
    pub(crate) fn draws(&self) -> u64 {
        self.draws
    }

    /// How many times the vision pass has run — see the field.
    #[cfg(test)]
    pub(crate) fn vision_runs(&self) -> u64 {
        self.vision_runs
    }

    /// The regions the last draw patched — see the field.
    #[cfg(test)]
    pub(crate) fn patched(&self) -> Option<&[Region]> {
        self.patched.as_deref()
    }

    /// The decode cache, for the one caller that puts something into it: an
    /// image being picked is decoded before the tool is armed, so a file that
    /// cannot be drawn never becomes a placement.
    pub fn images_mut(&mut self) -> &mut mastik_render::ImageStore {
        &mut self.images
    }

    /// The decode cache, read-only. The same store the walk asks, so the layers
    /// panel's missing-picture mark agrees with the canvas's placeholder.
    pub fn images(&self) -> &mastik_render::ImageStore {
        &self.images
    }

    /// Render `page` of `doc`/`res` through `camera` at `pixel_size` device pixels
    /// and return the egui texture to draw. Recreates the target on size change.
    /// `backdrop` is the ground round the frames, set by the Appearance panel.
    ///
    /// `revision`, `drawn` and `shaped` are the session's stamps for `doc`/`res`,
    /// `overrides` and re-shaped text (`EditorSession::revision`, `drawn`,
    /// `shaped`). When they, the view and the decoded images are what the texture
    /// was drawn from, the texture is returned as it stands. A pan moves it and
    /// draws what came into view; a preview changing draws only where it did, and
    /// so does an edit `ink` records (`EditorSession::ink`).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        doc: &Document,
        res: &Resolved,
        overrides: &RenderOverrides,
        (revision, drawn, shaped): (u64, u64, u64),
        ink: &InkLog,
        camera: &Camera,
        pixel_size: (u32, u32),
        backdrop: Color,
        page: NodeId,
    ) -> Option<egui::TextureId> {
        if pixel_size.0 == 0 || pixel_size.1 == 0 {
            return None;
        }
        // Every frame on purpose: it is cheap once decoded, and a missed change
        // signal (undo) would leave a picture that does not update. Runs headless
        // too, before the device check: the layers panel reads it.
        self.images.prepare(doc);
        let key = DrawnKey {
            revision,
            drawn,
            shaped,
            images: self.images.generation(),
            camera: *camera,
            size: pixel_size,
            backdrop,
            page,
            outline: overrides.outline(),
            detail: overrides.level_of_detail(),
            chrome: overrides.chrome_ghost().cloned(),
            onion: overrides.onion_stamp(),
        };
        // A picture still showing its reduced preview must be asked for again each
        // frame, or the store never promotes it (`ImageStore::wants_frame`).
        let wants_frame = self.images.wants_frame();
        if self.shown.as_ref() == Some(&key) && !wants_frame {
            return self.gpu.as_ref()?.target.as_ref().map(|t| t.id);
        }
        let shown = self.shown.take();
        let before = self.shown_preview.take();
        let before_ink = self.shown_ink.take();
        // Past half the canvas, what came into view is most of a frame anyway.
        let pan = shown
            .as_ref()
            .and_then(|shown| shown.pan_to(&key))
            .filter(|&(dx, dy)| {
                let (w, h) = (i64::from(pixel_size.0), i64::from(pixel_size.1));
                let kept = (w - i64::from(dx).abs()).max(0) * (h - i64::from(dy).abs()).max(0);
                !wants_frame && kept * 2 > w * h
            });
        let previewed = before
            .as_ref()
            .filter(|_| !wants_frame && shown.as_ref().is_some_and(|s| s.previews_to(&key)));
        let edited = shown
            .as_ref()
            .filter(|s| !wants_frame && s.edits_to(&key))
            .and_then(|s| ink.between(s.revision, key.revision));
        let vp = camera.viewport(pixel_size);
        let users = users_at(&mut self.users, doc, revision);
        let inputs = Inputs {
            doc,
            res,
            overrides,
            vp: &vp,
            backdrop,
            images: &self.images,
            page,
        };
        let damage = match (pan, previewed, edited) {
            (Some(_), ..) => None,
            (None, Some(before), _) => {
                mastik_render::scene::damage(doc, res, &vp, page, users, before, overrides)
            }
            (None, None, Some(edit)) => before
                .as_ref()
                .zip(before_ink.as_deref())
                .and_then(|(before, ink)| edit_damage(&inputs, users, before, ink, edit)),
            (None, None, None) => None,
        };
        let damage = damage.map(|d| {
            mastik_render::scene::spread_through_backdrops(doc, res, &vp, overrides, page, d)
        });
        let regions = damage.as_deref().and_then(|d| patch_regions(d, pixel_size));
        // What the preview changed, as the texture will hold it: a moved frame
        // moves it, a preview's patch holds it in its damage, and anything else
        // measures it — nothing to measure once an edit has ended the preview.
        let previewing = previewed.is_some();
        let ink_after = |patched: bool| match (patched, pan) {
            (true, Some(shift)) => {
                let by = Vec2::new(f64::from(shift.0), f64::from(shift.1));
                before_ink.map(|ink| ink.into_iter().map(|r| r + by).collect())
            }
            (true, None) if previewing => damage,
            _ => mastik_render::scene::preview_ink(doc, res, &vp, overrides, page, users),
        };
        #[cfg(test)]
        {
            self.draws += 1;
            self.patched.clone_from(&regions);
        }
        self.frame += 1;
        // Headless, the draw it would have made counts as made.
        let Some(gpu) = self.gpu.as_mut() else {
            self.shown = Some(key);
            self.shown_preview = Some(overrides.clone());
            self.shown_ink = ink_after(pan.is_some() || regions.is_some());
            return None;
        };
        gpu.ensure_target(pixel_size);
        let patched = match (pan, &regions) {
            (Some(shift), _) => gpu.pan(&inputs, shift),
            (None, Some(regions)) => gpu.patch(&inputs, regions),
            (None, None) => false,
        };
        if !patched {
            let target = gpu.target.as_ref()?;
            // A whole drawing says afresh which moving pictures are on show.
            self.images.begin_draw();
            gpu.vello
                .render(
                    &gpu.render_state.device,
                    &gpu.render_state.queue,
                    doc,
                    res,
                    &vp,
                    overrides,
                    &target.view,
                    backdrop,
                    &self.images,
                    page,
                )
                .ok()?;
            gpu.pinned = gpu.vello.pinned();
        }
        self.shown = Some(key);
        self.shown_preview = Some(overrides.clone());
        self.shown_ink = ink_after(patched);
        gpu.target.as_ref().map(|t| t.id)
    }

    /// Draw one frame of a prototype's play, the `view` of `scene` (in screen
    /// units) over the played copy, at `pixel_size` device pixels over
    /// `backdrop`, and return the texture to show. Always drawn whole: the
    /// caller asks only when the scene, the copy or the view moved. `None`
    /// headless, or when the draw failed.
    ///
    /// The caller prepares the store, once a pass: each `prepare` ticks the
    /// store's frame clock, and an adjusted picture settles to full resolution
    /// only when it is asked on consecutive ticks.
    pub(crate) fn render_play(
        &mut self,
        doc: &Document,
        res: &Resolved,
        scene: &mastik_play::Scene,
        view: KRect,
        pixel_size: (u32, u32),
        backdrop: Color,
    ) -> Option<egui::TextureId> {
        if pixel_size.0 == 0 || pixel_size.1 == 0 {
            return None;
        }
        self.images.begin_draw();
        self.frame += 1;
        let gpu = self.gpu.as_mut()?;
        gpu.ensure_target(pixel_size);
        let target = gpu.target.as_ref()?;
        let vp = mastik_render::Viewport { view, pixel_size };
        let patches = mastik_render::play::overrides(doc, res, scene);
        gpu.vello
            .render_play(
                &gpu.render_state.device,
                &gpu.render_state.queue,
                doc,
                res,
                &vp,
                &patches,
                scene,
                &target.view,
                backdrop,
                &self.images,
            )
            .ok()?;
        Some(target.id)
    }

    /// The texture to show for what [`Self::render`] just drew: itself, or with
    /// `vision` a copy seen through its effect inside its device region, at its
    /// device px to the design px (`MastikApp::vision_region`). Asked every frame
    /// the mode is on, it runs the pass only when the texture was drawn into or
    /// the simulation changed since the last run, and `target` itself is never
    /// touched. With the mode off it lets go of the copy and the blur's scratch.
    /// Headless, the drawn texture as it is.
    pub(crate) fn seen_through(
        &mut self,
        drawn: egui::TextureId,
        vision: Option<crate::modes::vision::Seen>,
    ) -> egui::TextureId {
        let Some(seen_as) = vision else {
            self.seen_from = None;
            if let Some(gpu) = self.gpu.as_mut() {
                if let Some(old) = gpu.seen.take() {
                    gpu.render_state.renderer.write().free_texture(&old.id);
                }
                if let Some(pass) = gpu.vision.as_mut() {
                    pass.release();
                }
            }
            return drawn;
        };
        let fresh = self.seen_from == Some((self.frame, seen_as));
        let seen_id = self
            .gpu
            .as_ref()
            .and_then(|gpu| gpu.seen.as_ref())
            .map(|s| s.id);
        if fresh && let Some(id) = seen_id {
            return id;
        }
        if fresh && self.gpu.is_none() {
            return drawn;
        }
        self.seen_from = Some((self.frame, seen_as));
        #[cfg(test)]
        {
            self.vision_runs += 1;
        }
        let Some(gpu) = self.gpu.as_mut() else {
            return drawn;
        };
        let Some(size) = gpu.target.as_ref().map(|t| t.size) else {
            self.seen_from = None;
            return drawn;
        };
        if gpu.seen.as_ref().is_none_or(|s| s.size != size) {
            if let Some(old) = gpu.seen.take() {
                gpu.render_state.renderer.write().free_texture(&old.id);
            }
            gpu.seen = Some(gpu.texture(size));
        }
        let rs = &gpu.render_state;
        let pass = gpu
            .vision
            .get_or_insert_with(|| mastik_render::vision::VisionPass::new(&rs.device));
        let (Some(target), Some(seen)) = (gpu.target.as_ref(), gpu.seen.as_ref()) else {
            return drawn;
        };
        pass.run(
            &rs.device,
            &rs.queue,
            &target.view,
            &seen.view,
            size,
            &seen_as.effect,
            seen_as.scale,
            seen_as.region,
        );
        seen.id
    }

    /// `shown`, what [`Self::seen_through`] returned, with the pixel grid's lines
    /// in the adaptive ink (`mastik_render::grid_ink`), as a copy: the grid is
    /// chrome over what is seen. Run every frame the grid is on. `None` headless
    /// or when `shown` is no canvas texture; the caller then draws egui lines.
    pub(crate) fn shade_grid(
        &mut self,
        shown: egui::TextureId,
        lattice: &mastik_render::grid_ink::Lattice,
    ) -> Option<egui::TextureId> {
        let gpu = self.gpu.as_mut()?;
        let size = gpu.target.as_ref()?.size;
        if gpu.gridded.as_ref().is_none_or(|g| g.size != size) {
            if let Some(old) = gpu.gridded.take() {
                gpu.render_state.renderer.write().free_texture(&old.id);
            }
            gpu.gridded = Some(gpu.texture(size));
        }
        let rs = &gpu.render_state;
        let pass = gpu
            .grid_ink
            .get_or_insert_with(|| mastik_render::grid_ink::GridInkPass::new(&rs.device));
        let src = [gpu.target.as_ref(), gpu.seen.as_ref()]
            .into_iter()
            .flatten()
            .find(|t| t.id == shown && t.size == size)?;
        let dst = gpu.gridded.as_ref()?;
        pass.run(&rs.device, &rs.queue, &src.view, &dst.view, size, lattice);
        Some(dst.id)
    }

    /// How many draws the texture has taken, whole, panned or patched.
    pub(crate) fn frame(&self) -> u64 {
        self.frame
    }

    /// The eyedropper's latest sample, whatever it was read against.
    pub(crate) fn sample(&self) -> Option<&Sample> {
        self.sample.as_ref()
    }

    /// Read the pixels round `key.at` off what [`Self::render`] just drew, and
    /// collect a read that has landed. Returns true while one is in flight, so
    /// the caller asks for the frame that will collect it.
    ///
    /// The copy is mapped without waiting, so frames never stall on the device.
    /// A key matching the last sample is not re-read, which keeps a still pointer
    /// from repainting forever. Headless, the region is drawn on the CPU at once.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn request_sample(
        &mut self,
        key: SampleKey,
        doc: &Document,
        res: &Resolved,
        camera: &Camera,
        ground: Color,
    ) -> bool {
        let [gr, gg, gb, _] = ground.to_rgba8().to_u8_array();
        let ground = [gr, gg, gb];
        let fresh = self.sample.as_ref().is_some_and(|s| s.key == key);
        let Some(gpu) = self.gpu.as_mut() else {
            if !fresh {
                let (origin, extent) = loupe_region(key.at, key.size);
                self.sample = Some(Sample {
                    key,
                    pixels: cpu_region(doc, res, camera, key, origin, extent, ground, &self.images),
                });
            }
            return false;
        };
        if let Some(rb) = &gpu.readback {
            let _ = gpu.render_state.device.poll(wgpu::PollType::Poll);
            match rb.state.load(std::sync::atomic::Ordering::Acquire) {
                0 => return true,
                1 => {
                    let rb = gpu.readback.take().expect("checked above");
                    // A view that will not map is dropped like a failed map: the next
                    // frame asks again.
                    if let Ok(data) = rb.buf.slice(..).get_mapped_range() {
                        let pixels =
                            loupe_pixels(rb.key.at, rb.origin, rb.extent, ground, |x, y| {
                                let i = (y * rb.bytes_per_row + x * 4) as usize;
                                [data[i], data[i + 1], data[i + 2], data[i + 3]]
                            });
                        drop(data);
                        self.sample = Some(Sample {
                            key: rb.key,
                            pixels,
                        });
                    }
                    rb.buf.unmap();
                }
                _ => gpu.readback = None,
            }
        }
        if self.sample.as_ref().is_some_and(|s| s.key == key) {
            return false;
        }
        let Some(target) = gpu.target.as_ref().filter(|t| t.size == key.size) else {
            return false;
        };
        let (origin, extent) = loupe_region(key.at, key.size);
        if extent.0 == 0 || extent.1 == 0 {
            return false;
        }
        // `copy_texture_to_buffer` wants rows on a 256-byte boundary.
        let bytes_per_row = (extent.0 * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let device = &gpu.render_state.device;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mastik-eyedropper"),
            size: (bytes_per_row * extent.1) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: origin.0,
                    y: origin.1,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(extent.1),
                },
            },
            wgpu::Extent3d {
                width: extent.0,
                height: extent.1,
                depth_or_array_layers: 1,
            },
        );
        gpu.render_state.queue.submit([enc.finish()]);
        let state = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
        let flag = state.clone();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            flag.store(
                if r.is_ok() { 1 } else { 2 },
                std::sync::atomic::Ordering::Release,
            );
        });
        gpu.readback = Some(Readback {
            buf,
            key,
            origin,
            extent,
            bytes_per_row,
            state,
        });
        true
    }
}

/// The loupe's region drawn on the CPU — the headless canvas's sample, which has
/// no texture to read. The same viewport mapping as the canvas, cut to `origin`
/// and `extent`, so its device pixels are the texture's.
#[allow(clippy::too_many_arguments)]
fn cpu_region(
    doc: &Document,
    res: &Resolved,
    camera: &Camera,
    key: SampleKey,
    origin: (u32, u32),
    extent: (u32, u32),
    ground: [u8; 3],
    images: &mastik_render::ImageStore,
) -> Vec<Option<[u8; 3]>> {
    if extent.0 == 0 || extent.1 == 0 {
        return vec![None; (LOUPE_SIDE * LOUPE_SIDE) as usize];
    }
    let view = camera.viewport(key.size).view;
    let per_px = 1.0 / camera.zoom;
    let x0 = view.x0 + origin.0 as f64 * per_px;
    let y0 = view.y0 + origin.1 as f64 * per_px;
    let vp = mastik_render::Viewport {
        view: KRect::new(
            x0,
            y0,
            x0 + extent.0 as f64 * per_px,
            y0 + extent.1 as f64 * per_px,
        ),
        pixel_size: extent,
    };
    let (rgba, w, _) =
        mastik_render::VelloCpuRenderer::new().render_to_rgba(doc, res, &vp, images, key.page);
    loupe_pixels(key.at, origin, extent, ground, |x, y| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    })
}

impl Gpu {
    fn ensure_target(&mut self, pixel_size: (u32, u32)) {
        if self.target.as_ref().is_some_and(|c| c.size == pixel_size) {
            return;
        }
        for old in [
            self.target.take(),
            self.spare.take(),
            self.seen.take(),
            self.gridded.take(),
        ]
        .into_iter()
        .flatten()
        {
            self.render_state.renderer.write().free_texture(&old.id);
        }
        self.target = Some(self.texture(pixel_size));
    }

    /// Answer a pan of `shift` device pixels by moving the frame `target` shows
    /// and drawing only what came into view, into `spare`, then swapping them.
    /// False when the frame cannot be moved, and `target` is to be drawn whole.
    fn pan(&mut self, at: &Inputs<'_>, shift: (i32, i32)) -> bool {
        let regions = Region::exposed(at.vp.pixel_size, shift);
        if !self.draw_regions(at, &regions) {
            return false;
        }
        let (Some(target), Some(spare)) = (self.target.as_ref(), self.spare.as_ref()) else {
            return false;
        };
        let rs = &self.render_state;
        let size = at.vp.pixel_size;
        mastik_render::gpu::copy_shifted(
            &rs.device,
            &rs.queue,
            &target.texture,
            &spare.texture,
            size,
            shift,
        );
        std::mem::swap(&mut self.target, &mut self.spare);
        true
    }

    /// Redraw only `regions` (`patch_regions`) by drawing them into `spare` and
    /// copying them into `target`. False when the frame cannot be patched.
    fn patch(&mut self, at: &Inputs<'_>, regions: &[Region]) -> bool {
        if regions.is_empty() {
            return true;
        }
        if !self.draw_regions(at, regions) {
            return false;
        }
        let (Some(target), Some(spare)) = (self.target.as_ref(), self.spare.as_ref()) else {
            return false;
        };
        let rs = &self.render_state;
        mastik_render::gpu::copy_regions(
            &rs.device,
            &rs.queue,
            &spare.texture,
            &target.texture,
            regions,
        );
        true
    }

    /// Draw `regions` of the frame into `spare`, made on first use
    /// (`VelloGpuRenderer::render_regions`). False when the shown frame or the
    /// regions are pinned, or the draw failed.
    fn draw_regions(&mut self, at: &Inputs<'_>, regions: &[Region]) -> bool {
        if self.pinned {
            return false;
        }
        let size = at.vp.pixel_size;
        if self.spare.as_ref().is_none_or(|s| s.size != size) {
            self.spare = Some(self.texture(size));
        }
        let Some(spare) = self.spare.as_ref() else {
            return false;
        };
        let rs = &self.render_state;
        let drawn = self.vello.render_regions(
            &rs.device,
            &rs.queue,
            at.doc,
            at.res,
            at.vp,
            at.overrides,
            &spare.view,
            regions,
            at.backdrop,
            at.images,
            at.page,
        );
        matches!(drawn, Ok(true))
    }

    /// A canvas texture of `pixel_size`, registered with egui.
    fn texture(&self, pixel_size: (u32, u32)) -> CanvasTexture {
        let texture = self
            .render_state
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("mastik-canvas"),
                size: wgpu::Extent3d {
                    width: pixel_size.0,
                    height: pixel_size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    // A pan copies the last frame in.
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let id = self.render_state.renderer.write().register_native_texture(
            &self.render_state.device,
            &view,
            wgpu::FilterMode::Nearest,
        );
        CanvasTexture {
            texture,
            view,
            size: pixel_size,
            id,
        }
    }
}

#[cfg(test)]
mod redraw_tests {
    //! When the canvas draws the page again and when it keeps its texture.
    use super::*;
    use mastik_core::kurbo::Size;

    /// One whole app frame with `events`, the clock a twentieth of a second on.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let mut frame = eframe::Frame::_new_kittest();
        let time = ctx.input(|i| i.time) + 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1320.0, 820.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
    }

    /// A headless app holding one 100 × 60 rect, settled: the frames after this
    /// draw nothing unless something changes.
    fn settled_app(ctx: &egui::Context) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x5EED);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        for _ in 0..10 {
            frame(ctx, &mut app, Vec::new());
        }
        assert!(app.canvas.draws() > 0, "fixture: the canvas was drawn");
        (app, id)
    }

    /// Draws made by `n` idle frames.
    fn idle_draws(ctx: &egui::Context, app: &mut MastikApp, n: usize) -> u64 {
        let before = app.canvas.draws();
        for _ in 0..n {
            frame(ctx, app, Vec::new());
        }
        app.canvas.draws() - before
    }

    /// Frames in which nothing the page is drawn from changed keep the texture,
    /// a pointer moving over the window included.
    ///
    /// flip: `CanvasRenderer::render` ignoring the key it kept → fails at "idle".
    /// Dropping its `wants_frame` term fails nothing here: the headless canvas does
    /// not walk the page, so no adjusted picture is ever asked for.
    #[test]
    fn frames_that_change_nothing_draw_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = settled_app(&ctx);
        assert_eq!(idle_draws(&ctx, &mut app, 5), 0, "idle");
        let before = app.canvas.draws();
        for x in [20.0, 400.0, 900.0, 1300.0] {
            frame(
                &ctx,
                &mut app,
                vec![egui::Event::PointerMoved(egui::pos2(x, 300.0))],
            );
        }
        assert_eq!(app.canvas.draws(), before, "a pointer moving");
    }

    /// `render_play` leaves the store's frame clock to the player's one
    /// `prepare` a pass, so an adjusted picture asked on one pass is still owed
    /// its next frame however often the pass draws.
    ///
    /// flip: `render_play` preparing the store itself → fails at "still owed".
    #[test]
    fn a_play_draw_leaves_the_frame_clock_to_its_caller() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let n = mastik_render::images::PREVIEW_EDGE * 2;
        let id = mastik_core::ImageId("big".into());
        let data = mastik_core::peniko::ImageData {
            data: mastik_core::peniko::Blob::new(std::sync::Arc::new(vec![
                128u8;
                (n * n * 4) as usize
            ])),
            format: mastik_core::peniko::ImageFormat::Rgba8,
            alpha_type: mastik_core::peniko::ImageAlphaType::Alpha,
            width: n,
            height: n,
        };
        app.canvas.images_mut().stand_in(&id, data);
        let mut picture = mastik_core::ImageRef::new(id);
        picture.adjust.exposure = 0.5;
        let doc = app.session.doc.clone();
        app.canvas.images_mut().prepare(&doc);
        let px = app.canvas.images().pixels(&picture).expect("held");
        assert!(px.data.width < n, "fixture: drawn from its preview");
        let scene = mastik_play::Scene {
            page: app.session.page,
            size: Size::new(10.0, 10.0),
            layers: Vec::new(),
            patches: Vec::new(),
            hint_flash: None,
        };
        let res = app.session.resolved.clone();
        for _ in 0..2 {
            let _ = app.canvas.render_play(
                &doc,
                &res,
                &scene,
                KRect::from_origin_size((0.0, 0.0), scene.size),
                (10, 10),
                mastik_core::peniko::Color::WHITE,
            );
        }
        assert!(app.canvas.images().wants_frame(), "still owed");
    }

    /// A commit, an undo, a preview, its clear, a camera move, outline view and
    /// re-shaped text each draw the page once, and the frames after draw nothing.
    ///
    /// flip: `EditorSession::clear_preview` not moving `drawn` → fails at "a
    /// cleared preview".
    #[test]
    fn each_change_to_what_is_drawn_draws_once() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = settled_app(&ctx);
        let moved = move |x: f64| {
            Transaction(vec![Operation::SetTransform {
                id,
                transform: Affine::translate((x, 0.0)),
            }])
        };
        type Change = Box<dyn Fn(&mut MastikApp)>;
        let changes: Vec<(&str, Change)> = vec![
            (
                "a commit",
                Box::new(move |a| {
                    a.session.try_commit(moved(10.0)).expect("moves");
                }),
            ),
            (
                "an undo",
                Box::new(|a| assert!(a.session.undo(), "fixture: undone")),
            ),
            (
                "a preview",
                Box::new(move |a| a.session.set_preview(&moved(40.0))),
            ),
            ("a cleared preview", Box::new(|a| a.session.clear_preview())),
            ("a camera move", Box::new(|a| a.session.camera.zoom *= 2.0)),
            ("outline view", Box::new(|a| a.outline_view = true)),
            ("re-shaped text", Box::new(|a| a.session.fonts_changed())),
        ];
        for (what, change) in changes {
            change(&mut app);
            assert_eq!(idle_draws(&ctx, &mut app, 4), 1, "{what}");
        }
    }

    /// A picture landing in the decode cache moves the store's generation, which
    /// the canvas keys on.
    ///
    /// flip: `ImageStore::ensure` not moving `generation` → fails here.
    #[test]
    fn a_decoded_picture_draws_the_page_again() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = settled_app(&ctx);
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([255, 0, 0, 255]),
        ))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode");
        app.canvas
            .images_mut()
            .insert(
                &mastik_core::ImageId("pic".into()),
                &png,
                mastik_core::ImageFormat::Png,
            )
            .expect("decodes");
        assert_eq!(idle_draws(&ctx, &mut app, 4), 1);
    }

    fn key(camera: Camera) -> DrawnKey {
        DrawnKey {
            revision: 1,
            drawn: 1,
            shaped: 1,
            images: 0,
            camera,
            size: (801, 600),
            backdrop: Color::WHITE,
            page: mastik_core::IdSource::new(1).mint(),
            outline: None,
            detail: false,
            chrome: None,
            onion: 0,
        }
    }

    /// A pan of fractional deltas at a fractional zoom moves every world point on
    /// screen by the whole pixels `pan_to` reports, and in all by the deltas to
    /// within a pixel; anything else changing is not a pan.
    ///
    /// flip: `Camera::viewport` not rounding its corner → fails at the first
    /// `pan_to` (a fractional move is no pan).
    #[test]
    fn a_pan_moves_the_drawing_by_whole_pixels() {
        let start = Camera {
            center: Point::new(123.456, -78.9),
            zoom: 0.73,
        };
        let mut camera = start;
        let mut shown = key(camera);
        let mut total = Vec2::ZERO;
        let p = Point::new(31.7, -12.2);
        for d in [
            Vec2::new(3.3, 0.0),
            Vec2::new(0.4, -7.7),
            Vec2::new(-12.25, 5.5),
        ] {
            camera.pan_pixels(d);
            total += d;
            let next = key(camera);
            let (dx, dy) = shown.pan_to(&next).expect("a pan");
            let moved =
                camera.world_to_screen(p, next.size) - shown.camera.world_to_screen(p, shown.size);
            assert!(
                (moved - Vec2::new(dx.into(), dy.into())).hypot() < 1e-6,
                "{d:?}: {moved:?} vs ({dx}, {dy})"
            );
            shown = next;
        }
        let (dx, dy) = key(start).pan_to(&key(camera)).expect("a pan");
        assert!(
            (Vec2::new(dx.into(), dy.into()) - total).hypot() <= 1.0,
            "the content followed the pointer: ({dx}, {dy}) vs {total:?}"
        );
        let mut zoomed = key(camera);
        zoomed.camera.zoom = 0.8;
        assert_eq!(key(camera).pan_to(&zoomed), None, "a zoom");
        let mut edited = key(camera);
        edited.revision = 2;
        assert_eq!(key(camera).pan_to(&edited), None, "an edit");
    }

    /// A preview or the chrome ghost changing is a preview change, whose damage
    /// the canvas bounds; re-shaped text, a commit or a camera move is not, and
    /// re-shaped text is no edit or pan either.
    ///
    /// flip: `DrawnKey::previews_to` ignoring `shaped` → fails at "re-shaped text";
    /// `edits_to` ignoring it → fails at "re-shaped text is no edit".
    #[test]
    fn only_a_preview_changing_is_patched() {
        let camera = Camera::default();
        let shown = key(camera);
        let mut preview = key(camera);
        preview.drawn = 2;
        assert!(shown.previews_to(&preview), "a preview");
        let mut chrome = key(camera);
        chrome.chrome = Some((
            mastik_core::IdSource::new(5).mint(),
            mastik_render::Ghost {
                parent: shown.page,
                index: 0,
                node: mastik_render::GhostNode {
                    id: mastik_core::IdSource::new(6).mint(),
                    transform: Affine::IDENTITY,
                    kind: NodeKind::Group,
                    paint: Default::default(),
                    effects: Vec::new(),
                    text: None,
                    path: None,
                    rule: Default::default(),
                    opacity: 1.0,
                    blend: mastik_core::BlendMode::Normal,
                    visible: true,
                    clip: false,
                    mask: false,
                    mask_mode: Default::default(),
                    mask_inverted: false,
                    frame: None,
                    children: Vec::new(),
                },
            },
        ));
        assert!(shown.previews_to(&chrome), "the chrome ghost");
        let mut shaped = key(camera);
        shaped.drawn = 2;
        shaped.shaped = 2;
        assert!(!shown.previews_to(&shaped), "re-shaped text");
        assert!(!shown.edits_to(&shaped), "re-shaped text is no edit");
        assert_eq!(shown.pan_to(&shaped), None, "re-shaped text is no pan");
        let mut commit = key(camera);
        commit.revision = 2;
        assert!(!shown.previews_to(&commit), "a commit");
        let mut moved = camera;
        moved.pan_pixels(Vec2::new(5.0, 0.0));
        assert!(!shown.previews_to(&key(moved)), "a camera move");
    }

    /// Re-shaped text moves `shaped`, not only `drawn`.
    ///
    /// flip: `EditorSession::fonts_changed` not moving `shaped` → fails here.
    #[test]
    fn re_shaped_text_moves_its_own_stamp() {
        let mut session = EditorSession::new();
        let (drawn, shaped) = (session.drawn(), session.shaped());
        session.fonts_changed();
        assert_ne!(session.drawn(), drawn, "fixture: drawn moved");
        assert_ne!(session.shaped(), shaped, "re-shaped text");
    }

    /// A page of two frames and a loose rect, each filled, the first frame
    /// holding a rect of its own: (session, [frame a, its child, frame b, rect c]).
    fn edit_fixture() -> (EditorSession, [NodeId; 4]) {
        let mut ids = mastik_core::IdSource::new(0xED17);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [a, child, b, c] = [ids.mint(), ids.mint(), ids.mint(), ids.mint()];
        let rect = |w, h| NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let board = |w, h| NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let create = |id, parent, index, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let fill = |id, rgb: [u8; 3]| Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: mastik_core::Brush::Solid(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255))
                    .into(),
                visible: true,
            }]),
        };
        doc.apply(&Transaction(vec![
            create(a, root, 0, board(200.0, 150.0), (20.0, 20.0)),
            create(child, a, 0, rect(60.0, 40.0), (10.0, 10.0)),
            create(b, root, 1, board(120.0, 100.0), (300.0, 40.0)),
            create(c, root, 2, rect(50.0, 50.0), (100.0, 250.0)),
            fill(a, [240, 240, 240]),
            fill(child, [200, 30, 30]),
            fill(b, [30, 30, 200]),
            fill(c, [30, 160, 30]),
        ]))
        .expect("the fixture");
        let mut session = EditorSession::new();
        session.adopt_document(doc, None);
        (session, [a, child, b, c])
    }

    /// The page as `session` draws it now, through `vp`, on the CPU.
    fn page_pixels(session: &EditorSession, vp: &mastik_render::Viewport) -> Vec<u8> {
        let (doc, res, overrides) = session.render_inputs();
        mastik_render::VelloCpuRenderer::new()
            .render_subtrees_with(
                doc,
                res,
                vp,
                &mastik_render::ImageStore::default(),
                &[session.page],
                overrides,
            )
            .0
    }

    /// Draw `session` through the headless canvas, as a frame would.
    fn draw(canvas: &mut CanvasRenderer, session: &EditorSession, camera: &Camera, px: (u32, u32)) {
        let (doc, res, overrides) = session.render_inputs();
        let stamps = (session.revision(), session.drawn(), session.shaped());
        canvas.render(
            doc,
            res,
            overrides,
            stamps,
            session.ink(),
            camera,
            px,
            Color::WHITE,
            session.page,
        );
    }

    /// A previewed pattern source redraws the layer tiling it through the map of
    /// who tiles what, kept for the document's revision across the drag's frames,
    /// equal to a fresh scan, and replaced once a commit makes a new revision.
    /// flip: `users_at` keeping a map whatever its revision → fails at "the user".
    #[test]
    fn a_previewed_source_redraws_its_users_through_the_kept_map() {
        let (mut session, [_, _, b, c]) = edit_fixture();
        let mut canvas = CanvasRenderer::headless();
        let camera = Camera {
            center: Point::new(220.0, 170.0),
            zoom: 1.0,
        };
        let px = (400, 300);
        let kept = |canvas: &CanvasRenderer| canvas.users.as_ref().map(|(at, u)| (*at, u.clone()));
        draw(&mut canvas, &session, &camera, px);
        let untiled = session.revision();
        assert_eq!(
            kept(&canvas),
            Some((untiled, Default::default())),
            "fixture"
        );
        session
            .try_commit(Transaction(vec![Operation::SetFills {
                id: c,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Pattern(mastik_core::pattern::PatternPaint::new(b))
                        .into(),
                    visible: true,
                }]),
            }]))
            .expect("c tiles b");
        draw(&mut canvas, &session, &camera, px);
        let tiled = session.revision();
        let vp = camera.viewport(px);
        let (doc, res, _) = session.render_inputs();
        let user = mastik_render::scene::device_box(&vp, res.ink_bounds(c).expect("c's ink"));
        let scanned = mastik_core::pattern::users(doc);
        assert_eq!(scanned.get(&b), Some(&vec![c]), "fixture: c tiles b");
        for x in [310.0, 320.0, 330.0] {
            session.set_preview(&Transaction(vec![Operation::SetTransform {
                id: b,
                transform: Affine::translate((x, 40.0)),
            }]));
            draw(&mut canvas, &session, &camera, px);
            let patched = canvas.patched().expect("a patch, not a whole frame");
            assert!(
                patched.iter().any(|r| {
                    let (x0, y0) = (f64::from(r.at.0), f64::from(r.at.1));
                    let (x1, y1) = (x0 + f64::from(r.size.0), y0 + f64::from(r.size.1));
                    x0 < user.x1 && user.x0 < x1 && y0 < user.y1 && user.y0 < y1
                }),
                "the user redraws: {patched:?} misses {user:?}"
            );
            assert_eq!(
                kept(&canvas),
                Some((tiled, scanned.clone())),
                "kept across the drag"
            );
        }
        session
            .try_commit(Transaction(vec![Operation::SetTransform {
                id: b,
                transform: Affine::translate((330.0, 40.0)),
            }]))
            .expect("the drag commits");
        draw(&mut canvas, &session, &camera, px);
        assert_ne!(session.revision(), tiled, "fixture: a new revision");
        assert_eq!(
            kept(&canvas).map(|(at, _)| at),
            Some(session.revision()),
            "dropped on commit"
        );
    }

    /// The vision pass runs once for each frame drawn into the texture or change
    /// of simulation, not on every repaint, and ending the mode forgets the copy.
    /// flip: `seen_through` ignoring `seen_from` → fails at "idle repaints".
    #[test]
    fn the_vision_pass_runs_only_when_what_it_reads_changed() {
        let (mut session, [a, ..]) = edit_fixture();
        let mut canvas = CanvasRenderer::headless();
        let camera = Camera {
            center: Point::new(220.0, 170.0),
            zoom: 1.0,
        };
        let px = (400, 300);
        let blur = crate::modes::vision::Seen {
            effect: mastik_render::vision::Effect::Blur { sigma: 1.0 },
            scale: 1.0,
            region: [0, 0, 400, 300],
        };
        let stronger = crate::modes::vision::Seen {
            effect: mastik_render::vision::Effect::Blur { sigma: 2.0 },
            ..blur
        };
        let shown = |canvas: &mut CanvasRenderer, session: &EditorSession, seen| {
            draw(canvas, session, &camera, px);
            canvas.seen_through(egui::TextureId::Managed(0), seen);
            canvas.vision_runs()
        };
        assert_eq!(
            shown(&mut canvas, &session, Some(blur)),
            1,
            "the first frame"
        );
        for _ in 0..5 {
            assert_eq!(shown(&mut canvas, &session, Some(blur)), 1, "idle repaints");
        }
        assert_eq!(
            shown(&mut canvas, &session, Some(stronger)),
            2,
            "a new severity"
        );
        session
            .try_commit(Transaction(vec![Operation::SetTransform {
                id: a,
                transform: Affine::translate((15.0, 0.0)),
            }]))
            .expect("moves");
        assert_eq!(
            shown(&mut canvas, &session, Some(stronger)),
            3,
            "a redrawn page"
        );
        assert_eq!(
            shown(&mut canvas, &session, Some(stronger)),
            3,
            "idle again"
        );
        assert_eq!(shown(&mut canvas, &session, None), 3, "the mode off");
        assert_eq!(
            shown(&mut canvas, &session, Some(stronger)),
            4,
            "the mode back on"
        );
    }

    /// After each commit, undo, redo and preview of every kind — moves, recolours,
    /// deletes, reparents, a wrap, effects, an insert, ink past its box, a page's
    /// mode, a fill-less glass, a reorder, opacity, visibility, a boolean operand,
    /// a clip escape, a ghost — the canvas patches rather than drawing whole, and
    /// every pixel the edit changed lies inside the patch.
    ///
    /// flip: `edit_damage` leaving out the ink `InkLog` recorded → fails at "a
    /// delete"; leaving out the preview's ink → fails at "its commit, elsewhere";
    /// `InkLog::record` measuring only the tops and the deleted → fails at "a wrap
    /// into a new group"; `world_ink_of_parts` returning `world_bounds_of_parts` →
    /// fails at "a delete of the trimmed text"; `SetModes` dirtying only its node →
    /// fails at "a page's mode"; `touched` without the ghosts' parents → fails at
    /// "a ghost in a group previewed". Dropping its `order` chain does not bite:
    /// `absorb` gives a reordered node an entry of its own.
    #[test]
    fn an_edit_redraws_only_where_it_changed_the_page() {
        let (mut session, [a, child, b, c]) = edit_fixture();
        let mut canvas = CanvasRenderer::headless();
        let camera = Camera {
            center: Point::new(220.0, 170.0),
            zoom: 1.5,
        };
        let px = (720, 520);
        let vp = camera.viewport(px);
        let mut minted = mastik_core::IdSource::new(0xF4E5);
        let (fresh, wrap, words, star) =
            (minted.mint(), minted.mint(), minted.mint(), minted.mint());
        let (light, dark, tint) = (minted.mint_mode(), minted.mint_mode(), minted.mint_var());
        let (bar, glass) = (minted.mint(), minted.mint());
        let clipper = minted.mint();
        let board = |w, h| NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let (stack, under, over, union, left, right, inside, ghost) = (
            minted.mint(),
            minted.mint(),
            minted.mint(),
            minted.mint(),
            minted.mint(),
            minted.mint(),
            minted.mint(),
            minted.mint(),
        );
        let square = |w, h| NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let solid = |id, rgb: [u8; 3]| Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: mastik_core::Brush::Solid(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255))
                    .into(),
                visible: true,
            }]),
        };
        let made = |id, parent, index, kind, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(Affine::translate(at)),
            name: None,
        };
        // For the previews: a group of two overlapping rects, a union of two, and
        // a rect in a small clipping frame.
        let previewed = vec![
            made(stack, session.page, 0, NodeKind::Group, (232.0, 30.0)),
            made(under, stack, 0, square(30.0, 30.0), (0.0, 0.0)),
            solid(under, [20, 120, 200]),
            made(over, stack, 1, square(30.0, 30.0), (15.0, 15.0)),
            solid(over, [200, 120, 20]),
            made(
                union,
                session.page,
                0,
                NodeKind::Boolean {
                    op: mastik_core::BoolOp::Union,
                },
                (235.0, 100.0),
            ),
            made(left, union, 0, square(30.0, 30.0), (0.0, 0.0)),
            made(right, union, 1, square(30.0, 30.0), (20.0, 20.0)),
            solid(union, [120, 20, 160]),
            made(clipper, session.page, 0, board(50.0, 50.0), (260.0, 170.0)),
            made(inside, clipper, 0, square(30.0, 30.0), (10.0, 10.0)),
            solid(inside, [20, 160, 120]),
        ];
        // Ink that reaches past its box, and a fill-less glass over a bar, placed
        // before the first draw: new text is shaped, which draws whole.
        let placed = vec![
            Operation::CreateNode {
                id: bar,
                parent: session.page,
                index: 0,
                kind: square(70.0, 20.0),
                transform: Some(Affine::translate((380.0, 290.0))),
                name: None,
            },
            Operation::SetFills {
                id: bar,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::Brush::Solid(Color::from_rgba8(220, 20, 20, 255)).into(),
                    visible: true,
                }]),
            },
            Operation::CreateNode {
                id: glass,
                parent: session.page,
                index: 1,
                kind: square(40.0, 40.0),
                transform: Some(Affine::translate((390.0, 280.0))),
                name: None,
            },
            Operation::SetEffects {
                id: glass,
                effects: mastik_core::item::keyed_by_position([mastik_core::Effect::new(
                    mastik_core::EffectKind::background_blur(10.0),
                )]),
            },
            Operation::CreateNode {
                id: words,
                parent: session.page,
                index: 0,
                kind: NodeKind::Text {
                    content: "gypsy jumpy".into(),
                    style: Box::new(mastik_core::TextStyle {
                        font_size: 40.0,
                        ..Default::default()
                    }),
                    spans: Default::default(),
                    para_spans: Default::default(),
                    paragraph: Default::default(),
                    block: mastik_core::BlockStyle {
                        trim: mastik_core::BoxTrim::CapToBaseline,
                        ..Default::default()
                    },
                    sizing: mastik_core::TextSizing::Auto,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: Some(Affine::translate((30.0, 190.0))),
                name: None,
            },
            Operation::CreateNode {
                id: star,
                parent: session.page,
                index: 0,
                kind: NodeKind::Star {
                    size: Size::new(70.0, 70.0),
                    points: 5,
                    inner_ratio: 0.38,
                    corner_radius: 0.0,
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((350.0, 170.0))),
                name: None,
            },
            Operation::SetStrokes {
                id: star,
                strokes: mastik_core::item::keyed_by_position([mastik_core::Stroke {
                    width: 10.0,
                    ..Default::default()
                }]),
            },
        ];
        session
            .try_commit(Transaction(placed))
            .expect("the fixture");
        session
            .try_commit(Transaction(previewed))
            .expect("the previews' fixture");
        draw(&mut canvas, &session, &camera, px);
        let moved = |id, x, y| Operation::SetTransform {
            id,
            transform: Affine::translate((x, y)),
        };
        let shadow = mastik_core::item::keyed_by_position([mastik_core::Effect {
            kind: mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
                offset: Vec2::new(0.0, 12.0),
                blur: 10.0,
                spread: 0.0,
                color: Color::from_rgba8(0, 0, 0, 160),
                blend: mastik_core::BlendMode::Normal,
            }),
            visible: true,
            vars: Default::default(),
        }]);
        type Edit = Box<dyn Fn(&mut EditorSession)>;
        let commit = |tx: Vec<Operation>| -> Edit {
            Box::new(move |s| s.try_commit(Transaction(tx.clone())).expect("commits"))
        };
        let edits: Vec<(&str, Edit)> = vec![
            (
                "a move inside a frame",
                commit(vec![moved(child, 90.0, 70.0)]),
            ),
            (
                "a recolour",
                commit(vec![Operation::SetFills {
                    id: c,
                    fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                        brush: mastik_core::Brush::Solid(Color::from_rgba8(250, 200, 0, 255))
                            .into(),
                        visible: true,
                    }]),
                }]),
            ),
            (
                "a preview",
                Box::new(move |s| s.set_preview(&Transaction(vec![moved(c, 160.0, 260.0)]))),
            ),
            (
                "its commit, elsewhere",
                commit(vec![moved(c, 175.0, 260.0)]),
            ),
            ("a delete", commit(vec![Operation::DeleteNode { id: b }])),
            ("its undo", Box::new(|s| assert!(s.undo(), "undone"))),
            ("its redo", Box::new(|s| assert!(s.redo(), "redone"))),
            (
                "a reparent across frames",
                commit(vec![Operation::Reparent {
                    id: child,
                    new_parent: session.page,
                    index: 0,
                }]),
            ),
            (
                "a wrap into a new group, elsewhere",
                commit(vec![
                    Operation::CreateNode {
                        id: wrap,
                        parent: session.page,
                        index: 0,
                        kind: NodeKind::Group,
                        transform: Some(Affine::translate((60.0, 40.0))),
                        name: None,
                    },
                    Operation::Reparent {
                        id: c,
                        new_parent: wrap,
                        index: 0,
                    },
                ]),
            ),
            (
                "a shadow",
                commit(vec![Operation::SetEffects {
                    id: a,
                    effects: shadow.clone(),
                }]),
            ),
            (
                "an insert",
                commit(vec![
                    Operation::CreateNode {
                        id: fresh,
                        parent: session.page,
                        index: 0,
                        kind: NodeKind::Rect {
                            size: Size::new(30.0, 30.0),
                            corner_radii: Default::default(),
                            corner_smoothing: 0.0,
                        },
                        transform: Some(Affine::translate((240.0, 220.0))),
                        name: None,
                    },
                    Operation::SetFills {
                        id: fresh,
                        fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                            brush: mastik_core::Brush::Solid(Color::BLACK).into(),
                            visible: true,
                        }]),
                    },
                ]),
            ),
            (
                "a delete of the trimmed text",
                commit(vec![Operation::DeleteNode { id: words }]),
            ),
            (
                "a delete of the mitred star",
                commit(vec![Operation::DeleteNode { id: star }]),
            ),
            (
                "a two-mode colour on a layer",
                commit(vec![
                    Operation::AddMode {
                        collection: mastik_core::variable::CollectionId::FIRST,
                        mode: mastik_core::Mode {
                            id: light,
                            name: "Light".into(),
                        },
                        index: 0,
                        cells: vec![],
                    },
                    Operation::AddMode {
                        collection: mastik_core::variable::CollectionId::FIRST,
                        mode: mastik_core::Mode {
                            id: dark,
                            name: "Dark".into(),
                        },
                        index: 1,
                        cells: vec![],
                    },
                    Operation::AddVariable {
                        var: mastik_core::Variable {
                            id: tint,
                            name: "tint".into(),
                            kind: mastik_core::VarKind::Color,
                            cells: [
                                (
                                    light,
                                    mastik_core::Cell::Color(Color::from_rgba8(0, 120, 0, 255)),
                                ),
                                (
                                    dark,
                                    mastik_core::Cell::Color(Color::from_rgba8(250, 0, 200, 255)),
                                ),
                            ]
                            .into(),
                            scope: None,
                            origin: None,
                            forked: None,
                            description: String::new(),
                        },
                    },
                    Operation::SetFills {
                        id: fresh,
                        fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                            brush: mastik_core::BrushSource::Bound {
                                var: tint,
                                alpha: 1.0,
                            },
                            visible: true,
                        }]),
                    },
                ]),
            ),
            (
                "a page's mode",
                commit(vec![Operation::SetModes {
                    id: session.page,
                    modes: vec![dark],
                }]),
            ),
            (
                "its undo, the page's mode",
                Box::new(|s| assert!(s.undo(), "undone")),
            ),
            (
                "a fill-less glass, previewed",
                Box::new(move |s| s.set_preview(&Transaction(vec![moved(glass, 405.0, 285.0)]))),
            ),
            (
                "the glass's commit, elsewhere",
                commit(vec![moved(glass, 400.0, 275.0)]),
            ),
            (
                "a reorder previewed inside a group",
                Box::new(move |s| {
                    s.set_preview(&Transaction(vec![Operation::Reorder {
                        id: under,
                        index: 1,
                    }]))
                }),
            ),
            (
                "an opacity previewed",
                Box::new(move |s| {
                    s.set_preview(&Transaction(vec![Operation::SetOpacity {
                        id: over,
                        opacity: 0.3,
                    }]))
                }),
            ),
            (
                "a visibility previewed",
                Box::new(move |s| {
                    s.set_preview(&Transaction(vec![Operation::SetVisible {
                        id: over,
                        visible: false,
                    }]))
                }),
            ),
            (
                "effects previewed",
                Box::new({
                    let shadow = shadow.clone();
                    move |s| {
                        s.set_preview(&Transaction(vec![Operation::SetEffects {
                            id: under,
                            effects: shadow.clone(),
                        }]))
                    }
                }),
            ),
            (
                "a boolean's operand previewed",
                Box::new(move |s| s.set_preview(&Transaction(vec![moved(right, 35.0, 5.0)]))),
            ),
            (
                "a drag out of a frame's clip previewed",
                Box::new(move |s| {
                    s.set_preview_escaping(&Transaction(vec![moved(inside, 35.0, 10.0)]), &[inside])
                }),
            ),
            (
                "a ghost in a group previewed",
                Box::new(move |s| {
                    s.set_preview(&Transaction(vec![
                        made(ghost, stack, 2, square(20.0, 20.0), (30.0, 0.0)),
                        solid(ghost, [0, 0, 0]),
                    ]))
                }),
            ),
            ("the previews ended", Box::new(|s| s.clear_preview())),
        ];
        for (what, edit) in edits {
            let before = page_pixels(&session, &vp);
            edit(&mut session);
            draw(&mut canvas, &session, &camera, px);
            let regions = canvas
                .patched()
                .unwrap_or_else(|| panic!("{what}: drawn whole"));
            let after = page_pixels(&session, &vp);
            assert!(before != after, "fixture: {what} changed the page");
            let inside = |x: u32, y: u32| {
                regions.iter().any(|r| {
                    (r.at.0..r.at.0 + r.size.0).contains(&x)
                        && (r.at.1..r.at.1 + r.size.1).contains(&y)
                })
            };
            for (i, (p, q)) in before.chunks(4).zip(after.chunks(4)).enumerate() {
                let (x, y) = (i as u32 % px.0, i as u32 / px.0);
                assert!(
                    p == q || inside(x, y),
                    "{what}: ({x}, {y}) changed outside the patch"
                );
            }
        }
    }

    /// An edit draws whole where its damage cannot be bounded: in outline view,
    /// with a mask among the page's layers, and when the canvas has missed a step.
    ///
    /// flip: `DrawnKey::edits_to` not refusing outline mode → fails at "outline".
    #[test]
    fn an_edit_draws_whole_where_its_damage_is_unbounded() {
        let camera = Camera::default();
        let px = (400, 300);
        let nudge = |id, x| {
            Transaction(vec![Operation::SetTransform {
                id,
                transform: Affine::translate((x, 0.0)),
            }])
        };

        let (mut session, [_, child, _, c]) = edit_fixture();
        let mut canvas = CanvasRenderer::headless();
        draw(&mut canvas, &session, &camera, px);
        session.try_commit(nudge(c, 5.0)).expect("moves");
        draw(&mut canvas, &session, &camera, px);
        assert!(canvas.patched().is_some(), "fixture: a plain edit patches");

        // Re-installed every frame, as the app does: a commit clears it.
        session.set_outline(Some(Color::BLACK));
        draw(&mut canvas, &session, &camera, px);
        session.try_commit(nudge(c, 9.0)).expect("moves");
        session.set_outline(Some(Color::BLACK));
        draw(&mut canvas, &session, &camera, px);
        assert!(canvas.patched().is_none(), "outline");
        session.set_outline(None);

        session
            .try_commit(Transaction(vec![Operation::SetMask { id: c, mask: true }]))
            .expect("a mask");
        draw(&mut canvas, &session, &camera, px);
        assert!(canvas.patched().is_none(), "a mask among the page's layers");
        session
            .try_commit(Transaction(vec![Operation::SetMask { id: c, mask: false }]))
            .expect("no mask");
        draw(&mut canvas, &session, &camera, px);
        assert!(
            canvas.patched().is_none(),
            "a mask gone from the page's layers"
        );

        draw(&mut canvas, &session, &camera, px);
        for x in 0..=InkLog::KEPT {
            session.try_commit(nudge(child, x as f64)).expect("moves");
        }
        draw(&mut canvas, &session, &camera, px);
        assert!(canvas.patched().is_none(), "steps past what the log keeps");
    }

    /// A chart edit redraws the parts its regeneration writes: every pixel that
    /// changed lies in the patch.
    /// flip: `InkLog::record` pushing the regeneration's record apart → fails at
    /// "changed outside the patch".
    #[test]
    fn a_chart_edit_patches_its_regenerated_parts() {
        use mastik_core::chart::{Chart, ChartKind};
        let camera = Camera::default();
        let px = (400, 300);
        let (mut session, _) = edit_fixture();
        let id = session.ids.mint();
        let page = session.page;
        let index = session.doc.get(page).map_or(0, |n| n.children().len());
        let vp = camera.viewport(px);
        let tx = mastik_core::edit::create_chart(
            id,
            page,
            index,
            Affine::IDENTITY,
            mastik_core::kurbo::Point::new(vp.view.x0 + 20.0, vp.view.y0 + 20.0),
            mastik_core::kurbo::Point::new(vp.view.x0 + 300.0, vp.view.y0 + 220.0),
            Some(Color::WHITE),
            Chart::sample(ChartKind::Column),
        );
        session.try_commit(tx).expect("a chart");
        let mut canvas = CanvasRenderer::headless();
        draw(&mut canvas, &session, &camera, px);
        let mut bar = session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap();
        bar.kind = ChartKind::Bar;
        let before = page_pixels(&session, &vp);
        session
            .try_commit(Transaction(vec![Operation::SetChart {
                id,
                chart: Some(Box::new(bar)),
            }]))
            .expect("a bar chart");
        draw(&mut canvas, &session, &camera, px);
        let after = page_pixels(&session, &vp);
        assert!(before != after, "fixture: the edit changed the page");
        // Drawn whole is right too: a remade part with no ink box leaves the
        // edit's old ink unbounded.
        let regions = canvas.patched().unwrap_or_default();
        let whole = canvas.patched().is_none();
        let inside = |x: u32, y: u32| {
            regions.iter().any(|r| {
                (r.at.0..r.at.0 + r.size.0).contains(&x) && (r.at.1..r.at.1 + r.size.1).contains(&y)
            })
        };
        for (i, (p, q)) in before.chunks(4).zip(after.chunks(4)).enumerate() {
            let (x, y) = (i as u32 % px.0, i as u32 / px.0);
            assert!(
                whole || p == q || inside(x, y),
                "({x}, {y}) changed outside the patch"
            );
        }
    }
}
