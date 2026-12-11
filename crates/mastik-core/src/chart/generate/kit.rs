//! The drawing kit every chart kind writes its parts with: [`Out`]'s frames,
//! rects, paths and labels, the legend, mark paint and fades, and point shapes.

use super::*;

impl Out<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        key: PartKey,
        parent: Option<PartKey>,
        name: String,
        kind: NodeKind,
        at: Point,
        fills: Vec<Fill>,
        insets: Insets,
        item: LayoutItem,
    ) {
        self.parts.push(Part {
            key,
            parent,
            name,
            kind,
            transform: Affine::translate(at.to_vec2()),
            fills,
            strokes: Vec::new(),
            opacity: 1.0,
            insets,
            display: None,
            item,
            clip: false,
        });
    }

    /// An unpainted container frame at `bx` in its parent.
    pub(super) fn frame(
        &mut self,
        key: PartKey,
        parent: Option<PartKey>,
        name: &str,
        bx: Rect,
        display: Option<Display>,
        item: LayoutItem,
    ) {
        self.frame_pinned(key, parent, name, bx, display, item, Insets::default());
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn frame_pinned(
        &mut self,
        key: PartKey,
        parent: Option<PartKey>,
        name: &str,
        bx: Rect,
        display: Option<Display>,
        item: LayoutItem,
        insets: Insets,
    ) {
        self.push(
            key,
            parent,
            name.to_string(),
            NodeKind::Artboard {
                size: bx.size(),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            bx.origin(),
            Vec::new(),
            insets,
            item,
        );
        self.parts.last_mut().expect("pushed").display = display;
    }

    /// The Body frame with nothing laid out in it, at `body_at` and `body` big,
    /// for the kinds that draw straight into it; `row` when the legend sits
    /// beside it.
    pub(super) fn body_frame(&mut self, body: Size, body_at: Point, row: bool) -> PartKey {
        let k = key(PartRole::Body, 0, 0);
        self.frame(
            k,
            None,
            "Body",
            Rect::from_origin_size(body_at, body),
            None,
            body_item(row),
        );
        k
    }

    /// A square frame named `name` in the Body, as wide as the body's shorter
    /// side and centred at its own size, so what is drawn in it keeps its
    /// proportions as the body resizes. Its key and its side.
    pub(super) fn square_frame(
        &mut self,
        body_key: PartKey,
        body: Size,
        name: &str,
    ) -> (PartKey, f64) {
        let side = body.width.min(body.height).max(0.0);
        let frame = Rect::from_center_size(
            Rect::from_origin_size(Point::ZERO, body).center(),
            (side, side),
        );
        let k = key(PartRole::PieFrame, 0, 0);
        self.frame_pinned(
            k,
            Some(body_key),
            name,
            frame,
            None,
            LayoutItem::default(),
            centred(50.0, 50.0),
        );
        (k, side)
    }

    /// A point mark of `shape`, `size` across, centred at `centre` in a parent
    /// `within` big and pinned there by its centre's share of it, so it keeps
    /// its place and its size as the parent resizes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn point(
        &mut self,
        key: PartKey,
        parent: PartKey,
        name: String,
        shape: super::PointShape,
        centre: Point,
        size: f64,
        (fills, strokes): (Vec<Fill>, Vec<Stroke>),
        opacity: f32,
        within: Size,
    ) {
        let bx = Rect::from_center_size(centre, (size, size));
        self.parts.push(Part {
            key,
            parent: Some(parent),
            name,
            kind: point_kind(shape, bx.size()),
            transform: Affine::translate(bx.origin().to_vec2()),
            fills,
            strokes,
            opacity,
            insets: centred(
                centre.x / within.width.max(1e-9) * 100.0,
                centre.y / within.height.max(1e-9) * 100.0,
            ),
            display: None,
            item: LayoutItem::default(),
            clip: false,
        });
    }

    /// A text label in role `role`'s type, its box's corner at `at`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn label(
        &mut self,
        key: PartKey,
        parent: PartKey,
        name: String,
        content: &str,
        role: Role,
        at: Point,
        insets: Insets,
        turn: f64,
    ) {
        let kind = self.text.kind(content, role);
        let ink = self.text.ink(role);
        self.push(
            key,
            Some(parent),
            name,
            kind,
            at,
            fill(ink),
            insets,
            LayoutItem::default(),
        );
        if turn != 0.0 {
            let b = self.text.measure(content, role);
            let p = self.parts.last_mut().expect("pushed");
            // Turned about its box's centre, the way layout turns a placed box.
            p.transform = crate::container::placed_at(at, b, Affine::rotate(turn));
        }
    }

    /// The colour `brush` draws, a bound one read from [`crate::chart::Ground::vars`];
    /// `None` when it cannot be told.
    fn colour_of(&self, brush: &BrushSource) -> Option<peniko::Color> {
        match brush {
            BrushSource::Literal(crate::Brush::Solid(c)) => Some(*c),
            BrushSource::Literal(crate::Brush::Gradient(g)) => g.gradient.stops.first().map(|s| {
                s.color
                    .to_alpha_color::<peniko::color::Srgb>()
                    .multiply_alpha(g.opacity.clamp(0.0, 1.0))
            }),
            BrushSource::Bound { var, alpha } => self
                .vars
                .iter()
                .find(|(v, _)| v == var)
                .map(|(_, c)| c.multiply_alpha(*alpha)),
            _ => None,
        }
    }

    /// The label just pushed, sitting inside a mark painted from `mark` (as
    /// [`mark_paint`] draws it, so an *Outline* mark is judged by its tint),
    /// rewritten in the ground when that contrasts more with the mark than the
    /// text ink does (*Inside ink: Auto*); a tie keeps the ink.
    pub(super) fn ink_inside(&mut self, o: &super::Options, mark: &BrushSource) {
        if o.values.inside_ink != super::InsideInk::Auto {
            return;
        }
        let (body, _) = mark_paint(o, mark, &self.ground);
        let Some(mark) = body.first().map(|f| &f.brush) else {
            return;
        };
        let ink = self.text.ink(Role::Value);
        let (Some(m), Some(i), Some(g)) = (
            self.colour_of(mark),
            self.colour_of(&ink),
            self.colour_of(&self.ground),
        ) else {
            return;
        };
        let m = super::mix(self.ground_colour, m.with_alpha(1.0), m.components[3]);
        if super::contrast(g, m) > super::contrast(i, m) {
            let ground = self.ground.clone();
            if let Some(p) = self.parts.last_mut() {
                p.fills = fill(ground);
            }
        }
    }

    /// The part [`Self::rect`] just pushed, repainted as a mark ([`mark_paint`]).
    pub(super) fn as_mark(&mut self, o: &super::Options) {
        let ground = self.ground.clone();
        let p = self.parts.last_mut().expect("pushed");
        if let Some(brush) = p.fills.first().map(|f| f.brush.clone()) {
            (p.fills, p.strokes) = mark_paint(o, &brush, &ground);
        }
    }

    pub(super) fn rect(&mut self, key: PartKey, parent: PartKey, name: String, bx: Rect, f: Spec) {
        self.push(
            key,
            Some(parent),
            name,
            NodeKind::Rect {
                size: bx.size(),
                corner_radii: f.radii,
                corner_smoothing: 0.0,
            },
            bx.origin(),
            fill(f.fill),
            f.insets,
            LayoutItem::default(),
        );
    }

    /// A gridline across the plot at `share` along the value axis (see
    /// [`rule_at`]): a 1 px rect, or a dashed line when the grid is dashed, since
    /// a dash is a stroke's. The line is flat on one axis, so pinned on both
    /// edges it keeps its place by its near inset.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gridline(
        &mut self,
        key: PartKey,
        parent: PartKey,
        name: String,
        horizontal: bool,
        share: f64,
        plot: Size,
        grid: &super::Gridlines,
    ) {
        if !grid.dashed {
            let (bx, insets) = rule_at(horizontal, share, plot, grid.width);
            let radii = RoundedRectRadii::default();
            let fill = set(&grid.colour);
            self.rect(
                key,
                parent,
                name,
                bx,
                Spec {
                    fill,
                    radii,
                    insets,
                },
            );
            return;
        }
        let mut p = kurbo::BezPath::new();
        if horizontal {
            let x = share * plot.width;
            p.move_to((x, 0.0));
            p.line_to((x, plot.height));
        } else {
            let y = (1.0 - share) * plot.height;
            p.move_to((0.0, y));
            p.line_to((plot.width, y));
        }
        let mut stroke = line_stroke(set(&grid.colour), grid.width, super::Dash::Solid);
        // The dash scales with the line, so a thick dashed gridline stays dashed.
        stroke.dashes = GRID_DASH.iter().map(|d| d * grid.width).collect();
        stroke.cap = kurbo::Cap::Butt;
        self.path(key, parent, name, p, plot, Vec::new(), vec![stroke], 1.0);
    }

    /// A path drawn in its parent's space, which is `plot` big: pinned on every
    /// edge by its own box's place as percentages, so it stretches with the plot
    /// (`container::inset_stretch`) and lands exactly where regeneration would.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn path(
        &mut self,
        key: PartKey,
        parent: PartKey,
        name: String,
        path: kurbo::BezPath,
        plot: Size,
        fills: Vec<Fill>,
        strokes: Vec<Stroke>,
        opacity: f32,
    ) {
        self.path_rounded(
            key,
            parent,
            name,
            (path, Vec::new()),
            plot,
            fills,
            strokes,
            opacity,
        );
    }

    /// [`Self::path`] with a corner radius per anchor, pinned by the box of the
    /// rounded outline it draws, since that is the box layout stretches.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn path_rounded(
        &mut self,
        key: PartKey,
        parent: PartKey,
        name: String,
        (path, corner_radii): (kurbo::BezPath, Vec<f64>),
        plot: Size,
        fills: Vec<Fill>,
        strokes: Vec<Stroke>,
        opacity: f32,
    ) {
        if path.elements().is_empty() {
            return;
        }
        let b = crate::geometry::round_corners(&path, &corner_radii).bounding_box();
        let (w, h) = (plot.width.max(1e-9), plot.height.max(1e-9));
        let insets = Insets {
            left: pct(b.x0 / w * 100.0),
            right: pct((1.0 - b.x1 / w) * 100.0),
            top: pct(b.y0 / h * 100.0),
            bottom: pct((1.0 - b.y1 / h) * 100.0),
            margin_auto: AutoMargins::default(),
        };
        self.parts.push(Part {
            key,
            parent: Some(parent),
            name,
            kind: NodeKind::Path {
                path,
                corner_radii,
                corner_smoothing: 0.0,
                mirror: crate::symmetry::PathMirror::NONE,
            },
            transform: Affine::IDENTITY,
            fills,
            strokes,
            opacity,
            insets,
            display: None,
            item: LayoutItem::default(),
            clip: false,
        });
    }

    pub(super) fn legend(&mut self, l: &LegendLayout, at: Point, row: bool, align: super::Align) {
        let k = key(PartRole::Legend, 0, 0);
        let justify = match align {
            super::Align::Start => JustifyContent::Start,
            super::Align::Centre => JustifyContent::Center,
            super::Align::End => JustifyContent::End,
        };
        let display = Display::Flex(Flex {
            direction: if row {
                FlexDirection::Column
            } else {
                FlexDirection::Row
            },
            wrap: if row {
                FlexWrap::NoWrap
            } else {
                FlexWrap::Wrap
            },
            justify_content: justify,
            align_items: AlignItems::Center,
            row_gap: SWATCH_GAP,
            column_gap: LEGEND_GAP,
            ..Flex::default()
        });
        let item = if row {
            LayoutItem {
                width: Dimension::FitContent,
                height: Dimension::Percent(100.0),
                shrink: 0.0,
                ..LayoutItem::default()
            }
        } else {
            LayoutItem {
                width: Dimension::Percent(100.0),
                height: Dimension::FitContent,
                shrink: 0.0,
                ..LayoutItem::default()
            }
        };
        self.frame(
            k,
            None,
            "Legend",
            Rect::from_origin_size(at, l.size),
            Some(display),
            item,
        );
        for it in &l.items {
            let ik = key(PartRole::LegendItem, it.series, it.index);
            self.frame(
                ik,
                Some(k),
                &format!("Legend · {}", it.name),
                it.bx,
                Some(Display::Flex(Flex {
                    direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: SWATCH_GAP,
                    ..Flex::default()
                })),
                LayoutItem {
                    width: Dimension::FitContent,
                    height: Dimension::FitContent,
                    shrink: 0.0,
                    ..LayoutItem::default()
                },
            );
            let sk = key(PartRole::LegendSwatch, it.series, it.index);
            let sname = format!("Swatch · {}", it.name);
            let sw = swatch_width(l.swatch);
            match l.swatch {
                super::Swatch::Line => {
                    let mid = it.bx.height() / 2.0;
                    let mut p = kurbo::BezPath::new();
                    p.move_to((0.0, LINE_SWATCH_W / 2.0));
                    p.line_to((sw, LINE_SWATCH_W / 2.0));
                    let mut stroke = line_stroke(it.fill.clone(), LINE_SWATCH_W, it.dash);
                    stroke.cap = kurbo::Cap::Butt;
                    self.path(
                        sk,
                        ik,
                        sname,
                        p,
                        Size::new(sw, LINE_SWATCH_W),
                        Vec::new(),
                        vec![stroke],
                        1.0,
                    );
                    let part = self.parts.last_mut().expect("pushed");
                    part.transform = Affine::translate((0.0, mid - LINE_SWATCH_W / 2.0));
                    // A flex item beside its label, as the rect swatch is.
                    part.insets = Insets::default();
                    part.item = LayoutItem::default();
                }
                shape => {
                    let sy = (it.bx.height() - SWATCH) / 2.0;
                    let r = if shape == super::Swatch::Circle {
                        SWATCH / 2.0
                    } else {
                        2.0
                    };
                    self.rect(
                        sk,
                        ik,
                        sname,
                        Rect::new(0.0, sy, SWATCH, sy + SWATCH),
                        Spec {
                            fill: it.fill.clone(),
                            radii: RoundedRectRadii::from_single_radius(r),
                            insets: Insets::default(),
                        },
                    );
                }
            }
            let ly = (it.bx.height() - it.label.height()) / 2.0 - it.label.y0;
            self.label(
                key(PartRole::LegendLabel, it.series, it.index),
                ik,
                format!("Label · {}", it.name),
                &it.name,
                Role::Legend,
                Point::new(sw + SWATCH_GAP - it.label.x0, ly),
                Insets::default(),
                0.0,
            );
        }
    }
}

