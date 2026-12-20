//! The rules a chart description and a chart's place in the document keep.

use super::{
    At, Axis, BarShape, Chart, Highlighted, MAX_AXIS_VALUE, MAX_CELL_CHARS, MAX_COLUMNS,
    MAX_PALETTE_GROUP, MAX_REFERENCES, MAX_ROWS, MAX_TEXT_CHARS, NumberFormat, Options, RoleText,
    Stacking,
};
use crate::id::NodeId;
use crate::node::{Node, NodeKind};
use rustc_hash::{FxHashMap, FxHashSet};

/// Whether a typed axis range can be drawn: both ends within
/// [`MAX_AXIS_VALUE`], the low below the high, and a span no thinner than a
/// billionth of its ends and never subnormal, so ticks can step across it.
/// The floor is relative: small-valued data takes a small range.
fn typed_range_ok((lo, hi): (f64, f64)) -> bool {
    lo.abs() <= MAX_AXIS_VALUE
        && hi.abs() <= MAX_AXIS_VALUE
        && lo < hi
        && hi - lo >= (1e-9 * lo.abs().max(hi.abs())).max(f64::MIN_POSITIVE)
}

/// Why a description is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChartRule {
    #[error("a chart table holds at most {MAX_ROWS} rows and {MAX_COLUMNS} columns")]
    TooLarge,
    #[error("a chart cell holds at most {MAX_CELL_CHARS} characters")]
    CellTooLong,
    #[error("a chart table's rows must each hold one cell per column")]
    RaggedRow,
    #[error("a chart table's column ids must be unique")]
    DuplicateColumn,
    #[error("a chart's mapping or series names a column its table does not have")]
    UnknownColumn,
    #[error("a chart's series are mapped and styled once each")]
    DuplicateSeries,
    #[error("a chart option is out of range")]
    BadOption,
    #[error("a chart's parts name a node twice or a role twice")]
    DuplicatePart,
    #[error("a chart holds at most {MAX_REFERENCES} references, each with its own id")]
    References,
    #[error("a chart reference is out of range")]
    BadReference,
    #[error(
        "a chart highlight names at most {MAX_ROWS} categories or series, each within {MAX_CELL_CHARS} characters"
    )]
    BadHighlight,
    #[error("lollipops don't stack: make the chart grouped first")]
    LollipopsStack,
}

impl Chart {
    /// The highlight's names and the references in shape: names within the
    /// cell limit, at most [`MAX_REFERENCES`] references with distinct ids,
    /// every number finite and every width in range.
    fn validate_annotations(&self) -> Result<(), ChartRule> {
        let name = |s: &String| s.chars().count() <= MAX_CELL_CHARS;
        let names = match &self.highlight.target {
            Highlighted::None => true,
            Highlighted::Categories(n) | Highlighted::Series(n) => {
                n.len() <= MAX_ROWS && n.iter().all(name)
            }
        };
        if !names {
            return Err(ChartRule::BadHighlight);
        }
        if self.references.len() > MAX_REFERENCES {
            return Err(ChartRule::References);
        }
        let mut ids = FxHashSet::default();
        for r in &self.references {
            if !ids.insert(r.id) {
                return Err(ChartRule::References);
            }
            let at_ok = |a: &At| match a {
                At::Value(v) => v.is_finite() && v.abs() <= MAX_AXIS_VALUE,
                At::Category(c) => name(c),
                _ => true,
            };
            let ok = at_ok(&r.at)
                && at_ok(&r.to)
                && r.label.chars().count() <= MAX_TEXT_CHARS
                && r.width.is_finite()
                && (0.0..=64.0).contains(&r.width);
            if !ok {
                return Err(ChartRule::BadReference);
            }
        }
        Ok(())
    }
}

