//! Scene building, shared by both backends (§6.3).
//!
//! Walks the document in z-order (culled to the viewport) and issues draw calls
//! to a backend-agnostic [`ScenePainter`], so the CPU and GPU backends share one
//! walk.
//!
//! - **Brushes, not colours.** Gradients travel as the model's `Brush` in the
//!   node's local space. An image's coordinates are its own pixel grid, so every draw
//!   carries a [`Framing`] beside the brush (see `framing_of`).
//! - **Artboards clip** unless `Node::clip` is off, which also turns off subtree
//!   culling.
//! - **Opacity is a layer**, pushed only when a node needs one: folding it into
//!   each child's alpha is wrong where children overlap.
//! - **A blend mode is the outermost layer**, outside the effect layer, pushed
//!   only when the node isolates (`BlendMode::isolates`) or is a top-level frame
//!   holding a blended layer.

use crate::overrides::{GhostNode, RenderOverrides, Slot, Viewport};
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};
use mastik_core::Brush;
use mastik_core::text::{Glyph as TextGlyph, TextLayout};
use mastik_core::{
    BlendMode, Document, Effect, Framing, MaskMode, NodeId, NodeKind, Paint, Resolved, Stroke,
    StrokeAlign, geometry,
};

mod backdrop;
mod brush;
mod fx;
mod ghost;
mod mask;
mod measure;
mod pattern;
mod snap;
mod stroke;
mod text;

use backdrop::*;
use brush::*;
use fx::*;
use ghost::*;
use mask::*;
use measure::*;
use pattern::*;
use snap::*;
use stroke::*;
use text::*;

pub use fx::MAX_DEVICE_EXTENT;
pub(crate) use fx::{blends, ghost_blends, mix, shadows_blend};
pub use mastik_core::text::decoration_path;
pub use measure::{
    damage, device_box, preview_ink, spread_through_backdrops, top_level_ink, tops_of,
};
pub(crate) use snap::{Edges, device_base};

const TOLERANCE: f64 = 0.1;

/// A stroke reduced to what a backend needs to draw it.
///
/// Always centred: inside and outside are built in [`paint_strokes`] from a
/// doubled width and a clip. `dashes` is the pattern as drawn
/// (`geometry::resolved_dashes`).
pub struct StrokePaint<'a> {
    pub brush: &'a Brush,
    /// How an image brush sits in the frame; [`None`] for other brushes or a lost
    /// image. The frame is the *shape's* box, not the ink's.
    pub framing: Option<Framing>,
    pub width: f64,
    pub join: kurbo::Join,
    /// The cap at each subpath's and dash's start.
    pub cap: kurbo::Cap,
    /// The cap at each subpath's and dash's end.
    pub end_cap: kurbo::Cap,
    /// Mitre limit as a ratio, kurbo's own unit.
    pub miter_limit: f64,
    pub dashes: Vec<f64>,
    pub dash_offset: f64,
}

/// How a clip path's interior is decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ClipRule {
    /// Winding number ≠ 0.
    #[default]
    NonZero,
    /// Odd crossing count: "everything except this shape" (an outside stroke's
    /// clip), whatever the path's winding direction.
    EvenOdd,
}

impl From<mastik_core::FillRule> for ClipRule {
    /// Two types so the painter API does not depend on the document model.
    fn from(r: mastik_core::FillRule) -> Self {
        match r {
            mastik_core::FillRule::NonZero => ClipRule::NonZero,
            mastik_core::FillRule::EvenOdd => ClipRule::EvenOdd,
        }
    }
}

/// A run of shaped glyphs handed to a backend. Glyph positions are in
/// text-LOCAL space (y on the baseline); `transform` maps that to world space.
pub struct TextRun<'a> {
    /// The font blob (+ face index) as parley resolved it.
    pub font: &'a mastik_core::peniko::FontData,
    pub font_size: f32,
    /// Normalized variable-axis coordinates (i16, skrifa convention).
    pub coords: &'a [i16],
    pub brush: &'a Brush,
    /// As [`StrokePaint::framing`]; the type's own box is the frame, so an
    /// image-filled headline shows one picture across it, not one per run.
    pub framing: Option<Framing>,
    pub glyphs: &'a [TextGlyph],
}

/// Backend-agnostic drawing sink. Paths and glyphs are LOCAL, brushes in the same
/// space; `transform` maps them to world space.
///
/// An image brush needs `framing`, the map from source pixels to local space,
/// resolved once by [`mastik_core::ImageRef::framing`] so both backends and the SVG
/// writer agree; [`None`] for every other brush.
pub trait ScenePainter {
    /// Whether this painter can put `id`'s pixels on the page. The store belongs
    /// to the backend and the placeholder's geometry to the walk, so there is one
    /// drawing (§15 D179).
    fn has_image(&self, id: &mastik_core::ImageId) -> bool;

    /// Whether `id`'s pixels are still being decoded (`ImageStore::pending`),
    /// so the picture draws nothing yet rather than the placeholder.
    fn image_pending(&self, _id: &mastik_core::ImageId) -> bool {
        false
    }

    /// The pixel size of pixels this painter holds under `id`
    /// (`ImageStore::held_size`), which frames a picture the document's table
    /// lacks: a retouch stand-in, or a placement still being dragged out.
    fn held_size(&self, _id: &mastik_core::ImageId) -> Option<(u32, u32)> {
        None
    }

    /// Fill `path`, deciding its interior by `rule`. A parameter, not a mode:
    /// `vello_cpu` keeps a fill rule until changed, so a forgotten restore would
    /// tint later fills on one backend only.
    fn fill_path(
        &mut self,
        transform: Affine,
        path: &BezPath,
        brush: &Brush,
        framing: Option<Framing>,
        rule: ClipRule,
    );
    fn stroke_path(&mut self, transform: Affine, path: &BezPath, stroke: &StrokePaint<'_>);
    fn draw_text(&mut self, transform: Affine, run: &TextRun<'_>);

    /// The world-to-device transform a stroke the walk flattens itself is
    /// flattened through, where the walk's own is `base`. A measure walks on a
    /// grid far finer than a screen and answers the screen's.
    fn flatten_base(&self, base: Affine) -> Affine {
        base
    }

    /// Begin a composited group: everything until [`Self::pop_layer`] is drawn
    /// offscreen, clipped to `clip` (in `transform`'s space) if given, then
    /// composited at `opacity`.
    fn push_layer(
        &mut self,
        transform: Affine,
        clip: Option<&BezPath>,
        rule: ClipRule,
        opacity: f32,
    );

    /// Begin a layer composited over the enclosing layer **as an alpha mask**: what
    /// is there survives in proportion to the alpha drawn here (`Compose::DestIn`).
    /// The caller owes it an enclosing layer holding *only* what is to be masked,
    /// or the composite erases artwork behind it.
    fn push_mask_layer(&mut self);

    /// [`Self::push_mask_layer`] reading the drawn ink's **luminance** rather than
    /// its alpha: what is there survives in proportion to the brightness drawn
    /// here times its alpha (sRGB weights 0.2125, 0.7154, 0.0721, vello's). The
    /// default masks by alpha; shipping backends override.
    fn push_luminance_mask_layer(&mut self) {
        self.push_mask_layer();
    }

    /// Begin a layer composited over the enclosing layer **as an eraser**: what is
    /// there survives in proportion to the alpha *not* drawn here
    /// (`Compose::DestOut`). The caller owes it an enclosing layer holding only
    /// what is to be erased, as [`Self::push_mask_layer`] does. The default
    /// composites plainly; shipping backends override.
    fn push_erase_layer(&mut self) {
        self.push_layer(Affine::IDENTITY, None, ClipRule::NonZero, 1.0);
    }

    /// [`Self::push_erase_layer`] for an inverted mask's ink, which is a layer of
    /// the document rather than a knock-out the walk made, so a painter that
    /// traces artwork still traces it.
    fn push_ink_erase_layer(&mut self) {
        self.push_erase_layer();
    }

    /// Begin a layer composited over the enclosing layer **by adding** to it
    /// (`Compose::Plus`): what fills a hole [`Self::push_erase_layer`] left, in
    /// proportion to how far it was erased. The default composites plainly;
    /// shipping backends override.
    fn push_add_layer(&mut self) {
        self.push_layer(Affine::IDENTITY, None, ClipRule::NonZero, 1.0);
    }

    /// Fill the whole current target opaque white, under no transform: what an
    /// inverted luminance mask lays inside its [`Self::push_erase_layer`] before
    /// [`Self::push_luminance_mask_layer`] cuts it down to the mask's brightness.
    /// The default draws nothing, which a painter that measures or traces wants.
    fn fill_cover(&mut self) {}

    /// Begin a layer **filtered** before it is composited: a node's effect stack
    /// (§5.3a). `bounds` is the node's ink box in `transform`'s space, grown by
    /// [`mastik_core::effect::stack_escape`]; it comes from the walk so both
    /// backends allocate the same buffer. The default composites plainly, drawing
    /// the artwork unfiltered rather than dropping it; shipping backends override.
    fn push_effect_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
    ) {
        let _ = (bounds, effects);
        self.push_layer(transform, None, ClipRule::NonZero, 1.0);
    }

    /// [`Self::push_effect_layer`] keeping only the shadows `effects` casts, the
    /// layer itself left out (`effects::run_shadows`): one pass of a layer whose
    /// shadows blend ([`shadow_passes`]). The default keeps the layer too.
    fn push_shadow_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
    ) {
        self.push_effect_layer(transform, bounds, effects);
    }

