//! `chart::generate`: a description laid out into a size, as the parts that
//! draw it (`docs/design/charts.md`, *Laid out, not placed*).
//!
//! Every part carries both its place at this size (its stored transform and
//! geometry) and the layout that keeps it there as the frame resizes (insets in
//! percent of the plot, flex and grid on the containers), so the parts draw
//! right before any layout runs and reflow with it after.
//!
//! This module holds the entry points, the data read off the table and the
//! state the passes share; each chart kind's pass is a child module, beside
//! [`kit`] (the parts' drawing), [`place`] (their insets and label placement)
//! and [`axes`](mod@axes) (a categorical chart's body).

mod axes;
mod bars;
mod kit;
mod lines;
mod pie;
mod place;
mod radar;
mod sankey;
mod scatter;
mod waterfall;

use axes::*;
use bars::*;
use kit::*;
use lines::*;
use pie::*;
use place::*;
use radar::*;
use sankey::*;
use scatter::*;
use waterfall::*;

use super::colours::place_fill;
use super::scale::{self, Ticks};
use super::{
    Axis, AxisSide, Chart, ChartKind, ColumnId, LabelAngle, LegendPosition, PartKey, PartRole,
    Stacking, ValuePosition, drawn_number,
};
// The chart items the child modules name as `super::X`.
use super::{
    Align, At, BarShape, Curve, Dash, EndInk, EndLabel, FlowAlign, FlowColour, Gridlines,
    InsideInk, LabelAt, MAX_COLUMNS, MAX_FLOWS, MAX_MARKS, MAX_ROWS, MAX_SANKEY_NODES, NodeLabels,
    Options, Order, PieLabel, PointShape, PointStyle, RADAR_SPOKES, RadarGrid, RefAxis, RefKind,
    Reference, Stat, Step, Swatch, Waterfall, contrast, mix,
};
use crate::container::{
    AlignContent, AlignItems, AutoMargins, Dimension, Display, Flex, FlexDirection, FlexWrap, Grid,
    GridLines, GridPlacement, Insets, JustifyContent, LayoutItem, LengthPct, Track, TrackBreadth,
    TrackSize,
};
use crate::node::{Fill, NodeKind, Stroke, TextSizing};
use crate::typography::TextStyle;
use crate::variable::BrushSource;
use kurbo::{Affine, Point, Rect, RoundedRectRadii, Shape, Size};

/// One generated node: its role, where it hangs, and everything it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub key: PartKey,
    /// The part it is a child of; `None` hangs it on the chart frame.
    pub parent: Option<PartKey>,
    pub name: String,
    pub kind: NodeKind,
    pub transform: Affine,
    pub fills: Vec<Fill>,
    pub strokes: Vec<Stroke>,
    pub opacity: f32,
    pub insets: Insets,
    pub display: Option<Display>,
    pub item: LayoutItem,
    /// A container that clips what it holds (a run below zero); every other
    /// container lets a label overflow it.
    pub clip: bool,
}

/// What [`generate`] makes of a chart at a size.
#[derive(Clone, Debug, PartialEq)]
pub struct Generated {
    /// The chart frame's own layout.
    pub display: Display,
    /// Parents before their children, siblings bottom to top.
    pub parts: Vec<Part>,
    /// Values the kind cannot draw, each with its reason, for the card's line.
    pub left_out: Vec<String>,
    /// The value axis's and a numeric category axis's drawn extent, min to
    /// max — what *Auto range* turned off starts from, so the axis holds.
    pub extents: [Option<(f64, f64)>; 2],
}

/// Why a chart draws nothing new.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// More marks than [`super::MAX_MARKS`]: the count and what they are.
    TooManyMarks { count: usize, what: &'static str },
    /// A Sankey whose flows lead back to a node already passed, named as the
    /// loop runs: `Signup → Search → Signup`.
    LoopsBack(String),
}

/// The gap between an axis's labels and the plot.
const AXIS_GAP: f64 = 6.0;
/// The legend's gap between items, and between a swatch and its label.
const LEGEND_GAP: f64 = 12.0;
const SWATCH_GAP: f64 = 6.0;
/// A legend swatch's side.
const SWATCH: f64 = 10.0;
/// A *Line* legend swatch's length and stroke.
const LINE_SWATCH: f64 = 14.0;
const LINE_SWATCH_W: f64 = 2.0;
/// The space between a value label and its bar.
const VALUE_GAP: f64 = 4.0;
/// A tick mark's length, out from the plot into its axis's track.
const TICK_LEN: f64 = 4.0;
/// A dashed gridline's dash and gap.
const GRID_DASH: [f64; 2] = [3.0, 3.0];

