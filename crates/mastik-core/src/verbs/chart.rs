//! The chart verbs, and a chart's settings read and written whole in the shapes
//! `set_chart` takes.

use super::*;

/// The chart kinds by the word a verb takes, in [`crate::chart::ChartKind::ALL`]'s order.
pub(super) const CHART_KINDS: &[&str] = &[
    "column",
    "bar",
    "line",
    "area",
    "pie",
    "scatter",
    "sankey",
    "waterfall",
    "radar",
];

/// The chart kind a [`CHART_KINDS`] word names; Column for none.
fn chart_kind(word: &str) -> crate::chart::ChartKind {
    CHART_KINDS
        .iter()
        .position(|w| *w == word)
        .map_or(crate::chart::ChartKind::Column, |i| {
            crate::chart::ChartKind::ALL[i]
        })
}

/// The chart the `node` argument names and a copy of its description.
pub(super) fn chart_of(
    ctx: &Ctx<'_>,
    a: &Args<'_>,
) -> Result<(NodeId, crate::chart::Chart), VerbError> {
    let id = a.node("node")?;
    let chart = node(ctx, id)?
        .chart()
        .ok_or_else(|| a.invalid("node", "not a chart"))?;
    Ok((id, chart.clone()))
}

/// `chart` with `set_chart`'s arguments `a` written over it, in the verb's order:
/// the kind, the mapping and options patched, the colours, the highlight and the
/// references, checked against the chart as it then stands.
fn chart_set(
    doc: &Document,
    a: &Args<'_>,
    mut chart: crate::chart::Chart,
) -> Result<crate::chart::Chart, VerbError> {
    if let Some(word) = a.choice("kind") {
        chart = chart.with_kind(chart_kind(word));
    }
    if let Some(patch) = a.get("mapping") {
        chart.mapping = patched(a, "mapping", &chart.mapping, patch)?;
    }
    if let Some(patch) = a.loose("options") {
        let palette = chart.options.palette;
        chart.options = patched(a, "options", &chart.options, &patch)?;
        // A null sets the default back, which adds a final total; an empty
        // name is how a caller turns it off.
        let w = &mut chart.options.waterfall;
        if w.final_total
            .as_deref()
            .is_some_and(|n| n.trim().is_empty())
        {
            w.final_total = None;
        }
        // A palette pick puts every colour back on it, as the card's does, but
        // keeps a *From variables* group the same patch names.
        if chart.options.palette != palette {
            let group = std::mem::take(&mut chart.options.palette_group);
            chart = crate::chart::with_palette(&chart, chart.options.palette);
            if patch.get("palette_group").is_some() {
                chart.options.palette_group = group;
            }
        }
    }
    if let Some(Value::Object(colours)) = a.get("colours") {
        for (mark, colour) in colours {
            chart = chart_colour(doc, a, &chart, mark, colour)?;
        }
    }
    if let Some(Value::Object(series)) = a.get("series") {
        for (mark, style) in series {
            chart = chart_series_style(a, &chart, mark, style)?;
        }
    }
    // Checked against the chart as the call leaves it, kind included.
    if a.nulled("highlight") {
        chart.highlight = Default::default();
    }
    if a.get("highlight").is_some() {
        let held = std::mem::replace(&mut chart.highlight, a.model("highlight")?);
        chart_names_known(a, &chart, &held.target)?;
    }
    if a.get("references").is_some() {
        chart.references = a.model("references")?;
    }
    chart_valid(a, &chart)?;
    Ok(chart)
}

/// The parts of a chart the `chart` value holds ([`chart_value`]), in order.
const CHART_VALUE_KEYS: [&str; 8] = [
    "kind",
    "mapping",
    "options",
    "colours",
    "series",
    "highlight",
    "references",
    "style",
];

/// `options` as the patch `set_chart` takes from a new chart's: only what
/// differs, colours as `"#rrggbb"`. `None` when every option is at its default.
/// The one reader of a chart's options for a script and the MCP snapshot alike.
pub fn chart_options_patch(options: &crate::chart::Options) -> Option<Value> {
    let mut own = chart_short(&serde_json::to_value(options).unwrap_or_default());
    // An off final total is written as the empty name `set_chart` reads as off:
    // its null would not survive a script (a Lua table holds no nil), and a
    // total left out goes back to the default one.
    if options.waterfall.final_total.is_none()
        && let Some(w) = own.get_mut("waterfall").and_then(Value::as_object_mut)
    {
        w.insert("final_total".into(), Value::from(""));
    }
    let base =
        chart_short(&serde_json::to_value(crate::chart::Options::default()).unwrap_or_default());
    differs_from(&own, &base)
}

