//! Semantic SVG export (§7.1).
//!
//! A pure function of `Document` + `Resolved`. Groups and artboards become nested
//! `<g>` elements carrying their local transform and opacity (so group opacity
//! composites as a unit), with shapes in local coordinates. Artboards clip with a
//! `clipPath` unless the layer's `clip` flag is off.
//!
//! Doubles as a model-completeness gate: anything the model can express and this
//! cannot write is a gap worth failing on.
//!
//! Text is one `<text>` per line with one `<tspan>` per run, so a viewer re-shapes
//! with its own fonts; line breaks and baselines are ours, from
//! `text::export_lines`. Asked for outlines ([`svg_with`]), text is instead the
//! glyph outlines the canvas draws, which no viewer can re-shape.
//!
//! [`mod@pdf`] is this SVG converted; `motion` plans what an animated SVG plays.

mod defs;
mod filter;
mod motion;
pub mod pdf;
mod spell;
mod text;

use mastik_core::geometry::Dots;
use mastik_core::kurbo::{Affine, BezPath, Insets, Rect, Shape, Vec2};
use mastik_core::peniko::{Color, Extend, GradientKind};
use mastik_core::{
    BlendMode, Decoration, Document, Effect, EffectKind, ExportSpec, ExportText, Fill, Framing,
    LineStyle, Markers, MaskMode, Node, NodeId, NodeKind, Paint, Resolved, Shadow, Stroke,
    StrokeAlign, SvgColour, SvgMotion, SvgStrokes, SvgView, geometry,
};
use mastik_core::{Brush, Keyed};
use std::fmt::Write;

pub use defs::STILLED;
use defs::*;
use filter::*;
use spell::*;
pub(crate) use spell::{escape_xml, fmt, fmt_matrix, fmt_places, fmt_unit, path_d};
pub(crate) use text::face_alias;
use text::*;

/// An export and what it could not say exactly — the writer's side of
/// `svg_in::Import`'s `skipped`/`approximated`.
///
/// [`Self::approximated`] is where the picture differs from the canvas;
/// [`Self::round_trip`] is where the picture is right but reading the file back
/// gives a different document (a flipped rail, an image `<pattern>`). Filing those
/// as approximated would tell a user their drawing is wrong.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Export {
    /// The markup.
    pub svg: String,
    /// Features a viewer draws slightly differently. Deduplicated, in order met.
    pub approximated: Vec<String>,
    /// Features drawn exactly whose document does not survive our own reader.
    pub round_trip: Vec<String>,
    /// How many different solid colours, opacity aside, `currentColor` stood in
    /// for — more than one is a choice the export panel names. Zero when the file
    /// keeps its colours.
    pub merged: usize,
    /// In an animated file, each keyed property it holds at its design, as
    /// `Layer: property`: size, radius, shadows, blurs and paths, which an SVG
    /// cannot play, and what the file's other settings draw otherwise.
    pub held: Vec<String>,
}

/// The sink [`emit_node`] pushes into. Not built in `collect_defs`, which has no
/// visibility guard and would report features on layers the file lacks.
#[derive(Default)]
struct Report {
    approximated: Vec<String>,
    round_trip: Vec<String>,
}

impl Report {
    /// The picture differs. Deduplicated by wording, like the reader's.
    fn approximate(&mut self, what: &str) {
        if !self.approximated.iter().any(|s| s == what) {
            self.approximated.push(what.to_string());
        }
    }

    /// The picture is right; the document will not come back.
    fn round_trip(&mut self, what: &str) {
        if !self.round_trip.iter().any(|s| s == what) {
            self.round_trip.push(what.to_string());
        }
    }
}

/// Render a whole page, or a single artboard subtree, to an SVG string.
pub fn svg(doc: &Document, res: &Resolved, page: NodeId, artboard: Option<NodeId>) -> String {
    svg_of(doc, res, &[artboard.unwrap_or(page)])
}

/// Render **these subtrees** to one SVG, in the order given.
///
/// The viewBox covers the union of the world bounds, and each subtree is emitted
/// under its own parent's transform. Order is the caller's and kept (SVG has no
/// z-index; invariant 9). Nothing is deduplicated (`build::outermost` filters).
pub fn svg_of(doc: &Document, res: &Resolved, origins: &[NodeId]) -> String {
    svg_of_reported(doc, res, origins).svg
}

/// [`svg_of`], and what it could not say exactly — see [`Export`]. [`svg_of`] is
/// the markup-only shim; the export panel and *Copy as SVG* ask for the report.
pub fn svg_of_reported(doc: &Document, res: &Resolved, origins: &[NodeId]) -> Export {
    svg_with(doc, res, origins, ExportText::Live)
}

/// [`svg_of_reported`] with text written as `text` asks: `<text>` elements, or the
/// glyph outlines the canvas draws.
pub fn svg_with(doc: &Document, res: &Resolved, origins: &[NodeId], text: ExportText) -> Export {
    svg_linking(doc, res, origins, Default::default(), text, None, false)
}

/// [`svg_with`], playing the timelines its layers are keyed on when `motion`
/// is [`SvgMotion::Animated`]: the CLI's `--animated`.
pub fn svg_moving(
    doc: &Document,
    res: &Resolved,
    origins: &[NodeId],
    text: ExportText,
    motion: SvgMotion,
) -> Export {
    let style = Style {
        animated: motion == SvgMotion::Animated,
        ..Style::default()
    };
    svg_framed(
        doc,
        res,
        origins,
        Default::default(),
        text,
        None,
        false,
        false,
        style,
        Vec::new(),
    )
}

/// [`svg_with`] with `view`, a world-space box, as the `viewBox`, so whatever of
/// the origins lies outside it is cut off: what a slice exports.
pub fn svg_region(
    doc: &Document,
    res: &Resolved,
    origins: &[NodeId],
    view: Rect,
    text: ExportText,
) -> Export {
    svg_linking(
        doc,
        res,
        origins,
        Default::default(),
        text,
        Some(view),
        false,
    )
}

/// The pictures [`svg_linking`] writes as links, by [`link_key`], to their paths.
pub(crate) type Links = std::collections::HashMap<(mastik_core::ImageId, i64), String>;

/// What [`Links`] knows a fill's picture by: its id, and for a video the
/// poster's millisecond, since each of a video's posters is a file of its own.
pub(crate) fn link_key(
    r: &mastik_core::ImageRef,
    entry: &mastik_core::ImageEntry,
) -> (mastik_core::ImageId, i64) {
    let ms = match entry.format.is_video() {
        true => (r.poster * 1000.0).round() as i64,
        false => 0,
    };
    (r.id.clone(), ms)
}

/// [`svg_with`], each picture in `linked` written as a link to its path there
/// rather than embedded: code export's pages share one file per picture. `view`
/// frames the file on a box of its own rather than on the origins' extent.
///
/// `faces` cuts each text run where the face drawing it changes and names the
/// face, for the PDF converter: given the document's family, it draws a whole run
/// in a fallback face that covers it all, Latin included, where the canvas drew
/// only the characters the family lacks. A file someone reads keeps the
/// document's family, which a viewer falls back from by itself, and reads back
/// without a family change per cut.
pub(crate) fn svg_linking(
    doc: &Document,
    res: &Resolved,
    origins: &[NodeId],
    linked: Links,
    text: ExportText,
    view: Option<Rect>,
    faces: bool,
) -> Export {
    let style = Style::default();
    svg_framed(
        doc,
        res,
        origins,
        linked,
        text,
        view,
        faces,
        false,
        style,
        Vec::new(),
    )
}

/// [`svg_linking`] with the view's corner moved to the origin, so the markup
/// says nothing of where the origins sit in the world: code export's pictures,
/// where the same icon in two variants must write the same file. Each stroke in
/// `trims` (layer, index among its strokes) is written along its whole outline
/// with its trim in a dash pattern reading `--m-trim-start` and `--m-trim-end`,
/// which a timeline animates.
pub(crate) fn svg_at_zero(
    doc: &Document,
    res: &Resolved,
    origins: &[NodeId],
    linked: Links,
    text: ExportText,
    trims: Vec<(NodeId, usize)>,
) -> Export {
    let style = Style {
        credits: false,
        ..Style::default()
    };
    svg_framed(
        doc, res, origins, linked, text, None, false, true, style, trims,
    )
}

/// The file an export spec asks for of `node`: its own subtree, or a slice's box
/// of its page, framed as [`ExportSpec::view`] says — grown about its centre to a
/// square under [`ExportSpec::pad_square`] — with the box's corner at `0 0`,
/// numbers to [`ExportSpec::precision`] places, and solid paint and strokes as
/// [`ExportSpec::colour`] and [`ExportSpec::strokes`] say.
pub fn svg_spec(doc: &Document, res: &Resolved, node: NodeId, spec: &ExportSpec) -> Export {
    let (origins, view) = match crate::plan::slice_region(doc, res, node) {
        Some((view, origins)) => (origins, Some(view)),
        None => (vec![node], frame_view(doc, res, node, spec.view)),
    };
    let view = match spec.pad_square {
        true => view.or_else(|| crate::extent(res, &origins)).map(|v| {
            let side = v.width().max(v.height());
            Rect::from_center_size(v.center(), (side, side))
        }),
        false => view,
    };
    let style = Style {
        current_color: spec.colour == SvgColour::CurrentColor,
        outline_strokes: spec.strokes == SvgStrokes::Outline,
        precision: spec.precision,
        credits: true,
        animated: spec.motion == SvgMotion::Animated,
    };
    let linked = Default::default();
    svg_framed(
        doc,
        res,
        &origins,
        linked,
        spec.text,
        view,
        false,
        true,
        style,
        Vec::new(),
    )
}

/// The box [`SvgView::Frame`] frames `node` on: a frame's own world box. `None`
/// for any other layer and under [`SvgView::Artwork`], which take the ink.
pub fn frame_view(doc: &Document, res: &Resolved, node: NodeId, view: SvgView) -> Option<Rect> {
    let framed = matches!(doc.get(node)?.kind(), NodeKind::Artboard { .. });
    match (view, framed) {
        (SvgView::Frame, true) => res.world_bounds(node),
        _ => None,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the two public doors' options, passed through"
)]
fn svg_framed(
    doc: &Document,
    res: &Resolved,
    origins: &[NodeId],
    linked: Links,
    text: ExportText,
    view: Option<Rect>,
    faces: bool,
    at_zero: bool,
    style: Style,
    trims: Vec<(NodeId, usize)>,
) -> Export {
    // A live brush is written as its bake, in the layer's place.
    let baked = mastik_core::live_brush::baked_view(doc, res, origins);
    let (doc, res, origins) = match &baked {
        Some((d, r, o)) => (d, r, &o[..]),
        None => (doc, res, origins),
    };
    let _places = PrecisionScope::set(style.precision);
    // `crate::extent`, shared with the PNG writer so the two frame the same box.
    let view = view
        .or_else(|| crate::extent(res, origins))
        .unwrap_or_else(|| Rect::new(0.0, 0.0, 100.0, 100.0));
    // Every region and transform is written relative to an origin's `outer`, so
    // shifting it moves the whole drawing with the view.
    let shift = match at_zero {
        true => Affine::translate(-view.origin().to_vec2()),
        false => Affine::IDENTITY,
    };
    let view = match at_zero {
        true => Rect::from_origin_size((0.0, 0.0), view.size()),
        false => view,
    };
    let origin_outer =
        |doc: &Document, res: &Resolved, id: NodeId| shift * origin_outer(doc, res, id);

    let motion = match style.animated {
        true => {
            let strokes = match style.outline_strokes {
                true => SvgStrokes::Outline,
                false => SvgStrokes::Keep,
            };
            crate::svg::motion::plan(doc, res, origins, style.current_color, strokes)
        }
        false => Default::default(),
    };
    let mut trims = trims;
    for t in &motion.trims {
        if !trims.contains(t) {
            trims.push(*t);
        }
    }
    // Defs first so the header can carry them; ids follow document order.
    let mut defs = Defs {
        linked,
        text,
        faces,
        style,
        trims,
        motion,
        ..Default::default()
    };
    for id in origins {
        collect_defs(doc, res, *id, origin_outer(doc, res, *id), &mut defs);
    }
    let mut report = Report::default();
    if defs.stilled {
        report.approximate(STILLED);
    }
    fill_patterns(doc, res, &mut defs, &mut report);

    let mut out = String::new();
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}">"#,
        x = fmt(view.min_x()),
        y = fmt(view.min_y()),
        w = fmt(view.width()),
        h = fmt(view.height()),
    );
    out.push('\n');
    if style.credits {
        credits_metadata(&mut out, doc, origins);
    }
    // CDATA, since `@property`'s `syntax: '<length>'` is markup to XML.
    if defs.motion.moves() {
        let _ = write!(out, "  <style><![CDATA[\n{}]]></style>\n", defs.motion.css);
    }
    defs.emit(&mut out);

    for id in origins {
        emit_node(
            &mut out,
            doc,
            res,
            *id,
            origin_outer(doc, res, *id),
            &defs,
            1,
            &mut report,
        );
    }

    out.push_str("</svg>\n");
    Export {
        svg: out,
        approximated: report.approximated,
        round_trip: report.round_trip,
        merged: defs.merged.borrow().len(),
        held: std::mem::take(&mut defs.motion.left_out),
    }
}

