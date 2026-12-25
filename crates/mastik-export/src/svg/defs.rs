//! The `<defs>` pass: what each layer's paint, rail and effects need defined
//! before the elements name them, and the ids they are named by.

use super::*;

impl Defs {
    /// The stretch stroke `index` of `id` is laid along: the whole outline when
    /// its trim is written as a dash pattern ([`Self::trims`]), else its trim.
    pub(super) fn trim_of(&self, id: NodeId, index: usize, s: &Stroke) -> mastik_core::Trim {
        match self.trims.contains(&(id, index)) {
            true => mastik_core::Trim::FULL,
            false => s.trim,
        }
    }

    /// What a timeline plays on `node`, outside a pattern's tiles, which are
    /// drawn still.
    pub(super) fn moving(&self, node: NodeId) -> Option<&crate::svg::motion::Layer> {
        self.motion
            .layer(node)
            .filter(|_| self.fx_scope.borrow().is_empty())
    }

    /// The id of `node`'s effect filter in the current [`Self::fx_scope`].
    pub(super) fn fx_id(&self, node: NodeId) -> String {
        format!("{}{}", effect_id(node), self.fx_scope.borrow())
    }
}

/// A def's id: a `String` whose equality is counted in tests. Blind spot: a
/// comparison spelled on the inner `String` (`e.0 == id.0`) goes uncounted.
#[derive(Clone, Eq)]
pub(super) struct DefKey(String);

/// Hashes the inner `String` as `str` does, which makes the `Borrow<str>` lookup
/// in [`Defs::has`] sound.
impl std::hash::Hash for DefKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl PartialEq for DefKey {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(test)]
        DEF_KEY_COMPARISONS.with(|c| c.set(c.get() + 1));
        self.0 == other.0
    }
}

