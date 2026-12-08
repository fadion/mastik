//! The Chart card (`charts.md`, *The Chart card*): a chart frame's description,
//! edited tab by tab under a picture of the chart. Every edit is one `SetChart`
//! of the whole description; a scrubbed field previews through
//! `EditorSession::set_preview`, which draws the parts the edit would generate.

mod axes;
mod binding;
mod glyph;
mod kit;
mod references;
mod style;
mod text;

use self::glyph::{self as chart_glyph, Glyph};
use super::chart_picture::anatomy;
// Named here so the children's `super::` paths reach the sibling panels.
use super::paint::{ChartColour, PaintSlot};
use super::{ClickAway, chart_picture, dismissed_by_click, picker, press_began_away, typography};
use crate::app::{ChartTab, MastikApp};
use crate::theme::{self, color, icon};
use crate::ui::{self, Prefix, Scrub};
use axes::*;
pub(crate) use binding::*;
use eframe::egui;
use mastik_core::chart::{
    self, Align, AxisSide, Chart, ChartKind, Curve, FlowAlign, FlowColour, LabelAngle,
    LegendPosition, NodeLabels, Palette, PieLabel, PointShape, PointStyle, Preset, Stacking,
    ValuePosition,
};
use mastik_core::kurbo;
use mastik_core::style::StyleSlot;
use mastik_core::{Brush, NodeId, Operation, Transaction};
use std::hash::{Hash, Hasher};
use style::*;

/// Which of a tab's rows to draw: a styled chart draws its look's inside the
/// style's capsule and its own after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rows {
    All,
    Look,
    Own,
}

/// Why a chart of `kind` has no tab `tab`; `None` when it has.
fn tab_lacks(kind: ChartKind, tab: ChartTab) -> Option<&'static str> {
    match (tab, kind) {
        (ChartTab::Axes, ChartKind::Pie) => Some("A pie has no axes"),
        (ChartTab::Axes, ChartKind::Sankey) => Some("A Sankey has no axes"),
        (ChartTab::References, ChartKind::Radar) => Some("A radar takes no references"),
        (ChartTab::References, k) if !k.has_axes() => {
            Some("Only a chart with axes takes references")
        }
        _ => None,
    }
}

/// The tab a chart of `kind` opens on with `kept` remembered: Data where it
/// lacks that one.
fn shown_tab(kind: ChartKind, kept: ChartTab) -> ChartTab {
    match tab_lacks(kind, kept) {
        Some(_) => ChartTab::Data,
        None => kept,
    }
}

/// The tab a click on `part` of the head picture opens, and for an axis which
/// one the Axes strip turns to.
fn part_tab(part: anatomy::Part) -> (ChartTab, Option<bool>) {
    match part {
        anatomy::Part::Marks => (ChartTab::Marks, None),
        anatomy::Part::ValueAxis => (ChartTab::Axes, Some(true)),
        anatomy::Part::CategoryAxis => (ChartTab::Axes, Some(false)),
        anatomy::Part::Legend => (ChartTab::Labels, None),
        anatomy::Part::References => (ChartTab::References, None),
    }
}

/// What a click on `part` of the head picture opens, as its tooltip says.
fn part_tip(kind: ChartKind, part: anatomy::Part) -> &'static str {
    match (part, kind) {
        (anatomy::Part::Marks, _) => "Marks · opens Marks",
        (anatomy::Part::ValueAxis, ChartKind::Scatter) => "Y axis · opens Axes",
        (anatomy::Part::ValueAxis, _) => "Value axis · opens Axes",
        (anatomy::Part::CategoryAxis, ChartKind::Scatter) => "X axis · opens Axes",
        (anatomy::Part::CategoryAxis, _) => "Category axis · opens Axes",
        (anatomy::Part::Legend, _) => "Legend · opens Labels",
        (anatomy::Part::References, _) => "Reference · opens References",
    }
}

/// Whether *Stack totals* is live on a column or bar chart stacked `stacking`,
/// or why not.
fn totals_live(stacking: chart::Stacking) -> Result<(), &'static str> {
    match stacking {
        chart::Stacking::Stacked => Ok(()),
        chart::Stacking::Percent => Err("Every stack of a 100% chart totals 100%"),
        chart::Stacking::Apart => Err("Only stacked bars have a total"),
    }
}

/// Whether *Label line ends* is live on a chart of `kind`, or why not.
fn line_ends_live(kind: ChartKind) -> Result<(), &'static str> {
    match kind {
        ChartKind::Line | ChartKind::Area => Ok(()),
        _ => Err("Only lines and areas end where a label can sit"),
    }
}

/// The head picture's readout: what the chart is and what it reads, then its
/// preset (or *Custom*) and how it is dressed.
fn readout(chart: &Chart) -> String {
    use chart::Stacking as S;
    let o = &chart.options;
    let lollipops = o.bars.shape == chart::BarShape::Lollipops;
    let stacked = |s: S| match s {
        S::Apart => "Grouped",
        S::Stacked => "Stacked",
        S::Percent => "100%",
    };
    let what = match chart.kind {
        ChartKind::Column | ChartKind::Bar => format!(
            "{} {}",
            stacked(o.bars.stacking),
            match (lollipops, chart.kind) {
                (true, _) => "lollipops",
                (false, ChartKind::Bar) => "bars",
                _ => "columns",
            }
        ),
        ChartKind::Line => match o.lines.curve {
            Curve::Straight => "Straight lines",
            Curve::Smooth => "Smooth lines",
            Curve::Step => "Stepped lines",
        }
        .to_string(),
        ChartKind::Area => match o.lines.area_stacking {
            S::Apart => "Overlapping areas",
            S::Stacked => "Stacked areas",
            S::Percent => "100% areas",
        }
        .to_string(),
        ChartKind::Pie if o.slices.donut => "Donut".to_string(),
        ChartKind::Pie => "Pie".to_string(),
        ChartKind::Waterfall if o.waterfall.horizontal => "Bar waterfall".to_string(),
        ChartKind::Waterfall => "Column waterfall".to_string(),
        ChartKind::Radar if o.radar.filled => "Filled radar".to_string(),
        ChartKind::Radar => "Radar lines".to_string(),
        ChartKind::Scatter if chart.mapping.size.is_some() => "Bubbles".to_string(),
        ChartKind::Scatter => "Scatter".to_string(),
        ChartKind::Sankey => "Sankey".to_string(),
    };
    let rows = chart.table.rows.len();
    let n = chart.mapping.series.len();
    let shown = chart.shown_series().count();
    let reads = match chart.kind {
        ChartKind::Pie => ui::count_as(
            chart::named_marks(chart).map_or(rows, |m| m.len()),
            "slice",
            "slices",
        ),
        ChartKind::Sankey => ui::count_as(rows, "flow", "flows"),
        ChartKind::Scatter => ui::count_as(rows, "point", "points"),
        // A waterfall steps through its first series only.
        ChartKind::Waterfall => format!(
            "{} of {} over {}",
            shown.min(1),
            ui::count_as(n, "series", "series"),
            ui::count_as(rows, "row", "rows")
        ),
        _ => format!(
            "{shown} of {} over {}",
            ui::count_as(n, "series", "series"),
            ui::count_as(rows, "row", "rows")
        ),
    };
    let mut dress = vec![match chart.kind {
        ChartKind::Sankey => None,
        _ => Some(match o.legend.position {
            LegendPosition::Off => "no legend",
            LegendPosition::Top => "legend on top",
            LegendPosition::Bottom => "legend below",
            LegendPosition::Left => "legend at the left",
            LegendPosition::Right => "legend at the right",
        }),
    }];
    dress.push(match (chart.kind, o.values.position) {
        (ChartKind::Scatter | ChartKind::Radar | ChartKind::Sankey, _) => None,
        (ChartKind::Pie, ValuePosition::Off) => Some("no slice labels"),
        (ChartKind::Pie, _) => Some("slice labels"),
        (_, ValuePosition::Off) => Some("no values"),
        (_, ValuePosition::Inside) => Some("values inside"),
        (_, ValuePosition::Outside) => Some("values outside"),
        (_, ValuePosition::End) => Some("values at the end"),
    });
    if chart.kind.has_axes() {
        let g = &o.value_axis.grid;
        dress.push(Some(match (g.show, g.dashed) {
            (false, _) => "no grid",
            (true, true) => "dashed grid",
            (true, false) => "solid grid",
        }));
    }
    if chart.drawn_dark() {
        dress.push(Some("drawn dark"));
    }
    let look = Preset::of(chart.kind, o).map_or("Custom", |p| p.label());
    let dress: Vec<&str> = dress.into_iter().flatten().collect();
    format!("{what} · {reads}\n{look}: {}", dress.join(", "))
}

/// A Style cell's height: the picture and its name under it.
/// Past two control heights, so it reads (and audits) as a tile, not a control.
const STYLE_CELL_H: f32 = 61.0;
/// The picture inside a Style cell at its largest; a narrower cell draws it smaller.
const STYLE_PICTURE: egui::Vec2 = super::chart_picture::SIZE;
/// The least room between a Style cell's edge and its picture, so the lit
/// cell's ring never touches the picture's frame.
const STYLE_INSET: f32 = 5.0;
/// The room above a Style cell's picture: the same as each side's.
const STYLE_TOP: f32 = STYLE_INSET;
/// The gap between Style cells, under `ui::CARD_COL_GAP`: the cells' own
/// insets already space the pictures apart, and the width goes to the pictures.
const STYLE_GAP: f32 = 2.0;
/// How far above a Style cell's bottom edge its name's centre sits.
const STYLE_NAME_LIFT: f32 = 8.0;
/// A hidden series' swatch, dimmed as its name is.
const HIDDEN_SWATCH_FADE: f32 = 0.4;
/// A text role's swatch while it inherits the chart's ink.
const INHERITED_SWATCH_FADE: f32 = 0.55;
/// The number the *Format* dropdown writes as its sample.
const FORMAT_SAMPLE: f64 = 12_345.6;
/// The *Format* dropdown's least popup width: two text fields to a row.
const FORMAT_POPUP_W: f32 = 220.0;
/// The series style menu's width, past its longest row.
const SERIES_MENU_W: f32 = 140.0;
/// A number field sharing a line with the choice it sizes (a gridline's or the
/// stroke's *Width*): room for its label and three digits, the choice taking
/// the rest of the line.
const CHART_SIDE_FIELD_W: f32 = 92.0;
/// The head picture's tile height: the corner row over a chart tall enough
/// to show its axes, legend and marks at once at a card's width.
const CHART_TILE_H: f32 = 142.0;

/// The category and the series of chart `id`'s mark at world point `world`,
/// as a highlight names them: a bar's or lollipop's both (a one-series chart's
/// category only), a line's or legend entry's series (a radar's too), a slice's
/// category, a waterfall step's name. A scatter names its series or group.
pub(crate) fn mark_names(
    app: &MastikApp,
    id: NodeId,
    world: kurbo::Point,
) -> (Option<String>, Option<String>) {
    use chart::PartRole as R;
    let doc = &app.session.doc;
    let Some(chart) = doc.get(id).and_then(|n| n.chart()) else {
        return (None, None);
    };
    let Some(key) =
        mastik_core::chart_part_at(&app.session.resolved, doc, app.session.page, id, world)
    else {
        return (None, None);
    };
    let t = &chart.table;
    let series_name = |col: u32| t.column(chart::ColumnId(col)).map(|c| c.name.clone());
    // The categories as drawn, in the order the chart draws them.
    let cat_col = chart.mapping.category.and_then(|c| t.index_of(c));
    let read: Vec<String> = t
        .rows
        .iter()
        .filter_map(|r| cat_col.map(|c| r[c].trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect();
    let drawn = |i: u32| -> Option<String> {
        let i = i as usize;
        let at = chart::category_order(chart).map_or(i, |o| o.get(i).copied().unwrap_or(i));
        read.get(at).cloned()
    };
    let many = chart.mapping.series.len() > 1;
    match (chart.kind, key.role) {
        (ChartKind::Pie, R::Slice | R::ValueLabel) => (read.get(key.index as usize).cloned(), None),
        (ChartKind::Scatter, R::Point | R::LegendSwatch | R::LegendLabel | R::LegendItem) => {
            let name = series_name(key.series).or_else(|| {
                chart::named_marks(chart).and_then(|m| {
                    m.into_iter()
                        .nth(key.series.checked_sub(chart::MAX_COLUMNS as u32)? as usize)
                        .map(|(n, _)| n)
                })
            });
            (None, name)
        }
        // A waterfall is one series: a step names its category, counted over its steps.
        (ChartKind::Waterfall, R::Bar | R::ValueLabel | R::CategoryLabel) => (
            chart::waterfall_steps(chart)
                .into_iter()
                .nth(key.index as usize),
            None,
        ),
        (
            ChartKind::Column | ChartKind::Bar,
            R::Bar | R::ValueLabel | R::Total | R::Head | R::Stem,
        ) => (
            drawn(key.index),
            if many && key.role != R::Total {
                series_name(key.series)
            } else {
                None
            },
        ),
        (_, R::CategoryLabel) => (drawn(key.index), None),
        (
            ChartKind::Line | ChartKind::Area | ChartKind::Radar,
            R::Line
            | R::Area
            | R::Point
            | R::EndLabel
            | R::LegendSwatch
            | R::LegendLabel
            | R::LegendItem,
        ) => (None, series_name(key.series)),
        (_, R::LegendSwatch | R::LegendLabel | R::LegendItem) if many => {
            (None, series_name(key.series))
        }
        _ => (None, None),
    }
}

impl MastikApp {
    /// Chart `id`'s highlight set to `target`, as *Highlight ‹name›* or *Clear
    /// highlight*.
    pub(crate) fn highlight_chart(&mut self, id: NodeId, target: chart::Highlighted) {
        let Some(chart) = self.session.doc.get(id).and_then(|n| n.chart()) else {
            return;
        };
        let mut next = chart.clone();
        let label = if target == chart::Highlighted::None {
            "Clear highlight"
        } else {
            "Highlight"
        };
        next.highlight.target = target;
        self.chart_commit(id, label, next);
    }
}

/// The inside of every colour row on the Chart card, drawn into a
/// `ui::field_row_pressable`: the swatch chip on `ground`, then `name` in `ink`,
/// cut to fit, and whatever `right` adds right-aligned. A muted `detail` text
/// is the usual right side ([`detail_text`]).
fn colour_row_face(
    ui: &mut egui::Ui,
    ground: egui::Color32,
    swatch: ui::Swatch,
    name: &str,
    ink: egui::Color32,
    right: impl FnOnce(&mut egui::Ui),
) {
    ui.spacing_mut().item_spacing.x = ui::COLOUR_CHIP_GAP;
    let (chip, _) =
        ui.allocate_exact_size(egui::Vec2::splat(ui::COLOUR_CHIP), egui::Sense::hover());
    ui::paint_swatch(ui.painter(), chip, ground, swatch);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        right(ui);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(egui::RichText::new(name).size(ui::CONTROL_PT).color(ink))
                    .truncate(),
            );
        });
    });
}

/// The restore button beside a colour row: a [`ui::reset_button`] at the
/// control height, live only while the colour is `set`.
fn restore_button(ui: &mut egui::Ui, set: bool, tips: (&str, &str)) -> bool {
    ui::reset_button(ui, ui::CONTROL_H, set, tips)
}

/// The most points a series row's sparkline draws; a longer series is sampled
/// evenly, its last value kept.
const SPARK_POINTS: usize = 48;
/// A palette colour's chip on the palette dropdown's face: under the
/// swatch chip, so four sit beside the name without crowding it.
const PALETTE_CHIP: f32 = 9.0;
/// A theme cell's swatch: under [`ui::COLOUR_CHIP`], which would leave a
/// toolbar-height cell's lit ground no margin round it.
const THEME_SWATCH: f32 = 12.0;
/// A sparkline's size in a colour row.
const SPARK: egui::Vec2 = egui::vec2(40.0, 14.0);

/// `values` as a sparkline in `ink`, laid out in a colour row's right side:
/// the lowest at its foot and the highest at its top, a flat series level.
fn sparkline(ui: &mut egui::Ui, values: &[f64], ink: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(SPARK, egui::Sense::hover());
    if values.len() < 2 {
        return;
    }
    let (lo, hi) = values
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let span = (hi - lo).max(f64::EPSILON);
    let last = (values.len() - 1) as f32;
    let at = |i: usize, v: f64| {
        let y = if hi > lo {
            ((v - lo) / span) as f32
        } else {
            0.5
        };
        egui::pos2(
            rect.left() + 1.0 + (rect.width() - 2.0) * i as f32 / last,
            rect.bottom() - 1.0 - (rect.height() - 2.0) * y,
        )
    };
    let points: Vec<egui::Pos2> = values.iter().enumerate().map(|(i, v)| at(i, *v)).collect();
    ui.painter()
        .add(egui::Shape::line(points, egui::Stroke::new(1.4, ink)));
}

/// What series column `col` reads, in the order the chart draws its
/// categories, sampled to [`SPARK_POINTS`]; empty cells left out.
fn series_values(chart: &Chart, col: chart::ColumnId) -> Vec<f64> {
    let t = &chart.table;
    let (Some(c), Some(cat)) = (
        t.index_of(col),
        chart.mapping.category.and_then(|c| t.index_of(c)),
    ) else {
        return Vec::new();
    };
    let rows: Vec<&Vec<String>> = t
        .rows
        .iter()
        .filter(|r| !r[cat].trim().is_empty())
        .collect();
    let order = chart::category_order(chart).unwrap_or_else(|| (0..rows.len()).collect());
    let all: Vec<f64> = order
        .iter()
        .filter_map(|i| rows.get(*i).and_then(|r| chart::parse_number(&r[c])))
        .collect();
    if all.len() <= SPARK_POINTS {
        return all;
    }
    let step = (all.len() - 1) as f64 / (SPARK_POINTS - 1) as f64;
    (0..SPARK_POINTS)
        .map(|i| all[((i as f64 * step).round() as usize).min(all.len() - 1)])
        .collect()
}

/// A colour row's muted right-hand text.
fn detail_text(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(
        egui::RichText::new(text)
            .size(ui::CONTROL_PT)
            .color(theme::text::muted()),
    )
}

/// The categories the *Totals at* dropdown lists: each once, then each total
/// the data no longer names, so it can be turned off.
fn totals_listed(chart: &Chart) -> Vec<String> {
    let t = &chart.table;
    let mut cats: Vec<String> = Vec::new();
    if let Some(c) = chart.mapping.category.and_then(|c| t.index_of(c)) {
        for row in &t.rows {
            let n = row[c].trim();
            if !n.is_empty() && !cats.iter().any(|x| x == n) {
                cats.push(n.to_string());
            }
        }
    }
    for n in &chart.options.waterfall.totals {
        if !cats.contains(n) {
            cats.push(n.clone());
        }
    }
    cats
}

/// `now` with one name picked in the Highlight dropdown: a category (`Ok`) or
/// a series (`Err`) turned on or off, a pick of the other kind starting over;
/// `None` clears it.
fn toggled(now: &chart::Highlighted, pick: Option<Result<String, String>>) -> chart::Highlighted {
    use chart::Highlighted as H;
    let flip = |list: &[String], name: String| {
        let mut l = list.to_vec();
        match l.iter().position(|n| *n == name) {
            Some(i) => {
                l.remove(i);
            }
            None => l.push(name),
        }
        l
    };
    let next = match (now, pick) {
        (_, None) => H::None,
        (H::Categories(l), Some(Ok(n))) => H::Categories(flip(l, n)),
        (_, Some(Ok(n))) => H::Categories(vec![n]),
        (H::Series(l), Some(Err(n))) => H::Series(flip(l, n)),
        (_, Some(Err(n))) => H::Series(vec![n]),
    };
    match next {
        H::Categories(l) | H::Series(l) if l.is_empty() => H::None,
        other => other,
    }
}

/// Each label role in `TextRole::ALL`'s order: its row's name, and its undo
/// steps for its colour and its weight.
pub(super) const ROLE_STEPS: [(&str, &str, &str); 4] = [
    ("Tick labels", "Tick labels colour", "Tick labels weight"),
    ("Values", "Values colour", "Values weight"),
    ("Legend", "Legend colour", "Legend weight"),
    ("Axis titles", "Axis titles colour", "Axis titles weight"),
];