/// Chart `id`'s settings in the shapes `set_chart` takes, for a script's `chart`
/// property: `kind` as its word, `mapping` by column id, `options` as the patch
/// from a new chart's, `colours` for each series or named mark with its own,
/// `series` for each series dashed, marked or hidden, `highlight` and
/// `references` when set, and `style`, the chart style it is
/// bound to, by name. Colours are `"#rrggbb"`, a bound mark colour its
/// variable's name. `None` on a layer that is not a chart. [`chart_whole`]
/// writes it back.
pub fn chart_value(doc: &Document, id: NodeId) -> Option<Value> {
    let node = doc.get(id)?;
    let chart = node.chart()?;
    let mut out = Map::new();
    let kind = crate::chart::ChartKind::ALL
        .iter()
        .position(|k| *k == chart.kind)
        .map_or("column", |i| CHART_KINDS[i]);
    out.insert("kind".into(), Value::from(kind));
    out.insert(
        "mapping".into(),
        serde_json::to_value(&chart.mapping).unwrap_or_default(),
    );
    if let Some(options) = chart_options_patch(&chart.options) {
        out.insert("options".into(), options);
    }
    let colours = chart_colours_value(doc, chart);
    if !colours.is_empty() {
        out.insert("colours".into(), Value::Object(colours));
    }
    let series = chart_series_value(chart);
    if !series.is_empty() {
        out.insert("series".into(), Value::Object(series));
    }
    if chart.highlight != crate::chart::Highlight::default() {
        let h = serde_json::to_value(&chart.highlight).unwrap_or_default();
        out.insert("highlight".into(), chart_short(&h));
    }
    if !chart.references.is_empty() {
        let r = serde_json::to_value(&chart.references).unwrap_or_default();
        out.insert("references".into(), chart_short(&r));
    }
    if let Some(style) = node.styles().chart.and_then(|s| doc.styles().get(s)) {
        out.insert("style".into(), Value::from(style.name.clone()));
    }
    Some(Value::Object(out))
}

/// The marks `chart` colours of its own, by the name `set_chart`'s `colours`
/// takes: a series by its column's name, or on a chart coloured by name each
/// named mark. A mark it no longer draws keeps its colour unread.
fn chart_colours_value(doc: &Document, chart: &crate::chart::Chart) -> Map<String, Value> {
    let mut out = Map::new();
    let mut put = |name: String, fill: &crate::variable::BrushSource| {
        out.insert(name, chart_colour_value(doc, fill));
    };
    match crate::chart::named_marks(chart) {
        Some(marks) => {
            for style in &chart.nodes {
                if let Some(fill) = &style.fill
                    && marks.iter().any(|(n, _)| *n == style.name)
                {
                    put(style.name.clone(), fill);
                }
            }
        }
        None => {
            for column in &chart.mapping.series {
                let fill = chart.series.iter().find(|s| s.column == *column);
                if let Some(fill) = fill.and_then(|s| s.fill.as_ref())
                    && let Some(name) = series_key(chart, *column)
                {
                    put(name, fill);
                }
            }
        }
    }
    out
}

/// One mark's colour as `set_chart`'s `colours` takes it: a plain colour as
/// `"#rrggbb"`, a colour variable bound whole by its name (by its id when the
/// name is not its alone), anything else in the model's own shape.
fn chart_colour_value(doc: &Document, fill: &crate::variable::BrushSource) -> Value {
    use crate::variable::BrushSource;
    match fill {
        BrushSource::Literal(crate::Brush::Solid(c)) => {
            if let Some(hex) = crate::words::nearest_hex_of(*c) {
                return Value::from(hex);
            }
        }
        BrushSource::Bound { var, alpha } if *alpha == 1.0 => {
            let id = serde_json::to_value(var).unwrap_or_default();
            return match doc.variables().get(*var) {
                Some(v) if id_named(doc, "variable", &v.name).ok() == Some(id.clone()) => {
                    Value::from(v.name.clone())
                }
                _ => id,
            };
        }
        _ => {}
    }
    serde_json::to_value(fill).unwrap_or_default()
}