/// The legend's items placed in rows that wrap at the width (top or bottom), or
/// in one column (left or right).
pub(super) fn legend_items(
    entries: &[Entry],
    swatch: super::Swatch,
    text: &Text,
    at: LegendPosition,
    inner: Size,
) -> LegendLayout {
    let column = matches!(at, LegendPosition::Left | LegendPosition::Right);
    let mut items = Vec::new();
    let (mut x, mut y, mut line_h, mut widest) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let swatch_w = swatch_width(swatch);
    for s in entries {
        let label = text.measure(&s.name, Role::Legend);
        let w = swatch_w + SWATCH_GAP + label.width();
        let h = label.height().max(SWATCH);
        if column {
            if !items.is_empty() {
                y += SWATCH_GAP;
            }
            items.push((s, label, Rect::new(0.0, y, w, y + h)));
            y += h;
            widest = widest.max(w);
        } else {
            if x > 0.0 && x + w > inner.width {
                x = 0.0;
                y += line_h + SWATCH_GAP;
                line_h = 0.0;
            }
            items.push((s, label, Rect::new(x, y, x + w, y + h)));
            x += w + LEGEND_GAP;
            line_h = line_h.max(h);
            widest = widest.max(x - LEGEND_GAP);
        }
    }
    let size_box = if column {
        Size::new(widest, y)
    } else {
        Size::new(inner.width, y + line_h)
    };
    LegendLayout {
        size: size_box,
        items: items
            .into_iter()
            .map(|(s, label, bx)| LegendItem {
                series: s.series,
                index: s.index,
                name: s.name.clone(),
                fill: s.fill.clone(),
                dash: s.dash,
                label,
                bx,
            })
            .collect(),
        swatch,
    }
}

