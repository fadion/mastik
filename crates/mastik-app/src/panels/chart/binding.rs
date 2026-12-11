//! A chart's colour slots as paint: what each draws in, bound or not, the
//! writes that bind, detach or set a slot's `%`, and the variables a chart
//! can take.

use super::*;

/// The paint a chart slot draws in, bound or not: its own, else what it
/// derives (the palette's, the theme's); `None` for an unset plot ground.
pub(crate) fn fill_of(chart: &Chart, colour: ChartColour) -> Option<mastik_core::BrushSource> {
    colour.fill(chart)
}

/// Whether a chart slot holds a colour of its own rather than one it derives.
pub(crate) fn is_set(chart: &Chart, colour: ChartColour) -> bool {
    colour.is_set(chart)
}

/// The colour a chart slot draws in on chart `id`, solid, a binding read in
/// the mode in force there.
pub(crate) fn colour_of(
    doc: &mastik_core::Document,
    id: NodeId,
    chart: &Chart,
    colour: ChartColour,
) -> Option<mastik_core::peniko::Color> {
    let fill = fill_of(chart, colour)?;
    match doc.resolve_brush(id, &fill).into_owned() {
        Brush::Solid(c) => Some(c),
        _ => None,
    }
}

/// Series `col`'s colour on chart `id`, solid: the data window's header swatch.
pub(crate) fn series_colour(
    doc: &mastik_core::Document,
    id: NodeId,
    chart: &Chart,
    col: chart::ColumnId,
) -> Option<mastik_core::peniko::Color> {
    colour_of(doc, id, chart, ChartColour::Series(col))
}

/// `chart` with the slot's colour set to `c`.
pub(crate) fn with_colour(
    chart: &Chart,
    colour: ChartColour,
    c: mastik_core::peniko::Color,
) -> Chart {
    with_fill(
        chart,
        colour,
        mastik_core::BrushSource::Literal(Brush::Solid(c)),
    )
}

/// `chart` with the slot's paint set to `fill`, bound or not.
pub(crate) fn with_fill(
    chart: &Chart,
    colour: ChartColour,
    fill: mastik_core::BrushSource,
) -> Chart {
    with_paint(chart, colour, Some(fill))
}

/// `chart` with the slot's paint set to `fill`; `None` puts it back to what it
/// derives (*From the theme*), or takes the plot ground away.
pub(crate) fn with_paint(
    chart: &Chart,
    colour: ChartColour,
    fill: Option<mastik_core::BrushSource>,
) -> Chart {
    colour.with_paint(chart, fill)
}

/// The colour variables a chart can take *From variables*, by group (the name
/// before the last `/`, else the collection's name), each group's variables in
/// the table's order: those that may bind a fill.
pub(super) fn colour_groups(doc: &mastik_core::Document) -> Vec<(String, Vec<mastik_core::VarId>)> {
    use mastik_core::variable::{Field, VarKind, split_name};
    let t = doc.variables();
    let mut out: Vec<(String, Vec<mastik_core::VarId>)> = Vec::new();
    for v in t
        .iter()
        .filter(|v| v.kind == VarKind::Color && v.binds(Field::Fill))
    {
        let (group, _) = split_name(&v.name);
        let name = match group {
            "" => t
                .collection_of(v.id)
                .map_or_else(|| "Colours".to_string(), |c| c.name.clone()),
            g => g.to_string(),
        };
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some((_, vars)) => vars.push(v.id),
            None => out.push((name, vec![v.id])),
        }
    }
    out
}

impl MastikApp {
    /// Chart `id`'s slot `colour` as bound: its variable and `%`; `None` when
    /// it holds a colour of its own.
    pub(crate) fn chart_binding(
        &self,
        id: NodeId,
        colour: ChartColour,
    ) -> Option<(mastik_core::VarId, f32)> {
        match fill_of(self.session.chart_drawn(id)?, colour)? {
            mastik_core::BrushSource::Bound { var, alpha } => Some((var, alpha)),
            mastik_core::BrushSource::Literal(_) => None,
        }
    }

    /// The charts a write to chart `id`'s slot `colour` lands on: every selected
    /// chart when `id` is one of a selection of charts and the colour is the
    /// chart's own, as the card's other edits write each; only `id` for a
    /// series or node colour, which belongs to that chart's table.
    pub(crate) fn chart_slot_targets(&self, id: NodeId, colour: ChartColour) -> Vec<NodeId> {
        // A series', a mark's or a reference's colour belongs to that chart.
        if matches!(
            colour,
            ChartColour::Series(_) | ChartColour::Node(_) | ChartColour::Reference(_)
        ) {
            return vec![id];
        }
        match self.selected_charts() {
            Some(ids) if ids.contains(&id) => ids,
            _ => vec![id],
        }
    }

    /// The `SetChart`s binding slot `colour` of chart `id` (and of the charts
    /// selected with it, [`Self::chart_slot_targets`]) to `var` at `alpha` (each
    /// one's `%` kept when `None`), or for `var` `None` detaching each to the
    /// colour it draws.
    pub(crate) fn chart_bind_tx(
        &self,
        id: NodeId,
        colour: ChartColour,
        var: Option<mastik_core::VarId>,
        alpha: Option<f32>,
    ) -> Transaction {
        let doc = &self.session.doc;
        let mut ops = Vec::new();
        for at in self.chart_slot_targets(id, colour) {
            let Some(chart) = doc.get(at).and_then(|n| n.chart()) else {
                continue;
            };
            // A slot left unset is bound too, as picking a colour writes it;
            // only a detach needs a colour to fall back to.
            let now = fill_of(chart, colour);
            let fill = match (var, now) {
                (Some(var), now) => mastik_core::BrushSource::Bound {
                    var,
                    alpha: alpha.unwrap_or(match &now {
                        Some(mastik_core::BrushSource::Bound { alpha, .. }) => *alpha,
                        Some(mastik_core::BrushSource::Literal(Brush::Solid(c))) => c.components[3],
                        _ => 1.0,
                    }),
                },
                (None, Some(now)) if now.is_bound() => {
                    doc.resolve_brush(at, &now).into_owned().into()
                }
                (None, _) => continue,
            };
            ops.push(Operation::SetChart {
                id: at,
                chart: Some(Box::new(with_fill(chart, colour, fill))),
            });
        }
        Transaction(ops)
    }

    /// The `SetChart`s setting the `%` of slot `colour` to `alpha` on chart `id`
    /// and the charts selected with it, each keeping its own variable; a slot
    /// holding a colour of its own is left alone, as a layer's paint is.
    pub(crate) fn chart_alpha_tx(
        &self,
        id: NodeId,
        colour: ChartColour,
        alpha: f32,
    ) -> Transaction {
        let doc = &self.session.doc;
        let ops = self
            .chart_slot_targets(id, colour)
            .into_iter()
            .filter_map(|at| {
                let chart = doc.get(at).and_then(|n| n.chart())?;
                let mastik_core::BrushSource::Bound { var, .. } = fill_of(chart, colour)? else {
                    return None;
                };
                let fill = mastik_core::BrushSource::Bound { var, alpha };
                Some(Operation::SetChart {
                    id: at,
                    chart: Some(Box::new(with_fill(chart, colour, fill))),
                })
            })
            .collect();
        Transaction(ops)
    }
}
