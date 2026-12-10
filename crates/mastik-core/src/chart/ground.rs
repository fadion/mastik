//! A chart's chrome colours and the ground it is drawn on.

use super::Chart;
use crate::id::NodeId;
use crate::node::{Node, NodeKind};
use crate::variable::BrushSource;

/// A chart's chrome colours for one ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    /// The labels' ink.
    pub ink: peniko::Color,
    /// The axes' lines and ticks.
    pub axis: peniko::Color,
    /// The gridlines.
    pub grid: peniko::Color,
    /// The ground it is drawn for.
    pub ground: peniko::Color,
}

/// The fixed chrome of *Light* or (`dark`) *Dark*: the ink as legible, the axes
/// and gridlines as quiet, against that theme's standard ground.
pub fn chrome(dark: bool) -> Chrome {
    if dark {
        Chrome {
            ink: grey(0.72),
            axis: grey(0.38),
            grid: grey(0.22),
            ground: peniko::Color::from_rgb8(0x18, 0x18, 0x1B),
        }
    } else {
        Chrome {
            ink: grey(0.35),
            axis: grey(0.75),
            grid: grey(0.9),
            ground: peniko::Color::WHITE,
        }
    }
}

fn grey(l: f32) -> peniko::Color {
    peniko::Color::new([l, l, l, 1.0])
}

/// The share of the ink over the ground an *Auto* chart's gridlines and axes
/// are drawn in.
pub(super) const AUTO_GRID: f32 = 0.12;
pub(super) const AUTO_AXIS: f32 = 0.30;
/// How much more contrast the dark theme's ink must win by before *Auto* picks
/// it, so a mid grey reads the same each time rather than flipping per nudge.
const AUTO_TIE: f64 = 0.25;

/// `top` at `k` over `ground`, opaque.
pub(crate) fn mix(ground: peniko::Color, top: peniko::Color, k: f32) -> peniko::Color {
    let [gr, gg, gb, _] = ground.components;
    let [tr, tg, tb, _] = top.components;
    peniko::Color::new([
        gr + (tr - gr) * k,
        gg + (tg - gg) * k,
        gb + (tb - gb) * k,
        1.0,
    ])
}

/// The WCAG contrast ratio between two colours, 1 to 21: [`crate::contrast::ratio`]
/// with each channel clamped into sRGB first, since a chart's colours may be
/// wide-gamut and its answer must stay in that range.
pub(crate) fn contrast(a: peniko::Color, b: peniko::Color) -> f64 {
    let srgb = |c| crate::contrast::rgb(c).map(|v| v.clamp(0.0, 1.0));
    crate::contrast::ratio(srgb(a), srgb(b))
}

/// Whether *Auto* draws dark on `ground`: the dark theme's ink contrasts more
/// with it than the light theme's, by more than [`AUTO_TIE`].
pub fn dark_on(ground: peniko::Color) -> bool {
    contrast(chrome(true).ink, ground) > contrast(chrome(false).ink, ground) + AUTO_TIE
}

/// Where a chart's ground was read ([`ground_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundFrom {
    /// The chart frame's own fill.
    Own,
    /// The nearest painted ancestor frame.
    Ancestor(NodeId),
    /// The page.
    Page,
}

/// The ground a chart is drawn on: what a hollow point fills with and what
/// *Auto* reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    /// The chart frame's own fill as it is, binding included; anything else's
    /// as its colour in the chart's modes, so the chart frame stays the only
    /// user of the variables its parts draw.
    pub brush: BrushSource,
    /// The colour it draws, opaque.
    pub colour: peniko::Color,
    pub from: GroundFrom,
    /// The colour each variable the chart binds draws at the chart, so the
    /// generator can judge contrast without the document.
    pub vars: Vec<(crate::VarId, peniko::Color)>,
}

impl Ground {
    /// A ground of `colour` alone, for a chart drawn outside a document.
    pub fn plain(colour: peniko::Color) -> Ground {
        Ground {
            brush: BrushSource::Literal(crate::Brush::Solid(colour)),
            colour,
            from: GroundFrom::Page,
            vars: Vec::new(),
        }
    }
}

/// `top` composited over `under`, straight alpha.
fn over(top: peniko::Color, under: peniko::Color) -> peniko::Color {
    let [tr, tg, tb, ta] = top.components;
    let [ur, ug, ub, ua] = under.components;
    let a = ta + ua * (1.0 - ta);
    if a <= 0.0 {
        return peniko::Color::TRANSPARENT;
    }
    let ch = |t: f32, u: f32| (t * ta + u * ua * (1.0 - ta)) / a;
    peniko::Color::new([ch(tr, ur), ch(tg, ug), ch(tb, ub), a])
}