/// A legend swatch's width: a *Line* is longer than it is tall.
fn swatch_width(swatch: super::Swatch) -> f64 {
    match swatch {
        super::Swatch::Line => LINE_SWATCH,
        _ => SWATCH,
    }
}

/// `brush` fading from full at `full` to `k` of its alpha at `faint`, in its
/// part's own coordinates; `None` for a colour a gradient stop cannot hold
/// (a bound one).
fn faded(brush: &BrushSource, full: Point, faint: Point, k: f64) -> Option<BrushSource> {
    let Some(crate::Brush::Solid(c)) = brush.literal() else {
        return None;
    };
    let stop = |offset: f32, color: peniko::Color| peniko::ColorStop {
        offset,
        color: peniko::color::DynamicColor::from_alpha_color(color),
    };
    let gradient = peniko::Gradient::new_linear(full, faint)
        .with_stops([stop(0.0, *c), stop(1.0, c.multiply_alpha(k as f32))]);
    Some(BrushSource::Literal(crate::Brush::Gradient(
        crate::GradientBrush::from(gradient),
    )))
}

/// The part just pushed faded (*Fade*) from `full` to `faint`, or left flat
/// and said once for series `name` when its colour is bound.
pub(super) fn fade_last(out: &mut Out, o: &super::Options, full: Point, faint: Point, name: &str) {
    if !o.fade.on {
        return;
    }
    let k = (o.fade.to / 100.0).clamp(0.0, 1.0);
    let Some(p) = out.parts.last_mut() else {
        return;
    };
    let Some(f) = p.fills.first_mut() else { return };
    match faded(&f.brush, full, faint, k) {
        Some(b) => f.brush = b,
        None => {
            let note = format!("Fades need an unbound colour: {name} draws flat");
            if !out.left_out.contains(&note) {
                out.left_out.push(note);
            }
        }
    }
}