/// `v`, a chart value in the model's own shape, with each plain colour under one
/// of [`CHART_COLOUR_KEYS`] written `"#rrggbb"`, at any depth: [`chart_hex`]'s
/// inverse.
fn chart_short(v: &Value) -> Value {
    fn brush(v: &mut Value) {
        if let Ok(crate::variable::BrushSource::Literal(crate::Brush::Solid(c))) =
            serde_json::from_value(v.clone())
            && let Some(hex) = crate::words::nearest_hex_of(c)
        {
            *v = Value::from(hex);
        }
    }
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                for (k, field) in m.iter_mut() {
                    if CHART_COLOUR_KEYS.contains(&k.as_str()) {
                        match &mut *field {
                            Value::Array(items) => items.iter_mut().for_each(brush),
                            other => brush(other),
                        }
                    }
                    walk(field);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let mut v = v.clone();
    walk(&mut v);
    v
}

/// The parts of `v` that differ from `base`, as a merge patch onto `base`: an
/// object holding every key of `base` (one struct, a field `base` skips at its
/// default set in `v`, or one enum variant) compared key by key, a key `base`
/// lacks taken whole, anything else whole. `None` when nothing differs.
fn differs_from(v: &Value, base: &Value) -> Option<Value> {
    match (v, base) {
        (Value::Object(own), Value::Object(b)) if b.keys().all(|k| own.contains_key(k)) => {
            let changed: Map<String, Value> = own
                .iter()
                .filter_map(|(k, x)| match b.get(k) {
                    Some(d) => differs_from(x, d).map(|x| (k.clone(), x)),
                    None => Some((k.clone(), x.clone())),
                })
                .collect();
            (!changed.is_empty()).then_some(Value::Object(changed))
        }
        _ => (v != base).then(|| v.clone()),
    }
}

/// The edit setting chart `id` to `value`, a table in [`chart_value`]'s shape,
/// whole: an option, colour, series style, highlight, reference or style it leaves out goes
/// back to a new chart's, while a `kind` or `mapping` left out is kept, so one
/// chart's look copies onto another that draws its own data. Checked as
/// `set_chart` checks its arguments; the refusal names the part at fault.
pub fn chart_whole(doc: &Document, id: NodeId, value: &Value) -> Result<Vec<Operation>, String> {
    use crate::chart::Options;
    let Value::Object(given) = value else {
        return Err("expected a table of the chart's settings".into());
    };
    if let Some(k) = given
        .keys()
        .find(|k| !CHART_VALUE_KEYS.contains(&k.as_str()))
    {
        return Err(format!(
            "a chart has no `{k}`; it holds `{}`",
            CHART_VALUE_KEYS.join("`, `")
        ));
    }
    let node = doc.get(id).ok_or("no such layer")?;
    let current = node.chart().ok_or("not a chart")?;
    let mut args = Map::new();
    args.insert("node".into(), Value::from(id.to_wire()));
    for k in ["kind", "colours", "highlight", "references"] {
        if let Some(v) = given.get(k).filter(|v| !v.is_null()) {
            args.insert(k.into(), v.clone());
        }
    }
    // The chart's own highlight is held across the write, so a name it already
    // keeps is not refused; one the value leaves out is cleared.
    args.entry("highlight").or_insert(Value::Null);
    // A whole mapping: each role it leaves out cleared.
    match given.get("mapping") {
        None | Some(Value::Null | Value::Object(_)) => {}
        Some(_) => return Err("`mapping`: expected a table of roles".into()),
    }
    if let Some(Value::Object(roles)) = given.get("mapping") {
        let mut mapping = Map::new();
        for role in ["category", "series", "size", "group", "from", "to", "value"] {
            mapping.insert(role.into(), roles.get(role).cloned().unwrap_or(Value::Null));
        }
        if let Some(k) = roles.keys().find(|k| !mapping.contains_key(*k)) {
            return Err(format!("`mapping`: a chart maps no role `{k}`"));
        }
        args.insert("mapping".into(), Value::Object(mapping));
    }
    // Options patched onto a new chart's on the palette it draws, so a palette
    // the value leaves out is a pick that puts the colours back, as the card's.
    let mut options = match given.get("options") {
        Some(Value::Object(o)) => o.clone(),
        None | Some(Value::Null) => Map::new(),
        Some(_) => return Err("`options`: expected a table".into()),
    };
    for k in ["palette", "palette_group"] {
        options.entry(k).or_insert(Value::Null);
    }
    args.insert("options".into(), Value::Object(options));
    let args = Value::Object(args);
    let verb = find("set_chart").ok_or("no `set_chart`")?;
    let named = |e: VerbError| match e {
        VerbError::Invalid { param, why, .. } => format!("`{param}`: {why}"),
        e => e.to_string(),
    };
    let args = by_names(doc, verb, &args).map_err(named)?;
    let a = Args::check(verb, &args).map_err(named)?;
    refuse_list_copies(doc, verb, &a).map_err(named)?;
    let mut base = current.clone();
    base.options = Options {
        palette: current.options.palette,
        palette_group: current.options.palette_group.clone(),
        ..Options::default()
    };
    base.references.clear();
    let mut chart = chart_set(doc, &a, base).map_err(named)?;
    // The marks the chart colours that the value leaves out go back on the
    // palette; a stale colour under a name nothing draws is kept.
    // Each given mark is compared under the key `kept` spells it by, so a series
    // given by its column id or a shared name is not reset.
    let kept = chart_colours_value(doc, &chart);
    let by_name = crate::chart::named_marks(&chart).is_some();
    let given_marks: Vec<String> = given
        .get("colours")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|c| c.keys())
        .map(|mark| match by_name {
            true => mark.clone(),
            false => series_named(&a, "colours", &chart, mark)
                .ok()
                .and_then(|c| series_key(&chart, c))
                .unwrap_or_else(|| mark.clone()),
        })
        .collect();
    for name in kept.keys().filter(|n| !given_marks.contains(*n)) {
        chart = chart_colour(doc, &a, &chart, name, &Value::Null).map_err(named)?;
    }
    // Each series styled whole: what its entry leaves out, and every series the
    // value names none for, back at the default.
    let whole = |style: Option<&Value>| {
        let mut w = serde_json::json!({ "dash": "Solid", "point": null, "visible": true });
        if let (Some(Value::Object(given)), Value::Object(into)) = (style, &mut w) {
            into.extend(given.clone());
        }
        w
    };
    let mut styled = Vec::new();
    match given.get("series") {
        None | Some(Value::Null) => {}
        Some(Value::Object(series)) => {
            for (mark, style) in series {
                if !style.is_object() {
                    return Err(format!(
                        "`series`: `{mark}`: expected {{ dash, point, visible }}"
                    ));
                }
                styled.push(series_named(&a, "series", &chart, mark).map_err(named)?);
                chart = chart_series_style(&a, &chart, mark, &whole(Some(style))).map_err(named)?;
            }
        }
        Some(_) => return Err("`series`: expected a table of series by name".into()),
    }
    for column in chart.mapping.series.clone() {
        if !styled.contains(&column) {
            let mark = column.0.to_string();
            chart = chart_series_style(&a, &chart, &mark, &whole(None)).map_err(named)?;
        }
    }
    let mut ops = Vec::new();
    if chart != *current {
        ops.push(Operation::SetChart {
            id,
            chart: Some(Box::new(chart)),
        });
    }
    let style = match given.get("style") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => {
            let found = serde_json::from_value::<StyleId>(Value::from(name.as_str()))
                .ok()
                .filter(|s| doc.styles().get(*s).is_some())
                .or_else(|| {
                    id_named(doc, "style", name)
                        .ok()
                        .and_then(|v| serde_json::from_value(v).ok())
                })
                .ok_or_else(|| format!("`style`: no style has the id or name `{name}`"))?;
            if doc.styles().get(found).map(|s| s.slot()) != Some(StyleSlot::Chart) {
                return Err(format!("`style`: `{name}` is not a chart style"));
            }
            Some(found)
        }
        Some(_) => return Err("`style`: expected a chart style's name".into()),
    };
    if node.styles().chart != style {
        ops.push(crate::style::bind_op(id, StyleSlot::Chart, style));
    }
    Ok(ops)
}

