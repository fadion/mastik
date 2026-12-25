//! The tree walk: [`Builder`]'s recursion over the elements, the clip and mask
//! wrappers, `<use>`, every shape element, and the paint, stroke and chrome a built
//! node is given.

use super::*;

impl<'d, 'input> Builder<'_, 'd, 'input> {
    pub(super) fn skip(&mut self, name: &str) {
        if !self.skipped.iter().any(|s| s == name) {
            self.skipped.push(name.to_string());
        }
    }

    /// Report a feature read but not exactly: unlike [`Self::skip`], it is there and
    /// slightly wrong.
    pub(super) fn approximate(&mut self, name: &str) {
        if !self.approximated.iter().any(|s| s == name) {
            self.approximated.push(name.to_string());
        }
    }

    /// Walk `el`'s element children into `parent`, in document order (this app's
    /// bottom-to-top child order). The one choke point of the element recursion, so
    /// the depth bound lives here.
    pub(super) fn children(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        parent: NodeId,
        inherited: &Style,
    ) {
        if self.depth >= MAX_SVG_NESTING {
            self.skip("deeply nested elements");
            return;
        }
        self.depth += 1;
        for child in el.children() {
            if !self.visit(1) {
                break;
            }
            if child.is_element() {
                self.node(child, parent, inherited);
            }
        }
        self.depth -= 1;
    }

    /// One element wrapped in a group with its clip beneath it.
    ///
    /// A mask node clips the siblings above it, so a wrapper holding `[clip, content]`
    /// is `clip-path`; the transform goes on both children, since `userSpaceOnUse`
    /// includes the element's own. `<mask>` is [`MaskMode::Luminance`], or
    /// [`MaskMode::Alpha`] under `mask-type: alpha`, as SVG's.
    #[allow(clippy::too_many_arguments)]
    fn masked(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        def: roxmltree::Node<'d, 'input>,
        mode: MaskMode,
        attr: &str,
        parent: NodeId,
        inherited: &Style,
        ignore: &[&str],
    ) -> Option<NodeId> {
        // A container clips itself rather than getting a wrapper (Figma's outermost
        // `<g>` carries `clip-path`) — unless the other clip attribute is still to be
        // consumed: two masks in one parent are two runs, so one would do nothing.
        let other = if attr == "clip-path" {
            "mask"
        } else {
            "clip-path"
        };
        // Nor when it carries a filter: SVG filters before it clips, so the
        // effect belongs on the element inside the wrapper, not on the clipped
        // container, where a blur or shadow would spill past the clip.
        let filtered =
            property(el, "filter", &self.gradients.css).is_some_and(|v| v.trim() != "none");
        let pending = !ignore.contains(&other)
            && property(el, other, &self.gradients.css).is_some_and(|v| v.trim() != "none");
        let hoist = matches!(el.tag_name().name(), "g" | "a" | "svg") && !pending && !filtered;

        let mut ig: Vec<&str> = ignore.to_vec();
        ig.push(attr);

        let index = self.index_in(parent);
        let wrapper = if hoist {
            // `CreateNode`'s index inserts, so the clip at 0 lands beneath its children.
            self.node_ignoring(el, parent, inherited, &ig)?
        } else {
            let wrapper = self.ids.mint();
            self.push(Operation::CreateNode {
                id: wrapper,
                parent,
                index,
                kind: NodeKind::Group,
                transform: None,
                name: element_name(el),
            });
            wrapper
        };
        // Before its mask, which goes beneath it whenever it is built: the element's
        // `transform-box` may be its own geometry, known once it is.
        if !hoist {
            self.node_ignoring(el, wrapper, inherited, &ig);
        }
        let transform = (!hoist).then(|| self.transform_of(el));
        let empty = self.mask_under(el, def, mode, attr, wrapper, transform);

        if empty {
            self.push(Operation::SetVisible {
                id: wrapper,
                visible: false,
            });
        }
        Some(wrapper)
    }

    /// `def`'s contents built as the mask node at the bottom of `wrapper`, under
    /// `transform`; `attr` is the attribute that named it, on `el`. True when the
    /// def is a clip enclosing nothing, which clips its element away: a shape mask
    /// with no outline masks nothing, so the caller hides the element instead.
    pub(super) fn mask_under(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        def: roxmltree::Node<'d, 'input>,
        mode: MaskMode,
        attr: &str,
        wrapper: NodeId,
        transform: Option<Affine>,
    ) -> bool {
        // `objectBoundingBox` units are read as user space and reported: resolving
        // them needs the referencing element's bounds, which do not exist yet.
        let units = if attr == "clip-path" {
            "clipPathUnits"
        } else {
            "maskContentUnits"
        };
        if def.attribute(units) == Some("objectBoundingBox") {
            self.approximate(attr);
        }

        // A `<clipPath>`'s own transform maps its contents into the element's space.
        let own = (def.tag_name().name() == "clipPath"
            && property(def, "transform", &self.gradients.css).is_some())
        .then(|| self.transform_of(def));
        let transform = match (transform, own) {
            (Some(t), Some(o)) => Some(t * o),
            (t, o) => t.or(o),
        };
        let clip = self.ids.mint();
        self.push(Operation::CreateNode {
            id: clip,
            parent: wrapper,
            index: 0,
            kind: NodeKind::Group,
            transform,
            name: Some(if attr == "clip-path" { "Clip" } else { "Mask" }.to_string()),
        });
        self.push(Operation::SetMask {
            id: clip,
            mask: true,
        });
        // A `<mask>` reads its brightness unless its `mask-type` says alpha.
        let mode = match mode {
            MaskMode::Shape => MaskMode::Shape,
            MaskMode::Alpha | MaskMode::Luminance => {
                match property(def, "mask-type", &self.gradients.css).map(str::trim) {
                    Some("alpha") => MaskMode::Alpha,
                    _ => MaskMode::Luminance,
                }
            }
        };
        if mode != MaskMode::default() {
            self.push(Operation::SetMaskMode { id: clip, mode });
        }

        // The clip's contents inherit from the def, not the element it clips (a
        // `<mask>` conventionally carries `fill="white"` itself).
        let seed = resolve(def, &Style::initial(), &self.gradients);
        let was = self.in_clip;
        let ink = self.clip_ink;
        self.in_clip = mode == MaskMode::Shape;
        // A clip on a `<clipPath>` itself would intersect it; the model's shape mask
        // holds one outline, so it is dropped and reported.
        if self.in_clip
            && property(def, "clip-path", &self.gradients.css).is_some_and(|v| v.trim() != "none")
        {
            self.skip("clip-path on a clipPath");
        }
        let from = self.ops.len();
        self.children(def, clip, &seed);
        self.in_clip = was;
        if mode != MaskMode::Shape {
            self.mask_region(el, def, clip, from);
        }
        mode == MaskMode::Shape && self.clip_ink == ink
    }

    /// Clip the mask group `clip`, whose contents are the operations past `from`, to
    /// the region its `<mask>` states on `el`, when that cuts any of them.
    ///
    /// The region is a share of the element's box unless `maskUnits` says otherwise;
    /// one that holds that whole box cuts nothing the element draws in it, the default
    /// among them. One that does not needs the box, known for a shape alone.
    fn mask_region(
        &mut self,
        el: roxmltree::Node<'_, '_>,
        def: roxmltree::Node<'_, '_>,
        clip: NodeId,
        from: usize,
    ) {
        let user = def.attribute("maskUnits").map(str::trim) == Some("userSpaceOnUse");
        let of = match user {
            true => self.gradients.viewport.get(),
            false => Some(Size::new(1.0, 1.0)),
        };
        // A default is a percentage of the viewport, which a file may not declare.
        if of.is_none()
            || !["x", "y", "width", "height"]
                .iter()
                .any(|a| def.has_attribute(*a))
        {
            return;
        }
        let em = font_size_of(def, &self.gradients.css);
        let read = |name: &str, axis: Axis, default: &str| {
            let v = def.attribute(name).unwrap_or(default);
            length(v, em, of, axis).or_else(|| length(default, em, of, axis))
        };
        let (Some(x), Some(y), Some(w), Some(h)) = (
            read("x", Axis::X, "-10%"),
            read("y", Axis::Y, "-10%"),
            read("width", Axis::X, "120%"),
            read("height", Axis::Y, "120%"),
        ) else {
            return;
        };
        let region = kurbo::Rect::from_origin_size((x, y), Size::new(w.max(0.0), h.max(0.0)));
        let holds = |b: kurbo::Rect| region.union(b) == region;
        let region = match (user, self.own_boxes.get(&el.id())) {
            (true, _) => region,
            (false, _) if holds(kurbo::Rect::new(0.0, 0.0, 1.0, 1.0)) => return,
            (false, Some(b)) => kurbo::Rect::new(
                b.x0 + region.x0 * b.width(),
                b.y0 + region.y0 * b.height(),
                b.x0 + region.x1 * b.width(),
                b.y0 + region.y1 * b.height(),
            ),
            (false, None) => {
                self.approximate("mask (region)");
                return;
            }
        };
        let drawn = self.drawn_box(clip, from);
        if drawn.is_some_and(|b| region.union(b) == region) || !region.is_finite() {
            return;
        }
        self.clip_to(clip, region);
    }

    /// The box the operations past `from` draw in `group`'s own space, read off a
    /// document of their own; `None` when they draw nothing or do not apply there.
    fn drawn_box(&self, group: NodeId, from: usize) -> Option<kurbo::Rect> {
        let mut doc = crate::Document::new(group);
        let ops = self.ops.get(from..)?.to_vec();
        doc.apply(&crate::op::Transaction(ops)).ok()?;
        let res = crate::Resolved::rebuild(&doc);
        let children = doc.get(group)?.children().iter();
        children
            .filter_map(|id| res.ink_bounds(*id))
            .reduce(|a, b| a.union(b))
    }

    /// The root's CSS background, as a rect over its viewport `area` at the bottom of
    /// `group`. Any but a plain colour, or one with no viewport to fill, is reported.
    pub(super) fn background(
        &mut self,
        root: roxmltree::Node<'_, '_>,
        group: NodeId,
        area: Option<kurbo::Rect>,
    ) {
        let css = &self.gradients.css;
        let Some(v) = declared(root, "background-color", css)
            .or_else(|| declared(root, "background", css))
            .filter(|v| !matches!(v.trim(), "none" | "transparent" | "inherit" | "initial"))
        else {
            return;
        };
        let current = is_current_color(v).then(|| {
            property(root, "color", css)
                .and_then(parse_paint_color)
                .unwrap_or(Color::BLACK)
        });
        let (Some(color), Some(area)) = (current.or_else(|| parse_paint_color(v)), area) else {
            self.skip("background");
            return;
        };
        let id = self.ids.mint();
        self.push(Operation::CreateNode {
            id,
            parent: group,
            index: 0,
            kind: NodeKind::Rect {
                size: area.size(),
                corner_radii: kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(area.origin().to_vec2())),
            name: Some("Background".to_string()),
        });
        self.push(Operation::SetFills {
            id,
            fills: crate::item::keyed_by_position([Fill {
                brush: crate::image::Brush::Solid(color).into(),
                visible: true,
            }]),
        });
    }

    /// Clip `group`'s contents to `rect`, as a shape mask at its bottom.
    fn clip_to(&mut self, group: NodeId, rect: kurbo::Rect) {
        let clip = self.ids.mint();
        self.push(Operation::CreateNode {
            id: clip,
            parent: group,
            index: 0,
            kind: NodeKind::Rect {
                size: rect.size(),
                corner_radii: kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(rect.origin().to_vec2())),
            name: Some("Clip".to_string()),
        });
        self.push(Operation::SetMask {
            id: clip,
            mask: true,
        });
    }

    /// The one way an operation joins the transaction, so [`Self::child_counts`]
    /// cannot fall out of step with [`Self::ops`].
    pub(super) fn push(&mut self, op: Operation) {
        if let Operation::CreateNode { parent, .. } = &op {
            *self.child_counts.entry(*parent).or_insert(0) += 1;
            self.created += 1;
        }
        self.ops.push(op);
    }

    /// Charge `nodes` XML nodes about to be walked to [`MAX_SVG_VISITS`]; `false`,
    /// with the skip reported, once that budget is spent.
    pub(super) fn visit(&mut self, nodes: usize) -> bool {
        self.visited = self.visited.saturating_add(nodes);
        !self.out_of_budget()
    }

    /// Whether the node budget ([`MAX_SVG_NODES`]) or the walk's ([`MAX_SVG_VISITS`])
    /// is spent. Asked at the top of [`Self::node_ignoring`], not at each push, so the
    /// last element built is whole.
    fn out_of_budget(&mut self) -> bool {
        if self.created >= MAX_SVG_NODES || self.visited > MAX_SVG_VISITS {
            self.skip("too many elements");
            return true;
        }
        false
    }

    /// Charge `bytes` a node is about to carry to [`MAX_SVG_CARRIED`]; `false`, with
    /// the skip reported, once that budget is spent. `0` asks whether it already is,
    /// before the work of parsing what would be charged.
    pub(super) fn carry(&mut self, bytes: usize) -> bool {
        self.carried = self.carried.saturating_add(bytes);
        if self.carried > MAX_SVG_CARRIED {
            self.skip("too many elements");
            return false;
        }
        true
    }

    /// The next child index under `parent`. Read before the `CreateNode` it indexes,
    /// never after: [`Self::push`] bumps the count.
    pub(super) fn index_in(&self, parent: NodeId) -> usize {
        self.child_counts.get(&parent).copied().unwrap_or(0)
    }

    fn node(&mut self, el: roxmltree::Node<'d, 'input>, parent: NodeId, inherited: &Style) {
        self.node_ignoring(el, parent, inherited, &[]);
    }

    /// [`Self::node`], with the clip attributes a wrapper has already consumed.
    ///
    /// `ignore` stops the recursion: [`Self::masked`] builds the element again inside
    /// its wrapper and it still carries the attribute that sent it there.
    fn node_ignoring(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        parent: NodeId,
        inherited: &Style,
        ignore: &[&str],
    ) -> Option<NodeId> {
        // An element of another namespace is not SVG's, and SVG renders none of it. The
        // root's own counts as SVG's: HTML draws an inline `<svg>` whatever its
        // `xmlns` says, so a mistyped one reaches the clipboard.
        let foreign =
            (el.tag_name().namespace()).is_some_and(|ns| ns != SVG_NS && self.root_ns != Some(ns));
        // Definitions are read by lookup, never walked: `<symbol>` is drawn only
        // through a `<use>`, and the rest are found by id wherever they sit, and
        // reported where they are used if at all. Turned away before their style is
        // resolved, which is the walk's cost.
        let defines = matches!(
            el.tag_name().name(),
            "defs"
                | "title"
                | "desc"
                | "metadata"
                | "symbol"
                | "style"
                | "clipPath"
                | "mask"
                | "linearGradient"
                | "radialGradient"
                | "filter"
                | "marker"
                | "pattern"
        );
        if foreign || defines || self.out_of_budget() || self.collapsed(el) {
            return None;
        }
        let mut style = resolve(el, inherited, &self.gradients);
        if self.in_clip && !self.clip_member(el, &mut style) {
            return None;
        }
        // `clip-path` goes first: an element with both is clipped, then masked, one
        // wrapper each. Read as properties, since `style="clip-path:url(#c)"` is legal.
        for (attr, mode) in [
            ("clip-path", MaskMode::Shape),
            ("mask", MaskMode::Luminance),
        ] {
            if ignore.contains(&attr) {
                continue;
            }
            // A clip member's own clip would intersect its outline alone; the
            // model's shape mask unions its members' outlines and holds no more.
            if self.in_clip && attr == "clip-path" {
                if property(el, attr, &self.gradients.css).is_some_and(|v| v.trim() != "none") {
                    self.skip("clip-path inside a clipPath");
                }
                continue;
            }
            // `none` is the initial value; reporting it as a dropped clip would be noise.
            let Some(value) =
                property(el, attr, &self.gradients.css).filter(|v| v.trim() != "none")
            else {
                continue;
            };
            if let Some(def) = self.gradients.clip(value) {
                return self.masked(el, def, mode, attr, parent, inherited, ignore);
            }
            // SVG does not render an element with an unresolvable `clip-path`; drawing
            // it unclipped is friendlier, so it is reported rather than obeyed.
            self.skip(attr);
        }
        let index = self.index_in(parent);

        match el.tag_name().name() {
            // Containers. `<a>` is a group; its href is not held.
            "g" | "a" | "svg" => {
                let outer_viewport = self.gradients.viewport.get();
                let transform = match el.tag_name().name() {
                    "svg" => self.nested_viewport(el, style.font_size),
                    _ => self.transform_of(el),
                };
                let id = self.ids.mint();
                self.push(Operation::CreateNode {
                    id,
                    parent,
                    index,
                    kind: NodeKind::Group,
                    transform: Some(transform),
                    name: element_name(el),
                });
                self.chrome(el, id, style.current, false, None);
                self.children(el, id, &style);
                self.gradients.viewport.set(outer_viewport);
                Some(id)
            }
            // A group drawing its first child whose conditions pass, as a
            // browser does: Illustrator puts its artwork after a
            // `requiredExtensions` branch, which no viewer here supports. A
            // `systemLanguage` passes, so the first language listed is drawn.
            "switch" => {
                let id = self.ids.mint();
                let transform = self.transform_of(el);
                self.push(Operation::CreateNode {
                    id,
                    parent,
                    index,
                    kind: NodeKind::Group,
                    transform: Some(transform),
                    name: element_name(el),
                });
                self.chrome(el, id, style.current, false, None);
                if !self.visit(el.children().count()) {
                    return Some(id);
                }
                let branches: Vec<_> = el.children().filter(roxmltree::Node::is_element).collect();
                let passes = |b: &roxmltree::Node<'_, '_>| {
                    b.attribute("requiredExtensions")
                        .is_none_or(|v| v.trim().is_empty())
                };
                if let Some(b) = branches.iter().find(|b| passes(b)) {
                    if branches.iter().filter(|b| passes(b)).count() > 1 {
                        self.approximate("switch (first branch only)");
                    }
                    self.node(*b, id, &style);
                }
                Some(id)
            }
            "use" => self.use_element(el, parent, index, &style),
            "rect" => {
                let em = style.font_size;
                let (Some(w), Some(h)) = (
                    self.len(el, "width", em, Axis::X),
                    self.len(el, "height", em, Axis::Y),
                ) else {
                    return None;
                };
                if w <= 0.0 || h <= 0.0 {
                    return None;
                }
                let x = self.len(el, "x", em, Axis::X).unwrap_or(0.0);
                let y = self.len(el, "y", em, Axis::Y).unwrap_or(0.0);
                // `rx`/`ry` default to each other, and each clamps to half its own side.
                let rx = self.len(el, "rx", em, Axis::X);
                let ry = self.len(el, "ry", em, Axis::Y);
                let (rx, ry) = match (rx, ry) {
                    (Some(a), Some(b)) => (a, b),
                    (Some(a), None) | (None, Some(a)) => (a, a),
                    (None, None) => (0.0, 0.0),
                };
                let rx = rx.max(0.0).min(w * 0.5);
                let ry = ry.max(0.0).min(h * 0.5);
                let rect = kurbo::Rect::from_origin_size((x, y), Size::new(w, h));
                Some(self.rounded_rect(el, parent, index, rect, (rx, ry), &style))
            }
            "circle" | "ellipse" => {
                let em = style.font_size;
                let (rx, ry) = if el.tag_name().name() == "circle" {
                    let r = self.len(el, "r", em, Axis::Other).unwrap_or(0.0);
                    (r, r)
                } else {
                    // SVG 2: a missing or negative radius is `auto`, the other one.
                    let rx = self.len(el, "rx", em, Axis::X).filter(|r| *r >= 0.0);
                    let ry = self.len(el, "ry", em, Axis::Y).filter(|r| *r >= 0.0);
                    match (rx, ry) {
                        (Some(a), Some(b)) => (a, b),
                        (Some(a), None) | (None, Some(a)) => (a, a),
                        (None, None) => (0.0, 0.0),
                    }
                };
                // A radius may be finite and twice it not.
                let drawn = |r: f64| r > 0.0 && (r * 2.0).is_finite();
                if !drawn(rx) || !drawn(ry) {
                    return None;
                }
                let cx = self.len(el, "cx", em, Axis::X).unwrap_or(0.0);
                let cy = self.len(el, "cy", em, Axis::Y).unwrap_or(0.0);
                Some(self.shape(
                    el,
                    parent,
                    index,
                    NodeKind::Ellipse {
                        size: Size::new(rx * 2.0, ry * 2.0),
                        arc: crate::node::EllipseArc::default(),
                    },
                    // Our ellipse is a box at the origin; SVG's is a centre and radii.
                    Affine::translate((cx - rx, cy - ry)),
                    &style,
                ))
            }
            "line" => {
                let em = style.font_size;
                let x1 = self.len(el, "x1", em, Axis::X).unwrap_or(0.0);
                let y1 = self.len(el, "y1", em, Axis::Y).unwrap_or(0.0);
                let x2 = self.len(el, "x2", em, Axis::X).unwrap_or(0.0);
                let y2 = self.len(el, "y2", em, Axis::Y).unwrap_or(0.0);
                if !(x2 - x1).is_finite() || !(y2 - y1).is_finite() {
                    return None;
                }
                Some(self.shape(
                    el,
                    parent,
                    index,
                    NodeKind::Line {
                        end: Point::new(x2 - x1, y2 - y1),
                    },
                    Affine::translate((x1, y1)),
                    &style,
                ))
            }
            // A point list is a `Path`: `NodeKind::Polygon` is a regular n-gon, which
            // would regularize an arbitrary outline.
            "polygon" | "polyline" => {
                if !self.carry(0) {
                    return None;
                }
                let pts = numbers(el.attribute("points").unwrap_or_default());
                if pts.len() < 4 {
                    return None;
                }
                if !self.carry(pts.len() / 2 * std::mem::size_of::<kurbo::PathEl>()) {
                    return None;
                }
                let mut path = BezPath::new();
                path.move_to(Point::new(pts[0], pts[1]));
                for p in pts[2..].as_chunks::<2>().0 {
                    path.line_to(Point::new(p[0], p[1]));
                }
                if el.tag_name().name() == "polygon" {
                    path.close_path();
                }
                Some(self.shape(
                    el,
                    parent,
                    index,
                    NodeKind::Path {
                        path,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: crate::symmetry::PathMirror::NONE,
                    },
                    Affine::IDENTITY,
                    &style,
                ))
            }
            // One text node per positioned run — see [`Builder::text`].
            "text" => {
                if !self.carry(0) || !self.visit(el.descendants().count()) {
                    return None;
                }
                let made = self.text(el, parent, &style);
                if self.in_clip && !made.is_empty() && !self.hides(el, &style) {
                    self.clip_ink += 1;
                }
                made.last().copied()
            }
            "image" => self.image(el, parent, index, &style),
            "path" => {
                let d = el.attribute("d")?;
                if !self.carry(0) {
                    return None;
                }
                let Ok(path) = BezPath::from_svg(d) else {
                    self.skip("path (bad d)");
                    return None;
                };
                if !self.carry(std::mem::size_of_val(path.elements())) {
                    return None;
                }
                // kurbo accepts `1e999`; a non-finite coordinate makes the saved document
                // unopenable and `Document::apply` refuse the transaction.
                if !crate::node::path_is_finite(&path) {
                    self.skip("path (a coordinate is not finite)");
                    return None;
                }
                if path.is_empty() {
                    return None;
                }
                Some(self.shape(
                    el,
                    parent,
                    index,
                    NodeKind::Path {
                        path,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: crate::symmetry::PathMirror::NONE,
                    },
                    Affine::IDENTITY,
                    &style,
                ))
            }
            other => {
                self.skip(other);
                None
            }
        }
    }

    /// An `<image>`: a `Rect` with an image fill, since there is no `NodeKind::Image`.
    /// Kept out of [`Self::node_ignoring`], whose frame each nesting level stacks.
    #[inline(never)]
    fn image(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        parent: NodeId,
        index: usize,
        style: &Style,
    ) -> Option<NodeId> {
        let em = style.font_size;
        let (Some(w), Some(h)) = (
            self.len(el, "width", em, Axis::X),
            self.len(el, "height", em, Axis::Y),
        ) else {
            self.skip("image (no size)");
            return None;
        };
        let href = el
            .attribute("href")
            .or_else(|| el.attribute(("http://www.w3.org/1999/xlink", "href")))
            .unwrap_or_default();
        // Charged at the payload's length before it is decoded: every
        // copy a `<use>` makes decodes it again.
        if !self.carry(href.len()) {
            return None;
        }
        let Some((bytes, format)) = data_uri(href) else {
            // An external reference is a skip, not a fetch: core does no I/O.
            self.skip("image (external)");
            return None;
        };
        let Some(sink) = self.images.as_deref_mut() else {
            self.skip("image");
            return None;
        };
        let Some((image, entry)) = sink.place(bytes, format) else {
            self.skip("image (undecodable)");
            return None;
        };
        // Once per picture: a second `AddImage` would invert into removing an
        // entry still in use.
        if !self.added.contains(&image) {
            self.added.push(image.clone());
            self.push(Operation::AddImage {
                id: image.clone(),
                entry,
            });
        }
        // `meet` is contain, `slice` cover, both centred; `none` is a stretch the
        // model lacks, and an alignment other than the centre one it does not hold.
        let par = el
            .attribute("preserveAspectRatio")
            .unwrap_or("xMidYMid meet")
            .trim();
        let fit = if par.contains("slice") {
            crate::image::ImageFit::Fill
        } else {
            if par.starts_with("none") {
                self.approximate("image (stretched)");
            }
            crate::image::ImageFit::Fit
        };
        if !par.starts_with("none") && !par.starts_with("xMidYMid") {
            self.approximate("image (aligned off centre)");
        }
        // Pixelated scaling is not held: the canvas smooths every picture.
        if property(el, "image-rendering", &self.gradients.css)
            .is_some_and(|v| matches!(v.trim(), "optimizeSpeed" | "pixelated" | "crisp-edges"))
        {
            self.approximate("image-rendering (drawn smooth)");
        }
        let x = self.len(el, "x", em, Axis::X).unwrap_or(0.0);
        let y = self.len(el, "y", em, Axis::Y).unwrap_or(0.0);
        let mut brush = crate::image::image_brush(image.clone());
        if let crate::image::Brush::Image(b) = &mut brush {
            b.image.fit = fit;
        }
        let id = self.shape(
            el,
            parent,
            index,
            NodeKind::Rect {
                size: Size::new(w, h),
                corner_radii: kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            Affine::translate((x, y)),
            // Painted below; `shape` takes fills from the style.
            &Style {
                fill: None,
                stroke: None,
                ..style.clone()
            },
        );
        self.push(Operation::SetFills {
            id,
            // A node just made, so the list is built whole.
            fills: crate::item::keyed_by_position([Fill {
                brush: brush.into(),
                visible: true,
            }]),
        });
        Some(id)
    }

    /// Whether `el`, inside a `<clipPath>`, is a member SVG allows: shapes, text and
    /// `<use>`s of them; anything else, a `<g>` included, SVG ignores. Sets
    /// `style`'s rule to `clip-rule`, never `fill-rule`, here and not in `resolve`
    /// because it depends on where the walk is; it inherits through the document
    /// tree, so a `<clipPath>` or a `<g>` round it may carry it.
    #[inline(never)]
    fn clip_member(&self, el: roxmltree::Node<'_, '_>, style: &mut Style) -> bool {
        let css = &self.gradients.css;
        let rule = std::iter::successors(Some(el), |n| n.parent_element())
            .find_map(|n| property(n, "clip-rule", css).filter(|v| v.trim() != "inherit"))
            .map(str::trim);
        style.fill_rule = match rule {
            Some("evenodd") => FillRule::EvenOdd,
            _ => FillRule::NonZero,
        };
        matches!(el.tag_name().name(), "text" | "use") || is_shape(el)
    }

    /// A `<use>`, a deep copy: a group with the use's transform and `x`/`y`. A
    /// `<symbol>` target takes its viewport from the use ([`Self::symbol`]); a
    /// `width`/`height` on an `<svg>` target would set one, which is ignored and
    /// reported. Kept out of [`Self::node_ignoring`], whose frame each nesting
    /// level stacks.
    #[inline(never)]
    fn use_element(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        parent: NodeId,
        index: usize,
        style: &Style,
    ) -> Option<NodeId> {
        let href = el
            .attribute("href")
            .or_else(|| el.attribute(("http://www.w3.org/1999/xlink", "href")));
        let Some(target) = href.and_then(|h| self.gradients.element(h)) else {
            self.skip("use (unresolved)");
            return None;
        };
        // A side of zero draws nothing of what takes its size from the use.
        let em = style.font_size;
        let empty = |name, axis| self.len(el, name, em, axis) == Some(0.0);
        if matches!(target.tag_name().name(), "symbol" | "svg")
            && (empty("width", Axis::X) || empty("height", Axis::Y))
        {
            return None;
        }
        // In a clip, a `<use>` counts only as the shape or text it copies.
        if self.in_clip && target.tag_name().name() != "text" && !is_shape(target) {
            return None;
        }
        // A depth cap is the cheap cycle check; nothing real nests 16 deep.
        if self.use_depth >= 16 {
            self.skip("use (recursive)");
            return None;
        }
        if (el.has_attribute("width") || el.has_attribute("height"))
            && target.tag_name().name() == "svg"
        {
            self.approximate("use (sized)");
        }
        let x = self.len(el, "x", em, Axis::X).unwrap_or(0.0);
        let y = self.len(el, "y", em, Axis::Y).unwrap_or(0.0);
        let own = self.transform_of(el);
        let transform = self.compose(own, Affine::translate((x, y)));
        let id = self.ids.mint();
        self.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Group,
            transform: Some(transform),
            name: element_name(el),
        });
        self.chrome(el, id, style.current, false, None);
        // What a hidden `<use>` copies clips nothing in, though it is shown itself.
        let ink = self.clip_ink;
        self.use_depth += 1;
        if target.tag_name().name() == "symbol" {
            self.symbol(el, target, id, style);
        } else if target.tag_name().name() == "svg" {
            let inner = resolve(target, style, &self.gradients);
            self.children(target, id, &inner);
        } else {
            self.node(target, id, style);
        }
        self.use_depth -= 1;
        if self.undisplayed(el) {
            self.clip_ink = ink;
        }
        Some(id)
    }

    /// A `<symbol>`'s contents under `group`, the group a `<use>` of it made.
    ///
    /// The use's `width` × `height` (the viewport's by default) is the symbol's
    /// viewport. When either sets one apart from the enclosing viewport — a size
    /// on the use, or a `viewBox` on the symbol — the viewport clips, as a shape
    /// mask at the bottom of `group`. The contents come flat into `group` unless
    /// the symbol has a `viewBox` to fit or chrome of its own, which take a group.
    /// Kept out of [`Self::node_ignoring`], whose frame each nesting level stacks.
    #[inline(never)]
    fn symbol(
        &mut self,
        use_el: roxmltree::Node<'d, 'input>,
        target: roxmltree::Node<'d, 'input>,
        group: NodeId,
        style: &Style,
    ) {
        let outer = self.gradients.viewport.get();
        let em = style.font_size;
        let side = |name: &str, axis: Axis, of: Option<f64>| {
            self.len(use_el, name, em, axis).filter(|v| *v > 0.0).or(of)
        };
        let size = side("width", Axis::X, outer.map(|s| s.width))
            .zip(side("height", Axis::Y, outer.map(|s| s.height)))
            .map(|(w, h)| Size::new(w, h));
        let view_box = super::view_box(target);
        let sized = use_el.has_attribute("width") || use_el.has_attribute("height");
        let overflows = property(target, "overflow", &self.gradients.css)
            .is_some_and(|v| matches!(v.trim(), "visible" | "auto"));
        if let Some(size) = size.filter(|_| (sized || view_box.is_some()) && !overflows) {
            self.clip_to(group, size.to_rect());
        }
        let inner = resolve(target, style, &self.gradients);
        let css = &self.gradients.css;
        let own_chrome = ["opacity", "filter", "mix-blend-mode", "isolation"]
            .iter()
            .any(|p| property(target, p, css).is_some());
        let parent = if view_box.is_some() || own_chrome {
            let id = self.ids.mint();
            let index = self.index_in(group);
            self.push(Operation::CreateNode {
                id,
                parent: group,
                index,
                kind: NodeKind::Group,
                transform: Some(super::fit_view(target, size)),
                name: element_name(target),
            });
            self.chrome(target, id, inner.current, false, None);
            id
        } else {
            group
        };
        self.gradients
            .viewport
            .set(view_box.map(|r| r.size()).or(size));
        self.children(target, parent, &inner);
        self.gradients.viewport.set(outer);
    }

    /// A nested `<svg>`'s transform, which makes its viewport [`Gradients::viewport`] for
    /// its children (the caller restores the enclosing one).
    ///
    /// The viewport sits at `x`/`y`, 100% of the enclosing one unless sized, and its
    /// `viewBox` is fitted into it as the root's is; its clip is not held. Kept out
    /// of [`Self::node_ignoring`], whose frame each nesting level stacks.
    #[inline(never)]
    fn nested_viewport(&mut self, el: roxmltree::Node<'_, '_>, font_size: f64) -> Affine {
        let outer = self.gradients.viewport.get();
        let x = self.len(el, "x", font_size, Axis::X).unwrap_or(0.0);
        let y = self.len(el, "y", font_size, Axis::Y).unwrap_or(0.0);
        let side = |name: &str, of: Option<f64>| match el.attribute(name).map(str::trim) {
            Some(v) => match v.strip_suffix('%') {
                Some(p) => Some(parse_len(p)? / 100.0 * of?),
                None => super::parse_abs_len(v),
            },
            None => of,
        };
        let size = side("width", outer.map(|s| s.width))
            .zip(side("height", outer.map(|s| s.height)))
            .filter(|(w, h)| *w > 0.0 && *h > 0.0 && w.is_finite() && h.is_finite())
            .map(|(w, h)| Size::new(w, h));
        let view_box = super::view_box(el);
        if size.is_none() && view_box.is_some() {
            self.approximate("nested svg (viewBox not fitted)");
        }
        if el.has_attribute("width") || el.has_attribute("height") {
            self.approximate("nested svg (not clipped)");
        }
        self.gradients
            .viewport
            .set(view_box.map(|r| r.size()).or(size));
        let local = Affine::translate((x, y)) * super::fit_view(el, size);
        let own = self.transform_of(el);
        self.compose(own, local)
    }

    /// A `<rect>` with its two corner radii already clamped, as whichever of the
    /// model's three shapes holds it *exactly*.
    ///
    /// SVG's rounded rect has an ellipse at each corner and ours a circle: `rx == ry`
    /// is a [`NodeKind::Rect`], both radii at half their side an [`NodeKind::Ellipse`],
    /// anything else a [`NodeKind::Path`], the only exact form.
    fn rounded_rect(
        &mut self,
        el: roxmltree::Node<'_, 'input>,
        parent: NodeId,
        index: usize,
        // The box in the element's own user space (`x`/`y` and `width`/`height`).
        rect: kurbo::Rect,
        (rx, ry): (f64, f64),
        style: &Style,
    ) -> NodeId {
        let (x, y) = (rect.x0, rect.y0);
        let size = rect.size();
        let (w, h) = (size.width, size.height);
        if (rx - ry).abs() < 1e-9 {
            return self.shape(
                el,
                parent,
                index,
                NodeKind::Rect {
                    size,
                    corner_radii: kurbo::RoundedRectRadii::from_single_radius(rx),
                    corner_smoothing: 0.0,
                },
                Affine::translate((x, y)),
                style,
            );
        }
        if rx >= w * 0.5 - 1e-9 && ry >= h * 0.5 - 1e-9 {
            // Our ellipse is a box at the origin, and the rect's box is already it.
            return self.shape(
                el,
                parent,
                index,
                NodeKind::Ellipse {
                    size,
                    arc: crate::node::EllipseArc::default(),
                },
                Affine::translate((x, y)),
                style,
            );
        }
        // The quarter-ellipse's cubic constant.
        const K: f64 = 0.552_284_749_830_793_4;
        let (cx, cy) = (rx * K, ry * K);
        let mut path = BezPath::new();
        path.move_to((rx, 0.0));
        path.line_to((w - rx, 0.0));
        path.curve_to((w - rx + cx, 0.0), (w, ry - cy), (w, ry));
        path.line_to((w, h - ry));
        path.curve_to((w, h - ry + cy), (w - rx + cx, h), (w - rx, h));
        path.line_to((rx, h));
        path.curve_to((rx - cx, h), (0.0, h - ry + cy), (0.0, h - ry));
        path.line_to((0.0, ry));
        path.curve_to((0.0, ry - cy), (rx - cx, 0.0), (rx, 0.0));
        path.close_path();
        self.shape(
            el,
            parent,
            index,
            NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            Affine::translate((x, y)),
            style,
        )
    }

    /// Create one shape node and paint it, and hand back its id.
    fn shape(
        &mut self,
        el: roxmltree::Node<'_, 'input>,
        parent: NodeId,
        index: usize,
        kind: NodeKind,
        local: Affine,
        style: &Style,
    ) -> NodeId {
        let id = self.ids.mint();
        // A shape mask clips with its members' outlines read non-zero, whatever
        // their fill rule, so a clip member may take another outline ([`clip`]);
        // one that encloses nothing is hidden, as the mask would still read it.
        let (mut kind, mut inkless) = (kind, false);
        if self.in_clip {
            let read = self.clip_outlines.read(el.id(), &kind, style.fill_rule);
            if !read.exact {
                self.approximate("clip-rule (too many crossings)");
            }
            if let Some(outline) = read.kind {
                if let NodeKind::Path { path, .. } = &outline {
                    // Refusing stops the walk at its next element, not this one.
                    self.carry(std::mem::size_of_val(path.elements()));
                }
                kind = outline;
            }
            inkless = !read.ink;
            if read.ink && !self.hides(el, style) {
                self.clip_ink += 1;
            }
        } else if style.stroke.is_some() && style.stroke_cap != kurbo::Cap::Butt {
            kind = with_dots(kind, style.stroke_width * crate::geometry::ROUND_DOT_LENGTH);
        }
        // `rotate(45)` on a `<rect x="10">` turns about the user origin, not the corner.
        let bounds = crate::geometry::local_path(&kind)
            .map(|p| kurbo::Shape::bounding_box(&p))
            .unwrap_or_default();
        self.keep_own_box(el, local.transform_rect_bbox(bounds));
        let own = self.transform_of(el);
        let transform = self.compose(own, local);
        let (start, end, marker_size) = self.line_ends(el, &kind, style);
        self.push(Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(transform),
            name: element_name(el),
        });
        self.shapes += 1;

        // Paint: fills, strokes, then the fill rule.

        let fills: Vec<Fill> = style
            .fill
            .as_ref()
            .map(|p| Fill {
                brush: p.brush(bounds, local, style.fill_opacity).into(),
                visible: true,
            })
            .into_iter()
            .collect();
        if !fills.is_empty() {
            self.push(Operation::SetFills {
                id,
                fills: crate::item::keyed_by_position(fills),
            });
        }
        let strokes: Vec<Stroke> = style
            .stroke
            .as_ref()
            .filter(|_| style.stroke_width > 0.0)
            .map(|p| Stroke {
                brush: p.brush(bounds, local, style.stroke_opacity).into(),
                width: style.stroke_width,
                width_var: None,
                join: style.stroke_join,
                cap: style.stroke_cap,
                dashes: style.dashes.clone(),
                dash_offset: style.dash_offset,
                // The markup already holds fitted dashes; `dash_fit: true` would re-fit.
                miter_limit: style.miter_limit,
                dash_fit: false,
                // SVG strokes are always centred.
                align: StrokeAlign::Center,
                sides: StrokeSides::All,
                start,
                end,
                marker_size,
                ..Default::default()
            })
            .into_iter()
            .collect();
        if !strokes.is_empty() {
            self.push(Operation::SetStrokes {
                id,
                strokes: crate::item::keyed_by_position(strokes),
            });
        }
        if style.fill_rule == FillRule::EvenOdd {
            self.push(Operation::SetFillRule {
                id,
                rule: FillRule::EvenOdd,
            });
        }
        self.chrome(el, id, style.current, style.hidden || inkless, None);
        id
    }

    /// Whether `el` itself says `display: none`.
    fn undisplayed(&self, el: roxmltree::Node<'_, '_>) -> bool {
        property(el, "display", &self.gradients.css).map(str::trim) == Some("none")
    }

    /// Whether a drawn element is hidden, by its `display` or the `visibility` it has.
    fn hides(&self, el: roxmltree::Node<'_, '_>, style: &Style) -> bool {
        style.hidden || self.undisplayed(el)
    }

    /// `outer * local`, or `local` alone (else the identity), reported, when the
    /// product overflows: each is finite, their product need not be (`scale(10)` on
    /// `x="1e308"`), and `Document::apply` refuses the whole import over one
    /// non-finite transform.
    pub(super) fn compose(&mut self, outer: Affine, local: Affine) -> Affine {
        let fits = crate::limits::affine_is_invertible;
        match outer * local {
            t if fits(t) => t,
            _ => {
                self.approximate("transform (out of range)");
                if fits(local) { local } else { Affine::IDENTITY }
            }
        }
    }

    /// The heads `el`'s `marker-start` and `marker-end` (or `marker`) name, read
    /// as the model's nearest ([`head_of`]), and the size the stroke draws them at.
    ///
    /// A `<marker>` is a drawing of its own and the model holds six heads, so each
    /// one read is approximated. One the stroke cannot carry — no stroke, no open
    /// end, a `marker-mid` on an interior vertex — is reported as skipped.
    fn line_ends(
        &mut self,
        el: roxmltree::Node<'_, 'input>,
        kind: &NodeKind,
        style: &Style,
    ) -> (crate::marker::Marker, crate::marker::Marker, f64) {
        use crate::marker::Marker;
        let (start, end, mid) = {
            let css = &self.gradients.css;
            let named = |name: &str| property(el, name, css).filter(|v| v.trim() != "none");
            let def = |v: Option<&str>| {
                let id = reference(v?)?;
                let def = *self.gradients.ids.get(id)?;
                def.has_tag_name("marker").then_some(def)
            };
            let all = named("marker");
            (
                def(named("marker-start").or(all)),
                def(named("marker-end").or(all)),
                def(named("marker-mid").or(all)),
            )
        };
        let vertices = crate::geometry::local_path(kind).map_or(0, |p| p.elements().len());
        if mid.is_some() && vertices > 2 {
            self.skip("marker (mid)");
        }
        if start.is_none() && end.is_none() {
            return (Marker::None, Marker::None, 1.0);
        }
        let stroked = style.stroke.is_some() && style.stroke_width > 0.0;
        if !stroked || !crate::marker::applies(kind) {
            self.skip("marker");
            return (Marker::None, Marker::None, 1.0);
        }
        let mut read = |def: Option<roxmltree::Node<'_, '_>>| {
            let def = def?;
            let (marker, span) = (*self.heads.entry(def.id()).or_insert_with(|| head_of(def)))?;
            // `userSpaceOnUse` is in the stroke's units, so the size is per stroke.
            let span = match def.attribute("markerUnits").map(str::trim) {
                Some("userSpaceOnUse") => span / style.stroke_width,
                _ => span,
            };
            let size = span / crate::marker::SPAN;
            (size.is_finite() && size > 0.0).then_some((marker, size))
        };
        let (s, e) = (read(start), read(end));
        if (start.is_some() && s.is_none()) || (end.is_some() && e.is_none()) {
            self.skip("marker");
        }
        if s.is_some() || e.is_some() {
            self.approximate("marker");
        }
        // One size for both ends: the larger head's.
        let size = [s, e]
            .into_iter()
            .flatten()
            .map(|(_, z)| z)
            .fold(0.0, f64::max);
        (
            s.map_or(Marker::None, |(m, _)| m),
            e.map_or(Marker::None, |(m, _)| m),
            crate::marker::clamped_size(if size > 0.0 { size } else { 1.0 }),
        )
    }

    /// The two properties every element carries and neither inherits: its own
    /// opacity, and whether it is drawn at all.
    ///
    /// `display="none"` becomes a hidden layer rather than nothing; `invisible`
    /// is the inherited `visibility`, which a container passes as `false`, since a
    /// child may show itself again. `over` is the `<text>` a positioned `<tspan>`
    /// hangs under: its properties compose with the `<tspan>`'s (opacity
    /// multiplies, either's `display` hides).
    pub(super) fn chrome(
        &mut self,
        el: roxmltree::Node<'_, 'input>,
        id: NodeId,
        current: Color,
        invisible: bool,
        over: Option<roxmltree::Node<'_, 'input>>,
    ) {
        // Reads borrow `self.gradients`, writes `self.ops`: read both first.
        let css = &self.gradients.css;
        let prop = |name: &str| property(el, name, css);
        let outer = |name: &str| {
            over.filter(|o| *o != el)
                .and_then(|o| property(o, name, css))
        };
        let hides = |v: Option<&str>| v.map(str::trim) == Some("none");
        // CSS 2's `clip: rect(…)` on a viewport is not read.
        let clip_rect = prop("clip").is_some_and(|v| !matches!(v.trim(), "auto" | "inherit"));
        // A product (50% inside 50% is 25%), with `None` when stated on neither.
        let opacity = match (
            prop("opacity").and_then(parse_opacity),
            outer("opacity").and_then(parse_opacity),
        ) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1.0) * b.unwrap_or(1.0)),
        };
        // A `<symbol>` reached here is one a `<use>` copies, which SVG displays whatever
        // the symbol's own `display`.
        let displayed = el.has_tag_name("symbol") || !hides(prop("display"));
        let hidden = invisible || !displayed || hides(outer("display"));
        // The run's own `filter` wins over the outer element's: the model holds one
        // effect stack per node.
        let mut primitives = 0;
        let filter = prop("filter").or_else(|| outer("filter")).map(|v| {
            let read = self.gradients.filter(v).and_then(|def| {
                primitives = def.children().count();
                effects_of(def, css, current)
            });
            (v, read)
        });
        // An inner `<tspan>`'s run takes the outer element's, as for `filter`.
        let blend = prop("mix-blend-mode")
            .or_else(|| outer("mix-blend-mode"))
            .map(str::to_owned);
        let isolate = [prop("isolation"), outer("isolation")]
            .iter()
            .any(|v| v.is_some_and(|v| v.trim() == "isolate"));
        // Every element naming a filter reads its primitives again.
        self.visit(primitives);
        if clip_rect {
            self.skip("clip");
        }
        // Drawn whatever language it names, as a `<switch>` draws its first branch
        // (reported there); outside one, it is reported here.
        if el.has_attribute("systemLanguage")
            && !el
                .parent_element()
                .is_some_and(|p| p.has_tag_name("switch"))
        {
            self.approximate("systemLanguage (drawn for every language)");
        }
        if let Some(o) = opacity
            && o < 1.0
        {
            self.push(Operation::SetOpacity {
                id,
                opacity: o.clamp(0.0, 1.0) as f32,
            });
        }
        if hidden {
            self.push(Operation::SetVisible { id, visible: false });
        }
        match blend.map(|v| (crate::BlendMode::from_css(&v), v)) {
            Some((Some(mode), _)) if mode != crate::BlendMode::Normal => {
                self.push(Operation::SetBlend { id, blend: mode });
            }
            Some((None, v)) => self.approximate(&format!("mix-blend-mode {v} (drawn normal)")),
            // Normal on a group isolates it; on anything else it is the default.
            _ if isolate => self.push(Operation::SetBlend {
                id,
                blend: crate::BlendMode::Normal,
            }),
            _ => {}
        }
        match filter {
            None => {}
            // Effects composite on a container as on a shape, hence `chrome`, not `shape`.
            Some((_, Some(read))) => {
                if read.uneven {
                    self.approximate("uneven feGaussianBlur (averaged)");
                }
                // An empty stack is a filter resolved to "unchanged" (a bare
                // `<feOffset/>`); write nothing.
                if !read.effects.is_empty() {
                    self.push(Operation::SetEffects {
                        id,
                        effects: crate::item::keyed_by_position(read.effects),
                    });
                }
            }
            // A graph this cannot invert, a reference to nothing, or
            // `objectBoundingBox` primitive units.
            Some(_) => self.skip("filter"),
        }
    }
}