/// A point's shape at `size`: a circle, a square, or a diamond or triangle
/// path, which its centring insets keep at its size.
pub(super) fn point_kind(shape: super::PointShape, size: Size) -> NodeKind {
    let (w, h) = (size.width, size.height);
    let path = |pts: &[(f64, f64)]| {
        let mut p = kurbo::BezPath::new();
        p.move_to(pts[0]);
        for q in &pts[1..] {
            p.line_to(*q);
        }
        p.close_path();
        NodeKind::Path {
            path: p,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: crate::symmetry::PathMirror::NONE,
        }
    };
    match shape {
        super::PointShape::Circle => NodeKind::Ellipse {
            size,
            arc: Default::default(),
        },
        super::PointShape::Square => NodeKind::Rect {
            size,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        super::PointShape::Diamond => {
            path(&[(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)])
        }
        super::PointShape::Triangle => path(&[(w / 2.0, 0.0), (w, h), (0.0, h)]),
    }
}

/// One visible fill of `brush`.
pub(super) fn fill(brush: BrushSource) -> Vec<Fill> {
    vec![Fill {
        brush,
        visible: true,
    }]
}

/// A mark's paint in `brush` with `Options::stroke` laid inside it, so a mark
/// keeps the size its value gives it: *Solid* fills it and strokes it in the
/// stroke's colour (unset, `ground`), *Outline* strokes it in its colour (or the
/// stroke's) over a tint of it. Width 0 fills it plain.
pub(super) fn mark_paint(
    o: &super::Options,
    brush: &BrushSource,
    ground: &BrushSource,
) -> (Vec<Fill>, Vec<Stroke>) {
    let s = &o.stroke;
    if s.width <= 0.0 {
        return (fill(brush.clone()), Vec::new());
    }
    let (body, ink) = match s.style {
        crate::chart::StrokeStyle::Solid => {
            (brush.clone(), s.colour.clone().unwrap_or(ground.clone()))
        }
        crate::chart::StrokeStyle::Outline => (
            tinted(brush, crate::chart::OUTLINE_TINT),
            s.colour.clone().unwrap_or(brush.clone()),
        ),
    };
    let mut stroke = line_stroke(ink, s.width, super::Dash::Solid);
    stroke.align = crate::node::StrokeAlign::Inside;
    (fill(body), vec![stroke])
}

/// `brush` at `k` of its alpha; a bound colour keeps its binding.
pub(super) fn tinted(brush: &BrushSource, k: f32) -> BrushSource {
    match brush {
        BrushSource::Bound { var, alpha } => BrushSource::Bound {
            var: *var,
            alpha: alpha * k,
        },
        BrushSource::Literal(crate::Brush::Solid(c)) => {
            BrushSource::Literal(crate::Brush::Solid(c.multiply_alpha(k)))
        }
        BrushSource::Literal(crate::Brush::Gradient(g)) => {
            let mut g = g.clone();
            for s in g.gradient.stops.iter_mut() {
                s.color = s.color.multiply_alpha(k);
            }
            BrushSource::Literal(crate::Brush::Gradient(g))
        }
        other => other.clone(),
    }
}

/// A series line's stroke: round joins and caps, dashed as the series says.
pub(super) fn line_stroke(brush: BrushSource, width: f64, dash: super::Dash) -> Stroke {
    let (dashes, cap) = match dash {
        super::Dash::Solid => (Vec::new(), kurbo::Cap::Round),
        super::Dash::Dashed => (vec![width * 3.0, width * 2.0], kurbo::Cap::Butt),
        super::Dash::Dotted => (vec![0.0, width * 2.0], kurbo::Cap::Round),
    };
    Stroke {
        brush,
        width,
        width_var: None,
        join: kurbo::Join::Round,
        cap,
        dashes,
        dash_offset: 0.0,
        sides: crate::node::StrokeSides::All,
        miter_limit: 4.0,
        dash_fit: false,
        align: crate::node::StrokeAlign::Center,
        ..Default::default()
    }
}