    /// Begin one of a glass's layers (`effects::run_glass`): `effects` run over
    /// what is drawn until [`Self::pop_layer`], with `outline` (in `transform`'s
    /// space, filled by `rule`) as the silhouette the glass's edge is measured
    /// from. The default is the plain effect layer, which draws a backdrop as an
    /// even blur and a rim as nothing; shipping backends override.
    fn push_glass_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        effects: &[mastik_core::Keyed<Effect>],
        part: crate::effects::GlassPart,
        outline: &BezPath,
        rule: ClipRule,
    ) {
        let _ = (part, outline, rule);
        self.push_effect_layer(transform, bounds, effects);
    }

    /// Begin an unclipped layer composited over the enclosing one by `mode`
    /// ([`mastik_core::Node::blend`]). Normal is an isolation group. The default
    /// composites plainly; shipping backends override.
    fn push_blend_layer(&mut self, mode: mastik_core::BlendMode) {
        let _ = mode;
        self.push_layer(Affine::IDENTITY, None, ClipRule::NonZero, 1.0);
    }

    fn pop_layer(&mut self);

    /// The opaque colour the target holds before the walk draws, which a
    /// background blur at the top of the walk reads behind the artwork: the
    /// canvas's ground. `None` where any ground is laid after the drawing (every
    /// export), and the backdrop is then transparent where nothing is drawn.
    fn ground(&self) -> Option<mastik_core::peniko::Color> {
        None
    }

    /// Whether a background blur's backdrop is drawn through this painter
    /// ([`paint_backdrop`]). One measuring ink or tracing outlines says no: the
    /// backdrop lies inside the layer's own outline, and repainting what is
    /// behind it would measure or trace that twice.
    fn paints_backdrops(&self) -> bool {
        true
    }

    /// Whether a pattern's tiles are drawn through this painter. One measuring
    /// ink or tracing outlines says no, and the pattern's fill or stroke is drawn
    /// as a solid instead: its tiles reach past the ink they are masked to.
    fn draws_patterns(&self) -> bool {
        true
    }

    /// The local box a background blur draws inside, under `transform`, for a
    /// painter that draws no backdrop ([`Self::paints_backdrops`]) but must still
    /// count where one lands: a fill-less glass draws nothing else.
    fn backdrop_box(&mut self, transform: Affine, local: Rect) {
        let _ = (transform, local);
    }
}

/// Walk `page` and drive `painter`.
///
/// `overrides` carries uncommitted gesture state (§6.2, invariant 5). When empty,
/// the walk reduces to the committed document, bit-identical to `Resolved`'s world
/// transforms except for [`snapped_box_world`]'s pixel rounding.
pub fn build<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    page: NodeId,
    painter: &mut P,
) {
    build_of(doc, res, vp, overrides, &[page], painter);
}

/// [`build`] skipping what misses every rectangle of `cull`, world rectangles
/// inside the view: the walk for redrawing parts of a canvas. Everything else is
/// `vp`'s, so what is drawn inside `cull` is what [`build`] draws there.
pub fn build_within<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    page: NodeId,
    cull: &[Rect],
    painter: &mut P,
) {
    walk(doc, res, vp, overrides, &[page], cull, painter);
}

/// Walk **these subtrees** and drive `painter`, in the order given.
///
/// [`build`] is one call of this; the general form exports a *selection*.
///
/// The mirror of `mastik_export::svg::svg_of`: each origin is painted under its
/// **parent's** world transform so the node's local composes once (§15 D258).
/// Ancestor clipping and masks do not travel (a layer exported alone is not cut
/// by its frame; a masked layer comes out whole), and nothing behind is painted.
/// Order is the caller's, in document order; nothing is deduplicated
/// (`build::outermost` is the caller's filter).
pub fn build_of<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    origins: &[NodeId],
    painter: &mut P,
) {
    walk(doc, res, vp, overrides, origins, &[vp.view], painter);
}

/// [`build_of`] culled to `cull` rather than the view.
fn walk<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    overrides: &RenderOverrides,
    origins: &[NodeId],
    cull: &[Rect],
    painter: &mut P,
) {
    let base = device_base(vp);
    // A hairline's side is voted on by the boxes along its whole span, which run
    // past a patch, a pan's band and the view itself. So the boxes are gathered
    // from the view's two strips, endless along: a voter has an edge on the
    // hairline's row or column, which a drawn hairline has in the view, and a pan
    // along the line then never changes the vote.
    let (v, m) = (vp.view, 2.0 / stretch(base).max(f64::MIN_POSITIVE));
    let strips = [
        Rect::new(f64::NEG_INFINITY, v.y0 - m, f64::INFINITY, v.y1 + m),
        Rect::new(v.x0 - m, f64::NEG_INFINITY, v.x1 + m, f64::INFINITY),
    ];
    let edges = Edges::of(doc, res, overrides, origins, &strips, base);
    let walk = Walk::new(origins);
    if let Some(ink) = overrides.outline() {
        let mut outline = OutlinePainter {
            inner: painter,
            ink: Brush::Solid(ink),
            base,
            erasing: Vec::new(),
        };
        walk_origins(doc, res, overrides, cull, base, &edges, &mut outline, &walk);
    } else {
        walk_origins(doc, res, overrides, cull, base, &edges, painter, &walk);
    }
}

/// `p`'s tiles over `cover`, a box in the filled layer's own space, drawn with
/// that space as the world and unmasked: a pattern as one picture, for a writer
/// that has no pattern of its own.
pub fn build_pattern<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    vp: &Viewport,
    p: &mastik_core::pattern::PatternPaint,
    cover: Rect,
    painter: &mut P,
) {
    let base = device_base(vp);
    let ov = RenderOverrides::default();
    let origins = [p.source];
    let view = [vp.view];
    let edges = Edges::of(doc, res, &ov, &origins, &view, base);
    let walk = Walk::new(&[]);
    let tiles = Tiles {
        doc,
        res,
        ov: &ov,
        view: Some(&view),
        base,
        edges: &edges,
        walk: &walk,
    };
    tiles.draw(painter, Affine::IDENTITY, cover, p);
}

/// Paint each of `walk`'s origins under its parent's world transform, stopping
/// once a backdrop's repaint has reached its layer.
#[allow(clippy::too_many_arguments)]
fn walk_origins<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    overrides: &RenderOverrides,
    cull: &[Rect],
    base: Affine,
    edges: &Edges<'_>,
    painter: &mut P,
    walk: &Walk<'_>,
) {
    for id in walk.origins {
        if walk.stopped() {
            return;
        }
        let outer = doc
            .get(*id)
            .and_then(|n| n.parent())
            .and_then(|p| res.world_transform(p))
            .unwrap_or(Affine::IDENTITY);
        paint_node(
            doc, res, overrides, *id, outer, cull, base, edges, painter, walk,
        );
    }
}

