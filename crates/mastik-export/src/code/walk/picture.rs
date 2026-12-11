//! Tiers 2 and 3: a subtree as inline SVG or a PNG, and the box a stretched
//! picture is drawn in.

use super::*;

impl Walk<'_> {
    /// Tiers 2 and 3: the subtree as inline SVG, or as a PNG when the SVG writer
    /// would approximate it. `why` names what CSS could not draw.
    pub(super) fn picture(&mut self, node: &Node, place: Place, why: &str) -> Option<Element> {
        let id = node.id();
        let ink = self.res.ink_bounds(id)?;
        let world = self.res.world_transform(id)?;
        let class = self
            .file
            .classes
            .mint(node.name(), node.kind().default_name());
        // Pictures are linked, so every layer drawing one shares its file.
        let mut linked = HashMap::new();
        let mut files = Vec::new();
        let mut under = vec![id];
        let mut drawn = Vec::new();
        // A video links its poster, which stands still where the canvas plays.
        let mut stilled = false;
        while let Some(at) = under.pop() {
            let Some(n) = self.doc.get(at) else { continue };
            drawn.push(at);
            let paint = self.doc.resolved_paint(at, n.paint());
            let brushes = paint.fills.iter().map(|f| f.brush.drawn());
            for b in brushes.chain(paint.strokes.iter().map(|s| s.brush.drawn())) {
                let Brush::Image(img) = b else { continue };
                let Some(entry) = self.doc.image(&img.image.id) else {
                    continue;
                };
                let key = crate::svg::link_key(&img.image, entry);
                if !linked.contains_key(&key)
                    && let Some((path, bytes)) = image::payload(self.doc, &img.image)
                {
                    stilled |= entry.format.is_video();
                    files.push((path.clone(), bytes));
                    linked.insert(key, path);
                }
            }
            under.extend(n.children());
        }
        // The layers drawn into the picture are never walked, so their keys go.
        for at in drawn.iter().filter(|d| **d != id) {
            let Some(n) = self.doc.get(*at) else { continue };
            if motion::scope(self.doc, n, self.file.shown).screen.is_some() {
                self.report.motion(format!(
                    "{} {}: inside {} {}, drawn as a picture, so its keys are left out",
                    kind_word(n),
                    label(n),
                    kind_word(node),
                    label(node)
                ));
            }
        }
        // A trim a timeline plays is written as a dash pattern the keyframes reach.
        let trims: Vec<(usize, mastik_core::ItemId)> = node
            .tracks()
            .iter()
            .filter_map(|t| match t.property {
                mastik_core::motion::Property::TrimStart(item)
                | mastik_core::motion::Property::TrimEnd(item) => Some(item),
                _ => None,
            })
            .filter(|item| motion::trim_blocker(self.res, node, *item).is_none())
            .filter_map(|item| {
                let at = node.paint().strokes.iter().position(|s| s.id == item)?;
                Some((at, item))
            })
            .collect();
        // In its own space, so the same picture in two variants writes the same
        // markup, and a variant tree pairs it with its counterpart.
        let svg = crate::svg::svg_at_zero(
            self.doc,
            self.res,
            &[id],
            linked,
            mastik_core::ExportText::Live,
            trims.iter().map(|(at, _)| (id, *at)).collect(),
        );
        if svg.approximated.is_empty() {
            self.trims_written
                .extend(trims.iter().map(|(_, item)| (id, *item)));
        }
        let mut pic = if svg.approximated.is_empty() {
            self.report.position(format!(
                "{} {}: {why}, written as inline SVG",
                kind_word(node),
                label(node)
            ));
            if stilled {
                self.report.approximate(format!(
                    "{} {}: {}",
                    kind_word(node),
                    label(node),
                    crate::svg::STILLED
                ));
            }
            for (path, bytes) in files {
                if !self.assets.iter().any(|(p, _)| *p == path) {
                    self.assets.push((path, bytes));
                }
            }
            let mut e = Element::new("svg", class.clone());
            e.markup = Some(content_ids(&svg.svg, &drawn).replacen(
                "<svg ",
                &format!("<svg class=\"{class}\" "),
                1,
            ));
            e
        } else {
            for what in &svg.approximated {
                self.report.approximate(format!(
                    "{} {}: {what}, so it is a PNG",
                    kind_word(node),
                    label(node)
                ));
            }
            let opts = crate::png::RasterOpts {
                scale: 2.0,
                ..Default::default()
            };
            let raster = crate::png::raster_of(self.doc, self.res, &[id], &opts)?;
            let bytes = crate::png::encode_rgba8(&raster.rgba, raster.width, raster.height);
            // The same picture shares one file, so its uses pair across variants;
            // another takes a free name, since a class is unique only in its file.
            let path = match self.assets.iter().find(|(_, b)| *b == bytes) {
                Some((p, _)) => p.clone(),
                None => {
                    let mut path = format!("assets/{class}.png");
                    let mut n = 1;
                    while self.assets.iter().any(|(p, _)| *p == path) {
                        n += 1;
                        path = format!("assets/{class}-{n}.png");
                    }
                    self.assets.push((path.clone(), bytes));
                    path
                }
            };
            let mut e = Element::new("img", class.clone());
            e.attrs.push(("src", path));
            e.attrs.push(("alt", node.name().to_string()));
            e
        };
        if self.picture_follows_width(id) {
            self.report.approximate(format!(
                "{} {}: drawn as a picture in the frame's width mode, which a wider \
                 or narrower window does not change",
                kind_word(node),
                label(node)
            ));
        }
        // On the element, not only inside it: an `<svg>` or an `<img>` is drawn
        // alone, so a mode written within blends with nothing of the page.
        if let Some((prop, value)) = crate::svg::blend_decl(self.doc, node) {
            pic.set(prop, value);
        }
        pic.set("position", "absolute");
        pic.set("left", "0");
        pic.set("top", "0");
        pic.set("width", px(ink.width()));
        pic.set("height", px(ink.height()));
        pic.set("transform-origin", "0 0");
        let at_ink = Affine::translate(ink.origin().to_vec2());
        // A path or a line stretched between its insets, or a picture in a group
        // its insets scale: a box the insets or the share place, and the picture
        // filling it as the canvas stretches the points — the geometry box as
        // the view, scaled unevenly, the stroke not scaled. An axis it does not
        // stretch on keeps the ink as its view, at its size, so a flat rule (no
        // height to scale) still draws. Its offset into the box is a whole
        // number, the view starting that far out: Chrome snaps a replaced
        // element's box to the pixel, and a fractional `top` moved the stroke by
        // up to half a pixel. A PNG has no view, so it is placed in the box by
        // percentages of it.
        let markup = pic.markup.is_some();
        if (markup || matches!(place, Place::Share { .. }))
            && let Some(Stretching {
                mut holder,
                placed,
                view: g,
                stretched: on,
                into_own,
            }) = self.stretching_holder(node, ink, world, place, markup)
        {
            if on.0 || on.1 {
                self.report_stretch_distortion(node, &drawn, pic.markup.as_deref());
            }
            if let Some(m) = pic.markup.take() {
                let span = |on: bool, g0: f64, g1: f64, len: f64| match on {
                    true => (g0, g1, "0".to_string(), "100%".to_string()),
                    false => {
                        let out = g0.ceil();
                        (g0 - out, len, px(-out), px(len - (g0 - out)))
                    }
                };
                let (x0, x1, left, width) = span(on.0, g.x0, g.x1, ink.width());
                let (y0, y1, top, height) = span(on.1, g.y0, g.y1, ink.height());
                let m = match into_own {
                    Some(t) => wrapped_markup(&m, t),
                    None => m,
                };
                pic.markup = Some(stretched_markup(&m, Rect::new(x0, y0, x1, y1)));
                pic.set("left", left);
                pic.set("top", top);
                pic.set("width", width);
                pic.set("height", height);
                pic.set("overflow", "visible");
            } else {
                let span = |on: bool, g0: f64, g1: f64, len: f64| {
                    let extent = g1 - g0;
                    match on && extent > FLAT_EXTENT {
                        true => (
                            format!("{}%", fmt(-g0 / extent * 100.0)),
                            format!("{}%", fmt(len / extent * 100.0)),
                        ),
                        false => (px(-g0), px(len)),
                    }
                };
                let (left, width) = span(on.0, g.x0, g.x1, ink.width());
                let (top, height) = span(on.1, g.y0, g.y1, ink.height());
                pic.set("left", left);
                pic.set("top", top);
                pic.set("width", width);
                pic.set("height", height);
            }
            holder.children.push(Child::Element(Box::new(pic)));
            self.placed = Some(placed.holding());
            return Some(holder);
        }
        // A PNG has no view to stretch: a path or line its insets stretch keeps
        // its drawn size, which the report says.
        if !markup
            && let Place::Free { boxed: true, .. } = place
            && matches!(
                self.res.used_kind_of(node),
                NodeKind::Path { .. } | NodeKind::Line { .. }
            )
        {
            let insets = node.insets();
            if (insets.left.is_some() && insets.right.is_some())
                || (insets.top.is_some() && insets.bottom.is_some())
            {
                self.report.approximate(format!(
                    "{} {}: stretched between its insets, written as a PNG at its drawn size",
                    kind_word(node),
                    label(node)
                ));
            }
        }
        match place {
            // A component's root is only ever a CSS element (`Walk::why_inline`).
            Place::Free { .. } | Place::Share { .. } | Place::Root => {
                let local = match place {
                    Place::Free { local, .. } => local,
                    // From the share's box, where the group's element starts.
                    Place::Share { local, of } => Affine::translate(-of.origin().to_vec2()) * local,
                    _ => Affine::IDENTITY,
                };
                // The picture is in world space; `local` maps this layer into the
                // parent element, `world` into the world.
                let to_parent = local * world.inverse() * at_ink;
                set_transform(&mut pic, to_parent);
                self.placed = Some(Placed::Picture {
                    to_parent,
                    to_layer: world.inverse() * at_ink,
                });
                Some(pic)
            }
            Place::Flow { .. } => {
                // A box in the flow holding the picture, so the layout around it
                // is kept.
                let kind = self.res.used_kind_of(node).clone();
                let bx = self.box_rect(node);
                let mut holder = Element::new(
                    "div",
                    self.file.classes.mint(&format!("{class} box"), "box"),
                );
                let placed = self.place(&mut holder, node, &kind, bx, place);
                let origin = bx.map(|b| b.origin().to_vec2()).unwrap_or_default();
                let to_box = Affine::translate(-origin) * world.inverse() * at_ink;
                set_transform(&mut pic, to_box);
                holder.children.push(Child::Element(Box::new(pic)));
                self.placed = Some(placed.holding());
                Some(holder)
            }
        }
    }

    /// For a picture of a path or a line that its insets stretch, or of any
    /// layer in a pinned group, the box that holds it ([`Stretching`]). `None`
    /// for anything else, and for one drawn turned, skewed or scaled that
    /// stretches one way only, or that is a PNG (`markup` false), which keeps
    /// its size; `picture` reports that.
    fn stretching_holder(
        &mut self,
        node: &Node,
        ink: Rect,
        world: Affine,
        place: Place,
        markup: bool,
    ) -> Option<Stretching> {
        let kind = self.res.used_kind_of(node).clone();
        let insets = node.insets();
        let shared = self.shared_box(node, place);
        let stretched = match place {
            // A picture in a group its insets scale takes its share on the axes
            // its kind stretches on, and is placed by it on the others.
            Place::Share { .. } => {
                let bx = self.box_rect(node).or(shared)?;
                share_axes(&kind, bx)
            }
            Place::Free { .. } if !markup => return None,
            Place::Free { boxed: true, .. }
                if insets.is_authored()
                    && (matches!(kind, NodeKind::Path { .. } | NodeKind::Line { .. })
                        || shared.is_some()) =>
            {
                let both = (
                    insets.left.is_some() && insets.right.is_some(),
                    insets.top.is_some() && insets.bottom.is_some(),
                );
                stretched_axes(both, insets, &kind)
            }
            _ => return None,
        };
        let share = matches!(place, Place::Share { .. });
        if !(share || stretched.0 || stretched.1) {
            return None;
        }
        let bx = self.box_rect(node).or(shared)?;
        if css::is_translation(world) {
            let view = bx + (world.translation() - ink.origin().to_vec2());
            let class = self
                .file
                .classes
                .mint(&format!("{} box", node.name()), "box");
            let mut holder = Element::new("div", class);
            let placed = self.place(&mut holder, node, &kind, Some(bx), place);
            return Some(Stretching {
                holder,
                placed,
                view,
                stretched,
                into_own: None,
            });
        }
        // Drawn turned, skewed or scaled: the picture is taken back into the
        // layer's own axes, where its box is `bx`, and the holder's CSS and its
        // ancestors' turn it again. Only for markup that stretches both ways,
        // since an axis kept at its size keeps the world ink as its view.
        if !markup || stretched != (true, true) || world.determinant().abs() < 1e-12 {
            let why = match share {
                true => "in a group its insets scale",
                false => "stretched between its insets",
            };
            self.report.approximate(format!(
                "{} {}: {why} while turned or scaled, written at its drawn size",
                kind_word(node),
                label(node)
            ));
            return None;
        }
        let into_own = world.inverse() * Affine::translate(ink.origin().to_vec2());
        let class = self
            .file
            .classes
            .mint(&format!("{} box", node.name()), "box");
        let mut holder = Element::new("div", class);
        let placed = self.place(&mut holder, node, &kind, Some(bx), place);
        Some(Stretching {
            holder,
            placed,
            view: bx,
            stretched,
            into_own: Some(into_own),
        })
    }

    /// Reports what a stretched picture of `node` (its layers `drawn`, its
    /// `markup` if inline SVG) scales with it that the canvas keeps in units:
    /// type, effects, image fills, rounded corners and arcs, and a PNG's
    /// strokes. Inline SVG's strokes are kept by `stretched_markup`; anything
    /// else scales as the canvas scales it.
    pub(super) fn report_stretch_distortion(
        &mut self,
        node: &Node,
        drawn: &[NodeId],
        markup: Option<&str>,
    ) {
        let mut what = Vec::new();
        let has = |tag: &str| markup.is_some_and(|m| m.contains(tag));
        if markup.is_none() {
            what.push("strokes");
        }
        if has("<text") {
            what.push("type");
        }
        if has("<filter") || markup.is_none() {
            what.push("effects");
        }
        if has("<pattern") {
            what.push("image and pattern fills");
        }
        let kinds = || {
            drawn
                .iter()
                .filter_map(|id| self.doc.get(*id))
                .map(|n| self.res.used_kind_of(n))
        };
        if kinds().any(rounded) {
            what.push("rounded corners");
        }
        // An arc stretched on its own is never asked: it stretches on no axis.
        if kinds().any(|k| matches!(k, NodeKind::Arc { .. })) {
            what.push("arcs");
        }
        let Some(last) = what.pop() else {
            return;
        };
        let list = match what.is_empty() {
            true => last.to_string(),
            false => format!("{} and {last}", what.join(", ")),
        };
        self.report.approximate(format!(
            "{} {}: stretched as one picture, which scales its {list} with it",
            kind_word(node),
            label(node),
        ));
    }
}