/// Whether a timeline moves anything under `node` in the file a spec of it
/// writes: an animated SVG's choice has nothing to play otherwise.
pub fn animates(doc: &Document, res: &Resolved, node: NodeId) -> bool {
    let origins = match crate::plan::slice_region(doc, res, node) {
        Some((_, origins)) => origins,
        None => vec![node],
    };
    crate::svg::motion::plan(doc, res, &origins, false, SvgStrokes::Keep).moves()
}

/// The `outer` an origin is emitted under — its parent's world transform (identity
/// for the root), since `placed` composes it with the node's used local. Shared by
/// the defs and emit passes so a filter region and its element share a space.
fn origin_outer(doc: &Document, res: &Resolved, id: NodeId) -> Affine {
    doc.get(id)
        .and_then(|n| n.parent())
        .and_then(|p| res.world_transform(p))
        .unwrap_or(Affine::IDENTITY)
}

/// Where a node is drawn under an `outer`, read alike by `collect_defs` for its
/// filter's region and by `emit_node` for its element, so the two share a space.
struct NodePlace {
    /// `outer` composed with the node's used local transform.
    transform: Affine,
    /// Whether its effect filter is written in its own space, where a noise's or
    /// texture's grain lives: only when `transform` can be undone inside it.
    own_space: bool,
}

/// `node` placed under `outer`, its effects as drawn.
fn placed(doc: &Document, res: &Resolved, node: &Node, outer: Affine) -> NodePlace {
    let transform = outer * res.used_local_of(node);
    let effects = doc.resolved_effects(node.id(), node.effects());
    NodePlace {
        transform,
        own_space: grained(&effects) && mastik_core::build::affine_is_invertible(transform),
    }
}

/// Gradient definitions, keyed by the node they came from so element emission
/// can look them up again without re-deriving names.
#[derive(Default)]
struct Defs {
    /// Insertion-ordered, which [`Defs::emit`] needs for byte-stability.
    entries: Vec<(DefKey, String)>,
    /// The same ids as a set, so `add` and `has` are O(1) rather than Θ(D²) overall;
    /// std's `HashSet`, as the win is not worth a hasher dependency.
    seen: std::collections::HashSet<DefKey>,
    /// Pictures written as a link to this path, not embedded ([`svg_linking`]).
    linked: Links,
    /// Each GIF's frames, read once per pass; `None` for one that does not move.
    moving: std::collections::HashMap<
        mastik_core::ImageId,
        Option<std::sync::Arc<mastik_render::images::Motion>>,
    >,
    /// A moving picture was written as its poster.
    stilled: bool,
    /// Not a def: the pass's text mode, kept here because every emitter is
    /// handed the defs.
    text: ExportText,
    /// Not a def: name each run's face as its own file names it
    /// (`ExportRun::face`) rather than the document's family — for the PDF
    /// converter, which looks faces up by those names (see [`svg_linking`]).
    faces: bool,
    /// Not a def: what an export spec asks of the pass ([`svg_spec`]).
    style: Style,
    /// Not a def: the strokes whose trim is a dash pattern ([`svg_at_zero`]).
    trims: Vec<(NodeId, usize)>,
    /// Not a def: what an animated file plays, empty in a still one.
    motion: crate::svg::motion::Plan,
    /// The solid colours `currentColor` stood in for, which [`Export::merged`]
    /// counts. A cell because every emitter holds the defs shared.
    merged: std::cell::RefCell<std::collections::BTreeSet<[u8; 3]>>,
    /// Each pattern def by its entry, whose body is written once every def is
    /// known ([`fill_patterns`]): it holds the source's own drawing. Beside it,
    /// the sources being collected when it was reserved, which its body is
    /// collected under again, so a pattern reaching back stops there too.
    tiled: Vec<(usize, mastik_core::pattern::PatternPaint, Vec<NodeId>)>,
    /// The sources whose defs are being collected, so a pattern reaching
    /// itself stops.
    tiling: Vec<NodeId>,
    /// Not a def: the source a pattern's body is drawing, written whether or
    /// not it is hidden on its page.
    shown_anyway: std::cell::Cell<Option<NodeId>>,
    /// Not a def: the suffix every effect filter's id takes while one tile of a
    /// pattern's body is collected and drawn. A filter's region is in the space
    /// its element is drawn in, and each tile is drawn somewhere else.
    fx_scope: std::cell::RefCell<String>,
}

/// What an export spec asks of the writer beyond the plain file: solid paint as
/// `currentColor`, strokes as their filled ink, and the decimal places.
#[derive(Clone, Copy)]
struct Style {
    current_color: bool,
    outline_strokes: bool,
    precision: u8,
    /// Write the layers' credits at the top ([`credits_metadata`]). Off for code
    /// export's inline pictures, whose page carries them as a comment: a
    /// `<credits>` element is not one JSX knows, and the markup is hashed to pair
    /// variants.
    credits: bool,
    /// Play the timelines the layers are keyed on ([`SvgMotion::Animated`]).
    animated: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            current_color: false,
            outline_strokes: false,
            precision: mastik_core::export::MAX_PRECISION,
            credits: true,
            animated: false,
        }
    }
}

/// The paint list's visible entries with their index, which names the gradient
/// slot and alignment clip so a hidden paint does not renumber the rest. Of a paint
/// already resolved (`Document::resolved_paint`); read brushes with `drawn`.
fn visible_fills(paint: &Paint) -> impl Iterator<Item = (usize, &Fill)> {
    paint
        .fills
        .iter()
        .enumerate()
        .filter(|(_, f)| f.visible)
        .map(|(i, f)| (i, &f.value))
}

fn visible_strokes(paint: &Paint) -> impl Iterator<Item = (usize, &Stroke)> {
    paint
        .strokes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.visible)
        .map(|(i, s)| (i, &s.value))
}

/// Whether `brush` is a picture this writer cannot draw: only a dangling id counts
/// (a link is an `href`; undecodable bytes are the viewer's problem).
fn missing_picture(doc: &Document, brush: &Brush) -> bool {
    match brush {
        Brush::Image(img) => doc.image(&img.image.id).is_none(),
        _ => false,
    }
}

