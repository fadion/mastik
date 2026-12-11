//! A chart's colours as the generator assigns them: a series' or a named
//! mark's (a Sankey node, a pie's slice, a scatter's group) own style, else
//! the palette's colour at its place. The Chart card's swatches and the picker
//! read and write through these.

use super::{
    Chart, ChartText, ColumnId, NodeStyle, Options, RoleText, SeriesStyle, Step, StrokeStyle,
    palette, parse_number,
};
use crate::variable::BrushSource;

fn literal(c: [u8; 3]) -> BrushSource {
    BrushSource::Literal(crate::Brush::Solid(peniko::Color::from_rgb8(
        c[0], c[1], c[2],
    )))
}

/// The colour an unset series or named mark takes at place `i`: the *From
/// variables* group's (`Options::palette_group`), else the palette's for the
/// theme `chart` is drawn in, round again past the last either way.
pub fn place_fill(chart: &Chart, i: usize) -> BrushSource {
    let group = &chart.options.palette_group;
    if !group.is_empty() {
        return group[i % group.len()].clone();
    }
    let colours = palette(chart.options.palette, chart.drawn_dark());
    literal(colours[i % colours.len()])
}

/// The fill series `column` draws in: its style's, else [`place_fill`] at its
/// place among the mapped series.
pub fn series_fill(chart: &Chart, column: ColumnId) -> Option<BrushSource> {
    if let Some(f) = chart
        .series
        .iter()
        .find(|s| s.column == column)
        .and_then(|s| s.fill.clone())
    {
        return Some(f);
    }
    let n = chart.mapping.series.iter().position(|c| *c == column)?;
    Some(place_fill(chart, n))
}

/// Whether series `column`'s colour is set rather than the palette's.
pub fn series_fill_set(chart: &Chart, column: ColumnId) -> bool {
    chart
        .series
        .iter()
        .any(|s| s.column == column && s.fill.is_some())
}

/// The fill a named mark's style gives, `None` when it takes the palette's.
fn node_style(chart: &Chart, name: &str) -> Option<BrushSource> {
    chart
        .nodes
        .iter()
        .find(|s| s.name == name)
        .and_then(|s| s.fill.clone())
}

/// A Sankey's node names in the order the generator meets them (rows it draws
/// only), each with the fill it draws in.
pub fn sankey_nodes(chart: &Chart) -> Vec<(String, BrushSource)> {
    let t = &chart.table;
    let m = &chart.mapping;
    let at = |c: Option<ColumnId>| c.and_then(|c| t.index_of(c));
    let (Some(fc), Some(tc), Some(vc)) = (at(m.from), at(m.to), at(m.value)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, BrushSource)> = Vec::new();
    for row in &t.rows {
        let (from, to) = (row[fc].trim(), row[tc].trim());
        if from.is_empty() || to.is_empty() || from == to {
            continue;
        }
        if parse_number(&row[vc]).is_none_or(|v| v <= 0.0) {
            continue;
        }
        for name in [from, to] {
            if out.iter().any(|(n, _)| n == name) {
                continue;
            }
            let i = out.len();
            let fill = node_style(chart, name).unwrap_or_else(|| place_fill(chart, i));
            out.push((name.to_string(), fill));
        }
    }
    out
}

/// The marks a chart colours by name rather than by series, in the order the
/// generator meets them, each with the fill it draws in: a Sankey's nodes, a
/// pie's slices (by category) and a grouped scatter's groups. Each takes its
/// style from `Chart::nodes` by name, else the palette at its place. `None`
/// for a chart coloured by series.
pub fn named_marks(chart: &Chart) -> Option<Vec<(String, BrushSource)>> {
    let marks = mark_places(chart)?;
    let fill =
        |name: &str, i: usize| node_style(chart, name).unwrap_or_else(|| place_fill(chart, i));
    Some(
        marks
            .into_iter()
            .map(|(n, i)| {
                let f = fill(&n, i);
                (n, f)
            })
            .collect(),
    )
}

/// Whether a column or bar chart colours its bars by category: asked to, with
/// one series shown.
pub fn by_category(chart: &Chart) -> bool {
    let shown = chart.shown_series().count();
    chart.options.by_category
        && shown == 1
        && matches!(chart.kind, super::ChartKind::Column | super::ChartKind::Bar)
}