/// `chart` with `mark` drawn in `colour`: a series column by its name or id, or
/// a mark the chart colours by name (a slice, a group, a node), the colour
/// `"#rrggbb"`, a colour variable by id or name, bound, a brush in the model's
/// shape, or null for the palette's. A name the chart draws nothing under is
/// refused listing the ones it does, so a typo is not kept as a style nothing
/// reads.
fn chart_colour(
    doc: &Document,
    a: &Args<'_>,
    chart: &crate::chart::Chart,
    mark: &str,
    colour: &Value,
) -> Result<crate::chart::Chart, VerbError> {
    use crate::variable::BrushSource;
    let bad = |why: String| a.invalid("colours", why);
    let fill = match colour {
        Value::Null => None,
        Value::Object(_) => {
            let fill: BrushSource = serde_json::from_value(colour.clone())
                .map_err(|e| bad(format!("`{mark}`: {e}")))?;
            if let BrushSource::Bound { var, .. } = &fill
                && doc.variables().get(*var).map(|v| v.kind) != Some(VarKind::Color)
            {
                return Err(bad(format!("`{mark}`: it binds no colour variable")));
            }
            Some(fill)
        }
        _ => Some(chart_colour_named(doc, a, mark, colour)?),
    };
    if let Some(marks) = crate::chart::named_marks(chart) {
        if !marks.iter().any(|(n, _)| n == mark) {
            let names: Vec<_> = marks.iter().map(|(n, _)| format!("`{n}`")).collect();
            return Err(bad(format!(
                "this chart colours by name; `{mark}` is none of {}",
                names.join(", ")
            )));
        }
        return Ok(crate::chart::with_node_fill(chart, mark, fill));
    }
    let column = series_named(a, "colours", chart, mark)?;
    Ok(crate::chart::with_series_fill(chart, column, fill))
}

