//! Line and area charts: each series' area, line, points and value labels.

use super::*;

/// Line and area charts: per series its area (an area chart), its line and its
/// points, each a path or a shape pinned by percentage insets of the plot.
pub(super) fn lines(
    chart: &Chart,
    data: &Data,
    body: Size,
    body_at: Point,
    out: &mut Out,
) -> Result<(), Refusal> {
    let o = &chart.options;
    let l = &o.lines;
    let area = chart.kind == ChartKind::Area;
    let stacking = if area {
        l.area_stacking
    } else {
        Stacking::Apart
    };
    let n_cat = data.categories.len();
    let points_on = l.points != super::PointStyle::None;
    // Points and value labels are one per value each, so either counts.
    let values_on = o.values.position != ValuePosition::Off;
    if points_on || values_on {
        let marks = n_cat * data.series.len();
        if marks > super::MAX_MARKS {
            return Err(Refusal::TooManyMarks {
                count: marks,
                what: if points_on { "points" } else { "value labels" },
            });
        }
    }

    // Each series' drawn values: its own, or stacked on the ones below it (an
    // empty cell stacks as zero), or as shares of the category's total.
    let totals: Vec<f64> = (0..n_cat)
        .map(|c| {
            data.series
                .iter()
                .filter_map(|s| s.values[c])
                .map(f64::abs)
                .sum::<f64>()
        })
        .collect();
    // Positives stack up from zero and negatives down, apart, as bars do.
    let mut ups = vec![0.0f64; n_cat];
    let mut downs = vec![0.0f64; n_cat];
    let mut layers: Vec<(Vec<Option<f64>>, Vec<f64>)> = Vec::new();
    for s in &data.series {
        let mut top = Vec::with_capacity(n_cat);
        let mut base = vec![0.0; n_cat];
        for c in 0..n_cat {
            let v = s.values[c];
            let v = match stacking {
                Stacking::Percent if totals[c] > 0.0 => v.map(|v| v / totals[c]),
                _ => v,
            };
            match (stacking, v) {
                (Stacking::Apart, _) | (_, None) => {
                    // A gap stands on what is under it, so the next run joins there.
                    base[c] = if stacking == Stacking::Apart {
                        0.0
                    } else {
                        ups[c]
                    };
                    top.push(v);
                }
                (_, Some(v)) if v >= 0.0 => {
                    base[c] = ups[c];
                    ups[c] += v;
                    top.push(Some(ups[c]));
                }
                (_, Some(v)) => {
                    base[c] = downs[c];
                    downs[c] += v;
                    top.push(Some(downs[c]));
                }
            }
        }
        layers.push((top, base));
    }
    let stand = l.connect_gaps && stacking != Stacking::Apart;
    if !points_on {
        // A lone value's dot is a mark too.
        let dots: usize = layers
            .iter()
            .map(|(top, base)| {
                runs_of(top, base, stand, l.connect_gaps)
                    .iter()
                    .filter(|r| r.len() == 1)
                    .count()
            })
            .sum();
        if dots > super::MAX_MARKS {
            return Err(Refusal::TooManyMarks {
                count: dots,
                what: "points",
            });
        }
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (top, base) in &layers {
        for (t, b) in top.iter().zip(base) {
            if let Some(t) = t {
                lo = lo.min(*t);
                hi = hi.max(*t);
                if area {
                    lo = lo.min(*b);
                    hi = hi.max(*b);
                }
            }
        }
    }
    if !lo.is_finite() {
        (lo, hi) = (0.0, 1.0);
    }
    // Shares end at 100% each way, as a 100% stacked bar's do.
    if stacking == Stacking::Percent {
        hi = if hi > 0.0 { 1.0 } else { 0.0 };
        lo = if lo < 0.0 { -1.0 } else { 0.0 };
    }
    // Each line's name at its last drawn value, its own last value written
    // after it under *Name, value*.
    let ends = if o.legend.line_ends {
        data.series
            .iter()
            .zip(&layers)
            .filter_map(|(s, (top, _))| {
                let c = top.iter().rposition(Option::is_some)?;
                let text = match o.legend.end_label {
                    super::EndLabel::Name => s.name.clone(),
                    super::EndLabel::NameValue => {
                        let v = s.values[c].unwrap_or(0.0);
                        let f = &o.values.format;
                        format!(
                            "{}, {}",
                            s.name,
                            scale::format(v, f, scale::decimals_of(v).min(3))
                        )
                    }
                };
                Some((s.column.0, text, top[c]?, s.fill.clone()))
            })
            .collect()
    } else {
        Vec::new()
    };
    let spec = AxisSpec {
        horizontal: false,
        lo,
        hi,
        // An area fills down to its baseline, so its axis holds zero.
        zero: area,
        percent: stacking == Stacking::Percent,
        x: None,
        ends,
    };
    let ax = axes(chart, data, body, body_at, out, spec);
    ax.reference_bands(chart, data, out);
    let plot = ax.plot;
    let at =
        |c: usize, v: f64| Point::new((c as f64 + 0.5) * ax.band, (1.0 - ax.t.t(v)) * plot.height);

    for (si, s) in data.series.iter().enumerate() {
        let (top, base) = &layers[si];
        let style = chart.series.iter().find(|st| st.column == s.column);
        let series_key = key(PartRole::Series, s.column.0, 0);
        out.frame_pinned(
            series_key,
            Some(ax.plot_key),
            &format!("Series {}", s.name),
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        if let Some(p) = out.parts.last_mut() {
            p.clip = ax.cut;
        }
        let runs = runs_of(top, base, stand, l.connect_gaps);
        let mut area_path = None;

        if area {
            let mut path = kurbo::BezPath::new();
            for run in &runs {
                let pts: Vec<Point> = run.iter().map(|(c, v)| at(*c, *v)).collect();
                curve(&mut path, &pts, l.curve);
                // Back along what it stands on, right to left.
                let floor: Vec<Point> = run.iter().rev().map(|(c, _)| at(*c, base[*c])).collect();
                if let Some(first) = floor.first() {
                    path.line_to(*first);
                }
                let mut back = kurbo::BezPath::new();
                curve(
                    &mut back,
                    &floor,
                    if stacking == Stacking::Apart {
                        super::Curve::Straight
                    } else {
                        l.curve
                    },
                );
                for el in back.elements().iter().skip(1) {
                    path.push(*el);
                }
                path.close_path();
            }
            area_path = Some(path.clone());
            // From the area's far edge to its baseline, in the plot's space.
            let reach = path.bounding_box();
            let base = ((1.0 - ax.t.t(0.0)) * plot.height).clamp(0.0, plot.height);
            let far = if (reach.y0 - base).abs() >= (reach.y1 - base).abs() {
                reach.y0
            } else {
                reach.y1
            };
            out.path(
                key(PartRole::Area, s.column.0, 0),
                series_key,
                format!("Area · {}", s.name),
                path,
                plot,
                fill(s.fill.clone()),
                Vec::new(),
                l.area_opacity as f32,
            );
            fade_last(out, o, Point::new(0.0, far), Point::new(0.0, base), &s.name);
        }
        let mut path = kurbo::BezPath::new();
        for run in &runs {
            let pts: Vec<Point> = run.iter().map(|(c, v)| at(*c, *v)).collect();
            curve(&mut path, &pts, l.curve);
        }
        let dash = style.map_or(super::Dash::Solid, |st| st.dash);
        let line_path = path.clone();
        out.path(
            key(PartRole::Line, s.column.0, 0),
            series_key,
            format!("Line · {}", s.name),
            path,
            plot,
            Vec::new(),
            vec![line_stroke(s.fill.clone(), l.width, dash)],
            1.0,
        );
        // Below the baseline the line and area draw again in the below-zero
        // colour, inside a frame that clips them there, so the colours meet on
        // the baseline whatever the curve.
        if let Some(below) = &o.below_zero
            && stacking != Stacking::Percent
            && top.iter().flatten().any(|v| *v < 0.0)
        {
            let zy = ((1.0 - ax.t.t(0.0)) * plot.height).clamp(0.0, plot.height);
            let size = Size::new(plot.width, (plot.height - zy).max(0.0));
            let bz = key(PartRole::Series, s.column.0, 1);
            out.frame_pinned(
                bz,
                Some(series_key),
                "Below zero",
                Rect::from_origin_size(Point::new(0.0, zy), size),
                None,
                LayoutItem::default(),
                Insets {
                    left: pct(0.0),
                    right: pct(0.0),
                    top: pct(zy / plot.height.max(1e-9) * 100.0),
                    bottom: pct(0.0),
                    margin_auto: AutoMargins::default(),
                },
            );
            if let Some(p) = out.parts.last_mut() {
                p.clip = true;
            }
            let into = Affine::translate((0.0, -zy));
            if let Some(a) = area_path {
                out.path(
                    key(PartRole::Area, s.column.0, 1),
                    bz,
                    format!("Area · {} · below zero", s.name),
                    into * a,
                    size,
                    fill(below.clone()),
                    Vec::new(),
                    l.area_opacity as f32,
                );
            }
            out.path(
                key(PartRole::Line, s.column.0, 1),
                bz,
                format!("Line · {} · below zero", s.name),
                into * line_path,
                size,
                Vec::new(),
                vec![line_stroke(below.clone(), l.width, dash)],
                1.0,
            );
        }
        // A value with no neighbour draws no line, so it is a dot as wide as
        // the line, unless points mark every value already.
        if !points_on {
            for run in runs.iter().filter(|r| r.len() == 1) {
                let (c, v) = run[0];
                let p = at(c, v);
                let bx = Rect::from_center_size(p, (l.width, l.width));
                out.parts.push(Part {
                    key: key(PartRole::Point, s.column.0, c as u32),
                    parent: Some(series_key),
                    name: format!("{} · {}", s.name, data.categories[c]),
                    kind: point_kind(super::PointShape::Circle, bx.size()),
                    transform: Affine::translate(bx.origin().to_vec2()),
                    fills: fill(s.fill.clone()),
                    strokes: Vec::new(),
                    opacity: 1.0,
                    insets: centred(
                        p.x / plot.width.max(1e-9) * 100.0,
                        p.y / plot.height.max(1e-9) * 100.0,
                    ),
                    display: None,
                    item: LayoutItem::default(),
                    clip: false,
                });
            }
        }
        if points_on {
            let size = l.point_size;
            let hollow = l.points == super::PointStyle::Hollow;
            let shape = style.and_then(|st| st.point).unwrap_or_default();
            for run in &runs {
                for (c, v) in run.iter().filter(|(c, _)| top[*c].is_some()) {
                    let p = at(*c, *v);
                    let bx = Rect::from_center_size(p, (size, size));
                    let (fills, strokes) = if hollow {
                        (
                            fill(o.plot.fill.clone().unwrap_or_else(|| out.ground.clone())),
                            vec![line_stroke(
                                s.fill.clone(),
                                (l.width).min(size / 3.0),
                                super::Dash::Solid,
                            )],
                        )
                    } else {
                        mark_paint(o, &s.fill, &out.ground)
                    };
                    out.parts.push(Part {
                        key: key(PartRole::Point, s.column.0, *c as u32),
                        parent: Some(series_key),
                        name: format!("{} · {}", s.name, data.categories[*c]),
                        kind: point_kind(shape, bx.size()),
                        transform: Affine::translate(bx.origin().to_vec2()),
                        fills,
                        strokes,
                        opacity: 1.0,
                        insets: centred(
                            p.x / plot.width.max(1e-9) * 100.0,
                            p.y / plot.height.max(1e-9) * 100.0,
                        ),
                        display: None,
                        item: LayoutItem::default(),
                        clip: false,
                    });
                }
            }
        }
    }

    // Value labels sit above their point.
    if values_on {
        let values_key = key(PartRole::Values, 0, 0);
        out.frame_pinned(
            values_key,
            Some(ax.plot_key),
            "Values",
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for (si, s) in data.series.iter().enumerate() {
            for (c, v) in layers[si].0.iter().enumerate() {
                let (Some(v), Some(raw)) = (v, s.values[c]) else {
                    continue;
                };
                let mut f = o.values.format.clone();
                if stacking == Stacking::Percent {
                    f.percent = true;
                }
                let decimals = if f.percent {
                    0
                } else {
                    scale::decimals_of(raw).min(3)
                };
                let shown_v = if stacking == Stacking::Percent {
                    raw / totals[c].max(1e-12)
                } else {
                    raw
                };
                let text = scale::format(shown_v, &f, decimals);
                let b = out.text.measure(&text, Role::Value);
                let p = at(c, *v);
                let lift = VALUE_GAP + l.point_size.max(l.width) / 2.0;
                let top_y = p.y - lift - b.height();
                let mut insets = centred_x(p.x / plot.width.max(1e-9) * 100.0);
                insets.top = pct(top_y / plot.height.max(1e-9) * 100.0);
                out.label(
                    key(PartRole::ValueLabel, s.column.0, c as u32),
                    values_key,
                    format!("Value {text}"),
                    &text,
                    Role::Value,
                    Point::new(p.x - b.width() / 2.0 - b.x0, top_y - b.y0),
                    insets,
                    0.0,
                );
            }
        }
    }
    ax.reference_lines(chart, data, out);
    ax.category_labels(data, out);
    Ok(())
}

/// The runs a series' line draws, each `(category, value)`: broken at an empty
/// cell unless `connect`. A stacked area's gap with `stand` is visited at what
/// it stands on (`base`), zero thick, so the line and the band above it join on
/// the stack rather than across it.
fn runs_of(
    top: &[Option<f64>],
    base: &[f64],
    stand: bool,
    connect: bool,
) -> Vec<Vec<(usize, f64)>> {
    let mut runs: Vec<Vec<(usize, f64)>> = vec![Vec::new()];
    for (c, v) in top.iter().enumerate() {
        let run = runs.last_mut().expect("one run");
        match v {
            Some(v) => run.push((c, *v)),
            None if stand => run.push((c, base[c])),
            None if !connect && !run.is_empty() => runs.push(Vec::new()),
            None => {}
        }
    }
    // A run starts and ends at a value: only a gap between two is stood on.
    for run in &mut runs {
        while run.last().is_some_and(|(c, _)| top[*c].is_none()) {
            run.pop();
        }
        let lead = run.iter().take_while(|(c, _)| top[*c].is_none()).count();
        run.drain(..lead);
    }
    runs.retain(|r| !r.is_empty());
    runs
}

/// `pts` appended to `path` as `curve` draws them, starting with a move.
///
/// *Smooth* is a monotone cubic (Fritsch–Carlson): each point's tangent is
/// limited so the curve never overshoots a value the data does not have.
/// *Step* turns halfway between points.
fn curve(path: &mut kurbo::BezPath, pts: &[Point], curve: super::Curve) {
    let Some(first) = pts.first() else { return };
    path.move_to(*first);
    match curve {
        super::Curve::Straight => {
            for p in &pts[1..] {
                path.line_to(*p);
            }
        }
        super::Curve::Step => {
            for w in pts.windows(2) {
                let mid = (w[0].x + w[1].x) / 2.0;
                path.line_to((mid, w[0].y));
                path.line_to((mid, w[1].y));
                path.line_to(w[1]);
            }
        }
        super::Curve::Smooth => {
            let n = pts.len();
            // Points with no room between them (a plot of no width) have no
            // slope to take, so they draw straight. Either direction is a
            // curve: an area's floor runs back right to left.
            let rising = pts.windows(2).all(|w| w[1].x > w[0].x);
            let falling = pts.windows(2).all(|w| w[1].x < w[0].x);
            if n < 3 || !(rising || falling) {
                for p in &pts[1..] {
                    path.line_to(*p);
                }
                return;
            }
            let slope = |i: usize| (pts[i + 1].y - pts[i].y) / (pts[i + 1].x - pts[i].x);
            let d: Vec<f64> = (0..n - 1).map(slope).collect();
            let mut m = vec![0.0; n];
            m[0] = d[0];
            m[n - 1] = d[n - 2];
            for i in 1..n - 1 {
                m[i] = if d[i - 1] * d[i] <= 0.0 {
                    0.0
                } else {
                    (d[i - 1] + d[i]) / 2.0
                };
            }
            // Each segment's limit is read from the unlimited tangents and each
            // point takes the tighter of its two segments': the same whichever
            // way the points run, so an area's floor drawn right to left is the
            // curve of the band below it.
            let mut limit = vec![1.0_f64; n];
            for i in 0..n - 1 {
                let t = if d[i] == 0.0 {
                    0.0
                } else {
                    let (a, b) = (m[i] / d[i], m[i + 1] / d[i]);
                    let s = a * a + b * b;
                    if s > 9.0 { 3.0 / s.sqrt() } else { 1.0 }
                };
                limit[i] = limit[i].min(t);
                limit[i + 1] = limit[i + 1].min(t);
            }
            for (m, l) in m.iter_mut().zip(&limit) {
                *m *= l;
            }
            for i in 0..n - 1 {
                let (p0, p1) = (pts[i], pts[i + 1]);
                let h = (p1.x - p0.x) / 3.0;
                path.curve_to(
                    (p0.x + h, p0.y + m[i] * h),
                    (p1.x - h, p1.y - m[i + 1] * h),
                    (p1.x, p1.y),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth curve run backwards is the same curve: its control points are
    /// the forward run's reversed, where neighbouring segments both hit the
    /// tangent limit (0, 1, 7, 43).
    /// flip: limiting each segment in turn from the tangents the one before
    /// it limited → fails at *"the same curve"*.
    #[test]
    fn a_smooth_curve_is_the_same_either_way() {
        let pts: Vec<Point> = [0.0, 1.0, 7.0, 43.0]
            .iter()
            .enumerate()
            .map(|(i, v)| Point::new(i as f64 * 100.0, -v * 5.0))
            .collect();
        let points = |p: &kurbo::BezPath| -> Vec<Point> {
            p.elements()
                .iter()
                .flat_map(|e| match *e {
                    kurbo::PathEl::CurveTo(a, b, c) => vec![a, b, c],
                    kurbo::PathEl::MoveTo(a) => vec![a],
                    _ => Vec::new(),
                })
                .collect()
        };
        let (mut there, mut back) = (kurbo::BezPath::new(), kurbo::BezPath::new());
        curve(&mut there, &pts, super::super::Curve::Smooth);
        let rev: Vec<Point> = pts.iter().rev().copied().collect();
        curve(&mut back, &rev, super::super::Curve::Smooth);
        let mut back = points(&back);
        back.reverse();
        let there = points(&there);
        assert_eq!(there.len(), back.len());
        for (a, b) in there.iter().zip(&back) {
            assert!(
                (*a - *b).hypot() < 1e-9,
                "the same curve: {a:?} against {b:?}"
            );
        }
    }
}
