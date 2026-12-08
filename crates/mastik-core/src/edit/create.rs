//! The create builders: the transaction each drawing tool commits for a frame, chart,
//! slice, shape, text, image or line. A pen path's builder is in `pen`.

use super::*;

/// The parent-local origin + size of the axis-aligned box spanned by two world
/// points, given the parent's world transform.
pub(super) fn local_box(parent_world: Affine, a: Point, b: Point) -> (Point, Size) {
    let inv = parent_world.inverse();
    let la = inv * a;
    let lb = inv * b;
    let origin = Point::new(la.x.min(lb.x), la.y.min(lb.y));
    let size = Size::new((la.x - lb.x).abs(), (la.y - lb.y).abs());
    (origin, size)
}

/// Create an artboard spanning world points `a`..`b` under `parent` — the root, or
/// the frame it was drawn inside (§5.3, frames nest).
pub fn create_artboard(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    background: Color,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(size.width.max(1.0), size.height.max(1.0)),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(origin.to_vec2())),
            name: None,
        },
        Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(background).into(),
                visible: true,
            }]),
        },
    ])
}

/// Create a chart spanning world points `a`..`b` under `parent`: a frame with
/// `background` as its ground (`None` leaves it unpainted, reading what is
/// under it), named for its kind, carrying `chart`. Its parts are not written
/// here; the next settle generates them.
#[allow(clippy::too_many_arguments)]
pub fn create_chart(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    background: Option<Color>,
    chart: crate::chart::Chart,
) -> Transaction {
    let name = format!("{} chart", chart.kind.label());
    let mut tx = create_artboard(
        id,
        parent,
        index,
        parent_world,
        a,
        b,
        background.unwrap_or(Color::TRANSPARENT),
    );
    if background.is_none() {
        tx.0.retain(|op| !matches!(op, Operation::SetFills { .. }));
    }
    if let Some(Operation::CreateNode { name: n, .. }) = tx.0.first_mut() {
        *n = Some(name);
    }
    tx.0.push(Operation::SetChart {
        id,
        chart: Some(Box::new(chart)),
    });
    tx
}

/// Create a slice spanning world points `a`..`b` under `parent`, its corners
/// rounded to whole world units so a raster export is never cut on half a pixel,
/// and carrying one export spec, PNG at 1×, so *Export all* takes it at once.
pub fn create_slice(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
) -> Transaction {
    let round = |p: Point| Point::new(p.x.round(), p.y.round());
    let (origin, size) = local_box(parent_world, round(a), round(b));
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Slice {
                size: Size::new(size.width.max(1.0), size.height.max(1.0)),
            },
            transform: Some(Affine::translate(origin.to_vec2())),
            name: None,
        },
        Operation::SetExports {
            id,
            exports: keyed_by_position([crate::ExportSpec::new(
                crate::ExportFormat::Png,
                crate::ExportScale::Times(1.0),
            )]),
        },
    ])
}

/// Create a rectangle spanning world points `a`..`b` under `parent`, with a
/// solid `fill`.
pub fn create_rect(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    fill: Color,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size,
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(origin.to_vec2())),
            name: None,
        },
        Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(fill).into(),
                visible: true,
            }]),
        },
    ])
}

/// Create an empty `Fixed` text node filling the world box `a`..`b` under `parent` —
/// the Text tool's drag. The height has a floor of one line box so a thin drag does
/// not commit a node whose first character overflows; the width has none.
pub fn create_text(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    parts: &crate::TextParts,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    // `line_height: None` means the font decides, so shape an empty string for it.
    let mut auto = parts.clone();
    auto.sizing = TextSizing::Auto;
    let line = crate::text::layout(auto.as_ref("")).line_height;
    let size = Size::new(size.width, size.height.max(line));
    Transaction(vec![Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Text {
            content: String::new(),
            style: Box::new(parts.style.clone()),
            spans: parts.spans.clone(),
            para_spans: parts.para_spans.clone(),
            paragraph: parts.paragraph.clone(),
            block: parts.block,
            sizing: TextSizing::Fixed(size),
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        },
        transform: Some(Affine::translate(origin.to_vec2())),
        name: None,
    }])
}

/// A text layer holding `content` in `parts`' style, measured: its kind, its box's
/// size, and the box's offset from the layer's origin. The text goes in as typing
/// it would (`\r\n` is one break). One line wider than `wrap` wraps at it,
/// growing downward (`AutoHeight`); otherwise the box follows the text.
pub fn text_layer_kind(
    content: &str,
    mut parts: crate::TextParts,
    wrap: Option<f64>,
) -> (NodeKind, Size, Vec2) {
    let mut editor = crate::text::TextEdit::new("", parts.clone());
    editor.insert(content);
    let mut layout = editor.text_layout();
    if let Some(width) = wrap.filter(|w| layout.size.width > *w) {
        parts.sizing = TextSizing::AutoHeight(width);
        editor.restyle(parts.clone());
        layout = editor.text_layout();
    }
    let kind = NodeKind::Text {
        content: editor.content().to_string(),
        style: Box::new(parts.style),
        spans: parts.spans,
        para_spans: parts.para_spans,
        paragraph: parts.paragraph,
        block: parts.block,
        sizing: parts.sizing,
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    };
    (kind, layout.size, layout.origin)
}