/// The shapes a lollipop's head or a scatter's point takes.
const POINT_SHAPES: &[(PointShape, Glyph, &str)] = &[
    (PointShape::Circle, Glyph::HeadCircle, "Circle"),
    (PointShape::Square, Glyph::HeadSquare, "Square"),
    (PointShape::Diamond, Glyph::HeadDiamond, "Diamond"),
    (PointShape::Triangle, Glyph::HeadTriangle, "Triangle"),
];

/// A line's points: none, hollow or filled.
const POINT_STYLES: &[(PointStyle, Glyph, &str)] = &[
    (PointStyle::None, Glyph::PointsNone, "No points"),
    (PointStyle::Hollow, Glyph::PointsHollow, "Hollow points"),
    (PointStyle::Filled, Glyph::PointsFilled, "Filled points"),
];

/// The orders a column, bar or pie chart draws its categories in.
const ORDERS: &[(chart::Order, Glyph, &str)] = &[
    (chart::Order::Table, Glyph::OrderTable, "Table order"),
    (
        chart::Order::Descending,
        Glyph::OrderDescending,
        "Largest first",
    ),
    (
        chart::Order::Ascending,
        Glyph::OrderAscending,
        "Smallest first",
    ),
];
/// What the card measured of its chart, kept while the description stays the same:
/// the Style cells' pictures and the generator's left-out values.
pub(crate) struct ChartCardCache {
    id: NodeId,
    key: u64,
    /// The Style pictures, drawn on first show at [`Self::thumb_px`].
    thumbs: Vec<(Preset, egui::TextureHandle)>,
    thumb_px: [usize; 2],
    picture: super::chart_picture::Picture,
    /// The chart's first colours, its bindings resolved.
    colours: [mastik_core::peniko::Color; super::chart_picture::COLOURS],
    left_out: Vec<String>,
    refusal: Option<String>,
    /// Whether the chart draws a progress ring's track, which the Marks tab
    /// then offers a colour for.
    track: bool,
    /// The description as drawn, its bindings resolved: what the head
    /// picture draws.
    drawn: Chart,
    /// The head picture's clickable parts, in its own points, and the key
    /// they were measured under.
    regions: Option<(u64, Vec<(anatomy::Part, egui::Rect)>)>,
}

/// Where `now` stands in `options`; past the end, lighting none, when it is
/// not there.
fn lit<T: PartialEq>(options: &[(T, &str)], now: T) -> usize {
    options
        .iter()
        .position(|(v, _)| *v == now)
        .unwrap_or(usize::MAX)
}

/// One variant of a kind: its segment's name, and the option it writes,
/// which also tells whether a chart is at it.
type Variant = (&'static str, fn(&mut chart::Options));

/// A kind's variants as the Type section's segments name them, one table so a
/// name never drifts from what it writes; empty for a kind with none to pick.
fn variant_table(kind: ChartKind) -> &'static [Variant] {
    match kind {
        ChartKind::Column | ChartKind::Bar => &[
            ("Grouped", |o| o.bars.stacking = Stacking::Apart),
            ("Stacked", |o| o.bars.stacking = Stacking::Stacked),
            ("100%", |o| o.bars.stacking = Stacking::Percent),
        ],
        ChartKind::Line => &[
            ("Straight", |o| o.lines.curve = Curve::Straight),
            ("Smooth", |o| o.lines.curve = Curve::Smooth),
            ("Step", |o| o.lines.curve = Curve::Step),
        ],
        ChartKind::Area => &[
            ("Overlapping", |o| o.lines.area_stacking = Stacking::Apart),
            ("Stacked", |o| o.lines.area_stacking = Stacking::Stacked),
            ("100%", |o| o.lines.area_stacking = Stacking::Percent),
        ],
        ChartKind::Pie => &[
            ("Pie", |o| o.slices.donut = false),
            ("Donut", |o| o.slices.donut = true),
        ],
        // The variant is the orientation, as Column and Bar are one model.
        ChartKind::Waterfall => &[
            ("Column", |o| o.waterfall.horizontal = false),
            ("Bar", |o| o.waterfall.horizontal = true),
        ],
        ChartKind::Radar => &[
            ("Lines", |o| o.radar.filled = false),
            ("Filled", |o| o.radar.filled = true),
        ],
        ChartKind::Scatter | ChartKind::Sankey => &[],
    }
}

/// The pictures of a kind's variants, in [`variant_table`]'s order.
fn variant_glyphs(kind: ChartKind) -> &'static [Glyph] {
    match kind {
        ChartKind::Column => &[Glyph::Grouped, Glyph::Stacked, Glyph::Percent],
        ChartKind::Bar => &[
            Glyph::GroupedAcross,
            Glyph::StackedAcross,
            Glyph::PercentAcross,
        ],
        ChartKind::Line => &[Glyph::Straight, Glyph::Smooth, Glyph::Step],
        ChartKind::Area => &[Glyph::AreaOverlap, Glyph::AreaStacked, Glyph::AreaPercent],
        ChartKind::Pie => &[Glyph::Pie, Glyph::Donut],
        ChartKind::Waterfall => &[Glyph::WaterfallUp, Glyph::WaterfallAcross],
        ChartKind::Radar => &[Glyph::RadarLines, Glyph::RadarFilled],
        ChartKind::Scatter | ChartKind::Sankey => &[],
    }
}

/// The kind's variant names with the one `chart` is at — none lit
/// (`usize::MAX`) when no variant leaves its options as they are; `None` for
/// a kind with none to pick.
fn variants(chart: &Chart) -> Option<(Vec<&'static str>, usize)> {
    let table = variant_table(chart.kind);
    if table.is_empty() {
        return None;
    }
    let at = table
        .iter()
        .position(|(_, set)| {
            let mut o = chart.options.clone();
            set(&mut o);
            o == chart.options
        })
        .unwrap_or(usize::MAX);
    Some((table.iter().map(|(name, _)| *name).collect(), at))
}

/// `chart` at variant `i` of its kind ([`variants`]).
fn with_variant(chart: &Chart, i: usize) -> Chart {
    let mut next = chart.clone();
    if let Some((_, set)) = variant_table(chart.kind).get(i) {
        set(&mut next.options);
    }
    next
}

/// What a chart coloured by name calls its named marks: the Series section's
/// title and the undo step a mark's colour makes. `None` for a chart coloured
/// by series.
pub(crate) fn named_mark_noun(chart: &Chart) -> Option<(&'static str, &'static str)> {
    match chart.kind {
        ChartKind::Sankey => Some(("Nodes", "Node colour")),
        ChartKind::Pie => Some(("Slices", "Slice colour")),
        ChartKind::Scatter if chart.mapping.group.is_some() => Some(("Groups", "Group colour")),
        ChartKind::Column | ChartKind::Bar if chart::by_category(chart) => {
            Some(("Categories", "Category colour"))
        }
        _ => None,
    }
}

/// What the cache is keyed by: everything the generator reads but the parts,
/// and the display scale and theme the Style pictures are rasterised in.
fn description_key(id: NodeId, chart: &Chart, size: kurbo::Size, ppp: f32) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    id.hash(&mut h);
    ppp.to_bits().hash(&mut h);
    format!("{:?}", theme::color::theme()).hash(&mut h);
    format!("{:?}", chart.kind).hash(&mut h);
    format!("{:?}", chart.mapping).hash(&mut h);
    format!("{:?}", chart.series).hash(&mut h);
    format!("{:?}", chart.nodes).hash(&mut h);
    format!("{:?}", chart.options).hash(&mut h);
    format!("{:?}", chart.grounded).hash(&mut h);
    format!("{:?}", chart.highlight).hash(&mut h);
    format!("{:?}", chart.references).hash(&mut h);
    chart.table.rows.hash(&mut h);
    for c in &chart.table.columns {
        c.name.hash(&mut h);
    }
    size.width.to_bits().hash(&mut h);
    size.height.to_bits().hash(&mut h);
    h.finish()
}

impl MastikApp {
    /// The Chart card, for one chart frame.
    pub(super) fn inspector_chart(&mut self, ui: &mut egui::Ui, id: NodeId) {
        self.inspector_charts(ui, &[id]);
    }

    /// The charts of a multi-selection, when every selected layer is a chart and
    /// all are one kind; `None` otherwise.
    pub(super) fn selected_charts(&self) -> Option<Vec<NodeId>> {
        let ids = self.session.selection.ids();
        let doc = &self.session.doc;
        let kind = doc.get(*ids.first()?)?.chart()?.kind;
        ids.iter()
            .all(|id| {
                doc.get(*id)
                    .and_then(|n| n.chart())
                    .is_some_and(|c| c.kind == kind)
            })
            .then(|| ids.to_vec())
    }

    /// The Chart card over `ids`, the first the one it shows: every edit writes
    /// each ([`Self::chart_tx`]). The head (type, picture, presets, tabs) leads,
    /// then the open tab's rows. Several charts drop Data's table and Series,
    /// which belong to one chart.
    pub(super) fn inspector_charts(&mut self, ui: &mut egui::Ui, ids: &[NodeId]) {
        let Some(&id) = ids.first() else {
            return;
        };
        let Some(chart) = self.session.chart_drawn(id).cloned() else {
            return;
        };
        self.chart_others = ids[1..].to_vec();
        self.refresh_chart_cache(ui.ctx(), id, &chart);
        let several = ids.len() > 1;
        let tab = shown_tab(chart.kind, self.chart_tab);
        // A chart style's slot: a look tab's rows go into its capsule, and what
        // the style never holds (the data, the series' own colours, the
        // references and the chart's own rows of a look tab) stays live after it.
        let styled = super::styles::shown(&self.session.doc, ids, StyleSlot::Chart).any();
        self.style_card_parts(
            ui,
            "Chart",
            StyleSlot::Chart,
            ids,
            None,
            false,
            |app, ui| {
                ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                app.chart_type_rows(ui, id, &chart);
                app.chart_head(ui, id, &chart, tab);
                app.chart_tab_strip(ui, &chart, tab);
                // Which axis Axes edits is the card's, not the look's, so the
                // strip stays live over a styled chart's capsule.
                if tab == ChartTab::Axes {
                    app.chart_axes_strip(ui, &chart);
                }
            },
            |app, ui| {
                let rows = if styled { Rows::Look } else { Rows::All };
                app.chart_tab_rows(ui, id, &chart, tab, several, rows);
            },
            |app, ui| {
                if styled {
                    app.chart_tab_rows(ui, id, &chart, tab, several, Rows::Own);
                }
                app.flatten_button(ui, ids);
            },
        );
        self.chart_others.clear();
    }

    /// The tab strip under the presets: one cell a tab, sized to its word, a
    /// tab the kind lacks greyed with why. A pick closes every popover a row
    /// of the old tab opened.
    fn chart_tab_strip(&mut self, ui: &mut egui::Ui, chart: &Chart, tab: ChartTab) {
        let w = ui.available_width();
        let mut words: Vec<&str> = ChartTab::ALL.iter().map(|t| t.label()).collect();
        if ui::segment_words_w(ui, &words) > w {
            words[4] = "Refs";
        }
        let at = ChartTab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
        let kind = chart.kind;
        let pick = ui::segmented_words(
            ui,
            w,
            ui::SEGMENT_CELL_H,
            &words,
            at,
            |i| tab_lacks(kind, ChartTab::ALL[i]).is_none(),
            |i| tab_lacks(kind, ChartTab::ALL[i]).unwrap_or(""),
        );
        if let Some(i) = pick
            && ChartTab::ALL[i] != tab
        {
            self.open_chart_tab(ChartTab::ALL[i]);
        }
    }

    /// Open tab `tab`, closing the popovers anchored to the rows the old one drew:
    /// the reference popover and a colour picker serving the chart.
    pub(crate) fn open_chart_tab(&mut self, tab: ChartTab) {
        self.chart_tab = tab;
        self.open_reference = None;
        if self
            .picker
            .as_ref()
            .is_some_and(|p| matches!(p.slot, PaintSlot::Chart(_)))
        {
            self.picker = None;
        }
    }

    /// Tab `tab`'s rows of chart `id`: all of them, only the look's (a styled
    /// chart's capsule) or only the chart's own (live after it).
    fn chart_tab_rows(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        tab: ChartTab,
        several: bool,
        rows: Rows,
    ) {
        let look = rows != Rows::Own;
        let own = rows != Rows::Look;
        match tab {
            ChartTab::Data if own => self.chart_data_tab(ui, id, chart, several),
            ChartTab::Marks if look => self.chart_marks_tab(ui, id, chart, own),
            ChartTab::Axes if look => {
                self.chart_axis_rows(ui, id, chart, self.chart_value_axis, own);
            }
            ChartTab::Labels if look => self.chart_labels_tab(ui, id, chart),
            ChartTab::References if own => self.chart_references_tab(ui, id, chart, several),
            // A styled chart's own rows of a look tab, which the style never holds.
            // A heading over labelled blocks: it never lights (`labelled_lit`).
            ChartTab::Marks => ui::labelled_lit(ui, "This chart", false, |ui| {
                self.chart_background_row(ui, id, chart);
                match chart.kind {
                    ChartKind::Column | ChartKind::Bar => {
                        let w = ui.available_width();
                        self.chart_bar_shape_row(ui, id, chart, w);
                        self.chart_bar_order_rows(ui, id, chart);
                    }
                    ChartKind::Pie => self.chart_slice_own_rows(ui, id, chart),
                    _ => {}
                }
            }),
            ChartTab::Axes => ui::labelled_lit(ui, "This chart", false, |ui| {
                let value = self.chart_value_axis;
                if value || chart.kind == ChartKind::Scatter {
                    self.chart_axis_range(ui, id, chart, value);
                }
                let label = if value { "Value axis" } else { "Category axis" };
                self.chart_axis_title(ui, id, chart, value, label);
            }),
            ChartTab::Data | ChartTab::Labels | ChartTab::References => {}
        }
    }

    /// The *Value* / *Category* strip heading Axes: which axis its rows edit,
    /// kept app-wide; a scatter's reads *Y* / *X*.
    fn chart_axes_strip(&mut self, ui: &mut egui::Ui, chart: &Chart) {
        let (first, second) = axis_titles(chart.kind);
        let words: [&str; 2] = match chart.kind {
            ChartKind::Scatter => ["Y", "X"],
            _ => ["Value", "Category"],
        };
        let at = usize::from(!self.chart_value_axis);
        let glyphs = [Glyph::ValueAxis, Glyph::CategoryAxis];
        let pick = ui::segmented_tipped(
            ui,
            ui.available_width(),
            ui::SEGMENT_CELL_H,
            2,
            at,
            |_| true,
            |i| if i == 0 { first } else { second },
            |p, i, r, on| {
                chart_glyph::paint_with_word(p, r, glyphs[i], words[i], ui::segment_ink(on))
            },
        );
        if let Some(i) = pick {
            self.chart_value_axis = i == 0;
            self.open_reference = None;
        }
    }

    /// *Data*: the table, the mapping, then *Series* (or a waterfall's *Steps*)
    /// and *Highlight*; several charts, only the note, as their tables differ.
    fn chart_data_tab(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, several: bool) {
        if several {
            ui::selection_note(ui, "Edit data one chart at a time");
            return;
        }
        self.chart_data_rows(ui, id, chart);
        if chart.kind == ChartKind::Waterfall {
            // A waterfall's colours belong to the step, not the series.
            self.chart_block(ui, "Steps", |app, ui| app.chart_step_rows(ui, id, chart));
        } else {
            // A chart coloured by name lists its named marks here.
            let noun = named_mark_noun(chart).map_or("Series", |(plural, _)| plural);
            self.chart_block(ui, noun, |app, ui| app.chart_series_rows(ui, id, chart));
        }
        if chart.kind != ChartKind::Sankey {
            self.chart_block(ui, "Highlight", |app, ui| {
                app.chart_highlight_rows(ui, id, chart);
            });
        }
    }

    /// An eyebrow `label` over the rows `add` draws, [`ui::labelled`] so it sits
    /// the label gap above them and lights while the pointer is over them.
    fn chart_block(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        add: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        ui::labelled(ui, label, |ui| add(self, ui));
    }

    /// *Marks*: what the chart draws, its stroke, then *Ground*: the
    /// background, the plot and the frame's spacing. `own` keeps the rows a
    /// chart style never holds; a styled chart draws them after the capsule.
    fn chart_marks_tab(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, own: bool) {
        self.chart_mark_rows(ui, id, chart, own);
        self.chart_block(ui, "Ground", |app, ui| {
            if own {
                app.chart_background_row(ui, id, chart);
            }
            app.chart_plot_rows(ui, id, chart);
        });
    }

