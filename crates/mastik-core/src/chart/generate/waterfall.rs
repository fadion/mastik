//! The waterfall chart: its walk over the first series and its steps' bars.

use super::*;

/// A waterfall step's colour: set, else its starting colour for the theme drawn.
pub(super) fn step_fill(chart: &Chart, step: super::Step) -> BrushSource {
    let w = &chart.options.waterfall;
    let own = match step {
        super::Step::Increase => &w.increase,
        super::Step::Decrease => &w.decrease,
        super::Step::Total => &w.total,
    };
    own.clone().unwrap_or_else(|| {
        BrushSource::Literal(crate::Brush::Solid(super::Waterfall::starting(
            step,
            chart.drawn_dark(),
        )))
    })
}

/// A waterfall step kind's name, as the legend shows it: the colours belong to
/// the kind, so what is said of a colour names the kind.
pub(super) fn step_word(step: super::Step) -> &'static str {
    match step {
        super::Step::Increase => "Increase",
        super::Step::Decrease => "Decrease",
        super::Step::Total => "Total",
    }
}

/// A waterfall's walk over the first series shown: each step from the running
/// total to the total plus its value, each named total from zero to the
/// running total (its own cell ignored, and said when it disagrees), and the
/// final total the chart adds after the last row.
pub(super) fn walk(chart: &Chart, data: &Data, left_out: &mut Vec<String>) -> Vec<WalkStep> {
    let w = &chart.options.waterfall;
    let Some(s) = data.series.first() else {
        return Vec::new();
    };
    let mut running = 0.0;
    let mut steps = Vec::new();
    for (c, name) in data.categories.iter().enumerate() {
        if w.totals.iter().any(|t| t == name) {
            if let Some(v) = s.values[c]
                && (v - running).abs() > 1e-9 * v.abs().max(1.0)
            {
                let f = &chart.options.values.format;
                let d = |x: f64| scale::format(x, f, scale::decimals_of(x).min(3));
                left_out.push(format!(
                    "{name}: the table says {}, the steps sum to {}",
                    d(v),
                    d(running)
                ));
            }
            steps.push(WalkStep {
                name: name.clone(),
                step: super::Step::Total,
                from: 0.0,
                to: running,
                category: Some(c),
            });
            continue;
        }
        let Some(v) = s.values[c] else { continue };
        steps.push(WalkStep {
            name: name.clone(),
            step: if v >= 0.0 {
                super::Step::Increase
            } else {
                super::Step::Decrease
            },
            from: running,
            to: running + v,
            category: Some(c),
        });
        running += v;
    }
    if let Some(name) = w.final_total.as_ref().filter(|n| !n.trim().is_empty()) {
        steps.push(WalkStep {
            name: name.clone(),
            step: super::Step::Total,
            from: 0.0,
            to: running,
            category: None,
        });
    }
    steps
}