/// The size to place an image at inside a box of `frame` — shrink to fit, never
/// scale up (§5.5a), preserving aspect. A degenerate box falls back to the
/// intrinsic size, since a zero-sized layer cannot be seen or fixed.
pub fn fitted_image_size(intrinsic: Size, frame: Size) -> Size {
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return intrinsic;
    }
    let scale = (frame.width / intrinsic.width).min(frame.height / intrinsic.height);
    if scale >= 1.0 {
        return intrinsic;
    }
    Size::new(intrinsic.width * scale, intrinsic.height * scale)
}

/// Place `image` as a new Rect centred on the world point `at`, fitted to `frame`.
///
/// A drag goes through [`create_image_in_box`] instead. `entry` is `None` when the
/// document already carries this id, so placing a file twice adds a reference, not a
/// copy; `Some` for an id already in the table gives `OpError::DuplicateImage`.
#[allow(clippy::too_many_arguments)]
pub fn create_image(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    at: Point,
    frame: Size,
    image: ImageId,
    entry: Option<ImageEntry>,
    intrinsic: Size,
    name: Option<String>,
) -> Transaction {
    let size = fitted_image_size(intrinsic, frame);
    let local = parent_world.inverse() * at;
    let origin = Point::new(local.x - size.width / 2.0, local.y - size.height / 2.0);
    image_ops(id, parent, index, origin, size, image, entry, name)
}

/// [`create_image`] for a drag: the drawn box is obeyed, with no fit or aspect lock;
/// [`crate::ImageFit::Fill`] crops rather than squashes.
#[allow(clippy::too_many_arguments)]
pub fn create_image_in_box(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    image: ImageId,
    entry: Option<ImageEntry>,
    name: Option<String>,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    image_ops(id, parent, index, origin, size, image, entry, name)
}

/// The operations both placement gestures produce, given a box.
///
/// `AddImage` goes first so the inverse removes the node before the bytes it
/// refers to.
#[allow(clippy::too_many_arguments)]
fn image_ops(
    id: NodeId,
    parent: NodeId,
    index: usize,
    origin: Point,
    size: Size,
    image: ImageId,
    entry: Option<ImageEntry>,
    name: Option<String>,
) -> Transaction {
    let mut ops = Vec::with_capacity(3);
    if let Some(entry) = entry {
        ops.push(Operation::AddImage {
            id: image.clone(),
            entry,
        });
    }
    ops.push(Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Rect {
            size,
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(origin.to_vec2())),
        name,
    });
    ops.push(Operation::SetFills {
        id,
        fills: keyed_by_position([Fill {
            brush: crate::image::image_brush(image).into(),
            visible: true,
        }]),
    });
    Transaction(ops)
}

/// Create an ellipse inscribed in the world box `a`..`b` under `parent`.
pub fn create_ellipse(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    fill: Color,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Ellipse {
                size,
                arc: crate::EllipseArc::default(),
            },
            transform: Some(Affine::translate(origin.to_vec2())),
            name: None,
        },
        Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(fill).into(),
                visible: true,
            }]),
        },
    ])
}

/// One press of `↑` or `↓` on a polygon or star being drawn
/// (`docs/shortcuts.md` §9, Illustrator exact).
///
/// Clamped to the model's bounds; `↓` at the minimum would otherwise wrap a `u32`.
/// Both keys at once is a no-op.
pub fn step_sides(sides: u32, up: bool, down: bool) -> u32 {
    let delta = i64::from(up) - i64::from(down);
    (i64::from(sides) + delta).clamp(
        i64::from(geometry::MIN_SIDES),
        i64::from(geometry::MAX_SIDES),
    ) as u32
}

/// The sweep in degrees on rung `rung` of the arc's ladder: positive bulges to the
/// left of the drag, negative to its right. From the middle out either way:
/// [`ARC_LEAST_DEG`], then whole [`ARC_STEP_DEG`] steps.
pub fn arc_sweep(rung: u32) -> f64 {
    let r = rung.min(ARC_MAX_STEPS);
    let (side, k) = match r >= ARC_SIDE_RUNGS {
        true => (1.0, r - ARC_SIDE_RUNGS),
        false => (-1.0, ARC_SIDE_RUNGS - 1 - r),
    };
    let deg = match k {
        0 => ARC_LEAST_DEG,
        k => f64::from(k * ARC_STEP_DEG),
    };
    side * deg
}