impl Chart {
    /// Whether this description may be stored: the table's limits and shape, the
    /// mapping naming columns the table has, every number finite and in range.
    /// The same rule for an operation and the loader.
    pub fn validate(&self) -> Result<(), ChartRule> {
        let t = &self.table;
        if t.rows.len() > MAX_ROWS || t.columns.len() > MAX_COLUMNS {
            return Err(ChartRule::TooLarge);
        }
        let mut ids = FxHashSet::default();
        for c in &t.columns {
            if !ids.insert(c.id) {
                return Err(ChartRule::DuplicateColumn);
            }
            if c.name.chars().count() > MAX_CELL_CHARS {
                return Err(ChartRule::CellTooLong);
            }
        }
        for r in &t.rows {
            if r.len() != t.columns.len() {
                return Err(ChartRule::RaggedRow);
            }
            if r.iter().any(|c| c.chars().count() > MAX_CELL_CHARS) {
                return Err(ChartRule::CellTooLong);
            }
        }
        if self.mapping.columns().any(|c| !ids.contains(&c)) {
            return Err(ChartRule::UnknownColumn);
        }
        // A series is keyed by its column, so one mapped twice draws two parts
        // under every key.
        let mut mapped = FxHashSet::default();
        if !self.mapping.series.iter().all(|c| mapped.insert(*c)) {
            return Err(ChartRule::DuplicateSeries);
        }
        let mut styled = FxHashSet::default();
        for s in &self.series {
            if !ids.contains(&s.column) {
                return Err(ChartRule::UnknownColumn);
            }
            if !styled.insert(s.column) {
                return Err(ChartRule::DuplicateSeries);
            }
        }
        let mut names = FxHashSet::default();
        for n in &self.nodes {
            if !names.insert(n.name.as_str()) || n.name.chars().count() > MAX_CELL_CHARS {
                return Err(ChartRule::DuplicateSeries);
            }
        }
        self.options.validate()?;
        self.validate_annotations()?;
        let mut keys = FxHashSet::default();
        let mut nodes = FxHashSet::default();
        for (k, id) in &self.parts {
            if !keys.insert(*k) || !nodes.insert(*id) {
                return Err(ChartRule::DuplicatePart);
            }
        }
        if self
            .generated
            .is_some_and(|s| !s.iter().all(|v| v.is_finite() && *v >= 0.0))
        {
            return Err(ChartRule::BadOption);
        }
        Ok(())
    }
}

impl Options {
    /// Whether these options may be stored, on a chart or as a chart style's
    /// value: every number finite and in range, every text and list within its
    /// limit, and lollipops never stacked.
    pub(crate) fn validate(&self) -> Result<(), ChartRule> {
        let b = &self.bars;
        if b.shape == BarShape::Lollipops && b.stacking != Stacking::Apart {
            return Err(ChartRule::LollipopsStack);
        }
        let name = |s: &String| s.chars().count() <= MAX_CELL_CHARS;
        let w = &self.waterfall;
        let sizes = [b.stem, b.head]
            .iter()
            .all(|v| v.is_finite() && (0.0..=4096.0).contains(v));
        let wnames = w.totals.len() <= MAX_ROWS
            && w.totals.iter().all(name)
            && w.final_total.as_ref().is_none_or(name);
        let angle = self.radar.start_angle;
        let fade = self.fade.to;
        let radar = angle.is_finite()
            && (-360.0..=360.0).contains(&angle)
            && fade.is_finite()
            && (0.0..=100.0).contains(&fade);
        if !sizes || !wnames || !radar || self.palette_group.len() > MAX_PALETTE_GROUP {
            return Err(ChartRule::BadOption);
        }
        let len = |v: f64, max: f64| v.is_finite() && (0.0..=max).contains(&v);
        let unit = |v: f64| len(v, 1.0);
        let pct = |v: f64| len(v, 100.0);
        let px = |v: f64| len(v, crate::limits::GEOMETRY_LIMIT);
        let size = |v: f64| len(v, 4096.0);
        let text = |s: &str| s.chars().count() <= MAX_TEXT_CHARS;
        let format = |f: &NumberFormat| {
            f.decimals.is_none_or(|d| d <= 10) && text(&f.prefix) && text(&f.suffix)
        };
        let axis = |a: &Axis| {
            text(&a.title)
                && a.range.is_none_or(typed_range_ok)
                && a.tick_count.is_none_or(|n| (1..=100).contains(&n))
                && format(&a.format)
                && a.line_width > 0.0
                && size(a.line_width)
                && a.grid.width > 0.0
                && size(a.grid.width)
        };
        let role = |r: &RoleText| r.weight.is_none_or(|w| (1..=1000).contains(&w));
        let b = &self.bars;
        let l = &self.lines;
        let s = &self.slices;
        let p = &self.points;
        let f = &self.flows;
        let t = &self.text;
        let ok = pct(b.group_gap)
            && pct(b.bar_gap)
            && px(b.radius)
            && px(self.plot.radius)
            && size(self.stroke.width)
            && size(l.width)
            && size(l.point_size)
            && unit(l.area_opacity)
            && pct(s.hole)
            && len(s.pad_angle, 45.0)
            && px(s.radius)
            && s.start_angle.is_finite()
            && (-360.0..=360.0).contains(&s.start_angle)
            && s.group_below.is_none_or(pct)
            && size(p.size)
            && unit(p.opacity)
            && size(p.max_size)
            && size(f.node_width)
            && size(f.node_gap)
            && px(f.node_radius)
            && unit(f.opacity)
            && axis(&self.value_axis)
            && axis(&self.category_axis)
            && format(&self.values.format)
            && text(&t.family)
            && (1..=1000).contains(&t.weight)
            && [&t.tick, &t.value, &t.legend, &t.title]
                .into_iter()
                .all(role)
            && [t.tick_size, t.value_size, t.legend_size, t.title_size]
                .iter()
                .all(|v| *v > 0.0 && size(*v))
            && px(self.padding)
            && px(self.gap);
        if ok {
            Ok(())
        } else {
            Err(ChartRule::BadOption)
        }
    }
}