/// A waterfall: the walk's bars on a band axis, each in its step's colour,
/// connectors from each bar's end to the next one's start, and value labels
/// signed for a step and plain for a total.
pub(super) fn waterfall(
    chart: &Chart,
    data: &Data,
    body: Size,
    body_at: Point,
    out: &mut Out,
) -> Result<(), Refusal> {
    let o = &chart.options;
    let w = &o.waterfall;
    let horizontal = w.horizontal;
    let steps = walk(chart, data, &mut out.left_out);
    if steps.len() > super::MAX_MARKS {
        return Err(Refusal::TooManyMarks {
            count: steps.len(),
            what: "steps",
        });
    }
    if data.series.len() > 1 {
        let name = &data.series[0].name;
        out.left_out.push(format!("Draws {name} only"));
    }
    let (lo, hi) = steps
        .iter()
        .flat_map(|s| [s.from, s.to])
        .fold((0.0f64, 0.0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
    // The axes read the walk's names as categories and its ends as values.
    let walked = Data {
        categories: steps.iter().map(|s| s.name.clone()).collect(),
        series: data
            .series
            .first()
            .map(|s| SeriesData {
                column: s.column,
                name: s.name.clone(),
                fill: s.fill.clone(),
                values: steps.iter().map(|st| Some(st.to - st.from)).collect(),
            })
            .into_iter()
            .collect(),
        left_out: Vec::new(),
        by_category: Vec::new(),
    };
    let spec = AxisSpec {
        horizontal,
        lo,
        hi,
        zero: true,
        percent: false,
        x: None,
        ends: Vec::new(),
    };
    let ax = axes(chart, &walked, body, body_at, out, spec);
    ax.reference_bands(chart, &walked, out);
    let (plot, plot_key, across_len) = (ax.plot, ax.plot_key, ax.across_len.max(1e-9));
    let col = data.series.first().map_or(0, |s| s.column.0);
    let series_key = key(PartRole::Series, col, 0);
    out.frame_pinned(
        series_key,
        Some(plot_key),
        "Steps",
        Rect::from_origin_size(Point::ZERO, plot),
        None,
        LayoutItem::default(),
        fill_insets(),
    );
    let band = ax.band;
    let group = band * (1.0 - (o.bars.group_gap / 100.0).clamp(0.0, 0.95));
    // Held to the plot: past a typed range a step ends at the plot's edge.
    let share = |v: f64| ax.t.t(v).clamp(0.0, 1.0);
    // A step's box, as shares of the plot (across, along) and in plot units.
    let place = |c: usize, a: f64, b: f64| -> (Rect, Insets) {
        let a0 = c as f64 * band + (band - group) / 2.0;
        let a1 = a0 + group;
        let (s0, s1) = (share(a.min(b)), share(a.max(b)));
        let (x0, x1, y0, y1) = if horizontal {
            (s0, s1, a0 / across_len, a1 / across_len)
        } else {
            (a0 / across_len, a1 / across_len, 1.0 - s1, 1.0 - s0)
        };
        (
            Rect::new(
                x0 * plot.width,
                y0 * plot.height,
                x1 * plot.width,
                y1 * plot.height,
            ),
            Insets {
                left: pct(x0 * 100.0),
                right: pct((1.0 - x1) * 100.0),
                top: pct(y0 * 100.0),
                bottom: pct((1.0 - y1) * 100.0),
                margin_auto: AutoMargins::default(),
            },
        )
    };
    let mut boxes = Vec::new();
    for (c, s) in steps.iter().enumerate() {
        let (bx, insets) = place(c, s.from, s.to);
        let r = o
            .bars
            .radius
            .min(bx.width() / 2.0)
            .min(bx.height() / 2.0)
            .max(0.0);
        out.rect(
            key(PartRole::Bar, col, c as u32),
            series_key,
            format!("Step {}", s.name),
            bx,
            Spec {
                fill: step_fill(chart, s.step),
                radii: RoundedRectRadii::from_single_radius(r),
                insets,
            },
        );
        out.as_mark(o);
        // From the step's far end to its near one, as a bar fades to its baseline.
        let up = s.to >= s.from;
        let (w, h) = (bx.width(), bx.height());
        let (full, faint) = match (horizontal, up) {
            (true, true) => (Point::new(w, 0.0), Point::ZERO),
            (true, false) => (Point::ZERO, Point::new(w, 0.0)),
            (false, true) => (Point::ZERO, Point::new(0.0, h)),
            (false, false) => (Point::new(0.0, h), Point::ZERO),
        };
        fade_last(out, o, full, faint, step_word(s.step));
        boxes.push(bx);
    }
    // Connectors: from each bar's end across to the next bar, at that end.
    if w.connectors && steps.len() > 1 {
        let k = key(PartRole::Connectors, 0, 0);
        out.frame_pinned(
            k,
            Some(plot_key),
            "Connectors",
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        let ink = set(&o.value_axis.colour);
        for i in 0..steps.len() - 1 {
            let end = steps[i].to;
            let (a, b) = (boxes[i], boxes[i + 1]);
            let mut p = kurbo::BezPath::new();
            if horizontal {
                let x = share(end) * plot.width;
                p.move_to((x, a.y1));
                p.line_to((x, b.y0));
            } else {
                let y = (1.0 - share(end)) * plot.height;
                p.move_to((a.x1, y));
                p.line_to((b.x0, y));
            }
            let mut stroke = line_stroke(ink.clone(), 1.0, super::Dash::Solid);
            if w.dashed {
                stroke.dashes = GRID_DASH.to_vec();
            }
            stroke.cap = kurbo::Cap::Butt;
            out.path(
                key(PartRole::Connector, 0, i as u32),
                k,
                format!("Connector {}", i + 1),
                p,
                plot,
                Vec::new(),
                vec![stroke],
                1.0,
            );
        }
    }
    // Values: a step signed, a total plain.
    if o.values.position != ValuePosition::Off {
        let values_key = key(PartRole::Values, 0, 0);
        out.frame_pinned(
            values_key,
            Some(plot_key),
            "Values",
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for (c, s) in steps.iter().enumerate() {
            let total = s.step == super::Step::Total;
            let v = if total { s.to } else { s.to - s.from };
            let mut text = scale::format(v, &o.values.format, scale::decimals_of(v).min(3));
            if !total && v > 0.0 {
                text.insert(0, '+');
            }
            let b = out.text.measure(&text, Role::Value);
            let up = s.to >= s.from;
            let Some((at, insets)) =
                value_place(o.values.position, horizontal, up, boxes[c], b, plot)
            else {
                continue;
            };
            out.label(
                key(PartRole::ValueLabel, col, c as u32),
                values_key,
                format!("Value {text}"),
                &text,
                Role::Value,
                at,
                insets,
                0.0,
            );
            if matches!(
                o.values.position,
                ValuePosition::Inside | ValuePosition::End
            ) {
                out.ink_inside(o, &step_fill(chart, s.step));
            }
        }
    }
    ax.reference_lines(chart, &walked, out);
    ax.category_labels(&walked, out);
    Ok(())
}