/// The series column `chart` draws under `mark`, its column's name or id,
/// refused as `param`'s fault listing the series when there is none.
fn series_named(
    a: &Args<'_>,
    param: &'static str,
    chart: &crate::chart::Chart,
    mark: &str,
) -> Result<crate::chart::ColumnId, VerbError> {
    chart
        .mapping
        .series
        .iter()
        .copied()
        .find(|c| {
            c.0.to_string() == mark || chart.table.column(*c).is_some_and(|col| col.name == mark)
        })
        .ok_or_else(|| {
            let names: Vec<_> = chart
                .mapping
                .series
                .iter()
                .filter_map(|c| chart.table.column(*c))
                .map(|c| format!("`{}`", c.name))
                .collect();
            a.invalid(
                param,
                format!("`{mark}` is no series; the series are {}", names.join(", ")),
            )
        })
}

/// `chart` with series `mark`'s style patched by `style`: its `dash`, its
/// `point` (null for the chart's own shape) and whether it is `visible`, each
/// word in any case. A series with no style yet takes one only when the patch
/// leaves it other than the default, so writing the defaults changes nothing.
fn chart_series_style(
    a: &Args<'_>,
    chart: &crate::chart::Chart,
    mark: &str,
    style: &Value,
) -> Result<crate::chart::Chart, VerbError> {
    use crate::chart::{Dash, PointShape, SeriesStyle};
    let bad = |why: String| a.invalid("series", format!("`{mark}`: {why}"));
    let column = series_named(a, "series", chart, mark)?;
    let Value::Object(fields) = style else {
        return Err(bad("expected { dash, point, visible }".into()));
    };
    let word = |v: &Value, words: &[&str]| -> Result<usize, VerbError> {
        v.as_str()
            .and_then(|s| words.iter().position(|w| w.eq_ignore_ascii_case(s)))
            .ok_or_else(|| bad(format!("expected one of {}", words.join(", "))))
    };
    let mut next = chart
        .series
        .iter()
        .find(|s| s.column == column)
        .cloned()
        .unwrap_or(SeriesStyle {
            column,
            fill: None,
            visible: true,
            dash: Dash::default(),
            point: None,
        });
    for (k, v) in fields {
        match k.as_str() {
            "dash" => {
                next.dash = [Dash::Solid, Dash::Dashed, Dash::Dotted]
                    [word(v, &["Solid", "Dashed", "Dotted"])?];
            }
            "point" if v.is_null() => next.point = None,
            "point" => {
                let shapes = [
                    PointShape::Circle,
                    PointShape::Square,
                    PointShape::Diamond,
                    PointShape::Triangle,
                ];
                next.point = Some(shapes[word(v, &["Circle", "Square", "Diamond", "Triangle"])?]);
            }
            "visible" => {
                next.visible = v
                    .as_bool()
                    .ok_or_else(|| bad("`visible` is true or false".into()))?;
            }
            other => {
                return Err(bad(format!(
                    "a series has no `{other}`; it has `dash`, `point` and `visible`"
                )));
            }
        }
    }
    let mut out = chart.clone();
    match out.series.iter_mut().find(|s| s.column == column) {
        Some(s) => *s = next,
        None if next.visible && next.dash == Dash::default() && next.point.is_none() => {}
        None => out.series.push(next),
    }
    Ok(out)
}

/// The styles `chart` gives its series other than the default, by the name
/// `set_chart`'s `series` takes: a column's name, its id when two share it.
fn chart_series_value(chart: &crate::chart::Chart) -> Map<String, Value> {
    let mut out = Map::new();
    for column in &chart.mapping.series {
        let Some(s) = chart.series.iter().find(|s| s.column == *column) else {
            continue;
        };
        let mut style = Map::new();
        if s.dash != crate::chart::Dash::default() {
            style.insert(
                "dash".into(),
                serde_json::to_value(s.dash).unwrap_or_default(),
            );
        }
        if let Some(p) = s.point {
            style.insert("point".into(), serde_json::to_value(p).unwrap_or_default());
        }
        if !s.visible {
            style.insert("visible".into(), Value::Bool(false));
        }
        if !style.is_empty()
            && let Some(name) = series_key(chart, *column)
        {
            out.insert(name, Value::Object(style));
        }
    }
    out
}