/// The palettes' colours, in the order series take them, for a light ground or
/// (`dark`) a dark one. A dark colour is its light twin at the same place,
/// lifted to hold its contrast against [`super::chrome`]'s dark ground, so a
/// series keeps its hue when the chart changes ground.
pub fn palette(p: super::Palette, dark: bool) -> &'static [[u8; 3]] {
    if dark {
        return dark_palette(p);
    }
    match p {
        // Every two at least 7 apart (CIE76) under the three dichromacies
        // (`mastik-render`'s vision tests).
        super::Palette::Mastik => &[
            [0x3B, 0x6F, 0xE0],
            [0xE0, 0x6C, 0x1E],
            [0x2E, 0xA8, 0x8A],
            [0xD9, 0x4E, 0x7A],
            [0x7A, 0x52, 0xC8],
            [0xC9, 0xA2, 0x27],
            [0x4A, 0xA8, 0xD8],
            [0x7A, 0x7A, 0x7A],
        ],
        super::Palette::Cool => &[
            [0x1F, 0x4E, 0x99],
            [0x2E, 0x86, 0xC1],
            [0x48, 0xC9, 0xB0],
            [0x5D, 0x6D, 0x7E],
            [0x76, 0xD7, 0xEA],
            [0x1A, 0x93, 0x6F],
        ],
        super::Palette::Warm => &[
            [0xC0, 0x39, 0x2B],
            [0xE6, 0x7E, 0x22],
            [0xF1, 0xC4, 0x0F],
            [0xA0, 0x40, 0x00],
            [0xE8, 0x8E, 0x8E],
            [0x8E, 0x44, 0xAD],
        ],
        super::Palette::Mono => &[
            [0x1E, 0x3A, 0x5F],
            [0x2F, 0x5C, 0x93],
            [0x4A, 0x7F, 0xC1],
            [0x7B, 0xA4, 0xD9],
            [0xAE, 0xC8, 0xEA],
        ],
    }
}

/// [`palette`]'s dark-ground colours.
fn dark_palette(p: super::Palette) -> &'static [[u8; 3]] {
    match p {
        // Held apart as the light set is.
        super::Palette::Mastik => &[
            [0x6B, 0x95, 0xF0],
            [0xF0, 0x8C, 0x3C],
            [0x3C, 0xC4, 0xA1],
            [0xE2, 0x5D, 0x88],
            [0x94, 0x68, 0xE2],
            [0xE8, 0xCC, 0x4E],
            [0x6E, 0xC2, 0xEC],
            [0x8C, 0x8C, 0x8C],
        ],
        super::Palette::Cool => &[
            [0x5A, 0x8A, 0xD6],
            [0x4F, 0xA6, 0xDE],
            [0x5F, 0xDC, 0xC3],
            [0x8E, 0x9D, 0xAD],
            [0x9A, 0xE4, 0xF2],
            [0x2D, 0xBB, 0x8F],
        ],
        super::Palette::Warm => &[
            [0xE5, 0x58, 0x4A],
            [0xF0, 0x96, 0x4A],
            [0xF5, 0xD3, 0x3F],
            [0xD0, 0x6A, 0x26],
            [0xF2, 0xAA, 0xAA],
            [0xB2, 0x6F, 0xD0],
        ],
        // Brightest first: on a dark ground the first series leads, as the
        // darkest does on a light one.
        super::Palette::Mono => &[
            [0xC7, 0xDB, 0xF5],
            [0x9C, 0xBE, 0xEB],
            [0x6E, 0x9D, 0xDC],
            [0x4A, 0x7F, 0xC1],
            [0x2F, 0x5C, 0x93],
        ],
    }
}

fn rgb(c: [u8; 3]) -> BrushSource {
    BrushSource::Literal(crate::Brush::Solid(peniko::Color::from_rgb8(
        c[0], c[1], c[2],
    )))
}

/// One series as drawn: its column, name, colour and values by row (`None` for
/// an empty cell or one left out).
struct SeriesData {
    column: ColumnId,
    name: String,
    fill: BrushSource,
    values: Vec<Option<f64>>,
}

/// What the table says, read for the kind: the categories (rows whose category
/// is not empty) and the visible series.
struct Data {
    categories: Vec<String>,
    series: Vec<SeriesData>,
    left_out: Vec<String>,
    /// Each category's own colour, by drawn place, when the bars are coloured
    /// by category (`Options::by_category`); empty otherwise.
    by_category: Vec<BrushSource>,
}

fn read(chart: &Chart) -> Data {
    let t = &chart.table;
    let mut left_out = Vec::new();
    let cat = chart.mapping.category.and_then(|c| t.index_of(c));
    let mut rows = Vec::new();
    for (i, r) in t.rows.iter().enumerate() {
        match cat {
            Some(c) if r[c].trim().is_empty() => {
                left_out.push(format!("Row {}: no category", i + 1));
            }
            Some(c) => rows.push((i, r[c].trim().to_string())),
            None => rows.push((i, format!("{}", i + 1))),
        }
    }
    let mut series = Vec::new();
    for (n, &col) in chart.mapping.series.iter().enumerate() {
        let Some(at) = t.index_of(col).filter(|_| chart.draws_series(col)) else {
            continue;
        };
        let style = chart.series.iter().find(|s| s.column == col);
        let name = t.columns[at].name.clone();
        let mut values = Vec::with_capacity(rows.len());
        for (i, _) in &rows {
            let cell = t.rows[*i][at].trim();
            if cell.is_empty() {
                values.push(None);
            } else if let Some(v) = drawn_number(cell) {
                values.push(Some(v));
            } else {
                left_out.push(format!("{name}, row {}: “{cell}” is not a number", i + 1));
                values.push(None);
            }
        }
        series.push(SeriesData {
            column: col,
            name,
            fill: style
                .and_then(|s| s.fill.clone())
                .unwrap_or_else(|| place_fill(chart, n)),
            values,
        });
    }
    Data {
        categories: rows.into_iter().map(|(_, c)| c).collect(),
        series,
        left_out,
        by_category: Vec::new(),
    }
}