/// What a walk carries beyond the view: the subtrees it started from and the
/// containers open above the node it is painting, which together say what a
/// background blur reads behind a layer ([`paint_backdrop`]).
struct Walk<'a> {
    origins: &'a [NodeId],
    /// Each container the walk is inside, outermost first.
    open: std::cell::RefCell<Vec<Open>>,
    /// How many shadow passes ([`shadow_passes`]) the walk is inside: a repaint
    /// draws those whole, since the shadow lies behind everything in the layer.
    in_shadow: std::cell::Cell<usize>,
    /// How many ink masks the walk is drawing the ink of: everything under one
    /// lands in its mask layer, where a backdrop would become mask and where
    /// nothing is skipped for its size.
    in_mask: std::cell::Cell<usize>,
    /// Set while the walk repaints a backdrop, which it stops short of.
    backdrop: Option<Backdrop>,
    /// Shared with every walk this one spawns: a backdrop's repaint and a
    /// container's measure.
    shared: std::rc::Rc<Shared>,
    /// The source a pattern's tile is drawing, shown whether or not it is
    /// hidden on its page ([`Tiles::draw`]).
    tiled: Option<NodeId>,
    /// The map a tile lays its source's world through, identity outside one:
    /// the level-of-detail and size skips measure a layer's committed box as
    /// the tile draws it, not where it sits on its page.
    tile: std::cell::Cell<Affine>,
}

/// What every walk of one build shares. Each depends only on the document and the
/// preview, never on where the walk is.
#[derive(Default)]
struct Shared {
    /// What the preview patches and its ancestors ([`Walk::grown`]).
    grown: std::cell::OnceCell<rustc_hash::FxHashSet<NodeId>>,
    /// The ancestors of what the preview patches, not the patched themselves
    /// ([`Walk::patched_below`]).
    below: std::cell::OnceCell<rustc_hash::FxHashSet<NodeId>>,
    /// Each container's [`drawn_children_ink`] by container, world transform and
    /// view, so a nested shadowed group is measured once a build rather than once
    /// for every measure and shadow pass enclosing it, which doubled per level.
    drawn: std::cell::RefCell<rustc_hash::FxHashMap<MeasureKey, Option<Rect>>>,
    /// The pattern sources whose tiles are being drawn, outermost first, so a
    /// pattern that reaches itself stops rather than recursing; each with the
    /// tiles it and the fills round it make together over their whole covers
    /// (see [`Tiles::draw`]).
    patterns: std::cell::RefCell<Vec<(NodeId, usize)>>,
}

/// A container, its world transform, the transform strokes are flattened
/// through and the view it is measured over, by bits.
type MeasureKey = (NodeId, [[u64; 6]; 2], Vec<[u64; 4]>);

/// A container the walk is inside: the world transform it was painted under,
/// and whether it draws its children into a layer of its own that composites
/// as a whole (a blend, effect or opacity layer), which is where a backdrop
/// stops.
#[derive(Clone, Copy)]
struct Open {
    id: NodeId,
    parent_world: Affine,
    isolates: bool,
}

/// A backdrop being repainted: everything drawn before `upto`, from `bare` (the
/// nearest container that isolates, drawn without the layers that isolate it)
/// or from the walk's origins when none does.
struct Backdrop {
    upto: NodeId,
    bare: Option<NodeId>,
    reached: std::cell::Cell<bool>,
}

impl<'a> Walk<'a> {
    fn new(origins: &'a [NodeId]) -> Self {
        Self {
            origins,
            open: Default::default(),
            in_shadow: Default::default(),
            in_mask: Default::default(),
            backdrop: None,
            shared: Default::default(),
            tiled: None,
            tile: std::cell::Cell::new(Affine::IDENTITY),
        }
    }

    /// A fresh walk from no origins sharing this one's [`Shared`], for a measure.
    fn measuring(&self) -> Walk<'static> {
        Walk {
            origins: &[],
            open: Default::default(),
            in_shadow: Default::default(),
            in_mask: Default::default(),
            backdrop: None,
            shared: self.shared.clone(),
            tiled: None,
            tile: std::cell::Cell::new(Affine::IDENTITY),
        }
    }

    /// Whether the preview patches `id` or something under it, whose cached ink
    /// may then be too small: a level-of-detail walk does not skip it as
    /// sub-pixel.
    fn grown(&self, doc: &Document, ov: &RenderOverrides, id: NodeId) -> bool {
        self.shared
            .grown
            .get_or_init(|| {
                let mut out = rustc_hash::FxHashSet::default();
                for patched in ov.patched() {
                    for p in doc.self_and_ancestors(patched) {
                        if !out.insert(p) {
                            break;
                        }
                    }
                }
                out
            })
            .contains(&id)
    }

    /// Whether the preview patches something inside `id`, so its committed
    /// bounds, carried by a placement, no longer cover what it draws.
    fn patched_below(&self, doc: &Document, ov: &RenderOverrides, id: NodeId) -> bool {
        self.shared
            .below
            .get_or_init(|| {
                let mut out = rustc_hash::FxHashSet::default();
                for patched in ov.patched() {
                    for p in doc.ancestors(patched) {
                        if !out.insert(p) {
                            break;
                        }
                    }
                }
                out
            })
            .contains(&id)
    }

    /// Whether a backdrop's repaint has reached its layer, after which nothing
    /// more is drawn.
    fn stopped(&self) -> bool {
        self.backdrop.as_ref().is_some_and(|b| b.reached.get())
    }

    /// Whether `id` is the container a backdrop is repainted from.
    fn bare(&self, id: NodeId) -> bool {
        self.backdrop.as_ref().is_some_and(|b| b.bare == Some(id))
    }
}

/// Outline mode: the walk as it is, every path it fills or strokes drawn instead
/// as a one-device-pixel hairline of that path in `ink`, and type in `ink`.
///
/// **Every layer is dropped** — opacity, clip, mask and effect alike — so what a
/// frame clips or a mask hides is shown, which is what the view is for: finding
/// what the artwork covers. Dropped, not pushed plain, so a deep document pays no
/// offscreen buffers; a push forwards nothing and so a pop forwards nothing.
struct OutlinePainter<'a, P: ScenePainter> {
    inner: &'a mut P,
    ink: Brush,
    /// World → device pixels, to size the hairline in device pixels.
    base: Affine,
    /// One entry per open layer, true for an eraser: what an eraser fills is no
    /// artwork, so it draws no hairline.
    erasing: Vec<bool>,
}

impl<P: ScenePainter> OutlinePainter<'_, P> {
    fn hairline(&mut self, transform: Affine, path: &BezPath) {
        // Stroked in world space, the path mapped there first: `transform` may
        // scale unevenly (a sub-pixel box snapped to a pixel, a skew), and a
        // width under it would come out thicker on one axis than the other.
        // `base` is the camera's even scale, so a width under it is one width.
        let scale = (base_linear_det(self.base)).abs().sqrt();
        if !scale.is_finite() || scale <= 0.0 || base_linear_det(transform) == 0.0 {
            return;
        }
        let path = transform * path.clone();
        let stroke = StrokePaint {
            brush: &self.ink,
            framing: None,
            width: 1.0 / scale,
            join: kurbo::Join::Round,
            cap: kurbo::Cap::Butt,
            end_cap: kurbo::Cap::Butt,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
        };
        self.inner.stroke_path(Affine::IDENTITY, &path, &stroke);
    }
}

/// The determinant of `a`'s linear part — its area scale.
fn base_linear_det(a: Affine) -> f64 {
    let [m11, m12, m21, m22, _, _] = a.as_coeffs();
    m11 * m22 - m12 * m21
}