/// Why a chart may not sit where it is (`charts.md`, *Where a chart may sit*).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlacementRule {
    #[error("is a chart on a layer that is not a frame")]
    NotAFrame,
    /// Inside a main component, an instance, a kit main, a boolean or a mask.
    #[error("is a chart that can't be part of a component — flatten it first")]
    InComponent,
    #[error("is a chart that sets modes, width queries, guides or layout grids")]
    FrameSettings,
    /// A guide scoped to a frame the chart's regeneration writes and deletes.
    #[error("is part of a chart, which holds no guides")]
    GuideOnPart,
}

/// The chart rules over the whole document, after every transaction and on load:
/// a chart is a frame, outside any main, instance, kit main, boolean or mask, and
/// it sets no modes or width queries, holds no guides or layout grids and is not
/// a component set; and no guide is scoped to one of its parts, which its
/// regeneration deletes. Whole-document for `component::check`'s reason: moving a
/// chart's ancestor into a main dirties the ancestor, not the chart.
pub fn check(
    nodes: &FxHashMap<NodeId, Node>,
    vault: Option<NodeId>,
    guide_owners: impl IntoIterator<Item = NodeId>,
) -> Result<(), (NodeId, PlacementRule)> {
    let charts: Vec<&Node> = nodes.values().filter(|n| n.chart.is_some()).collect();
    if charts.is_empty() {
        return Ok(());
    }
    let owners: FxHashSet<NodeId> = guide_owners.into_iter().collect();
    for &o in &owners {
        let mut at = nodes.get(&o).and_then(|n| n.parent);
        while let Some(p) = at.and_then(|p| nodes.get(&p)) {
            if p.chart.is_some() {
                return Err((o, PlacementRule::GuideOnPart));
            }
            at = p.parent;
        }
    }
    for n in charts {
        if !matches!(n.kind, NodeKind::Artboard { .. }) {
            return Err((n.id, PlacementRule::NotAFrame));
        }
        if !n.grids.is_empty()
            || !n.modes.is_empty()
            || !n.queries.is_empty()
            || n.set.is_some()
            || owners.contains(&n.id)
        {
            return Err((n.id, PlacementRule::FrameSettings));
        }
        let mut at = Some(n);
        let mut first = true;
        while let Some(m) = at {
            let barred = m.component
                || m.link.is_some()
                || m.mask
                || Some(m.id) == vault
                || (!first && matches!(m.kind, NodeKind::Boolean { .. }));
            if barred {
                return Err((n.id, PlacementRule::InComponent));
            }
            first = false;
            at = m.parent.and_then(|p| nodes.get(&p));
        }
    }
    Ok(())
}