/// The order a column or bar chart draws its categories in, as their places
/// among the categories read (rows with no category left out); `None` in table
/// order or for any other kind. Keyed by the first series shown, or by each
/// stack's total when stacked; ties keep table order and a category with no
/// value goes last. A mark's index counts drawn places, so a reader mapping one
/// back to its row goes through this.
pub fn category_order(chart: &Chart) -> Option<Vec<usize>> {
    drawn_order(chart, &read(chart))
}

/// A waterfall's steps' names in drawn order, the final total last: what a
/// step's index counts. Empty for any other kind.
pub fn waterfall_steps(chart: &Chart) -> Vec<String> {
    if chart.kind != ChartKind::Waterfall {
        return Vec::new();
    }
    steps_named(chart, &read(chart))
}

/// Each of [`waterfall_steps`]' steps' category place, counting the categories
/// as a category mark's index does; `None` for the final total. Empty for any
/// other kind.
pub fn waterfall_step_categories(chart: &Chart) -> Vec<Option<usize>> {
    if chart.kind != ChartKind::Waterfall {
        return Vec::new();
    }
    walk(chart, &read(chart), &mut Vec::new())
        .into_iter()
        .map(|s| s.category)
        .collect()
}

fn steps_named(chart: &Chart, data: &Data) -> Vec<String> {
    walk(chart, data, &mut Vec::new())
        .into_iter()
        .map(|s| s.name)
        .collect()
}