/// Create a spiral dragged from `centre` to `end` in the world: `half_turns` half
/// turns clockwise out to `end`, which sets its outer radius and where it ends.
/// Its box is the true spiral's at that radius, so the stretch that fills it
/// (`geometry::local_path`) is uniform; the node turns to put the end on the drag.
#[allow(clippy::too_many_arguments)]
pub fn create_spiral(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    centre: Point,
    end: Point,
    half_turns: u32,
    stroke: Stroke,
) -> Transaction {
    let turns = f64::from(half_turns) / 2.0;
    let d = end - centre;
    let radius = d.hypot();
    let unit = crate::kurbo::Shape::bounding_box(&geometry::unit_spiral(turns));
    let size = Size::new(unit.width() * radius, unit.height() * radius);
    let transform = parent_world.inverse()
        * Affine::translate(centre.to_vec2())
        * Affine::rotate(d.y.atan2(d.x))
        * Affine::translate(unit.origin().to_vec2() * radius);
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Spiral { size, turns },
            transform: Some(transform),
            name: None,
        },
        Operation::SetStrokes {
            id,
            strokes: keyed_by_position([stroke]),
        },
    ])
}

/// Create an arc dragged from `a` to `b` in the world, bulging `sweep` degrees
/// (positive to the left of the drag), as [`create_line`] places a line: the node
/// at `a`, its end at `b`. A mirroring parent would turn the bulge over on screen,
/// so the sweep is turned with it.
#[allow(clippy::too_many_arguments)]
pub fn create_arc(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    sweep: f64,
    stroke: Stroke,
) -> Transaction {
    let inv = parent_world.inverse();
    let (la, lb) = (inv * a, inv * b);
    let sweep = match inv.determinant() < 0.0 {
        true => -sweep,
        false => sweep,
    };
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Arc {
                end: (lb - la).to_point(),
                sweep,
            },
            transform: Some(Affine::translate(la.to_vec2())),
            name: None,
        },
        Operation::SetStrokes {
            id,
            strokes: keyed_by_position([stroke]),
        },
    ])
}

/// Create a regular polygon inscribed in the world box `a`..`b`.
///
/// `sides` is passed in rather than taken from [`POLYGON_DEFAULT_SIDES`] because
/// `↑`/`↓` change it mid-drag (`docs/shortcuts.md` §9).
#[allow(clippy::too_many_arguments)]
pub fn create_polygon(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    sides: u32,
    fill: Color,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    shape_at(
        id,
        parent,
        index,
        origin,
        NodeKind::Polygon {
            size,
            sides: sides.clamp(geometry::MIN_SIDES, geometry::MAX_SIDES),
            corner_radius: 0.0,
            corner_smoothing: 0.0,
        },
        fill,
    )
}

/// Create a star inscribed in the world box `a`..`b`.
///
/// `points` is live for the same reason as [`create_polygon`]'s `sides`.
#[allow(clippy::too_many_arguments)]
pub fn create_star(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    points: u32,
    fill: Color,
) -> Transaction {
    let (origin, size) = local_box(parent_world, a, b);
    shape_at(
        id,
        parent,
        index,
        origin,
        NodeKind::Star {
            size,
            points: points.clamp(geometry::MIN_SIDES, geometry::MAX_SIDES),
            inner_ratio: STAR_DEFAULT_RATIO,
            corner_radius: 0.0,
            corner_smoothing: 0.0,
        },
        fill,
    )
}

/// Create a filled shape at a parent-local origin. The two-op create-then-fill
/// shape every drawn node shares.
fn shape_at(
    id: NodeId,
    parent: NodeId,
    index: usize,
    origin: Point,
    kind: NodeKind,
    fill: Color,
) -> Transaction {
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(Affine::translate(origin.to_vec2())),
            name: None,
        },
        Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(fill).into(),
                visible: true,
            }]),
        },
    ])
}

/// Create a line from world point `a` to `b` under `parent`, stroked with
/// `color` at `width`. The node origin sits at `a`; `end` is `b` in local space.
#[allow(clippy::too_many_arguments)]
pub fn create_line(
    id: NodeId,
    parent: NodeId,
    index: usize,
    parent_world: Affine,
    a: Point,
    b: Point,
    color: Color,
    width: f64,
) -> Transaction {
    let inv = parent_world.inverse();
    let la = inv * a;
    let lb = inv * b;
    let end = Point::new(lb.x - la.x, lb.y - la.y);
    Transaction(vec![
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Line { end },
            transform: Some(Affine::translate(la.to_vec2())),
            name: None,
        },
        Operation::SetStrokes {
            id,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(color).into(),
                width,
                ..Default::default()
            }]),
        },
    ])
}