impl std::borrow::Borrow<str> for DefKey {
    fn borrow(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
thread_local! {
    /// How many times two `DefKey`s have been compared on this thread. Plain
    /// backticks: this item is `cfg(test)`.
    static DEF_KEY_COMPARISONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Defs {
    /// The frames of `id`, when it is a GIF that moves.
    pub(super) fn motion(
        &mut self,
        id: &mastik_core::ImageId,
        entry: &mastik_core::ImageEntry,
    ) -> Option<std::sync::Arc<mastik_render::images::Motion>> {
        self.moving
            .entry(id.clone())
            .or_insert_with(|| {
                let bytes = entry.bytes()?;
                mastik_render::images::decode_frames(bytes, entry.format).map(std::sync::Arc::new)
            })
            .clone()
    }

    pub(super) fn add(&mut self, id: String, body: String) {
        let id = DefKey(id);
        if self.seen.insert(id.clone()) {
            self.entries.push((id, body));
        }
    }

    /// Reserve a pattern def named `id`, its body written later by
    /// [`fill_patterns`]. False when the name was already taken.
    pub(super) fn add_pattern(
        &mut self,
        id: String,
        p: &mastik_core::pattern::PatternPaint,
    ) -> bool {
        let before = self.entries.len();
        self.add(id, String::new());
        let added = self.entries.len() > before;
        if added {
            self.tiled.push((before, p.clone(), self.tiling.clone()));
        }
        added
    }

    /// Whether a def of this name was collected; [`paint_attr`] asks before
    /// writing a `url(#…)` for an image.
    pub(super) fn has(&self, id: &str) -> bool {
        self.seen.contains(id)
    }

    pub(super) fn emit(&self, out: &mut String) {
        if self.entries.is_empty() {
            return;
        }
        out.push_str("  <defs>\n");
        for (_, body) in &self.entries {
            out.push_str(body);
        }
        out.push_str("  </defs>\n");
    }
}

/// Stable per-node, per-slot pattern fill id (`pat-<node>-fill-0`).
pub(super) fn pattern_id(node: NodeId, slot: &str) -> String {
    format!("pat-{}-{slot}", node.to_wire().replace(':', "_"))
}

/// Write every reserved pattern def's body: one tile of its source, drawn by
/// [`emit_node`] as the rest of the file is, in a `<pattern>` laid on the
/// filled layer's own space. Offset rows take a tile two rows tall. A tile holds
/// every neighbour whose ink reaches into it, as the canvas draws them whole.
/// A body is collected under the sources that reserved it, and a def a body
/// reserves is written in a round of its own, so no `url(#pat-…)` names a
/// pattern the file lacks.
pub(super) fn fill_patterns(doc: &Document, res: &Resolved, defs: &mut Defs, report: &mut Report) {
    loop {
        let tiled = std::mem::take(&mut defs.tiled);
        if tiled.is_empty() {
            return;
        }
        fill_pattern_round(doc, res, defs, report, &tiled);
    }
}

/// [`fill_patterns`]' bodies for the defs `tiled` reserved.
pub(super) fn fill_pattern_round(
    doc: &Document,
    res: &Resolved,
    defs: &mut Defs,
    report: &mut Report,
    tiled: &[(usize, mastik_core::pattern::PatternPaint, Vec<NodeId>)],
) {
    let mut bodies = Vec::with_capacity(tiled.len());
    for (entry, p, chain) in tiled {
        let Some(source_box) = mastik_core::pattern::tile_box(doc, res, p.source) else {
            bodies.push((*entry, String::new()));
            continue;
        };
        let size = source_box.size() * p.scale;
        let step = p.step(size);
        let height = match p.layout {
            mastik_core::pattern::PatternLayout::Grid => step.y,
            mastik_core::pattern::PatternLayout::OffsetRows { .. } => step.y * 2.0,
        };
        // An SVG tile is cut at its edges, where the canvas draws each tile
        // whole: every tile whose ink lands in this one (a shadow, an outside
        // stroke, a negative gap's overlap) is laid in it, in the canvas's order.
        let reach = mastik_core::pattern::ink_reach(res, p.source, source_box);
        let cell = mastik_core::kurbo::Rect::new(0.0, 0.0, step.x, height);
        let at_zero = mastik_core::pattern::PatternPaint {
            origin: mastik_core::kurbo::Point::ORIGIN,
            ..p.clone()
        };
        let places = at_zero
            .places(source_box.size(), reach, cell)
            .unwrap_or_else(|| {
                report.approximate("a pattern whose tiles reach past their step, cut at each tile");
                vec![mastik_core::kurbo::Point::ORIGIN]
            });
        let parent = origin_outer(doc, res, p.source);
        let mut inner = String::new();
        defs.shown_anyway.set(Some(p.source));
        let pattern = defs.entries[*entry].0.0.clone();
        for (k, at) in places.into_iter().enumerate() {
            let onto = p.tile_map(source_box, at) * parent;
            // The source's filters again, with their regions where this tile is.
            *defs.fx_scope.borrow_mut() = format!("-{pattern}-{k}");
            let outer = std::mem::replace(&mut defs.tiling, chain.clone());
            defs.tiling.push(p.source);
            collect_defs(doc, res, p.source, onto, defs);
            defs.tiling = outer;
            emit_node(&mut inner, doc, res, p.source, onto, defs, 3, report);
        }
        defs.fx_scope.borrow_mut().clear();
        defs.shown_anyway.set(None);
        let name = &defs.entries[*entry].0.0;
        let body = format!(
            "    <pattern id=\"{name}\" patternUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" \
             width=\"{}\" height=\"{}\">\n{inner}    </pattern>\n",
            fmt(p.origin.x),
            fmt(p.origin.y),
            fmt(step.x),
            fmt(height),
        );
        bodies.push((*entry, body));
    }
    for (entry, body) in bodies {
        defs.entries[entry].1 = body;
    }
}

/// Stable per-node, per-slot gradient id (`grad-<node>-fill-0`); the slot always
/// carries the paint's index.
pub(super) fn gradient_id(node: NodeId, slot: &str) -> String {
    format!("grad-{}-{slot}", node.to_wire().replace(':', "_"))
}

/// Stable per-node, per-slot pattern id (`img-<node>-fill-0`), spelled like
/// [`gradient_id`].
pub(super) fn image_id(node: NodeId, slot: &str) -> String {
    format!("img-{}-{slot}", node.to_wire().replace(':', "_"))
}

/// The letterbox clip's id, for the one framing that needs one.
pub(super) fn image_clip_id(node: NodeId, slot: &str) -> String {
    format!("ic-{}-{slot}", node.to_wire().replace(':', "_"))
}

/// The adjustment filter's id, for a picture that carries one.
pub(super) fn adjust_id(node: NodeId, slot: &str) -> String {
    format!("adj-{}-{slot}", node.to_wire().replace(':', "_"))
}

/// The payload's id — keyed by the picture, so N shapes sharing a photograph write
/// one base64 copy. Sanitised, since a non-XML-name id would make the picture
/// silently not draw.
pub(super) fn payload_id(image: &mastik_core::ImageId) -> String {
    let safe: String = image
        .0
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("pix-{safe}")
}

/// Stable per-node id for a text node's rail (`rail-<node>`); no slot, because a
/// text node has exactly one rail (`NodeKind::Text::on_path`).
pub(super) fn rail_id(node: NodeId) -> String {
    format!("rail-{}", node.to_wire().replace(':', "_"))
}

pub(super) fn collect_defs(
    doc: &Document,
    res: &Resolved,
    id: NodeId,
    outer: Affine,
    defs: &mut Defs,
) {
    let Some(node) = doc.get(id) else { return };
    // The same composition `emit_node` makes, so region and element share a space.
    let place = placed(doc, res, node, outer);
    // As drawn: a bound effect number takes its variable's value, and a ramp's
    // ends are on the layer's box in its own space.
    let effects = doc.resolved_effects(id, node.effects());
    let ramped = effects.iter().any(|e| e.kind.ramp().is_some());
    let effects = match ramped
        .then(|| mastik_core::query::local_box(doc, res, id))
        .flatten()
    {
        Some(b) => mastik_core::effect::ramps_on_box(effects, b),
        None => effects,
    };
    // A noise's or texture's filter is written in the layer's own space
    // (`emit_node`), and `ink_in` under the identity is that space.
    let space = match place.own_space {
        true => Affine::IDENTITY,
        false => place.transform,
    };
    // A pattern's source collected from the layer tiling it is under no tile's
    // scope and not where its own drawing sits: its tiles collect their
    // filters again in `fill_patterns`, and its own drawing in the walk that
    // reaches it, so a filter here would be the wrong region kept under the
    // name the right one needs.
    let unplaced = !defs.tiling.is_empty() && defs.fx_scope.borrow().is_empty();
    if !unplaced
        && mastik_render::effects::any_ink(&effects)
        && let Some(region) = effect_region(res, id, space, &effects)
    {
        let name = defs.fx_id(id);
        let body = effect_def(&name, &effects, region, space);
        defs.add(name, body);
    }
    // A rail is a def because `<textPath>` can name nothing else; it is in the
    // text node's own space, as the referencing element carries the transform.
    // Outlined glyphs are already bent and name none.
    if let NodeKind::Text {
        on_path: Some(rail),
        on_path_flip,
        ..
    } = node.kind()
        && defs.text == ExportText::Live
    {
        // A flip is a reversed rail, not SVG 2's unevenly implemented
        // `side="right"`: our flip *is* traversing backwards (`PathWarp::flip`).
        let d = if *on_path_flip {
            path_d(&rail.reverse_subpaths())
        } else {
            path_d(rail)
        };
        defs.add(
            rail_id(id),
            format!(
                "    <path id=\"{name}\" d=\"{d}\" fill=\"none\"/>\n",
                name = rail_id(id),
            ),
        );
    }
    // `pad` is how far the slot's ink reaches past the shape's box: a stroke's
    // outer half or whole width, further at a mitred corner or a head.
    let mut consider = |brush: &Brush, slot: &str, pad: f64| {
        match brush {
            Brush::Gradient(g) => {
                let name = gradient_id(id, slot);
                // Only a sweep needs the shape's box, and finding it costs an
                // outline walk; `Linear` and `Radial` carry their own geometry.
                let frame = matches!(g.gradient.kind, GradientKind::Sweep(_))
                    .then(|| paint_frame(node, res, id))
                    .flatten()
                    .map(|f| f.inflate(pad, pad));
                let stops: Vec<Option<String>> = match defs.moving(id) {
                    Some(m) => (0..g.gradient.stops.len())
                        .map(|i| m.stop_attrs(slot, i))
                        .collect(),
                    None => Vec::new(),
                };
                let body = gradient_def(&name, g, frame, &stops);
                defs.add(name, body);
            }
            // A `<pattern>`, only when the table can answer; otherwise no def
            // (never a dangling `url(#…)`) and `emit_missing` draws a placeholder.
            Brush::Image(img) => {
                if let (Some(entry), Some(f)) = (
                    doc.image(&img.image.id),
                    framing_of(doc, node, res, id, brush),
                ) {
                    let motion = defs.motion(&img.image.id, entry);
                    // Adjustments are a `<filter>` def; a neutral picture has none,
                    // and a moving one takes none, as on the canvas.
                    let moves = motion.is_some() || entry.format.is_video();
                    let filter = img.image.adjust.pipeline().filter(|_| !moves);
                    let filter = filter.map(|p| {
                        let name = adjust_id(id, slot);
                        defs.add(name.clone(), adjust_def(&name, &p));
                        name
                    });
                    // `Defs::add` dedupes, so the payload is a no-op after the first node.
                    let link = defs.linked.get(&link_key(&img.image, entry)).cloned();
                    let video = entry.format.is_video() && link.is_none();
                    let payload = match motion.filter(|_| link.is_none()) {
                        // A video is its poster too, decoded at its moment.
                        _ if video => {
                            let ms = (img.image.poster * 1000.0).round();
                            let payload = format!("{}-t{ms}", payload_id(&img.image.id));
                            if !defs.has(&payload) {
                                let body = video_payload_def(&payload, entry, img.image.poster);
                                defs.add(payload.clone(), body);
                                defs.stilled = true;
                            }
                            payload
                        }
                        // A moving picture is its poster, as a PNG: the GIF itself
                        // would animate in a browser and stand still in a PDF.
                        Some(m) => {
                            let frame = m.index_at(img.image.poster);
                            let payload = format!("{}-f{frame}", payload_id(&img.image.id));
                            if !defs.has(&payload) {
                                let body = poster_payload_def(&payload, &m, frame);
                                defs.add(payload.clone(), body);
                                defs.stilled = true;
                            }
                            payload
                        }
                        // A linked video links one file per poster.
                        None if entry.format.is_video() => {
                            let ms = (img.image.poster * 1000.0).round();
                            let payload = format!("{}-t{ms}", payload_id(&img.image.id));
                            defs.add(payload.clone(), image_payload_def(&payload, entry, link));
                            payload
                        }
                        None => {
                            let payload = payload_id(&img.image.id);
                            defs.add(payload.clone(), image_payload_def(&payload, entry, link));
                            payload
                        }
                    };
                    let name = image_id(id, slot);
                    let body = image_def(
                        &name,
                        &payload,
                        entry,
                        f.transform,
                        img.sampler.alpha,
                        filter.as_deref(),
                    );
                    defs.add(name, body);
                }
            }
            // A `<pattern>` holding the source's own drawing, its body written
            // once every def is known; the source's own defs join this pass.
            // A source that is gone or that reaches itself has no def.
            Brush::Pattern(p) => {
                let tiles = mastik_core::pattern::tile_box(doc, res, p.source).is_some();
                if tiles
                    && !defs.tiling.contains(&p.source)
                    && defs.tiling.len() < 4
                    && defs.add_pattern(pattern_id(id, slot), p)
                {
                    defs.tiling.push(p.source);
                    collect_defs(doc, res, p.source, origin_outer(doc, res, p.source), defs);
                    defs.tiling.pop();
                }
            }
            // The mesh's picture, as an image fill's `<pattern>` over the frame
            // grown by a stroke's outer reach.
            Brush::Mesh(m) => {
                if let Some(frame) = paint_frame(node, res, id) {
                    let name = image_id(id, slot);
                    let body = mesh_def(&name, m, frame, pad);
                    defs.add(name, body);
                }
            }
            Brush::Solid(_) => {}
        }
    };
    // As drawn: gradients on the box layout gives the layer.
    let Some(paint) = mastik_core::paint_box::node_paint(doc, res, id) else {
        return;
    };
    for (i, f) in visible_fills(&paint) {
        consider(f.brush.drawn(), &format!("fill-{i}"), 0.0);
    }
    for (i, s) in visible_strokes(&paint) {
        let outer = match s.align {
            StrokeAlign::Inside => 0.0,
            StrokeAlign::Center => s.width / 2.0,
            StrokeAlign::Outside => s.width,
        };
        let corner = match s.join {
            mastik_core::kurbo::Join::Miter => s.miter_limit.max(1.0),
            _ => 1.0,
        };
        let head = match s.markers().is_none() {
            true => 0.0,
            false => 3.0 * s.marker_size * s.width,
        };
        let pad = (outer * corner).max(head);
        consider(
            s.brush.drawn(),
            &format!("stroke-{i}"),
            if pad.is_finite() { pad } else { 0.0 },
        );
    }
    // Identity for children: the node's own `<g transform>` establishes their
    // space, as in `emit_node`'s recursion.
    for child in node.children() {
        collect_defs(doc, res, *child, Affine::IDENTITY, defs);
    }
}

/// The box an image fill is framed in, as in `scene`. For text it is the
/// layout's box; [`outline`] here would silently frame to the ink.
pub(super) fn paint_frame(node: &Node, res: &Resolved, id: NodeId) -> Option<Rect> {
    match res.used_kind_of(node) {
        NodeKind::Artboard { size, .. } => Some(Rect::new(0.0, 0.0, size.width, size.height)),
        NodeKind::Text { .. } => res.text_layout(id).map(|l| l.bounds()),
        _ => outline(node, res, id).map(|p| p.bounding_box()),
    }
}

/// How an image `brush` sits in this node's frame; [`None`] for anything else, a
/// missing entry or no frame. Mirrors `scene::framing_of`, taking the intrinsic
/// size from the document's table so nothing need be decoded.
pub(super) fn framing_of(
    doc: &Document,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    brush: &Brush,
) -> Option<Framing> {
    let Brush::Image(img) = brush else {
        return None;
    };
    let entry = doc.image(&img.image.id)?;
    let frame = paint_frame(node, res, id)?;
    Some(img.image.framing(frame, entry.width, entry.height))
}

/// Whether an image `brush` leaves part of the frame to its pad extend — a crop
/// outside `0..1`, which the canvas fills with the edge pixels and a `<pattern>`
/// with the next repeat. Fit's letterbox is clipped instead, so it does not count.
pub(super) fn crops_past_picture(
    doc: &Document,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    brush: &Brush,
) -> bool {
    let Some(f) = framing_of(doc, node, res, id, brush) else {
        return false;
    };
    let (Brush::Image(img), Some(frame)) = (brush, paint_frame(node, res, id)) else {
        return false;
    };
    let Some(entry) = doc.image(&img.image.id) else {
        return false;
    };
    if f.extend != Extend::Pad || f.clip.is_some() {
        return false;
    }
    let source = Rect::new(0.0, 0.0, f64::from(entry.width), f64::from(entry.height));
    let picture = f.transform.transform_rect_bbox(source);
    let tol = 1e-6;
    picture.x0 > frame.x0 + tol
        || picture.y0 > frame.y0 + tol
        || picture.x1 < frame.x1 - tol
        || picture.y1 < frame.y1 - tol
}

/// One image definition: a `<pattern>` in the node's own local space, wrapping
/// the encoded original as an `<image>`.
///
/// The tile is the intrinsic pixel box [`mastik_core::ImageRef::framing`] maps
/// *from*, so the whole framing is the one `patternTransform`. A pattern tiles
/// where the canvas pads, which differs only for a hand-edited crop outside
/// `0..1` ([`crops_past_picture`] reports it); Fit's letterbox is cut by
/// [`with_image_clip`].
///
/// `alpha` is the sampler's (§5.5a); `filter` is an [`adjust_def`] id. Both are
/// the node's, so they sit on the `<use>` of the shared `<image>`
/// ([`payload_id`]), with no `width`/`height` (inert there).
pub(super) fn image_def(
    name: &str,
    payload: &str,
    entry: &mastik_core::ImageEntry,
    transform: Affine,
    alpha: f32,
    filter: Option<&str>,
) -> String {
    format!(
        "    <pattern id=\"{name}\" patternUnits=\"userSpaceOnUse\" \
         width=\"{w}\" height=\"{h}\"{t}>\n      \
         <use href=\"#{payload}\"{op}{f}/>\n    </pattern>\n",
        w = entry.width,
        h = entry.height,
        t = matrix_attr("patternTransform", transform),
        op = opacity_attr(alpha),
        f = filter.map_or(String::new(), |id| format!(r#" filter="url(#{id})""#)),
    )
}

/// A mesh's definition: its picture ([`crate::mesh::padded_data_url`]) in a
/// one-unit `<pattern>` stretched over the frame grown by `pad`, faded by the
/// mesh's opacity. An SVG pattern tiles where the canvas pads, so a stroke's
/// ink past the frame is given the edge colours rather than the far side's.
pub(super) fn mesh_def(
    name: &str,
    m: &mastik_core::mesh::MeshGradient,
    frame: Rect,
    pad: f64,
) -> String {
    let (href, covered) = crate::mesh::padded_data_url(m, frame, pad);
    format!(
        "    <pattern id=\"{name}\" patternUnits=\"userSpaceOnUse\" \
         width=\"1\" height=\"1\"{t}>\n      \
         <image href=\"{href}\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" \
         preserveAspectRatio=\"none\"{op}/>\n    </pattern>\n",
        t = matrix_attr(
            "patternTransform",
            mastik_core::mesh::framing(covered).transform
        ),
        op = opacity_attr(m.opacity),
    )
}

/// The encoded picture itself, written once per distinct [`mastik_core::ImageId`];
/// the per-node difference stays in the `<pattern>`'s `patternTransform`. `link`
/// is a path to write in place of the picture.
pub(super) fn image_payload_def(
    name: &str,
    entry: &mastik_core::ImageEntry,
    link: Option<String>,
) -> String {
    format!(
        "    <image id=\"{name}\" href=\"{href}\" x=\"0\" y=\"0\" \
         width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\"/>\n",
        w = entry.width,
        h = entry.height,
        href = escape_xml(&link.unwrap_or_else(|| entry.href())),
    )
}

/// What the report says of a moving picture, which a still file shows at its
/// poster.
pub const STILLED: &str = "a moving picture, written as its poster frame";

/// One frame of a moving picture as an embedded PNG, at the picture's size, so
/// the `<pattern>` round it is the one a still would have.
pub(super) fn poster_payload_def(
    name: &str,
    m: &mastik_render::images::Motion,
    frame: usize,
) -> String {
    use base64::Engine as _;
    let href = m.frame(frame).map_or_else(String::new, |f| {
        let png = crate::png::encode_rgba8(f.data.data(), f.width, f.height);
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        format!("data:image/png;base64,{b64}")
    });
    let (w, h) = m.frame(frame).map_or((0, 0), |f| (f.width, f.height));
    format!(
        "    <image id=\"{name}\" href=\"{href}\" x=\"0\" y=\"0\" \
         width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\"/>\n",
    )
}

/// A video's frame at `poster` seconds as an embedded PNG at the video's size;
/// a video that will not decode writes an empty image, drawing nothing.
pub(super) fn video_payload_def(
    name: &str,
    entry: &mastik_core::ImageEntry,
    poster: f64,
) -> String {
    use base64::Engine as _;
    let still = entry
        .bytes()
        .and_then(|b| crate::media::clip::poster(b, poster).ok());
    let href = still.map_or_else(String::new, |p| {
        let (w, h) = p.dimensions();
        let png = crate::png::encode_rgba8(p.as_raw(), w, h);
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        format!("data:image/png;base64,{b64}")
    });
    format!(
        "    <image id=\"{name}\" href=\"{href}\" x=\"0\" y=\"0\" \
         width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\"/>\n",
        w = entry.width,
        h = entry.height,
    )
}

/// A picture's adjustments as a `<filter>`: a colour matrix, then a tone curve.
///
/// Writes what `ImageAdjust::pipeline` says (§5.5a). Load-bearing: `sRGB`
/// interpolation (the linear default mismatches the canvas) and a region of the
/// element's own box (the default would bleed into neighbouring tiles).
pub(super) fn adjust_def(name: &str, p: &mastik_core::AdjustPipeline) -> String {
    let mut out = format!(
        "    <filter id=\"{name}\" color-interpolation-filters=\"sRGB\" \
         x=\"0\" y=\"0\" width=\"1\" height=\"1\">\n",
    );
    if let Some(m) = &p.matrix {
        let values = m
            .iter()
            .map(|v| fmt_unit(*v as f64))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(
            out,
            "      <feColorMatrix type=\"matrix\" values=\"{values}\"/>"
        );
    }
    if let Some(c) = &p.curve {
        out.push_str("      <feComponentTransfer>\n");
        // A table per channel and no `feFuncA`: on alpha, a shadow lift would
        // turn a soft edge opaque.
        for (ch, values) in ["R", "G", "B"].into_iter().zip(c) {
            let table = values
                .iter()
                .map(|v| fmt_unit(*v as f64))
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(
                out,
                "        <feFunc{ch} type=\"table\" tableValues=\"{table}\"/>"
            );
        }
        out.push_str("      </feComponentTransfer>\n");
    }
    out.push_str("    </filter>\n");
    out
}

/// The radius a sweep's wedges ([`sweep_def`]) must reach: far enough from
/// `center` that the last stop reaches every corner of `frame` (the largest of the
/// four corner distances, since half the diagonal is wrong off-centre).
///
/// In the gradient's own space: the box is pulled back through the brush
/// transform, as `cx`/`cy`/`r` are read before `gradientTransform`. [`None`] for a
/// singular or non-finite transform.
pub(super) fn sweep_radius(
    center: mastik_core::kurbo::Point,
    frame: Option<Rect>,
    xform: Affine,
) -> Option<f64> {
    let frame = frame?;
    if !mastik_core::build::affine_is_invertible(xform) {
        return None;
    }
    let inv = xform.inverse();
    let r = [
        (frame.x0, frame.y0),
        (frame.x1, frame.y0),
        (frame.x0, frame.y1),
        (frame.x1, frame.y1),
    ]
    .into_iter()
    .map(|(x, y)| (inv * mastik_core::kurbo::Point::new(x, y)).distance(center))
    .fold(0.0_f64, f64::max);
    (r.is_finite() && r > 0.0).then_some(r)
}

/// One gradient definition, in the node's local space. `frame` is the shape's own
/// box there, read only by the sweep arm (a sweep has no radius); [`None`] where
/// nothing paints.
pub(super) fn gradient_def(
    name: &str,
    brush: &mastik_core::GradientBrush,
    frame: Option<Rect>,
    // What each stop wears for an animated file's keyed colour, by place.
    keyed: &[Option<String>],
) -> String {
    let g = &brush.gradient;
    // `gradientTransform` is how an elliptical radial gradient is spelled: the
    // squash lives on the brush. Identity is written as nothing, its default.
    let xform = if brush.transform == mastik_core::kurbo::Affine::IDENTITY {
        String::new()
    } else {
        let [a, b, c, d, e, f] = fmt_matrix(brush.transform);
        format!(r#" gradientTransform="matrix({a} {b} {c} {d} {e} {f})""#)
    };
    // Nothing clamps a descending ramp on load; the canvas clamps via
    // `color::brush_to_backend`, so clamp here too or a browser draws a flat fill.
    let ramp = ramp_of(g);
    let stops: String = ramp
        .stops
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let c = s.color.to_alpha_color::<mastik_core::peniko::color::Srgb>();
            let rgba = c.to_rgba8();
            format!(
                "      <stop offset=\"{}\" stop-color=\"#{:02x}{:02x}{:02x}\"{}{}/>\n",
                fmt_unit(s.offset as f64),
                rgba.r,
                rgba.g,
                rgba.b,
                alpha_attr("stop-opacity", rgba.a),
                keyed.get(i).and_then(Option::as_deref).unwrap_or(""),
            )
        })
        .collect();

    // `extend` is `spreadMethod`; dropping it would silently turn a reflected sheen
    // (read in by `svg_in`) into a flat band.
    let spread = match g.extend {
        Extend::Reflect => r#" spreadMethod="reflect""#,
        Extend::Repeat => r#" spreadMethod="repeat""#,
        Extend::Pad => "",
    };

    match &g.kind {
        GradientKind::Linear(p) => format!(
            "    <linearGradient id=\"{name}\" gradientUnits=\"userSpaceOnUse\"{spread}{xform} x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">\n{stops}    </linearGradient>\n",
            fmt(p.start.x),
            fmt(p.start.y),
            fmt(p.end.x),
            fmt(p.end.y),
        ),
        GradientKind::Radial(p) => format!(
            "    <radialGradient id=\"{name}\" gradientUnits=\"userSpaceOnUse\"{spread}{xform} cx=\"{}\" cy=\"{}\" r=\"{}\" fx=\"{}\" fy=\"{}\">\n{stops}    </radialGradient>\n",
            fmt(p.end_center.x),
            fmt(p.end_center.y),
            // Held at 0 as the backends hold it: a negative `r` is an SVG error.
            fmt(p.end_radius.max(0.0) as f64),
            fmt(p.start_center.x),
            fmt(p.start_center.y),
        ),
        GradientKind::Sweep(p) => sweep_def(name, brush, &ramp, p, frame),
    }
}

/// `g` as the stops SVG draws it by. SVG 1.1 mixes in sRGB, colour and opacity apart,
/// so an Oklab ramp goes as the dense stops that draw it, as the canvas does, and so
/// does a span the canvas mixes premultiplied while both change ([`straight_stops`]).
/// A sweep keeps the canvas's own mix, which [`sweep_def`] works out per wedge.
pub(super) fn ramp_of(g: &mastik_core::peniko::Gradient) -> mastik_core::peniko::Gradient {
    use mastik_core::peniko::InterpolationAlphaSpace;
    let mut ramp = g.clone();
    mastik_core::image::mix_in_srgb(&mut ramp);
    if ramp.interpolation_alpha_space == InterpolationAlphaSpace::Premultiplied
        && !matches!(ramp.kind, GradientKind::Sweep(_))
    {
        ramp.stops = straight_stops(&ramp.stops).as_slice().into();
    }
    ramp
}

/// How far a straight mix may stray from the premultiplied one, on a premultiplied
/// channel, before its span is halved: half an 8-bit level.
const STRAIGHT_TOLERANCE: f32 = 0.5 / 255.0;

/// How many times [`straight_stops`] may halve one span.
const STRAIGHT_MAX_DEPTH: u32 = 6;

/// sRGB `stops` that mixed straight (colour and opacity apart) draw what `stops` draw
/// mixed premultiplied. The two agree on a span that keeps its colour or its opacity,
/// so only one that changes both gains stops.
///
/// A fully transparent end has no colour of its own premultiplied: it takes the other
/// end's, which is exact, and a stop transparent between two colours is written twice.
fn straight_stops(stops: &[mastik_core::peniko::ColorStop]) -> Vec<mastik_core::peniko::ColorStop> {
    use mastik_core::peniko::color::{AlphaColor, Srgb};
    use mastik_core::peniko::{Color, ColorStop};
    let srgb = |s: &ColorStop| s.color.to_alpha_color::<Srgb>();
    let stop = |offset: f32, color: Color| ColorStop {
        offset,
        color: color.into(),
    };
    let mut out: Vec<ColorStop> = Vec::new();
    for pair in stops.windows(2) {
        let (a, b) = (srgb(&pair[0]), srgb(&pair[1]));
        let [from, to] = [(a, b), (b, a)].map(|(own, other)| {
            let [r, g, b, alpha] = own.components;
            match alpha > 0.0 {
                true => Color::new([r, g, b, alpha]),
                false => other.with_alpha(0.0),
            }
        });
        let start = stop(pair[0].offset, from);
        // The span before ends on this stop, in the same colour unless it is
        // transparent.
        if out.last() != Some(&start) {
            out.push(start);
        }
        let (p, q) = (from.premultiply().components, to.premultiply().components);
        let mix = |t: f32| -> [f32; 4] { std::array::from_fn(|k| p[k] + (q[k] - p[k]) * t) };
        let straight = |t: f32| -> Color {
            let [r, g, b, alpha] = mix(t);
            match alpha > 0.0 {
                true => AlphaColor::new([r / alpha, g / alpha, b / alpha, alpha]),
                false => from,
            }
        };
        let mut todo = vec![(0.0f32, 1.0f32, 0u32)];
        while let Some((t0, t1, depth)) = todo.pop() {
            let ends = [(t0, from), (t1, to)].map(|(t, end)| match t == 0.0 || t == 1.0 {
                true => end,
                false => straight(t),
            });
            let mid = f32::midpoint(t0, t1);
            // The two stray furthest about the middle of a piece.
            let (c, d) = (ends[0].components, ends[1].components);
            let halfway = std::array::from_fn(|k| f32::midpoint(c[k], d[k]));
            let drawn = Color::new(halfway).premultiply().components;
            let off = drawn
                .iter()
                .zip(mix(mid))
                .any(|(d, m)| (d - m).abs() > STRAIGHT_TOLERANCE);
            if off && depth < STRAIGHT_MAX_DEPTH && pair[1].offset > pair[0].offset {
                todo.push((mid, t1, depth + 1));
                todo.push((t0, mid, depth + 1));
            } else {
                // The far end's own offset, not one that rounds to beside it.
                let offset = match t1 == 1.0 {
                    true => pair[1].offset,
                    false => pair[0].offset + (pair[1].offset - pair[0].offset) * t1,
                };
                out.push(stop(offset, ends[1]));
            }
        }
    }
    match stops {
        [one] => vec![*one],
        _ => out,
    }
}

/// The widest turn one wedge of [`sweep_def`] spans, so the straight ramp across
/// each reads as the turn.
pub(super) const WEDGE_MAX: f64 = std::f64::consts::TAU / 72.0;

/// The least turn a wedge reaches under the next, so anti-aliased edges leave no
/// seam far out; [`WEDGE_UNDERLAY`] holds it near the centre.
pub(super) const WEDGE_OVERLAP: f64 = WEDGE_MAX / 8.0;

/// The least distance, in the gradient's units, a wedge reaches under the next
/// at any radius. A turn alone is under a pixel near the centre, where two edges'
/// partial coverages composite to less than opaque.
pub(super) const WEDGE_UNDERLAY: f64 = 1.0;

/// A sweep, which SVG 1.1 lacks, as a `<pattern>` of wedges round the centre,
/// each filled with a linear gradient from the colour at its first edge to the
/// colour at its last. Edges fall on every stop and on every turn the ramp
/// repeats, so hard stops stay hard. `ramp` is the gradient mixed into sRGB stops.
///
/// The wedges reach the farthest corner of `frame` ([`sweep_radius`]); with no box
/// or a singular transform nothing paints, so the `50` is unobservable.
pub(super) fn sweep_def(
    name: &str,
    brush: &mastik_core::GradientBrush,
    ramp: &mastik_core::peniko::Gradient,
    p: &mastik_core::peniko::SweepGradientPosition,
    frame: Option<Rect>,
) -> String {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let stops: Vec<(f64, [f32; 4])> = ramp
        .stops
        .iter()
        .map(|s| {
            let c = s.color.to_alpha_color::<mastik_core::peniko::color::Srgb>();
            (f64::from(s.offset), c.premultiply().components)
        })
        .collect();
    let span = f64::from(p.end_angle - p.start_angle);
    // The ramp parameter a turn `a` past the start reads, after `extend`.
    let t_at = |a: f64| {
        let t = if span > 1e-9 { a / span } else { 0.0 };
        match ramp.extend {
            Extend::Pad => t.clamp(0.0, 1.0),
            Extend::Repeat => t.rem_euclid(1.0),
            Extend::Reflect => 1.0 - (t.rem_euclid(2.0) - 1.0).abs(),
        }
    };
    // Premultiplied, as the renderers mix, between the stops either side of `t`.
    let colour = |t: f64| -> [f32; 4] {
        let Some(first) = stops.first() else {
            return [0.0; 4];
        };
        let last = stops[stops.len() - 1];
        if t <= first.0 {
            return first.1;
        }
        if t >= last.0 {
            return last.1;
        }
        let i = stops.windows(2).position(|w| t <= w[1].0).unwrap_or(0);
        let ((t0, c0), (t1, c1)) = (stops[i], stops[i + 1]);
        let u = if t1 > t0 {
            ((t - t0) / (t1 - t0)) as f32
        } else {
            1.0
        };
        std::array::from_fn(|k| c0[k] + (c1[k] - c0[k]) * u)
    };
    // Every turn a stop sits at, or the ramp ends or turns back at.
    let mut edges = vec![0.0, TAU];
    if span > 1e-9 {
        let mut k = 0.0;
        while k * span < TAU && edges.len() < 4096 {
            edges.extend(
                stops
                    .iter()
                    .map(|(o, _)| {
                        (k + if ramp.extend == Extend::Reflect && k % 2.0 == 1.0 {
                            1.0 - o
                        } else {
                            *o
                        }) * span
                    })
                    .filter(|a| *a > 0.0 && *a < TAU),
            );
            if ramp.extend == Extend::Pad {
                break;
            }
            k += 1.0;
        }
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut wedges = Vec::new();
    for w in edges.windows(2) {
        // Less a hair, so an f32 angle a rounding past a whole count adds no sliver.
        let pieces = ((w[1] - w[0]) / WEDGE_MAX - 1e-4).ceil().max(1.0);
        let step = (w[1] - w[0]) / pieces;
        wedges.extend(
            (0..pieces as usize).map(|i| (w[0] + step * i as f64, w[0] + step * (i + 1) as f64)),
        );
    }
    let r = sweep_radius(p.center, frame, brush.transform).unwrap_or(50.0);
    // At least `WEDGE_UNDERLAY` at the outer edge, as the band below holds it inside.
    let overlap = WEDGE_OVERLAP.max(WEDGE_UNDERLAY / r).min(WEDGE_MAX);
    // Far enough that a wedge's straight outer edge stays past the circle.
    let reach = r / ((WEDGE_MAX + overlap) / 2.0).cos() * 1.01;
    let (cx, cy, start) = (p.center.x, p.center.y, f64::from(p.start_angle));
    let towards = |a: f64, d: f64| (cx + d * (start + a).cos(), cy + d * (start + a).sin());
    let at = |a: f64| towards(a, reach);
    // Wedges overlap, so a translucent one would paint the overlap twice: then
    // the wedges are drawn opaque and the opacity comes from a luminance mask of
    // the same wedges in opaque greys, which overlap as harmlessly.
    let translucent = stops.iter().any(|(_, c)| c[3] < 1.0);
    let rgba = |c: [f32; 4]| {
        mastik_core::peniko::color::PremulColor::<mastik_core::peniko::color::Srgb>::new(c)
            .un_premultiply()
            .to_rgba8()
    };
    let stop = |offset: &str, c: [f32; 4]| {
        let c = rgba(c);
        let alpha = match translucent {
            true => String::new(),
            false => alpha_attr("stop-opacity", c.a),
        };
        format!(
            "      <stop offset=\"{offset}\" stop-color=\"#{:02x}{:02x}{:02x}\"{alpha}/>\n",
            c.r, c.g, c.b,
        )
    };
    let grey = |offset: &str, c: [f32; 4]| {
        let a = rgba(c).a;
        format!("      <stop offset=\"{offset}\" stop-color=\"#{a:02x}{a:02x}{a:02x}\"/>\n")
    };
    let mut out = String::new();
    let mut paths = String::new();
    let mut greys = String::new();
    // An edge's colour is read just inside the wedge, so a hard stop on it keeps
    // both its sides.
    const INSIDE: f64 = 1e-9;
    for (i, &(a0, a1)) in wedges.iter().enumerate() {
        let ((x0, y0), (x1, y1)) = (at(a0), at(a1));
        let _ = write!(
            out,
            "    <linearGradient id=\"{name}-w{i}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">\n{}{}    </linearGradient>\n",
            fmt(x0),
            fmt(y0),
            fmt(x1),
            fmt(y1),
            stop("0", colour(t_at(a0 + INSIDE))),
            stop("1", colour(t_at(a1 - INSIDE))),
        );
        if translucent {
            let _ = write!(
                out,
                "    <linearGradient id=\"{name}-a{i}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">\n{}{}    </linearGradient>\n",
                fmt(x0),
                fmt(y0),
                fmt(x1),
                fmt(y1),
                grey("0", colour(t_at(a0 + INSIDE))),
                grey("1", colour(t_at(a1 - INSIDE))),
            );
        }
        // Each wedge reaches under the next, but never past the seam, where it
        // would paint its colour over the start's. The first reaches back under
        // the last instead, which is painted over it, so the seam is covered too;
        // its gradient pads to its first colour there.
        let end = (a1 + overlap).min(TAU);
        let begin = if i == 0 { a0 - overlap } else { a0 };
        // Near the centre the turn is under a pixel, so the wedge also takes a
        // band `WEDGE_UNDERLAY` wide past its last edge: a corner on that band's
        // line, on the ray a quarter turn on, or on the seam's if that is nearer.
        // The first takes one behind its first edge too, under the last.
        let mut corners = vec![(cx, cy)];
        if i == 0 {
            corners.push(towards(a0 - FRAC_PI_2, WEDGE_UNDERLAY));
        }
        corners.extend([at(begin), at(end)]);
        if end < TAU {
            let side = (a1 + FRAC_PI_2).min(TAU);
            corners.push(towards(
                side,
                (WEDGE_UNDERLAY / (side - a1).sin()).min(reach),
            ));
        }
        let d = corners
            .iter()
            .map(|(x, y)| format!("{} {}", fmt(*x), fmt(*y)))
            .collect::<Vec<_>>()
            .join("L");
        let _ = writeln!(
            paths,
            "      <path d=\"M{d}Z\" fill=\"url(#{name}-w{i})\"/>"
        );
        if translucent {
            let _ = writeln!(
                greys,
                "      <path d=\"M{d}Z\" fill=\"url(#{name}-a{i})\"/>"
            );
        }
    }
    let xform = if brush.transform == Affine::IDENTITY {
        String::new()
    } else {
        let [a, b, c, d, e, f] = fmt_matrix(brush.transform);
        format!(r#" patternTransform="matrix({a} {b} {c} {d} {e} {f})""#)
    };
    // A tile's content counts from the tile's corner; the `viewBox` puts it back in
    // the gradient's own space.
    let (x, y, side) = (fmt(cx - reach), fmt(cy - reach), fmt(reach * 2.0));
    if translucent {
        let _ = write!(
            out,
            "    <mask id=\"{name}-m\" maskUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{side}\" height=\"{side}\" color-interpolation=\"sRGB\">\n{greys}    </mask>\n",
        );
        paths = format!("      <g mask=\"url(#{name}-m)\">\n{paths}      </g>\n");
    }
    let _ = write!(
        out,
        "    <pattern id=\"{name}\" patternUnits=\"userSpaceOnUse\"{xform} x=\"{x}\" y=\"{y}\" width=\"{side}\" height=\"{side}\" viewBox=\"{x} {y} {side} {side}\">\n{paths}    </pattern>\n",
    );
    out
}

#[cfg(test)]
mod def_count_tests {
    //! Collecting defs does not compare ids quadratically — counted, not timed.
    use super::*;

    /// `n` rects, each with its own linear gradient fill: `n` defs.
    fn gradients(n: usize) -> (Document, Resolved) {
        use mastik_core::kurbo::{Point, Size};
        use mastik_core::peniko::Gradient;
        use mastik_core::{Fill, IdSource, NodeKind, Operation, Transaction};
        let mut ids = IdSource::new(0xDEF5);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let mut ops = Vec::with_capacity(n * 2);
        for i in 0..n {
            let id = ids.mint();
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
            let g =
                Gradient::new_linear(Point::new(0.0, 0.0), Point::new(10.0, 10.0)).with_stops([
                    (0.0_f32, Color::from_rgba8(255, 0, 0, 255)),
                    (1.0_f32, Color::from_rgba8((i % 256) as u8, 0, 255, 255)),
                ]);
            ops.push(Operation::SetFills {
                id,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: Brush::Gradient(g.into()).into(),
                    visible: true,
                }]),
            });
        }
        doc.apply(&Transaction(ops)).expect("the fixture");
        let res = Resolved::rebuild(&doc);
        (doc, res)
    }

    /// An export of D defs compares fewer than D ids (a scan compares about D²/2).
    ///
    /// flip: `Defs::add` back to the linear scan → fails at the comparison-count assertion.
    #[test]
    fn collecting_defs_compares_fewer_ids_than_there_are_defs() {
        const N: usize = 2_000;
        let (doc, res) = gradients(N);
        DEF_KEY_COMPARISONS.with(|c| c.set(0));
        let out = svg(&doc, &res, doc.first_page(), None);
        let compared = DEF_KEY_COMPARISONS.with(std::cell::Cell::get);
        assert_eq!(
            out.matches("<linearGradient").count(),
            N,
            "the fixture: every rect must earn a def"
        );
        assert!(
            compared < N as u64,
            "collecting {N} defs compared ids {compared} times — a set compares a \
             handful per insert and a scan compares every id already collected, so \
             a count near N²/2 = {} is the square coming back",
            (N * N / 2)
        );
    }
}

#[cfg(test)]
mod sweep_tests {
    use super::*;
    use mastik_core::GradientBrush;
    use mastik_core::kurbo::Point;
    use mastik_core::peniko::{Gradient, SweepGradientPosition};

    /// A full-turn sweep from `stops`, centred in a 100 × 100 box.
    fn sweep(stops: &[(f32, Color)], extend: Extend) -> String {
        sweep_over(stops, extend, 0.0, std::f32::consts::TAU)
    }

    /// `sweep` from the turn `start` to `end`.
    fn sweep_over(stops: &[(f32, Color)], extend: Extend, start: f32, end: f32) -> String {
        let mut g = Gradient::new_sweep(Point::new(50.0, 50.0), start, end).with_stops(stops);
        g.extend = extend;
        let brush: GradientBrush = g.into();
        let GradientKind::Sweep(p) = brush.gradient.kind else {
            unreachable!()
        };
        sweep_def(
            "g",
            &brush,
            &brush.gradient,
            &SweepGradientPosition { ..p },
            Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        )
    }

    /// The value of the attribute `name` in the tag `tag` starts.
    fn attr(tag: &str, name: &str) -> String {
        let at = tag.find(&format!(" {name}=\"")).expect("the attribute") + name.len() + 3;
        tag[at..].split('"').next().unwrap().to_owned()
    }

    /// The stop colours of wedge `i`, `[first, last]`, as written.
    fn wedge(svg: &str, i: usize) -> [String; 2] {
        let at = svg
            .find(&format!("id=\"g-w{i}\""))
            .expect("the wedge is written");
        let mut colours = svg[at..].match_indices("stop-color=\"").map(|(k, m)| {
            let s = at + k + m.len();
            svg[s..s + 7].to_owned()
        });
        [colours.next().unwrap(), colours.next().unwrap()]
    }

    /// A red-to-blue sweep starts red, ends blue and passes the canvas's mix half
    /// way round, in wedges no wider than `WEDGE_MAX`, inside one pattern.
    #[test]
    fn a_sweep_is_written_as_wedges_round_its_turn() {
        let svg = sweep(
            &[
                (0.0, Color::from_rgb8(255, 0, 0)),
                (1.0, Color::from_rgb8(0, 0, 255)),
            ],
            Extend::Pad,
        );
        let n = svg.matches("<linearGradient").count();
        assert_eq!(n, 72, "a full turn in 5° wedges");
        // A tile's content counts from its corner; without this the wedges' centre
        // lands at the box's corner plus the centre.
        let tile = svg.split("<pattern").nth(1).expect("a pattern");
        let (x, y) = (attr(tile, "x"), attr(tile, "y"));
        let side = attr(tile, "width");
        assert_eq!(attr(tile, "viewBox"), format!("{x} {y} {side} {side}"));
        assert_eq!(svg.matches("<pattern id=\"g\"").count(), 1);
        assert_eq!(wedge(&svg, 0)[0], "#ff0000");
        assert_eq!(wedge(&svg, n - 1)[1], "#0000ff");
        // Half way the premultiplied mix of the two, which sRGB stops write as #800080.
        assert_eq!(wedge(&svg, n / 2)[0], "#800080");
    }

    /// A hard stop half way round falls on a wedge edge, its two sides in the two
    /// wedges. flip: `INSIDE` at 0 → fails at "the far side".
    #[test]
    fn a_hard_stop_keeps_both_sides() {
        let (red, blue) = (Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 0, 255));
        let svg = sweep(
            &[(0.0, red), (0.5, red), (0.5, blue), (1.0, blue)],
            Extend::Pad,
        );
        let n = svg.matches("<linearGradient").count();
        assert_eq!(n, 72, "the stop's edge adds no sliver");
        let half = n / 2;
        assert_eq!(
            wedge(&svg, half - 1),
            ["#ff0000".to_owned(), "#ff0000".to_owned()]
        );
        assert_eq!(
            wedge(&svg, half),
            ["#0000ff".to_owned(), "#0000ff".to_owned()],
            "the far side"
        );
    }

    /// Each wedge path's turns, its first and last outer vertex: the first in
    /// `-0.05..2π - 0.05`, between an overlap and a wedge, so the first wedge's
    /// reach under the seam reads below 0 and the last wedge's start near `2π`;
    /// the last that far round from the first, so a wedge past the seam reads
    /// past `2π`.
    fn wedge_turns(svg: &str) -> Vec<(f64, f64)> {
        let turn = |x: f64, y: f64| {
            let a = (y - 50.0).atan2(x - 50.0);
            if a < -0.05 {
                a + std::f64::consts::TAU
            } else {
                a
            }
        };
        svg.match_indices("<path d=\"M")
            .map(|(k, m)| {
                let d = svg[k + m.len()..].split('"').next().unwrap();
                let n: Vec<f64> = d
                    .split(['L', ' ', 'Z'])
                    .filter(|s| !s.is_empty())
                    .map(|s| s.parse().unwrap())
                    .collect();
                // The outer two, past the band's corners by the centre.
                let outer: Vec<_> = n
                    .chunks(2)
                    .filter(|p| (p[0] - 50.0).hypot(p[1] - 50.0) > 10.0)
                    .collect();
                let first = turn(outer[0][0], outer[0][1]);
                let round =
                    (turn(outer[1][0], outer[1][1]) - first).rem_euclid(std::f64::consts::TAU);
                (first, first + round)
            })
            .collect()
    }

    /// The first wedge reaches back under the seam and no wedge reaches past it,
    /// even beside a sliver of a last wedge.
    /// flip: `sweep_def` without the `min(TAU)` → fails at "past the seam".
    #[test]
    fn no_wedge_paints_past_the_seam() {
        let (red, blue) = (Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 0, 255));
        let svg = sweep_over(
            &[(0.0, red), (1.0, blue)],
            Extend::Pad,
            0.0,
            std::f32::consts::TAU - 0.003,
        );
        let turns = wedge_turns(&svg);
        assert!(
            turns[0].0 < 0.0,
            "the first reaches under the seam: {:?}",
            turns[0]
        );
        for (i, (_, end)) in turns.iter().enumerate().skip(1) {
            assert!(
                *end <= std::f64::consts::TAU + 1e-6,
                "wedge {i} past the seam: {end}"
            );
        }
    }

    /// A reflected quarter-turn sweep with a hard stop a quarter in puts its edges
    /// at 22.5° and, mirrored on the second quarter, at 157.5°; a repeated one
    /// turned to start at a quarter begins its wedges there.
    /// flip: the reflect edge rule reading `o` on odd turns → fails at "mirrored:
    /// the fourth".
    #[test]
    fn a_reflected_or_turned_sweep_keeps_its_edges_and_start() {
        let (red, blue) = (Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 0, 255));
        let hard = [(0.0, red), (0.25, red), (0.25, blue), (1.0, blue)];
        let quarter = std::f32::consts::FRAC_PI_2;
        let svg = sweep_over(&hard, Extend::Reflect, 0.0, quarter);
        let turns = wedge_turns(&svg);
        // Which wedge holds the turn `a` (in degrees), and its colours.
        let at = |deg: f64| {
            let a = deg.to_radians();
            let i = turns
                .iter()
                .position(|(s, e)| *s <= a && a < *e)
                .expect("a wedge holds it");
            wedge(&svg, i)
        };
        let red_s = ["#ff0000".to_owned(), "#ff0000".to_owned()];
        let blue_s = ["#0000ff".to_owned(), "#0000ff".to_owned()];
        assert_eq!(at(10.0), red_s, "the first");
        assert_eq!(at(50.0), blue_s, "the second");
        assert_eq!(at(130.0), blue_s, "mirrored: the third");
        // Just past the mirrored edge, where a wedge across it would mix the two.
        assert_eq!(at(159.0), red_s, "mirrored: the fourth");
        let turned = sweep_over(&hard, Extend::Repeat, quarter, quarter + quarter);
        // 22.5° between edges, in five wedges of 4.5°.
        let first = wedge_turns(&turned)[1].0;
        assert!(
            (first - (std::f64::consts::FRAC_PI_2 + 4.5f64.to_radians())).abs() < 1e-3,
            "the second wedge starts a wedge past the quarter: {first}"
        );
    }

