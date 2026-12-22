//! Tier 1: a layer as a CSS element, with its placement, sizes, paint, effects
//! and layout, and the HTML element it is written as.

use super::*;

impl Walk<'_> {
    /// Why `node` cannot be a CSS element, or `None` when it can. Only the
    /// layer's own features count: its children choose their own tier.
    pub(super) fn css_blocker(&self, node: &Node) -> Option<String> {
        let doc = self.doc;
        let id = node.id();
        let kind = self.res.used_kind_of(node);
        if mastik_core::live_brush::hides_strokes(doc, id) {
            return Some("a live brush".into());
        }
        match kind {
            NodeKind::Artboard { .. } | NodeKind::Group | NodeKind::Rect { .. } => {}
            // CSS has no arc: a wedge or a ring goes out as the outline.
            NodeKind::Ellipse { arc, .. } if !arc.is_whole() => {
                return Some("an arc, which CSS cannot draw".into());
            }
            NodeKind::Ellipse { .. } => {}
            NodeKind::Text { on_path, .. } => {
                if on_path.is_some() {
                    return Some("type on a path".into());
                }
            }
            NodeKind::Polygon { .. } => return Some("a polygon".into()),
            NodeKind::Star { .. } => return Some("a star".into()),
            NodeKind::Line { .. } => return Some("a line".into()),
            NodeKind::Spiral { .. } => return Some("a spiral".into()),
            NodeKind::Arc { .. } => return Some("an arc, which CSS cannot draw".into()),
            NodeKind::Path { .. } => return Some("a vector path".into()),
            NodeKind::Boolean { .. } => return Some("a boolean".into()),
            NodeKind::Root => return Some("the document".into()),
            // `node` never visits one.
            NodeKind::Slice { .. } => return Some("a slice".into()),
        }
        if node
            .children()
            .iter()
            .any(|c| doc.get(*c).is_some_and(Node::mask) && doc.shown(*c))
        {
            return Some("a mask".into());
        }
        // As drawn, so a gradient layout stretched is judged in its drawn form.
        let paint = mastik_core::paint_box::node_paint(doc, self.res, id)
            .unwrap_or_else(|| doc.resolved_paint(id, node.paint()));
        let fills: Vec<&Fill> = paint
            .fills
            .iter()
            .filter(|f| f.visible)
            .map(|f| &f.value)
            .collect();
        let strokes: Vec<&Stroke> = paint
            .strokes
            .iter()
            .filter(|s| s.visible && s.width > 0.0)
            .map(|s| &s.value)
            .collect();
        let size = self.box_rect(node).map(|r| r.size()).unwrap_or_default();
        if let NodeKind::Text { .. } = kind {
            match fills.as_slice() {
                [] => {}
                [f] if matches!(f.brush.drawn(), Brush::Solid(_)) => {}
                _ => return Some("text painted with more than one solid colour".into()),
            }
            if !strokes.is_empty() {
                return Some("stroked text".into());
            }
        } else if !matches!(kind, NodeKind::Group) {
            // `image-rendering` is the element's, so its pictures must agree on it.
            let mut nearest = fills.iter().filter_map(|f| match f.brush.drawn() {
                Brush::Image(img) => Some(img.sampler.quality == ImageQuality::Low),
                _ => None,
            });
            if let Some(first) = nearest.next()
                && nearest.any(|n| n != first)
            {
                return Some("pictures sampled two ways".into());
            }
            for f in &fills {
                match f.brush.drawn() {
                    Brush::Image(img) => {
                        if let Err(why) = image::layer(doc, img, size) {
                            return Some(why);
                        }
                    }
                    // CSS has no offset rows and no gap a tile can keep, and the
                    // SVG fallback carries the `<pattern>` exactly.
                    Brush::Pattern(_) => return Some("a pattern fill".into()),
                    b => {
                        if css::background_layer(b, size).is_none() {
                            return Some("a gradient CSS cannot draw".into());
                        }
                    }
                }
            }
            match strokes.as_slice() {
                [] => {}
                [s] => {
                    if let Some(why) = self.stroke_blocker(node, kind, s) {
                        return Some(why);
                    }
                }
                _ => return Some("more than one stroke".into()),
            }
        }
        let effects = doc.resolved_effects(id, node.effects());
        let visible: Vec<_> = effects.iter().filter(|e| e.visible).collect();
        // CSS's `blur()` and `backdrop-filter` take one radius.
        if visible.iter().any(|e| e.kind.is_progressive()) {
            return Some("a progressive blur".into());
        }
        if visible
            .iter()
            .any(|e| matches!(e.kind, EffectKind::BackgroundBlur { .. }))
        {
            // `backdrop-filter` shows through the element's box, where the canvas
            // shows through the outline.
            if matches!(kind, NodeKind::Group | NodeKind::Text { .. }) {
                return Some("a background blur on a group or on type".into());
            }
            // An element's `filter` applies over its filtered backdrop too, where
            // the canvas leaves the backdrop out of the layer's own effects.
            if visible
                .iter()
                .any(|e| !matches!(e.kind, EffectKind::BackgroundBlur { .. }))
            {
                return Some("a background blur with another effect".into());
            }
        }
        let mut shadows = 0;
        for e in visible {
            match &e.kind {
                EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } => {}
                // `drop-shadow()` has no blend mode of its own.
                EffectKind::DropShadow(s) if s.blends() => {
                    return Some("a shadow with a blend mode".into());
                }
                EffectKind::DropShadow(s) if s.spread == 0.0 => shadows += 1,
                EffectKind::DropShadow(_) => return Some("a shadow with spread".into()),
                EffectKind::InnerShadow(_) => return Some("an inner shadow".into()),
                // `backdrop-filter` neither bends at the edge nor lights a rim.
                EffectKind::Glass(_) => return Some("a glass".into()),
                // CSS `filter` has no unsharp mask, nor a noise. One that draws
                // nothing (`effects::any_ink`'s reading) blocks nothing.
                EffectKind::Sharpen { amount, radius } if *amount > 0.0 && *radius > 0.0 => {
                    return Some("a sharpen".into());
                }
                EffectKind::Noise(n) if n.has_ink() => return Some("noise".into()),
                EffectKind::Texture(t) if t.has_ink() => return Some("a texture".into()),
                EffectKind::Filters(f) if !f.is_neutral() => {
                    return Some("colour filters".into());
                }
                EffectKind::Sharpen { .. }
                | EffectKind::Noise(_)
                | EffectKind::Texture(_)
                | EffectKind::Filters(_) => {}
            }
        }
        // CSS chains `drop-shadow()`s, each casting the last one's shadow too.
        if shadows > 1 {
            return Some("more than one drop shadow".into());
        }
        None
    }

    /// Why one stroke has no CSS form here, or `None`. All four sides are an
    /// `outline` offset to the alignment ([`Self::paint`]); per-side widths are
    /// `border`s, which only an inside stroke on a childless rect matches — a
    /// border moves the padding box absolutely positioned children are measured
    /// from.
    pub(super) fn stroke_blocker(
        &self,
        node: &Node,
        kind: &NodeKind,
        s: &Stroke,
    ) -> Option<String> {
        if !matches!(s.brush.drawn(), Brush::Solid(_)) {
            return Some("a gradient or image stroke".into());
        }
        if !s.dashes.is_empty() {
            return Some("a dashed stroke".into());
        }
        // CSS outlines a whole box; a trim, or one a timeline plays, is SVG's.
        let trim_keyed = node.tracks().iter().any(|t| {
            matches!(
                t.property,
                mastik_core::motion::Property::TrimStart(_)
                    | mastik_core::motion::Property::TrimEnd(_)
            )
        });
        if !s.trim.is_full() || trim_keyed {
            return Some("a trimmed stroke".into());
        }
        if s.drawn_profile(kind).is_some() {
            return Some("a stroke with a width profile".into());
        }
        // An outline offsets an ellipse's radii, which is its parallel curve
        // only for a circle.
        if let NodeKind::Ellipse { size, .. } = kind
            && size.width != size.height
        {
            return Some("a stroked ellipse that is not a circle".into());
        }
        let (square, any_square) = match kind {
            NodeKind::Rect { corner_radii, .. } | NodeKind::Artboard { corner_radii, .. } => (
                mastik_core::geometry::is_square_cornered(corner_radii),
                [
                    corner_radii.top_left,
                    corner_radii.top_right,
                    corner_radii.bottom_right,
                    corner_radii.bottom_left,
                ]
                .iter()
                .any(|r| *r <= 0.0),
            ),
            _ => (false, false),
        };
        let sides = mastik_core::geometry::effective_sides(kind, s);
        if !sides.is_all() {
            // Through a rounded corner CSS tapers one width into the other where
            // the canvas splits the arc between the sides.
            if s.align != StrokeAlign::Inside || !node.children().is_empty() || !square {
                return Some("a per-side stroke CSS borders cannot draw".into());
            }
            return None;
        }
        // An outline's corners are mitred where the radius is zero; the model
        // joins them as asked.
        let mitred =
            s.join == mastik_core::kurbo::Join::Miter && s.miter_limit >= std::f64::consts::SQRT_2;
        if any_square && s.align != StrokeAlign::Inside && !mitred {
            return Some("a stroke with rounded or bevelled corners".into());
        }
        None
    }

    /// `node`'s box in its own space, or `None` for a group without a layout,
    /// which has none.
    pub(super) fn box_rect(&self, node: &Node) -> Option<Rect> {
        let kind = self.res.used_kind_of(node);
        match kind {
            NodeKind::Group => self
                .res
                .used_frame(node.id())
                .filter(|_| node.display().is_some())
                .map(|s| Rect::from_origin_size((0.0, 0.0), s)),
            _ => mastik_core::geometry::local_bounds(kind, self.res.text_layout(node.id())),
        }
    }

    /// The box a plain group or a boolean placed at `place` scales its contents
    /// with: its drawn contents' box when its insets place it in a box, when it
    /// sits in such a group itself, or when it is a layout's flow item, which the
    /// flow places by that box. `None` for any other layer, and for one whose
    /// insets are inert.
    pub(super) fn shared_box(&self, node: &Node, place: Place) -> Option<Rect> {
        let pinned = match place {
            Place::Free { boxed, .. } => boxed && node.insets().is_authored(),
            Place::Share { .. } | Place::Flow { .. } => true,
            _ => false,
        };
        (pinned && container::placed_by_contents(self.res.used_kind_of(node), node.display()))
            .then(|| self.res.contents_box(self.doc, node.id()))
            .flatten()
    }

    /// Tier 1: `node` as an element with declarations, children recursed.
    pub(super) fn css_element(&mut self, node: &Node, place: Place) -> Element {
        let doc = self.doc;
        let id = node.id();
        let kind = self.res.used_kind_of(node).clone();
        let mut el = Element::new(
            "div",
            self.file.classes.mint(node.name(), kind.default_name()),
        );
        let shared = self.shared_box(node, place);
        let bx = self.box_rect(node).or(shared);
        let placed = self.place(&mut el, node, &kind, bx, place);
        if let Some(mode) = self.tokens.modes_attr(node.modes().iter().copied()) {
            el.attrs.push(("data-mode", mode));
        }
        // A frame whose contents pick modes by its width: a container, named
        // after the component whose widths these are.
        if !node.queries().is_empty() {
            let scope = match node.component() {
                true => node.name().to_string(),
                false => mastik_core::component::main_of(doc, id)
                    .and_then(|m| doc.get(m))
                    .map_or_else(|| node.name().to_string(), |m| m.name().to_string()),
            };
            if let Some(words) = self
                .tokens
                .query_attr(doc.variables(), &scope, node.queries())
            {
                el.attrs.push(("data-query", words));
            }
        }
        if let Some(var) = node.opacity_var() {
            el.set("opacity", self.tokens.opacity(var));
        } else {
            let opacity = doc.drawn_opacity(id);
            if opacity < 1.0 {
                el.set("opacity", fmt(f64::from(opacity.max(0.0))));
            }
        }
        if let Some((prop, value)) = crate::svg::blend_decl(doc, node) {
            el.set(prop, value);
        }
        self.effects(&mut el, node);

        let mut over_children = None;
        let mut under_children = None;
        match &kind {
            NodeKind::Rect {
                corner_radii,
                size,
                corner_smoothing,
            } => {
                self.border_radius(&mut el, node, *size, *corner_radii, *corner_smoothing);
                over_children = self.paint(&mut el, node, *size);
                under_children = self.video_fill(&el, node, *size);
            }
            NodeKind::Ellipse { size, .. } => {
                el.set("border-radius", "50%");
                over_children = self.paint(&mut el, node, *size);
                under_children = self.video_fill(&el, node, *size);
            }
            NodeKind::Artboard {
                size,
                corner_radii,
                corner_smoothing,
            } => {
                if node.clip() {
                    // `clip`, not `hidden`: a hidden box is a scroll container, and a
                    // use's `view()` or `scroll(nearest)` would follow it, not the
                    // frame that scrolls.
                    el.set("overflow", "clip");
                    // A clip is an isolation group on the canvas and in SVG, and
                    // `overflow` makes no stacking context.
                    if crate::svg::holds_blend(doc, node) {
                        el.set("isolation", "isolate");
                    }
                }
                self.scroll_container(&mut el, node);
                self.border_radius(&mut el, node, *size, *corner_radii, *corner_smoothing);
                over_children = self.paint(&mut el, node, *size);
                under_children = self.video_fill(&el, node, *size);
                if let Some(e) = over_children.as_mut() {
                    self.hold_still(e, node, "stroke");
                }
                if let Some(e) = under_children.as_mut() {
                    self.hold_still(e, node, "video fill");
                }
            }
            NodeKind::Text { .. } => {
                self.text(
                    &mut el,
                    node,
                    matches!(place, Place::Share { .. }),
                    matches!(place, Place::Flow { .. }),
                );
                if let Some(b) = self
                    .file
                    .bound
                    .get(&id)
                    .filter(|b| b.kind == PropKind::Text)
                {
                    // One value in the first paragraph's style, which is what the
                    // canvas does with a value that is not the main's.
                    if b.styled {
                        self.report.approximate(format!(
                            "text {}: its property is written in one style, which the \
                             main's own text has more than",
                            label(node)
                        ));
                    }
                    el.children.truncate(1);
                    if let NodeKind::Text {
                        content,
                        style,
                        spans,
                        ..
                    } = &kind
                    {
                        let first = spans.runs(style, content.len()).into_iter().next();
                        let s = first.map_or_else(|| (**style).clone(), |(_, s)| s);
                        let value =
                            self.run(Child::Prop(b.name.clone()), &s, style, node, &el.class);
                        if let Some(Child::Element(p)) = el.children.first_mut() {
                            // The value is cased as it arrives, by CSS's rules.
                            if let Some(t) = text_transform(s.case) {
                                p.set("text-transform", t);
                                self.report.approximate(format!(
                                    "text {}: its property is cased by CSS's `text-transform`, \
                                     which cases some letters differently",
                                    label(node)
                                ));
                            }
                            p.children = vec![value];
                        }
                    }
                }
            }
            _ => {}
        }

        if let Some(display) = doc.resolved_display(id)
            && container::is_container(&kind)
        {
            self.display(&mut el, &display, node.spacing_vars());
        } else if matches!(kind, NodeKind::Group) {
            self.report.position(format!(
                "group {}: no layout, so its children are absolutely positioned",
                label(node)
            ));
        }

        let lays_out = node.display().is_some() && container::is_container(&kind);
        let grid = matches!(node.display(), Some(Display::Grid(_)));
        let boxed = matches!(kind, NodeKind::Artboard { .. }) || lays_out;
        if let Some(e) = under_children {
            // The `<video>` is placed against its layer's box.
            if !el.style.iter().any(|(p, _)| *p == "position") {
                el.set("position", "relative");
            }
            el.children.push(Child::Element(Box::new(e)));
        }
        let outer_clock = self.parent_clock.take();
        for child in node.children() {
            let Some(c) = doc.get(*child) else { continue };
            let in_flow = lays_out && !c.insets().is_authored();
            let place = if in_flow {
                Place::Flow { grid }
            } else if let Some(of) = shared {
                Place::Share {
                    local: self.res.used_local_of(c),
                    of,
                }
            } else {
                // Where layout put it: a picture is placed by this alone, and an
                // inset-pinned layer's stored transform is stale.
                Place::Free {
                    local: self.res.used_local_of(c),
                    boxed,
                }
            };
            if let Some(e) = self.node(*child, place) {
                el.children.push(Child::Element(Box::new(e)));
            }
        }
        // A child root that sets its own clock reads the instance clock around
        // it from here, where `--m-*` are still the outer instance's; in the
        // other set from this element's own, if it reads one.
        if let Some((clock, set, enters)) = std::mem::replace(&mut self.parent_clock, outer_clock) {
            for (p, v) in motion::parent_clock(&clock, set, enters.as_deref()) {
                el.set(p, v);
            }
        }
        if let Some(e) = over_children {
            el.children.push(Child::Element(Box::new(e)));
        }
        // A chart reads as one picture named by its layer; its parts, hidden
        // with the subtrees under them, would read as a heap of numbers.
        if node.chart().is_some() {
            el.attrs.push(("role", "img".into()));
            el.attrs.push(("aria-label", node.name().to_string()));
            for c in &mut el.children {
                if let Child::Element(e) = c {
                    e.attrs.push(("aria-hidden", "true".into()));
                }
            }
        }
        self.placed = Some(placed);
        el
    }

    /// Position and size `el` as `place` says. The box's slot is its top-left
    /// before its own transform, which turns it about its centre, CSS's default
    /// `transform-origin` — a group without a layout has no box, so it turns about
    /// its own origin. Answers how the box was placed, which a keyed layer's
    /// transform is split from.
    pub(super) fn place(
        &mut self,
        el: &mut Element,
        node: &Node,
        kind: &NodeKind,
        bx: Option<Rect>,
        place: Place,
    ) -> Placed {
        let item = node.item();
        let bx_or_point = bx.unwrap_or(Rect::ZERO);
        match place {
            Place::Flow { grid } => {
                el.set("position", "relative");
                self.sizes(el, node, kind, bx, (false, false), true);
                if !grid {
                    if item.grow != 0.0 {
                        el.set("flex-grow", fmt(item.grow));
                    }
                    if item.shrink != 1.0 {
                        el.set("flex-shrink", fmt(item.shrink));
                    }
                    if item.basis != Dimension::Auto {
                        el.set("flex-basis", dimension(item.basis));
                    }
                } else if let Some(area) = item.grid_area {
                    // The area sets all four lines; the item's own are not drawn.
                    // A name the grid lacks is laid `auto` (`container::area_lines`),
                    // where a browser would read it as a named line past the grid,
                    // so it is written only where the template has the area. One
                    // the canvas lays but the template leaves out is reported.
                    let areas = node
                        .parent()
                        .and_then(|p| self.doc.get(p))
                        .and_then(|p| match p.display() {
                            Some(Display::Grid(g)) => Some(g.areas.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    if writable_areas(&areas).iter().any(|a| a.name == area) {
                        el.set("grid-area", area.to_string());
                    } else if areas.iter().any(|a| a.name == area) {
                        self.report.approximate(format!(
                            "{} {}: its grid area “{area}” is one CSS cannot write \
                             beside the grid's others, so it is placed automatically",
                            kind_word(node),
                            label(node)
                        ));
                    }
                    if let Some(j) = item.justify_self {
                        el.set("justify-self", align_items(j));
                    }
                } else {
                    if item.grid_column != Default::default() {
                        el.set(
                            "grid-column",
                            format!(
                                "{} / {}",
                                container::placement_css(item.grid_column.start),
                                container::placement_css(item.grid_column.end)
                            ),
                        );
                    }
                    if item.grid_row != Default::default() {
                        el.set(
                            "grid-row",
                            format!(
                                "{} / {}",
                                container::placement_css(item.grid_row.start),
                                container::placement_css(item.grid_row.end)
                            ),
                        );
                    }
                    if let Some(j) = item.justify_self {
                        el.set("justify-self", align_items(j));
                    }
                }
                if let Some(a) = item.align_self {
                    el.set("align-self", align_items(a));
                }
                // A shape is a replaced element to the layout: it never shrinks or
                // is squeezed below its own stored size, which an empty `div` would be.
                if replaced(node, kind)
                    && let Some(b) = self.stored_box(node).or(bx)
                {
                    // Not on a ratio's derived side, which the ratio sizes, down
                    // as well as up, from whatever the layout gives the other, nor
                    // on a percentage, which follows its parent down.
                    let derived = |side| {
                        item.aspect_ratio.is_some_and(|r| {
                            r.side == side && r.is_valid() && container::holds_ratio(kind)
                        })
                    };
                    let pct = |d: Dimension| matches!(d, Dimension::Percent(_));
                    if item.min_width == Dimension::Auto
                        && !derived(container::RatioSide::Width)
                        && !pct(item.width)
                    {
                        let w = self.axis_size(node, 0, b.width());
                        el.set("min-width", w);
                    }
                    if item.min_height == Dimension::Auto
                        && !derived(container::RatioSide::Height)
                        && !pct(item.height)
                    {
                        let h = self.axis_size(node, 1, b.height());
                        el.set("min-height", h);
                    }
                }
                if let Some(m) = css::matrix(css::linear(node.transform())) {
                    el.set("transform", m);
                }
            }
            Place::Free { local, boxed } => {
                el.set("position", "absolute");
                let slot = container::slot_of(local, bx_or_point);
                let insets = node.insets();
                let insets_apply = boxed
                    && insets.is_authored()
                    && (container::takes_insets(kind)
                        || container::placed_by_contents(kind, node.display()));
                let mut stretched = (false, false);
                if insets_apply {
                    let m = insets.margin_auto;
                    let (x, x_mid) = margined_axis(
                        el,
                        ("left", "right"),
                        (insets.left, insets.right),
                        (m.left, m.right),
                        slot.x,
                    );
                    let (y, y_mid) = margined_axis(
                        el,
                        ("top", "bottom"),
                        (insets.top, insets.bottom),
                        (m.top, m.bottom),
                        slot.y,
                    );
                    if x_mid || y_mid {
                        let half = |mid: bool| if mid { "-50%" } else { "0" };
                        el.set("translate", format!("{} {}", half(x_mid), half(y_mid)));
                    }
                    stretched = stretched_axes((x, y), insets, kind);
                } else {
                    el.set("left", px(slot.x));
                    el.set("top", px(slot.y));
                }
                self.sizes(el, node, kind, bx, stretched, false);
                if bx.is_none() {
                    el.set("transform-origin", "0 0");
                }
                if let Some(m) = css::matrix(css::linear(local)) {
                    el.set("transform", m);
                }
            }
            Place::Share { local, of } => {
                el.set("position", "absolute");
                // The unturned box's share, turned about its centre as CSS turns
                // by default: the canvas stretches a turned layer's own box and
                // turns that. Text keeps its type size there too. An axis the
                // kind does not stretch on (`share_axes`) keeps the layer's own
                // length at its share's start; an axis the group is flat on
                // keeps its offset in px, as `container::share_of` does.
                match bx {
                    Some(b) => {
                        let at = container::slot_of(local, b);
                        let on = share_axes(kind, b);
                        let axis =
                            |start: f64, len: f64, lo: f64, extent: f64, on: bool| match extent
                                > FLAT_EXTENT
                            {
                                true => (
                                    format!("{}%", fmt((start - lo) / extent * 100.0)),
                                    on.then(|| format!("{}%", fmt(len / extent * 100.0))),
                                ),
                                false => (px(start - lo), None),
                            };
                        let (left, width) = axis(at.x, b.width(), of.x0, of.width(), on.0);
                        let (top, height) = axis(at.y, b.height(), of.y0, of.height(), on.1);
                        let on = (width.is_some(), height.is_some());
                        self.sizes(el, node, kind, bx, on, false);
                        el.set("left", left);
                        el.set("top", top);
                        if let Some(w) = width {
                            el.set("width", w);
                        }
                        if let Some(h) = height {
                            el.set("height", h);
                        }
                        if let Some(m) = css::matrix(css::linear(local)) {
                            el.set("transform", m);
                        }
                    }
                    // With no box to share: at its drawn place from the group's
                    // box, which a resize leaves where it is.
                    None => {
                        self.report.approximate(format!(
                            "{} {}: in a group its insets scale, written at its drawn size",
                            kind_word(node),
                            label(node)
                        ));
                        let slot = container::slot_of(local, bx_or_point);
                        el.set("left", px(slot.x - of.x0));
                        el.set("top", px(slot.y - of.y0));
                        self.sizes(el, node, kind, bx, (false, false), false);
                        if bx.is_none() {
                            el.set("transform-origin", "0 0");
                        }
                        if let Some(m) = css::matrix(css::linear(local)) {
                            el.set("transform", m);
                        }
                    }
                }
            }
            Place::Root => {
                el.set("position", "relative");
                self.sizes(el, node, kind, bx, (false, false), false);
                if bx.is_none() {
                    el.set("transform-origin", "0 0");
                }
            }
        }
        // Every arm turns the box about its centre, or about its origin when
        // it has none (`transform-origin: 0 0`).
        let linear = match place {
            Place::Flow { .. } => css::linear(node.transform()),
            Place::Free { local, .. } | Place::Share { local, .. } => css::linear(local),
            Place::Root => Affine::IDENTITY,
        };
        let (center, top_left) =
            bx.map_or((Point::ZERO, Point::ZERO), |b| (b.center(), b.origin()));
        Placed::Box {
            linear,
            center,
            top_left,
            baked: false,
        }
    }

    /// A box's own size on `axis` (0 width, 1 height): its bound variable's, else
    /// `used` px.
    pub(super) fn axis_size(&mut self, node: &Node, axis: usize, used: f64) -> String {
        match node.size_vars()[axis] {
            Some(v) => self.tokens.px_floored(v),
            None => px(used),
        }
    }

    /// `node`'s box at its stored geometry, before any layout sized it; `None`
    /// for text and for a kind whose box is its contents'.
    fn stored_box(&self, node: &Node) -> Option<Rect> {
        match node.kind() {
            NodeKind::Text { .. } => None,
            k => mastik_core::geometry::local_bounds(k, None),
        }
    }

    /// Which axes `node`'s parent layout stretches it on, as the canvas lays
    /// it: a flex item's cross axis under `stretch`, a grid item's axis under
    /// `stretch`, or under `normal` for anything but a shape. Only an axis
    /// whose size is `auto` stretches.
    fn flow_stretched(&self, node: &Node, kind: &NodeKind) -> (bool, bool) {
        let item = node.item();
        let auto = |d: Dimension| matches!(d, Dimension::Auto | Dimension::FitContent);
        let display = node
            .parent()
            .and_then(|p| self.doc.get(p))
            .and_then(|p| p.display().cloned());
        let stretches = |a: Option<AlignItems>| match a {
            Some(a) => a == AlignItems::Stretch,
            None => !replaced(node, kind),
        };
        match display {
            Some(Display::Flex(f)) => {
                let on = item.align_self.unwrap_or(f.align_items) == AlignItems::Stretch;
                match f.direction.is_row() {
                    true => (false, on && auto(item.height)),
                    false => (on && auto(item.width), false),
                }
            }
            Some(Display::Grid(g)) => (
                stretches(item.justify_self.or(g.justify_items)) && auto(item.width),
                stretches(item.align_self.or(g.align_items)) && auto(item.height),
            ),
            None => (false, false),
        }
    }

    /// Width and height as specified: a shape's or a frame's own size, a group's
    /// `LayoutItem` sizes (`auto` hugging, as the model reads it), a text box's
    /// sizing mode. An axis `stretched` between two insets is left to them.
    /// `in_flow` is a layout's item, the only place a frame's typed size is read.
    /// There a layer is written at its stored size, not the size this layout
    /// gave it, so a use at another size reflows it: a grown axis is left to
    /// `flex-grow` and a stretched one to the layout.
    pub(super) fn sizes(
        &mut self,
        el: &mut Element,
        node: &Node,
        kind: &NodeKind,
        bx: Option<Rect>,
        stretched: (bool, bool),
        in_flow: bool,
    ) {
        let item = node.item();
        // A bound size stands for the kind's own size, the axis's px.
        let [bound_w, bound_h] = node.size_vars();
        let (kind, bx) = match in_flow {
            true => (node.kind(), self.stored_box(node).or(bx)),
            false => (kind, bx),
        };
        let flowed = match in_flow {
            true => self.flow_stretched(node, kind),
            false => (false, false),
        };
        let (w, h): (Option<String>, Option<String>) = match kind {
            NodeKind::Group => {
                if node.display().is_none() {
                    // A pinned or flowed one has its contents' box (`Walk::shared_box`).
                    match bx {
                        Some(b) => (Some(px(b.width())), Some(px(b.height()))),
                        None => (Some("0".into()), Some("0".into())),
                    }
                } else {
                    (Some(hug(item.width)), Some(hug(item.height)))
                }
            }
            NodeKind::Artboard { size, .. } if node.display().is_some() => (
                Some(match (item.width, bound_w) {
                    (Dimension::Auto, Some(v)) => self.tokens.px_floored(v),
                    (d, _) => own_or(d, size.width),
                }),
                Some(match (item.height, bound_h) {
                    (Dimension::Auto, Some(v)) => self.tokens.px_floored(v),
                    (d, _) => own_or(d, size.height),
                }),
            ),
            // A frame without a layout: in a layout's flow, a typed size as the
            // layout reads it (a chart's plot is 100% of its grid cell), else
            // its own box, which is all the canvas reads of a free one.
            NodeKind::Artboard { .. } => {
                let s = bx.map(|b| b.size()).unwrap_or_default();
                let typed = |d: Dimension| {
                    (in_flow && matches!(d, Dimension::Px(_) | Dimension::Percent(_)))
                        .then(|| dimension(d))
                };
                (
                    Some(typed(item.width).unwrap_or_else(|| self.axis_size(node, 0, s.width))),
                    Some(typed(item.height).unwrap_or_else(|| self.axis_size(node, 1, s.height))),
                )
            }
            NodeKind::Text { sizing, .. } => {
                let (w, h) = match sizing {
                    TextSizing::Auto => (None, None),
                    TextSizing::AutoHeight(w) => (Some(px(*w)), None),
                    TextSizing::Fixed(s) => (Some(px(s.width)), Some(px(s.height))),
                };
                (w.filter(|_| !flowed.0), h.filter(|_| !flowed.1))
            }
            // A shape in a flow is a replaced element: a typed size as the
            // layout reads it, `auto` its stored size (`fit-content` too, which
            // an empty box would read as nothing).
            _ if in_flow => {
                let s = bx.map(|b| b.size()).unwrap_or_default();
                let mut axis = |axis: usize, d: Dimension, own: f64, flowed: bool| match d {
                    Dimension::Px(_) | Dimension::Percent(_) => Some(dimension(d)),
                    Dimension::Auto | Dimension::FitContent => {
                        (!flowed).then(|| self.axis_size(node, axis, own))
                    }
                };
                (
                    axis(0, item.width, s.width, flowed.0),
                    axis(1, item.height, s.height, flowed.1),
                )
            }
            _ => {
                let s = bx.map(|b| b.size()).unwrap_or_default();
                (
                    Some(self.axis_size(node, 0, s.width)),
                    Some(self.axis_size(node, 1, s.height)),
                )
            }
        };
        // A ratio's derived side is left to `aspect-ratio`, as the canvas lays it,
        // unless two insets stretch that side, which the canvas draws by them.
        let ratio = item.aspect_ratio.filter(|r| {
            let derived_stretched = match r.side {
                container::RatioSide::Width => stretched.0,
                container::RatioSide::Height => stretched.1,
            };
            r.is_valid() && container::holds_ratio(kind) && !derived_stretched
        });
        let derived = |side| ratio.is_some_and(|r| r.side == side);
        if let Some(w) = w.filter(|_| !stretched.0 && !derived(container::RatioSide::Width)) {
            el.set("width", w);
        }
        if let Some(h) = h.filter(|_| !stretched.1 && !derived(container::RatioSide::Height)) {
            el.set("height", h);
        }
        if let Some(r) = ratio {
            el.set("aspect-ratio", r.css());
        }
        // `k` is `LayoutItem::limit`'s place; a bound limit is its variable in px.
        for (k, prop) in [
            (0, "min-width"),
            (2, "min-height"),
            (1, "max-width"),
            (3, "max-height"),
        ] {
            match (item.limit_vars[k], item.limit(k)) {
                (Some(var), _) => el.set(prop, self.tokens.px_floored(var)),
                (None, Dimension::Auto) => {}
                (None, d) => el.set(prop, dimension(d)),
            }
        }
    }

    /// A frame's or rect's corners as `border-radius`, smoothing reported as
    /// approximated.
    pub(super) fn border_radius(
        &mut self,
        el: &mut Element,
        node: &Node,
        size: Size,
        corner_radii: mastik_core::kurbo::RoundedRectRadii,
        corner_smoothing: f64,
    ) {
        let bound = node.corner_vars();
        let r = [
            corner_radii.top_left,
            corner_radii.top_right,
            corner_radii.bottom_right,
            corner_radii.bottom_left,
        ];
        // A bound corner may read 0 in this mode and not in another, so it
        // is rounded wherever `border-radius` is written, and noted alike.
        let rounded = r.iter().any(|r| *r > 0.0) || bound.iter().any(Option::is_some);
        if corner_smoothing > 0.0 && rounded {
            self.report.approximate(format!(
                "{} {}: CSS has no corner smoothing, so its corners are circular",
                kind_word(node),
                label(node)
            ));
        }
        let half = size.width.min(size.height).max(0.0) * 0.5;
        // Clamped per corner as the outline is, so CSS's own proportional
        // scaling never has an overlap to resolve — against the bound size
        // when there is one, since it changes with the mode.
        let sized = node.size_vars().iter().any(Option::is_some);
        let half_css = if sized {
            let w = self.axis_size(node, 0, size.width);
            let h = self.axis_size(node, 1, size.height);
            format!("calc(min({w}, {h}) / 2)")
        } else {
            px(half)
        };
        if rounded {
            // A bound corner needs no floor: CSS clamps a negative radius to 0
            // as the model floors it. Nor a cap, when no value it takes in any
            // mode passes half of a box no variable sizes.
            let all: Vec<String> = r
                .iter()
                .zip(bound)
                .map(|(r, var)| match var {
                    Some(v) if !sized && tokens::at_most(self.doc, v, half) => self.tokens.px(v),
                    Some(v) => format!("min({}, {half_css})", self.tokens.px(v)),
                    None if sized && *r > 0.0 => format!("min({}, {half_css})", px(*r)),
                    None => px(r.clamp(0.0, half)),
                })
                .collect();
            el.set(
                "border-radius",
                if all.iter().all(|x| *x == all[0]) {
                    all[0].clone()
                } else {
                    all.join(" ")
                },
            );
        }
    }

    /// Fills as `background` layers (CSS lists the top one first) and the one
    /// stroke as an `outline` or `border`s. [`Self::css_blocker`] has already
    /// checked that each has a form. Answers the element drawing a frame's
    /// stroke over its children, which goes after them.
    pub(super) fn paint(&mut self, el: &mut Element, node: &Node, size: Size) -> Option<Element> {
        let paint = mastik_core::paint_box::node_paint(self.doc, self.res, node.id())
            .unwrap_or_else(|| self.doc.resolved_paint(node.id(), node.paint()));
        // The resolved list for the tier's checks, the stored one for bindings;
        // resolving keeps every item in place.
        let stored = node.paint();
        let mut pixelated = false;
        // A keyed colour or width is written through its custom property, its
        // design value set beside it.
        use mastik_core::motion::Property as Animated;
        let keyed = self.value_vars(node);
        let var_of = |p: Animated| keyed.iter().find(|(q, _)| *q == p).map(|(_, n)| *n);
        let mut designs = Vec::new();
        let mut stop_designs = Vec::new();
        let mut through = |p: Animated, value: String| match var_of(p) {
            Some(name) => {
                designs.push((name, value.clone()));
                format!("var({name}, {value})")
            }
            None => value,
        };
        // Each layer with whether it is a lone colour, which only a stack needs
        // written as a one-colour gradient.
        let layers: Vec<(String, bool)> = paint
            .fills
            .iter()
            .zip(&stored.fills)
            .filter(|(f, _)| f.visible)
            .rev()
            .filter_map(|(f, s)| match &s.brush {
                BrushSource::Bound { var, alpha } => Some((
                    through(Animated::Fill(s.id), self.tokens.color(*var, *alpha)),
                    true,
                )),
                BrushSource::Literal(Brush::Image(img)) => {
                    let layer = image::layer(self.doc, img, size).ok()?;
                    if !self.assets.iter().any(|(p, _)| *p == layer.path)
                        && let Some(bytes) = image::file(self.doc, &img.image)
                    {
                        self.assets.push((layer.path.clone(), bytes));
                    }
                    pixelated |= layer.pixelated;
                    Some((layer.css, false))
                }
                BrushSource::Literal(_) => match f.brush.drawn() {
                    Brush::Solid(c) => {
                        Some((through(Animated::Fill(s.id), css::color(*c, 1.0)), true))
                    }
                    drawn => {
                        if let Brush::Mesh(_) = drawn {
                            self.report.approximate(format!(
                                "{} {}: {}",
                                kind_word(node),
                                label(node),
                                crate::mesh::AS_PICTURE
                            ));
                        }
                        // A gradient's keyed stop colours go through their
                        // properties; under its own opacity a stop's value
                        // would not be the colour drawn, so none is.
                        match drawn {
                            Brush::Gradient(g) if g.opacity >= 1.0 => {
                                let stop = |i: usize| {
                                    var_of(Animated::StopColor {
                                        fill: s.id,
                                        stop: u16::try_from(i).ok()?,
                                    })
                                };
                                for (i, st) in g.gradient.stops.iter().enumerate() {
                                    if let Some(name) = stop(i) {
                                        let c = st
                                            .color
                                            .to_alpha_color::<mastik_core::peniko::color::Srgb>();
                                        stop_designs.push((name, css::color(c, 1.0)));
                                    }
                                }
                                css::gradient_through(g, size, &stop).map(|l| (l, false))
                            }
                            _ => css::background_layer(drawn, size).map(|l| (l, false)),
                        }
                    }
                },
            })
            .collect();
        for (name, colour) in designs.into_iter().chain(stop_designs) {
            el.set(name, colour);
        }
        // A picture, mesh or gradient is laid out against the whole box; a lone
        // colour fills it wherever it is laid.
        let framed = layers.iter().any(|(_, solid)| !*solid);
        if let [(only, _)] = layers.as_slice() {
            el.set("background", only.clone());
        } else if !layers.is_empty() {
            let stack: Vec<String> = layers
                .into_iter()
                .map(|(l, solid)| match solid {
                    true => format!("linear-gradient({l}, {l})"),
                    false => l,
                })
                .collect();
            el.set("background", stack.join(", "));
        }
        if pixelated {
            el.set("image-rendering", "pixelated");
        }
        let kind = self.res.used_kind_of(node);
        let (s, raw) = paint
            .strokes
            .iter()
            .zip(&stored.strokes)
            .find(|(s, _)| s.visible && s.width > 0.0)?;
        let c = match raw.brush {
            BrushSource::Bound { var, alpha } => self.tokens.color(var, alpha),
            BrushSource::Literal(_) => {
                let Brush::Solid(c) = s.brush.drawn() else {
                    return None;
                };
                let c = css::color(*c, 1.0);
                match var_of(Animated::StrokeColor(raw.id)) {
                    Some(name) => {
                        el.set(name, c.clone());
                        format!("var({name}, {c})")
                    }
                    None => c,
                }
            }
        };
        // A keyed width is written through its property unless a variable binds it.
        let keyed_width = var_of(Animated::StrokeWidth(raw.id)).filter(|_| raw.width_var.is_none());
        let sides = mastik_core::geometry::effective_sides(kind, s);
        if sides.is_all() {
            let bound = match (raw.width_var, keyed_width) {
                (Some(var), _) => Some(self.tokens.px_floored(var)),
                (None, Some(name)) => {
                    el.set(name, px(s.width));
                    Some(format!("var({name}, {})", px(s.width)))
                }
                (None, None) => None,
            };
            // A stroke drawn over the children reads the frame's animated values.
            let inherited: Vec<&'static str> = keyed
                .iter()
                .map(|(_, n)| *n)
                .filter(|n| n.starts_with("--m-stroke") && el.style.iter().any(|(p, _)| p == n))
                .collect();
            // `k` times the stroke's width.
            let times = |k: f64| match &bound {
                Some(w) if k == 1.0 => w.clone(),
                Some(w) => format!("calc({w} * {})", fmt(k)),
                None => px(s.width * k),
            };
            let offset = match s.align {
                StrokeAlign::Inside => -1.0,
                StrokeAlign::Center => -0.5,
                StrokeAlign::Outside => 0.0,
            };
            // The canvas strokes a frame over its children, which paint over the
            // frame's own outline: the part inside the box goes on a last child,
            // the part outside stays on a clipping frame, which would clip it. A
            // video fill's `<video>` is such a child, on a rect or an ellipse too.
            let bare = node.children().is_empty() && !self.plays_video(node, size);
            // A scrolling frame's `overflow` clips its box as a clip does.
            let clips =
                node.clip() || node.play().scroll != mastik_core::prototype::ScrollAxis::None;
            let (own, over) = match (bare, clips, s.align) {
                (true, ..) => (Some((1.0, offset)), None),
                (false, true, StrokeAlign::Outside) => (Some((1.0, 0.0)), None),
                (false, true, StrokeAlign::Center) => (Some((0.5, 0.0)), Some((0.5, -0.5))),
                (false, ..) => (None, Some((1.0, offset))),
            };
            let outline = |el: &mut Element, (width, offset): (f64, f64)| {
                el.set("outline", format!("{} solid {c}", times(width)));
                if offset != 0.0 {
                    el.set("outline-offset", times(offset));
                }
            };
            if let Some(own) = own {
                outline(el, own);
            }
            over.map(|over| {
                let class = self
                    .file
                    .classes
                    .mint(&format!("{} stroke", el.class), "stroke");
                let mut e = Element::new("div", class);
                for (p, v) in [
                    ("position", "absolute"),
                    ("left", "0"),
                    ("top", "0"),
                    ("width", "100%"),
                    ("height", "100%"),
                    ("pointer-events", "none"),
                    // The frame's corners, which the outline follows.
                    ("border-radius", "inherit"),
                ] {
                    e.set(p, v);
                }
                for name in &inherited {
                    e.set(name, "inherit");
                }
                outline(&mut e, over);
                // No layer's name path: a merged set matches it as its own.
                e.key = Some((String::new(), usize::MAX));
                e
            })
        } else {
            el.set("box-sizing", "border-box");
            // A picture, mesh or gradient is framed on the whole box, not inside
            // the borders, which CSS's `padding-box` origin would shift it into.
            if framed {
                el.set("background-origin", "border-box");
            }
            let [t, r, b, l] = side_widths(sides, s.width);
            // A bound width is every drawn side's, but for custom widths, which
            // carry their own numbers.
            let even = !matches!(sides, StrokeSides::Custom { .. });
            let bound = raw.width_var.filter(|_| even);
            let keyed_width = keyed_width.filter(|_| even);
            if let Some(name) = keyed_width {
                el.set(name, px(s.width));
            }
            for (i, (w, prop)) in [
                (t, "border-top"),
                (r, "border-right"),
                (b, "border-bottom"),
                (l, "border-left"),
            ]
            .into_iter()
            .enumerate()
            {
                if w > 0.0 {
                    let width = match (bound, keyed_width) {
                        (Some(var), _) => self.tokens.px_floored(var),
                        (None, Some(name)) => format!("var({name}, {})", px(w)),
                        (None, None) => px(w),
                    };
                    el.set(prop, format!("{width} solid {c}"));
                    el.side_borders[i] = Some(width);
                }
            }
            None
        }
    }

    /// Whether [`Self::video_fill`] lays a `<video>` in `node`: its top visible
    /// fill is a video that plays as one.
    pub(super) fn plays_video(&self, node: &Node, size: Size) -> bool {
        let paint = mastik_core::paint_box::node_paint(self.doc, self.res, node.id())
            .unwrap_or_else(|| self.doc.resolved_paint(node.id(), node.paint()));
        let top = (paint.fills.iter().zip(&node.paint().fills))
            .filter(|(f, _)| f.visible)
            .map(|(_, s)| s)
            .next_back();
        match top.map(|s| &s.brush) {
            Some(BrushSource::Literal(Brush::Image(img))) => {
                matches!(image::video(self.doc, img, size), Some(Ok(_)))
            }
            _ => false,
        }
    }

    /// A `<video>` playing `node`'s top fill when that is a video, laid under
    /// its children: the `background` [`Self::paint`] wrote keeps the poster,
    /// shown until the video plays. A video under another fill, tiled or turned
    /// stays its poster, reported.
    pub(super) fn video_fill(&mut self, el: &Element, node: &Node, size: Size) -> Option<Element> {
        let paint = mastik_core::paint_box::node_paint(self.doc, self.res, node.id())
            .unwrap_or_else(|| self.doc.resolved_paint(node.id(), node.paint()));
        let stored = node.paint();
        let shown: Vec<_> = paint
            .fills
            .iter()
            .zip(&stored.fills)
            .filter(|(f, _)| f.visible)
            .map(|(_, s)| s)
            .collect();
        let mut out = None;
        for (i, s) in shown.iter().enumerate() {
            let BrushSource::Literal(Brush::Image(img)) = &s.brush else {
                continue;
            };
            let made = match image::video(self.doc, img, size) {
                None => continue,
                Some(_) if i + 1 < shown.len() => Err("a video under another fill".to_string()),
                Some(made) => made,
            };
            match made {
                Ok(v) => out = Some(self.video_element(el, img, v)),
                Err(why) => self.report.approximate(format!(
                    "{} {}: {why}, written as its poster",
                    kind_word(node),
                    label(node)
                )),
            }
        }
        out
    }

    /// The `<video>` for `v`, its file among the assets, inside a clipping box
    /// when it is cropped or the layer has per-side borders. Muted, looped and
    /// inline, as the canvas plays it, and autoplaying, which browsers allow a
    /// muted video.
    pub(super) fn video_element(
        &mut self,
        el: &Element,
        img: &mastik_core::ImageBrush,
        v: image::Video,
    ) -> Element {
        if !self.assets.iter().any(|(p, _)| *p == v.src)
            && let Some(bytes) = self.doc.image(&img.image.id).and_then(|e| e.bytes())
        {
            self.assets.push((v.src.clone(), bytes.to_vec()));
        }
        let class = self
            .file
            .classes
            .mint(&format!("{} video", el.class), "video");
        let mut video = Element::new("video", class);
        video.attrs = vec![
            ("src", v.src),
            ("poster", v.poster),
            ("autoplay", String::new()),
            ("muted", String::new()),
            ("loop", String::new()),
            ("playsinline", String::new()),
            ("aria-hidden", "true".into()),
        ];
        // No layer's name path: a merged set matches it as its own, apart from
        // the stroke drawn over the children.
        video.key = Some((String::new(), usize::MAX - 1));
        let whole = |e: &mut Element| {
            for (p, val) in [
                ("position", "absolute"),
                ("left", "0"),
                ("top", "0"),
                ("width", "100%"),
                ("height", "100%"),
                ("pointer-events", "none"),
                ("border-radius", "inherit"),
            ] {
                e.set(p, val);
            }
        };
        // Per-side borders, which an absolute child sits inside: the poster is
        // framed on the border box, so the video is too, clipped to the padding
        // box so the borders still draw over it, as the canvas strokes the fill.
        let [t, r, b, l] = el.side_borders.clone();
        let bordered = [&t, &r, &b, &l].iter().any(|w| w.is_some());
        // `calc()` takes no unitless 0.
        let less = |at: String, w: &Option<String>| match w {
            Some(w) if at == "0" => format!("calc(0px - {w})"),
            Some(w) => format!("calc({at} - {w})"),
            None => at,
        };
        let more = |at: &str, a: &Option<String>, b: &Option<String>| {
            let grow: Vec<&str> = [a, b].into_iter().flatten().map(String::as_str).collect();
            match grow.is_empty() {
                true => at.to_string(),
                false => format!("calc({at} + {})", grow.join(" + ")),
            }
        };
        let (fit, rect) = match v.place {
            image::VideoPlace::Cover | image::VideoPlace::Contain => {
                let fit = match v.place {
                    image::VideoPlace::Cover => "cover",
                    _ => "contain",
                };
                if !bordered {
                    whole(&mut video);
                    video.set("object-fit", fit);
                    return video;
                }
                let rect = [
                    less("0".into(), &l),
                    less("0".into(), &t),
                    more("100%", &l, &r),
                    more("100%", &t, &b),
                ];
                (fit, rect)
            }
            image::VideoPlace::Exact(at) => {
                let rect = [
                    less(px(at.x0), &l),
                    less(px(at.y0), &t),
                    px(at.width()),
                    px(at.height()),
                ];
                ("fill", rect)
            }
        };
        let class = self
            .file
            .classes
            .mint(&format!("{} video box", el.class), "box");
        let mut clip = Element::new("div", class);
        whole(&mut clip);
        clip.set("overflow", "hidden");
        clip.key = video.key.clone();
        let [left, top, width, height] = rect;
        video.set("position", "absolute");
        for (p, val) in [
            ("left", left),
            ("top", top),
            ("width", width),
            ("height", height),
        ] {
            video.set(p, val);
        }
        video.set("object-fit", fit);
        clip.children.push(Child::Element(Box::new(video)));
        clip
    }

    /// The effect stack as `filter`: blurs first, the one drop shadow after, as
    /// the model casts shadows from the blurred layer.
    /// A keyed number or colour reads its custom property, the design value set
    /// beside it; a blur's radius is halved into CSS's deviation in `calc()`.
    pub(super) fn effects(&mut self, el: &mut Element, node: &Node) {
        use mastik_core::motion::Property as Animated;
        let effects = self.doc.resolved_effects(node.id(), node.effects());
        // Resolved for the numbers, stored for the bindings, item for item.
        let both: Vec<_> = effects
            .iter()
            .zip(node.effects())
            .filter(|(e, _)| e.visible)
            .map(|(e, s)| (e.kind.clone(), s.vars, s.id))
            .collect();
        let keyed = self.value_vars(node);
        let mut designs: Vec<(&'static str, String)> = Vec::new();
        let mut through = |p: Animated, value: String| match keyed.iter().find(|(q, _)| *q == p) {
            Some((_, name)) => {
                designs.push((name, value.clone()));
                format!("var({name}, {value})")
            }
            None => value,
        };
        let half = fmt(mastik_core::effect::BLUR_DEVIATION);
        // A radius as CSS's blur takes it: its deviation, or the keyed radius
        // `written` through its property, halved.
        let deviation = |written: String, radius: f64| match written.starts_with("var(") {
            true => format!("calc({written} * {half})"),
            false => px(mastik_core::effect::deviation(radius)),
        };
        let mut parts = Vec::new();
        for (kind, vars, id) in &both {
            if let EffectKind::LayerBlur { radius, .. } = kind {
                let blur = match vars[EFFECT_BLUR] {
                    Some(v) => format!("calc({} * {half})", self.tokens.px_floored(v)),
                    None => deviation(through(Animated::Blur(*id), px(*radius)), *radius),
                };
                parts.push(format!("blur({blur})"));
            }
        }
        for (kind, vars, id) in &both {
            if let EffectKind::DropShadow(s) = kind {
                let x = match vars[EFFECT_X] {
                    Some(v) => self.tokens.px(v),
                    None => through(Animated::ShadowX(*id), px(s.offset.x)),
                };
                let y = match vars[EFFECT_Y] {
                    Some(v) => self.tokens.px(v),
                    None => through(Animated::ShadowY(*id), px(s.offset.y)),
                };
                let blur = match vars[EFFECT_BLUR] {
                    Some(v) => format!("calc({} * {half})", self.tokens.px_floored(v)),
                    None => deviation(through(Animated::ShadowBlur(*id), px(s.blur)), s.blur),
                };
                let colour = through(Animated::ShadowColor(*id), css::color(s.color, 1.0));
                parts.push(format!("drop-shadow({x} {y} {blur} {colour})"));
            }
        }
        if !parts.is_empty() {
            el.set("filter", parts.join(" "));
        }
        let mut backdrop: Vec<String> = Vec::new();
        for (kind, vars, id) in &both {
            if let EffectKind::BackgroundBlur { radius, .. } = kind {
                backdrop.push(match vars[EFFECT_BLUR] {
                    Some(v) => format!("blur(calc({} * {half}))", self.tokens.px_floored(v)),
                    None => format!(
                        "blur({})",
                        deviation(through(Animated::Blur(*id), px(*radius)), *radius)
                    ),
                });
            }
        }
        if !backdrop.is_empty() {
            el.set("backdrop-filter", backdrop.join(" "));
        }
        for (name, value) in designs {
            el.set(name, value);
        }
    }

    /// A container's own layout declarations; `bound` its gap and padding
    /// bindings, in `Display::spacing`'s order.
    pub(super) fn display(
        &mut self,
        el: &mut Element,
        display: &Display,
        bound: [Option<VarId>; 6],
    ) {
        let pad = display.padding();
        let (column_gap, row_gap) = display.gaps();
        match display {
            Display::Flex(f) => {
                el.set("display", "flex");
                // A direction or wrap bound to a string that holds only their
                // words is its token, written bare (`tokens::keywords`).
                let direction = f
                    .direction_var
                    .filter(|v| self.tokens.keywords(self.doc, *v));
                let wrap = f.wrap_var.filter(|v| self.tokens.keywords(self.doc, *v));
                // Scoped wider, the string's words are not CSS's: drawn as now.
                let loose = [(f.direction_var, direction), (f.wrap_var, wrap)]
                    .into_iter()
                    .any(|(b, k)| k.is_none() && b.is_some_and(|v| tokens::varies(self.doc, v)));
                if loose {
                    self.report.approximate(
                        "a flex direction or wrap is bound to a string scoped wider than \
                         them, and written for one mode"
                            .to_string(),
                    );
                }
                match direction {
                    Some(v) => el.set("flex-direction", self.tokens.var(v)),
                    None if f.direction != FlexDirection::Row => {
                        el.set("flex-direction", f.direction.css())
                    }
                    None => {}
                }
                match wrap {
                    Some(v) => el.set("flex-wrap", self.tokens.var(v)),
                    None if f.wrap != FlexWrap::NoWrap => el.set("flex-wrap", f.wrap.css()),
                    None => {}
                }
                el.set("justify-content", justify(f.justify_content));
                el.set("align-items", align_items(f.align_items));
                if f.wrap != FlexWrap::NoWrap || wrap.is_some() {
                    el.set("align-content", align_content(f.align_content));
                }
            }
            Display::Grid(g) => {
                el.set("display", "grid");
                el.set("grid-template-columns", container::tracks_css(&g.columns));
                el.set("grid-template-rows", container::tracks_css(&g.rows));
                if !g.areas.is_empty() {
                    el.set(
                        "grid-template-areas",
                        container::areas_css(
                            &writable_areas(&g.areas),
                            container::track_count(&g.columns),
                            container::track_count(&g.rows),
                        ),
                    );
                }
                if g.auto_flow != GridAutoFlow::Row {
                    el.set("grid-auto-flow", "column");
                }
                el.set("justify-content", align_content(g.justify_content));
                if let Some(j) = g.justify_items {
                    el.set("justify-items", align_items(j));
                }
                if let Some(a) = g.align_items {
                    el.set("align-items", align_items(a));
                }
                el.set("align-content", align_content(g.align_content));
            }
        }
        let mut length = |v: f64, var: Option<VarId>| match var {
            Some(var) => Some(self.tokens.px(var)),
            None => (v != 0.0).then(|| px(v)),
        };
        if let Some(g) = length(column_gap, bound[0]) {
            el.set("column-gap", g);
        }
        if let Some(g) = length(row_gap, bound[1]) {
            el.set("row-gap", g);
        }
        let sides: Vec<Option<String>> = (0..4).map(|i| length(pad[i], bound[2 + i])).collect();
        if sides.iter().any(Option::is_some) {
            el.set(
                "padding",
                sides
                    .into_iter()
                    .map(|s| s.unwrap_or_else(|| "0".into()))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }

    /// The element `node` is written as, or `None` for Automatic. One HTML
    /// refuses where the layer now sits — a later move can put a link in a
    /// button the menu never would — is written as Automatic, and reported.
    pub(super) fn element_of(&mut self, node: &Node) -> Option<HtmlElement> {
        use HtmlElement as H;
        let offered = mastik_core::element::offered(node.kind())?;
        let e = node.element().filter(|e| offered.contains(e))?;
        let around = |f: &dyn Fn(HtmlElement) -> bool| self.file.inside.iter().any(|a| f(*a));
        let why = if around(&|a| a == H::Button) {
            Some("inside a button, which holds only text and pictures".to_string())
        } else if e.interactive() && around(&|a| a.interactive()) {
            Some("a button or a link cannot sit inside another".into())
        } else if e == H::Main && self.file.main_written {
            Some("a page has one main".into())
        } else if e == H::Main && around(&|a| a.bars_main()) {
            Some("the main sits only inside plain boxes".into())
        } else if matches!(e, H::Header | H::Footer)
            && around(&|a| matches!(a, H::Header | H::Footer))
        {
            Some("a header or footer cannot sit inside another".into())
        } else {
            None
        };
        if let Some(why) = why {
            self.report.element(format!(
                "{}: written as Automatic, not <{}>: {why}",
                label(node),
                e.tag()
            ));
            return None;
        }
        if e == H::Main {
            self.file.main_written = true;
        }
        Some(e)
    }

    /// Write `el`, drawn for `node`, as `e`: its tag, the attributes and the
    /// resets that make it draw as the `div` it replaces, and phrasing content
    /// inside a button or a heading. A layer drawn as a picture keeps its tag.
    pub(super) fn write_element(&mut self, el: &mut Element, node: &Node, e: HtmlElement) {
        use HtmlElement as H;
        if el.markup.is_some() || el.tag == "img" {
            self.report.element(format!(
                "{}: drawn as a picture, so not written as <{}>",
                label(node),
                e.tag()
            ));
            // A picture holds no layers, so the page's main is still to come.
            if e == H::Main {
                self.file.main_written = false;
            }
            return;
        }
        el.tag = e.tag();
        match e {
            H::Button => {
                el.attrs.insert(0, ("type", "button".into()));
                // A text style's class sets the face, which `font` would undo.
                let reset: Vec<_> = BUTTON_RESET
                    .iter()
                    .filter(|(p, _)| el.text_class.is_none() || *p != "font")
                    .copied()
                    .collect();
                reset_first(el, &reset);
                phrasing(el);
            }
            H::Link => {
                if !node.href().is_empty() {
                    el.attrs.push(("href", node.href().to_string()));
                }
                reset_first(el, LINK_RESET);
            }
            H::List => {
                reset_first(
                    el,
                    &[("list-style", "none"), ("margin", "0"), ("padding", "0")],
                );
                self.items(el);
            }
            e if e.heading() => {
                reset_first(el, &[("margin", "0")]);
                phrasing(el);
            }
            _ => {}
        }
    }

    /// A list's children as its items: one written as a plain box becomes the
    /// `li`; any other (an element of its own, a picture, a use) is wrapped in
    /// one that draws no box of its own. The export's own drawing aids (an
    /// outline box, a video) are no items and are hidden from assistive
    /// technology.
    pub(super) fn items(&mut self, list: &mut Element) {
        for c in &mut list.children {
            let Child::Element(e) = c else { continue };
            // The outline box is keyed `usize::MAX`, the video `usize::MAX - 1`; a
            // layer with no name keys a small step, so is still an item.
            if e.key
                .as_ref()
                .is_some_and(|(name, step)| name.is_empty() && *step >= usize::MAX - 1)
            {
                if !e.attrs.iter().any(|(k, _)| *k == "aria-hidden") {
                    e.attrs.push(("aria-hidden", "true".into()));
                }
                continue;
            }
            if e.tag == "div" && e.markup.is_none() && e.instance.is_none() {
                e.tag = "li";
                continue;
            }
            let mut li = Element::new(
                "li",
                self.file.classes.mint(&format!("{} item", e.class), "item"),
            );
            li.set("display", "contents");
            li.children.push(Child::Element(e.clone()));
            *c = Child::Element(Box::new(li));
        }
    }
}

/// The grid areas `grid-template-areas` can write: each one the operation would
/// take (`GridArea::is_valid`), but for a later one of a name already kept or
/// sharing a cell with one, which only a file carries and which would make the
/// template one a browser refuses or redraws (`container::areas_are_valid`).
fn writable_areas(areas: &[container::GridArea]) -> Vec<container::GridArea> {
    let mut out: Vec<container::GridArea> = Vec::new();
    for a in areas.iter().filter(|a| a.is_valid()) {
        if out.iter().all(|k| k.name != a.name && !k.overlaps(a)) {
            out.push(*a);
        }
    }
    out
}

/// [`axis`], with auto margins between its two insets placed as core places
/// them (`container::Insets`): pushing the box against one inset, or centring it
/// between the two even when it overflows them, where CSS's own auto margins
/// would leave an overflowing box at its start. A push is the far inset alone; a
/// centre is the midpoint, the box drawn back by half its size through
/// `translate`. Answers whether both insets are set, and whether it centres.
fn margined_axis(
    el: &mut Element,
    (start, end): (&'static str, &'static str),
    (a, b): (Option<LengthPct>, Option<LengthPct>),
    auto: (bool, bool),
    slot: f64,
) -> (bool, bool) {
    match (a, b, auto) {
        (Some(a), Some(b), (true, true)) => {
            let mid = match (a, b) {
                (LengthPct::Percent(a), LengthPct::Percent(b)) => {
                    format!("{}%", fmt((a + 100.0 - b) / 2.0))
                }
                _ => format!("calc(({} + 100% - {}) / 2)", length_pct(a), length_pct(b)),
            };
            el.set(start, mid);
            (true, true)
        }
        (Some(_), Some(b), (true, false)) => {
            el.set(end, length_pct(b));
            (true, false)
        }
        (Some(a), Some(_), (false, true)) => {
            el.set(start, length_pct(a));
            (true, false)
        }
        _ => (axis(el, start, end, a, b, slot), false),
    }
}

fn dimension(d: Dimension) -> String {
    match d {
        Dimension::Auto => "auto".into(),
        Dimension::Px(v) => px(v),
        Dimension::Percent(v) => format!("{}%", fmt(v)),
        Dimension::FitContent => "fit-content".into(),
    }
}

/// A group's size: `auto` is the model's hug, which on a block is `fit-content`.
fn hug(d: Dimension) -> String {
    match d {
        Dimension::Auto => "fit-content".into(),
        d => dimension(d),
    }
}

/// A frame's size: its own unless its `LayoutItem` asks otherwise.
fn own_or(d: Dimension, own: f64) -> String {
    match d {
        Dimension::Auto => px(own),
        d => dimension(d),
    }
}

fn side_widths(sides: StrokeSides, width: f64) -> [f64; 4] {
    sides.widths(width).map(|w| w.unwrap_or(0.0))
}

fn align_items(a: AlignItems) -> &'static str {
    match a {
        AlignItems::Stretch => "stretch",
        AlignItems::Start => "flex-start",
        AlignItems::End => "flex-end",
        AlignItems::Center => "center",
        AlignItems::Baseline => "baseline",
    }
}

fn align_content(a: AlignContent) -> &'static str {
    match a {
        AlignContent::Stretch => "stretch",
        AlignContent::Start => "flex-start",
        AlignContent::End => "flex-end",
        AlignContent::Center => "center",
        AlignContent::SpaceBetween => "space-between",
        AlignContent::SpaceAround => "space-around",
        AlignContent::SpaceEvenly => "space-evenly",
    }
}

/// CSS's nearest case transform for `case`, `None` for none.
fn text_transform(case: mastik_core::TextCase) -> Option<&'static str> {
    match case {
        mastik_core::TextCase::Original => None,
        mastik_core::TextCase::Upper => Some("uppercase"),
        mastik_core::TextCase::Lower => Some("lowercase"),
        mastik_core::TextCase::Title => Some("capitalize"),
    }
}