/// Each of [`named_marks`]' marks with its place in the palette: a pie slice's
/// at its category row, counting the rows it does not draw, every other mark's
/// at its order among the marks.
fn mark_places(chart: &Chart) -> Option<Vec<(String, usize)>> {
    let t = &chart.table;
    let m = &chart.mapping;
    let at = |c: Option<ColumnId>| c.and_then(|c| t.index_of(c));
    // The rows the generator reads: those with a category.
    let cat = at(m.category);
    let rows = || {
        t.rows
            .iter()
            .filter(move |r| cat.is_none_or(|c| !r[c].trim().is_empty()))
    };
    let mut out: Vec<(String, usize)> = Vec::new();
    match chart.kind {
        super::ChartKind::Sankey => {
            let nodes = sankey_nodes(chart).into_iter().enumerate();
            return Some(nodes.map(|(i, (n, _))| (n, i)).collect());
        }
        super::ChartKind::Pie => {
            // The first series drawn, as the generator reads it.
            let Some(vc) = at(chart.shown_series().next()) else {
                return Some(out);
            };
            for (i, r) in rows().enumerate() {
                let name = cat.map_or_else(|| (i + 1).to_string(), |c| r[c].trim().to_string());
                let drawn = parse_number(&r[vc]).is_some_and(|v| v > 0.0);
                if drawn && !out.iter().any(|(n, _)| *n == name) {
                    out.push((name, i));
                }
            }
        }
        super::ChartKind::Column | super::ChartKind::Bar if by_category(chart) => {
            for (i, r) in rows().enumerate() {
                let name = cat.map_or_else(|| (i + 1).to_string(), |c| r[c].trim().to_string());
                if !out.iter().any(|(n, _)| *n == name) {
                    out.push((name, i));
                }
            }
        }
        super::ChartKind::Scatter if m.group.is_some() => {
            let Some(gc) = at(m.group) else {
                return Some(out);
            };
            for r in rows() {
                let g = r[gc].trim();
                let name = if g.is_empty() {
                    super::generate::NO_GROUP
                } else {
                    g
                };
                if !out.iter().any(|(n, _)| n == name) {
                    let i = out.len();
                    out.push((name.to_string(), i));
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Each of [`sankey_nodes`]' nodes' value, in its order: the larger of what flows
/// in and what flows out, as the generator sizes the node.
pub fn sankey_totals(chart: &Chart) -> Vec<f64> {
    let names: Vec<String> = sankey_nodes(chart).into_iter().map(|(n, _)| n).collect();
    let t = &chart.table;
    let m = &chart.mapping;
    let at = |c: Option<ColumnId>| c.and_then(|c| t.index_of(c));
    let (Some(fc), Some(tc), Some(vc)) = (at(m.from), at(m.to), at(m.value)) else {
        return Vec::new();
    };
    let (mut ins, mut outs) = (vec![0.0; names.len()], vec![0.0; names.len()]);
    let index = |name: &str| names.iter().position(|n| n == name);
    for row in &t.rows {
        let (from, to) = (row[fc].trim(), row[tc].trim());
        let Some(v) = parse_number(&row[vc]).filter(|v| *v > 0.0) else {
            continue;
        };
        if from == to {
            continue;
        }
        if let (Some(a), Some(b)) = (index(from), index(to)) {
            outs[a] += v;
            ins[b] += v;
        }
    }
    ins.iter().zip(&outs).map(|(i, o)| i.max(*o)).collect()
}

/// `chart` with series `column` drawn in `fill` (`None` puts it back on the
/// palette), its style made if it had none.
pub fn with_series_fill(chart: &Chart, column: ColumnId, fill: Option<BrushSource>) -> Chart {
    let mut next = chart.clone();
    match next.series.iter_mut().find(|s| s.column == column) {
        Some(s) => s.fill = fill,
        None => next.series.push(SeriesStyle {
            column,
            fill,
            visible: true,
            dash: Default::default(),
            point: Default::default(),
        }),
    }
    next
}

/// `chart` with the named mark `name` (a Sankey node, a pie's slice, a
/// scatter's group: [`named_marks`]) drawn in `fill`; `None` puts it back on
/// the palette.
pub fn with_node_fill(chart: &Chart, name: &str, fill: Option<BrushSource>) -> Chart {
    let mut next = chart.clone();
    match fill {
        Some(fill) => match next.nodes.iter_mut().find(|s| s.name == name) {
            Some(s) => s.fill = Some(fill),
            None => next.nodes.push(NodeStyle {
                name: name.to_string(),
                fill: Some(fill),
            }),
        },
        None => next.nodes.retain(|s| s.name != name),
    }
    next
}

/// `chart` on palette `p`, every series and node back on it, so picking a
/// palette recolours the whole chart.
pub fn with_palette(chart: &Chart, p: super::Palette) -> Chart {
    let mut next = chart.clone();
    next.options.palette = p;
    next.options.palette_group.clear();
    unset_marks(&mut next);
    next
}

/// Every series and named mark of `chart` back on its palette.
fn unset_marks(next: &mut Chart) {
    for s in &mut next.series {
        s.fill = None;
    }
    next.nodes.clear();
}

/// `chart` as a file from before derived colours reads: its theme *Dark* when
/// `dark`, else *Light*, and every colour still at that theme's starting value
/// unset (a series' or a named mark's palette colour at its place, the ink,
/// axes and gridlines at [`super::chrome`]'s), so it draws as it did and then
/// follows its theme.
pub fn unset_starting(chart: &Chart, dark: bool) -> Chart {
    let mut next = chart.clone();
    next.options.theme = if dark {
        super::Theme::Dark
    } else {
        super::Theme::Light
    };
    let colours = palette(chart.options.palette, dark);
    let at = |i: usize| Some(literal(colours[i % colours.len()]));
    for s in &mut next.series {
        if let Some(n) = chart.mapping.series.iter().position(|c| *c == s.column)
            && s.fill == at(n)
        {
            s.fill = None;
        }
    }
    for (name, i) in mark_places(&next).into_iter().flatten() {
        next.nodes.retain(|s| !(s.name == name && s.fill == at(i)));
    }
    let c = super::chrome(dark);
    let solid = |c| Some(BrushSource::Literal(crate::Brush::Solid(c)));
    let o = &mut next.options;
    for (fill, was) in [
        (&mut o.text.ink, c.ink),
        (&mut o.value_axis.colour, c.axis),
        (&mut o.category_axis.colour, c.axis),
        (&mut o.value_axis.grid.colour, c.grid),
        (&mut o.category_axis.grid.colour, c.grid),
    ] {
        if *fill == solid(was) {
            *fill = None;
        }
    }
    next
}

/// `chart` on *From variables*: its palette `vars` in order
/// (`Options::palette_group`, at most [`super::MAX_PALETTE_GROUP`]) and every
/// series and named mark back on it, as a palette pick puts them, so a mode
/// switch recolours the chart and a series a later edit adds takes the group's
/// next colour.
pub fn with_variables(chart: &Chart, vars: &[crate::VarId]) -> Chart {
    if vars.is_empty() {
        return chart.clone();
    }
    let mut next = chart.clone();
    next.options.palette_group = vars
        .iter()
        .take(super::MAX_PALETTE_GROUP)
        .map(|var| BrushSource::Bound {
            var: *var,
            alpha: 1.0,
        })
        .collect();
    unset_marks(&mut next);
    next
}

/// The variables `chart`'s series (its [`named_marks`], where it colours by
/// name) are bound to in order, when every one is bound; what *From variables*
/// lights against.
pub fn bound_variables(chart: &Chart) -> Option<Vec<crate::VarId>> {
    let fills: Vec<BrushSource> = match named_marks(chart) {
        Some(marks) => marks.into_iter().map(|(_, f)| f).collect(),
        None => chart
            .mapping
            .series
            .iter()
            .filter_map(|c| series_fill(chart, *c))
            .collect(),
    };
    let vars: Option<Vec<crate::VarId>> = fills.iter().map(|f| f.var()).collect();
    vars.filter(|v| !v.is_empty())
}

/// One kind of label, each with its own weight and ink (`ChartText`'s roles).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextRole {
    /// Tick and category labels.
    Tick,
    /// Value labels, stack totals and a pie's labels.
    Value,
    /// The legend, line-end labels and a Sankey's node labels.
    Legend,
    /// Axis titles.
    Title,
}

impl TextRole {
    /// Every role, in the Text tab's order.
    pub const ALL: [TextRole; 4] = [Self::Tick, Self::Value, Self::Legend, Self::Title];

    /// This role's own type in `text`.
    pub fn of(self, text: &ChartText) -> &RoleText {
        match self {
            Self::Tick => &text.tick,
            Self::Value => &text.value,
            Self::Legend => &text.legend,
            Self::Title => &text.title,
        }
    }

    /// [`Self::of`], to write.
    pub fn of_mut(self, text: &mut ChartText) -> &mut RoleText {
        match self {
            Self::Tick => &mut text.tick,
            Self::Value => &mut text.value,
            Self::Legend => &mut text.legend,
            Self::Title => &mut text.title,
        }
    }
}

/// Which colour of a chart a swatch, a binding or a write addresses: the one
/// place each colour of a chart description sits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColourSlot {
    /// A series, by its column.
    Series(ColumnId),
    /// A mark coloured by name (a Sankey node, a pie's slice, a grouped
    /// scatter's group), by its place in [`named_marks`]' order.
    Node(usize),
    /// The chart's labels' ink.
    Ink,
    /// An axis's line and ticks: the value axis when `true`, else the category axis.
    Axis(bool),
    /// An axis's gridlines, the value axis's when `true`.
    Grid(bool),
    /// A Sankey's *Neutral* flows, which draw in the value axis's colour.
    Neutral,
    /// A progress ring's track, which draws in the value gridlines' colour.
    Track,
    /// The plot's own background (`Options::plot`).
    Plot,
    /// The marks' stroke (`Options::stroke`).
    Stroke,
    /// One kind of label's ink.
    Role(TextRole),
    /// The colour a highlight's other marks draw in (`Highlight::muted`).
    Muted,
    /// The colour values under the baseline draw in (`Options::below_zero`).
    BelowZero,
    /// A reference's colour, by its id.
    Reference(u32),
    /// A lollipop chart's stems (`Bars::stem_colour`).
    Stem,
    /// A waterfall step's colour.
    Step(Step),
}

impl ColourSlot {
    /// Every slot `Options` holds, each once and in [`Options::brushes`]'
    /// order (`Neutral` and `Track` share the value axis's and its grid's).
    pub const OPTIONS: [ColourSlot; 16] = [
        Self::Axis(true),
        Self::Grid(true),
        Self::Axis(false),
        Self::Grid(false),
        Self::Ink,
        Self::Plot,
        Self::Stroke,
        Self::Role(TextRole::Tick),
        Self::Role(TextRole::Value),
        Self::Role(TextRole::Legend),
        Self::Role(TextRole::Title),
        Self::BelowZero,
        Self::Stem,
        Self::Step(Step::Increase),
        Self::Step(Step::Decrease),
        Self::Step(Step::Total),
    ];

    /// The field of `o` this slot is, when it is one of the options'.
    pub fn in_options(self, o: &Options) -> Option<&Option<BrushSource>> {
        Some(match self {
            Self::Axis(true) | Self::Neutral => &o.value_axis.colour,
            Self::Axis(false) => &o.category_axis.colour,
            Self::Grid(true) | Self::Track => &o.value_axis.grid.colour,
            Self::Grid(false) => &o.category_axis.grid.colour,
            Self::Ink => &o.text.ink,
            Self::Plot => &o.plot.fill,
            Self::Stroke => &o.stroke.colour,
            Self::Role(r) => &r.of(&o.text).ink,
            Self::BelowZero => &o.below_zero,
            Self::Stem => &o.bars.stem_colour,
            Self::Step(Step::Increase) => &o.waterfall.increase,
            Self::Step(Step::Decrease) => &o.waterfall.decrease,
            Self::Step(Step::Total) => &o.waterfall.total,
            Self::Series(_) | Self::Node(_) | Self::Muted | Self::Reference(_) => return None,
        })
    }

    /// [`Self::in_options`], to write.
    pub fn in_options_mut(self, o: &mut Options) -> Option<&mut Option<BrushSource>> {
        Some(match self {
            Self::Axis(true) | Self::Neutral => &mut o.value_axis.colour,
            Self::Axis(false) => &mut o.category_axis.colour,
            Self::Grid(true) | Self::Track => &mut o.value_axis.grid.colour,
            Self::Grid(false) => &mut o.category_axis.grid.colour,
            Self::Ink => &mut o.text.ink,
            Self::Plot => &mut o.plot.fill,
            Self::Stroke => &mut o.stroke.colour,
            Self::Role(r) => &mut r.of_mut(&mut o.text).ink,
            Self::BelowZero => &mut o.below_zero,
            Self::Stem => &mut o.bars.stem_colour,
            Self::Step(Step::Increase) => &mut o.waterfall.increase,
            Self::Step(Step::Decrease) => &mut o.waterfall.decrease,
            Self::Step(Step::Total) => &mut o.waterfall.total,
            Self::Series(_) | Self::Node(_) | Self::Muted | Self::Reference(_) => return None,
        })
    }

    /// The paint this slot draws in, bound or not: its own, else what it
    /// derives (the palette's, the theme's); `None` for an unset plot ground,
    /// an unset stroke under *Outline* (each mark's own), an unset stem or
    /// below-zero colour (each series' own), or a slot `chart` does not have.
    pub fn fill(self, chart: &Chart) -> Option<BrushSource> {
        let o = &chart.options;
        match self {
            Self::Series(col) => series_fill(chart, col),
            Self::Node(i) => Some(named_marks(chart)?.into_iter().nth(i)?.1),
            Self::Ink => Some(chart.ink()),
            Self::Axis(value) => Some(chart.axis_colour(value)),
            Self::Grid(value) => Some(chart.grid_colour(value)),
            Self::Neutral => Some(chart.axis_colour(true)),
            Self::Track => Some(chart.grid_colour(true)),
            Self::Stroke => match (&o.stroke.colour, o.stroke.style) {
                (Some(c), _) => Some(c.clone()),
                // The ground the stroke is drawn in: the one it was generated
                // on, whatever the theme.
                (None, StrokeStyle::Solid) => Some(
                    crate::Brush::Solid(chart.grounded.unwrap_or(chart.chrome().ground)).into(),
                ),
                (None, StrokeStyle::Outline) => None,
            },
            Self::Role(r) => Some(r.of(&o.text).ink.clone().unwrap_or_else(|| chart.ink())),
            Self::Muted => Some(chart.muted()),
            Self::Reference(id) => chart
                .references
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.colour.clone()),
            Self::Step(step) => Some(self.in_options(o)?.clone().unwrap_or_else(|| {
                crate::Brush::Solid(super::Waterfall::starting(step, chart.drawn_dark())).into()
            })),
            Self::Plot | Self::BelowZero | Self::Stem => self.in_options(o)?.clone(),
        }
    }

    /// Whether this slot holds a colour of its own rather than one it derives.
    /// A below-zero colour and a reference's always count as their own.
    pub fn is_set(self, chart: &Chart) -> bool {
        match self {
            Self::Series(col) => series_fill_set(chart, col),
            Self::Node(i) => named_marks(chart)
                .and_then(|m| m.into_iter().nth(i))
                .is_some_and(|(name, _)| {
                    chart
                        .nodes
                        .iter()
                        .any(|s| s.name == name && s.fill.is_some())
                }),
            Self::Muted => chart.highlight.muted.is_some(),
            Self::BelowZero | Self::Reference(_) => true,
            _ => self.in_options(&chart.options).is_some_and(|f| f.is_some()),
        }
    }

    /// `chart` with this slot's paint set to `fill`; `None` puts it back to
    /// what it derives (*From the theme*), or takes the plot ground away. A
    /// reference keeps its colour on `None`, having none to derive.
    pub fn with_paint(self, chart: &Chart, fill: Option<BrushSource>) -> Chart {
        match self {
            Self::Series(col) => return with_series_fill(chart, col, fill),
            Self::Node(i) => {
                return match named_marks(chart).and_then(|m| m.into_iter().nth(i)) {
                    Some((name, _)) => with_node_fill(chart, &name, fill),
                    None => chart.clone(),
                };
            }
            _ => {}
        }
        let mut next = chart.clone();
        match self {
            Self::Muted => next.highlight.muted = fill,
            Self::Reference(id) => {
                if let (Some(r), Some(f)) = (next.references.iter_mut().find(|r| r.id == id), fill)
                {
                    r.colour = f;
                }
            }
            _ => {
                if let Some(slot) = self.in_options_mut(&mut next.options) {
                    *slot = fill;
                }
            }
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::ChartKind;

    /// An unset solid mark stroke reads as the ground it is drawn in, under a
    /// fixed theme on a ground of the frame's own too.
    /// flip: the `(None, Solid)` arm reading `chrome().ground` → fails at "the cream ground".
    #[test]
    fn an_unset_solid_stroke_reads_its_ground() {
        let mut chart = Chart::sample(ChartKind::Column);
        let cream = peniko::Color::from_rgb8(0xFF, 0xF7, 0xE6);
        chart.grounded = Some(cream);
        chart.options.theme = super::super::Theme::Light;
        chart.options.stroke.style = StrokeStyle::Solid;
        chart.options.stroke.colour = None;
        assert_eq!(
            ColourSlot::Stroke.fill(&chart),
            Some(crate::Brush::Solid(cream).into()),
            "the cream ground"
        );
    }

    /// A mapped column the table no longer holds draws nothing, so it does not
    /// count against a one-series chart coloured by category.
    /// flip: `by_category` counting mapped series by their style alone → fails
    /// at "one series drawn".
    #[test]
    fn a_mapped_column_the_table_lacks_is_no_series_shown() {
        let mut chart = Chart::sample(ChartKind::Column);
        chart.mapping.series.truncate(1);
        chart.mapping.series.push(ColumnId(u32::MAX));
        chart.options.by_category = true;
        assert!(by_category(&chart), "one series drawn");
    }

    /// A series with no style reads the palette at its place; a written one reads
    /// back; a palette pick puts it back on the palette.
    #[test]
    fn a_series_colour_reads_its_style_else_the_palette() {
        let chart = Chart::sample(ChartKind::Column);
        let second = chart.mapping.series[1];
        let colours = palette(chart.options.palette, false);
        assert_eq!(series_fill(&chart, second), Some(literal(colours[1])));
        let red = literal([255, 0, 0]);
        let painted = with_series_fill(&chart, second, Some(red.clone()));
        assert_eq!(series_fill(&painted, second), Some(red));
        let warm = with_palette(&painted, super::super::Palette::Warm);
        assert_eq!(
            series_fill(&warm, second),
            Some(literal(palette(super::super::Palette::Warm, false)[1]))
        );
    }

    /// An unset series follows the theme drawn, *Auto* reading the ground; a
    /// picked colour stays whatever the ground.
    /// flip: `series_fill` reading the light palette always → fails at "a
    /// palette series follows".
    #[test]
    fn an_unset_series_follows_the_ground_and_a_picked_one_stays() {
        let chart = Chart::sample(ChartKind::Column);
        let [first, second, ..] = chart.mapping.series[..] else {
            panic!("the sample maps three series");
        };
        let red = literal([255, 0, 0]);
        let chart = with_series_fill(&chart, second, Some(red.clone()));
        let navy = peniko::Color::from_rgb8(0x15, 0x22, 0x3B);
        let night = chart.on(navy);
        assert!(night.drawn_dark(), "Auto reads navy as dark");
        let dark = palette(chart.options.palette, true);
        assert_eq!(
            series_fill(&night, first),
            Some(literal(dark[0])),
            "a palette series follows"
        );
        assert_eq!(series_fill(&night, second), Some(red), "a picked one stays");
        let cream = peniko::Color::from_rgb8(0xF4, 0xEE, 0xE2);
        assert!(!chart.on(cream).drawn_dark(), "Auto reads cream as light");
    }

    /// A file from before derived colours keeps its look: its theme is what
    /// `dark` said, a colour at its theme's start is unset and a picked one
    /// stays. flip: `unset_starting` numbering a pie's marks by their order
    /// among the drawn → fails at "the slice after an undrawn row unsets".
    #[test]
    fn an_old_chart_unsets_what_is_at_its_themes_start() {
        use crate::chart::Theme;
        let mut chart = Chart::sample(ChartKind::Pie);
        chart.table.rows = [["A", "10"], ["B", "0"], ["C", "5"]]
            .iter()
            .map(|r| [r[0], r[1], "1", "1"].map(String::from).to_vec())
            .collect();
        let night = palette(chart.options.palette, true);
        let red = literal([255, 0, 0]);
        let mut old = with_node_fill(&chart, "C", Some(literal(night[2])));
        old = with_node_fill(&old, "A", Some(red.clone()));
        let ink = BrushSource::Literal(crate::Brush::Solid(crate::chart::chrome(true).ink));
        old.options.text.ink = Some(ink);
        let read = unset_starting(&old, true);
        assert_eq!(read.options.theme, Theme::Dark);
        assert_eq!(read.options.text.ink, None, "the ink unsets");
        assert!(
            !read.nodes.iter().any(|s| s.name == "C"),
            "the slice after an undrawn row unsets"
        );
        assert_eq!(named_marks(&read).unwrap()[0].1, red, "a picked one stays");
    }

    /// A Sankey's nodes come in the order the rows first name them.
    #[test]
    fn sankey_nodes_are_in_first_seen_order() {
        let chart = Chart::sample(ChartKind::Sankey);
        let names: Vec<String> = sankey_nodes(&chart).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            [
                "Search", "Signup", "Social", "Direct", "Bounce", "Trial", "Leave"
            ]
        );
    }

    /// *From variables* binds the series in order, round again past the last,
    /// and reads back as those variables; a palette pick unbinds them.
    #[test]
    fn from_variables_binds_the_series_in_order() {
        let chart = Chart::sample(ChartKind::Column);
        let mut ids = crate::IdSource::new(1);
        let vars = [ids.mint_var(), ids.mint_var()];
        let bound = with_variables(&chart, &vars);
        assert_eq!(
            bound_variables(&bound),
            Some(vec![vars[0], vars[1], vars[0]])
        );
        let back = with_palette(&bound, super::super::Palette::Mastik);
        assert_eq!(bound_variables(&back), None);
    }

    /// Each options slot written through `ColourSlot::with_paint` reads back as
    /// set, and `Options::brushes` and `brushes_mut` yield exactly those
    /// colours in `ColourSlot::OPTIONS`' order.
    /// flip: `brushes_mut` dropping `stem_colour` → fails at "brushes_mut".
    #[test]
    fn every_options_slot_is_listed_once_by_both_walks() {
        let mut chart = Chart::sample(ChartKind::Column);
        let mut want = Vec::new();
        for (i, slot) in ColourSlot::OPTIONS.into_iter().enumerate() {
            let c = literal([i as u8, 7, 9]);
            chart = slot.with_paint(&chart, Some(c.clone()));
            assert!(slot.is_set(&chart), "{slot:?} set");
            assert_eq!(slot.fill(&chart), Some(c.clone()), "{slot:?} reads back");
            want.push(c);
        }
        let read: Vec<BrushSource> = chart.options.brushes().cloned().collect();
        assert_eq!(read, want, "brushes");
        let mut o = chart.options.clone();
        let written: Vec<BrushSource> = o.brushes_mut().map(|b| b.clone()).collect();
        assert_eq!(written, want, "brushes_mut");
    }

    /// A node's total is the larger of what flows in and what flows out.
    #[test]
    fn a_sankey_nodes_total_is_its_larger_side() {
        let mut chart = Chart::sample(ChartKind::Sankey);
        chart.table.rows = [["A", "B", "10"], ["B", "C", "4"], ["A", "C", "1,000"]]
            .iter()
            .map(|r| r.iter().map(|c| c.to_string()).collect())
            .collect();
        assert_eq!(sankey_totals(&chart), vec![1010.0, 10.0, 1004.0]);
    }
}