/// The missing-image placeholder as markup, from core's `missing_placeholder` so it
/// cannot drift from `scene::paint_missing`; clipped to the shape's outline.
#[allow(clippy::too_many_arguments)]
fn emit_missing(
    out: &mut String,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    derived: Option<&BezPath>,
    slot: &str,
    pad: &str,
    defs: &Defs,
) {
    let Some(frame) = paint_frame(node, res, id) else {
        return;
    };
    let Some(m) = mastik_core::image::missing_placeholder(frame) else {
        return;
    };
    let ground = format!(r##" fill="{}""##, hex(m.ground));
    write_element(
        out,
        node,
        res.used_kind_of(node),
        derived,
        pad,
        "",
        &ground,
        "",
        "",
        defs,
    );
    let cid = format!("mi-{}-{slot}", id.to_wire().replace(':', "_"));
    // The shape as a clip, so the rim reads as an inner border and the cross stops
    // at the edge; `outline` rather than the box.
    let Some(shape) = outline(node, res, id) else {
        return;
    };
    emit_missing_ink(out, &m, &shape, &cid, pad);
}

/// The rim and cross of a placeholder, cut to `shape`; shared by a missing picture
/// and an abandoned boolean.
fn emit_missing_ink(
    out: &mut String,
    m: &mastik_core::Missing,
    shape: &BezPath,
    cid: &str,
    pad: &str,
) {
    let stroke = format!(
        r##" fill="none" stroke="{}" stroke-width="{}""##,
        hex(m.ink),
        fmt(m.width),
    );
    let _ = writeln!(
        out,
        r#"{pad}<clipPath id="{cid}"><path d="{}"/></clipPath>"#,
        path_d(shape)
    );
    let _ = writeln!(out, r#"{pad}<g clip-path="url(#{cid})">"#);
    let _ = writeln!(out, r#"{pad}  <path d="{}"{stroke}/>"#, path_d(&m.cross));
    let _ = writeln!(out, r#"{pad}  <path d="{}"{stroke}/>"#, path_d(shape));
    let _ = writeln!(out, "{pad}</g>");
}

/// The placeholder for a boolean whose arithmetic was abandoned, or `false` when
/// this node is not one; the markup half of `scene::paint_shape`'s branch. The
/// ground is a plain `<path>` since the boolean has no outline of its own.
fn emit_failed_boolean(
    out: &mut String,
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    pad: &str,
) -> bool {
    let Some(area) = mastik_core::query::boolean_placeholder(doc, res, id) else {
        return false;
    };
    let Some(m) = mastik_core::image::missing_placeholder(area) else {
        return false;
    };
    // Any tolerance: a rectangle's path is four straight lines and flattens to
    // itself.
    let shape = area.to_path(0.1);
    let _ = writeln!(
        out,
        r#"{pad}<path d="{}" fill="{}"/>"#,
        path_d(&shape),
        hex(m.ground)
    );
    let cid = format!("mb-{}", id.to_wire().replace(':', "_"));
    emit_missing_ink(out, &m, &shape, &cid, pad);
    true
}

/// `#rrggbb` for a colour that is always opaque — the placeholder's two.
fn hex(c: Color) -> String {
    mastik_core::words::hex(c, mastik_core::words::HexAlpha::Never)
}

/// Emit `body` inside the letterbox clip `framing` asked for, or plainly. Mirrors
/// `scene::clipped`: neither peniko nor SVG has a transparent extend, so the band
/// beside a contained picture must be cut (only `ImageFit::Fit` asks).
fn with_image_clip(
    out: &mut String,
    clip: Option<Rect>,
    id: NodeId,
    slot: &str,
    pad: &str,
    body: impl FnOnce(&mut String, &str),
) {
    let Some(r) = clip else {
        body(out, pad);
        return;
    };
    let cid = image_clip_id(id, slot);
    let _ = writeln!(
        out,
        r#"{pad}<clipPath id="{cid}"><rect x="{x}" y="{y}" width="{w}" height="{h}"/></clipPath>"#,
        x = fmt(r.x0),
        y = fmt(r.y0),
        w = fmt(r.width()),
        h = fmt(r.height()),
    );
    let _ = writeln!(out, r#"{pad}<g clip-path="url(#{cid})">"#);
    body(out, &format!("{pad}  "));
    let _ = writeln!(out, "{pad}</g>");
}

/// Every way this writer is about to say something inexactly about `node`.
///
/// Read off the node once per emitted node, so it restates each rule and
/// `tests/all/fidelity.rs` checks the report against the markup. `effects` is the
/// stack as drawn (`Document::resolved_effects`).
fn report_node(
    res: &Resolved,
    node: &Node,
    effects: &[mastik_core::Keyed<Effect>],
    filter_written: bool,
    // Text goes out as outlines ([`ExportText::Outlines`]).
    outlined: bool,
    report: &mut Report,
) {
    // `gradient_def` writes a sweep as a pattern of wedges, which no reader takes
    // back as one gradient and which blends towards the centre.
    let sweep = |brush: &Brush| {
        matches!(
            brush,
            Brush::Gradient(g) if matches!(g.gradient.kind, GradientKind::Sweep(_))
        )
    };
    let picture = |brush: &Brush| matches!(brush, Brush::Image(_));
    // Unresolved: a bound paint is a solid, so `drawn` is still right.
    let brushes = || {
        visible_fills(node.paint())
            .map(|(_, f)| f.brush.drawn())
            .chain(visible_strokes(node.paint()).map(|(_, s)| s.brush.drawn()))
    };
    if brushes().any(sweep) {
        report.approximate("a sweep gradient, written as wedges of linear ones");
    }
    if brushes().any(picture) {
        // Not "approximated": the picture lands where the document puts it; only
        // no shipped reader can read a `<pattern>` back.
        report.round_trip("an image fill, written as a pattern this app cannot read back");
    }
    if brushes().any(|b| matches!(b, Brush::Pattern(_))) {
        report.round_trip("a pattern fill, written as a pattern this app cannot read back");
    }
    if brushes().any(|b| matches!(b, Brush::Mesh(_))) {
        report.approximate(crate::mesh::AS_PICTURE);
    }
    // `resolved_dashes` keeps a round dot as a zero-length dash, which SVG draws;
    // a butt or square one is written as a dash one width long.
    // A stroke written as its ink (`outlined`) has no dashes to report.
    let kind = res.used_kind_of(node);
    let profiled = |s: &Stroke| s.drawn_profile(kind).is_some();
    let squared_dot = visible_strokes(node.paint()).any(|(_, s)| {
        !s.two_caps()
            && !profiled(s)
            && s.cap != mastik_core::kurbo::Cap::Round
            && s.dashes.iter().any(|d| *d <= 0.0)
    });
    if squared_dot {
        report.round_trip("a square-dotted stroke, written as short dashes");
    }
    if visible_strokes(node.paint()).any(|(_, s)| s.two_caps()) {
        report.round_trip("a stroke with two caps, written as a shape");
    }
    if visible_strokes(node.paint()).any(|(_, s)| profiled(s)) {
        report.round_trip("a stroke with a width profile, written as a shape");
    }
    // Square-kernel `feMorphology` (see `shadow_graph`), only if it is in the file:
    // nonzero spread, visible effect, and the `<filter>` written.
    if filter_written
        && effects.iter().any(|e| {
            e.visible
                && match e.kind {
                    EffectKind::DropShadow(ref s) | EffectKind::InnerShadow(ref s) => {
                        s.spread != 0.0
                    }
                    _ => false,
                }
        })
    {
        report.approximate("a shadow's spread, drawn with a square kernel");
    }
    // A filter reads only its own element, never what lies beneath it, so a
    // shadow's mode has nothing to blend with there.
    if filter_written
        && effects.iter().any(|e| {
            e.visible
                && match e.kind {
                    EffectKind::DropShadow(ref s) | EffectKind::InnerShadow(ref s) => s.blends(),
                    _ => false,
                }
        })
    {
        report.approximate("a shadow's blend mode, drawn normal");
    }
    // `svg_in` reads no `feTurbulence`, and a filter it cannot hold whole it
    // skips whole.
    if filter_written && noised(effects) {
        report.round_trip(
            "a noise, which this app does not read back, nor the rest of its effects with it",
        );
    }
    if filter_written && textured(effects) {
        report.round_trip(
            "a texture, which this app does not read back, nor the rest of its effects with it",
        );
    }
    // SVG has no variable blur: [`ramp_graph`] draws steps of it, through
    // `feImage`, which `svg_in` reads no more than `feTurbulence`.
    let progressive = |e: &&Keyed<Effect>| e.visible && e.kind.is_progressive();
    if filter_written
        && effects
            .iter()
            .filter(progressive)
            .any(|e| matches!(e.kind, EffectKind::LayerBlur { .. }))
    {
        report.approximate("a progressive blur, drawn in three steps");
        report.round_trip(
            "a progressive blur, which this app does not read back, nor the rest of its \
             effects with it",
        );
    }
    // SVG has no backdrop: `BackgroundImage` was never implemented by any viewer.
    if mastik_core::effect::backdrop_radius(effects).is_some() {
        let ramped = effects
            .iter()
            .filter(progressive)
            .any(|e| matches!(e.kind, EffectKind::BackgroundBlur { .. }));
        report.approximate(match ramped {
            true => "a progressive background blur, left out",
            false => "a background blur, left out",
        });
    }
    if mastik_core::effect::glasses(effects).next().is_some() {
        report.approximate("a glass, left out");
    }
    // Everything below is about `<text>`; outlined text is our own glyphs, placed.
    if outlined {
        return;
    }
    if let NodeKind::Text {
        on_path: Some(_),
        on_path_flip,
        ..
    } = node.kind()
    {
        // A `<textPath>`'s glyph positions along the rail are the viewer's.
        report.approximate("type on a path, whose glyph placement is left to the viewer");
        if *on_path_flip {
            // Not an approximation: a reversed `d` is the identical drawing (see
            // `collect_defs`); `svg_in` reads it back with the flag clear.
            report.round_trip("flipped type on a path, written as a reversed rail");
        }
    }
    // `run_attrs` writes these four; the reader takes none of them back. The used
    // kind, as `run_attrs` reads: a bound size's stored literal is 0.
    if let Some(parts) = mastik_core::TextRef::of(res.used_kind_of(node)) {
        let runs = parts.spans.runs(parts.style, parts.content.len());
        let any = |f: &dyn Fn(&mastik_core::TextStyle) -> bool| runs.iter().any(|(_, s)| f(s));
        if any(&|s| !s.variations.is_empty()) {
            report.round_trip("font variation settings, which this app does not read back");
        }
        if any(&|s| !s.features.is_empty()) {
            report.round_trip("OpenType features, which this app does not read back");
        }
        if any(&|s| s.baseline_shift.resolve(s.font_size) != 0.0) {
            report.round_trip("a baseline shift, which this app does not read back");
        }
        if any(&|s| s.locale.is_some()) {
            report.round_trip("a text language, which this app does not read back");
        }
    }
}

/// Emit a node (if visible) and recurse into its children in z-order.
///
/// Containers become `<g>` elements so their transform and opacity nest the way
/// the model means them to. `outer` is an extra transform folded into this
/// node's own — only non-identity for the root of a single-artboard export.
// `defs` and `report` are related only by being pass-wide; no struct to please the lint.
#[allow(clippy::too_many_arguments)]
fn emit_node(
    out: &mut String,
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    outer: Affine,
    defs: &Defs,
    depth: usize,
    report: &mut Report,
) {
    let Some(node) = doc.get(id) else { return };
    let moving = defs.moving(id);
    // Shown, a bound visibility resolved; a pattern's source tiles even hidden,
    // and a layer a track shows later is written hidden. A slice is never drawn.
    if (!doc.shown(id)
        && defs.shown_anyway.get() != Some(id)
        && !moving.is_some_and(|m| m.hidden()))
        || matches!(node.kind(), NodeKind::Slice { .. })
    {
        return;
    }
    // Outermost, outside the blend and the filter, so the pose carries the
    // layer's shadow with it.
    let motion_pad = "  ".repeat(depth);
    let depth = depth + usize::from(moving.is_some());
    let blend = blend_style(doc, node);
    if let Some(m) = moving {
        let _ = writeln!(
            out,
            "{motion_pad}{}",
            m.open(outer, res.used_local_of(node), blend.is_some())
        );
    }
    // The effect stack gets a transform-free wrapper, not an attribute: `filter`
    // applies before `clip-path` (a frame's shadow would be cut), and a shape may be
    // several elements.
    let drawn_fx = doc.resolved_effects(id, node.effects());
    let fx_name = defs.fx_id(id);
    let fx = mastik_render::effects::any_ink(&drawn_fx) && defs.has(&fx_name);
    // Under the visibility guard: the report is a claim about the file.
    report_node(
        res,
        node,
        &drawn_fx,
        fx,
        defs.text == ExportText::Outlines,
        report,
    );
    let paint = doc.resolved_paint(id, node.paint());
    if visible_fills(&paint).any(|(_, f)| crops_past_picture(doc, node, res, id, f.brush.drawn())) {
        report
            .approximate("a crop past the picture's edge, repeated where the canvas stretches it");
    }
    // The blend mode is the outermost wrapper, outside even the filter, as the
    // scene walk's blend layer is: a layer's shadow blends with it.
    let blend_pad = "  ".repeat(depth);
    let depth = depth + usize::from(blend.is_some());
    if let Some(style) = &blend {
        // A keyed opacity sits with the blend, as the renderer's layer has it.
        let (alpha, attr) = moving
            .and_then(|m| m.opacity())
            .map_or((String::new(), String::new()), |(s, a)| {
                (format!(";{s}"), a)
            });
        let _ = writeln!(out, "{blend_pad}<g{attr} style=\"{style}{alpha}\">");
    }
    let wrap_pad = "  ".repeat(depth);
    let depth = depth + usize::from(fx);
    // A stack with noise or texture is filtered in the layer's own space, where
    // the grain lives: the wrapper takes the layer's transform and undoes it
    // inside, so the artwork lands where it always does.
    let place = placed(doc, res, node, outer);
    let own = place.transform;
    let local = fx && place.own_space;
    if local {
        let _ = writeln!(
            out,
            "{wrap_pad}<g{}><g filter=\"url(#{})\"><g{}>",
            transform_attr(own),
            fx_name,
            transform_attr(own.inverse()),
        );
    } else if fx {
        let _ = writeln!(out, "{wrap_pad}<g filter=\"url(#{fx_name})\">");
    }
    // Closes the filter wrapper and the blend one, in that order.
    let close_fx = |out: &mut String| {
        if local {
            let _ = writeln!(out, "{wrap_pad}</g></g></g>");
        } else if fx {
            let _ = writeln!(out, "{wrap_pad}</g>");
        }
        if blend.is_some() {
            let _ = writeln!(out, "{blend_pad}</g>");
        }
        if moving.is_some() {
            let _ = writeln!(out, "{motion_pad}</g>");
        }
    };

    let pad = "  ".repeat(depth);
    // Used geometry from here down; what sort of node this is stays on `node.kind()`.
    let transform = place.transform;
    // As drawn, a bound opacity resolved; a keyed one rides the motion group.
    let opacity = match moving.is_some_and(|m| m.keys_opacity()) {
        true => 1.0,
        false => doc.drawn_opacity(node.id()),
    };

    let is_container = matches!(
        node.kind(),
        NodeKind::Root | NodeKind::Group | NodeKind::Artboard { .. }
    );

    if !is_container {
        emit_shape(out, doc, node, res, id, transform, opacity, defs, &pad);
        close_fx(out);
        return;
    }

    // Root carries nothing of its own; skip its wrapper to keep output tidy.
    let wrap = !matches!(node.kind(), NodeKind::Root);
    let paint = mastik_core::paint_box::node_paint(doc, res, id)
        .unwrap_or_else(|| doc.resolved_paint(id, node.paint()));
    let strokes: Vec<(usize, &Stroke)> = visible_strokes(&paint).collect();
    // A frame's stroke cannot live inside the group that clips its contents, so a
    // clip plus a stroke makes an outer group (transform, opacity) holding an inner
    // `clip-path` group, then the stroke.
    let split_clip = wrap && !strokes.is_empty() && node.clip();
    // Where the contents sit: one level in, and one more under a clip group.
    let content_depth = depth + usize::from(wrap) + usize::from(split_clip);
    let content_pad = "  ".repeat(content_depth);
    // Where the frame's own border sits: inside the outer group, beside the clip one.
    let own_pad = "  ".repeat(depth + usize::from(wrap));
    if wrap {
        let clip = match res.used_kind_of(node) {
            kind @ NodeKind::Artboard { .. } if node.clip() => {
                let cid = format!("clip-{}", id.to_wire().replace(':', "_"));
                // The rounded outline, as the canvas clips to it.
                let (tag, attrs) = box_shape(kind);
                let _ = writeln!(
                    out,
                    "{pad}<clipPath id=\"{cid}\"><{tag}{attrs}/></clipPath>",
                );
                format!(r#" clip-path="url(#{cid})""#)
            }
            _ => String::new(),
        };
        // The name goes on the outer `<g>` in the split case; the inner one only
        // holds the clip.
        if split_clip {
            let _ = writeln!(
                out,
                "{pad}<g{}{}{}>",
                name_attr(node),
                transform_attr(transform),
                opacity_attr(opacity),
            );
            let _ = writeln!(out, "{own_pad}<g{clip}>");
        } else {
            let _ = writeln!(
                out,
                "{pad}<g{}{}{}{}>",
                name_attr(node),
                transform_attr(transform),
                opacity_attr(opacity),
                clip,
            );
        }
    }

    // A frame's fills come first inside its group, behind its children; strokes
    // follow via `emit_strokes`, outside the clip. Each is a fill like any other
    // (letterbox clip, `emit_missing` placeholder). The slot `fill-{i}` must match
    // what `collect_defs` wrote.
    if let kind @ NodeKind::Artboard { .. } = res.used_kind_of(node) {
        let (tag, attrs) = box_shape(kind);
        for (i, f) in visible_fills(&paint) {
            let slot = format!("fill-{i}");
            if missing_picture(doc, f.brush.drawn()) {
                emit_missing(out, node, res, id, None, &slot, &content_pad, defs);
                continue;
            }
            let clip = framing_of(doc, node, res, id, f.brush.drawn()).and_then(|f| f.clip);
            with_image_clip(out, clip, id, &slot, &content_pad, |out, pad| {
                let _ = writeln!(
                    out,
                    "{pad}<{tag}{attrs}{fill}/>",
                    fill = paint_attr("fill", f.brush.drawn(), id, &slot, defs),
                );
            });
        }
    }

    // A mask becomes a `<g clip-path>` over the run of siblings above it (as
    // `scene::MaskRun`), emitting no artwork of its own. No transform: the space is
    // this node's, which `mask_path` answers in. No `clip-rule`: non-zero is both
    // SVG's default and the fill rule.
    let mut masked = false;
    let mut child_depth = content_depth;
    for child in node.children() {
        if let Some(child_node) = doc.get(*child)
            && child_node.mask()
        {
            if masked {
                let _ = writeln!(out, "{content_pad}</g>");
                masked = false;
                child_depth = content_depth;
            }
            let mid = format!("mask-{}", child.to_wire().replace(':', "_"));
            // An inverted mask's `<mask>` covers the run: this node's own ink,
            // inflated as an ink mask's region is.
            let run_region = || {
                ink_in(res, id, id, Affine::IDENTITY)
                    .map(|r| region_attrs(r.inflate(r.width() * 0.1, r.height() * 0.1)))
            };
            match child_node.mask_mode() {
                // Inverted, a shape mask is a white cover with the outline painted
                // black, read by luminance: the run survives outside the outline.
                MaskMode::Shape if child_node.mask_inverted() => {
                    if let Some(path) = res.mask_path(doc, *child)
                        && let Some(region) = run_region()
                    {
                        let _ = writeln!(
                            out,
                            r##"{content_pad}<mask id="{mid}" maskUnits="userSpaceOnUse"{region} style="mask-type:luminance"><rect{region} fill="#fff"/><path d="{}" fill="#000"/></mask>"##,
                            path_d(&path),
                        );
                        let _ = writeln!(out, r#"{content_pad}<g mask="url(#{mid})">"#);
                        masked = true;
                        child_depth = content_depth + 1;
                    }
                }
                // A shape mask is a `<clipPath>`: a hard region, no compositing.
                MaskMode::Shape => {
                    // [`Resolved::mask_path`]'s `None` masks nothing (a hidden
                    // mask, an empty text node, a group with nothing in it, a
                    // boolean whose operands cancel), so the run carries on
                    // unwrapped, as on the canvas.
                    if let Some(path) = res.mask_path(doc, *child) {
                        let _ = writeln!(
                            out,
                            r#"{content_pad}<clipPath id="{mid}"><path d="{}"/></clipPath>"#,
                            path_d(&path),
                        );
                        let _ = writeln!(out, r#"{content_pad}<g clip-path="url(#{mid})">"#);
                        masked = true;
                        child_depth = content_depth + 1;
                    }
                }
                // An ink mask is a `<mask>` holding the layer's own markup, since
                // what masks is its ink. `mask-type` is written either way, as CSS
                // for better support; for alpha it is load-bearing (SVG defaults
                // to luminance). An ink-less mask erases the run, as on the canvas.
                //
                // Inverted, the layer's markup goes through a filter that floods
                // white and takes the ink out of it (by alpha, or by brightness
                // times alpha), read as an alpha mask covering the run.
                mode @ (MaskMode::Alpha | MaskMode::Luminance)
                    if doc.shown(*child) && child_node.mask_inverted() =>
                {
                    let Some(region) = run_region() else {
                        continue;
                    };
                    // `luminanceToAlpha` reads unpremultiplied colour, so the
                    // result is taken `in` the source to weigh it by alpha.
                    let (ink, taken) = match mode {
                        MaskMode::Luminance => (
                            r#"<feColorMatrix in="SourceGraphic" type="luminanceToAlpha"/><feComposite in2="SourceGraphic" operator="in" result="ink"/>"#,
                            "ink",
                        ),
                        _ => ("", "SourceGraphic"),
                    };
                    let _ = writeln!(
                        out,
                        r##"{content_pad}<filter id="{mid}-out" filterUnits="userSpaceOnUse"{region} color-interpolation-filters="sRGB">{ink}<feFlood flood-color="#fff"/><feComposite in2="{taken}" operator="out"/></filter>"##,
                    );
                    let _ = writeln!(
                        out,
                        r#"{content_pad}<mask id="{mid}" maskUnits="userSpaceOnUse"{region} style="mask-type:alpha"><g filter="url(#{mid}-out)">"#,
                    );
                    emit_node(
                        out,
                        doc,
                        res,
                        *child,
                        Affine::IDENTITY,
                        defs,
                        content_depth + 1,
                        report,
                    );
                    let _ = writeln!(out, "{content_pad}</g></mask>");
                    let _ = writeln!(out, r#"{content_pad}<g mask="url(#{mid})">"#);
                    report.round_trip(
                        "an inverted alpha or luminance mask, which this app reads back the right way out",
                    );
                    masked = true;
                    child_depth = content_depth + 1;
                }
                // The `doc.shown` guard: a hidden mask would leave an empty `<mask>`
                // and erase the whole run.
                mode @ (MaskMode::Alpha | MaskMode::Luminance) if doc.shown(*child) => {
                    let mask_type = match mode {
                        MaskMode::Luminance => "luminance",
                        _ => "alpha",
                    };
                    // The region is written ([`ink_in`] inflated by a tenth):
                    // `<mask>`'s default is relative to the viewport and erases
                    // everything outside it.
                    let region = ink_in(res, *child, id, Affine::IDENTITY);
                    // No ink erases the run anywhere; no region is needed.
                    let region = region.map_or_else(String::new, |r| {
                        region_attrs(r.inflate(r.width() * 0.1, r.height() * 0.1))
                    });
                    let _ = writeln!(
                        out,
                        r#"{content_pad}<mask id="{mid}" maskUnits="userSpaceOnUse"{region} style="mask-type:{mask_type}">"#,
                    );
                    emit_node(
                        out,
                        doc,
                        res,
                        *child,
                        Affine::IDENTITY,
                        defs,
                        content_depth + 1,
                        report,
                    );
                    let _ = writeln!(out, "{content_pad}</mask>");
                    let _ = writeln!(out, r#"{content_pad}<g mask="url(#{mid})">"#);
                    masked = true;
                    child_depth = content_depth + 1;
                }
                // A hidden mask erases nothing: no wrapper, `masked` stays false.
                MaskMode::Alpha | MaskMode::Luminance => {}
            }
            continue;
        }
        emit_node(
            out,
            doc,
            res,
            *child,
            Affine::IDENTITY,
            defs,
            child_depth,
            report,
        );
    }
    if masked {
        let _ = writeln!(out, "{content_pad}</g>");
    }

    if split_clip {
        let _ = writeln!(out, "{own_pad}</g>");
    }
    // The frame's own border, last inside its group so it covers the contents.
    if !strokes.is_empty() {
        emit_strokes(out, doc, node, res, id, &own_pad, &strokes, defs);
    }

    if wrap {
        let _ = writeln!(out, "{pad}</g>");
    }
    close_fx(out);
}

/// A shape and its paints.
///
/// One plain element when the node has at most one fill and one centred stroke;
/// anything else emits the shape once per paint via [`emit_stacked`].
#[allow(clippy::too_many_arguments)]
fn emit_shape(
    out: &mut String,
    doc: &Document,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    transform: Affine,
    opacity: f32,
    defs: &Defs,
    pad: &str,
) {
    // Before the paints, which it replaces, as in `scene::paint_shape`.
    if emit_failed_boolean(out, doc, res, id, pad) {
        return;
    }
    if defs.text == ExportText::Outlines && matches!(node.kind(), NodeKind::Text { .. }) {
        emit_outlined_text(out, doc, node, res, id, transform, opacity, defs, pad);
        return;
    }
    let paint = mastik_core::paint_box::node_paint(doc, res, id)
        .unwrap_or_else(|| doc.resolved_paint(id, node.paint()));
    let mut fills: Vec<(usize, &Fill)> = visible_fills(&paint).collect();
    // Text painted with a missing picture draws nothing there, as in the scene
    // walk: the placeholder is for fills of shapes only.
    let is_text = matches!(node.kind(), NodeKind::Text { .. });
    let unpainted = is_text
        && fills
            .iter()
            .any(|(_, f)| missing_picture(doc, f.brush.drawn()));
    if is_text {
        fills.retain(|(_, f)| !missing_picture(doc, f.brush.drawn()));
    }
    let strokes: Vec<(usize, &Stroke)> = visible_strokes(&paint).collect();
    let derived = res.boolean_path(id);
    let shape = outline(node, res, id);
    // A letterboxing image forces stacking, as an aligned stroke does: the clip
    // belongs to one paint's element.
    let letterboxed = fills
        .iter()
        .map(|(_, f)| f.brush.drawn())
        .chain(strokes.iter().map(|(_, s)| s.brush.drawn()))
        .any(|b| framing_of(doc, node, res, id, b).is_some_and(|f| f.clip.is_some()));
    // So does a missing picture: the placeholder is several elements and a clip.
    let missing = fills
        .iter()
        .any(|(_, f)| missing_picture(doc, f.brush.drawn()));
    let plain = !letterboxed
        && !missing
        && fills.len() <= 1
        && match strokes.as_slice() {
            [] => true,
            // Outlined, a stroke is an element of its own (`emit_strokes`).
            _ if strokes
                .iter()
                .any(|(_, s)| outlined(defs, res.used_kind_of(node), s)) =>
            {
                false
            }
            // A per-side stroke or a fitted multi-subpath dash is several
            // `<path>`s, so neither can ride the shape's own element.
            [(i, s)] => {
                let trim = defs.trim_of(id, *i, s);
                align_clip(res.used_kind_of(node), shape.as_ref(), s, node.fill_rule()).is_none()
                    && geometry::effective_sides(res.used_kind_of(node), s).is_all()
                    && dash_pieces(shape.as_ref(), s, s.width).is_none()
                    && (fills.is_empty()
                        || trimmed_stroke(
                            res.used_kind_of(node),
                            shape.as_ref(),
                            s,
                            Markers::NONE,
                            trim,
                        )
                        .is_none())
                    // Its markers are elements of their own (`emit_strokes`).
                    && shape.as_ref().is_none_or(|shape| {
                        geometry::placed_markers(
                            res.used_kind_of(node),
                            shape,
                            s.width,
                            s.markers(),
                            trim,
                        )
                        .is_empty()
                    })
            }
            _ => false,
        };
    if !plain {
        emit_stacked(
            out, doc, node, res, id, transform, opacity, pad, &fills, &strokes, defs,
        );
        return;
    }

    // The name rides in front of the transform ([`name_attr`]).
    let t = format!("{}{}", name_attr(node), transform_attr(transform));
    let op = opacity_attr(opacity);
    let fill = match fills.first() {
        Some((i, f)) => paint_attr("fill", f.brush.drawn(), id, &format!("fill-{i}"), defs),
        // Text with no ink at all is black, as in the scene walk; with a stroke
        // the letters stay hollow.
        None if is_text && strokes.is_empty() && !unpainted => {
            solid_attr("fill", Color::BLACK, defs)
        }
        None => r#" fill="none""#.to_string(),
    };
    // `fill-rule` rides with the fill, even when it is `none` (see `with_fill_rule`).
    let fill = with_fill_rule(fill, node);
    // An unfilled element is all stroke, so it can carry the stroke's cut path.
    let cut = strokes.first().and_then(|(i, s)| {
        let trim = defs.trim_of(id, *i, s);
        trimmed_stroke(
            res.used_kind_of(node),
            shape.as_ref(),
            s,
            Markers::NONE,
            trim,
        )
    });
    let stroke = match strokes.first() {
        Some((i, s)) => stroke_attr(
            id,
            *i,
            s,
            s.width,
            &resolved_dashes(cut.as_ref().or(shape.as_ref()), s, s.width),
            defs,
        ),
        None => String::new(),
    };
    write_element(
        out,
        node,
        res.used_kind_of(node),
        cut.as_ref().or(derived),
        pad,
        &t,
        &fill,
        &stroke,
        &op,
        defs,
    );
}

/// The pieces a fitted dash pattern is laid along, or `None` when one pattern
/// says it all (`geometry::dash_fit_pieces`).
fn dash_pieces(
    shape: Option<&BezPath>,
    s: &Stroke,
    width: f64,
) -> Option<Vec<(BezPath, Vec<f64>)>> {
    geometry::dash_fit_pieces(s, width, shape?, Dots::KeepRound)
}

/// The path `s` is laid along when it is not `shape` itself (a thick stroke on a
/// spiral starts further out, a head cuts its end back, and a trim draws a
/// stretch of it: `geometry::stroked_path`); such a stroke is its own `<path>`,
/// apart from the fills' element.
fn trimmed_stroke(
    kind: &NodeKind,
    shape: Option<&BezPath>,
    s: &Stroke,
    markers: mastik_core::Markers,
    trim: mastik_core::Trim,
) -> Option<BezPath> {
    match geometry::stroked_path(kind, shape?, s.width, markers, trim) {
        std::borrow::Cow::Owned(path) => Some(path),
        std::borrow::Cow::Borrowed(_) => None,
    }
}

/// A spiral's path for a writer that lays every stroke along one path (Penpot,
/// Sketch): cut where the curve opens to half the stroke's width, as render and
/// SVG lay it, when one stroke and no shown fill paint it. `true` beside it when a
/// cut was needed and could not be taken (several strokes, or a fill the cut would
/// change), for the writer to report. Any other kind's path comes back as it was.
pub(crate) fn spiral_for_one_path(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    kind: &NodeKind,
    path: BezPath,
) -> (BezPath, bool) {
    if !matches!(kind, NodeKind::Spiral { .. }) {
        return (path, false);
    }
    let Some(paint) = mastik_core::paint_box::node_paint(doc, res, id) else {
        return (path, false);
    };
    let cut = |s: &Stroke| match geometry::stroked_path(
        kind,
        &path,
        s.width,
        Markers::NONE,
        mastik_core::Trim::FULL,
    ) {
        std::borrow::Cow::Owned(p) => Some(p),
        std::borrow::Cow::Borrowed(_) => None,
    };
    let filled = paint.fills.iter().any(|f| f.visible);
    match paint.strokes.as_slice() {
        [s] if !filled => match cut(s) {
            Some(p) => (p, false),
            None => (path, false),
        },
        strokes => {
            let needed = strokes.iter().any(|s| cut(s).is_some());
            (path, needed)
        }
    }
}

/// The outline the *paints* are built against: a boolean's derived result, a text
/// node's glyph outlines, or the one the kind describes.
///
/// Every consumer of a shape's own path goes through here, since
/// `geometry::local_path(kind)` alone answers `None` for a boolean and a text node.
fn outline(node: &Node, res: &Resolved, id: NodeId) -> Option<BezPath> {
    let kind = res.used_kind_of(node);
    match kind {
        // Glyph outlines from the cached layout, the path the scene walk strokes (§6.3).
        NodeKind::Text { .. } => res.text_layout(id).map(mastik_core::text::outline),
        _ => match res.boolean_path(id) {
            Some(path) => Some(path.clone()),
            None => geometry::local_path(kind),
        },
    }
}

/// The dash pattern for a stroke drawn on `shape`, at `width`.
///
/// Wrapped so neither emit path forgets the dot substitution and fit-to-corners
/// scaling (§6.3). A round cap's zero-length dash is written as zero: SVG draws
/// its dot, and the file then reads back as the same dotted stroke.
fn resolved_dashes(shape: Option<&BezPath>, s: &Stroke, width: f64) -> Vec<f64> {
    match shape {
        Some(path) => geometry::resolved_dashes_for(s, width, path, Dots::KeepRound),
        // No outline to fit; the dot substitution needs none.
        None => geometry::resolved_dashes_for(
            s,
            width,
            &mastik_core::kurbo::BezPath::new(),
            Dots::KeepRound,
        ),
    }
}

/// A shape whose paints do not fit one element: a group carrying the node's
/// transform and opacity, then every visible fill, then every visible stroke.
///
/// Fills first, then strokes, in list order. The transform and opacity sit on the
/// group: one user space for a `clipPath`, and fading paints separately would let
/// the lower ones show through.
#[allow(clippy::too_many_arguments)]
fn emit_stacked(
    out: &mut String,
    doc: &Document,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    transform: Affine,
    opacity: f32,
    pad: &str,
    fills: &[(usize, &Fill)],
    strokes: &[(usize, &Stroke)],
    defs: &Defs,
) {
    let inner = format!("{pad}  ");
    let derived = res.boolean_path(id);
    // The stacked `<g>` is the node, so the name goes here and not on its children.
    let _ = writeln!(
        out,
        "{pad}<g{}{}{}>",
        name_attr(node),
        transform_attr(transform),
        opacity_attr(opacity)
    );
    for (i, f) in fills {
        let slot = format!("fill-{i}");
        if missing_picture(doc, f.brush.drawn()) {
            emit_missing(out, node, res, id, derived, &slot, &inner, defs);
            continue;
        }
        let clip = framing_of(doc, node, res, id, f.brush.drawn()).and_then(|f| f.clip);
        // Per fill, so one contained picture does not cut the fill under it.
        with_image_clip(out, clip, id, &slot, &inner, |out, pad| {
            // Through `with_fill_rule`: a `Boolean` with `BoolOp::Exclude` is
            // even-odd, and without the rule its holes fill in on this path.
            let fill = with_fill_rule(paint_attr("fill", f.brush.drawn(), id, &slot, defs), node);
            write_element(
                out,
                node,
                res.used_kind_of(node),
                derived,
                pad,
                "",
                &fill,
                "",
                "",
                defs,
            );
        });
    }
    emit_strokes(out, doc, node, res, id, &inner, strokes, defs);
    let _ = writeln!(out, "{pad}</g>");
}

/// `fill` with the node's `fill-rule` on it, when that is not SVG's own default.
///
/// Shared by both arms that write a fill. Written only when not `nonzero`, and
/// even when the fill is `none`: a stroke-only shape can still lend its interior to
/// a `clipPath`.
fn with_fill_rule(fill: String, node: &Node) -> String {
    match node.fill_rule() {
        mastik_core::FillRule::NonZero => fill,
        mastik_core::FillRule::EvenOdd => format!(r#"{fill} fill-rule="evenodd""#),
    }
}

/// Whether `s` is written as the ink it lays rather than as a stroke: when the
/// export asks for outlines, when its two ends wear different caps, which one
/// `stroke-linecap` cannot say, and when its width runs by a profile on a layer
/// of `kind`, which SVG cannot draw.
fn outlined(defs: &Defs, kind: &NodeKind, s: &Stroke) -> bool {
    defs.style.outline_strokes || s.two_caps() || s.drawn_profile(kind).is_some()
}

/// Every visible stroke of `node`, one after another, inside a group that is already
/// carrying the transform and the opacity.
///
/// Shared by the stacked-shape and frame paths; `write_element` picks the element.
#[allow(clippy::too_many_arguments)]
fn emit_strokes(
    out: &mut String,
    doc: &Document,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    inner: &str,
    strokes: &[(usize, &Stroke)],
    defs: &Defs,
) {
    let shape = outline(node, res, id);
    // Outlined text strokes its glyphs as a `<path>`, as a boolean strokes its result.
    let derived = match node.kind() {
        NodeKind::Text { .. } if defs.text == ExportText::Outlines => shape.as_ref(),
        _ => res.boolean_path(id),
    };
    for (i, s) in strokes {
        // Outlined, the stroke is the ink it lays filled with its paint, which
        // already holds its sides, dashes and alignment, so nothing below applies.
        if outlined(defs, res.used_kind_of(node), s)
            && let Some(ink) = shape.as_ref().and_then(|shape| {
                mastik_core::build::stroke_ink(res.used_kind_of(node), shape, s, node.fill_rule())
            })
        {
            let slot = format!("stroke-{i}");
            let box_clip = framing_of(doc, node, res, id, s.brush.drawn()).and_then(|f| f.clip);
            with_image_clip(out, box_clip, id, &slot, inner, |out, pad| {
                let _ = writeln!(
                    out,
                    r#"{pad}<path d="{d}"{fill}/>"#,
                    d = path_d(&ink),
                    fill = paint_attr("fill", s.brush.drawn(), id, &slot, defs),
                );
            });
            continue;
        }
        // Unfilled, or it would paint over the fills beneath.
        const UNFILLED: &str = r#" fill="none""#;
        // A per-side stroke is one `<path>` per edge (§6.3); the alignment clip still
        // comes from the whole shape and wraps every side together.
        let sides = geometry::effective_sides(res.used_kind_of(node), s).per_side(s.width);
        // A fitted multi-subpath dash is one `<path>` per subpath: an element has
        // one `stroke-dasharray`.
        let trim = defs.trim_of(id, *i, s);
        let trimmed = trimmed_stroke(res.used_kind_of(node), shape.as_ref(), s, s.markers(), trim);
        let pieces = dash_pieces(trimmed.as_ref().or(shape.as_ref()), s, s.width);
        let placed = shape.as_ref().map_or_else(Vec::new, |shape| {
            geometry::placed_markers(res.used_kind_of(node), shape, s.width, s.markers(), trim)
        });
        // A solid stroke's heads are `<marker>`s; any other paint inside a marker
        // would be laid out against the marker's own box, so those heads are
        // filled paths in the stroke's space instead, as are the heads of a line
        // too short to keep any stroke to hang them on, and of a head whose
        // subpath the trim swallowed: SVG hangs `marker-start` and `marker-end` on
        // the written path's first and last vertex, which is then another
        // subpath's.
        let carrier = |at_end: bool| match &pieces {
            Some(parts) => match at_end {
                true => parts.last(),
                false => parts.first(),
            }
            .map(|(p, _)| p),
            None => trimmed.as_ref().or(shape.as_ref()),
        };
        let hung = placed.iter().all(|p| {
            let vertex = carrier(p.at_end).and_then(|c| match p.at_end {
                true => c
                    .segments()
                    .last()
                    .map(|g| mastik_core::kurbo::ParamCurve::end(&g)),
                false => c
                    .segments()
                    .next()
                    .map(|g| mastik_core::kurbo::ParamCurve::start(&g)),
            });
            vertex.is_some_and(|v| (v - p.base).hypot() <= 1e-6 * p.base.to_vec2().hypot().max(1.0))
        });
        let solid = matches!(s.brush.drawn(), Brush::Solid(_))
            && trimmed.as_ref().is_none_or(|t| !t.is_empty())
            && hung;
        let (mut marker_start, mut marker_end) = (String::new(), String::new());
        if solid {
            for p in &placed {
                let end = if p.at_end { "end" } else { "start" };
                let marker_id = format!("mk-{}-{i}-{end}", id.to_wire().replace(':', "-"));
                emit_marker(out, inner, &marker_id, p, s, id, *i, defs);
                let attr = format!(r#" marker-{end}="url(#{marker_id})""#);
                match p.at_end {
                    true => marker_end = attr,
                    false => marker_start = attr,
                }
            }
        }
        let ink = |out: &mut String, pad: &str, doubled: bool| {
            let scale = if doubled { 2.0 } else { 1.0 };
            let segments = |out: &mut String, parts: &[(BezPath, Vec<f64>)], w: f64| {
                let last = parts.len().saturating_sub(1);
                for (j, (part, dashes)) in parts.iter().enumerate() {
                    let start = if j == 0 { marker_start.as_str() } else { "" };
                    let end = if j == last { marker_end.as_str() } else { "" };
                    let _ = writeln!(
                        out,
                        r#"{pad}<path d="{d}"{UNFILLED}{stroke}{start}{end}/>"#,
                        d = path_d(part),
                        stroke = stroke_attr(id, *i, s, w * scale, dashes, defs),
                    );
                }
            };
            match (&sides, &pieces) {
                (Some(sides), _) => {
                    for (side, w) in sides {
                        let Some(edge) = geometry::side_path(res.used_kind_of(node), *side) else {
                            continue;
                        };
                        // A side is one subpath, so its own fit is exact.
                        let dashes = geometry::resolved_dashes_for(s, *w, &edge, Dots::KeepRound);
                        segments(out, &[(edge, dashes)], *w);
                    }
                }
                (None, Some(parts)) => segments(out, parts, s.width),
                (None, None) if let Some(path) = &trimmed => {
                    let dashes = resolved_dashes(Some(path), s, s.width);
                    segments(out, &[(path.clone(), dashes)], s.width);
                }
                (None, None) => write_element(
                    out,
                    node,
                    res.used_kind_of(node),
                    derived,
                    pad,
                    "",
                    UNFILLED,
                    &format!(
                        "{}{marker_start}{marker_end}",
                        stroke_attr(
                            id,
                            *i,
                            s,
                            s.width * scale,
                            &resolved_dashes(shape.as_ref(), s, s.width),
                            defs,
                        )
                    ),
                    "",
                    defs,
                ),
            }
        };
        // A contained picture letterboxes a stroke as a fill; outside the
        // alignment clip, which cuts a different thing.
        let box_clip = framing_of(doc, node, res, id, s.brush.drawn()).and_then(|f| f.clip);
        with_image_clip(
            out,
            box_clip,
            id,
            &format!("stroke-{i}"),
            inner,
            |out, inner| {
                // Indexed by the paint's own index, stable under hiding.
                let clip_id = format!("sa-{}-{i}", id.to_wire().replace(':', "-"));
                match align_clip(res.used_kind_of(node), shape.as_ref(), s, node.fill_rule()) {
                    Some(AlignCut::Clip(clip_d, rule)) => {
                        let _ = writeln!(
                            out,
                            r#"{inner}<clipPath id="{clip_id}"{rule}><path d="{clip_d}"/></clipPath>"#
                        );
                        let _ = writeln!(out, r#"{inner}<g clip-path="url(#{clip_id})">"#);
                        ink(out, &format!("{inner}  "), true);
                        let _ = writeln!(out, "{inner}</g>");
                    }
                    Some(AlignCut::Mask(ring, shape_d)) => {
                        let (x, y, w, h) = (
                            fmt(ring.x0),
                            fmt(ring.y0),
                            fmt(ring.width()),
                            fmt(ring.height()),
                        );
                        let _ = writeln!(
                            out,
                            r##"{inner}<mask id="{clip_id}" maskUnits="userSpaceOnUse" x="{x}" y="{y}" width="{w}" height="{h}"><rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#fff"/><path d="{shape_d}" fill="#000"/></mask>"##
                        );
                        let _ = writeln!(out, r#"{inner}<g mask="url(#{clip_id})">"#);
                        ink(out, &format!("{inner}  "), true);
                        let _ = writeln!(out, "{inner}</g>");
                    }
                    None => ink(out, inner, false),
                }
                if !solid {
                    for heads in placed.iter().filter_map(|p| p.ink(s.width, s.markers())) {
                        let _ = writeln!(
                            out,
                            r#"{inner}<path d="{d}"{fill}/>"#,
                            d = path_d(&heads),
                            fill = paint_attr(
                                "fill",
                                s.brush.drawn(),
                                id,
                                &format!("stroke-{i}"),
                                defs
                            ),
                        );
                    }
                }
            },
        );
    }
}

/// One head of a solid stroke as a `<marker>` named `marker_id`: drawn in stroke
/// widths, turned to the fixed angle the canvas places it at, and its reference
/// point the stroke's trimmed end, so the tip lands on the outline's end. Its box
/// is the head's own, a width larger all round.
#[allow(clippy::too_many_arguments)]
fn emit_marker(
    out: &mut String,
    pad: &str,
    marker_id: &str,
    p: &mastik_core::marker::Placed,
    s: &Stroke,
    id: NodeId,
    index: usize,
    defs: &Defs,
) {
    let m = s.markers();
    let Some(head) = p.marker.outline(m.size, m.cap_at(p.at_end), m.join) else {
        return;
    };
    // The trimmed end in the marker's own space, which `refX`/`refY` pin to it.
    let back = (p.base - p.tip) / s.width;
    let along = mastik_core::kurbo::Vec2::new(back.dot(p.dir), p.dir.cross(back));
    let b = head.bounding_box().inflate(1.0, 1.0);
    let (x, y, w, h) = (b.x0, b.y0, b.width(), b.height());
    let _ = writeln!(
        out,
        r#"{pad}<marker id="{marker_id}" markerUnits="strokeWidth" orient="{angle}" refX="{ref_x}" refY="{ref_y}" viewBox="{x} {y} {w} {h}" markerWidth="{w}" markerHeight="{h}" overflow="visible"><path d="{d}"{fill}/></marker>"#,
        angle = fmt(p.dir.atan2().to_degrees()),
        ref_x = fmt(along.x),
        ref_y = fmt(along.y),
        x = fmt(x),
        y = fmt(y),
        w = fmt(w),
        h = fmt(h),
        d = path_d(&head),
        fill = paint_attr(
            "fill",
            s.brush.drawn(),
            id,
            &format!("stroke-{index}"),
            defs
        ),
    );
}

/// A frame's or rect's outline as an element name and its geometry attributes.
/// `<rect rx>` can only say one circular radius, so unequal or smoothed corners
/// go out as the canvas's own outline (`local_path`).
fn box_shape(kind: &NodeKind) -> (&'static str, String) {
    let (NodeKind::Rect {
        size,
        corner_radii,
        corner_smoothing,
    }
    | NodeKind::Artboard {
        size,
        corner_radii,
        corner_smoothing,
    }) = kind
    else {
        return ("path", String::new());
    };
    match geometry::uniform_radius(corner_radii).filter(|r| *r <= 0.0 || *corner_smoothing <= 0.0) {
        Some(r) => {
            // Clamped to half the shorter side, as the outline is: SVG clamps
            // `rx` and `ry` each to its own side, which turns a pill into an
            // ellipse.
            let r = r.min(size.width.min(size.height) * 0.5);
            let rx = if r > 0.0 {
                format!(r#" rx="{}""#, fmt(r))
            } else {
                String::new()
            };
            (
                "rect",
                format!(
                    r#" x="0" y="0" width="{w}" height="{h}"{rx}"#,
                    w = fmt(size.width),
                    h = fmt(size.height),
                ),
            )
        }
        None => outline_shape(kind),
    }
}

/// A box's outline as the canvas lays it (`local_path`), as a `<path>`.
fn outline_shape(kind: &NodeKind) -> (&'static str, String) {
    let d = geometry::local_path(kind)
        .map(|p| path_d(&p))
        .unwrap_or_default();
    ("path", format!(r#" d="{d}""#))
}

/// [`box_shape`], or the outline as a `<path>` where a dash pattern or a keyed
/// trim's dash runs along it: a `<rect>`'s path starts on its top edge, the
/// canvas's outline a corner's arc earlier.
fn trimmed_box_shape(kind: &NodeKind, trimmed: bool) -> (&'static str, String) {
    match trimmed {
        true => outline_shape(kind),
        false => box_shape(kind),
    }
}

/// The node as one SVG element, with the paint, transform and opacity attributes
/// already built.
///
/// Which element a kind becomes is spelled once; the stacked path calls it per paint.
#[allow(clippy::too_many_arguments)]
fn write_element(
    out: &mut String,
    node: &Node,
    // The node's used kind; every size and outline below is read from it.
    kind: &NodeKind,
    // A path that stands in for the kind's own element: a `Boolean`'s result,
    // outlined text's glyphs, or an unfilled shape's cut stroke. `None` otherwise.
    derived: Option<&BezPath>,
    pad: &str,
    t: &str,
    fill: &str,
    stroke: &str,
    op: &str,
    // For text: [`Defs::faces`], and the run colours' spelling.
    defs: &Defs,
) {
    // A keyed fill and a keyed stroke each bring a `style`; the element takes one.
    let joined = format!("{fill}{stroke}");
    let merged;
    let (fill, stroke) = match joined.matches(r#" style=""#).count() > 1 {
        true => {
            merged = one_style(&joined);
            (merged.as_str(), "")
        }
        false => (fill, stroke),
    };
    // A keyed trim and a dash pattern are both laid from where the outline
    // starts, which on a rounded `<rect>` is not where the canvas starts it.
    let trimmed = joined.contains(r#"pathLength="1""#)
        || (joined.contains(r#" stroke-dasharray=""#) && box_shape(kind).1.contains(" rx="));
    match kind {
        // An unfilled shape's `derived` is its stroke's cut path
        // (`trimmed_stroke`): a trimmed stroke draws a stretch of the outline,
        // which the kind's own element cannot say.
        NodeKind::Rect { .. }
        | NodeKind::Polygon { .. }
        | NodeKind::Star { .. }
        | NodeKind::Ellipse { .. }
        | NodeKind::Line { .. }
        | NodeKind::Path { .. }
            if let Some(cut) = derived =>
        {
            let _ = writeln!(
                out,
                r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#,
                d = path_d(cut)
            );
        }
        NodeKind::Rect { .. } => {
            let (tag, attrs) = trimmed_box_shape(kind, trimmed);
            let _ = writeln!(out, r#"{pad}<{tag}{t}{attrs}{fill}{stroke}{op}/>"#);
        }
        // A rounded one has curves a `<polygon>` cannot carry.
        NodeKind::Polygon { corner_radius, .. } | NodeKind::Star { corner_radius, .. }
            if *corner_radius > 0.0 =>
        {
            let d = geometry::local_path(kind)
                .map(|p| path_d(&p))
                .unwrap_or_default();
            let _ = writeln!(out, r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#);
        }
        // `<polygon>` keeps both editable as polygons; the points come from
        // `local_path`.
        NodeKind::Polygon { .. } | NodeKind::Star { .. } => {
            let points = geometry::local_path(kind)
                .map(|p| {
                    p.elements()
                        .iter()
                        .filter_map(|el| match el {
                            mastik_core::kurbo::PathEl::MoveTo(v)
                            | mastik_core::kurbo::PathEl::LineTo(v) => {
                                Some(format!("{},{}", fmt(v.x), fmt(v.y)))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let _ = writeln!(
                out,
                r#"{pad}<polygon{t} points="{points}"{fill}{stroke}{op}/>"#
            );
        }
        // An arc has no element of its own, nor has a spiral or an open arc; the
        // outline goes out as a path.
        NodeKind::Ellipse { arc, .. } if !arc.is_whole() => {
            let d = geometry::local_path(kind)
                .map(|p| path_d(&p))
                .unwrap_or_default();
            let _ = writeln!(out, r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#);
        }
        // An unfilled spiral's `derived` is its stroke's cut path (`trimmed_stroke`).
        NodeKind::Spiral { .. } | NodeKind::Arc { .. } => {
            let d = match derived {
                Some(p) => path_d(p),
                None => geometry::local_path(kind)
                    .map(|p| path_d(&p))
                    .unwrap_or_default(),
            };
            let _ = writeln!(out, r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#);
        }
        NodeKind::Ellipse { size, .. } => {
            let _ = writeln!(
                out,
                r#"{pad}<ellipse{t} cx="{cx}" cy="{cy}" rx="{rx}" ry="{ry}"{fill}{stroke}{op}/>"#,
                cx = fmt(size.width * 0.5),
                cy = fmt(size.height * 0.5),
                rx = fmt(size.width * 0.5),
                ry = fmt(size.height * 0.5),
            );
        }
        NodeKind::Line { end } => {
            let _ = writeln!(
                out,
                r#"{pad}<line{t} x1="0" y1="0" x2="{x2}" y2="{y2}"{stroke}{op}/>"#,
                x2 = fmt(end.x),
                y2 = fmt(end.y),
            );
        }
        // The resolved outline, so a rounded corner exports rounded: SVG has no
        // per-vertex radius and `path` alone is the unrounded authored geometry.
        NodeKind::Path { .. } => {
            if let Some(resolved) = geometry::local_path(kind) {
                let _ = writeln!(
                    out,
                    r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#,
                    d = path_d(&resolved),
                );
            }
        }
        // A boolean exports as its result, not its operands: SVG has no boolean
        // container, and the operands would show the shapes it consumes.
        NodeKind::Boolean { .. } => {
            if let Some(path) = derived {
                let _ = writeln!(
                    out,
                    r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#,
                    d = path_d(path),
                );
            }
        }
        // One `<text>` per line, one `<tspan>` per run, from `text::export_lines`
        // (the cached `TextLayout` holds glyph ids that do not map back to
        // characters). Ink stays on the `<text>`, the face moves to the `<tspan>`s.
        //
        // A rail is the one place placement goes back to the viewer: a `<text>` per
        // glyph is unreachable (ids do not survive ligatures and reordering) and
        // outlines would lose selectable text. Alignment survives as a
        // `startOffset` percentage.
        NodeKind::Text { on_path, .. } => {
            if let Some(path) = derived {
                let _ = writeln!(
                    out,
                    r#"{pad}<path{t} d="{d}"{fill}{stroke}{op}/>"#,
                    d = path_d(path),
                );
                return;
            }
            let Some(parts) = mastik_core::TextRef::of(kind) else {
                return;
            };
            if on_path.is_some() {
                let mut spans = String::new();
                for line in mastik_core::text::export_lines(parts) {
                    spans.push_str(&tspans(&line.runs, defs));
                }
                // Percent plus `text-anchor` survives a different font. The node's
                // offset is added to the percentage and leaves the anchor alone: the
                // anchor is how text sits about a point, the offset which point.
                let anchored = match parts.paragraph.align {
                    mastik_core::TextAlign::Center => (50.0, " text-anchor=\"middle\""),
                    mastik_core::TextAlign::End | mastik_core::TextAlign::Right => {
                        (100.0, " text-anchor=\"end\"")
                    }
                    _ => (0.0, ""),
                };
                let anchor = anchored.1;
                let offset = format!("{}%", fmt_unit(anchored.0 + parts.on_path_offset * 100.0));
                let _ = writeln!(
                    out,
                    // `r##`, because `href="#` contains the `"#` that would close
                    // an `r#` string on the spot.
                    r##"{pad}<text{t} xml:space="preserve"{fill}{stroke}{op}{anchor}><textPath href="#{rail}" startOffset="{offset}">{spans}</textPath></text>"##,
                    // The same id `collect_defs` named the rail with.
                    rail = rail_id(node.id()),
                );
                return;
            }
            for line in mastik_core::text::export_lines(parts) {
                // No `text-anchor`: alignment, indent and justification are already
                // in the run's `x`, read after `Layout::align`.
                let spans = tspans(&line.runs, defs);
                // `xml:space`: a viewer collapses runs of spaces and drops an
                // indent by default, and the PDF converter is such a viewer.
                let _ = writeln!(
                    out,
                    r#"{pad}<text{t} x="{x}" y="{y}" xml:space="preserve"{fill}{stroke}{op}>{spans}</text>"#,
                    x = fmt(line.x),
                    y = fmt(line.baseline),
                );
            }
        }
        // Only a frame's stroke asks for this; `emit_node` writes the background.
        NodeKind::Artboard { .. } => {
            let (tag, attrs) = trimmed_box_shape(kind, trimmed);
            let _ = writeln!(out, r#"{pad}<{tag}{t}{attrs}{fill}{stroke}{op}/>"#);
        }
        // `emit_node` never reaches here with a slice.
        NodeKind::Root | NodeKind::Group | NodeKind::Slice { .. } => {}
    }
}

/// ` transform="matrix(..)"`, omitted entirely when it is the identity.
fn transform_attr(a: Affine) -> String {
    matrix_attr("transform", a)
}

/// ` data-name="…"` — the layer's name, on the element that is the layer. Not
/// `id`, which must be a unique XML `Name` and would share a namespace with the
/// synthesised ids; `svg_in` prefers it and falls back to `id`. Empty writes nothing.
fn name_attr(node: &Node) -> String {
    match node.name() {
        "" => String::new(),
        name => format!(r#" data-name="{}""#, escape_xml(name)),
    }
}

/// ` <name>="matrix(..)"` for `transform` or `patternTransform`, omitted when it
/// says nothing. Identity is judged on the printed form: a rounded rect's box top
/// is `-8.88e-16` (see [`fmt`]), a hair from identity yet printing as one.
fn matrix_attr(name: &str, a: Affine) -> String {
    let [m0, m1, m2, m3, m4, m5] = fmt_matrix(a);
    if [&m0, &m1, &m2, &m3, &m4, &m5] == ["1", "0", "0", "1", "0", "0"] {
        return String::new();
    }
    format!(r#" {name}="matrix({m0} {m1} {m2} {m3} {m4} {m5})""#)
}

/// How an aligned stroke is cut down to its side of the outline.
enum AlignCut {
    /// A `<clipPath>`: its path data and its ` clip-rule` attribute.
    Clip(String, &'static str),
    /// A `<mask>` over `region`, white but where the shape's path data fills.
    Mask(Rect, String),
}

/// What an aligned stroke has to be cut with, or `None` when the stroke needs no
/// construction. `rule` is the node's fill rule.
///
/// SVG has no stroke alignment, so as on the canvas (§6.3) the stroke is doubled
/// and the wrong half cut away: inside clips to the shape, outside to everything
/// but it (shape plus enclosing box, even-odd). A non-zero path or glyph outline
/// may cross itself, where that even-odd complement counts the overlap as outside,
/// so its outside stroke is masked by the shape's own fill instead, as
/// `scene::paint_strokes` erases it. `None` for a centred stroke, an open shape,
/// or no outline.
fn align_clip(
    kind: &NodeKind,
    shape: Option<&BezPath>,
    s: &Stroke,
    rule: mastik_core::FillRule,
) -> Option<AlignCut> {
    if s.align == StrokeAlign::Center || !geometry::stroke_align_applies(kind) {
        return None;
    }
    let path = shape?;
    Some(match s.align {
        StrokeAlign::Outside => {
            let b = path.bounding_box();
            // The ring must clear the ink, not the shape (as `scene::outer_bounds`):
            // the doubled stroke reaches `limit` times further at a mitre.
            let reach =
                geometry::effective_sides(kind, s).max_width(s.width) * s.miter_limit.max(1.0);
            let pad_out = (b.width() + b.height()).max(1.0) + reach;
            let ring = b.inflate(pad_out, pad_out);
            if rule == mastik_core::FillRule::NonZero
                && matches!(kind, NodeKind::Path { .. } | NodeKind::Text { .. })
            {
                return Some(AlignCut::Mask(ring, path_d(path)));
            }
            let mut complement = ring.to_path(0.1);
            complement.extend(path.iter());
            AlignCut::Clip(path_d(&complement), r#" clip-rule="evenodd""#)
        }
        _ => AlignCut::Clip(
            path_d(path),
            match rule {
                mastik_core::FillRule::NonZero => "",
                mastik_core::FillRule::EvenOdd => r#" clip-rule="evenodd""#,
            },
        ),
    })
}

/// Stroke attributes for one stroke at `width` (a `Custom` side's own, doubled in
/// the aligned construction). `dashes` is already resolved
/// ([`geometry::resolved_dashes`]): SVG has no zero-length dot or "fit to corners".
fn stroke_attr(
    id: NodeId,
    index: usize,
    s: &Stroke,
    width: f64,
    dashes: &[f64],
    defs: &Defs,
) -> String {
    let paint = paint_attr(
        "stroke",
        s.brush.drawn(),
        id,
        &format!("stroke-{index}"),
        defs,
    );
    let join = match s.join {
        mastik_core::kurbo::Join::Miter => "miter",
        mastik_core::kurbo::Join::Round => "round",
        mastik_core::kurbo::Join::Bevel => "bevel",
    };
    let cap = match s.cap {
        mastik_core::kurbo::Cap::Butt => "butt",
        mastik_core::kurbo::Cap::Round => "round",
        mastik_core::kurbo::Cap::Square => "square",
    };
    let dash = if dashes.is_empty() {
        String::new()
    } else {
        let list = dashes.iter().map(|d| fmt(*d)).collect::<Vec<_>>().join(",");
        format!(
            r#" stroke-dasharray="{list}" stroke-dashoffset="{}""#,
            fmt(s.dash_offset)
        )
    };
    // Only when not the default, which SVG puts at 4, as kurbo does.
    let miter = if s.join == mastik_core::kurbo::Join::Miter && s.miter_limit != 4.0 {
        format!(r#" stroke-miterlimit="{}""#, fmt_unit(s.miter_limit))
    } else {
        String::new()
    };
    // A trim a timeline animates: one dash over a path one unit long, with a
    // gap past any end, slid back to where the trim starts.
    let trim = match defs.trims.contains(&(id, index)) {
        true => {
            let (start, end) = (fmt_unit(s.trim.start), fmt_unit(s.trim.end));
            format!(
                r#" pathLength="1" style="stroke-dasharray: calc(var(--m-trim-end, {end}) - var(--m-trim-start, {start})) 2; stroke-dashoffset: calc(var(--m-trim-start, {start}) * -1)""#
            )
        }
        false => String::new(),
    };
    // A keyed width, scaled as this stroke's is written (an aligned one twice).
    let keyed = defs
        .moving(id)
        .filter(|_| s.width > 0.0)
        .and_then(|m| m.width_style(index, width / s.width))
        .map_or_else(String::new, |w| format!(r#" style="{w}""#));
    one_style(&format!(
        r#"{paint} stroke-width="{w}" stroke-linejoin="{join}" stroke-linecap="{cap}"{dash}{miter}{trim}{keyed}"#,
        w = fmt(width),
    ))
}

/// `attrs` with its `style` attributes joined into one, last: an element may
/// take a declaration from its fill, its stroke and its trim, and XML allows an
/// attribute once.
fn one_style(attrs: &str) -> String {
    const OPEN: &str = r#" style=""#;
    if attrs.matches(OPEN).count() < 2 {
        return attrs.to_string();
    }
    let mut rest = String::new();
    let mut decls: Vec<&str> = Vec::new();
    let mut at = attrs;
    while let Some(i) = at.find(OPEN) {
        rest.push_str(&at[..i]);
        let body = &at[i + OPEN.len()..];
        let end = body.find('"').unwrap_or(body.len());
        decls.push(body[..end].trim_end_matches(';'));
        at = body.get(end + 1..).unwrap_or("");
    }
    rest.push_str(at);
    format!(r#"{rest} style="{}""#, decls.join(";"))
}

/// A paint attribute (`fill` or `stroke`): a hex colour for solids, a `url(#…)`
/// reference for gradients, images and meshes.
///
/// `defs` is asked only for an image: `url(#…)` for a paint server not in the file
/// is an SVG error where "no paint" is a picture.
fn paint_attr(attr: &str, brush: &Brush, id: NodeId, slot: &str, defs: &Defs) -> String {
    let painted = painted_attr(attr, brush, id, slot, defs);
    // A keyed colour reads its layer's animated property, the attribute kept
    // for a reader that takes no CSS.
    match defs.moving(id).and_then(|m| m.paint_style(attr, slot)) {
        Some(style) => format!(r#"{painted} style="{style}""#),
        None => painted,
    }
}

/// [`paint_attr`] as a still file writes it.
fn painted_attr(attr: &str, brush: &Brush, id: NodeId, slot: &str, defs: &Defs) -> String {
    match brush {
        Brush::Solid(c) => solid_attr(attr, *c, defs),
        // `{attr}-opacity` multiplies the paint server's own alpha, so stops keep
        // `stop-opacity`; through `alpha_attr` so opacity rounds the same everywhere.
        Brush::Gradient(g) => format!(
            r#" {attr}="url(#{})"{}"#,
            gradient_id(id, slot),
            alpha_attr(
                &format!("{attr}-opacity"),
                (g.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            ),
        ),
        // A `<pattern>` (see [`image_def`]), else `none`. Only a stroke reaches
        // `none`: a fill gets the placeholder, a stroke has no area for one. A
        // ` none` fallback after the `url(…)` would fix nothing.
        Brush::Image(_) | Brush::Mesh(_) => match defs.has(&image_id(id, slot)) {
            true => format!(r#" {attr}="url(#{})""#, image_id(id, slot)),
            false => format!(r#" {attr}="none""#),
        },
        // Its `<pattern>` ([`fill_patterns`]) at its opacity, else `none`: a
        // source that is gone draws nothing, as on the canvas.
        Brush::Pattern(p) => match defs.has(&pattern_id(id, slot)) {
            true => format!(
                r#" {attr}="url(#{})"{}"#,
                pattern_id(id, slot),
                alpha_attr(
                    &format!("{attr}-opacity"),
                    (p.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                ),
            ),
            false => format!(r#" {attr}="none""#),
        },
    }
}

/// A solid paint attribute: a hex colour, or `currentColor` when the pass asks
/// for it ([`Style::current_color`]). Either way the alpha rides
/// `{attr}-opacity`, so a duotone of one colour at two opacities survives.
fn solid_attr(attr: &str, c: Color, defs: &Defs) -> String {
    let rgba = c.to_rgba8();
    let alpha = alpha_attr(&format!("{attr}-opacity"), rgba.a);
    if defs.style.current_color {
        defs.merged.borrow_mut().insert([rgba.r, rgba.g, rgba.b]);
        return format!(r#" {attr}="currentColor"{alpha}"#);
    }
    format!(
        r##" {attr}="#{:02x}{:02x}{:02x}"{alpha}"##,
        rgba.r, rgba.g, rgba.b,
    )
}

fn alpha_attr(name: &str, alpha: u8) -> String {
    if alpha == 255 {
        String::new()
    } else {
        format!(r#" {name}="{}""#, fmt_unit(alpha as f64 / 255.0))
    }
}

/// The style of the `<g>` a node's blend mode wraps it in, or `None` when it
/// draws straight into its parent.
fn blend_style(doc: &Document, node: &mastik_core::Node) -> Option<String> {
    blend_decl(doc, node).map(|(prop, value)| format!("{prop}:{value}"))
}

/// The CSS declaration a node's blend mode needs, or `None` when it draws
/// straight into its parent — `scene::blend_layer`'s decision, made again for
/// the SVG writer and code export. A Normal that isolates is `isolation:
/// isolate`; a top-level frame holding a blended layer takes one so what is
/// inside blends with the frame alone.
pub(crate) fn blend_decl(
    doc: &Document,
    node: &mastik_core::Node,
) -> Option<(&'static str, &'static str)> {
    let blend = node.blend();
    if blend.isolates(node.kind()) {
        return Some(match blend {
            BlendMode::Normal => ("isolation", "isolate"),
            mode => ("mix-blend-mode", mode.css()),
        });
    }
    let page = matches!(node.kind(), NodeKind::Root) && node.parent().is_none();
    let top_frame = matches!(node.kind(), NodeKind::Artboard { .. })
        && node
            .parent()
            .and_then(|p| doc.get(p))
            .is_some_and(|p| matches!(p.kind(), NodeKind::Root));
    ((page || top_frame) && holds_blend(doc, node)).then_some(("isolation", "isolate"))
}

/// Whether a layer under `node` blends with what is beneath it — its mode or a
/// visible shadow's, as `Resolved::blends_within` reads it for the canvas.
pub(crate) fn holds_blend(doc: &Document, node: &mastik_core::Node) -> bool {
    node.children().iter().filter_map(|c| doc.get(*c)).any(|c| {
        let shadow = c.effects().iter().any(|e| match &e.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => e.visible && s.blends(),
            _ => false,
        });
        !matches!(c.blend(), BlendMode::Normal | BlendMode::PassThrough)
            || shadow
            || holds_blend(doc, c)
    })
}

fn opacity_attr(opacity: f32) -> String {
    if opacity >= 1.0 {
        String::new()
    } else {
        format!(r#" opacity="{}""#, fmt_unit(opacity as f64))
    }
}

/// The credits of the layers under `origins` (`mastik_core::credit`), as one
/// `<metadata>` block at the top of the file: one `<credit>` per folded line of
/// `credits_in`, every credit whether or not its licence asks to be shown, naming
/// its layers. Nothing when no layer carries one. At the
/// top rather than inside each element, since a shape is written as several
/// elements and a wrapper `<g>` would come back as a group.
fn credits_metadata(out: &mut String, doc: &Document, origins: &[NodeId]) {
    let listed = mastik_core::credit::credits_in(doc, origins);
    if listed.is_empty() {
        return;
    }
    out.push_str("  <metadata>\n");
    out.push_str("    <credits xmlns=\"https://github.com/fadion/mastik/credits\">\n");
    for l in &listed {
        let c = &l.credit;
        let layers: Vec<&str> = l
            .layers
            .iter()
            .filter_map(|id| doc.get(*id).map(Node::name))
            .collect();
        let mut attrs = format!(
            r#" layers="{}" licence="{}""#,
            escape_xml(&layers.join(", ")),
            escape_xml(&c.licence),
        );
        for (name, url) in [
            ("source", &c.source_url),
            ("author", &c.author_url),
            ("licence-url", &c.licence_url),
        ] {
            if !url.is_empty() {
                let _ = write!(attrs, r#" {name}="{}""#, escape_xml(url));
            }
        }
        let _ = writeln!(out, "      <credit{attrs}>{}</credit>", escape_xml(&c.text));
    }
    out.push_str("    </credits>\n");
    out.push_str("  </metadata>\n");
}

/// Unused now that gradients resolve to defs, but kept as the single place a
/// brush collapses to one colour if a future consumer needs it.
#[allow(dead_code)]
fn brush_color(brush: &Brush) -> Color {
    match brush {
        Brush::Solid(c) => *c,
        _ => Color::from_rgba8(128, 128, 128, 255),
    }
}

#[cfg(test)]
mod credit_tests {
    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::{IdSource, Operation, Transaction};

    /// Code export's inline pictures carry no `<credits>` (the page's comment
    /// does), while an export spec's file keeps them.
    /// flip: `credits: true` in `svg_at_zero` → fails at the first assertion.
    #[test]
    fn inline_pictures_leave_the_credits_to_the_page() {
        let mut ids = IdSource::new(0xC4ED);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let page = doc.first_page();
        let id = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: page,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetCredit {
                id,
                credit: Some(Box::new(mastik_core::Credit {
                    kind: mastik_core::CreditKind::Icon,
                    text: "Icons by Font Awesome, CC BY 4.0".into(),
                    author: "Font Awesome".into(),
                    author_url: String::new(),
                    provider: "Font Awesome Free".into(),
                    provider_url: String::new(),
                    source_url: String::new(),
                    licence: "CC BY 4.0".into(),
                    licence_url: String::new(),
                    required: true,
                    inserted: String::new(),
                })),
            },
        ]))
        .unwrap();
        let res = Resolved::rebuild(&doc);
        let inline = svg_at_zero(
            &doc,
            &res,
            &[id],
            Default::default(),
            ExportText::Live,
            Vec::new(),
        );
        assert!(!inline.svg.contains("<credits"), "{}", inline.svg);
        let spec = ExportSpec::new(
            mastik_core::ExportFormat::Svg,
            mastik_core::ExportScale::Times(1.0),
        );
        assert!(svg_spec(&doc, &res, id, &spec).svg.contains("<credits"));
    }

    /// A control character in network credit text is dropped, so the file parses;
    /// tab, LF and CR are legal XML and stay.
    /// flip: `escape_xml` without its control arm → fails at the parse.
    #[test]
    fn control_characters_never_reach_the_file() {
        assert_eq!(escape_xml("a\u{1}b\u{b}c\u{fffe}"), "abc");
        assert_eq!(escape_xml("a\tb\nc\r"), "a\tb\nc\r");
        let xml = format!("<credit>{}</credit>", escape_xml("“Sunset\u{1b}” by Ana"));
        assert!(roxmltree::Document::parse(&xml).is_ok(), "{xml}");
    }
}

#[cfg(test)]
mod spiral_tests {
    use super::*;
    use mastik_core::kurbo::{PathEl, Size};
    use mastik_core::{IdSource, Operation, Transaction, item::keyed_by_position};

    /// A spiral and its id, stroked `width` wide, filled when `filled`.
    fn spiral(width: f64, filled: bool) -> (Document, Resolved, NodeId) {
        let mut ids = IdSource::new(0x5917);
        let mut doc = Document::new(ids.mint());
        let page = doc.first_page();
        let id = ids.mint();
        let mut ops = vec![
            Operation::CreateNode {
                id,
                parent: page,
                index: 0,
                kind: NodeKind::Spiral {
                    size: Size::new(100.0, 100.0),
                    turns: 3.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetStrokes {
                id,
                strokes: keyed_by_position([Stroke {
                    brush: Brush::Solid(Color::BLACK).into(),
                    width,
                    ..Default::default()
                }]),
            },
        ];
        if filled {
            ops.push(Operation::SetFills {
                id,
                fills: keyed_by_position([mastik_core::Fill {
                    brush: Brush::Solid(Color::WHITE).into(),
                    visible: true,
                }]),
            });
        }
        doc.apply(&Transaction(ops)).unwrap();
        let res = Resolved::rebuild(&doc);
        (doc, res, id)
    }

    fn first_point(p: &BezPath) -> mastik_core::kurbo::Point {
        match p.elements()[0] {
            PathEl::MoveTo(p) => p,
            _ => panic!("a path starts with a move"),
        }
    }

    /// Stroked thicker than its innermost bend, an unfilled spiral is written from
    /// the cut, as render and SVG lay it; filled, it keeps its path and says the
    /// stroke runs from the centre.
    /// flip: `spiral_for_one_path` answering the path unchanged → fails at "cut".
    #[test]
    fn a_thick_spiral_is_written_from_its_cut() {
        let (doc, res, id) = spiral(12.0, false);
        let kind = doc.get(id).unwrap().kind().clone();
        let whole = res.local_path(&doc, id).unwrap();
        let (path, spike) = spiral_for_one_path(&doc, &res, id, &kind, whole.clone());
        assert!(!spike);
        assert_ne!(first_point(&path), first_point(&whole), "cut");

        let (doc, res, id) = spiral(12.0, true);
        let whole = res.local_path(&doc, id).unwrap();
        let (path, spike) = spiral_for_one_path(&doc, &res, id, &kind, whole.clone());
        assert!(spike, "reported");
        assert_eq!(first_point(&path), first_point(&whole));
    }
}