fn drawn_order(chart: &Chart, data: &Data) -> Option<Vec<usize>> {
    let b = &chart.options.bars;
    if !matches!(chart.kind, ChartKind::Column | ChartKind::Bar) || b.order == super::Order::Table {
        return None;
    }
    let key = |c: usize| -> Option<f64> {
        if b.stacking == Stacking::Apart {
            data.series.first().and_then(|s| s.values[c])
        } else {
            let vs: Vec<f64> = data.series.iter().filter_map(|s| s.values[c]).collect();
            (!vs.is_empty()).then(|| vs.iter().sum())
        }
    };
    let mut order: Vec<usize> = (0..data.categories.len()).collect();
    let desc = b.order == super::Order::Descending;
    order.sort_by(|a, b| match (key(*a), key(*b)) {
        (Some(x), Some(y)) if desc => y.total_cmp(&x),
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    Some(order)
}

/// [`generate_on`] the ground the chart was last drawn on, as a plain colour:
/// for a picture or a preview drawn apart from the document.
pub fn generate(chart: &Chart, size: Size, family: &str) -> Result<Generated, Refusal> {
    let ground = super::Ground::plain(chart.grounded.unwrap_or(peniko::Color::WHITE));
    generate_on(chart, size, family, &ground)
}

/// Lays `chart` out into `size` as parts, on `ground` (`chart::ground_of`):
/// every unset colour derived for it. `family` is the document's default text
/// family, used when the chart names none.
pub fn generate_on(
    chart: &Chart,
    size: Size,
    family: &str,
    ground: &super::Ground,
) -> Result<Generated, Refusal> {
    let chart = &resolved(&chart.on(ground.colour));
    let mut data = read(chart);
    if let Some(order) = drawn_order(chart, &data) {
        data.categories = order.iter().map(|i| data.categories[*i].clone()).collect();
        for s in &mut data.series {
            s.values = order.iter().map(|i| s.values[*i]).collect();
        }
    }
    if super::by_category(chart)
        && let Some(marks) = super::named_marks(chart)
    {
        let fallback = data.series.first().map(|s| s.fill.clone());
        data.by_category = data
            .categories
            .iter()
            .filter_map(|c| {
                marks
                    .iter()
                    .find(|(n, _)| n == c)
                    .map(|(_, f)| f.clone())
                    .or_else(|| fallback.clone())
            })
            .collect();
    }
    // A pie's slices are its legend's entries; every other kind's are its series.
    let slices = (chart.kind == ChartKind::Pie).then(|| pie_slices(chart, &mut data));
    let clouds = (chart.kind == ChartKind::Scatter).then(|| scatter_clouds(chart, &mut data));
    // Refused before the legend measures an entry for each.
    if let Some(s) = slices.as_ref().filter(|s| s.len() > super::MAX_SLICES) {
        return Err(Refusal::TooManyMarks {
            count: s.len(),
            what: "slices",
        });
    }
    let points: usize = clouds.iter().flatten().map(|c| c.points.len()).sum();
    if points > super::MAX_MARKS {
        return Err(Refusal::TooManyMarks {
            count: points,
            what: "points",
        });
    }
    let mut entries: Vec<Entry> = match (&slices, &clouds) {
        // A waterfall's colours belong to the step, not the series.
        _ if chart.kind == ChartKind::Waterfall => [
            super::Step::Increase,
            super::Step::Decrease,
            super::Step::Total,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, step)| Entry {
            series: i as u32,
            index: 0,
            name: step_word(step).into(),
            fill: step_fill(chart, step),
            dash: super::Dash::Solid,
        })
        .collect(),
        // Bars coloured by category list their categories, as a pie does.
        _ if !data.by_category.is_empty() => data
            .categories
            .iter()
            .zip(&data.by_category)
            .enumerate()
            .map(|(i, (name, fill))| Entry {
                series: i as u32,
                index: 0,
                name: name.clone(),
                fill: fill.clone(),
                dash: super::Dash::Solid,
            })
            .collect(),
        (Some(s), _) => s
            .iter()
            .map(|s| Entry {
                series: s.index,
                index: 0,
                name: s.name.clone(),
                fill: s.fill.clone(),
                dash: super::Dash::Solid,
            })
            .collect(),
        (_, Some(c)) => c
            .iter()
            .map(|c| Entry {
                series: c.id,
                index: 0,
                name: c.name.clone(),
                fill: c.fill.clone(),
                dash: super::Dash::Solid,
            })
            .collect(),
        _ => data
            .series
            .iter()
            .map(|s| Entry {
                series: s.column.0,
                index: 0,
                name: s.name.clone(),
                fill: s.fill.clone(),
                dash: chart
                    .series
                    .iter()
                    .find(|st| st.column == s.column)
                    .map_or(super::Dash::Solid, |st| st.dash),
            })
            .collect(),
    };
    // A swatch for the below-zero colour, while some value is below.
    let percent = match chart.kind {
        ChartKind::Column | ChartKind::Bar => chart.options.bars.stacking == Stacking::Percent,
        ChartKind::Area => chart.options.lines.area_stacking == Stacking::Percent,
        _ => false,
    };
    if let Some(below) = &chart.options.below_zero
        && !percent
        && matches!(
            chart.kind,
            ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area
        )
        && data
            .series
            .iter()
            .any(|s| s.values.iter().flatten().any(|v| *v < 0.0))
    {
        entries.push(Entry {
            series: 0,
            index: BELOW_ZERO_INDEX,
            name: "Below zero".into(),
            fill: below.clone(),
            dash: super::Dash::Solid,
        });
    }
    let data = data;
    let o = &chart.options;
    let text = Text::of(o, family);
    let mut parts = Vec::new();
    let mut out = Out {
        parts: &mut parts,
        text: &text,
        extents: [None; 2],
        ground: ground.brush.clone(),
        ground_colour: ground.colour,
        vars: &ground.vars,
        left_out: Vec::new(),
        ref_labels: Vec::new(),
    };

    let legend_at = match o.legend.position {
        LegendPosition::Off => None,
        p if entries.is_empty() || matches!(chart.kind, ChartKind::Sankey) => {
            let _ = p;
            None
        }
        p => Some(p),
    };
    let row = matches!(
        legend_at,
        Some(LegendPosition::Left | LegendPosition::Right)
    );
    let pad = o.padding;
    let inner = Size::new(
        (size.width - 2.0 * pad).max(0.0),
        (size.height - 2.0 * pad).max(0.0),
    );

    // The legend first: its size decides the body's.
    let swatch = chart.drawn_swatch();
    let legend = legend_at.map(|at| legend_items(&entries, swatch, &text, at, inner));
    let legend_box = legend.as_ref().map_or(Size::ZERO, |l| l.size);
    let body = if row {
        Size::new(
            (inner.width - legend_box.width - o.gap).max(0.0),
            inner.height,
        )
    } else if legend.is_some() {
        Size::new(
            inner.width,
            (inner.height - legend_box.height - o.gap).max(0.0),
        )
    } else {
        inner
    };
    let legend_first = matches!(legend_at, Some(LegendPosition::Top | LegendPosition::Left));
    let body_at = Point::new(
        pad + if row && legend_first {
            legend_box.width + o.gap
        } else {
            0.0
        },
        pad + if !row && legend_first {
            legend_box.height + o.gap
        } else {
            0.0
        },
    );
    let legend_origin = Point::new(
        pad + if row && !legend_first {
            body.width + o.gap
        } else {
            0.0
        },
        pad + if !row && !legend_first {
            body.height + o.gap
        } else {
            0.0
        },
    );

    let emit_legend = |out: &mut Out| {
        if let Some(l) = &legend {
            out.legend(l, legend_origin, row, o.legend.align);
        }
    };
    if legend_first {
        emit_legend(&mut out);
    }
    let mut sankey_left = Vec::new();
    match chart.kind {
        ChartKind::Column | ChartKind::Bar => {
            bars(chart, &data, body, body_at, &mut out)?;
        }
        ChartKind::Waterfall => {
            waterfall(chart, &data, body, body_at, &mut out)?;
        }
        ChartKind::Radar => {
            radar(chart, &data, body, body_at, row, &mut out)?;
        }
        ChartKind::Line | ChartKind::Area => {
            lines(chart, &data, body, body_at, &mut out)?;
        }
        ChartKind::Sankey => {
            let mut left = Vec::new();
            sankey(chart, &mut left, body, body_at, &mut out)?;
            sankey_left = left;
        }
        ChartKind::Scatter => {
            scatter(
                chart,
                &data,
                clouds.as_deref().unwrap_or(&[]),
                body,
                body_at,
                &mut out,
            )?;
        }
        ChartKind::Pie => {
            pie(
                chart,
                slices.as_deref().unwrap_or(&[]),
                body,
                body_at,
                row,
                &mut out,
            )?;
        }
    }
    if !legend_first {
        emit_legend(&mut out);
    }

    let display = Display::Flex(Flex {
        direction: if row {
            FlexDirection::Row
        } else {
            FlexDirection::Column
        },
        wrap: FlexWrap::NoWrap,
        justify_content: JustifyContent::Start,
        align_items: AlignItems::Stretch,
        align_content: AlignContent::default(),
        row_gap: o.gap,
        column_gap: o.gap,
        padding: [pad; 4],
        ..Flex::default()
    });
    let extents = out.extents;
    let notes = std::mem::take(&mut out.left_out);
    // A waterfall's marks count its steps, which skip blank rows and add the final total.
    let steps = (chart.kind == ChartKind::Waterfall).then(|| steps_named(chart, &data));
    let names = Names {
        categories: steps.as_deref().unwrap_or(&data.categories),
        // A scatter's marks are keyed by its clouds, whose group ids may equal
        // a column id.
        series: match &clouds {
            Some(c) => c.iter().map(|c| (c.id, c.name.as_str())).collect(),
            None => data
                .series
                .iter()
                .map(|s| (s.column.0, s.name.as_str()))
                .collect(),
        },
        slices: slices
            .iter()
            .flatten()
            .map(|s| (s.index, s.name.as_str()))
            .collect(),
        by_category: !data.by_category.is_empty(),
    };
    apply_highlight(chart, &names, &mut parts);
    let mut left_out = data.left_out;
    left_out.extend(sankey_left);
    left_out.extend(notes);
    Ok(Generated {
        display,
        parts,
        left_out,
        extents,
    })
}

/// What a highlight reads a part's key by: the drawn categories, the series
/// and scatter groups by key, a pie's slices by key.
struct Names<'a> {
    categories: &'a [String],
    series: Vec<(u32, &'a str)>,
    slices: Vec<(u32, &'a str)>,
    /// Legend entries are categories (colour by category).
    by_category: bool,
}

/// The parts of a highlighted chart's other marks muted or faded, its value
/// labels on them dropped under *Highlighted only*, their category labels in the
/// muted colour, and a muted series drawn under the highlighted, a muted line
/// thinner. A highlight naming nothing drawn, or a target the kind does not
/// light (`ChartKind::highlights`), leaves every mark as it is.
fn apply_highlight(chart: &Chart, names: &Names, parts: &mut Vec<Part>) {
    let h = &chart.highlight;
    let (by_categories, by_series) = chart.kind.highlights();
    let (cats, series) = match &h.target {
        super::Highlighted::None => return,
        super::Highlighted::Categories(n) if by_categories => (Some(n), None),
        super::Highlighted::Series(n) if by_series => (None, Some(n)),
        _ => return,
    };
    let series_of = |k: u32| names.series.iter().find(|(c, _)| *c == k).map(|(_, n)| *n);
    // Whether the mark keyed `k` is lit: `None` for a part a highlight leaves
    // alone.
    let lit = |k: &PartKey| -> Option<bool> {
        let by_cat = |i: u32| {
            let name = match chart.kind {
                ChartKind::Pie => names.slices.iter().find(|(s, _)| *s == i).map(|(_, n)| *n),
                _ => names.categories.get(i as usize).map(String::as_str),
            };
            cats.map(|c| name.is_some_and(|n| c.iter().any(|x| x == n)))
        };
        let by_series =
            |s: u32| series.map(|names| series_of(s).is_some_and(|n| names.iter().any(|x| x == n)));
        match k.role {
            // A lollipop's slot is a frame with no paint; its stem and head carry it.
            PartRole::Bar | PartRole::Stem | PartRole::Head => {
                by_cat(k.index).or_else(|| by_series(k.series))
            }
            PartRole::Slice => by_cat(k.index),
            PartRole::ValueLabel if chart.kind == ChartKind::Pie => by_cat(k.index),
            PartRole::ValueLabel | PartRole::Point => match chart.kind {
                ChartKind::Scatter => by_series(k.series),
                _ => by_cat(k.index).or_else(|| by_series(k.series)),
            },
            PartRole::Line | PartRole::Area => by_series(k.series),
            PartRole::CategoryLabel | PartRole::Total => by_cat(k.index),
            // A waterfall's swatches key its step kinds, which no highlight names.
            PartRole::LegendSwatch if chart.kind == ChartKind::Waterfall => None,
            PartRole::LegendSwatch if k.index == BELOW_ZERO_INDEX => None,
            PartRole::LegendSwatch if chart.kind == ChartKind::Pie || names.by_category => {
                by_cat(k.series)
            }
            PartRole::LegendSwatch => by_series(k.series),
            _ => None,
        }
    };
    // Nothing drawn is lit: the highlight names nothing here, so it does nothing.
    let any = parts.iter().any(|p| {
        matches!(
            p.key.role,
            PartRole::Bar | PartRole::Slice | PartRole::Line | PartRole::Point
        ) && lit(&p.key) == Some(true)
    });
    if !any {
        return;
    }
    let muted = chart.muted();
    let dim = |b: &BrushSource| match h.others {
        super::Others::Muted => muted.clone(),
        super::Others::Faded => tinted(b, super::FADED),
    };
    // Dropped in one pass, and the lit series moved in one, below: the scrub
    // preview regenerates a chart every frame, and a part at a time is
    // quadratic in a chart at the mark cap.
    let mut keep = vec![true; parts.len()];
    for (i, p) in parts.iter_mut().enumerate() {
        if lit(&p.key) != Some(false) {
            continue;
        }
        match p.key.role {
            PartRole::ValueLabel | PartRole::Total if h.values_only => keep[i] = false,
            PartRole::ValueLabel | PartRole::Total => {}
            PartRole::CategoryLabel => {
                for f in &mut p.fills {
                    f.brush = dim(&f.brush);
                }
            }
            _ => {
                for f in &mut p.fills {
                    f.brush = dim(&f.brush);
                }
                for s in &mut p.strokes {
                    s.brush = dim(&s.brush);
                    if p.key.role == PartRole::Line {
                        s.width *= 0.75;
                    }
                }
            }
        }
    }
    let mut kept = keep.into_iter();
    parts.retain(|_| kept.next().unwrap_or(true));
    // A muted series goes under the lit ones, keeping their order. Only the
    // kinds whose series overlap: a bar's series sit in slots of their own.
    let unlit_series = parts.iter().any(|p| {
        p.key.role == PartRole::Series
            && p.key.index == 0
            && !by_series_name(series, series_of(p.key.series))
    });
    let overlap = matches!(
        chart.kind,
        ChartKind::Line | ChartKind::Area | ChartKind::Radar | ChartKind::Scatter
    );
    if overlap && unlit_series {
        let lit_series = |p: &Part| {
            p.key.role == PartRole::Series
                && p.key.index == 0
                && by_series_name(series, series_of(p.key.series))
        };
        // The end of the run under the part at `at`: everything after it whose
        // parent is in the run, which follows it.
        let run_end = |parts: &[Part], at: usize| {
            let mut under: rustc_hash::FxHashSet<PartKey> = [parts[at].key].into_iter().collect();
            let mut end = at + 1;
            while end < parts.len() && parts[end].parent.is_some_and(|k| under.contains(&k)) {
                under.insert(parts[end].key);
                end += 1;
            }
            end
        };
        // Each lit series' frame with everything under it.
        let mut moved = vec![false; parts.len()];
        let mut i = 0;
        while i < parts.len() {
            if lit_series(&parts[i]) {
                let end = run_end(parts, i);
                moved[i..end].fill(true);
                i = end;
            } else {
                i += 1;
            }
        }
        let (mut lits, mut rest) = (Vec::new(), Vec::with_capacity(parts.len()));
        for (p, m) in std::mem::take(parts).into_iter().zip(moved) {
            match m {
                true => lits.push(p),
                false => rest.push(p),
            }
        }
        // After the last unlit series' subtree, so they draw over it.
        let at = rest
            .iter()
            .rposition(|p| p.key.role == PartRole::Series && p.key.index == 0)
            .map_or(rest.len(), |at| run_end(&rest, at));
        rest.splice(at..at, lits);
        *parts = rest;
    }
}

/// Whether the series named `name` is among `names`.
fn by_series_name(names: Option<&Vec<String>>, name: Option<&str>) -> bool {
    names.is_some_and(|ns| name.is_some_and(|n| ns.iter().any(|x| x == n)))
}

/// `chart` with every unset chrome colour set to what it derives
/// (`Chart::ink` and its neighbours), so the passes below read them as set.
fn resolved(chart: &Chart) -> Chart {
    let mut c = chart.clone();
    c.options.text.ink = Some(chart.ink());
    for value in [true, false] {
        let (axis, grid) = (chart.axis_colour(value), chart.grid_colour(value));
        let a = if value {
            &mut c.options.value_axis
        } else {
            &mut c.options.category_axis
        };
        a.colour = Some(axis);
        a.grid.colour = Some(grid);
    }
    c
}

/// A chrome colour [`resolved`] has set.
fn set(b: &Option<BrushSource>) -> BrushSource {
    b.clone()
        .unwrap_or(BrushSource::Literal(crate::Brush::Solid(
            peniko::Color::TRANSPARENT,
        )))
}

fn key(role: PartRole, series: u32, index: u32) -> PartKey {
    PartKey {
        role,
        series,
        index,
    }
}

/// The body fills what the legend leaves, along the frame's axis and across it.
fn body_item(row: bool) -> LayoutItem {
    let mut item = LayoutItem {
        grow: 1.0,
        basis: Dimension::Px(0.0),
        ..LayoutItem::default()
    };
    if row {
        item.min_width = Dimension::Px(0.0);
        item.height = Dimension::Percent(100.0);
    } else {
        item.min_height = Dimension::Px(0.0);
        item.width = Dimension::Percent(100.0);
    }
    item
}

/// The chart's type, resolved.
struct Text {
    family: String,
    /// Each role's size, weight and ink, in [`Role`]'s order.
    roles: [(f64, u16, BrushSource); 4],
}

/// The kind of a label, which sets its size, weight and ink (`ChartText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Tick,
    Value,
    Legend,
    Title,
}

impl Text {
    /// The type `o` sets each role in, `family` taking an unnamed one, every
    /// unset weight and ink the chart's.
    fn of(o: &super::Options, family: &str) -> Text {
        let t = &o.text;
        let role = |size: f64, r: &super::RoleText| {
            (
                size,
                r.weight.unwrap_or(t.weight),
                r.ink.clone().unwrap_or_else(|| set(&t.ink)),
            )
        };
        Text {
            family: if t.family.is_empty() {
                family.to_string()
            } else {
                t.family.clone()
            },
            roles: [
                role(t.tick_size, &t.tick),
                role(t.value_size, &t.value),
                role(t.legend_size, &t.legend),
                role(t.title_size, &t.title),
            ],
        }
    }

    fn size(&self, r: Role) -> f64 {
        self.roles[r as usize].0
    }

    fn weight(&self, r: Role) -> u16 {
        self.roles[r as usize].1
    }

    fn ink(&self, r: Role) -> BrushSource {
        self.roles[r as usize].2.clone()
    }

    fn kind(&self, content: &str, r: Role) -> NodeKind {
        self.kind_weighted(content, r, self.weight(r))
    }

    /// [`Self::kind`] at `weight` rather than the role's own.
    fn kind_weighted(&self, content: &str, r: Role, weight: u16) -> NodeKind {
        NodeKind::Text {
            content: content.to_string(),
            style: Box::new(TextStyle {
                font_family: self.family.clone(),
                font_size: self.size(r),
                weight,
                ..TextStyle::default()
            }),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing: TextSizing::Auto,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        }
    }

    /// The box `content` sets in as role `r`, from the same layout a text node
    /// uses.
    fn measure(&self, content: &str, r: Role) -> Rect {
        crate::geometry::local_bounds(&self.kind(content, r), None).unwrap_or(Rect::new(
            0.0,
            0.0,
            0.0,
            self.size(r) * 1.2,
        ))
    }
}

/// The parts being written, and the type they set labels in.
struct Out<'a> {
    parts: &'a mut Vec<Part>,
    text: &'a Text,
    /// [`Generated::extents`], written where the axes are ticked.
    extents: [Option<(f64, f64)>; 2],
    /// The ground the chart is drawn on (`Ground::brush`), and its colour.
    ground: BrushSource,
    ground_colour: peniko::Color,
    /// The colours of the variables the chart binds (`Ground::vars`).
    vars: &'a [(crate::VarId, peniko::Color)],
    /// What a pass left out and says on the card, beside the data's.
    left_out: Vec<String>,
    /// The reference labels placed so far, in the plot's space: a later one
    /// moves off them or is left out.
    ref_labels: Vec<Rect>,
}