/// The colour a node's visible fills make, each over the ones under it (a
/// gradient read as its first stop, an image not at all); `None` when nothing
/// is painted.
fn painted(doc: &crate::Document, n: &Node) -> Option<peniko::Color> {
    painted_by(doc, n.id, &n.paint.fills)
}

/// [`painted`] over `fills`, resolved at node `id`.
fn painted_by(
    doc: &crate::Document,
    id: NodeId,
    fills: &[crate::item::Keyed<crate::node::Fill>],
) -> Option<peniko::Color> {
    let mut colour: Option<peniko::Color> = None;
    for f in fills.iter().filter(|f| f.visible) {
        let c = match &*doc.resolve_brush(id, &f.brush) {
            crate::Brush::Solid(c) => *c,
            // At the ramp's own opacity, which every stop's alpha draws under.
            crate::Brush::Gradient(g) => match g.gradient.stops.first() {
                Some(s) => s
                    .color
                    .to_alpha_color::<peniko::color::Srgb>()
                    .multiply_alpha(g.opacity.clamp(0.0, 1.0)),
                None => continue,
            },
            _ => continue,
        };
        colour = Some(colour.map_or(c, |under| over(c, under)));
    }
    colour.filter(|c| c.components[3] > 0.0)
}

/// The ground colour chart `id` would read ([`ground_of`]) with `fills` as its
/// own: a picker's preview of the chart's background, so *Auto* turns with
/// the drag rather than on release.
pub fn ground_with(
    doc: &crate::Document,
    id: NodeId,
    fills: &[crate::item::Keyed<crate::node::Fill>],
) -> peniko::Color {
    let under = match doc.get(id).and_then(|n| n.parent) {
        Some(p) => ground_of(doc, p).colour,
        None => ground_of(doc, id).colour,
    };
    painted_by(doc, id, fills)
        .map_or(under, |c| over(c, under))
        .with_alpha(1.0)
}

/// The fill a chart made under `parent` starts with: white on an unpainted
/// canvas, none inside a painted frame, so a chart drawn on a card reads the
/// card.
pub fn starting_ground(doc: &crate::Document, parent: NodeId) -> Option<peniko::Color> {
    if doc
        .self_and_ancestors(parent)
        .filter_map(|a| doc.get(a))
        .any(|n| matches!(n.kind, NodeKind::Artboard { .. }) && painted(doc, n).is_some())
    {
        return None;
    }
    Some(peniko::Color::WHITE)
}

/// The ground chart `id` is drawn on: its own fills, else each ancestor frame's
/// in turn (groups skipped), else the page's ground, a translucent layer laid
/// over what is under it.
pub fn ground_of(doc: &crate::Document, id: NodeId) -> Ground {
    let page = doc
        .page_of(id)
        .and_then(|p| doc.page(p))
        .and_then(|p| p.ground)
        .unwrap_or(crate::DEFAULT_CANVAS_BACKGROUND)
        .with_alpha(1.0);
    let mut above: Option<peniko::Color> = None;
    let mut from = GroundFrom::Page;
    for n in doc.self_and_ancestors(id).filter_map(|a| doc.get(a)) {
        if matches!(n.kind, NodeKind::Artboard { .. })
            && let Some(c) = painted(doc, n)
        {
            if from == GroundFrom::Page {
                from = if n.id == id {
                    GroundFrom::Own
                } else {
                    GroundFrom::Ancestor(n.id)
                };
            }
            above = Some(above.map_or(c, |a| over(a, c)));
            if above.is_some_and(|a| a.components[3] >= 1.0) {
                break;
            }
        }
    }
    let colour = above.map_or(page, |a| over(a, page)).with_alpha(1.0);
    // The own fill passes as it is, binding included, while it alone makes the
    // ground: one visible fill, opaque.
    let own: Vec<&BrushSource> = doc
        .get(id)
        .map(|n| {
            n.paint
                .fills
                .iter()
                .filter(|f| f.visible)
                .map(|f| &f.brush)
                .collect()
        })
        .unwrap_or_default();
    let opaque = |b: &BrushSource| matches!(&*doc.resolve_brush(id, b), crate::Brush::Solid(c) if c.components[3] >= 1.0);
    let brush = match own.as_slice() {
        [b] if from == GroundFrom::Own && opaque(b) => (*b).clone(),
        _ => BrushSource::Literal(crate::Brush::Solid(colour)),
    };
    let mut vars: Vec<(crate::VarId, peniko::Color)> = Vec::new();
    let chart = doc.get(id).and_then(|n| n.chart());
    for b in chart.into_iter().flat_map(Chart::brushes).chain([&brush]) {
        if let BrushSource::Bound { var, .. } = b
            && !vars.iter().any(|(v, _)| v == var)
            && let Some(crate::variable::Value::Color(c)) = doc.resolve_var(id, *var)
        {
            vars.push((*var, c));
        }
    }
    Ground {
        brush,
        colour,
        from,
        vars,
    }
}