/// The name `set_chart` takes for series `column`: its column's name, or its id
/// when another column shares the name, which would pick the first.
fn series_key(chart: &crate::chart::Chart, column: crate::chart::ColumnId) -> Option<String> {
    let col = chart.table.column(column)?;
    let shared = chart.table.columns.iter().filter(|c| c.name == col.name);
    Some(match shared.count() {
        1 => col.name.clone(),
        _ => column.0.to_string(),
    })
}

/// One mark's colour written as a string: `"#rrggbb"`, or a colour variable by
/// id or name, bound whole.
fn chart_colour_named(
    doc: &Document,
    a: &Args<'_>,
    mark: &str,
    colour: &Value,
) -> Result<crate::variable::BrushSource, VerbError> {
    use crate::variable::BrushSource;
    let bad = |why: String| a.invalid("colours", why);
    let text = colour.as_str().ok_or_else(|| {
        bad(format!(
            "`{mark}`: a colour is \"#rrggbb\", a variable, or null for the palette's"
        ))
    })?;
    Ok(match loose::hex_colour(text) {
        Some(c) => BrushSource::Literal(crate::Brush::Solid(c)),
        None => {
            let id = serde_json::from_value::<VarId>(Value::from(text))
                .ok()
                .filter(|id| doc.variables().get(*id).is_some())
                .or_else(|| {
                    id_named(doc, "variable", text)
                        .ok()
                        .and_then(|v| serde_json::from_value(v).ok())
                })
                .ok_or_else(|| {
                    bad(format!(
                        "`{mark}`: `{text}` is no \"#rrggbb\" colour and no variable"
                    ))
                })?;
            if doc.variables().get(id).map(|v| v.kind) != Some(VarKind::Color) {
                return Err(bad(format!("`{mark}`: `{text}` is not a colour variable")));
            }
            BrushSource::Bound {
                var: id,
                alpha: 1.0,
            }
        }
    })
}

/// `chart`, refused as `SetChart` would refuse it, the reason said as a fault of
/// the table, the mapping or the options a caller sent.
pub(super) fn chart_valid(a: &Args<'_>, chart: &crate::chart::Chart) -> Result<(), VerbError> {
    use crate::chart::ChartRule as R;
    chart.validate().map_err(|rule| {
        let param = match rule {
            R::UnknownColumn => "mapping",
            R::BadOption | R::LollipopsStack => "options",
            R::References | R::BadReference => "references",
            R::BadHighlight => "highlight",
            R::TooLarge
            | R::CellTooLong
            | R::RaggedRow
            | R::DuplicateColumn
            | R::DuplicateSeries
            | R::DuplicatePart => "table",
        };
        let param = if a.verb.params.iter().any(|p| p.name == param) {
            param
        } else {
            "node"
        };
        a.invalid(param, rule)
    })
}

/// The fields of a chart's options, highlight and references that hold a colour
/// as a brush.
const CHART_COLOUR_KEYS: [&str; 10] = [
    "colour",
    "ink",
    "fill",
    "below_zero",
    "stem_colour",
    "increase",
    "decrease",
    "total",
    "muted",
    "palette_group",
];