fn fill(brush: BrushSource) -> Vec<Fill> {
    vec![Fill {
        brush,
        visible: true,
    }]
}

/// A mark's paint in `brush` with `Options::stroke` laid inside it, so a mark
/// keeps the size its value gives it: *Solid* fills it and strokes it in the
/// stroke's colour (unset, `ground`), *Outline* strokes it in its colour (or the
/// stroke's) over a tint of it. Width 0 fills it plain.
fn mark_paint(
    o: &super::Options,
    brush: &BrushSource,
    ground: &BrushSource,
) -> (Vec<Fill>, Vec<Stroke>) {
    let s = &o.stroke;
    if s.width <= 0.0 {
        return (fill(brush.clone()), Vec::new());
    }
    let (body, ink) = match s.style {
        super::StrokeStyle::Solid => (brush.clone(), s.colour.clone().unwrap_or(ground.clone())),
        super::StrokeStyle::Outline => (
            tinted(brush, super::OUTLINE_TINT),
            s.colour.clone().unwrap_or(brush.clone()),
        ),
    };
    let mut stroke = line_stroke(ink, s.width, super::Dash::Solid);
    stroke.align = crate::node::StrokeAlign::Inside;
    (fill(body), vec![stroke])
}

/// `brush` at `k` of its alpha; a bound colour keeps its binding.
fn tinted(brush: &BrushSource, k: f32) -> BrushSource {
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

fn pct(v: f64) -> Option<LengthPct> {
    Some(LengthPct::Percent(v))
}

fn px(v: f64) -> Option<LengthPct> {
    Some(LengthPct::Px(v))
}

/// A filled rect's paint, corners and insets.
struct Spec {
    fill: BrushSource,
    radii: RoundedRectRadii,
    insets: Insets,
}

struct LegendItem {
    series: u32,
    index: u32,
    name: String,
    fill: BrushSource,
    dash: super::Dash,
    label: Rect,
    bx: Rect,
}

struct LegendLayout {
    size: Size,
    items: Vec<LegendItem>,
    swatch: super::Swatch,
}

/// The key index of the *Below zero* legend entry, under series 0: every
/// other entry's index is 0, and a column id may be any `u32`.
const BELOW_ZERO_INDEX: u32 = 1;

/// One legend entry: a series, or a pie's slice.
struct Entry {
    /// The series' column id, or the slice's place.
    series: u32,
    /// 0, or [`BELOW_ZERO_INDEX`]: an entry for no series, whose key can
    /// meet no column id's.
    index: u32,
    name: String,
    fill: BrushSource,
    /// The series' line dash, for a *Line* swatch.
    dash: super::Dash,
}

/// One waterfall bar: its name, its kind, where it runs from and to, and the
/// change it writes (a total its running sum).
struct WalkStep {
    name: String,
    step: super::Step,
    from: f64,
    to: f64,
    /// Its category's place among the categories; `None` for the final total.
    category: Option<usize>,
}

/// What a value axis spans and how it reads: across the plot for a bar chart,
/// up it otherwise; whether it must hold zero; whether it writes shares.
struct AxisSpec {
    horizontal: bool,
    lo: f64,
    hi: f64,
    zero: bool,
    percent: bool,
    /// A scatter's X domain: the category axis read as numbers.
    x: Option<(f64, f64)>,
    /// Labels at the lines' ends (`Legend::line_ends`): each series' column,
    /// its words, the value its line ends at and its colour.
    ends: Vec<(u32, String, f64, BrushSource)>,
}

/// The body grid built: the plot and what the marks need of it, and what the
/// category labels are drawn with.
struct Axes {
    horizontal: bool,
    t: Ticks,
    plot: Size,
    plot_key: PartKey,
    /// The plot's length across the categories, and one category's band of it.
    across_len: f64,
    band: f64,
    ca_show: bool,
    every: usize,
    cat_boxes: Vec<Rect>,
    turn: f64,
    side_box: Rect,
    under_box: Rect,
    left_at_end: bool,
    bottom_at_top: bool,
    /// The category labels' distance from the plot, past any tick marks.
    ca_gap: f64,
    /// The category axis's tick mark colour, when it draws them.
    ca_ticks: Option<(BrushSource, f64)>,
    /// A scatter's X ticks and their text; `None` reads categories.
    x: Option<Ticks>,
    x_text: Vec<String>,
    /// The value axis's number format, as its ticks write.
    value_fmt: super::NumberFormat,
    /// Some mark reaches past a typed range: bars and steps end at the plot's
    /// edge, and lines and points are drawn in series frames that clip there.
    cut: bool,
}

/// One series of a scatter as drawn: a Y column, or one group's rows of the
/// first Y column, with its points as (x, y, size, row).
struct Cloud {
    /// The Y column's id, or past every column id for a group.
    id: u32,
    name: String,
    fill: BrushSource,
    /// The series' own shape, else `Points::shape`; a group takes its series'.
    shape: super::PointShape,
    points: Vec<ScatterPoint>,
}

/// A scatter's point: x, y, its bubble size, and the row it came from.
type ScatterPoint = (f64, f64, Option<f64>, usize);

/// One slice of a pie as drawn: its place, category, value and colour.
struct Slice {
    index: u32,
    name: String,
    value: f64,
    fill: BrushSource,
}

/// The name a scatter's group of rows with no group value goes by.
pub(super) const NO_GROUP: &str = "(none)";

/// The colour a named mark (a pie's slice, a scatter's group) is styled in,
/// from the description's named styles; `None` draws the palette's.
fn named_fill(chart: &Chart, name: &str) -> Option<BrushSource> {
    chart
        .nodes
        .iter()
        .find(|s| s.name == name)
        .and_then(|s| s.fill.clone())
}

/// The table row each category [`read`] keeps was read from, in order: the rows
/// with a category. A note about a category's value names its row by this.
fn read_rows(chart: &Chart) -> Vec<usize> {
    let t = &chart.table;
    let cat = chart.mapping.category.and_then(|c| t.index_of(c));
    (0..t.rows.len())
        .filter(|r| cat.is_none_or(|c| !t.rows[*r][c].trim().is_empty()))
        .collect()
}