/// A bare number or `px`, the model's one unit; any other unit is refused, since
/// reading `10mm` as `10` would be wrong by nearly 4x. A length that may carry a
/// unit goes through [`length`].
pub(super) fn parse_len(v: &str) -> Option<f64> {
    let v = v.trim();
    let n = v.strip_suffix("px").unwrap_or(v);
    n.trim().parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Whether `el` is one of SVG's basic shapes or a `<path>`.
fn is_shape(el: roxmltree::Node<'_, '_>) -> bool {
    matches!(
        el.tag_name().name(),
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
    )
}

/// `kind` with each subpath of no length given `length` along x, so its caps draw:
/// SVG caps such a subpath into a dot, and the strokers drop it.
fn with_dots(kind: NodeKind, length: f64) -> NodeKind {
    let to = |p: Point| Point::new(p.x + length, p.y);
    match kind {
        NodeKind::Line { end } if end == Point::ORIGIN => NodeKind::Line { end: to(end) },
        NodeKind::Path {
            path,
            corner_radii,
            corner_smoothing,
            mirror,
        } => {
            let mut out = BezPath::new();
            for sub in crate::geometry::subpaths(&path) {
                // A lone `M` draws nothing, caps or not.
                let span = sub.control_box();
                if sub.elements().len() > 1 && span.size() == Size::ZERO {
                    out.move_to(span.origin());
                    out.line_to(to(span.origin()));
                } else {
                    out.extend(sub.iter());
                }
            }
            NodeKind::Path {
                path: out,
                corner_radii,
                corner_smoothing,
                mirror,
            }
        }
        other => other,
    }
}

/// An opacity: a number, or a percentage (CSS Color 4).
pub(super) fn parse_opacity(v: &str) -> Option<f64> {
    match v.trim().strip_suffix('%') {
        Some(p) => parse_len(p).map(|p| p / 100.0),
        None => parse_len(v),
    }
}

/// Which side of the viewport a percentage length is a share of.
#[derive(Clone, Copy)]
pub(super) enum Axis {
    X,
    Y,
    /// Neither, as a radius or a stroke width: the viewport's diagonal over √2.
    Other,
}

/// A length in user units: a number, `px`, CSS's absolute units at 96 px to the
/// inch, `em` and `ex` of `font_size` (an `ex` taken as half an `em`, as resvg
/// and Chrome without the font's x-height do), or a percentage of `viewport` along
/// `axis`. Any other unit is refused, so the attribute falls back to its default;
/// that includes `Q`, which resvg does not read either. So is a finite number its
/// unit takes past the range, since `Document::apply` refuses the whole import over one.
pub(super) fn length(v: &str, font_size: f64, viewport: Option<Size>, axis: Axis) -> Option<f64> {
    unbounded_length(v, font_size, viewport, axis).filter(|v| v.is_finite())
}

/// [`length`] before the check that its unit kept it finite.
fn unbounded_length(v: &str, font_size: f64, viewport: Option<Size>, axis: Axis) -> Option<f64> {
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        let vp = viewport?;
        let of = match axis {
            Axis::X => vp.width,
            Axis::Y => vp.height,
            Axis::Other => (vp.width.hypot(vp.height)) / std::f64::consts::SQRT_2,
        };
        return parse_len(p).map(|p| p / 100.0 * of);
    }
    let relative = [("em", font_size), ("ex", font_size / 2.0)];
    for (unit, px) in relative.into_iter().chain(super::ABSOLUTE_UNITS) {
        if let Some(n) = v.strip_suffix(unit) {
            // `1rem` ends in `em`; its number part does not parse.
            return parse_len(n).map(|n| n * px);
        }
    }
    parse_len(v)
}