    /// *Labels*: everything the chart writes — its values, its legend, its text.
    fn chart_labels_tab(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        match chart.kind {
            ChartKind::Sankey => self.chart_block(ui, "Nodes", |app, ui| {
                app.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Node labels",
                    &[
                        (NodeLabels::Name, "Name"),
                        (NodeLabels::NameAndValue, "Both"),
                        (NodeLabels::Off, "Off"),
                    ],
                    chart.options.flows.labels,
                    |c, v| c.options.flows.labels = v,
                );
            }),
            kind => {
                self.chart_block(ui, "Values", |app, ui| {
                    // A scatter or radar draws no value labels: the rows stay,
                    // dimmed, under the reason.
                    let none = match kind {
                        ChartKind::Scatter => Some("A scatter draws no value labels"),
                        ChartKind::Radar => Some("A radar draws no value labels"),
                        _ => None,
                    };
                    if let Some(why) = none {
                        ui::selection_note(ui, why);
                    }
                    ui::disable_unless(ui, none.is_none(), |ui| {
                        app.chart_value_rows(ui, id, chart);
                    });
                });
                self.chart_block(ui, "Legend", |app, ui| {
                    app.chart_legend_rows(ui, id, chart);
                });
            }
        }
        self.chart_block(ui, "Text", |app, ui| app.chart_text_rows(ui, id, chart));
    }

    /// Whether `test` holds for any chart the card writes: `chart`, as shown, or
    /// one of [`MastikApp::chart_others`]. A pick one of them would refuse is
    /// refused for all, so a control is disabled when any of them refuses it.
    fn any_card_chart(&self, chart: &Chart, test: impl Fn(&Chart) -> bool) -> bool {
        test(chart)
            || self.chart_others.iter().any(|o| {
                self.session
                    .doc
                    .get(*o)
                    .and_then(|n| n.chart())
                    .is_some_and(&test)
            })
    }

    /// Whether a column or bar chart the card writes draws lollipops, which
    /// keeps the stacking cells off.
    fn card_lollipops(&self, chart: &Chart) -> bool {
        matches!(chart.kind, ChartKind::Column | ChartKind::Bar)
            && self.any_card_chart(chart, |c| {
                matches!(c.kind, ChartKind::Column | ChartKind::Bar)
                    && c.options.bars.shape == chart::BarShape::Lollipops
            })
    }

    /// Whether a column or bar chart the card writes stacks, which keeps the
    /// *Lollipops* cell off.
    fn card_stacks(&self, chart: &Chart) -> bool {
        self.any_card_chart(chart, |c| {
            matches!(c.kind, ChartKind::Column | ChartKind::Bar)
                && c.options.bars.stacking != chart::Stacking::Apart
        })
    }

    /// Whether the card's charts take their look from a chart style it is not
    /// editing: the look's rows outside the capsule (the palette) are shown
    /// disabled then.
    fn chart_look_locked(&self, id: NodeId) -> bool {
        let ids: Vec<NodeId> = std::iter::once(id)
            .chain(self.chart_others.iter().copied())
            .collect();
        match super::styles::shown(&self.session.doc, &ids, StyleSlot::Chart) {
            super::styles::StyleShown::Plain => false,
            super::styles::StyleShown::One(s) => self.session.style_edit != Some(s),
            _ => true,
        }
    }

    /// *Bars* or *Lollipops*, drawn, `width` wide; lollipops disabled on a
    /// stacked chart.
    fn chart_bar_shape_row(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, width: f32) {
        // One reason on both controls: lollipops don't stack.
        let stacked = self.card_stacks(chart);
        self.chart_drawn_of(
            ui,
            id,
            chart,
            width,
            "Bar shape",
            &[
                (chart::BarShape::Bars, Glyph::Bars, "Bars"),
                (chart::BarShape::Lollipops, Glyph::Lollipops, "Lollipops"),
            ],
            chart.options.bars.shape,
            |i| (i == 1 && stacked).then_some("Lollipops do not stack"),
            |c, v| c.options.bars.shape = v,
        );
    }

    /// *Bar order*, drawn, and what a sorted chart sorts by.
    fn chart_bar_order_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        ui::labelled(ui, "Bar order", |ui| {
            let w = ui.available_width();
            self.chart_drawn_of(
                ui,
                id,
                chart,
                w,
                "Bar order",
                ORDERS,
                chart.options.bars.order,
                |_| None,
                |c, v| c.options.bars.order = v,
            );
            self.chart_order_note(ui, chart);
        });
    }

    /// What a sorted column or bar chart sorts by, under its order.
    fn chart_order_note(&mut self, ui: &mut egui::Ui, chart: &Chart) {
        if chart.options.bars.order == chart::Order::Table {
            return;
        }
        let by = if chart.options.bars.stacking == chart::Stacking::Apart {
            let first = chart.shown_series().next();
            let name = first
                .and_then(|c| chart.table.column(c))
                .map_or("the first series", |c| c.name.as_str());
            format!("By {name}, the first series shown")
        } else {
            "By each stack's total".to_string()
        };
        ui::selection_note(ui, &by);
    }

    /// *Slice order*, drawn, and *Group small slices* with its threshold.
    fn chart_slice_own_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        ui::labelled(ui, "Slice order", |ui| {
            let w = ui.available_width();
            self.chart_drawn_of(
                ui,
                id,
                chart,
                w,
                "Slice order",
                ORDERS,
                chart.options.slices.order,
                |_| None,
                |c, v| c.options.slices.order = v,
            );
        });
        let group = chart.options.slices.group_below.is_some();
        self.chart_switch(ui, id, chart, "Group small slices", group, |c, on| {
            c.options.slices.group_below = on.then_some(3.0);
        });
        if group {
            self.chart_number(
                ui,
                id,
                chart,
                ui.available_width(),
                "Below",
                "Group small slices",
                Scrub::fine(0.1, 1).range(0.0..=100.0),
                1,
                |c| c.options.slices.group_below.unwrap_or(3.0),
                |c, v| c.options.slices.group_below = Some(v),
            );
        }
    }

    /// The Chart card over charts of different kinds, which it cannot edit
    /// together: why, and *Flatten chart*, which applies to any.
    pub(super) fn inspector_charts_mixed(&mut self, ui: &mut egui::Ui, ids: &[NodeId]) {
        self.panel(ui, "Chart", None, |app, ui| {
            ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
            ui::selection_note(ui, "Select charts of one kind to edit them together");
            app.flatten_button(ui, ids);
        });
    }

    /// *Flatten chart* over `ids`, the card's last row.
    fn flatten_button(&mut self, ui: &mut egui::Ui, ids: &[NodeId]) {
        let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
        let tip = crate::input::keys("Keep the shapes and drop the chart's options (Ctrl+E)");
        if ui::action_button(
            ui,
            icon::STACK_SIMPLE,
            "Flatten chart",
            ui::FieldButton::Off,
            size,
        )
        .on_hover_text(tip)
        .clicked()
        {
            self.flatten_charts(ids);
        }
    }

    /// The extent chart `id` draws its value axis (`value`) or numeric X axis
    /// at now, as the generator ticked it at its drawn size; [`auto_extent`]'s
    /// estimate where it draws none.
    fn drawn_extent(&self, id: NodeId, chart: &Chart, value: bool) -> (f64, f64) {
        let size = match self.session.resolved.used_kind(&self.session.doc, id) {
            Some(mastik_core::NodeKind::Artboard { size, .. }) => Some(*size),
            _ => None,
        };
        let family = mastik_core::typography::TextStyle::default().font_family;
        size.and_then(|s| chart::generate(chart, s, &family).ok())
            .and_then(|g| g.extents[usize::from(!value)])
            .unwrap_or_else(|| auto_extent(chart, value))
    }

    /// Rebuild [`ChartCardCache`] when the description or the drawn size moved.
    fn refresh_chart_cache(&mut self, ctx: &egui::Context, id: NodeId, chart: &Chart) {
        let size = match self.session.resolved.used_kind(&self.session.doc, id) {
            Some(mastik_core::NodeKind::Artboard { size, .. }) => *size,
            _ => return,
        };
        // Drawn in the colours its bindings read now, so a mode switch redraws it.
        let mut drawn = chart.clone();
        for b in drawn.brushes_mut().filter(|b| b.is_bound()) {
            *b = self.session.doc.resolve_brush(id, b).into_owned().into();
        }
        let chart = &drawn;
        let key = description_key(id, chart, size, ctx.pixels_per_point());
        if self
            .chart_card
            .as_ref()
            .is_some_and(|c| c.id == id && c.key == key)
        {
            return;
        }
        let family = mastik_core::typography::TextStyle::default().font_family;
        let (left_out, refusal, track) = match chart::generate(chart, size, &family) {
            Ok(g) => {
                let track =
                    chart.kind == ChartKind::Pie && g.parts.iter().any(|p| p.name == "Track");
                (g.left_out, None, track)
            }
            Err(chart::Refusal::TooManyMarks { count, what }) => (
                Vec::new(),
                Some(format!(
                    "Too many marks: {} {what}, at most {}",
                    chart::grouped(count),
                    chart::grouped(chart::MAX_MARKS)
                )),
                false,
            ),
            Err(chart::Refusal::LoopsBack(path)) => {
                (Vec::new(), Some(format!("Flows loop back: {path}")), false)
            }
        };
        self.chart_card = Some(ChartCardCache {
            id,
            key,
            thumbs: Vec::new(),
            thumb_px: [0, 0],
            picture: super::chart_picture::Picture::of(chart),
            colours: super::chart_picture::colours(chart),
            left_out,
            refusal,
            track,
            drawn: chart.clone(),
            regions: None,
        });
    }

    /// The kind dropdown and, beside it, the kind's variants as drawn square
    /// cells, each named in its tooltip.
    fn chart_type_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let full = ui.available_width();
        let cells = variants(chart).map_or(0, |(names, _)| names.len());
        let cells_w = match cells {
            0 => 0.0,
            n => ui::segmented_square_w(n) + ui::CARD_COL_GAP,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            self.chart_kind_dropdown(ui, id, chart, full - cells_w);
            self.chart_variant_cells(ui, id, chart);
        });
    }

    fn chart_kind_dropdown(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, width: f32) {
        let mut pick = None;
        ui.scope(|ui| {
            ui::combo_height(ui);
            egui::ComboBox::from_id_salt("chart-kind")
                .icon(ui::combo_chevron)
                .width(width)
                .selected_text(ui::glyph_and_text(
                    crate::rail::chart_glyph(chart.kind),
                    chart.kind.label(),
                ))
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    for kind in ChartKind::ALL {
                        let row = ui::glyph_and_text(crate::rail::chart_glyph(kind), kind.label());
                        if ui.selectable_label(kind == chart.kind, row).clicked() {
                            pick = Some(kind);
                        }
                    }
                })
                .response
                .on_hover_text("Chart type");
        });
        if let Some(kind) = pick.filter(|k| *k != chart.kind) {
            self.chart_commit(id, "Chart type", chart.with_kind(kind));
        }
    }

    /// The kind's variants, drawn, as square cells.
    fn chart_variant_cells(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let lollipops = self.card_lollipops(chart);
        if let Some((names, at)) = variants(chart) {
            // A variant that is a look (a line's curve, a donut, a filled radar)
            // belongs to a chart style: held while one styles the chart, as the
            // palette is. A stacking or a direction is the chart's own.
            let locked = self.chart_look_locked(id);
            let styled =
                |i: usize| locked && with_variant(chart, i).options.look() != chart.options.look();
            let off = |i: usize| (lollipops && i > 0) || styled(i);
            let glyphs = variant_glyphs(chart.kind);
            // Lollipops don't stack: only Grouped is offered while they show.
            let pick = ui::segmented_tipped(
                ui,
                ui::segmented_square_w(names.len()),
                ui::SEGMENT_CELL_H,
                names.len(),
                at,
                |i| !off(i),
                |i| {
                    if styled(i) {
                        "From the style · Detach to edit"
                    } else if lollipops && i > 0 {
                        "Lollipops do not stack"
                    } else {
                        names[i]
                    }
                },
                |p, i, r, on| {
                    let ink = ui::segment_ink_live(on, !off(i));
                    if let Some(g) = glyphs.get(i) {
                        chart_glyph::paint(p, r, *g, ink);
                    }
                },
            );
            if let Some(i) = pick {
                self.chart_pick(id, chart, "Chart type", i, |c, i| *c = with_variant(c, i));
            }
        }
    }

    /// The card's head under the type rows: the chart's picture with its theme,
    /// its readout, and the preset cells. The theme and the presets are the
    /// look's, held while a chart style it is not editing styles the chart.
    fn chart_head(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, tab: ChartTab) {
        let locked = self.chart_look_locked(id);
        let full = ui.available_width();
        let lit = match tab {
            ChartTab::Data => anatomy::Lit::Data,
            ChartTab::Marks => anatomy::Lit::Marks,
            ChartTab::Axes => anatomy::Lit::Axis(self.chart_value_axis),
            ChartTab::Labels => anatomy::Lit::Labels,
            ChartTab::References => anatomy::Lit::References,
        };
        let tile = ui::preview_tile(
            ui,
            egui::vec2(full, CHART_TILE_H),
            None,
            egui::Sense::hover(),
        );
        let plate = egui::Rect::from_min_max(
            tile.rect.min + egui::vec2(ui::TILE_INSET, 2.0 * ui::TILE_INSET + ui::TOOLBAR_H),
            tile.rect.max - egui::Vec2::splat(ui::TILE_INSET),
        );
        let regions = self.chart_picture(ui, id, plate, lit);
        // The parts sensed after the picture, so they take the pointer from it.
        let mut open = None;
        for (i, (part, r)) in regions.iter().enumerate() {
            let rect = r.translate(plate.min.to_vec2()).intersect(plate);
            if !rect.is_positive() {
                continue;
            }
            let resp = ui
                .interact(
                    rect,
                    ui.scope_id().with(("chart-part", id, i)),
                    egui::Sense::click(),
                )
                .on_hover_text(part_tip(chart.kind, *part));
            if resp.hovered() {
                ui.painter().rect_stroke(
                    rect,
                    egui::CornerRadius::same(2),
                    egui::Stroke::new(1.0, color::accent_400()),
                    egui::StrokeKind::Inside,
                );
            }
            if resp.clicked() {
                open = Some(*part);
            }
        }
        if let Some(part) = open {
            let (tab, value) = part_tab(part);
            if let Some(v) = value {
                self.chart_value_axis = v;
            }
            self.open_chart_tab(tab);
        }
        // The corners, last, so they win the pointer.
        let (first, second) = axis_titles(chart.kind);
        let name = match tab {
            ChartTab::Axes if self.chart_value_axis => first,
            ChartTab::Axes => second,
            t => t.label(),
        };
        // The name sits on the theme cells' middle, in from the tile's edge by
        // their track's pad, so it reads as one row with them.
        let pad = (ui::TOOLBAR_H - ui::TOOLBAR_CELL_H) / 2.0;
        let strip = egui::Rect::from_min_size(
            tile.rect.min + egui::vec2(pad, 0.0),
            egui::vec2(
                tile.rect.width() - pad,
                ui::TOOLBAR_H + 2.0 * ui::TILE_INSET,
            ),
        );
        ui::tile_corner_label(ui.painter(), strip, egui::Align2::LEFT_CENTER, name);
        let inner = tile.rect.shrink(ui::TILE_INSET);
        let gw = ui::segmented_square_w_at(3, ui::TOOLBAR_CELL_H);
        let corner = egui::Rect::from_min_size(
            egui::pos2(inner.right() - gw, inner.top()),
            egui::vec2(gw, ui::TOOLBAR_H),
        );
        let mut corner_ui = ui.new_child(egui::UiBuilder::new().max_rect(corner));
        let held = ui::disable_unless(&mut corner_ui, !locked, |ui| {
            self.chart_theme_cells(ui, id, chart, gw);
        });
        if locked {
            held.response
                .on_disabled_hover_text("From the style · Detach to edit");
        }
        ui::readout_line(ui, full, ui::READOUT_H, &readout(chart));
        let held = ui::disable_unless(ui, !locked, |ui| self.chart_presets(ui, id, chart));
        if locked {
            held.response
                .on_disabled_hover_text("From the style · Detach to edit");
        }
    }

    /// The head picture of chart `id` in `plate`, `lit` lit, drawn once per
    /// changed description or landed font and at one pixel a point while a scrub
    /// previews; answers its clickable parts in its own points.
    fn chart_picture(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        plate: egui::Rect,
        lit: anatomy::Lit,
    ) -> Vec<(anatomy::Part, egui::Rect)> {
        let Some(cache) = self.chart_card.as_ref().filter(|c| c.id == id) else {
            return Vec::new();
        };
        let previewing =
            self.session.doc.get(id).and_then(|n| n.chart()) != self.session.chart_drawn(id);
        let ctx = ui.ctx().clone();
        let ppp = if previewing {
            1.0
        } else {
            ctx.pixels_per_point()
        };
        let ground = own_solid(&self.session.doc, id).map_or_else(
            || chart::chrome(cache.drawn.drawn_dark()).ground,
            |(_, c)| c,
        );
        let mut h = std::hash::DefaultHasher::new();
        cache.key.hash(&mut h);
        lit.hash(&mut h);
        ppp.to_bits().hash(&mut h);
        format!("{ground:?}").hash(&mut h);
        plate.size().x.to_bits().hash(&mut h);
        plate.size().y.to_bits().hash(&mut h);
        // Its text is shaped against the shared fonts; it draws no picture.
        self.session.shaped().hash(&mut h);
        let key = h.finish();
        let mut measured = None;
        let drawn = &cache.drawn;
        let image = ui::tile_image(&ctx, egui::Id::unique(("chart-picture", id)), key, || {
            let d = anatomy::draw(drawn, ground, plate.size(), ppp, lit);
            measured = Some(d.regions);
            (d.rgba, d.px[0], d.px[1])
        });
        let regions = match measured {
            Some(r) => {
                if let Some(c) = self.chart_card.as_mut() {
                    c.regions = Some((key, r.clone()));
                }
                r
            }
            None => cache
                .regions
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, r)| r.clone())
                .unwrap_or_default(),
        };
        ui.painter().add(
            egui::epaint::RectShape::filled(
                plate,
                egui::CornerRadius::same(3),
                egui::Color32::WHITE,
            )
            .with_texture(image.texture.id(), crate::thumbs::FULL_UV),
        );
        regions
    }

    /// *Plot background*: a colour row that starts at *None* and a click gives
    /// a light grey to edit, a way back to none, and the radius beside it.
    fn chart_plot_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let rect_plot = chart.kind.rect_plot();
        let slot = ChartColour::Plot;
        let set = chart.options.plot.fill.is_some();
        let swatch = colour_of(&self.session.doc, id, chart, slot)
            .map_or(ui::Swatch::Solid(egui::Color32::TRANSPARENT), |c| {
                ui::Swatch::Solid(ui::color_to_egui(c))
            });
        let width = ui.available_width() - ui::CONTROL_H - ui::CARD_COL_GAP;
        let why = "Only a chart with a rectangular plot has a plot background";
        let mut clear = false;
        let disabled = ui::disable_unless(ui, rect_plot, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let resp = if set {
                    self.chart_colour_row(
                        ui,
                        id,
                        slot,
                        width,
                        swatch,
                        "Plot background",
                        true,
                        None,
                    );
                    None
                } else {
                    let (_, resp) = ui::field_row_pressable(
                        ui,
                        egui::vec2(width, ui::CONTROL_H),
                        false,
                        true,
                        |ui, ground| {
                            colour_row_face(
                                ui,
                                ground,
                                swatch,
                                "Plot background",
                                color::text(),
                                |ui| {
                                    detail_text(ui, "None");
                                },
                            );
                        },
                    );
                    Some(resp)
                };
                clear = restore_button(
                    ui,
                    set,
                    ("No plot background", "No plot background to remove"),
                );
                resp
            })
            .inner
        });
        if !rect_plot {
            disabled.response.on_disabled_hover_text(why);
        } else if let Some(resp) = disabled.inner
            && resp.clicked()
        {
            let grey = Brush::Solid(chart::PLOT_GREY);
            self.chart_each(id, chart, "Plot background", |c| {
                c.options.plot.fill = Some(grey.clone().into());
            });
            self.open_picker(ui, id, PaintSlot::Chart(slot), resp.rect.left_top());
        }
        if clear {
            self.chart_each(id, chart, "Plot background", |c| c.options.plot.fill = None);
        }
        let radius_live = if !rect_plot {
            Err(why)
        } else if !set {
            Err("No plot background to round")
        } else {
            Ok(())
        };
        // Padding round the chart, the gap between its legend and body, and the
        // plot's corners, three to a line.
        let third = (ui.available_width() - 2.0 * ui::CARD_COL_GAP) / 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            self.chart_number(
                ui,
                id,
                chart,
                third,
                "Pad",
                "Chart padding",
                Scrub::whole(0.25).range(0.0..=400.0),
                0,
                |c| c.options.padding,
                |c, v| c.options.padding = v.max(0.0),
            );
            self.chart_number(
                ui,
                id,
                chart,
                third,
                "Gap",
                "Chart gap",
                Scrub::whole(0.25).range(0.0..=400.0),
                0,
                |c| c.options.gap,
                |c, v| c.options.gap = v.max(0.0),
            );
            self.chart_number_if(
                ui,
                radius_live,
                id,
                chart,
                third,
                "Rad",
                "Plot radius",
                Scrub::whole(0.25).range(0.0..=100.0),
                0,
                |c| c.options.plot.radius,
                |c, v| c.options.plot.radius = v.max(0.0),
            );
        });
    }

    /// The table the chart reads: its own, or one of the document's data sets
    /// (`lists.md`), with *From a file…* reading a new one. The List card's
    /// Data dropdown, with *Own table* first.
    fn chart_table_dropdown(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        use crate::data::lists::{TablePick, TableRows, table_combo};
        let doc = &self.session.doc;
        let shown = match chart.data {
            None => "Own table".to_string(),
            Some(d) => doc
                .data_set(d)
                .map_or_else(|| "Missing data".to_string(), |s| s.name.clone()),
        };
        let w = ui.available_width();
        let rows = TableRows {
            own: Some(chart.data.is_none()),
            new: false,
            save: self.chart_set(id).is_none(),
            no_file: false,
        };
        match table_combo(ui, ("chart-table", id), w, doc, &shown, chart.data, &rows) {
            Some(TablePick::Own) => self.chart_own_table(id),
            Some(TablePick::Set(d)) => self.move_chart_to_set(id, d, None),
            Some(TablePick::Save) => {
                self.save_chart_table(id);
            }
            Some(TablePick::File) => self.chart_data_dialog(id),
            Some(TablePick::New) | None => {}
        }
        if chart.data.is_some() && self.chart_set(id).is_none() {
            ui::selection_note(ui, crate::panels::list::MISSING_TABLE);
        }
    }

    fn chart_data_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        self.chart_table_dropdown(ui, id, chart);
        let rows = chart.table.rows.len();
        let summary = match chart.kind {
            ChartKind::Sankey => ui::count_as(rows, "flow", "flows"),
            _ => format!(
                "{} · {}",
                ui::count_as(chart.mapping.series.len(), "series", "series"),
                ui::count_as(rows, "row", "rows")
            ),
        };
        ui::selection_note(ui, &summary);
        let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
        if ui::action_button(ui, icon::TABLE, "Edit data…", ui::FieldButton::Off, size)
            .on_hover_text("Open the chart's table over the canvas")
            .clicked()
        {
            self.open_chart_data(id, (0, 0));
        }
        match self
            .chart_set(id)
            .and_then(|s| self.session.doc.data_set(s).cloned())
        {
            Some(set) => self.data_set_link_rows(ui, &set),
            None => self.chart_source_line(ui, id),
        }
        if let Some(cache) = self.chart_card.as_ref().filter(|c| c.id == id) {
            if let Some(why) = &cache.refusal {
                ui::note_line(ui, icon::WARNING, color::warn(), why, None);
            } else if !cache.left_out.is_empty() {
                let n = cache.left_out.len();
                let said = format!("{} left out", ui::count_as(n, "value", "values"));
                ui::note_line_tip(
                    ui,
                    icon::WARNING,
                    color::warn(),
                    &said,
                    &cache.left_out.join("\n"),
                );
            }
        }
        let names: Vec<&str> = chart
            .table
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        let ids: Vec<chart::ColumnId> = chart.table.columns.iter().map(|c| c.id).collect();
        let at = |c: Option<chart::ColumnId>| c.and_then(|c| ids.iter().position(|i| *i == c));
        let m = &chart.mapping;
        match chart.kind {
            ChartKind::Sankey => {
                for (salt, label, now, which) in [
                    ("chart-from", "From", m.from, 0),
                    ("chart-to", "To", m.to, 1),
                    ("chart-value", "Value", m.value, 2),
                ] {
                    let ids = ids.clone();
                    self.chart_menu(
                        ui,
                        id,
                        chart,
                        salt,
                        label,
                        &names,
                        at(now).unwrap_or(usize::MAX),
                        move |c, i| {
                            let col = Some(ids[i]);
                            match which {
                                0 => c.mapping.from = col,
                                1 => c.mapping.to = col,
                                _ => c.mapping.value = col,
                            }
                        },
                    );
                }
            }
            kind => {
                let label = if kind == ChartKind::Scatter {
                    "X axis"
                } else {
                    "Category"
                };
                let ids2 = ids.clone();
                self.chart_menu(
                    ui,
                    id,
                    chart,
                    "chart-category",
                    label,
                    &names,
                    at(m.category).unwrap_or(usize::MAX),
                    move |c, i| {
                        c.mapping.category = Some(ids2[i]);
                        c.mapping.series.retain(|s| *s != ids2[i]);
                    },
                );
            }
        }
    }

    fn chart_series_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let palettes = [
            (Palette::Mastik, "Mastik"),
            (Palette::Cool, "Cool"),
            (Palette::Warm, "Warm"),
            (Palette::Mono, "Mono"),
        ];
        let groups = colour_groups(&self.session.doc);
        // The stored group, else a file's series bound one by one.
        let group: Option<Vec<mastik_core::VarId>> = chart
            .options
            .palette_group
            .iter()
            .map(|b| b.var())
            .collect();
        let bound = group
            .filter(|g| !g.is_empty())
            .or_else(|| chart::bound_variables(chart));
        // A group lights while the series run through it in order; a palette
        // while nothing is bound.
        let lit_group = bound.as_ref().and_then(|b| {
            groups.iter().position(|(_, vars)| {
                b.iter()
                    .enumerate()
                    .all(|(i, v)| vars[i % vars.len()] == *v)
            })
        });
        let shown = match (lit_group, &bound) {
            (Some(g), _) => format!("From variables · {}", groups[g].0),
            (None, Some(_)) => "From variables".to_string(),
            (None, None) => palettes
                .iter()
                .find(|(p, _)| *p == chart.options.palette)
                .map_or("Mastik", |(_, n)| *n)
                .to_string(),
        };
        // A chart style holds the palette: shown disabled, saying where it is
        // from on hover, while the series' own swatches below stay live.
        let locked = self.chart_look_locked(id);
        enum Pick {
            Palette(Palette),
            Group(usize),
        }
        let mut pick = None;
        let swatches = self
            .chart_card
            .as_ref()
            // A bound face names its group, too long to share the face.
            .filter(|c| c.id == id && !locked && bound.is_none())
            .map(|c| c.colours);
        ui::disable_unless_why(ui, !locked, "From the style · Detach to edit", |ui| {
            // The Series eyebrow above names the block; the face needs no label.
            ui.scope(|ui| {
                ui::combo_height(ui);
                let face = egui::ComboBox::from_id_salt(("chart-palette", id))
                    .icon(ui::combo_chevron)
                    .width(ui.available_width())
                    .selected_text(ui::combo_text(&shown))
                    .show_ui(ui, |ui| {
                        ui::menu_rows(ui);
                        for (p, name) in palettes {
                            let on = bound.is_none() && p == chart.options.palette;
                            if ui.selectable_label(on, name).clicked() {
                                pick = Some(Pick::Palette(p));
                            }
                        }
                        ui::menu_sep(ui);
                        ui::menu_eyebrow(ui, "From variables");
                        if groups.is_empty() {
                            ui::menu_note(ui, "No colour variables yet");
                        }
                        for (g, (name, _)) in groups.iter().enumerate() {
                            if ui.selectable_label(lit_group == Some(g), name).clicked() {
                                pick = Some(Pick::Group(g));
                            }
                        }
                    });
                // The face shows the colours as well as the name, short of the
                // chevron.
                if let Some(cs) = swatches {
                    let s = ui.spacing();
                    let end = face.response.rect.right()
                        - s.icon_width
                        - s.icon_spacing
                        - s.button_padding.x;
                    let side = PALETTE_CHIP;
                    let mid = face.response.rect.center().y;
                    for (i, c) in cs.iter().rev().enumerate() {
                        let x = end - (i as f32 + 1.0) * (side + 2.0);
                        let chip = egui::Rect::from_min_size(
                            egui::pos2(x, mid - side / 2.0),
                            egui::Vec2::splat(side),
                        );
                        ui::paint_colour_chip(ui.painter(), chip, ui::color_to_egui(*c));
                    }
                }
            });
        });
        match pick {
            Some(Pick::Palette(p)) => {
                self.chart_commit(id, "Palette", chart::with_palette(chart, p));
            }
            Some(Pick::Group(g)) if lit_group != Some(g) => {
                let next = chart::with_variables(chart, &groups[g].1);
                self.chart_commit(id, "Palette", next);
            }
            _ => {}
        }
        let totals = chart::sankey_totals(chart);
        // A Sankey's nodes, a pie's slices and a grouped scatter's groups are
        // coloured by name (`chart::named_marks`), so those are the rows.
        let rows: Vec<(ChartColour, String, Option<bool>)> = match chart::named_marks(chart) {
            Some(marks) => marks
                .into_iter()
                .enumerate()
                .map(|(i, (name, _))| (ChartColour::Node(i), name, None))
                .collect(),
            None => chart
                .table
                .columns
                .iter()
                .filter(|c| Some(c.id) != chart.mapping.category)
                .map(|c| {
                    let mapped = chart.mapping.series.contains(&c.id);
                    let visible = chart
                        .series
                        .iter()
                        .find(|s| s.column == c.id)
                        .is_none_or(|s| s.visible);
                    (
                        ChartColour::Series(c.id),
                        c.name.clone(),
                        Some(mapped && visible),
                    )
                })
                .collect(),
        };
        let w = ui.available_width();
        let styled = matches!(
            chart.kind,
            ChartKind::Line | ChartKind::Area | ChartKind::Scatter | ChartKind::Radar
        );
        for (slot, name, shown) in rows {
            let colour = colour_of(&self.session.doc, id, chart, slot).map(ui::color_to_egui);
            let total = match slot {
                ChartColour::Node(i) => totals.get(i).map(|v| {
                    chart::scale::format(
                        *v,
                        &chart.options.values.format,
                        chart::scale::decimals_of(*v).min(3),
                    )
                }),
                _ => None,
            };
            let style_button = styled && matches!(slot, ChartColour::Series(_));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let buttons = usize::from(shown.is_some()) + usize::from(style_button);
                let field = w - buttons as f32 * (ui::CONTROL_H + ui::CARD_COL_GAP);
                // A hidden series keeps its colour, dimmed as its name is.
                let swatch = match (colour, shown) {
                    (None, _) => ui::Swatch::Mixed,
                    (Some(c), Some(false)) => {
                        ui::Swatch::Solid(c.gamma_multiply(HIDDEN_SWATCH_FADE))
                    }
                    (Some(c), _) => ui::Swatch::Solid(c),
                };
                // A series over categories carries what it reads: a sparkline
                // and its last value, in its colour, so the rows tell apart
                // before the table opens.
                let values = match (slot, chart.kind) {
                    (
                        ChartColour::Series(col),
                        ChartKind::Column
                        | ChartKind::Bar
                        | ChartKind::Line
                        | ChartKind::Area
                        | ChartKind::Radar,
                    ) => series_values(chart, col),
                    _ => Vec::new(),
                };
                let last = values.last().map(|v| {
                    chart::scale::format(
                        *v,
                        &chart.options.values.format,
                        chart::scale::decimals_of(*v).min(3),
                    )
                });
                let detail = match (&total, &last) {
                    (Some(t), _) => Some((
                        t.as_str(),
                        "The node's total: the larger of what flows in and out",
                    )),
                    (None, Some(l)) => Some((l.as_str(), "The last value it reads")),
                    _ => None,
                };
                let ink = match swatch {
                    ui::Swatch::Solid(c) => c,
                    _ => theme::text::muted(),
                };
                self.chart_colour_row_traced(
                    ui,
                    id,
                    slot,
                    field,
                    swatch,
                    &name,
                    shown != Some(false),
                    detail,
                    (!values.is_empty()).then_some((values.as_slice(), ink)),
                );
                if let (true, ChartColour::Series(col)) = (style_button, slot) {
                    self.chart_series_style(ui, id, chart, col);
                }
                if let (Some(on), ChartColour::Series(col)) = (shown, slot) {
                    let (glyph, tip) = if on {
                        (icon::EYE, "Hide this series")
                    } else {
                        (icon::EYE_SLASH, "Show this column as a series")
                    };
                    if ui::field_button(ui, glyph, ui::CONTROL_H, ui::FieldButton::Off)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        let mut next = chart.clone();
                        show_series(&mut next, col, !on);
                        let step = if on { "Hide series" } else { "Show series" };
                        self.chart_commit(id, step, next);
                    }
                }
            });
        }
        if matches!(chart.kind, ChartKind::Column | ChartKind::Bar) {
            let shown = chart.shown_series().count();
            let live = if shown == 1 {
                Ok(())
            } else {
                Err("Colour by category needs one series")
            };
            let on = chart.options.by_category;
            self.chart_switch_if(ui, live, id, chart, "Colour by category", on, |c, on| {
                c.options.by_category = on;
            });
        }
    }

    /// *Highlight*: the categories or series drawn as they are, picked by name
    /// from a dropdown (each pick turns one on or off); the others *Muted* or
    /// *Faded*, the muted colour, and *Highlighted only* for the value labels.
    fn chart_highlight_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        use chart::Highlighted;
        let t = &chart.table;
        let cat_col = chart.mapping.category.and_then(|c| t.index_of(c));
        let mut categories: Vec<String> = Vec::new();
        for r in &t.rows {
            if let Some(c) = cat_col {
                let name = r[c].trim();
                if !name.is_empty() && !categories.iter().any(|n| n == name) {
                    categories.push(name.to_string());
                }
            }
        }
        let mut series: Vec<String> = match chart.kind {
            ChartKind::Scatter if chart.mapping.group.is_some() => chart::named_marks(chart)
                .into_iter()
                .flatten()
                .map(|(n, _)| n)
                .collect(),
            _ => chart
                .mapping
                .series
                .iter()
                .filter_map(|c| t.column(*c).map(|c| c.name.clone()))
                .collect(),
        };
        // A one-series chart lists categories only; a line or scatter series only;
        // a pie its slices.
        match chart.kind {
            ChartKind::Line | ChartKind::Area | ChartKind::Scatter | ChartKind::Radar => {
                categories.clear();
            }
            ChartKind::Pie => series.clear(),
            _ if series.len() == 1 => series.clear(),
            _ => {}
        }
        if chart.kind == ChartKind::Sankey {
            return;
        }
        let h = &chart.highlight;
        let (lit_cats, lit_series) = match &h.target {
            Highlighted::None => (Vec::new(), Vec::new()),
            Highlighted::Categories(n) => (n.clone(), Vec::new()),
            Highlighted::Series(n) => (Vec::new(), n.clone()),
        };
        // A waterfall's final total is a step it can light.
        for step in chart::waterfall_steps(chart) {
            if !categories.contains(&step) {
                categories.push(step);
            }
        }
        // A lit name the data no longer has stays listed, so it can be turned off.
        for (names, lit) in [(&mut categories, &lit_cats), (&mut series, &lit_series)] {
            for n in lit {
                if !names.contains(n) {
                    names.push(n.clone());
                }
            }
        }
        let shown = match (&h.target, lit_cats.len() + lit_series.len()) {
            (Highlighted::None, _) | (_, 0) => "None".to_string(),
            (_, n) if n <= 2 => lit_cats
                .iter()
                .chain(&lit_series)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            (Highlighted::Categories(_), n) => format!("{n} categories"),
            (_, n) => format!("{n} series"),
        };
        // `Ok` a category, `Err` a series; `None` clears.
        let mut pick: Option<Option<Result<String, String>>> = None;
        // The block's Highlight eyebrow names the dropdown.
        ui.scope(|ui| {
            ui::combo_height(ui);
            // Several rows may be ticked, so the list stays open while the
            // person ticks, as a ticked menu does.
            let row_h = ui::MENU_ROW_H;
            egui::ComboBox::from_id_salt(("chart-highlight", id))
                .icon(ui::combo_chevron)
                .width(ui.available_width())
                .selected_text(ui::combo_text(&shown))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    if ui::menu_check(ui, "None", h.target == Highlighted::None, row_h) {
                        pick = Some(None);
                    }
                    if !categories.is_empty() {
                        ui::menu_sep(ui);
                        ui::menu_eyebrow(ui, "Categories");
                        for c in &categories {
                            if ui::menu_check(ui, c, lit_cats.contains(c), row_h) {
                                pick = Some(Some(Ok(c.clone())));
                            }
                        }
                    }
                    if !series.is_empty() {
                        ui::menu_sep(ui);
                        ui::menu_eyebrow(ui, "Series");
                        for s in &series {
                            if ui::menu_check(ui, s, lit_series.contains(s), row_h) {
                                pick = Some(Some(Err(s.clone())));
                            }
                        }
                    }
                });
        });
        if let Some(p) = pick {
            let next = toggled(&h.target, p);
            let label = if next == Highlighted::None {
                "Clear highlight"
            } else {
                "Highlight"
            };
            self.chart_each(id, chart, label, |c| c.highlight.target = next.clone());
        }
        if h.target == Highlighted::None {
            return;
        }
        let others = [
            (chart::Others::Muted, Glyph::Muted, "Muted"),
            (chart::Others::Faded, Glyph::Faded, "Faded"),
        ];
        let pick = ui::segmented_tipped(
            ui,
            ui.available_width(),
            ui::SEGMENT_CELL_H,
            2,
            others
                .iter()
                .position(|(v, ..)| *v == h.others)
                .unwrap_or(usize::MAX),
            |_| true,
            |_| "Highlight others",
            |p, i, r, on| {
                chart_glyph::paint_with_word(p, r, others[i].1, others[i].2, ui::segment_ink(on));
            },
        );
        if let Some(i) = pick {
            let v = others[i].0;
            self.chart_pick(id, chart, "Highlight others", i, |c, _| {
                c.highlight.others = v
            });
        }
        if h.others == chart::Others::Muted {
            self.chart_slot_row(ui, id, chart, ChartColour::Muted, "Muted colour");
        }
        // The highlight's own, so it stays live where a chart style holds Values.
        let only = h.values_only;
        self.chart_switch(ui, id, chart, "Highlighted only", only, |c, on| {
            c.highlight.values_only = on;
        });
    }

    /// *Flat* or *Fade*, drawn, `width` wide: areas and bars from their colour at
    /// the value end to a share of it at the baseline. A bound series draws
    /// flat, said on the card's left-out line.
    fn chart_fade_choice(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, width: f32) {
        self.chart_drawn_of(
            ui,
            id,
            chart,
            width,
            "Fade",
            &[(false, Glyph::Flat, "Flat"), (true, Glyph::Fade, "Fade")],
            chart.options.fade.on,
            |_| None,
            |c, v| c.options.fade.on = v,
        );
    }

    /// *Fade to*, while the marks fade.
    fn chart_fade_to(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        if chart.options.fade.on {
            let w = ui.available_width();
            self.chart_number(
                ui,
                id,
                chart,
                w,
                "Fade to",
                "Fade to",
                Scrub::whole(0.5).range(0.0..=100.0),
                0,
                |c| c.options.fade.to,
                |c, v| c.options.fade.to = v.clamp(0.0, 100.0),
            );
        }
    }

    /// A lollipop chart's Bars group: the stem and head sizes, the head's shape
    /// and fill, *Connect series* for a dumbbell, and the stems' colour.
    fn chart_lollipop_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        self.chart_pair(ui, |app, ui, w| {
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Stem",
                "Stem width",
                Scrub::fine(0.1, 1).range(0.0..=40.0),
                1,
                |c| c.options.bars.stem,
                |c, v| c.options.bars.stem = v.max(0.0),
            );
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Head",
                "Head size",
                Scrub::whole(0.25).range(0.0..=100.0),
                0,
                |c| c.options.bars.head,
                |c, v| c.options.bars.head = v.max(0.0),
            );
        });
        // The head's shape and fill share a line, the shape the wider.
        let room = ui.available_width() - ui::CARD_COL_GAP;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            self.chart_drawn_of(
                ui,
                id,
                chart,
                room * 0.63,
                "Head shape",
                POINT_SHAPES,
                chart.options.bars.head_shape,
                |_| None,
                |c, v| c.options.bars.head_shape = v,
            );
            self.chart_drawn_of(
                ui,
                id,
                chart,
                room * 0.37,
                "Head fill",
                &[
                    (chart::PointStyle::Filled, Glyph::HeadFilled, "Filled"),
                    (chart::PointStyle::Hollow, Glyph::HeadHollow, "Hollow"),
                ],
                chart.options.bars.head_style,
                |_| None,
                |c, v| c.options.bars.head_style = v,
            );
        });
        let many = chart.shown_series().count() > 1;
        let on = chart.options.bars.connect;
        self.chart_switch_if(
            ui,
            if many {
                Ok(())
            } else {
                Err("Connecting needs two series")
            },
            id,
            chart,
            "Connect series",
            on,
            |c, on| c.options.bars.connect = on,
        );
        let swatch = colour_of(&self.session.doc, id, chart, ChartColour::Stem)
            .map_or(ui::Swatch::Mixed, |c| {
                ui::Swatch::Solid(ui::color_to_egui(c))
            });
        let set = chart.options.bars.stem_colour.is_some();
        let chip = (!set).then_some(("Series", "Each series' own colour; pick a colour to set it"));
        let reset = self.chart_restorable_row(
            ui,
            id,
            ChartColour::Stem,
            swatch,
            "Stem colour",
            chip,
            set,
            (
                "Reset to each series' colour",
                "Already each series' colour",
            ),
        );
        if reset {
            self.chart_each(id, chart, "Stem colour", |c| {
                c.options.bars.stem_colour = None
            });
        }
    }

    /// A waterfall's Steps: the three step colours, the totals picked by
    /// category, the final total's name and the connectors.
    fn chart_step_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        for (slot, name) in [
            (ChartColour::Step(chart::Step::Increase), "Increase"),
            (ChartColour::Step(chart::Step::Decrease), "Decrease"),
            (ChartColour::Step(chart::Step::Total), "Total"),
        ] {
            self.chart_slot_row(ui, id, chart, slot, name);
        }
        let w = &chart.options.waterfall;
        let cats = totals_listed(chart);
        let shown = match w.totals.len() {
            0 => "None".to_string(),
            1 | 2 => w.totals.join(", "),
            n => format!("{n} totals"),
        };
        let mut pick: Option<String> = None;
        ui::labelled(ui, "Totals at", |ui| {
            ui::combo_height(ui);
            egui::ComboBox::from_id_salt(("chart-waterfall-totals", id))
                .icon(ui::combo_chevron)
                .width(ui.available_width())
                .selected_text(ui::combo_text(&shown))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    for c in &cats {
                        if ui::menu_check(ui, c, w.totals.contains(c), ui::MENU_ROW_H) {
                            pick = Some(c.clone());
                        }
                    }
                });
        });
        if let Some(name) = pick {
            self.chart_each(id, chart, "Waterfall totals", |c| {
                let t = &mut c.options.waterfall.totals;
                match t.iter().position(|n| *n == name) {
                    Some(i) => {
                        t.remove(i);
                    }
                    None => t.push(name.clone()),
                }
            });
        }
        let on = w.final_total.is_some();
        self.chart_switch(ui, id, chart, "Final total", on, |c, on| {
            c.options.waterfall.final_total = on.then(|| "Total".to_string());
        });
        if on {
            let width = ui.available_width();
            self.chart_text(
                ui,
                id,
                chart,
                "chart-final-total",
                width,
                "Name",
                "The final total's name",
                "Final total",
                |c| {
                    Some(
                        c.options
                            .waterfall
                            .final_total
                            .get_or_insert_with(|| "Total".into()),
                    )
                },
            );
        }
        let conn = w.connectors;
        self.chart_switch(ui, id, chart, "Connectors", conn, |c, on| {
            c.options.waterfall.connectors = on;
        });
        if conn {
            let dashed = w.dashed;
            self.chart_switch(ui, id, chart, "Dashed connectors", dashed, |c, on| {
                c.options.waterfall.dashed = on;
            });
        }
    }

    /// One of the chart's own colours (not a series') as a full-width
    /// [`Self::chart_colour_row`] named `name`.
    fn chart_slot_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        slot: ChartColour,
        name: &'static str,
    ) {
        let swatch = colour_of(&self.session.doc, id, chart, slot).map_or(ui::Swatch::Mixed, |c| {
            ui::Swatch::Solid(ui::color_to_egui(c))
        });
        // An unset colour says it follows the theme, as an inheriting value
        // does; a set one offers the way back.
        let set = is_set(chart, slot);
        let derived = (!set).then_some((
            "From the theme",
            "Derived from the theme and the background; pick a colour to set it",
        ));
        let reset = self.chart_restorable_row(
            ui,
            id,
            slot,
            swatch,
            name,
            derived,
            set,
            ("Reset to the theme's colour", "Already the theme's colour"),
        );
        if reset {
            self.chart_each(id, chart, name, |c| {
                *c = with_paint(c, slot, None);
            });
        }
    }

    /// One colour of the chart as a field `width` wide, the whole of which opens
    /// the picker on the slot while `live` (a hidden series' row is not, and says
    /// so): its swatch, its name (dim when not), a right-aligned `detail` with
    /// its tip, and, bound, its variable's name in a capsule.
    #[allow(clippy::too_many_arguments)]
    fn chart_colour_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: ChartColour,
        width: f32,
        swatch: ui::Swatch,
        name: &str,
        live: bool,
        detail: Option<(&str, &str)>,
    ) {
        self.chart_colour_row_traced(ui, id, slot, width, swatch, name, live, detail, None);
    }

    /// [`Self::chart_colour_row`] with a series' `trace` drawn before its
    /// detail: what it reads, as a sparkline in its colour, which a bound row
    /// gives up to its variable's capsule.
    #[allow(clippy::too_many_arguments)]
    fn chart_colour_row_traced(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: ChartColour,
        width: f32,
        swatch: ui::Swatch,
        name: &str,
        live: bool,
        detail: Option<(&str, &str)>,
        trace: Option<(&[f64], egui::Color32)>,
    ) {
        let open = self
            .picker
            .as_ref()
            .is_some_and(|p| p.slot == PaintSlot::Chart(slot));
        let size = egui::vec2(width, ui::CONTROL_H);
        let ink = if live {
            color::text()
        } else {
            theme::text::off()
        };
        let binding = self.chart_binding(id, slot).map(|(var, _)| var);
        let doc = &self.session.doc;
        let (_, resp) = ui::field_row_pressable(ui, size, open, live, |ui, ground| {
            colour_row_face(ui, ground, swatch, name, ink, |ui| {
                if let Some((text, tip)) = detail {
                    detail_text(ui, text).on_hover_text(tip);
                }
                if let Some((values, ink)) = trace.filter(|_| binding.is_none()) {
                    sparkline(ui, values, ink);
                }
                if let Some(var) = binding {
                    let var_name = doc.variables().get(var).map_or("", |v| v.name.as_str());
                    let max_w = (ui.available_width() / 2.0).max(0.0);
                    let w = super::binding::capsule_width(ui, var_name, max_w);
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(w, ui.available_height()),
                        egui::Sense::hover(),
                    );
                    super::binding::capsule(ui, rect.left_center(), var_name, max_w);
                    resp.on_hover_text(super::binding::chip_tip(doc, id, var));
                }
            });
        });
        if !live {
            resp.on_hover_text("Show the series to change its colour");
        } else if resp.clicked() {
            self.open_picker(ui, id, PaintSlot::Chart(slot), resp.rect.left_top());
        }
    }

    /// A series row's style button: a menu of its line's dash (a line or area)
    /// and its points' shape, each pick one step.
    fn chart_series_style(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        col: chart::ColumnId,
    ) {
        let style = chart.series.iter().find(|s| s.column == col);
        let dash = style.map_or(chart::Dash::Solid, |s| s.dash);
        let point = style.and_then(|s| s.point);
        let lined = chart.kind != ChartKind::Scatter;
        let tip = if lined {
            "Line and point style"
        } else {
            "Point shape"
        };
        let button = ui::field_button(ui, icon::DOTS_THREE, ui::CONTROL_H, ui::FieldButton::Off)
            .on_hover_text(tip);
        // The dash, or the point shape (`Err`) picked.
        let mut pick: Option<Result<chart::Dash, Option<PointShape>>> = None;
        egui::Popup::menu(&button)
            .align(egui::RectAlign::BOTTOM_END)
            .gap(ui::MENU_GAP)
            .show(|ui| {
                ui::popup_rows(ui);
                ui.set_min_width(SERIES_MENU_W);
                if lined {
                    ui::menu_eyebrow(ui, "Line");
                    for (d, name) in [
                        (chart::Dash::Solid, "Solid"),
                        (chart::Dash::Dashed, "Dashed"),
                        (chart::Dash::Dotted, "Dotted"),
                    ] {
                        if ui.selectable_label(d == dash, name).clicked() && d != dash {
                            pick = Some(Ok(d));
                        }
                    }
                    ui::menu_sep(ui);
                    ui::menu_eyebrow(ui, "Points");
                }
                // A line's unshaped points are circles, so it lists Circle once;
                // a scatter's take the chart's shape.
                let shapes: &[(Option<PointShape>, &str)] = if lined {
                    &[
                        (None, "Circle"),
                        (Some(PointShape::Square), "Square"),
                        (Some(PointShape::Diamond), "Diamond"),
                        (Some(PointShape::Triangle), "Triangle"),
                    ]
                } else {
                    &[
                        (None, "Chart's shape"),
                        (Some(PointShape::Circle), "Circle"),
                        (Some(PointShape::Square), "Square"),
                        (Some(PointShape::Diamond), "Diamond"),
                        (Some(PointShape::Triangle), "Triangle"),
                    ]
                };
                let point = match point {
                    Some(PointShape::Circle) if lined => None,
                    p => p,
                };
                for (p, name) in shapes {
                    let on = *p == point;
                    if ui.selectable_label(on, *name).clicked() && !on {
                        pick = Some(Err(*p));
                    }
                }
            });
        if let Some(pick) = pick {
            let mut next = chart.clone();
            if !next.series.iter().any(|s| s.column == col) {
                next = chart::with_series_fill(&next, col, None);
            }
            let s = next.series.iter_mut().find(|s| s.column == col);
            let label = match (pick, s) {
                (Ok(d), Some(s)) => {
                    s.dash = d;
                    "Series dash"
                }
                (Err(p), Some(s)) => {
                    s.point = p;
                    "Series point shape"
                }
                (_, None) => return,
            };
            self.chart_commit(id, label, next);
        }
    }

    /// Marks' rows for the kind, then *Colour below zero* and the stroke;
    /// `own` keeps the bar shape and order and a pie's slice order and grouping,
    /// which a chart style never holds.
    fn chart_mark_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart, own: bool) {
        match chart.kind {
            ChartKind::Radar => {
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Radar grid",
                    &[
                        (chart::RadarGrid::Polygon, "Polygon"),
                        (chart::RadarGrid::Circle, "Circle"),
                    ],
                    chart.options.radar.grid,
                    |c, v| c.options.radar.grid = v,
                );
                let spokes = chart.options.radar.spokes;
                self.chart_switch(ui, id, chart, "Spokes", spokes, |c, on| {
                    c.options.radar.spokes = on;
                });
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Start",
                        "Radar start angle",
                        Scrub::whole(1.0).range(-360.0..=360.0),
                        0,
                        |c| c.options.radar.start_angle,
                        |c, v| c.options.radar.start_angle = v.clamp(-360.0, 360.0),
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Width",
                        "Line width",
                        Scrub::fine(0.1, 1).range(0.0..=40.0),
                        1,
                        |c| c.options.lines.width,
                        |c, v| c.options.lines.width = v.max(0.0),
                    );
                });
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Points",
                    POINT_STYLES,
                    chart.options.lines.points,
                    |_| None,
                    |c, v| c.options.lines.points = v,
                );
                let filled = chart.options.radar.filled;
                self.chart_number_if(
                    ui,
                    if filled {
                        Ok(())
                    } else {
                        Err("Only a filled radar paints its area")
                    },
                    id,
                    chart,
                    ui.available_width(),
                    "Area",
                    "Area opacity",
                    Scrub::whole(0.5).range(0.0..=100.0),
                    0,
                    |c| c.options.lines.area_opacity * 100.0,
                    |c, v| c.options.lines.area_opacity = (v / 100.0).clamp(0.0, 1.0),
                );
            }
            ChartKind::Column | ChartKind::Bar | ChartKind::Waterfall => {
                let b = &chart.options.bars;
                let waterfall = chart.kind == ChartKind::Waterfall;
                let lollipops = !waterfall && b.shape == chart::BarShape::Lollipops;
                // The shape and the fade share a line; a lollipop has no fade.
                let shape = !waterfall && own;
                let full = ui.available_width();
                let half = (full - ui::CARD_COL_GAP) / 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    let w = if shape && !lollipops { half } else { full };
                    if shape {
                        self.chart_bar_shape_row(ui, id, chart, w);
                    }
                    if !lollipops {
                        self.chart_fade_choice(ui, id, chart, w);
                    }
                });
                // The slots a bar or a lollipop takes, either way.
                let bar_gap = if waterfall {
                    Err("A waterfall draws one bar a step")
                } else if lollipops && b.connect {
                    Err("Connected heads share one place")
                } else {
                    Ok(())
                };
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Group gap",
                        "Group gap",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.bars.group_gap,
                        |c, v| c.options.bars.group_gap = v,
                    );
                    app.chart_number_if(
                        ui,
                        bar_gap,
                        id,
                        chart,
                        w,
                        "Bar gap",
                        "Bar gap",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.bars.bar_gap,
                        |c, v| c.options.bars.bar_gap = v,
                    );
                });
                if lollipops {
                    self.chart_lollipop_rows(ui, id, chart);
                } else {
                    // *Round every corner* is a drawn toggle beside the radius; a
                    // floating step rounds every corner already.
                    let toggle = !waterfall;
                    let field = match toggle {
                        true => full - ui::CONTROL_H - ui::CARD_COL_GAP,
                        false => full,
                    };
                    let mut flip = false;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        self.chart_number(
                            ui,
                            id,
                            chart,
                            field,
                            "Radius",
                            "Bar radius",
                            Scrub::whole(0.25).range(0.0..=100.0),
                            0,
                            |c| c.options.bars.radius,
                            |c, v| c.options.bars.radius = v,
                        );
                        if toggle {
                            let all = chart.options.bars.radius_all;
                            let glyph = if all {
                                Glyph::RoundAll
                            } else {
                                Glyph::RoundTop
                            };
                            let (resp, _) = ui::field_button_drawn(
                                ui,
                                egui::Vec2::splat(ui::CONTROL_H),
                                ui::FieldButton::on_if(all),
                                None,
                                |p, r, ink| chart_glyph::paint(p, r, glyph, ink),
                            );
                            flip = resp.on_hover_text("Round every corner").clicked();
                        }
                    });
                    if flip {
                        let all = chart.options.bars.radius_all;
                        self.chart_each(id, chart, "Round every corner", |c| {
                            c.options.bars.radius_all = !all;
                        });
                    }
                    self.chart_fade_to(ui, id, chart);
                }
                // A waterfall runs in table order: its walk is the order.
                if !waterfall && own {
                    self.chart_bar_order_rows(ui, id, chart);
                }
            }
            ChartKind::Line | ChartKind::Area => {
                // A line picks its curve as its Type variant; an area here, every
                // curve the generator draws for it, beside its fade.
                if chart.kind == ChartKind::Area {
                    let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        self.chart_drawn_of(
                            ui,
                            id,
                            chart,
                            half,
                            "Curve",
                            &[
                                (Curve::Straight, Glyph::Straight, "Straight"),
                                (Curve::Smooth, Glyph::Smooth, "Smooth"),
                                (Curve::Step, Glyph::Step, "Step"),
                            ],
                            chart.options.lines.curve,
                            |_| None,
                            |c, v| c.options.lines.curve = v,
                        );
                        self.chart_fade_choice(ui, id, chart, half);
                    });
                    self.chart_fade_to(ui, id, chart);
                }
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Width",
                        "Line width",
                        Scrub::fine(0.1, 1).range(0.0..=40.0),
                        1,
                        |c| c.options.lines.width,
                        |c, v| c.options.lines.width = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Points",
                        "Point size",
                        Scrub::whole(0.25).range(0.0..=100.0),
                        0,
                        |c| c.options.lines.point_size,
                        |c, v| c.options.lines.point_size = v,
                    );
                });
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Points",
                    POINT_STYLES,
                    chart.options.lines.points,
                    |_| None,
                    |c, v| c.options.lines.points = v,
                );
                if chart.kind == ChartKind::Area {
                    self.chart_number(
                        ui,
                        id,
                        chart,
                        ui.available_width(),
                        "Opacity",
                        "Area opacity",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.lines.area_opacity * 100.0,
                        |c, v| c.options.lines.area_opacity = v / 100.0,
                    );
                }
                let gaps = chart.options.lines.connect_gaps;
                self.chart_switch(ui, id, chart, "Connect gaps", gaps, |c, on| {
                    c.options.lines.connect_gaps = on;
                });
            }
            ChartKind::Pie => {
                let donut = match chart.options.slices.donut {
                    true => Ok(()),
                    false => Err("Only a donut has a hole"),
                };
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number_if(
                        ui,
                        donut,
                        id,
                        chart,
                        w,
                        "Hole",
                        "Donut hole",
                        Scrub::whole(0.5).range(0.0..=95.0),
                        0,
                        |c| c.options.slices.hole,
                        |c, v| c.options.slices.hole = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Pad",
                        "Slice gap",
                        Scrub::fine(0.1, 1).range(0.0..=45.0),
                        1,
                        |c| c.options.slices.pad_angle,
                        |c, v| c.options.slices.pad_angle = v,
                    );
                });
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Radius",
                        "Slice radius",
                        Scrub::whole(0.25).range(0.0..=100.0),
                        0,
                        |c| c.options.slices.radius,
                        |c, v| c.options.slices.radius = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Start",
                        "Start angle",
                        Scrub::whole(1.0).range(-360.0..=360.0),
                        0,
                        |c| c.options.slices.start_angle,
                        |c, v| c.options.slices.start_angle = v,
                    );
                });
                if own {
                    self.chart_slice_own_rows(ui, id, chart);
                }
                if self
                    .chart_card
                    .as_ref()
                    .is_some_and(|c| c.id == id && c.track)
                {
                    self.chart_slot_row(ui, id, chart, ChartColour::Track, "Track colour");
                }
            }
            ChartKind::Scatter => {
                let bubbles = match chart.mapping.size {
                    Some(_) => Ok(()),
                    None => Err("Only bubbles use it: their points take a size column"),
                };
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Size",
                        "Point size",
                        Scrub::whole(0.25).range(0.0..=200.0),
                        0,
                        |c| c.options.points.size,
                        |c, v| c.options.points.size = v,
                    );
                    app.chart_number_if(
                        ui,
                        bubbles,
                        id,
                        chart,
                        w,
                        "Largest",
                        "Largest bubble",
                        Scrub::whole(0.5).range(0.0..=400.0),
                        0,
                        |c| c.options.points.max_size,
                        |c, v| c.options.points.max_size = v,
                    );
                });
                self.chart_number(
                    ui,
                    id,
                    chart,
                    ui.available_width(),
                    "Opacity",
                    "Point opacity",
                    Scrub::whole(0.5).range(0.0..=100.0),
                    0,
                    |c| c.options.points.opacity * 100.0,
                    |c, v| c.options.points.opacity = v / 100.0,
                );
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Point shape",
                    POINT_SHAPES,
                    chart.options.points.shape,
                    |_| None,
                    |c, v| c.options.points.shape = v,
                );
            }
            ChartKind::Sankey => {
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Width",
                        "Node width",
                        Scrub::whole(0.25).range(1.0..=200.0),
                        0,
                        |c| c.options.flows.node_width,
                        |c, v| c.options.flows.node_width = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Gap",
                        "Node gap",
                        Scrub::whole(0.25).range(0.0..=200.0),
                        0,
                        |c| c.options.flows.node_gap,
                        |c, v| c.options.flows.node_gap = v,
                    );
                });
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Radius",
                        "Node radius",
                        Scrub::whole(0.25).range(0.0..=100.0),
                        0,
                        |c| c.options.flows.node_radius,
                        |c, v| c.options.flows.node_radius = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Opacity",
                        "Flow opacity",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.flows.opacity * 100.0,
                        |c, v| c.options.flows.opacity = v / 100.0,
                    );
                });
                self.chart_menu_of(
                    ui,
                    id,
                    chart,
                    "chart-flow-align",
                    "Alignment",
                    &[
                        (FlowAlign::Justify, "Justify"),
                        (FlowAlign::Left, "Left"),
                        (FlowAlign::Right, "Right"),
                        (FlowAlign::Centre, "Centre"),
                    ],
                    chart.options.flows.align,
                    |c, v| c.options.flows.align = v,
                );
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Node order",
                    &[(true, "Automatic"), (false, "Table order")],
                    chart.options.flows.relax,
                    |c, v| c.options.flows.relax = v,
                );
                self.chart_menu_of(
                    ui,
                    id,
                    chart,
                    "chart-flow-colour",
                    "Flow colour",
                    &[
                        (FlowColour::Source, "Source"),
                        (FlowColour::Target, "Target"),
                        (FlowColour::Gradient, "Gradient"),
                        (FlowColour::Neutral, "Neutral"),
                    ],
                    chart.options.flows.colour,
                    |c, v| c.options.flows.colour = v,
                );
                if chart.options.flows.colour == FlowColour::Neutral {
                    self.chart_slot_row(ui, id, chart, ChartColour::Neutral, "Neutral colour");
                }
            }
        }
        // One colour for values under the baseline; a 100% chart's are shares.
        if matches!(
            chart.kind,
            ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area
        ) {
            let percent = match chart.kind {
                ChartKind::Area => chart.options.lines.area_stacking == chart::Stacking::Percent,
                ChartKind::Line => false,
                _ => chart.options.bars.stacking == chart::Stacking::Percent,
            };
            let live = if percent {
                Err("A 100% chart draws shares, none below zero")
            } else {
                Ok(())
            };
            let on = chart.options.below_zero.is_some();
            self.chart_switch_if(ui, live, id, chart, "Colour below zero", on, |c, on| {
                c.options.below_zero = on.then(|| Brush::Solid(chart::ALERT_RED).into());
            });
            // Its own colour only: unset is the switch off, so no reset.
            if on && live.is_ok() {
                let swatch = colour_of(&self.session.doc, id, chart, ChartColour::BelowZero)
                    .map_or(ui::Swatch::Mixed, |c| {
                        ui::Swatch::Solid(ui::color_to_egui(c))
                    });
                let w = ui.available_width();
                self.chart_colour_row(
                    ui,
                    id,
                    ChartColour::BelowZero,
                    w,
                    swatch,
                    "Below zero",
                    true,
                    None,
                );
            }
        }
        // The marks' stroke: on a solid mark (a separator, in the background
        // unless set) or over a tint of it (an outline, in the mark's colour).
        let stroke = &chart.options.stroke;
        ui::labelled(ui, "Stroke", |ui| {
            let full = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    full - CHART_SIDE_FIELD_W - ui::CARD_COL_GAP,
                    "Mark stroke",
                    &[
                        (chart::StrokeStyle::Solid, Glyph::StrokeSolid, "Solid"),
                        (chart::StrokeStyle::Outline, Glyph::StrokeOutline, "Outline"),
                    ],
                    stroke.style,
                    |_| None,
                    |c, v| c.options.stroke.style = v,
                );
                self.chart_number(
                    ui,
                    id,
                    chart,
                    CHART_SIDE_FIELD_W,
                    "Width",
                    "Mark stroke width",
                    Scrub::fine(0.1, 1).range(0.0..=20.0),
                    1,
                    |c| c.options.stroke.width,
                    |c, v| c.options.stroke.width = v.max(0.0),
                );
            });
            let swatch = colour_of(&self.session.doc, id, chart, ChartColour::Stroke)
                .map_or(ui::Swatch::Mixed, |c| {
                    ui::Swatch::Solid(ui::color_to_egui(c))
                });
            // Unset, the stroke is the background's or each mark's own.
            let set = stroke.colour.is_some();
            let chip = match (set, stroke.style) {
                (true, _) => None,
                (false, chart::StrokeStyle::Solid) => Some((
                    "Background",
                    "The background's colour; pick a colour to set it",
                )),
                (false, chart::StrokeStyle::Outline) => {
                    Some(("Series", "Each mark's own colour; pick a colour to set it"))
                }
            };
            let reset = self.chart_restorable_row(
                ui,
                id,
                ChartColour::Stroke,
                swatch,
                "Colour",
                chip,
                set,
                (
                    "Reset to the default stroke colour",
                    "Already the default stroke colour",
                ),
            );
            if reset {
                self.chart_each(id, chart, "Mark stroke colour", |c| {
                    c.options.stroke.colour = None;
                });
            }
        });
    }

    /// A full-width [`Self::chart_colour_row`] with the restore button beside
    /// it, always there and live only while the colour is `set`, as Settings'
    /// colours have it; `tips` is the button's live and dead tip.
    /// True when the button was pressed.
    #[allow(clippy::too_many_arguments)]
    fn chart_restorable_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: ChartColour,
        swatch: ui::Swatch,
        name: &str,
        detail: Option<(&str, &str)>,
        set: bool,
        tips: (&str, &str),
    ) -> bool {
        let full = ui.available_width();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let w = full - ui::CONTROL_H - ui::CARD_COL_GAP;
            self.chart_colour_row(ui, id, slot, w, swatch, name, true, detail);
            restore_button(ui, set, tips)
        })
        .inner
    }

    /// *Flatten chart*: each chart keeps its parts and drops its description, one
    /// undo step (`chart::flatten_ops`).
    pub(crate) fn flatten_charts(&mut self, ids: &[NodeId]) {
        let each: Vec<Vec<Operation>> = ids
            .iter()
            .filter_map(|id| chart::flatten_ops(&self.session.doc, *id))
            .collect();
        let n = each.len();
        if n == 0 {
            return;
        }
        let ops: Vec<Operation> = each.into_iter().flatten().collect();
        self.session.name_step("Flatten chart", icon::STACK_SIMPLE);
        if self.commit_edit(Transaction(ops)) {
            self.session.info(match n {
                1 => "Flattened the chart; its shapes are layers now".to_string(),
                n => format!("Flattened {n} charts; their shapes are layers now"),
            });
        }
    }
}