/// `v`, a chart value, with each `"#rrggbb"` string under one of
/// [`CHART_COLOUR_KEYS`] (or in a list there) written as the literal colour a
/// chart's brush reads, at any depth.
pub(super) fn chart_hex(v: &Value) -> Value {
    fn brush(v: &mut Value) {
        if let Value::String(s) = v
            && let Some(c) = loose::hex_colour(s)
        {
            let b = crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
            *v = serde_json::to_value(b).unwrap_or_default();
        }
    }
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                for (k, field) in m.iter_mut() {
                    if CHART_COLOUR_KEYS.contains(&k.as_str()) {
                        match &mut *field {
                            Value::Array(items) => items.iter_mut().for_each(brush),
                            other => brush(other),
                        }
                    }
                    walk(field);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let mut v = v.clone();
    walk(&mut v);
    v
}

/// `settled` with the nulls of `patch`, the merge patch it was settled from
/// without them, put back where `patch` writes them.
pub(super) fn nulls_back(settled: &mut Value, patch: &Value) {
    if let (Value::Object(into), Value::Object(from)) = (settled, patch) {
        for (k, v) in from {
            if v.is_null() {
                into.insert(k.clone(), Value::Null);
            } else if let Some(inner) = into.get_mut(k) {
                nulls_back(inner, v);
            }
        }
    }
}

/// Refuse a highlight naming a category or series `chart` draws nothing under,
/// listing the ones it does, or a target its kind does not light. A name
/// `held` already names is kept, as the model keeps a name the data lost.
fn chart_names_known(
    a: &Args<'_>,
    chart: &crate::chart::Chart,
    held: &crate::chart::Highlighted,
) -> Result<(), VerbError> {
    use crate::chart::{ChartKind, Highlighted};
    let t = &chart.table;
    let (by_categories, by_series) = chart.kind.highlights();
    let kind = match chart.kind {
        ChartKind::Sankey => "Sankey".to_string(),
        k => k.label().to_lowercase(),
    };
    // A highlight the chart already holds is written back as it stands, though its
    // kind no longer lights it: a kind switch keeps the highlight.
    if chart.highlight.target == *held {
        return Ok(());
    }
    match &chart.highlight.target {
        Highlighted::Categories(_) if !by_categories => {
            return Err(a.invalid(
                "highlight",
                match by_series {
                    true => format!("a {kind} highlights series, not categories"),
                    false => format!("a {kind} draws no highlight"),
                },
            ));
        }
        Highlighted::Series(_) if !by_series => {
            return Err(a.invalid(
                "highlight",
                match by_categories {
                    true => format!("a {kind} highlights categories, not series"),
                    false => format!("a {kind} draws no highlight"),
                },
            ));
        }
        _ => {}
    }
    let held: &[String] = match (&chart.highlight.target, held) {
        (Highlighted::Categories(_), Highlighted::Categories(h))
        | (Highlighted::Series(_), Highlighted::Series(h)) => h,
        _ => &[],
    };
    let (asked, known, what): (&Vec<String>, Vec<String>, &str) = match &chart.highlight.target {
        Highlighted::None => return Ok(()),
        Highlighted::Categories(n) => {
            let at = chart.mapping.category.and_then(|c| t.index_of(c));
            let known = t
                .rows
                .iter()
                .filter_map(|r| at.map(|c| r[c].trim().to_string()))
                .filter(|s| !s.is_empty())
                .chain(crate::chart::waterfall_steps(chart))
                .collect();
            (n, known, "categories")
        }
        Highlighted::Series(n) => {
            let known = chart
                .mapping
                .series
                .iter()
                .filter_map(|c| t.column(*c).map(|c| c.name.clone()))
                // A grouped scatter's groups; a pie's or a Sankey's named
                // marks light nothing by series.
                .chain(
                    crate::chart::named_marks(chart)
                        .filter(|_| chart.kind == ChartKind::Scatter)
                        .into_iter()
                        .flatten()
                        .map(|(n, _)| n),
                )
                .collect();
            (n, known, "series")
        }
    };
    if let Some(bad) = asked
        .iter()
        .find(|n| !known.contains(n) && !held.contains(n))
    {
        // A waterfall's steps repeat its rows' names; each is listed once.
        let mut list: Vec<String> = Vec::new();
        for n in &known {
            let n = format!("`{n}`");
            if !list.contains(&n) {
                list.push(n);
            }
        }
        return Err(a.invalid(
            "highlight",
            format!("`{bad}` is none of the chart's {what}: {}", list.join(", ")),
        ));
    }
    Ok(())
}

/// A chart options patch with the old names still read written under the new
/// ones: `dark` as the theme it names (a patch naming `theme` too keeps that),
/// `outline` as the mark stroke, a pie's `sort` as its order.
pub(super) fn dark_as_theme(patch: &Value) -> Value {
    let mut wrapped = serde_json::json!({ "options": patch });
    crate::io::migrate::renamed_chart_options(&mut wrapped);
    let mut patch = wrapped["options"].take();
    if let Some(o) = patch.as_object_mut()
        && let Some(dark) = o.remove("dark")
        && !o.contains_key("theme")
    {
        let theme = if dark.as_bool() == Some(true) {
            "Dark"
        } else {
            "Light"
        };
        o.insert("theme".into(), Value::from(theme));
    }
    patch
}

/// `own` with `patch` merged over it as a JSON merge patch (RFC 7396): an object
/// merges key by key, a null sets the key back to its value in `T::default()`
/// (not a nested struct's own default, which may differ), anything else
/// replaces it.
fn patched<T: serde::Serialize + serde::de::DeserializeOwned + Default>(
    a: &Args<'_>,
    param: &'static str,
    own: &T,
    patch: &Value,
) -> Result<T, VerbError> {
    fn merge(into: &mut Value, patch: &Value, default: Option<&Value>) {
        match (into, patch) {
            // One enum variant written over another (a colour bound, `{"var": …}`,
            // over `{"Solid": …}`) replaces it; merged, it would hold both. One
            // side is a variant, a single capitalised key, which a struct's field
            // never is, so a struct that skips its empty fields still merges.
            (Value::Object(into), Value::Object(patch))
                if [&*into, patch].iter().any(|m| {
                    m.len() == 1
                        && m.keys()
                            .all(|k| k.starts_with(|c: char| c.is_ascii_uppercase()))
                }) && patch
                    .iter()
                    .all(|(k, v)| !v.is_null() && !into.contains_key(k)) =>
            {
                *into = patch.clone();
            }
            (Value::Object(into), Value::Object(patch)) => {
                for (k, v) in patch {
                    let default = default.and_then(|d| d.get(k));
                    if v.is_null() {
                        match default {
                            Some(d) => into.insert(k.clone(), d.clone()),
                            None => into.remove(k),
                        };
                    } else {
                        merge(into.entry(k.clone()).or_insert(Value::Null), v, default);
                    }
                }
            }
            (into, patch) => *into = patch.clone(),
        }
    }
    let mut v = serde_json::to_value(own).map_err(|e| a.invalid(param, e))?;
    let default = serde_json::to_value(T::default()).map_err(|e| a.invalid(param, e))?;
    merge(&mut v, patch, Some(&default));
    serde_json::from_value(v).map_err(|e| a.invalid(param, e))
}

/// Answers `insert_chart`.
pub(super) fn insert_chart(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let parent = a.node("parent")?;
    let count = node(ctx, parent)?.children().len();
    let kind = chart_kind(a.choice("kind").unwrap_or_default());
    let mut chart = crate::chart::Chart::sample(kind);
    if let Some(table) = a.model_opt::<crate::chart::Table>("table")? {
        chart.mapping = crate::chart::Mapping::guess(kind, &table);
        chart.table = table;
    }
    if let Some(mapping) = a.model_opt("mapping")? {
        chart.mapping = mapping;
    }
    chart_valid(a, &chart)?;
    let mut size = [480.0, 280.0];
    for (i, p) in ["width", "height"].into_iter().enumerate() {
        match a.number(p) {
            Some(v) if v <= 0.0 || v > crate::limits::GEOMETRY_LIMIT => {
                let why = format!(
                    "a side is more than 0 and at most {}",
                    crate::limits::GEOMETRY_LIMIT
                );
                return Err(a.invalid(p, why));
            }
            Some(v) => size[i] = v,
            None => {}
        }
    }
    let at = kurbo::Vec2::new(a.number("x").unwrap_or(0.0), a.number("y").unwrap_or(0.0));
    let id = ctx.ids.mint();
    let mut ops = vec![Operation::CreateNode {
        id,
        parent,
        index: a.index("index").unwrap_or(count).min(count),
        kind: NodeKind::Artboard {
            size: kurbo::Size::new(size[0], size[1]),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(a.text("name").unwrap_or("Chart").to_owned()),
    }];
    // On white, as the chart tool makes one, but none inside a painted frame.
    if let Some(ground) = crate::chart::starting_ground(ctx.doc, parent) {
        ops.push(Operation::SetFills {
            id,
            fills: crate::item::keyed_by_position([crate::node::Fill {
                brush: crate::Brush::Solid(ground).into(),
                visible: true,
            }]),
        });
    }
    ops.push(Operation::SetChart {
        id,
        chart: Some(Box::new(chart)),
    });
    let mut tx = Transaction(ops);
    super::structure::place_past_groups(ctx, a, &mut tx, id, parent);
    Ok(Done::made(tx, vec![id]))
}

/// Answers `set_chart`.
pub(super) fn set_chart(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (id, chart) = chart_of(ctx, a)?;
    if [
        "kind",
        "mapping",
        "options",
        "colours",
        "series",
        "highlight",
        "references",
    ]
    .iter()
    .all(|p| a.get(p).is_none())
        && !a.nulled("highlight")
    {
        return Err(VerbError::Nothing(
            "`set_chart` changes `kind`, `mapping`, `options`, `colours`, `series`, `highlight` or `references`",
        ));
    }
    let chart = chart_set(ctx.doc, a, chart)?;
    Ok(Done::ops(vec![Operation::SetChart {
        id,
        chart: Some(Box::new(chart)),
    }]))
}

/// Answers `flatten_chart`.
pub(super) fn flatten_chart(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ops = a
        .layers(ctx.doc, "nodes")?
        .into_iter()
        .map(|id| {
            crate::chart::flatten_ops(ctx.doc, id)
                .ok_or_else(|| a.invalid("nodes", format!("`{}` is not a chart", id.to_wire())))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Done::ops(ops.into_iter().flatten().collect()))
}
