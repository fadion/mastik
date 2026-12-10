//! Scatter and bubble charts: their series read as clouds of points.

use super::*;

/// The id a scatter's `n`th group draws under. It may equal a column id, which
/// a grouped scatter keys nothing by.
fn group_id(n: usize) -> u32 {
    super::MAX_COLUMNS as u32 + n as u32
}

/// A scatter's series: X read off the category column as numbers (a row whose
/// X is not a number left out and said), Y off each series column, or off the
/// first split by the group column; a bubble's size off the size column, a row
/// with none left out.
pub(super) fn scatter_clouds(chart: &Chart, data: &mut Data) -> Vec<Cloud> {
    let t = &chart.table;
    let m = &chart.mapping;
    let xs: Vec<Option<f64>> = data.categories.iter().map(|c| parse_number(c)).collect();
    let rows = read_rows(chart);
    let mut left = Vec::new();
    for (i, x) in xs.iter().enumerate() {
        if x.is_none() {
            left.push(format!(
                "Row {}: “{}” is not a number",
                rows[i] + 1,
                data.categories[i]
            ));
        }
    }
    let column = |id: Option<ColumnId>| -> Vec<Option<String>> {
        let at = id.and_then(|c| t.index_of(c));
        rows.iter()
            .map(|r| at.map(|a| t.rows[*r][a].trim().to_string()))
            .collect()
    };
    let sizes: Vec<Option<f64>> = column(m.size)
        .into_iter()
        .map(|c| c.and_then(|c| parse_number(&c)))
        .collect();
    let bubble = m.size.is_some();
    // Why a bubble's row is left out: no size, or one below zero, which has no
    // area to draw.
    let no_area = |i: usize| -> Option<String> {
        match sizes[i] {
            None => Some(format!("Row {}: no size", rows[i] + 1)),
            Some(s) if s < 0.0 => Some(format!("Row {}: a negative size", rows[i] + 1)),
            Some(_) => None,
        }
    };
    let shape_of = |col: ColumnId| {
        chart
            .series
            .iter()
            .find(|s| s.column == col)
            .and_then(|s| s.point)
            .unwrap_or(chart.options.points.shape)
    };
    let mut out = Vec::new();
    let groups = column(m.group);
    match (m.group.is_some(), data.series.first()) {
        (true, Some(s)) => {
            let mut names: Vec<String> = Vec::new();
            for (i, g) in groups.iter().enumerate() {
                let g = g.clone().unwrap_or_default();
                let n = match names.iter().position(|n| *n == g) {
                    Some(n) => n,
                    None => {
                        names.push(g.clone());
                        let name = if g.is_empty() { NO_GROUP.into() } else { g };
                        out.push(Cloud {
                            id: group_id(names.len() - 1),
                            fill: named_fill(chart, &name)
                                .unwrap_or_else(|| place_fill(chart, names.len() - 1)),
                            name,
                            shape: shape_of(s.column),
                            points: Vec::new(),
                        });
                        names.len() - 1
                    }
                };
                if let (Some(x), Some(y)) = (xs[i], s.values[i]) {
                    if let Some(why) = no_area(i).filter(|_| bubble) {
                        left.push(why);
                        continue;
                    }
                    out[n].points.push((x, y, sizes[i], rows[i]));
                }
            }
        }
        _ => {
            // A row with no size is said once, however many series it holds.
            let mut sizeless = vec![false; rows.len()];
            for s in &data.series {
                let mut points = Vec::new();
                for (i, y) in s.values.iter().enumerate() {
                    if let (Some(x), Some(y)) = (xs[i], y) {
                        if let Some(why) = no_area(i).filter(|_| bubble) {
                            if !std::mem::replace(&mut sizeless[i], true) {
                                left.push(why);
                            }
                            continue;
                        }
                        points.push((x, *y, sizes[i], rows[i]));
                    }
                }
                out.push(Cloud {
                    id: s.column.0,
                    name: s.name.clone(),
                    fill: s.fill.clone(),
                    shape: shape_of(s.column),
                    points,
                });
            }
        }
    }
    data.left_out.extend(left);
    out
}

/// A scatter or bubble chart: numbers on both axes, each series' points at
/// their place, kept at their size as the plot resizes.
pub(super) fn scatter(
    chart: &Chart,
    data: &Data,
    clouds: &[Cloud],
    body: Size,
    body_at: Point,
    out: &mut Out,
) -> Result<(), Refusal> {
    let o = &chart.options;
    let p = &o.points;
    let all = || clouds.iter().flat_map(|c| c.points.iter());
    let span = |f: fn(&ScatterPoint) -> f64| {
        let (lo, hi) = all()
            .map(f)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
        if lo.is_finite() { (lo, hi) } else { (0.0, 1.0) }
    };
    let (x_lo, x_hi) = span(|p| p.0);
    let (y_lo, y_hi) = span(|p| p.1);
    let spec = AxisSpec {
        horizontal: false,
        lo: y_lo,
        hi: y_hi,
        zero: false,
        percent: false,
        x: Some((x_lo, x_hi)),
        ends: Vec::new(),
    };
    let ax = axes(chart, data, body, body_at, out, spec);
    ax.reference_bands(chart, data, out);
    let plot = ax.plot;
    let xt = ax.x.as_ref().expect("a scatter's X axis is numeric");
    let largest = all()
        .filter_map(|p| p.2)
        .fold(0.0f64, |a, v| a.max(v.abs()));
    for c in clouds {
        let series_key = key(PartRole::Series, c.id, 0);
        out.frame_pinned(
            series_key,
            Some(ax.plot_key),
            &format!("Series {}", c.name),
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        if let Some(p) = out.parts.last_mut() {
            p.clip = ax.cut;
        }
        for (x, y, size, row) in &c.points {
            let at = Point::new(xt.t(*x) * plot.width, (1.0 - ax.t.t(*y)) * plot.height);
            // A bubble's area follows its size, so its side follows the root.
            let d = match size {
                Some(s) if largest > 0.0 => (p.max_size * (s.abs() / largest).sqrt()).max(1.0),
                _ => p.size,
            };
            let bx = Rect::from_center_size(at, (d, d));
            let kind = point_kind(c.shape, bx.size());
            let (fills, strokes) = mark_paint(o, &c.fill, &out.ground);
            out.parts.push(Part {
                key: key(PartRole::Point, c.id, *row as u32),
                parent: Some(series_key),
                name: format!("{} · row {}", c.name, row + 1),
                kind,
                transform: Affine::translate(bx.origin().to_vec2()),
                fills,
                strokes,
                opacity: p.opacity as f32,
                insets: centred(
                    at.x / plot.width.max(1e-9) * 100.0,
                    at.y / plot.height.max(1e-9) * 100.0,
                ),
                display: None,
                item: LayoutItem::default(),
                clip: false,
            });
        }
    }
    ax.reference_lines(chart, data, out);
    ax.category_labels(data, out);
    Ok(())
}