/// Series `col` shown or hidden: a shown column not yet mapped joins the
/// series; a hidden one keeps its place and its colour.
fn show_series(chart: &mut Chart, col: chart::ColumnId, on: bool) {
    if on && !chart.mapping.series.contains(&col) {
        chart.mapping.series.push(col);
    }
    if let Some(s) = chart.series.iter_mut().find(|s| s.column == col) {
        s.visible = on;
    } else if !on {
        *chart = chart::with_series_fill(chart, col, None);
        if let Some(s) = chart.series.iter_mut().find(|s| s.column == col) {
            s.visible = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::references::{fresh_reference_id, reference_places, reference_takes_a_value};
    use super::*;
    use mastik_core::kurbo::Affine;

    /// A chart on bare canvas, selected, in a headless app.
    fn charted(ctx: &egui::Context, kind: ChartKind) -> (MastikApp, NodeId) {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let id = app.session.ids.mint();
        let page = app.session.doc.first_page();
        let index = app.session.doc.get(page).map_or(0, |n| n.children().len());
        let tx = mastik_core::edit::create_chart(
            id,
            page,
            index,
            Affine::IDENTITY,
            kurbo::Point::new(-4000.0, 0.0),
            kurbo::Point::new(-3520.0, 280.0),
            Some(mastik_core::peniko::Color::WHITE),
            Chart::sample(kind),
        );
        assert!(app.session.commit(tx));
        app.session.selection.set_one(id);
        (app, id)
    }

    fn pass(ctx: &egui::Context, app: &mut MastikApp) {
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1320.0, 820.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
    }

    /// A selected chart shows the Chart card in place of the frame's Container,
    /// Layout grid and Frame templates cards, with a picture in every Style cell
    /// and *Clean* the lit one on a new chart.
    /// flip: `inspector_single` drawing the Container card for a chart → fails at "no Container card".
    #[test]
    fn a_chart_shows_the_chart_card_and_not_the_frames() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        let shown = &app.cards_shown;
        assert!(shown.contains(&"Chart"), "the Chart card: {shown:?}");
        for frame_card in ["Container", "Layout grid", "Frame templates"] {
            assert!(
                !shown.contains(&frame_card),
                "no {frame_card} card: {shown:?}"
            );
        }
        let cache = app
            .chart_card
            .as_ref()
            .expect("the card measured its chart");
        assert_eq!(cache.id, id);
        assert_eq!(
            cache.thumbs.len(),
            Preset::ALL.len(),
            "a picture per Style cell"
        );
        assert!(cache.left_out.is_empty() && cache.refusal.is_none());
        let chart = app.session.doc.get(id).and_then(|n| n.chart()).unwrap();
        assert_eq!(Preset::of(chart.kind, &chart.options), Some(Preset::Clean));
    }

    /// A Style picture keeps its inset each side in a narrow cell, in whole
    /// pixels and its proportions at any scale, and never grows past its own
    /// size in a wide one.
    #[test]
    fn a_style_picture_keeps_its_inset() {
        for ppp in [1.0, 1.5, 2.0] {
            let [w, h] = style_picture_px(46.5, ppp);
            assert!(w as f32 / ppp + 2.0 * STYLE_INSET <= 46.5, "{w} at {ppp}");
            let want = (w as f32 * STYLE_PICTURE.y / STYLE_PICTURE.x).round();
            assert_eq!(h as f32, want, "whole pixels in proportion at {ppp}");
        }
        assert_eq!(style_picture_px(80.0, 1.0), [44, 32]);
    }

    /// A series colour written through the picker's slot reads back from the
    /// slot, and the commit leaves the other series on the palette.
    #[test]
    fn a_series_colour_goes_through_the_pickers_slot() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Line);
        let chart = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap();
        let (first, second) = (chart.mapping.series[0], chart.mapping.series[1]);
        let red = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        let slot = PaintSlot::Chart(ChartColour::Series(second));
        let tx = app.slot_transaction(id, slot, Brush::Solid(red));
        assert!(app.commit_edit(tx));
        assert_eq!(app.slot_brush(id, slot), Some(Brush::Solid(red)));
        let after = app.session.doc.get(id).and_then(|n| n.chart()).unwrap();
        assert_eq!(
            chart::series_fill(after, first),
            chart::series_fill(&chart, first),
            "the other series kept its colour"
        );
    }

    /// `Ctrl+E` on a selected chart flattens it: the frame keeps its parts as
    /// layers and loses its description, in one undo step.
    #[test]
    fn ctrl_e_flattens_a_chart() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Pie);
        let parts = app.session.doc.get(id).map_or(0, |n| n.children().len());
        app.flatten_selection();
        let node = app.session.doc.get(id).expect("the frame stays");
        assert!(node.chart().is_none(), "the description is gone");
        assert_eq!(node.children().len(), parts, "the parts stay");
        app.session.undo();
        assert!(app.session.doc.get(id).and_then(|n| n.chart()).is_some());
    }

    /// Two charts of one kind selected show one Chart card, and an edit through
    /// it writes both in one step, each keeping its own other options.
    /// flip: `chart_tx` skipping `chart_others` → fails at "the second chart took the radius".
    #[test]
    fn a_multi_selection_of_charts_edits_each() {
        let ctx = crate::theme::test_context();
        let (mut app, a) = charted(&ctx, ChartKind::Column);
        let b = app.session.ids.mint();
        let page = app.session.doc.first_page();
        let index = app.session.doc.get(page).map_or(0, |n| n.children().len());
        let mut own = Chart::sample(ChartKind::Column);
        own.options.bars.group_gap = 55.0;
        let tx = mastik_core::edit::create_chart(
            b,
            page,
            index,
            Affine::IDENTITY,
            kurbo::Point::new(-4000.0, 400.0),
            kurbo::Point::new(-3520.0, 680.0),
            Some(mastik_core::peniko::Color::WHITE),
            own,
        );
        assert!(app.session.commit(tx));
        app.session.selection.set_one(a);
        app.session.selection.add(b);
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        assert!(app.cards_shown.contains(&"Chart"), "{:?}", app.cards_shown);
        assert!(!app.cards_shown.contains(&"Container"));
        assert_eq!(app.selected_charts(), Some(vec![a, b]));

        let lead = app
            .session
            .doc
            .get(a)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap();
        let mut next = lead.clone();
        next.options.bars.radius = 9.0;
        app.chart_others = vec![b];
        app.chart_commit(a, "Bar radius", next);
        app.chart_others.clear();
        let chart = |app: &MastikApp, id| {
            app.session
                .doc
                .get(id)
                .and_then(|n| n.chart())
                .cloned()
                .unwrap()
        };
        assert_eq!(chart(&app, a).options.bars.radius, 9.0);
        assert_eq!(
            chart(&app, b).options.bars.radius,
            9.0,
            "the second chart took the radius"
        );
        assert_eq!(
            chart(&app, b).options.bars.group_gap,
            55.0,
            "and kept its own gap"
        );
        app.session.undo();
        assert_eq!(
            chart(&app, b).options.bars.radius,
            lead.options.bars.radius,
            "one step"
        );
    }

    /// *Auto range* turned off starts at the range the data already draws: zero
    /// to a nice step past the largest value, or past the largest stack.
    #[test]
    fn auto_range_off_starts_at_the_datas_extent() {
        let mut chart = Chart::sample(ChartKind::Column);
        let most = chart
            .table
            .rows
            .iter()
            .flat_map(|r| r.iter().filter_map(|c| chart::parse_number(c)))
            .fold(0.0, f64::max);
        let (lo, hi) = auto_extent(&chart, true);
        assert_eq!(lo, 0.0);
        assert!(hi >= most && hi < most * 2.0, "{hi} for {most}");
        chart.options.bars.stacking = Stacking::Stacked;
        let (_, stacked) = auto_extent(&chart, true);
        assert!(stacked > hi, "a stack reaches past one series: {stacked}");
    }

    /// *Auto range* off starts at the extent the chart draws at its size, the
    /// generator's: a chart too short for five value labels ticks fewer and
    /// wider, which a five-tick estimate would not match.
    /// flip: `drawn_extent` answering `auto_extent` → fails at "as drawn".
    #[test]
    fn auto_range_off_reads_the_drawn_extent() {
        let ctx = crate::theme::test_context();
        let (mut app, a) = charted(&ctx, ChartKind::Column);
        assert!(app.session.commit(Transaction(vec![Operation::SetGeometry {
            id: a,
            geometry: mastik_core::GeometryPatch::Size(kurbo::Size::new(480.0, 120.0)),
        }])));
        let chart = chart_at(&app, a);
        let family = mastik_core::typography::TextStyle::default().font_family;
        let drawn = chart::generate(&chart, kurbo::Size::new(480.0, 120.0), &family)
            .unwrap()
            .extents[0]
            .expect("a value axis");
        assert_ne!(drawn, auto_extent(&chart, true), "the fixture: fewer ticks");
        assert_eq!(app.drawn_extent(a, &chart, true), drawn, "as drawn");
    }

    /// The Type section's variants round-trip: each segment written reads back
    /// as itself.
    #[test]
    fn every_variant_reads_back_as_itself() {
        for kind in ChartKind::ALL {
            let chart = Chart::sample(kind);
            let Some((names, _)) = variants(&chart) else {
                continue;
            };
            for i in 0..names.len() {
                let next = with_variant(&chart, i);
                assert_eq!(variants(&next).map(|(_, at)| at), Some(i), "{kind:?} {i}");
            }
        }
    }

    /// One frame of the app, its shapes returned; tall enough that the whole
    /// card is on screen, since a label out of view is not painted.
    fn shapes(ctx: &egui::Context, app: &mut MastikApp) -> Vec<egui::epaint::ClippedShape> {
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1320.0, 4000.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame))
            .shapes
    }

    /// Where a text shape reading `s` is centred among `shapes`.
    fn text_at(shapes: &[egui::epaint::ClippedShape], s: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, s: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == s => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(v) => v.iter().find_map(|x| find(x, s)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| find(&c.shape, s))
    }

    /// A click at `at` in the app's frame of `shapes`: move, press, release.
    fn click(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            vec![],
        ] {
            let mut frame = eframe::Frame::_new_kittest();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1320.0, 4000.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        }
    }

    /// Whether a text shape reading `s` is among `shapes`.
    fn drawn(shapes: &[egui::epaint::ClippedShape], s: &str) -> bool {
        fn find(shape: &egui::Shape, s: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text() == s,
                egui::Shape::Vec(v) => v.iter().any(|x| find(x, s)),
                _ => false,
            }
        }
        shapes.iter().any(|c| find(&c.shape, s))
    }

    /// A colour variable `name` holding `c` in a new mode of the first
    /// collection; returns it and the mode.
    fn colour_var(
        app: &mut MastikApp,
        name: &str,
        c: mastik_core::peniko::Color,
    ) -> (mastik_core::VarId, mastik_core::variable::ModeId) {
        use mastik_core::variable::{Cell, CollectionId, Mode, VarKind, Variable};
        let (mode, var) = (app.session.ids.mint_mode(), app.session.ids.mint_var());
        assert!(app.commit_edit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: name.into(),
                    kind: VarKind::Color,
                    cells: [(mode, Cell::Color(c))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        (var, mode)
    }

    /// Each axis and gridline slot writes its own colour and no other; the
    /// Sankey's neutral and the ring's track are the value axis's and the
    /// value gridlines'.
    /// flip: `with_fill` writing `Axis(false)` to the value axis → fails at "the category axis".
    #[test]
    fn axis_and_gridline_slots_write_their_own_colour() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let red = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        let lit =
            |c: mastik_core::peniko::Color| -> mastik_core::BrushSource { Brush::Solid(c).into() };
        let before = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap();
        let tx = app.slot_transaction(
            id,
            PaintSlot::Chart(ChartColour::Axis(false)),
            Brush::Solid(red),
        );
        assert!(app.commit_edit(tx));
        let o = &app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .unwrap()
            .options;
        assert_eq!(o.category_axis.colour, Some(lit(red)), "the category axis");
        assert_eq!(o.value_axis.colour, before.options.value_axis.colour);
        assert_eq!(
            o.category_axis.grid.colour,
            before.options.category_axis.grid.colour
        );
        let blue = mastik_core::peniko::Color::from_rgb8(0, 0, 255);
        let tx = app.slot_transaction(
            id,
            PaintSlot::Chart(ChartColour::Grid(true)),
            Brush::Solid(blue),
        );
        assert!(app.commit_edit(tx));
        let chart = app.session.doc.get(id).and_then(|n| n.chart()).unwrap();
        assert_eq!(
            chart.options.value_axis.grid.colour,
            Some(lit(blue)),
            "the value gridlines"
        );
        assert_eq!(chart.options.category_axis.colour, Some(lit(red)), "kept");
        assert_eq!(fill_of(chart, ChartColour::Track), Some(lit(blue)));
        assert_eq!(
            fill_of(chart, ChartColour::Neutral),
            Some(chart.axis_colour(true))
        );
    }

    /// The Axes tab offers the open axis's colour and its gridlines' colour while
    /// they show, one axis at a time; a Sankey on Neutral flows offers its
    /// neutral colour, and a progress ring its track's.
    /// flip: `chart_tab_rows` drawing both axes → fails at "one axis at a time".
    #[test]
    fn the_card_offers_axis_gridline_neutral_and_track_colours() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = charted(&ctx, ChartKind::Column);
        app.chart_tab = ChartTab::Axes;
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        // The value axis's rows, its colour shown disabled while it draws no
        // line or ticks; the other axis's rows wait behind the strip.
        for row in ["Value gridline colour", "Value axis colour"] {
            assert!(drawn(&out, row), "{row}");
        }
        assert!(!drawn(&out, "Category axis colour"), "one axis at a time");
        app.chart_value_axis = false;
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        // A band axis draws no gridlines of its own.
        assert!(drawn(&out, "Category axis colour"), "the category axis");
        assert!(
            !drawn(&out, "Category gridline colour"),
            "no category gridlines"
        );
        app.chart_tab = ChartTab::Marks;
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        for row in ["Track colour", "Neutral colour"] {
            assert!(!drawn(&out, row), "no {row}");
        }

        let (mut app, id) = charted(&ctx, ChartKind::Sankey);
        app.chart_tab = ChartTab::Marks;
        let mut chart = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap();
        chart.options.flows.colour = FlowColour::Neutral;
        app.chart_commit(id, "Flow colour", chart);
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "Neutral colour"), "Neutral colour");

        let (mut app, id) = charted(&ctx, ChartKind::Pie);
        app.chart_tab = ChartTab::Marks;
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(
            !drawn(&out, "Track colour"),
            "a pie of several slices has no track"
        );
        let mut chart = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap();
        chart.table.rows.truncate(1);
        chart.table.rows[0][1] = "64".into();
        app.chart_commit(id, "Edit chart data", chart);
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "Track colour"), "a ring's track");
    }

    /// A bound series row names its variable in a capsule beside the series name.
    /// flip: `chart_colour_row` skipping the capsule → fails at "the variable's name".
    #[test]
    fn a_bound_series_row_names_its_variable() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let (var, _) = colour_var(&mut app, "brand/500", mastik_core::peniko::Color::WHITE);
        let col = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .unwrap()
            .mapping
            .series[0];
        let tx = app.chart_bind_tx(id, ChartColour::Series(col), Some(var), None);
        assert!(app.commit_edit(tx));
        assert_eq!(
            app.chart_binding(id, ChartColour::Series(col)).map(|b| b.0),
            Some(var)
        );
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "brand/500"), "the variable's name");
    }

    /// The Style cells redraw when a variable a series is bound to changes value.
    /// flip: `refresh_chart_cache` keying on the description as written, not as
    /// resolved → fails at "redrawn".
    #[test]
    fn style_pictures_follow_a_bound_variables_value() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let (var, mode) = colour_var(&mut app, "brand/500", mastik_core::peniko::Color::WHITE);
        let col = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .unwrap()
            .mapping
            .series[0];
        let tx = app.chart_bind_tx(id, ChartColour::Series(col), Some(var), None);
        assert!(app.commit_edit(tx));
        for _ in 0..3 {
            shapes(&ctx, &mut app);
        }
        let key = |app: &MastikApp| app.chart_card.as_ref().map(|c| c.key);
        let was = key(&app);
        assert!(was.is_some(), "the card measured its chart");
        let red = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        assert!(
            app.commit_edit(Transaction(vec![Operation::SetVariableCell {
                id: var,
                mode,
                cell: mastik_core::variable::Cell::Color(red),
            }]))
        );
        for _ in 0..3 {
            shapes(&ctx, &mut app);
        }
        assert_ne!(key(&app), was, "redrawn");
    }

    /// The card's head picture redraws when a reference is added or a highlight
    /// set, which the canvas draws.
    /// flip: `description_key` leaving out the references → fails at "the
    /// picture draws the reference".
    #[test]
    fn the_head_picture_follows_references_and_highlight() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        let drawn = |app: &MastikApp| app.chart_card.as_ref().unwrap().drawn.clone();
        assert!(drawn(&app).references.is_empty(), "no reference yet");
        let mut next = chart_at(&app, id);
        next.references.push(chart::Reference {
            id: 1,
            ..chart::Reference::default()
        });
        app.chart_commit(id, "Add reference", next.clone());
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        assert_eq!(
            drawn(&app).references.len(),
            1,
            "the picture draws the reference"
        );
        next.highlight.target = chart::Highlighted::Categories(vec!["Apr".into()]);
        app.chart_commit(id, "Highlight", next.clone());
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        assert_eq!(drawn(&app).highlight, next.highlight, "and the highlight");
    }

    /// The head picture is drawn again when fonts land, which can change the
    /// face its labels are set in without changing the chart.
    /// flip: `chart_picture` keyed without `shaped` → fails at "a font landed".
    #[test]
    fn the_head_picture_redraws_when_fonts_land() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let key = |ctx: &egui::Context| {
            ctx.data(|d| d.get_temp::<ui::TileImage>(egui::Id::unique(("chart-picture", id))))
                .expect("the picture drew")
                .key
        };
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        let drawn = key(&ctx);
        pass(&ctx, &mut app);
        assert_eq!(key(&ctx), drawn, "held while nothing changes");
        app.session.fonts_changed();
        for _ in 0..3 {
            pass(&ctx, &mut app);
        }
        assert_ne!(key(&ctx), drawn, "a font landed");
    }

    /// *Add reference* takes the smallest id the chart holds none under, so an
    /// id at `u32::MAX` neither overflows nor repeats.
    /// flip: `fresh_reference_id` as one past the greatest → fails (overflow).
    #[test]
    fn a_new_reference_takes_a_free_id() {
        let mut c = Chart::sample(ChartKind::Column);
        for id in [u32::MAX - 1, u32::MAX, 1] {
            c.references.push(chart::Reference {
                id,
                ..chart::Reference::default()
            });
        }
        let next = fresh_reference_id(&c);
        assert!(
            !c.references.iter().any(|r| r.id == next),
            "a free id: {next}"
        );
        assert_eq!(next, 2);
    }

    /// A reference standing where its chart no longer offers (a scatter's
    /// category-axis number after a switch to columns) is listed and lit as
    /// not drawn, and its Value field is not live.
    /// flip: `reference_places` lighting row 0 for a place it lacks → fails at
    /// "lit as not drawn".
    #[test]
    fn a_reference_off_its_charts_places_reads_not_drawn() {
        let mut c = Chart::sample(ChartKind::Column);
        let r = chart::Reference {
            id: 1,
            axis: chart::RefAxis::Category,
            at: chart::At::Value(3.0),
            ..chart::Reference::default()
        };
        let (options, lit) = reference_places(&c, &r, &r.at);
        assert_eq!(options[lit].1, "3 (not drawn)", "lit as not drawn");
        assert!(!reference_takes_a_value(&c, &r), "no live Value field");
        c.kind = ChartKind::Scatter;
        let (options, lit) = reference_places(&c, &r, &r.at);
        assert_eq!(options[lit].1, "Value", "a scatter's X takes it");
    }

    /// *Totals at* lists a repeated category once, and a total the data no
    /// longer names, so it can be turned off.
    /// flip: `totals_listed` without the stale totals → fails at "Q4 listed".
    #[test]
    fn totals_at_lists_each_category_once_and_stale_totals() {
        let mut w = Chart::sample(ChartKind::Waterfall);
        let c = w
            .mapping
            .category
            .and_then(|c| w.table.index_of(c))
            .unwrap();
        let first = w.table.rows[0][c].clone();
        w.table.rows[1][c] = first.clone();
        w.options.waterfall.totals = vec!["Q4".into()];
        let listed = totals_listed(&w);
        assert_eq!(
            listed.iter().filter(|n| **n == first).count(),
            1,
            "{first} once"
        );
        assert!(listed.contains(&"Q4".to_string()), "Q4 listed");
    }

    /// Two column charts, both selected, the first `a`.
    fn two_charts(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let (mut app, a) = charted(ctx, ChartKind::Column);
        let b = app.session.ids.mint();
        let page = app.session.doc.first_page();
        let index = app.session.doc.get(page).map_or(0, |n| n.children().len());
        let tx = mastik_core::edit::create_chart(
            b,
            page,
            index,
            Affine::IDENTITY,
            kurbo::Point::new(-4000.0, 400.0),
            kurbo::Point::new(-3520.0, 680.0),
            Some(mastik_core::peniko::Color::WHITE),
            Chart::sample(ChartKind::Column),
        );
        assert!(app.session.commit(tx));
        app.session.selection.set_one(a);
        app.session.selection.add(b);
        (app, a, b)
    }

    fn chart_at(app: &MastikApp, id: NodeId) -> Chart {
        app.session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .cloned()
            .unwrap()
    }

    /// A chart-wide colour picked over two selected charts writes both, a
    /// series colour only the chart the card shows.
    /// flip: `chart_slot_targets` answering only `id` → fails at "the second chart took the gridlines".
    #[test]
    fn a_chart_colour_over_two_charts_writes_both() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_charts(&ctx);
        let red = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        let slot = PaintSlot::Chart(ChartColour::Grid(true));
        let tx = app.slot_transaction(a, slot, Brush::Solid(red));
        assert!(app.commit_edit(tx));
        let lit: mastik_core::BrushSource = Brush::Solid(red).into();
        assert_eq!(
            chart_at(&app, a).options.value_axis.grid.colour,
            Some(lit.clone())
        );
        assert_eq!(
            chart_at(&app, b).options.value_axis.grid.colour,
            Some(lit.clone()),
            "the second chart took the gridlines"
        );
        let col = chart_at(&app, a).mapping.series[0];
        let before = chart::series_fill(&chart_at(&app, b), col);
        let tx = app.slot_transaction(
            a,
            PaintSlot::Chart(ChartColour::Series(col)),
            Brush::Solid(red),
        );
        assert!(app.commit_edit(tx));
        assert_eq!(chart::series_fill(&chart_at(&app, a), col), Some(lit));
        assert_eq!(
            chart::series_fill(&chart_at(&app, b), col),
            before,
            "a series colour stays the first chart's"
        );
    }

    /// Picking the lit segment over two charts that disagree writes the other
    /// chart, in one step.
    /// flip: `chart_each` returning when the first chart is unchanged → fails at
    /// "the second chart stacks".
    #[test]
    fn picking_the_lit_segment_brings_the_others_to_it() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_charts(&ctx);
        let mut stacked = chart_at(&app, a);
        stacked.options.bars.stacking = Stacking::Stacked;
        app.chart_commit(a, "Chart type", stacked.clone());
        assert_eq!(chart_at(&app, b).options.bars.stacking, Stacking::Apart);
        app.chart_others = vec![b];
        app.chart_pick(a, &stacked, "Chart type", 1, |c, i| {
            *c = with_variant(c, i);
        });
        app.chart_others.clear();
        assert_eq!(
            chart_at(&app, b).options.bars.stacking,
            Stacking::Stacked,
            "the second chart stacks"
        );
        assert_eq!(chart_at(&app, a).options.bars.stacking, Stacking::Stacked);
        app.session.undo();
        assert_eq!(
            chart_at(&app, b).options.bars.stacking,
            Stacking::Apart,
            "one step"
        );
        assert_eq!(chart_at(&app, a).options.bars.stacking, Stacking::Stacked);
    }

    /// Over two charts each takes an edit on its own description: *Auto range*
    /// off at its own extent, a *Min* keeping its own *Max*, and a preset whole.
    /// flip: `chart_each_tx` writing the others the first chart's options diff
    /// (`Options::carried`) → fails at "B's own extent".
    #[test]
    fn several_charts_each_take_an_edit_on_their_own() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_charts(&ctx);
        let mut big = chart_at(&app, b);
        for row in &mut big.table.rows {
            for cell in row.iter_mut().skip(1) {
                *cell = format!("{}00", cell);
            }
        }
        big.options.stroke.width = chart::OUTLINE_WIDTH;
        app.chart_commit(b, "Edit chart data", big);
        app.chart_others = vec![b];
        let first = chart_at(&app, a);
        app.chart_each(a, &first, "Auto range", |c| {
            c.options.value_axis.range = Some(auto_extent(c, true));
        });
        let own = auto_extent(&chart_at(&app, b), true);
        assert_ne!(own, auto_extent(&chart_at(&app, a), true), "fixture");
        assert_eq!(
            chart_at(&app, b).options.value_axis.range,
            Some(own),
            "B's own extent"
        );
        let first = chart_at(&app, a);
        app.chart_each(a, &first, "Axis minimum", |c| {
            if let Some(r) = c.options.value_axis.range.as_mut().filter(|r| 1.0 < r.1) {
                r.0 = 1.0;
            }
        });
        assert_eq!(
            chart_at(&app, b).options.value_axis.range,
            Some((1.0, own.1)),
            "B keeps its maximum"
        );
        let lit = |c: Chart| Preset::of(c.kind, &c.options);
        assert_ne!(
            lit(chart_at(&app, a)),
            lit(chart_at(&app, b)),
            "fixture: the two at different styles"
        );
        let first = chart_at(&app, a);
        app.chart_each(a, &first, "Chart style", |c| {
            c.options = Preset::Bold.apply(c.kind, &c.options);
        });
        app.chart_others.clear();
        for id in [a, b] {
            assert_eq!(lit(chart_at(&app, id)), Some(Preset::Bold));
        }
    }

    /// A bound colour's `%` changed over two charts keeps each chart's own
    /// variable and leaves a chart holding a colour of its own alone.
    /// flip: `rebind_alpha_tx` writing through `chart_bind_tx` with the first
    /// chart's variable → fails at "B keeps its own colour".
    #[test]
    fn a_bound_colours_percent_keeps_each_charts_own() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_charts(&ctx);
        let (var, _) = colour_var(&mut app, "grid", mastik_core::peniko::Color::WHITE);
        let slot = ChartColour::Grid(true);
        let tx = app.chart_bind_tx(a, slot, Some(var), Some(1.0));
        assert!(app.commit_edit(tx));
        let red = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        let literal = with_colour(&chart_at(&app, b), slot, red);
        app.chart_commit(b, "Chart gridline colour", literal);
        let tx = app.rebind_alpha_tx(a, PaintSlot::Chart(slot), 0.5);
        assert!(app.commit_edit(tx));
        assert_eq!(app.chart_binding(a, slot), Some((var, 0.5)));
        assert_eq!(
            fill_of(&chart_at(&app, b), slot),
            Some(Brush::Solid(red).into()),
            "B keeps its own colour"
        );
    }

    /// Controls a chart does not draw stay on the card, dimmed under their
    /// reason: a scatter's value labels; a band axis's gridlines say why and
    /// show no colour row, even when the model holds them on.
    /// flip: `chart_labels_tab` leaving out the scatter's note → fails at its text.
    #[test]
    fn options_a_chart_does_not_draw_say_so() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = charted(&ctx, ChartKind::Scatter);
        app.chart_tab = ChartTab::Labels;
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "A scatter draws no value labels"));
        assert!(drawn(&out, "FORMAT"), "the rows stay");

        let (mut app, id) = charted(&ctx, ChartKind::Area);
        app.chart_tab = ChartTab::Axes;
        app.chart_value_axis = false;
        let mut chart = chart_at(&app, id);
        chart.options.category_axis.grid.show = true;
        app.chart_commit(id, "Category gridlines", chart);
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(
            drawn(
                &out,
                "Only a scatter's X axis and a radar's spokes draw category gridlines"
            ),
            "the reason"
        );
        assert!(!drawn(&out, "Category gridline colour"), "no rows under it");
    }

    /// A Bar waterfall's value axis runs across, as a bar chart's does.
    /// flip: `axis_upright` keying on the bar kind only → fails at "across".
    #[test]
    fn a_bar_waterfalls_value_axis_runs_across() {
        let mut w = Chart::sample(ChartKind::Waterfall);
        assert!(axis_upright(&w, true), "a column waterfall's runs up");
        w.options.waterfall.horizontal = true;
        assert!(!axis_upright(&w, true), "across");
        assert!(axis_upright(&w, false), "its categories run up");
        assert!(!axis_upright(&Chart::sample(ChartKind::Bar), true));
    }

    /// How the text `s` is drawn: its opacity and colours, or `None` undrawn.
    fn text_look(
        shapes: &[egui::epaint::ClippedShape],
        s: &str,
    ) -> Option<(u32, egui::Color32, Option<egui::Color32>)> {
        fn find(
            shape: &egui::Shape,
            s: &str,
        ) -> Option<(u32, egui::Color32, Option<egui::Color32>)> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == s => Some((
                    t.opacity_factor.to_bits(),
                    t.fallback_color,
                    t.override_text_color,
                )),
                egui::Shape::Vec(v) => v.iter().find_map(|x| find(x, s)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| find(&c.shape, s))
    }

    /// A radar's Axes rows it never draws are disabled: the axis title here;
    /// the category axis's gridlines follow Marks' *Spokes*, and stay while
    /// the category axis is hidden, since the spokes still draw.
    /// flip: `chart_axis_rows` leaving the title live on a radar → fails at
    /// "the title disabled"; `spokes` ignoring `radar.spokes` → fails at "no
    /// spoke colour".
    #[test]
    fn a_radars_axes_offer_what_it_draws() {
        let ctx = crate::theme::test_context();
        // Each chart's value axis titled alike, so only the row's state differs.
        let look = |kind: ChartKind| {
            let (mut app, id) = charted(&ctx, kind);
            let mut chart = chart_at(&app, id);
            chart.options.value_axis.title = "Count".into();
            app.chart_commit(id, "Axis title", chart);
            app.chart_tab = ChartTab::Axes;
            app.chart_value_axis = true;
            // Past the inspector's fade-in, so both are drawn at rest.
            let mut out = Vec::new();
            for _ in 0..40 {
                out = shapes(&ctx, &mut app);
            }
            text_look(&out, "Count").expect("a title row")
        };
        assert_ne!(
            look(ChartKind::Radar),
            look(ChartKind::Line),
            "the title disabled"
        );
        let (mut app, id) = charted(&ctx, ChartKind::Radar);
        app.chart_tab = ChartTab::Axes;
        app.chart_value_axis = false;
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(
            drawn(&out, "Category gridline colour"),
            "the spokes' colour"
        );
        let mut chart = chart_at(&app, id);
        chart.options.category_axis.show = false;
        app.chart_commit(id, "Show category axis", chart.clone());
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(
            drawn(&out, "Category gridline colour"),
            "styled with the axis hidden"
        );
        chart.options.radar.spokes = false;
        app.chart_commit(id, "Spokes", chart);
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(!drawn(&out, "Category gridline colour"), "no spoke colour");
    }

    /// A right-click on a bar names its category and series for *Highlight
    /// ‹name›*, and the row highlights that category as one step.
    /// flip: `mark_names` reading the bar's category from table order under an
    /// order → fails at "the bar under the pointer".
    #[test]
    fn a_mark_under_the_pointer_is_highlighted_by_name() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let mut chart = chart_at(&app, id);
        chart.options.bars.order = chart::Order::Descending;
        app.chart_commit(id, "Bar order", chart);
        pass(&ctx, &mut app);
        let chart = chart_at(&app, id);
        let first = chart.mapping.series[0];
        // The first bar drawn is June's, the largest.
        let bar = chart
            .parts
            .iter()
            .find(|(k, _)| k.role == chart::PartRole::Bar && k.series == first.0 && k.index == 0)
            .map(|(_, n)| *n)
            .expect("a bar");
        let at = app
            .session
            .resolved
            .world_bounds(bar)
            .expect("drawn")
            .center();
        let (cat, series) = mark_names(&app, id, at);
        assert_eq!(cat.as_deref(), Some("Jun"), "the bar under the pointer");
        assert_eq!(series.as_deref(), Some("Revenue"));
        app.perform_menu_item(
            &ctx,
            crate::menu::Item::HighlightCategory,
            crate::menu::Target::Layer {
                id,
                door: crate::menu::Door::Canvas,
            },
            Some(at),
        );
        assert_eq!(
            chart_at(&app, id).highlight.target,
            chart::Highlighted::Categories(vec!["Jun".into()])
        );
        let step = app.session.history.done().last().unwrap();
        assert_eq!(step.note.label, "Highlight");
    }

    /// A double-click on a reference line opens its popover on the card, not
    /// the data window.
    /// flip: `chart_reference_row` ignoring `open_reference` → fails at "the
    /// popover is open".
    #[test]
    fn a_double_clicked_reference_opens_its_popover() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let mut chart = chart_at(&app, id);
        chart.references.push(chart::Reference {
            id: 1,
            at: chart::At::Value(50.0),
            dash: chart::Dash::Solid,
            ..chart::Reference::default()
        });
        app.chart_commit(id, "Add reference", chart);
        pass(&ctx, &mut app);
        let line = chart_at(&app, id)
            .parts
            .iter()
            .find(|(k, _)| k.role == chart::PartRole::Reference)
            .map(|(_, n)| *n)
            .expect("the line is drawn");
        let at = app
            .session
            .resolved
            .world_bounds(line)
            .expect("drawn")
            .center();
        app.double_click_pick(Some(id), at);
        assert_eq!(app.open_reference, Some((id, 1)), "the reference is named");
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert_eq!(
            app.open_reference,
            Some((id, 1)),
            "still open after drawing"
        );
        assert!(drawn(&out, "Take into the range"), "the popover is open");
    }

    /// The reference popover's ×, on the Line / Band strip's row, closes it.
    /// flip: `chart_reference_card` ignoring the popover's answer → fails at "the × closes it".
    #[test]
    fn a_reference_popover_closes_by_its_x() {
        fn glyphs_at(shapes: &[egui::epaint::ClippedShape], s: &str) -> Vec<egui::Pos2> {
            fn find(shape: &egui::Shape, s: &str, out: &mut Vec<egui::Pos2>) {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == s => {
                        out.push(t.pos + t.galley.rect.center().to_vec2());
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|x| find(x, s, out)),
                    _ => {}
                }
            }
            let mut out = Vec::new();
            shapes.iter().for_each(|c| find(&c.shape, s, &mut out));
            out
        }
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let mut chart = chart_at(&app, id);
        chart.references.push(chart::Reference {
            id: 1,
            at: chart::At::Value(50.0),
            ..chart::Reference::default()
        });
        app.chart_commit(id, "Add reference", chart);
        app.chart_tab = ChartTab::References;
        app.open_reference = Some((id, 1));
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        let band = text_at(&out, "Band").expect("the kind strip is drawn");
        let x = glyphs_at(&out, crate::theme::icon::X)
            .into_iter()
            .find(|p| p.x > band.x && (p.y - band.y).abs() < 4.0)
            .expect("a × beside the strip");
        click(&ctx, &mut app, x);
        assert_eq!(app.open_reference, None, "the × closes it");
    }

    /// A lollipop's head, a waterfall's step and a radar's line each name what
    /// the card's Highlight dropdown offers for that kind.
    /// flip: `mark_names` without its waterfall arm → fails at "a waterfall step".
    #[test]
    fn every_kind_names_its_marks_for_a_highlight() {
        let ctx = crate::theme::test_context();
        let world_of = |app: &MastikApp, id: NodeId, role: chart::PartRole| {
            let chart = chart_at(app, id);
            let n = chart
                .parts
                .iter()
                .find(|(k, _)| k.role == role && k.index == 0)
                .map(|(_, n)| *n)
                .unwrap_or_else(|| panic!("{role:?} drawn"));
            app.session
                .resolved
                .world_bounds(n)
                .expect("drawn")
                .center()
        };
        let first_category = |app: &MastikApp, id: NodeId| {
            let c = chart_at(app, id);
            let col = c.table.index_of(c.mapping.category.unwrap()).unwrap();
            c.table.rows[0][col].trim().to_string()
        };

        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let mut chart = chart_at(&app, id);
        chart.options.bars.shape = chart::BarShape::Lollipops;
        app.chart_commit(id, "Bar shape", chart);
        pass(&ctx, &mut app);
        let at = world_of(&app, id, chart::PartRole::Head);
        let (cat, _) = mark_names(&app, id, at);
        assert_eq!(cat, Some(first_category(&app, id)), "a lollipop's head");

        let (mut app, id) = charted(&ctx, ChartKind::Waterfall);
        pass(&ctx, &mut app);
        let at = world_of(&app, id, chart::PartRole::Bar);
        let (cat, series) = mark_names(&app, id, at);
        assert_eq!(cat, Some(first_category(&app, id)), "a waterfall step");
        assert_eq!(series, None);

        let (mut app, id) = charted(&ctx, ChartKind::Radar);
        pass(&ctx, &mut app);
        let at = world_of(&app, id, chart::PartRole::Line);
        let (_, series) = mark_names(&app, id, at);
        assert!(series.is_some(), "a radar's line names its series");
    }

    /// Marks offers the chart's spacing, order, stroke and ground, and Labels
    /// its totals and role rows, a column chart keeping *Label line ends*
    /// shown, disabled, and *Stack totals* disabled until its bars stack.
    /// flip: `chart_plot_rows` leaving out the spacing line → fails at "padding";
    /// the *Label line ends* row given `Ok(())` → fails at "line ends disabled".
    #[test]
    fn the_card_offers_the_rows_the_model_has() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = charted(&ctx, ChartKind::Column);
        app.chart_tab = ChartTab::Marks;
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "Pad"), "padding");
        for row in [
            "Gap",
            "BAR ORDER",
            "STROKE",
            "GROUND",
            "Background",
            "Plot background",
        ] {
            assert!(drawn(&out, row), "{row}");
        }
        app.chart_tab = ChartTab::Labels;
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        for row in ["Stack totals", "Label line ends", "BY ROLE", "Axis titles"] {
            assert!(drawn(&out, row), "{row}");
        }
        // Disabled is told by the row's look against the same row live, each
        // past the inspector's fade-in so both are drawn at rest.
        let at_rest = |app: &mut MastikApp| {
            let mut out = Vec::new();
            for _ in 0..40 {
                out = shapes(&ctx, app);
            }
            out
        };
        let out = at_rest(&mut app);
        let ends = text_look(&out, "Label line ends");
        let totals = text_look(&out, "Stack totals");
        let (mut line, _) = charted(&ctx, ChartKind::Line);
        line.chart_tab = ChartTab::Labels;
        let live_ends = text_look(&at_rest(&mut line), "Label line ends");
        assert!(live_ends.is_some(), "the fixture: a line chart's row");
        assert_ne!(ends, live_ends, "line ends disabled");
        let id = app.session.selection.ids()[0];
        let mut stacked = chart_at(&app, id);
        stacked.options.bars.stacking = chart::Stacking::Stacked;
        app.chart_commit(id, "Stack", stacked);
        let live_totals = text_look(&at_rest(&mut app), "Stack totals");
        assert_ne!(totals, live_totals, "totals disabled");
    }

    /// The chart frame's background as one solid colour, for a test.
    fn background(app: &MastikApp, id: NodeId) -> Option<mastik_core::peniko::Color> {
        own_solid(&app.session.doc, id).map(|(_, c)| c)
    }

    /// Picks theme `theme` as the picture's corner cell does.
    fn pick_theme(ctx: &egui::Context, app: &mut MastikApp, theme: chart::Theme) {
        pass(ctx, app);
        let id = app.session.selection.ids()[0];
        let chart = chart_at(app, id);
        app.chart_set_theme(id, &chart, theme);
    }

    /// The theme's *Dark* turns the chart dark as one *Chart theme* step: its
    /// ink, unset, follows to the dark colour, and its background, still the
    /// light theme's, to the dark theme's.
    /// flip: `chart_set_theme` leaving the theme as it is → fails at "dark";
    /// `chart_set_theme` without its fills pass → fails at "the background turns".
    #[test]
    fn the_theme_turns_the_chart_dark() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        assert_eq!(background(&app, id), Some(chart::chrome(false).ground));
        pick_theme(&ctx, &mut app, chart::Theme::Dark);
        let chart = chart_at(&app, id);
        assert_eq!(chart.options.theme, chart::Theme::Dark, "dark");
        let night = chart::chrome(true);
        assert_eq!(chart.ink(), Brush::Solid(night.ink).into());
        assert_eq!(
            background(&app, id),
            Some(night.ground),
            "the background turns"
        );
        let step = app.session.history.done().last().unwrap();
        assert_eq!(step.note.label, "Chart theme");
        assert!(app.session.undo());
        assert_eq!(
            background(&app, id),
            Some(chart::chrome(false).ground),
            "one step"
        );
    }

    /// A background the person picked stays when the theme changes.
    /// flip: `chart_set_theme` turning every background (no `theme_default`)
    /// → fails at "the person's colour stays".
    #[test]
    fn a_chosen_background_stays_through_a_theme_pick() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let own = mastik_core::peniko::Color::from_rgb8(0x33, 0x66, 0x99);
        let tx = Transaction(vec![fills_with(&app.session.doc, id, 0, own)]);
        assert!(app.session.commit(tx));
        pick_theme(&ctx, &mut app, chart::Theme::Dark);
        assert_eq!(
            chart_at(&app, id).options.theme,
            chart::Theme::Dark,
            "fixture"
        );
        assert_eq!(background(&app, id), Some(own), "the person's colour stays");
    }

    /// A pie lists its slices, by category, where a series chart lists its
    /// series, and a slice's colour row writes the colour the slice draws in,
    /// as a step named for a slice.
    /// flip: `chart_series_rows` listing a pie's columns → fails at "the slice's row".
    #[test]
    fn a_pie_lists_and_colours_its_slices() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Pie);
        let marks = chart::named_marks(&chart_at(&app, id)).expect("named");
        let first = marks[0].0.clone();
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "SLICES"), "the block's name");
        assert!(drawn(&out, &first), "the slice's row");
        let red = mastik_core::peniko::Color::from_rgb8(255, 0, 0);
        let tx = app.slot_transaction(
            id,
            PaintSlot::Chart(ChartColour::Node(0)),
            Brush::Solid(red),
        );
        app.name_slot_step(id, PaintSlot::Chart(ChartColour::Node(0)));
        assert!(app.commit_edit(tx));
        let step = app.session.history.done().last().unwrap();
        assert_eq!(step.note.label, "Slice colour");
        let marks = chart::named_marks(&chart_at(&app, id)).unwrap();
        assert_eq!(
            marks[0].1,
            Brush::Solid(red).into(),
            "the slice draws in it"
        );
    }

    /// **A styled chart's look folds into the capsule and the rest stays live**:
    /// bound to a chart style, Data draws live under the capsule's summary with
    /// the palette held *From the style*, and Marks holds its look rows in the
    /// closed capsule and its own (the bar order) live under *This chart*;
    /// detached, Marks' look rows are back and *This chart* gone.
    /// flip: `chart_tab_rows`' styled Marks arm without the bar order → fails at
    /// "its order is its own".
    #[test]
    fn a_styled_chart_folds_its_look_into_the_capsule() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let s = app.session.ids.mint_style();
        let ops = mastik_core::style::create_ops(
            &app.session.doc,
            s,
            "Dashboard",
            id,
            StyleSlot::Chart,
            &[id],
        )
        .expect("a chart has a look");
        assert!(app.commit_edit(Transaction(ops)));
        assert_eq!(
            app.session.doc.get(id).unwrap().styles().chart,
            Some(s),
            "the fixture is styled"
        );
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "Dashboard"), "the capsule's name");
        assert!(drawn(&out, "Clean"), "its summary, the nearest preset");
        assert!(drawn(&out, "Revenue"), "Data stays live");
        assert!(
            drawn(&out, "Mastik"),
            "the held palette still names itself; the lock is its tooltip"
        );
        app.chart_tab = ChartTab::Marks;
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(
            !drawn(&out, "Group gap"),
            "the look's rows are in the capsule"
        );
        assert!(drawn(&out, "THIS CHART"), "the chart's own rows");
        assert!(drawn(&out, "BAR ORDER"), "its order is its own");
        let detach = mastik_core::style::bind_op(id, StyleSlot::Chart, None);
        assert!(app.commit_edit(Transaction(vec![detach])));
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "Group gap"), "Marks' rows are back");
        assert!(!drawn(&out, "THIS CHART"), "and This chart gone");
    }

    /// The open tab is kept app-wide, and a kind that lacks it opens on Data
    /// with the tab greyed, its reason its tooltip; the kept tab comes back on
    /// a kind that has it.
    /// flip: `shown_tab` returning `kept` whatever the kind → fails at "a pie opens on Data".
    #[test]
    fn a_kind_without_the_kept_tab_opens_on_data() {
        assert_eq!(
            shown_tab(ChartKind::Pie, ChartTab::Axes),
            ChartTab::Data,
            "a pie opens on Data"
        );
        assert_eq!(
            shown_tab(ChartKind::Sankey, ChartTab::References),
            ChartTab::Data
        );
        assert_eq!(
            shown_tab(ChartKind::Radar, ChartTab::References),
            ChartTab::Data
        );
        assert_eq!(shown_tab(ChartKind::Radar, ChartTab::Axes), ChartTab::Axes);
        assert_eq!(
            shown_tab(ChartKind::Column, ChartTab::Labels),
            ChartTab::Labels
        );
        assert_eq!(
            tab_lacks(ChartKind::Pie, ChartTab::Axes),
            Some("A pie has no axes")
        );
        let ctx = crate::theme::test_context();
        let (mut app, _) = charted(&ctx, ChartKind::Pie);
        app.chart_tab = ChartTab::Axes;
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "SLICES"), "Data's rows");
        assert_eq!(
            app.chart_tab,
            ChartTab::Axes,
            "the kept tab is not forgotten"
        );
    }

    /// *Gridlines* is one three-way choice over the two settings: *None* turns
    /// them off and keeps the dash, so *Solid* or *Dashed* after it writes the
    /// show with the step *Value gridlines*, and a dash change alone is
    /// *Dashed value gridlines*.
    /// flip: `gridlines_at` writing no dash on *None* → fails at "the dash is kept".
    #[test]
    fn gridlines_are_one_choice_over_two_settings() {
        // Dashed gridlines turned off keep their dash, and the show changed.
        assert_eq!(
            gridlines_at(true, true, 0),
            (false, true, true),
            "the dash is kept"
        );
        // Back on as Solid: the show changes again.
        assert_eq!(gridlines_at(false, true, 1), (true, false, true));
        // Solid to Dashed changes the dash alone.
        assert_eq!(gridlines_at(true, false, 2), (true, true, false));
        // The lit cell again changes nothing.
        assert_eq!(gridlines_at(true, false, 1), (true, false, false));
    }

    /// A tab switch closes the reference popover and a colour picker serving the
    /// chart, both anchored to rows the old tab drew.
    /// flip: `open_chart_tab` keeping `open_reference` → fails at "the popover closes".
    #[test]
    fn a_tab_switch_closes_the_old_tabs_popovers() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        app.chart_tab = ChartTab::References;
        app.open_reference = Some((id, 1));
        let at = egui::pos2(400.0, 100.0);
        let ink = PaintSlot::Chart(ChartColour::Ink);
        app.picker = Some(crate::panels::picker::Picker::new(id, ink, at));
        app.open_chart_tab(ChartTab::Marks);
        assert_eq!(app.chart_tab, ChartTab::Marks);
        assert_eq!(app.open_reference, None, "the popover closes");
        assert!(app.picker.is_none(), "the chart's picker closes");
        app.picker = Some(crate::panels::picker::Picker::new(
            id,
            PaintSlot::Fill(0),
            at,
        ));
        app.open_chart_tab(ChartTab::Labels);
        assert!(app.picker.is_some(), "a fill's picker stays");
    }

    /// Over a selection of a bars chart and a lollipops chart, the stacking
    /// cells are off whichever chart the card shows, and over a grouped and a
    /// stacked chart *Lollipops* is: a pick one chart refuses fails for all.
    /// flip: `card_lollipops` reading only the shown chart → fails at "stacking
    /// off".
    #[test]
    fn a_mixed_selection_offers_only_what_every_chart_takes() {
        let ctx = crate::theme::test_context();
        let (mut app, a) = charted(&ctx, ChartKind::Column);
        let (b, page) = (app.session.ids.mint(), app.session.doc.first_page());
        let mut lollipops = Chart::sample(ChartKind::Column);
        lollipops.options.bars.shape = chart::BarShape::Lollipops;
        let tx = mastik_core::edit::create_chart(
            b,
            page,
            0,
            Affine::IDENTITY,
            kurbo::Point::new(0.0, 0.0),
            kurbo::Point::new(480.0, 280.0),
            Some(mastik_core::peniko::Color::WHITE),
            lollipops,
        );
        assert!(app.session.commit(tx));
        app.chart_others = vec![b];
        let shown = chart_at(&app, a);
        assert_eq!(shown.options.bars.shape, chart::BarShape::Bars, "fixture");
        assert!(app.card_lollipops(&shown), "stacking off");
        assert!(!app.card_stacks(&shown), "both grouped: lollipops live");
        let mut stacked = chart_at(&app, b);
        stacked.options.bars.shape = chart::BarShape::Bars;
        stacked.options.bars.stacking = chart::Stacking::Stacked;
        assert!(app.session.commit(Transaction(vec![Operation::SetChart {
            id: b,
            chart: Some(Box::new(stacked)),
        }])));
        assert!(app.card_stacks(&shown), "lollipops off");
        assert!(!app.card_lollipops(&shown), "no lollipops: stacking live");
    }

    /// A waterfall reads the one series it steps through, offers *Inside ink*
    /// while its labels sit on the steps, and a stored *Line* swatch off lines
    /// lights the *Square* the legend draws.
    /// flip: `readout` counting a waterfall's every series → fails at "1 of";
    /// `chart_value_rows` without the waterfall's arm → fails at "inside ink".
    #[test]
    fn a_waterfall_reads_and_inks_what_it_draws() {
        let column = Chart::sample(ChartKind::Column);
        assert!(column.shown_series().count() >= 2, "fixture: two series");
        let fall = column.with_kind(ChartKind::Waterfall);
        let n = fall.mapping.series.len();
        let reads = readout(&fall);
        assert!(
            reads.contains(&format!("1 of {n} series")),
            "1 of {n}: {reads}"
        );
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Waterfall);
        let mut chart = chart_at(&app, id);
        chart.options.values.position = ValuePosition::Inside;
        assert!(app.session.commit(Transaction(vec![Operation::SetChart {
            id,
            chart: Some(Box::new(chart)),
        }])));
        app.chart_tab = ChartTab::Labels;
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        assert!(drawn(&out, "INSIDE INK"), "inside ink");
        let lined = Chart::sample(ChartKind::Line);
        assert_eq!(lined.options.legend.swatch, chart::Swatch::Line, "fixture");
        let turned = lined.with_kind(ChartKind::Column);
        assert_eq!(turned.drawn_swatch(), chart::Swatch::Square, "Square lit");
    }

    /// The head picture lights what the open tab edits: Marks draws the bars
    /// in their colours, References fades them; and it answers the parts a
    /// click opens.
    /// flip: `anatomy::lights` lighting every group → fails at "the marks fade".
    #[test]
    fn the_picture_lights_the_open_tabs_parts() {
        let chart = Chart::sample(ChartKind::Column);
        let size = egui::vec2(256.0, 100.0);
        let ground = chart::chrome(false).ground;
        let marks = anatomy::draw(&chart, ground, size, 1.0, anatomy::Lit::Marks);
        let refs = anatomy::draw(&chart, ground, size, 1.0, anatomy::Lit::References);
        let parts: Vec<anatomy::Part> = marks.regions.iter().map(|(p, _)| *p).collect();
        for p in [
            anatomy::Part::Marks,
            anatomy::Part::ValueAxis,
            anatomy::Part::CategoryAxis,
            anatomy::Part::Legend,
        ] {
            assert!(parts.contains(&p), "{p:?} answers a click");
        }
        let plot = marks.regions[0].1;
        // How much colour the plot holds: the bars' chroma over a white ground.
        let chroma = |d: &anatomy::Drawn| -> u64 {
            let w = d.px[0] as usize;
            let mut sum = 0;
            for y in plot.top() as usize..plot.bottom() as usize {
                for x in plot.left() as usize..plot.right() as usize {
                    let p = &d.rgba[(y * w + x) * 4..][..3];
                    sum += u64::from(p.iter().max().unwrap() - p.iter().min().unwrap());
                }
            }
            sum
        };
        assert!(chroma(&marks) > 3 * chroma(&refs), "the marks fade");
    }

    /// A click on a part of the picture opens the tab that edits it, an axis
    /// with its strip turned to that axis.
    /// flip: `part_tab` sending the legend to Data → fails at "the legend opens Labels".
    #[test]
    fn a_part_of_the_picture_opens_its_tab() {
        assert_eq!(
            part_tab(anatomy::Part::Legend),
            (ChartTab::Labels, None),
            "the legend opens Labels"
        );
        assert_eq!(part_tab(anatomy::Part::Marks), (ChartTab::Marks, None));
        assert_eq!(
            part_tab(anatomy::Part::CategoryAxis),
            (ChartTab::Axes, Some(false))
        );
        assert_eq!(
            part_tab(anatomy::Part::References),
            (ChartTab::References, None)
        );
    }

    /// A series row carries what it reads in the order the chart draws it, its
    /// last value written on the row; a long series is sampled to the
    /// sparkline's points, its ends kept.
    /// flip: `series_values` ignoring `category_order` → fails at "sorted, the largest first".
    #[test]
    fn a_series_row_carries_what_it_reads() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = charted(&ctx, ChartKind::Column);
        let mut out = Vec::new();
        for _ in 0..3 {
            out = shapes(&ctx, &mut app);
        }
        let chart = chart_at(&app, id);
        let revenue = chart.mapping.series[0];
        let values = series_values(&chart, revenue);
        let last = chart::scale::format(*values.last().unwrap(), &chart.options.values.format, 0);
        assert!(drawn(&out, &last), "the last value {last} is on the row");
        let mut sorted = chart.clone();
        sorted.options.bars.order = chart::Order::Descending;
        let v = series_values(&sorted, revenue);
        assert!(
            v.windows(2).all(|w| w[0] >= w[1]),
            "sorted, the largest first"
        );
        let mut long = chart.clone();
        let row = long.table.rows[0].clone();
        long.table.rows = (0..500)
            .map(|i| {
                let mut r = row.clone();
                r[0] = format!("R{i}");
                r[1] = i.to_string();
                r
            })
            .collect();
        let col = long.table.columns[1].id;
        let v = series_values(&long, col);
        assert_eq!(v.len(), SPARK_POINTS, "sampled");
        assert_eq!((v[0], *v.last().unwrap()), (0.0, 499.0), "its ends kept");
    }

    /// The readout says what the chart is and reads, then its preset and dress.
    #[test]
    fn the_readout_says_what_the_chart_is() {
        let chart = Chart::sample(ChartKind::Column);
        let words = readout(&chart);
        let (first, second) = words.split_once('\n').expect("two lines");
        assert!(
            first.starts_with("Grouped columns · 3 of 3 series"),
            "{first}"
        );
        assert!(second.contains("legend on top"), "{second}");
    }
}