impl Builder<'_, '_, '_> {
    /// `el`'s `name` attribute as a [`length`], read against the nearest viewport.
    pub(super) fn len(
        &self,
        el: roxmltree::Node<'_, '_>,
        name: &str,
        font_size: f64,
        axis: Axis,
    ) -> Option<f64> {
        length(
            el.attribute(name)?,
            font_size,
            self.gradients.viewport.get(),
            axis,
        )
    }
}

/// The model's head nearest a `<marker>`'s first shape, and the drawing's span in
/// its `viewBox`-fitted units, which [`Builder::line_ends`] turns into a
/// [`crate::Stroke::marker_size`] per stroke.
///
/// The shape is judged by its outline: a closed curve is a circle (or a bar when
/// long, or an open arrow when thin), a closed straight outline that fills its box
/// a square or a bar, one with up to four corners an arrow and more an open arrow;
/// an open line of one segment a bar, of more an open arrow. This app's own heads
/// read back as themselves.
fn head_of(def: roxmltree::Node<'_, '_>) -> Option<(crate::marker::Marker, f64)> {
    use crate::marker::Marker;
    use kurbo::{PathEl, Rect, Shape};
    let shape = def.descendants().find(|n| {
        matches!(
            n.tag_name().name(),
            "path" | "polygon" | "polyline" | "line" | "rect" | "circle" | "ellipse"
        )
    })?;
    let len = |name: &str| shape.attribute(name).and_then(parse_len).unwrap_or(0.0);
    // Long and thin is a bar across the end; about as wide as long, a square.
    let square_or_bar = |b: Rect| {
        let (long, short) = (b.width().max(b.height()), b.width().min(b.height()));
        match long <= short * 1.5 {
            true => Marker::Square,
            false => Marker::Bar,
        }
    };
    let (marker, bounds) = match shape.tag_name().name() {
        "circle" => {
            let r = len("r");
            (Marker::Circle, Rect::new(-r, -r, r, r))
        }
        "ellipse" => {
            let (rx, ry) = (len("rx"), len("ry"));
            (Marker::Circle, Rect::new(-rx, -ry, rx, ry))
        }
        "rect" => {
            let r = Rect::from_origin_size((len("x"), len("y")), (len("width"), len("height")));
            (square_or_bar(r), r)
        }
        "line" => (
            Marker::Bar,
            Rect::from_points((len("x1"), len("y1")), (len("x2"), len("y2"))),
        ),
        tag => {
            let path = match tag {
                "path" => BezPath::from_svg(shape.attribute("d")?).ok()?,
                _ => {
                    let pts = numbers(shape.attribute("points").unwrap_or_default());
                    let mut path = BezPath::new();
                    for (i, p) in pts.as_chunks::<2>().0.iter().enumerate() {
                        match i {
                            0 => path.move_to((p[0], p[1])),
                            _ => path.line_to((p[0], p[1])),
                        }
                    }
                    if tag == "polygon" {
                        path.close_path();
                    }
                    path
                }
            };
            if !crate::node::path_is_finite(&path) {
                return None;
            }
            let els = path.elements();
            let curved = els
                .iter()
                .any(|e| matches!(e, PathEl::CurveTo(..) | PathEl::QuadTo(..)));
            let closed = els.iter().any(|e| matches!(e, PathEl::ClosePath));
            let corners = els
                .iter()
                .filter(|e| matches!(e, PathEl::MoveTo(_) | PathEl::LineTo(_)))
                .count();
            let b = path.bounding_box();
            let filled = path.area().abs() / b.area().max(f64::EPSILON);
            let marker = match (closed, curved) {
                (false, _) if corners <= 2 => Marker::Bar,
                (false, _) => Marker::OpenArrow,
                (true, true) if filled < 0.6 => Marker::OpenArrow,
                (true, true) => match square_or_bar(b) {
                    Marker::Square => Marker::Circle,
                    other => other,
                },
                (true, false) if filled > 0.85 => square_or_bar(b),
                (true, false) if corners <= 4 => Marker::Arrow,
                (true, false) => Marker::OpenArrow,
            };
            (marker, b)
        }
    };
    // The drawing's units in stroke widths: a `viewBox` fits `markerWidth` ×
    // `markerHeight` (3 × 3 by default).
    let mut scale = 1.0;
    let vb = def.attribute("viewBox").map(numbers).unwrap_or_default();
    if let [_, _, w, h] = vb[..]
        && w > 0.0
        && h > 0.0
    {
        let mw = def
            .attribute("markerWidth")
            .and_then(parse_len)
            .unwrap_or(3.0);
        let mh = def
            .attribute("markerHeight")
            .and_then(parse_len)
            .unwrap_or(3.0);
        scale = (mw / w).min(mh / h);
    }
    Some((marker, bounds.width().max(bounds.height()) * scale))
}