impl<P: ScenePainter> ScenePainter for OutlinePainter<'_, P> {
    fn has_image(&self, id: &mastik_core::ImageId) -> bool {
        self.inner.has_image(id)
    }
    fn image_pending(&self, id: &mastik_core::ImageId) -> bool {
        self.inner.image_pending(id)
    }
    fn held_size(&self, id: &mastik_core::ImageId) -> Option<(u32, u32)> {
        self.inner.held_size(id)
    }
    fn fill_path(
        &mut self,
        transform: Affine,
        path: &BezPath,
        _brush: &Brush,
        _framing: Option<Framing>,
        _rule: ClipRule,
    ) {
        if !self.erasing.contains(&true) {
            self.hairline(transform, path);
        }
    }
    fn stroke_path(&mut self, transform: Affine, path: &BezPath, _stroke: &StrokePaint<'_>) {
        self.hairline(transform, path);
    }
    fn draw_text(&mut self, transform: Affine, run: &TextRun<'_>) {
        let run = TextRun {
            brush: &self.ink,
            framing: None,
            ..*run
        };
        self.inner.draw_text(transform, &run);
    }
    fn push_layer(&mut self, _: Affine, _: Option<&BezPath>, _: ClipRule, _: f32) {
        self.erasing.push(false);
    }
    fn push_mask_layer(&mut self) {
        self.erasing.push(false);
    }
    fn push_erase_layer(&mut self) {
        self.erasing.push(true);
    }
    fn push_ink_erase_layer(&mut self) {
        self.erasing.push(false);
    }
    fn push_add_layer(&mut self) {
        self.erasing.push(false);
    }
    fn push_effect_layer(&mut self, _: Affine, _: Rect, _: &[mastik_core::Keyed<Effect>]) {
        self.erasing.push(false);
    }
    fn pop_layer(&mut self) {
        self.erasing.pop();
    }
    fn paints_backdrops(&self) -> bool {
        false
    }
    fn draws_patterns(&self) -> bool {
        false
    }
}

/// The visual state of a node once overrides are taken into account.
struct Painted<'a> {
    kind: &'a NodeKind,
    /// Resolved (`Document::resolved_paint`): every brush literal, read with
    /// `BrushSource::drawn`.
    paint: std::borrow::Cow<'a, Paint>,
    text: Option<&'a TextLayout>,
    /// The outline to draw, in local space, when one is already built: a
    /// `Boolean`'s derived one, or `Resolved::shape_path` for a kind no preview
    /// changes. `None` builds it from [`Self::kind`].
    path: Option<&'a BezPath>,
    /// The box a `Boolean` whose arithmetic was abandoned draws its placeholder in
    /// (§15 D298); `None` otherwise, including a correctly empty boolean.
    placeholder: Option<Rect>,
    /// How the geometry decides its interior; read by the fills only.
    rule: ClipRule,
    /// Device pixels per local unit when the walk runs at level of detail
    /// ([`stretch`]), `None` when every glyph is drawn.
    detail: Option<f64>,
    /// The local-to-device transform when the node's centred strokes snap to
    /// device pixels ([`strokes_snap`]), with the box edges they keep their side
    /// of; `None` when they are laid as stored.
    stroke_device: Option<(Affine, &'a Edges<'a>)>,
    /// The walk's world-to-device transform, which the painter puts in front of
    /// every transform it is handed; strokes the walk flattens itself are
    /// flattened through it.
    base: Affine,
    /// `Filters` rows applied to the inks instead of the pixels
    /// ([`folded_filters`]), in order; `paint` is already through them, a text
    /// run's and a decoration's own colour are taken through them as drawn.
    filters: Vec<[f32; 20]>,
    /// Which of type's decorations this pass draws, if any: of a layer's paint
    /// drawn in parts ([`with_patterns`]'s runs), only the part holding its
    /// first visible fill, whose ink they take, so they draw once; with no
    /// visible fill, the pass outside every pattern's mask, in black.
    decorations: Option<RunInk>,
    /// Which of type's runs and decorations this pass draws ([`RunInk`]).
    runs: RunInk,
}

/// Which of a text layer's runs and decorations a pass draws. A run or
/// decoration with its own colour draws once in it, never in the layer's fills;
/// [`with_patterns`] draws the layer in parts, so those draw in a pass of their
/// own, outside every pattern's mask.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RunInk {
    /// Every run: the layer drawn whole.
    All,
    /// Only the runs and decorations without a colour of their own.
    Shared,
    /// Only those with a colour of their own, each in it.
    Own,
}

impl RunInk {
    /// Whether a run or decoration that has (`own`) or lacks a colour of its own
    /// draws in this pass.
    fn draws(self, own: bool) -> bool {
        match self {
            Self::All => true,
            Self::Shared => !own,
            Self::Own => own,
        }
    }
}

impl<'a> Painted<'a> {
    /// The same layer drawn with `paint`, a part of its own, in its place,
    /// drawing `runs` of its type.
    fn with_paint<'b>(&'b self, paint: &'b Paint, runs: RunInk) -> Painted<'b>
    where
        'a: 'b,
    {
        // Type's decorations take the layer's first visible fill, so only the
        // part holding it draws them; with no visible fill they are black (as
        // for outlined type), drawn by the pass of runs' own colours, which no
        // pattern masks.
        let first = self.paint.fills.iter().find(|f| f.visible).map(|f| f.id);
        let decorations = match (runs, first) {
            (RunInk::All, _) | (RunInk::Own, None) => Some(RunInk::All),
            (RunInk::Own, Some(_)) => Some(RunInk::Own),
            (RunInk::Shared, Some(id)) => paint
                .fills
                .iter()
                .any(|f| f.id == id)
                .then_some(RunInk::Shared),
            (RunInk::Shared, None) => None,
        };
        Painted {
            runs,
            decorations,
            kind: self.kind,
            paint: std::borrow::Cow::Borrowed(paint),
            text: self.text,
            path: self.path,
            placeholder: self.placeholder,
            rule: self.rule,
            detail: self.detail,
            stroke_device: self.stroke_device,
            base: self.base,
            filters: self.filters.clone(),
        }
    }
}

/// [`paint_shape`] with patterns drawn by [`with_patterns`]. A frame's strokes
/// are left to [`paint_frame_strokes`], which draws them over its children.
fn paint_shape_tiled<P: ScenePainter>(
    doc: &Document,
    painted: &Painted<'_>,
    world: Affine,
    painter: &mut P,
    tiles: Option<&Tiles<'_, '_>>,
) {
    let cover = ink_cover(painted).unwrap_or(Rect::ZERO);
    let fills = match painted.kind {
        NodeKind::Artboard { .. } => std::borrow::Cow::Owned(Paint {
            fills: painted.paint.fills.clone(),
            strokes: Vec::new(),
        }),
        _ => std::borrow::Cow::Borrowed(&*painted.paint),
    };
    with_patterns(painter, &fills, tiles, world, cover, |p, paint, runs| {
        paint_shape(doc, &painted.with_paint(paint, runs), world, p)
    });
}

/// A frame's strokes along `frame`, over its children, patterns drawn by
/// [`with_patterns`].
#[allow(clippy::too_many_arguments)]
fn paint_frame_strokes<P: ScenePainter>(
    doc: &Document,
    painter: &mut P,
    world: Affine,
    base: Affine,
    kind: &NodeKind,
    paint: &Paint,
    frame: &BezPath,
    tiles: Option<&Tiles<'_, '_>>,
) {
    let strokes = Paint {
        fills: Vec::new(),
        strokes: paint.strokes.clone(),
    };
    // The widest side's reach, as `ink_cover` measures it: a custom side wider
    // than the stroke's own width reaches past it.
    let reach = strokes
        .strokes
        .iter()
        .map(|s| {
            let w = geometry::effective_sides(kind, s).max_width(s.width);
            miter_reach(w * 2.0, s.miter_limit) + w * 3.0
        })
        .fold(0.0, f64::max);
    let cover = frame.bounding_box().inflate(reach, reach);
    with_patterns(painter, &strokes, tiles, world, cover, |p, paint, _| {
        paint_strokes(
            doc,
            p,
            world,
            base,
            kind,
            paint,
            frame,
            ClipRule::NonZero,
            || frame.bounding_box(),
            None,
        )
    });
}