    /// A turned sweep's wedges are laid out in the gradient's own space and the
    /// pattern carries the brush's transform; an unturned one carries none.
    /// flip: `sweep_def` writing no `patternTransform` → fails at "turned".
    #[test]
    fn a_turned_sweep_carries_its_transform() {
        let (red, blue) = (Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 0, 255));
        let write = |transform: Affine| {
            let g = Gradient::new_sweep(Point::new(50.0, 50.0), 0.0, std::f32::consts::TAU)
                .with_stops([(0.0, red), (1.0, blue)]);
            let mut brush: GradientBrush = g.into();
            brush.transform = transform;
            let GradientKind::Sweep(p) = brush.gradient.kind else {
                unreachable!()
            };
            sweep_def(
                "g",
                &brush,
                &brush.gradient,
                &p,
                Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            )
        };
        let plain = write(Affine::IDENTITY);
        assert!(!plain.contains("patternTransform"), "the control: {plain}");
        let turned = write(Affine::rotate_about(
            std::f64::consts::FRAC_PI_2,
            Point::new(50.0, 50.0),
        ));
        let tile = turned.split("<pattern").nth(1).expect("a pattern");
        assert!(
            tile.starts_with(
                r#" id="g" patternUnits="userSpaceOnUse" patternTransform="matrix(0 1 -1 0 100 0)""#
            ),
            "turned: {tile}"
        );
        // The wedges themselves are the unturned ones: the turn is the pattern's.
        assert_eq!(
            wedge_turns(&turned)[1],
            wedge_turns(&plain)[1],
            "laid out in the gradient's space"
        );
    }
}