/// `svg` with each def id that names a layer (`grad-<node>-…`, `fx-<node>`)
/// renamed for the picture's content: the layer's place (in `drawn`, then any
/// other layer an id names, as a baked live brush's copies, in the order they
/// appear) and a hash of the markup so renamed. The same picture drawn by
/// another layer writes the same ids, so the two pair; a different one gets ids
/// of its own, since inline SVGs on one page share one id space.
fn content_ids(svg: &str, drawn: &[NodeId]) -> String {
    let mut tokens: Vec<String> = (drawn.iter())
        .map(|n| n.to_wire().replace(':', "_"))
        .collect();
    for token in id_tokens(svg) {
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    // An id names its layer as `-<token>` followed by `-`, `"` or `)`.
    let rename = |text: &str, from: &dyn Fn(usize) -> String, to: &dyn Fn(usize) -> String| {
        let mut out = text.to_string();
        for i in 0..tokens.len() {
            for end in ['-', '"', ')'] {
                out = out.replace(&format!("-{}{end}", from(i)), &format!("-{}{end}", to(i)));
            }
        }
        out
    };
    let wire = |i: usize| tokens[i].clone();
    let place = |i: usize| format!("p{i}");
    let canonical = rename(svg, &wire, &place);
    // FNV-1a, spelled out so an export's ids never change with the toolchain.
    let h = canonical.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    rename(&canonical, &place, &|i| format!("{h:08x}_{i}"))
}

/// Every layer token (a node's wire form, `<actor hex>_<seq>`) the `id="…"`
/// attributes of `svg` name, in the order they first appear.
fn id_tokens(svg: &str) -> Vec<String> {
    let layer = |s: &str| {
        s.split_once('_').is_some_and(|(a, q)| {
            !a.is_empty()
                && !q.is_empty()
                && a.bytes().all(|b| b.is_ascii_hexdigit())
                && q.bytes().all(|b| b.is_ascii_digit())
        })
    };
    let mut out: Vec<String> = Vec::new();
    let values = (svg.split("id=\"").skip(1)).filter_map(|s| s.split('"').next());
    for value in values {
        for part in value.split('-').skip(1) {
            if layer(part) && !out.iter().any(|t| t == part) {
                out.push(part.to_string());
            }
        }
    }
    out
}

/// `left`/`top` for a translation, else a `transform`.
fn set_transform(el: &mut Element, t: Affine) {
    if css::is_translation(t) {
        let [.., e, f] = t.as_coeffs();
        el.set("left", px(e));
        el.set("top", px(f));
    } else if let Some(m) = css::matrix(t) {
        el.set("transform", m);
    }
}

/// The box a stretched picture is drawn in ([`Walk::stretching_holder`]).
struct Stretching {
    /// The element the layer's insets or share place.
    holder: Element,
    /// How the holder was placed.
    placed: Placed,
    /// The picture's `viewBox`: its geometry box in its markup's space, or in
    /// the layer's own space when `into_own` is set.
    view: Rect,
    /// The axes the picture stretches on.
    stretched: (bool, bool),
    /// For a picture drawn turned, skewed or scaled, the transform that takes
    /// its world-axes markup into the layer's own axes.
    into_own: Option<Affine>,
}

/// An inline `<svg>` from the SVG writer with its contents, definitions too,
/// drawn through `t`: a `<g>` just inside the root.
fn wrapped_markup(svg: &str, t: Affine) -> String {
    let open = svg
        .find("<svg")
        .and_then(|s| svg[s..].find('>').map(|e| s + e));
    let (Some(open), Some(close)) = (open, svg.rfind("</svg>")) else {
        return svg.to_string();
    };
    let m = css::matrix(t).unwrap_or_default();
    format!(
        "{}<g transform=\"{m}\">{}</g>{}",
        &svg[..=open],
        &svg[open + 1..close],
        &svg[close..]
    )
}

/// An inline `<svg>` from the SVG writer made to stretch: `view` as its view box,
/// drawn unevenly into whatever box CSS gives it (`preserveAspectRatio="none"`),
/// every shape's stroke kept at its width (`vector-effect`), which is the
/// canvas's rule for a stretched shape. What else the stretch scales is
/// reported (`Walk::report_stretch_distortion`).
fn stretched_markup(svg: &str, view: Rect) -> String {
    let open_end = svg.find('>').unwrap_or(svg.len());
    let (open, rest) = svg.split_at(open_end);
    let open = match (
        open.find("viewBox=\""),
        open.find("viewBox=\"")
            .and_then(|s| open[s + 9..].find('"').map(|e| s + 9 + e)),
    ) {
        (Some(s), Some(e)) => format!(
            "{}viewBox=\"{} {} {} {}\" preserveAspectRatio=\"none\"{}",
            &open[..s],
            fmt(view.min_x()),
            fmt(view.min_y()),
            fmt(view.width()),
            fmt(view.height()),
            &open[e + 1..]
        ),
        _ => open.to_string(),
    };
    let mut rest = rest.to_string();
    for tag in ["<path ", "<line ", "<rect ", "<ellipse "] {
        rest = rest.replace(tag, &format!("{tag}vector-effect=\"non-scaling-stroke\" "));
    }
    open + &rest
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture's def ids follow its content: the same picture drawn by two
    /// layers writes the same ids, a different one other ids.
    ///
    /// flip: `content_ids` leaving the hash out of the ids → fails at "ids of
    /// its own".
    #[test]
    fn a_pictures_ids_follow_its_content() {
        let svg = |node: &str, fill: &str| {
            format!(
                "<svg><defs><linearGradient id=\"grad-{node}-fill0\">{fill}</linearGradient>\
                 </defs><rect fill=\"url(#grad-{node}-fill0)\"/><g filter=\"url(#fx-{node})\"/></svg>"
            )
        };
        let (a, b) = (
            NodeId::from_wire("1:5").unwrap(),
            NodeId::from_wire("1:9").unwrap(),
        );
        let one = content_ids(&svg("1_5", "red"), &[a]);
        let same = content_ids(&svg("1_9", "red"), &[b]);
        let other = content_ids(&svg("1_9", "blue"), &[b]);
        assert_eq!(one, same, "the same picture, the same ids");
        assert!(!one.contains("1_5"), "{one}");
        let id = |s: &str| {
            s.split("id=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_string()
        };
        assert_ne!(id(&one), id(&other), "ids of its own: {one} / {other}");
        assert!(
            one.contains(&format!("url(#{})", id(&one))),
            "refs follow: {one}"
        );
    }

    /// Ids naming a layer outside `drawn`, as a baked live brush's copies,
    /// which every picture mints alike, follow the content too: two different
    /// pictures keep ids of their own.
    ///
    /// flip: `content_ids` renaming only the layers of `drawn` → fails at
    /// "the copy's ids renamed".
    #[test]
    fn a_baked_copys_ids_follow_its_content() {
        let svg = |fill: &str| {
            format!(
                "<svg><defs><linearGradient id=\"grad-b45eed_2-fill-0\">{fill}</linearGradient>\
                 </defs><rect fill=\"url(#grad-b45eed_2-fill-0)\"/></svg>"
            )
        };
        let (a, b) = (
            NodeId::from_wire("1:5").unwrap(),
            NodeId::from_wire("1:9").unwrap(),
        );
        let one = content_ids(&svg("red"), &[a]);
        let two = content_ids(&svg("blue"), &[b]);
        assert!(!one.contains("b45eed_2"), "the copy's ids renamed: {one}");
        let id = |s: &str| {
            s.split("id=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_string()
        };
        assert_ne!(id(&one), id(&two), "ids of its own: {one} / {two}");
        assert!(
            one.contains(&format!("url(#{})", id(&one))),
            "refs follow: {one}"
        );
    }
}