/// The layers a drawn layer composites through, outermost first: its blend
/// layer, its effect layer (a shadow pass's shadow layer), an outer opacity layer
/// when a frame's stroke takes the opacity outside its clip, then the clip and
/// opacity its own ink and children draw in. [`paint_node_pass`] and
/// [`paint_ghost`] push and unwind through it, every early return included.
struct Layers<'e> {
    blend: Option<BlendMode>,
    /// The effect layer's box in the layer's own space; `Some` exactly when one
    /// is pushed.
    effect: Option<Rect>,
    effects: &'e [mastik_core::Keyed<Effect>],
    /// A shadow pass: the effect layer keeps only the shadows.
    shadows: bool,
    world: Affine,
    /// The opacity drawn outside the clip, so a frame whose stroke draws over its
    /// children still composites as one unit.
    outer_opacity: bool,
    opacity: f32,
    clip: Option<BezPath>,
    shape_world: Affine,
}

impl Layers<'_> {
    fn inner_opacity(&self) -> f32 {
        if self.outer_opacity {
            1.0
        } else {
            self.opacity
        }
    }

    /// Whether the clip layer is pushed.
    fn needs_clip(&self) -> bool {
        self.clip.is_some() || self.inner_opacity() < 1.0
    }

    /// Whether the children draw into a layer of the node's own that
    /// composites as a whole, which is where a backdrop stops.
    fn isolates(&self) -> bool {
        self.blend.is_some()
            || self.effect.is_some()
            || self.outer_opacity
            || self.inner_opacity() < 1.0
    }

    /// The blend, effect and outer opacity layers.
    fn push_outer<P: ScenePainter>(&self, painter: &mut P) {
        if let Some(mode) = self.blend {
            painter.push_blend_layer(mode);
        }
        if let Some(ink) = self.effect {
            match self.shadows {
                true => painter.push_shadow_layer(self.world, ink, self.effects),
                false => painter.push_effect_layer(self.world, ink, self.effects),
            }
        }
        if self.outer_opacity {
            painter.push_layer(self.world, None, ClipRule::NonZero, self.opacity);
        }
    }

    fn push_clip<P: ScenePainter>(&self, painter: &mut P) {
        painter.push_layer(
            self.shape_world,
            self.clip.as_ref(),
            ClipRule::NonZero,
            self.inner_opacity(),
        );
    }

    /// Unwinds [`Self::push_outer`].
    fn pop_outer<P: ScenePainter>(&self, painter: &mut P) {
        if self.outer_opacity {
            painter.pop_layer();
        }
        if self.effect.is_some() {
            painter.pop_layer();
        }
        if self.blend.is_some() {
            painter.pop_layer();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_node<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    ov: &RenderOverrides,
    id: NodeId,
    parent_world: Affine,
    view: &[Rect],
    base: Affine,
    edges: &Edges<'_>,
    painter: &mut P,
    walk: &Walk<'_>,
) {
    paint_node_pass(
        doc,
        res,
        ov,
        id,
        parent_world,
        view,
        base,
        edges,
        painter,
        walk,
        None,
    );
}

/// [`paint_node`], or one of its [`FxPass`]es when `pass` is given — drawn
/// inside the node's blend layer, which the first call pushed.
#[allow(clippy::too_many_arguments)]
fn paint_node_pass<P: ScenePainter>(
    doc: &Document,
    res: &Resolved,
    ov: &RenderOverrides,
    id: NodeId,
    parent_world: Affine,
    view: &[Rect],
    base: Affine,
    edges: &Edges<'_>,
    painter: &mut P,
    walk: &Walk<'_>,
    pass: Option<&FxPass>,
) {
    let Some(node) = doc.get(id) else { return };
    // A backdrop's repaint draws what comes before its layer, and then nothing;
    // inside a shadow pass the whole layer casts, so it does not stop there.
    if let Some(b) = &walk.backdrop
        && walk.in_shadow.get() == 0
    {
        if b.upto == id {
            b.reached.set(true);
        }
        if b.reached.get() {
            return;
        }
    }
    // The container a backdrop is repainted from draws without the layers that
    // isolate it: the backdrop is what lies inside them.
    let bare = walk.bare(id);
    let over = ov.get(id);

    // A slice is never drawn. A pattern's source tiles even while hidden.
    if matches!(node.kind(), NodeKind::Slice { .. })
        || (walk.tiled != Some(id)
            && !over
                .and_then(|o| o.visible)
                .unwrap_or_else(|| doc.shown_node(node)))
    {
        return;
    }

    // Cull what misses the viewport, skipping a subtree only when the node's bounds
    // cover it: a group's, a clipping frame's, and a boolean's (its children are
    // never walked). A new `NodeKind` needs a look at this predicate.
    //
    // Outline mode draws what a frame clips, and a clipping frame's ink is its box
    // alone, as is every ancestor's share of it: there only a leaf and a boolean
    // are culled.
    let outline = ov.outline().is_some();
    let bounds_cover_subtree = node.children().is_empty()
        || (node.clip() && !outline)
        || matches!(node.kind(), NodeKind::Boolean { .. })
        || (matches!(node.kind(), NodeKind::Group | NodeKind::Root) && !outline);
    // Never culled: a moving node (cached bounds describe where it *was*), one
    // holding a ghost (the bounds cannot know about it), or a container holding
    // something the preview patches, whose cached box is the committed one: a
    // layer dragged past the rest of its page leaves the page's box, and the page
    // would be skipped with it. `ink_bounds`, not `world_bounds` (§5.3a): a drop
    // shadow lands outside the layer's box. A level-of-detail walk also skips
    // what lands under half a device pixel. A node a play placement alone moved
    // (a frame put on the screen, a scrolled card) is culled by its committed
    // bounds carried there, unless something inside it is patched apart.
    if bounds_cover_subtree
        && ov.ghosts_of(id).next().is_none()
        && let Some(bounds) = res.ink_bounds(id)
        && let Some(bounds) = match ov.moved(id) {
            false => (!walk.grown(doc, ov, id)).then_some(bounds),
            true if walk.patched_below(doc, ov, id) => None,
            true => ov.placed_bounds(doc, res, id, bounds),
        }
        && (!view.iter().any(|v| intersects(bounds, *v))
            || (ov.level_of_detail() && sub_pixel(bounds, base * walk.tile.get())))
    {
        return;
    }
    // A layer too large to draw is skipped: one whose box overflowed has none to
    // cull on, and one past `MAX_DEVICE_EXTENT` costs the GPU a stalled, blank
    // frame. Asked of what the layer paints itself — a leaf's or boolean's ink
    // before its effects (a shadow is shifted inside a buffer cut to the view, so
    // its offset costs nothing), a frame's own box, which takes its children with
    // it — and never of a mask or anything inside one (a group mask's ink is all
    // its children's), whose skip would erase what it masks. The cache
    // describes the committed layer, so a previewed one is measured as drawn,
    // below.
    let masking = node.mask() || walk.in_mask.get() > 0;
    let previewed = ov.moved(id) || walk.grown(doc, ov, id);
    // The size skips judge the device the asking walk draws to: a measure's own
    // grid is far finer, and would drop a layer the walk draws.
    let device = painter.flatten_base(base);
    let own_box = match node.kind() {
        NodeKind::Artboard { .. } => Some(res.world_bounds(id)),
        NodeKind::Boolean { .. } => Some(res.inner_ink(id)),
        _ if node.children().is_empty() => Some(res.inner_ink(id)),
        _ => None,
    };
    if let Some(own_box) = own_box
        && !masking
        && !previewed
        && (res.ink_overflows(doc, id)
            || own_box.is_some_and(|b| too_large(b, device * walk.tile.get())))
    {
        return;
    }

    // A gesture's override first, then the used geometry (where container layout
    // placed the node).
    let local = over
        .and_then(|o| o.transform)
        .unwrap_or_else(|| res.used_local_of(node));
    let world = parent_world * local;
    let tiles = Tiles {
        doc,
        res,
        ov,
        view: Some(view),
        base,
        edges,
        walk,
    };
    // A bound opacity is drawn as its variable's percentage, never its literal's 0.
    let opacity = match bare {
        true => 1.0,
        false => over
            .and_then(|o| o.opacity)
            .unwrap_or_else(|| doc.drawn_opacity_of(node)),
    };

    // The box the paint is stored against: a gesture's kind is its stored one,
    // a laid-out one (play's) is not.
    let stored = over
        .filter(|o| !o.laid_out)
        .and_then(|o| o.kind.as_ref())
        .unwrap_or(node.kind());
    let kind = over
        .and_then(|o| o.kind.as_ref())
        .unwrap_or_else(|| res.used_kind_of(node));
    let mut painted = Painted {
        kind,
        // Gradients drawn on the box layout gives the layer, not the stored one.
        paint: mastik_core::paint_box::drawn_paint(
            doc.resolved_paint(
                id,
                over.and_then(|o| o.paint.as_ref()).unwrap_or(node.paint()),
            ),
            mastik_core::paint_box::paint_box(doc, node.size_vars(), stored),
            kind,
        ),
        // Committed only: a preview cannot change the rule (`absorb` refuses
        // `SetFillRule`), so there is no override to prefer here.
        rule: node.fill_rule().into(),
        text: over
            .and_then(|o| o.text.as_ref())
            .or_else(|| res.text_layout(id)),
        // The cached outline only for the kind it was built from: a gesture
        // reshaping the node draws from its own.
        path: ov
            .boolean_path(id)
            .or_else(|| res.boolean_path(id))
            .or_else(|| {
                over.and_then(|o| o.kind.as_ref())
                    .is_none()
                    .then(|| res.shape_path(id))
                    .flatten()
            }),
        // Committed only, and only when no preview owns the node: a gesture
        // re-evaluating this boolean always leaves an entry, and without the gate a
        // drag would draw the placeholder over the last committed operand positions.
        placeholder: match ov.boolean_path(id) {
            Some(_) => None,
            None => mastik_core::query::boolean_placeholder(doc, res, id),
        },
        detail: ov.level_of_detail().then(|| stretch(base * world)),
        stroke_device: strokes_snap(kind, ov, id).then(|| (base * world, edges)),
        base,
        filters: Vec::new(),
        decorations: Some(RunInk::All),
        runs: RunInk::All,
    };
    // A tile draws its source as an export does: a frame whose fill stays out of
    // exports tiles without it.
    if node.fill_hidden_in_export()
        && node.kind().clips_children()
        && !walk.shared.patterns.borrow().is_empty()
    {
        painted.paint.to_mut().fills.clear();
    }
    if previewed && !masking && drawn_too_large(&painted, node.children().is_empty(), world, device)
    {
        return;
    }

    // The snapped transform is this node's own ink, never its children's (passing
    // it down would compound the rounding). A layer a chrome ghost is glued to opts
    // out, with the ghost, since the larger offcut would round differently.
    let shape_world = match snappable_box(painted.kind).filter(|_| !ov.unsnapped(id)) {
        Some(size) => snapped_box_world(world, base, size),
        None => world,
    };

    let clip = match painted.kind {
        NodeKind::Artboard { .. } if node.clip() => geometry::local_path(painted.kind),
        _ => None,
    };
    // A frame's own stroke is painted after its contents and outside its clip, so
    // an inside stroke reads as a border and the clip does not cut a centred or
    // outside stroke. The opacity then moves to an outer group so the frame still
    // composites as one unit.
    let frame_stroke = matches!(painted.kind, NodeKind::Artboard { .. })
        && painted.paint.strokes.iter().any(|s| s.visible);
    // The effect layer is outermost but for the blend layer, in two load-bearing
    // positions: outside the clip, so a clipping frame's drop shadow is not cut
    // off, and outside the opacity, so a half-transparent layer casts a
    // half-transparent shadow.
    let stack = doc.resolved_effects(
        id,
        over.and_then(|o| o.effects.as_deref())
            .unwrap_or(node.effects()),
    );
    let stack = if ov.level_of_detail() {
        detail_effects(stack, base * world)
    } else {
        stack
    };
    // A ramp's ends onto the layer's box, measured only for a stack that ramps.
    let stack = match stack.iter().any(|e| e.kind.ramp().is_some()) {
        true => match ramp_box(
            (doc, res, ov),
            id,
            &painted,
            previewed || ov.landing_ghosts_of(id).next().is_some(),
        ) {
            Some(b) => mastik_core::effect::ramps_on_box(stack, b),
            None => stack,
        },
        false => stack,
    };
    // A live brush draws in place of the strokes, over the fills; outline mode
    // traces the path, not the ink.
    let (brushed, brush_ink) = match ov.outline() {
        Some(_) => (false, None),
        None => drawn_brush(doc, res, ov, id),
    };
    // Filters that recolour the inks exactly leave the stack, so a layer with
    // nothing else needs no buffer. A brush's ink is not among `painted`'s inks,
    // so a brushed layer keeps its filters in the buffer.
    let folded = folded_filters(&stack, &painted).filter(|_| brush_ink.is_none());
    let stack = match folded {
        Some(rows) => {
            painted.paint = std::borrow::Cow::Owned(recoloured(&painted.paint, &rows));
            painted.filters = rows;
            let rest = stack
                .iter()
                .filter(|e| !matches!(e.kind, mastik_core::EffectKind::Filters(_)));
            std::borrow::Cow::Owned(rest.cloned().collect())
        }
        None => stack,
    };
    let stack: &[mastik_core::Keyed<mastik_core::Effect>] = &stack;
    let effects = pass.map_or(stack, |p| &p.effects[..]);
    // `Some` exactly when a layer was pushed; a node with no cached bounds yet
    // draws unfiltered rather than not at all. Sized from the whole stack, so
    // every pass reads its silhouette from the same buffer box.
    let effect_layer = (!bare && crate::effects::any_ink(effects))
        .then(|| {
            // A group, or a frame that does not clip, the preview moves (itself
            // or an ancestor) or patches below is measured from its children as
            // drawn now: its cached ink
            // stays where the commit put it for the whole drag, and the layer
            // would cut it off there.
            // Measured over the view grown by the stack's escape, as the
            // children are culled below, so a child whose shadow reaches in
            // from outside still counts.
            let spills = matches!(painted.kind, NodeKind::Artboard { .. }) && !node.clip();
            let drawn = ((spills || matches!(painted.kind, NodeKind::Group | NodeKind::Root))
                && (ov.moved(id) || walk.grown(doc, ov, id)))
            .then(|| {
                let grown: Vec<Rect> = view
                    .iter()
                    .map(|v| mastik_core::effect::escaped_back_by(*v, stack, world))
                    .collect();
                let at = (world, painter.flatten_base(base));
                drawn_children_ink((doc, res, ov), node, id, at, &grown, walk)
            })
            .flatten();
            let brush = brush_ink.and_then(|(b, ink)| brush_ink_box(doc, ov, b, ink, world));
            effect_bounds(res, id, &painted, world, stack, (drawn, spills), brush)
        })
        .flatten();
    // The layer's effects carry a child's ink past the child's own box, so the
    // children are culled against the view grown back by the stack's escape.
    // Grown in every pass alike, the one whose effects ink nothing included, so a
    // nested container is measured over one view whichever pass meets it. A
    // shadow pass is this node again and grows the view itself.
    let own_view = view;
    let child_view: std::borrow::Cow<'_, [Rect]> = match !bare && crate::effects::any_ink(stack) {
        true => {
            let grown = view
                .iter()
                .map(|v| mastik_core::effect::escaped_back_by(*v, stack, world));
            std::borrow::Cow::Owned(grown.collect())
        }
        false => std::borrow::Cow::Borrowed(view),
    };
    let view: &[Rect] = &child_view;
    // The outline a background blur or a glass shows through, measured once for
    // the backdrop and the rims. A mask's ink is drawn into its mask layer, where
    // a backdrop or a rim would become mask, and so is all of a mask group's.
    let draws_backdrop = pass.is_none() && walk.backdrop.is_none();
    let draws_rims = pass.is_none_or(|p| !p.shadows)
        && painter.paints_backdrops()
        && mastik_core::effect::glasses(stack).any(|g| g.has_rim());
    let outline = (!bare
        && !node.mask()
        && walk.in_mask.get() == 0
        && opacity > 0.0
        && (draws_rims
            || (draws_backdrop && mastik_core::effect::backdrop_reach(stack).is_some())))
    .then(|| backdrop_shape(doc, res, ov, id, &painted))
    .flatten();
    // Behind everything the layer draws, its own shadows and blend included: what
    // a background blur shows is what was there before the layer.
    if draws_backdrop
        && let Some(reach) = mastik_core::effect::backdrop_reach(stack)
        && let Some(shape) = &outline
    {
        if !painter.paints_backdrops() {
            painter.backdrop_box(shape_world, shape.bounding_box());
        } else {
            let at = Outline {
                at: shape_world,
                path: shape,
                rule: painted.rule,
            };
            paint_backdrop(
                (doc, res, ov),
                id,
                at,
                (stack, reach),
                opacity,
                base,
                edges,
                painter,
                walk,
            );
        }
    }
    // The blend layer is outside even the effect layer: a layer's shadow blends
    // with it. A pass is drawn inside the one its first call pushed
    // ([`draw_passes`]).
    let blend = over.and_then(|o| o.blend).unwrap_or(node.blend());
    let blend_layer = match pass {
        None if !bare => blend_layer(doc, res, ov, id, painted.kind, blend),
        _ => None,
    };
    if pass.is_none()
        && effect_layer.is_some()
        && let Some(passes) = shadow_passes(stack)
    {
        draw_passes(painter, blend_layer, &passes, |painter, p| {
            walk.in_shadow
                .set(walk.in_shadow.get() + usize::from(p.shadows));
            paint_node_pass(
                doc,
                res,
                ov,
                id,
                parent_world,
                own_view,
                base,
                edges,
                painter,
                walk,
                Some(p),
            );
            walk.in_shadow
                .set(walk.in_shadow.get() - usize::from(p.shadows));
        });
        return;
    }
    let layers = Layers {
        blend: blend_layer,
        effect: effect_layer,
        effects,
        shadows: pass.is_some_and(|p| p.shadows),
        world,
        outer_opacity: frame_stroke && opacity < 1.0,
        opacity,
        clip,
        shape_world,
    };
    layers.push_outer(painter);
    // The clip layer closes and reopens around a child leaving the frame
    // (`RenderOverrides::escape_clip`), which must draw unclipped yet in its own
    // z-place. A mask run closes and reopens with it, inside it (mask first out,
    // last in) or the pops unwind in the wrong order. The blend, effect and outer
    // opacity layers close around it too, outermost last, so the leaving child
    // is neither cut at the effect box nor takes the frame's shadow or blend; the
    // frame then composites in pieces while it leaves.
    let mut open = false;
    let mut outer = true;
    let mut mask = MaskRun::default();
    let reopen = |painter: &mut P, open: &mut bool, mask: &mut MaskRun| {
        if layers.needs_clip() && !*open {
            layers.push_clip(painter);
            *open = true;
        }
        mask.reopen(painter, world);
    };
    // Ends the mask run, first compositing an ink mask's ink inside its layer.
    let end_run = |painter: &mut P, mask: &mut MaskRun| {
        if let Some((id, ink)) = mask.ink_to_composite() {
            let layers = push_ink_mask(painter, ink);
            walk.in_mask.set(walk.in_mask.get() + 1);
            match ov.ghost(id) {
                Some(g) => paint_ghost(
                    doc,
                    ov,
                    g,
                    false,
                    true,
                    world,
                    base,
                    edges,
                    painter,
                    None,
                    Some(&tiles),
                ),
                None => paint_node(doc, res, ov, id, world, view, base, edges, painter, walk),
            }
            walk.in_mask.set(walk.in_mask.get() - 1);
            for _ in 0..layers {
                painter.pop_layer();
            }
        }
        mask.close(painter);
    };
    let close = |painter: &mut P, open: &mut bool, mask: &mut MaskRun| {
        end_run(painter, mask);
        if *open {
            painter.pop_layer();
            *open = false;
        }
    };
    reopen(painter, &mut open, &mut mask);

    if brushed {
        let mut paint = painted.paint.clone().into_owned();
        paint.strokes.clear();
        painted.paint = std::borrow::Cow::Owned(paint);
    }
    paint_shape_tiled(doc, &painted, shape_world, painter, Some(&tiles));
    if let Some((brush, ink)) = brush_ink {
        paint_brush(doc, ov, brush, ink, world, base, edges, painter);
    }

    // A boolean's children are its inputs, not artwork: the walk stops here.
    if matches!(painted.kind, NodeKind::Boolean { .. }) {
        close(painter, &mut open, &mut mask);
        if draws_rims && let Some(shape) = &outline {
            let at = Outline {
                at: shape_world,
                path: shape,
                rule: painted.rule,
            };
            paint_rims(painter, stack, at, opacity);
        }
        debug_assert!(
            !layers.outer_opacity,
            "only a frame opens the outer opacity layer"
        );
        // Popped here, not in `close`, which the children loop also calls while the
        // node's effect layer must stay open; leaking it hides every later layer.
        layers.pop_outer(painter);
        return;
    }

    // A background blur under this node reads back to here if this node's
    // children are drawn into a layer of its own.
    walk.open.borrow_mut().push(Open {
        id,
        parent_world,
        isolates: layers.isolates(),
    });
    // A layer leaving the frame draws outside its layers, so a background blur
    // in it reads its backdrop from further out while the outer layers are shut.
    let outer_open = |on: bool| {
        if let Some(o) = walk.open.borrow_mut().last_mut() {
            o.isolates = on && layers.isolates();
        }
    };
    // Children and ghosts in one z-order, as the commit will stack them.
    for slot in ov.merged_children(doc, id) {
        let child = match slot {
            Slot::Child(child) => child,
            // A mask ghost, a warp's stand-in for a mask, masks as the node will.
            Slot::Ghost(ghost) if ghost.node.mask => {
                end_run(painter, &mut mask);
                let g = &ghost.node;
                mask.kind = run_kind(g.mask_mode, g.mask_inverted, g.id, g.visible, || {
                    ghost_mask_geometry(g)
                });
                continue;
            }
            Slot::Ghost(ghost) => {
                if ov.ghosts_escape_clip() {
                    close(painter, &mut open, &mut mask);
                    // A shadow pass casts the frame's shadows; a leaving layer
                    // casts none of them.
                    if layers.shadows {
                        continue;
                    }
                    if outer {
                        layers.pop_outer(painter);
                        outer = false;
                        outer_open(false);
                    }
                } else {
                    if !outer {
                        layers.push_outer(painter);
                        outer = true;
                        outer_open(true);
                    }
                    reopen(painter, &mut open, &mut mask);
                }
                let top = matches!(node.kind(), NodeKind::Root);
                let masking = walk.in_mask.get() > 0;
                paint_ghost(
                    doc,
                    ov,
                    &ghost.node,
                    top,
                    masking,
                    world,
                    base,
                    edges,
                    painter,
                    None,
                    Some(&tiles),
                );
                continue;
            }
        };
        // A mask is not artwork: it is not descended into and contributes the clip
        // every later sibling draws under.
        if let Some(node) = doc.get(child)
            && node.mask()
        {
            end_run(painter, &mut mask);
            mask.kind = run_kind(
                node.mask_mode(),
                node.mask_inverted(),
                child,
                visible(ov, doc, child),
                || mask_geometry(doc, res, ov, child),
            );
            continue;
        }
        if ov.escapes_clip(child) {
            close(painter, &mut open, &mut mask);
            if layers.shadows {
                continue;
            }
            if outer {
                layers.pop_outer(painter);
                outer = false;
                outer_open(false);
            }
        } else {
            if !outer {
                layers.push_outer(painter);
                outer = true;
                outer_open(true);
            }
            reopen(painter, &mut open, &mut mask);
        }
        paint_node(doc, res, ov, child, world, view, base, edges, painter, walk);
        if walk.stopped() {
            break;
        }
    }
    walk.open.borrow_mut().pop();

    // A repaint that stopped short of a backdrop's layer leaves out what comes
    // after it: an ink mask composited at the end of its run, and the stroke.
    let stopped = walk.stopped();
    if stopped {
        mask.close(painter);
        if open {
            painter.pop_layer();
        }
    } else {
        close(painter, &mut open, &mut mask);
    }
    // The frame's stroke and rims draw inside its outer layers, which the last
    // child may have left closed.
    if !outer {
        layers.push_outer(painter);
    }
    if !stopped
        && frame_stroke
        && let Some(frame) = geometry::local_path(painted.kind)
    {
        // `shape_world`, not `world`: the border must run along the box the
        // background filled, or snapping opens a half-pixel gap.
        paint_frame_strokes(
            doc,
            painter,
            shape_world,
            base,
            painted.kind,
            &painted.paint,
            &frame,
            Some(&tiles),
        );
    }
    // Over the fill, the children and a frame's border: the glass's lit edge.
    if !stopped
        && draws_rims
        && let Some(shape) = &outline
    {
        let at = Outline {
            at: shape_world,
            path: shape,
            rule: painted.rule,
        };
        paint_rims(painter, stack, at, layers.inner_opacity());
    }
    layers.pop_outer(painter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::PathEl;

    thread_local! {
        /// The measures `drawn_children_ink` has taken on this thread.
        pub(super) static MEASURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The elements of every tight-stroke union `lay_stroke` has built on this
        /// thread.
        pub(super) static UNION_ELEMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A tight thick stroke inside a dragged group costs about as much to measure
    /// as to draw: the measure flattens its union at the screen's tolerance, not
    /// at its own grid's.
    /// flip: `lay_stroke` flattening through the walk's `base` alone → fails at
    /// the ratio (about 95×).
    #[test]
    fn a_measure_flattens_a_tight_stroke_as_the_screen_does() {
        use mastik_core::{IdSource, Operation, Stroke, Transaction, item::keyed_by_position};
        let elements = |shadowed: bool| {
            let mut ids = IdSource::new(0x7157);
            let root = ids.mint();
            let mut doc = Document::new(root);
            let (group, path) = (ids.mint(), ids.mint());
            // 200 loops of radius 10 along one open path, stroked 30 wide.
            let mut loops = BezPath::new();
            loops.move_to((10.0, 50.0));
            for i in 0..200 {
                let c = kurbo::Point::new(10.0 + 5.0 * i as f64, 40.0);
                loops.line_to(c + kurbo::Vec2::new(0.0, 10.0));
                kurbo::Circle::new(c, 10.0)
                    .path_elements(0.1)
                    .filter(|el| !matches!(el, PathEl::MoveTo(_) | PathEl::ClosePath))
                    .for_each(|el| loops.push(el));
            }
            let mut ops = vec![
                Operation::CreateNode {
                    id: group,
                    parent: root,
                    index: 0,
                    kind: NodeKind::Group,
                    transform: None,
                    name: None,
                },
                Operation::CreateNode {
                    id: path,
                    parent: group,
                    index: 0,
                    kind: NodeKind::Path {
                        path: loops,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: Default::default(),
                    },
                    transform: None,
                    name: None,
                },
                Operation::SetStrokes {
                    id: path,
                    strokes: keyed_by_position([Stroke {
                        brush: Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                        width: 30.0,
                        join: kurbo::Join::Round,
                        cap: kurbo::Cap::Round,
                        ..Default::default()
                    }]),
                },
            ];
            if shadowed {
                ops.push(Operation::SetEffects {
                    id: group,
                    effects: keyed_by_position([Effect::new(mastik_core::EffectKind::DropShadow(
                        mastik_core::Shadow {
                            offset: kurbo::Vec2::new(0.0, 4.0),
                            blur: 6.0,
                            spread: 0.0,
                            color: mastik_core::peniko::Color::BLACK,
                            blend: BlendMode::Normal,
                        },
                    ))]),
                });
            }
            doc.apply(&Transaction(ops)).unwrap();
            let res = Resolved::rebuild(&doc);
            let drag = Transaction(vec![Operation::SetTransform {
                id: group,
                transform: Affine::translate((5.0, 3.0)),
            }]);
            let ov =
                crate::RenderOverrides::from_transaction(&doc, &res, &drag).expect("representable");
            let vp = crate::Viewport {
                view: Rect::new(0.0, 0.0, 1200.0, 600.0),
                pixel_size: (1200, 600),
            };
            MEASURES.with(|m| m.set(0));
            UNION_ELEMENTS.with(|m| m.set(0));
            let mut bounds = BoundsPainter {
                base: Affine::IDENTITY,
                flatten: Affine::IDENTITY,
                ink: None,
            };
            build(&doc, &res, &vp, &ov, doc.first_page(), &mut bounds);
            assert_eq!(MEASURES.with(std::cell::Cell::get), usize::from(shadowed));
            UNION_ELEMENTS.with(std::cell::Cell::get)
        };
        let (plain, shadowed) = (elements(false), elements(true));
        assert!(plain > 0, "the fixture's stroke is a union");
        assert!(
            shadowed <= plain * 5 / 2,
            "measured {shadowed} elements, drawn {plain}"
        );
    }

    /// Groups nested `depth` deep on a page, each casting a drop shadow blended
    /// by `blend`, with ten filled rects in the innermost; and the outermost.
    fn shadowed_nest(depth: usize, blend: BlendMode) -> (Document, NodeId) {
        use mastik_core::{IdSource, Operation, Transaction, item::keyed_by_position};
        let mut ids = IdSource::new(0x5EED);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let shadow = Effect::new(mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
            offset: kurbo::Vec2::new(0.0, 4.0),
            blur: 6.0,
            spread: 0.0,
            color: mastik_core::peniko::Color::BLACK,
            blend,
        }));
        let (mut ops, mut parent, mut outer) = (Vec::new(), root, None);
        for _ in 0..depth {
            let group = ids.mint();
            outer.get_or_insert(group);
            ops.push(Operation::CreateNode {
                id: group,
                parent,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            });
            ops.push(Operation::SetEffects {
                id: group,
                effects: keyed_by_position([shadow.clone()]),
            });
            parent = group;
        }
        for i in 0..10 {
            let rect = ids.mint();
            ops.push(Operation::CreateNode {
                id: rect,
                parent,
                index: i,
                kind: NodeKind::Rect {
                    size: kurbo::Size::new(20.0, 20.0),
                    corner_radii: kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((30.0 * i as f64, 40.0))),
                name: None,
            });
            ops.push(Operation::SetFills {
                id: rect,
                fills: keyed_by_position([mastik_core::Fill {
                    brush: Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                    visible: true,
                }]),
            });
        }
        doc.apply(&Transaction(ops)).unwrap();
        (doc, outer.expect("a nest at least one deep"))
    }

    /// Dragging the outermost of nested shadowed groups measures each group once
    /// a build, however deep and whether or not its shadow blends, rather than
    /// once for every measure and shadow pass enclosing it.
    /// flip: `drawn_children_ink` ignoring `Shared::drawn` → fails at Normal depth
    /// 4 (15); the shadowless pass culling its children against the bare view →
    /// fails at Multiply depth 4 (10).
    #[test]
    fn a_drag_through_nested_shadowed_groups_measures_each_once() {
        use mastik_core::{Operation, Transaction};
        for blend in [BlendMode::Normal, BlendMode::Multiply] {
            for depth in [1, 4, 8, 12] {
                let (doc, outer) = shadowed_nest(depth, blend);
                let res = Resolved::rebuild(&doc);
                let drag = Transaction(vec![Operation::SetTransform {
                    id: outer,
                    transform: Affine::translate((5.0, 3.0)),
                }]);
                let ov = crate::RenderOverrides::from_transaction(&doc, &res, &drag)
                    .expect("representable");
                assert!(ov.moved(outer), "the fixture drags the nest");
                let vp = crate::Viewport {
                    view: Rect::new(-50.0, -50.0, 450.0, 450.0),
                    pixel_size: (500, 500),
                };
                MEASURES.with(|m| m.set(0));
                let mut bounds = BoundsPainter {
                    base: Affine::IDENTITY,
                    flatten: Affine::IDENTITY,
                    ink: None,
                };
                build(&doc, &res, &vp, &ov, doc.first_page(), &mut bounds);
                assert!(bounds.ink.is_some(), "the nest drew");
                assert_eq!(
                    MEASURES.with(std::cell::Cell::get),
                    depth,
                    "{blend:?} at depth {depth}"
                );
            }
        }
    }
}
