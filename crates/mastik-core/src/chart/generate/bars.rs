//! Column and bar charts: their bars or lollipops, value labels and totals.

use super::*;

/// Column and bar charts: the body grid with its two axes, the plot's grid,
/// bars and value labels.
pub(super) fn bars(
    chart: &Chart,
    data: &Data,
    body: Size,
    body_at: Point,
    out: &mut Out,
) -> Result<(), Refusal> {
    let o = &chart.options;
    let horizontal = chart.kind == ChartKind::Bar;
    let stacking = o.bars.stacking;
    let n_cat = data.categories.len();
    let n_ser = data.series.len();
    let marks = n_cat * n_ser;
    if marks > super::MAX_MARKS {
        return Err(Refusal::TooManyMarks {
            count: marks,
            what: "bars",
        });
    }
    // Each category is a band of its own, drawn with no series too.
    if n_cat > super::MAX_MARKS {
        return Err(Refusal::TooManyMarks {
            count: n_cat,
            what: "categories",
        });
    }

    // Each category's extent: stacked positives up and negatives down, apart
    // the values themselves.
    let mut lo = 0.0f64;
    let mut hi = 0.0f64;
    let totals = category_totals(data);
    let shown = |c: usize, v: f64| share(&totals, stacking, c, v);
    for c in 0..n_cat {
        let (mut up, mut down) = (0.0, 0.0);
        for s in &data.series {
            let Some(v) = s.values[c] else { continue };
            let v = shown(c, v);
            match stacking {
                Stacking::Apart => {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                _ => {
                    if v >= 0.0 {
                        up += v;
                    } else {
                        down += v;
                    }
                }
            }
        }
        lo = lo.min(down);
        hi = hi.max(up);
    }
    if stacking == Stacking::Percent {
        hi = if hi > 0.0 { 1.0 } else { 0.0 };
        lo = if lo < 0.0 { -1.0 } else { 0.0 };
    }
    let spec = AxisSpec {
        horizontal,
        lo,
        hi,
        // A bar's length is its value, so its axis always holds zero.
        zero: true,
        percent: stacking == Stacking::Percent,
        x: None,
        ends: Vec::new(),
    };
    let ax = axes(chart, data, body, body_at, out, spec);
    ax.reference_bands(chart, data, out);
    bar_marks(chart, data, &ax, &totals, out);
    ax.reference_lines(chart, data, out);
    ax.category_labels(data, out);
    Ok(())
}

/// The colour a bar of series `s` at category `c` draws in: below the baseline
/// the below-zero colour when set, else its category's (colour by category),
/// else its series'.
fn bar_fill(o: &super::Options, data: &Data, s: &SeriesData, c: usize, raw: f64) -> BrushSource {
    match &o.below_zero {
        Some(b) if raw < 0.0 && o.bars.stacking != Stacking::Percent => b.clone(),
        _ => data
            .by_category
            .get(c)
            .cloned()
            .unwrap_or_else(|| s.fill.clone()),
    }
}

/// One lollipop in its bar's slot `bx` (pinned by `insets`): a frame keyed and
/// named as the bar would be, holding a stem centred across the slot from the
/// baseline to the value and a head on the value's end. `end_up`: the value
/// end is the slot's top (a column) or right (a bar). Answers the box a value
/// label sits past, the head included.
fn lollipop(
    out: &mut Out,
    o: &super::Options,
    (k, parent): (PartKey, PartKey),
    name: String,
    (bx, insets): (Rect, Insets),
    (horizontal, end_up): (bool, bool),
    fill_: BrushSource,
) -> Rect {
    let b = &o.bars;
    out.frame_pinned(
        k,
        Some(parent),
        &name,
        bx,
        None,
        LayoutItem::default(),
        insets,
    );
    let (w, h) = (bx.width(), bx.height());
    let stem = b.stem.max(0.0);
    let head = b.head.max(0.0);
    let stem_fill = b.stem_colour.clone().unwrap_or_else(|| fill_.clone());
    // The stem: the slot's length along the value axis, `stem` across.
    let (sb, si) = if horizontal {
        let mut i = centred_y(50.0);
        i.left = px(0.0);
        i.right = px(0.0);
        (
            Rect::new(0.0, h / 2.0 - stem / 2.0, w, h / 2.0 + stem / 2.0),
            i,
        )
    } else {
        let mut i = centred_x(50.0);
        i.top = px(0.0);
        i.bottom = px(0.0);
        (
            Rect::new(w / 2.0 - stem / 2.0, 0.0, w / 2.0 + stem / 2.0, h),
            i,
        )
    };
    out.rect(
        key(PartRole::Stem, k.series, k.index),
        k,
        "Stem".into(),
        sb,
        Spec {
            fill: stem_fill,
            radii: RoundedRectRadii::default(),
            insets: si,
        },
    );
    // The head, centred on the value's end of the slot.
    let (cx, cy) = match (horizontal, end_up) {
        (true, true) => (w, h / 2.0),
        (true, false) => (0.0, h / 2.0),
        (false, true) => (w / 2.0, 0.0),
        (false, false) => (w / 2.0, h),
    };
    let hb = Rect::from_center_size((cx, cy), (head, head));
    let (fills, strokes) = if b.head_style == super::PointStyle::Hollow {
        (
            fill(out.ground.clone()),
            vec![line_stroke(
                fill_.clone(),
                (head / 6.0).clamp(1.0, 3.0),
                super::Dash::Solid,
            )],
        )
    } else {
        mark_paint(o, &fill_, &out.ground)
    };
    out.parts.push(Part {
        key: key(PartRole::Head, k.series, k.index),
        parent: Some(k),
        name: "Head".into(),
        kind: point_kind(b.head_shape, hb.size()),
        transform: Affine::translate(hb.origin().to_vec2()),
        fills,
        strokes,
        opacity: 1.0,
        insets: centred(cx / w.max(1e-9) * 100.0, cy / h.max(1e-9) * 100.0),
        display: None,
        item: LayoutItem::default(),
        clip: false,
    });
    // In the plot's own units: the slot grown by half a head at its value end.
    let r = head / 2.0;
    match (horizontal, end_up) {
        (true, true) => Rect::new(bx.x0, bx.y0, bx.x1 + r, bx.y1),
        (true, false) => Rect::new(bx.x0 - r, bx.y0, bx.x1, bx.y1),
        (false, true) => Rect::new(bx.x0, bx.y0 - r, bx.x1, bx.y1),
        (false, false) => Rect::new(bx.x0, bx.y0, bx.x1, bx.y1 + r),
    }
}

/// Each category's total of its values' sizes, which a 100% chart reads each
/// value as its share of.
pub(super) fn category_totals(data: &Data) -> Vec<f64> {
    (0..data.categories.len())
        .map(|c| {
            data.series
                .iter()
                .filter_map(|s| s.values[c])
                .map(f64::abs)
                .sum::<f64>()
        })
        .collect()
}

/// Value `v` of category `c` as a chart stacked `stacking` draws it: on a 100%
/// chart its share of the category's total in `totals`, unless that total is
/// zero; else itself.
pub(super) fn share(totals: &[f64], stacking: Stacking, c: usize, v: f64) -> f64 {
    match stacking {
        Stacking::Percent if totals[c] > 0.0 => v / totals[c],
        _ => v,
    }
}

/// Column and bar marks: one series frame of bars each, and the value labels.
fn bar_marks(chart: &Chart, data: &Data, ax: &Axes, totals: &[f64], out: &mut Out) {
    let o = &chart.options;
    // Kept above zero: a plot the axes' labels leave no room for draws its
    // bars at its edge rather than at NaN.
    let (horizontal, plot, plot_key, across_len) =
        (ax.horizontal, ax.plot, ax.plot_key, ax.across_len.max(1e-9));
    let stacking = o.bars.stacking;
    // Totals over a stack; a 100% chart's would all read 100%.
    let totals_on = o.values.totals && stacking == Stacking::Stacked;
    let (n_cat, n_ser) = (data.categories.len(), data.series.len());
    // Held to the plot: past a typed range a bar ends at the plot's edge.
    let value_share = |v: f64| ax.t.t(v).clamp(0.0, 1.0);
    let shown = |c: usize, v: f64| share(totals, stacking, c, v);
    let band = ax.band;
    let group_gap = (o.bars.group_gap / 100.0).clamp(0.0, 0.95);
    let group = band * (1.0 - group_gap);
    let lollipops = o.bars.shape == super::BarShape::Lollipops;
    // Connected heads share their band's one centre.
    let connected = lollipops && o.bars.connect && n_ser > 1;
    let slots = match stacking {
        Stacking::Apart if !connected => n_ser.max(1),
        _ => 1,
    };
    // A dumbbell's line from each band's least head to its greatest, under them.
    if connected {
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
        let ink = o.bars.stem_colour.clone().unwrap_or_else(|| chart.muted());
        for c in 0..n_cat {
            let vs: Vec<f64> = data.series.iter().filter_map(|s| s.values[c]).collect();
            let (Some(lo), Some(hi)) = (
                vs.iter().copied().reduce(f64::min),
                vs.iter().copied().reduce(f64::max),
            ) else {
                continue;
            };
            let mid = (c as f64 + 0.5) * band / across_len;
            let (s0, s1) = (value_share(lo), value_share(hi));
            let w = o.bars.stem.max(0.5);
            let (bx, insets) = if horizontal {
                let y = mid * plot.height;
                let r = Rect::new(s0 * plot.width, y - w / 2.0, s1 * plot.width, y + w / 2.0);
                let mut i = centred_y(mid * 100.0);
                i.left = pct(s0 * 100.0);
                i.right = pct((1.0 - s1) * 100.0);
                (r, i)
            } else {
                let x = mid * plot.width;
                let r = Rect::new(
                    x - w / 2.0,
                    (1.0 - s1) * plot.height,
                    x + w / 2.0,
                    (1.0 - s0) * plot.height,
                );
                let mut i = centred_x(mid * 100.0);
                i.top = pct((1.0 - s1) * 100.0);
                i.bottom = pct(s0 * 100.0);
                (r, i)
            };
            out.rect(
                key(PartRole::Connector, 0, c as u32),
                k,
                format!("Connector · {}", data.categories[c]),
                bx,
                Spec {
                    fill: ink.clone(),
                    radii: RoundedRectRadii::default(),
                    insets,
                },
            );
        }
    }
    let bar_gap = (o.bars.bar_gap / 100.0).clamp(0.0, 0.95);
    // `slots` bars and the gaps between them fill the group.
    let bar = group / (slots as f64 + bar_gap * (slots as f64 - 1.0).max(0.0));
    let mut values_parts = Vec::new();
    let mut ups = vec![0.0f64; n_cat];
    let mut downs = vec![0.0f64; n_cat];
    for (si, s) in data.series.iter().enumerate() {
        let series_key = key(PartRole::Series, s.column.0, 0);
        out.frame_pinned(
            series_key,
            Some(plot_key),
            &format!("Series {}", s.name),
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for (c, cat) in data.categories.iter().enumerate() {
            let Some(raw) = s.values[c] else { continue };
            let v = shown(c, raw);
            let (from, to) = match stacking {
                Stacking::Apart => (0.0, v),
                _ if v >= 0.0 => {
                    let from = ups[c];
                    ups[c] += v;
                    (from, ups[c])
                }
                _ => {
                    let from = downs[c];
                    downs[c] += v;
                    (from, downs[c])
                }
            };
            let slot = if stacking == Stacking::Apart && !connected {
                si
            } else {
                0
            };
            let a0 = c as f64 * band + (band - group) / 2.0 + slot as f64 * bar * (1.0 + bar_gap);
            let a1 = a0 + bar;
            let (s0, s1) = (value_share(from.min(to)), value_share(from.max(to)));
            // Across as shares of the plot, along as shares of the value axis.
            let (x0, x1, y0, y1) = if horizontal {
                (s0, s1, a0 / across_len, a1 / across_len)
            } else {
                (a0 / across_len, a1 / across_len, 1.0 - s1, 1.0 - s0)
            };
            let bx = Rect::new(
                x0 * plot.width,
                y0 * plot.height,
                x1 * plot.width,
                y1 * plot.height,
            );
            let insets = Insets {
                left: pct(x0 * 100.0),
                right: pct((1.0 - x1) * 100.0),
                top: pct(y0 * 100.0),
                bottom: pct((1.0 - y1) * 100.0),
                margin_auto: AutoMargins::default(),
            };
            let r = o
                .bars
                .radius
                .min(bx.width() / 2.0)
                .min(bx.height() / 2.0)
                .max(0.0);
            let end_up = to >= from && v >= 0.0;
            let radii = if o.bars.radius_all {
                RoundedRectRadii::from_single_radius(r)
            } else if horizontal {
                if end_up {
                    RoundedRectRadii::new(0.0, r, r, 0.0)
                } else {
                    RoundedRectRadii::new(r, 0.0, 0.0, r)
                }
            } else if end_up {
                RoundedRectRadii::new(r, r, 0.0, 0.0)
            } else {
                RoundedRectRadii::new(0.0, 0.0, r, r)
            };
            if lollipops {
                let fill_ = bar_fill(o, data, s, c, raw);
                let labelled = lollipop(
                    out,
                    o,
                    (key(PartRole::Bar, s.column.0, c as u32), series_key),
                    format!("{} · {}", s.name, cat),
                    (bx, insets),
                    (horizontal, end_up),
                    fill_,
                );
                if o.values.position != ValuePosition::Off {
                    values_parts.push((s.column.0, c, raw, labelled, end_up));
                }
                continue;
            }
            out.rect(
                key(PartRole::Bar, s.column.0, c as u32),
                series_key,
                format!("{} · {}", s.name, cat),
                bx,
                Spec {
                    fill: bar_fill(o, data, s, c, raw),
                    radii,
                    insets,
                },
            );
            out.as_mark(o);
            // From the value end to the baseline, in the bar's own box.
            let (w, h) = (bx.width(), bx.height());
            let (full, faint) = match (horizontal, end_up) {
                (true, true) => (Point::new(w, 0.0), Point::ZERO),
                (true, false) => (Point::ZERO, Point::new(w, 0.0)),
                (false, true) => (Point::ZERO, Point::new(0.0, h)),
                (false, false) => (Point::new(0.0, h), Point::ZERO),
            };
            fade_last(out, o, full, faint, &s.name);
            if o.values.position != ValuePosition::Off {
                values_parts.push((s.column.0, c, raw, bx, end_up));
            }
        }
    }

    // Value labels, where they fit.
    if !values_parts.is_empty() {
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
        let vf = &o.values.format;
        // In a stack only the outermost segment each way has an outside to sit
        // in; the ones it covers take their label inside, where it fits. A
        // zero covers nothing and so is never the end.
        let outermost = |i: usize| {
            let (_, c, raw, _, up) = values_parts[i];
            stacking == Stacking::Apart
                || (raw != 0.0
                    && !values_parts[i + 1..]
                        .iter()
                        .any(|(_, c2, raw2, _, up2)| *c2 == c && *up2 == up && *raw2 != 0.0))
        };
        let flags: Vec<bool> = (0..values_parts.len()).map(outermost).collect();
        for ((series, c, raw, bx, up), outer) in values_parts.into_iter().zip(flags) {
            let shown_v = share(totals, stacking, c, raw);
            let mut f = vf.clone();
            if stacking == Stacking::Percent {
                f.percent = true;
            }
            // As many places as the value has, up to three; a share in whole percent.
            let decimals = if f.percent {
                0
            } else {
                scale::decimals_of(raw).min(3)
            };
            let s = scale::format(shown_v, &f, decimals);
            let b = out.text.measure(&s, Role::Value);
            // A stack's total takes the place past its end.
            let position = match o.values.position {
                // A lollipop has no inside: its label sits past the head.
                _ if lollipops => ValuePosition::Outside,
                ValuePosition::Outside if !outer || totals_on => ValuePosition::Inside,
                p => p,
            };
            let Some((at, insets)) = value_place(position, horizontal, up, bx, b, plot) else {
                continue;
            };
            out.label(
                key(PartRole::ValueLabel, series, c as u32),
                values_key,
                format!("Value {s}"),
                &s,
                Role::Value,
                at,
                insets,
                0.0,
            );
            if matches!(position, ValuePosition::Inside | ValuePosition::End)
                && let Some(s) = data.series.iter().find(|s| s.column.0 == series)
            {
                out.ink_inside(o, &bar_fill(o, data, s, c, raw));
            }
        }
    }

    // Each stack's net total past its end, in the value labels' type a weight
    // heavier.
    if totals_on {
        let totals_key = key(PartRole::Values, 1, 0);
        out.frame_pinned(
            totals_key,
            Some(plot_key),
            "Totals",
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        let weight = (out.text.weight(Role::Value) + 200).min(900);
        for (c, cat) in data.categories.iter().enumerate() {
            if !data.series.iter().any(|s| s.values[c].is_some()) {
                continue;
            }
            let net = ups[c] + downs[c];
            let up = net >= 0.0;
            let end = if up { ups[c] } else { downs[c] };
            let a0 = c as f64 * band + (band - group) / 2.0;
            let a1 = a0 + bar;
            let (s0, s1) = (value_share(end.min(0.0)), value_share(end.max(0.0)));
            let bx = if horizontal {
                Rect::new(
                    s0 * plot.width,
                    a0 / across_len * plot.height,
                    s1 * plot.width,
                    a1 / across_len * plot.height,
                )
            } else {
                Rect::new(
                    a0 / across_len * plot.width,
                    (1.0 - s1) * plot.height,
                    a1 / across_len * plot.width,
                    (1.0 - s0) * plot.height,
                )
            };
            let s = scale::format(net, &o.values.format, scale::decimals_of(net).min(3));
            let kind = out.text.kind_weighted(&s, Role::Value, weight);
            let b = crate::geometry::local_bounds(&kind, None).unwrap_or_default();
            let Some((at, insets)) =
                value_place(ValuePosition::Outside, horizontal, up, bx, b, plot)
            else {
                continue;
            };
            out.label(
                key(PartRole::Total, 0, c as u32),
                totals_key,
                format!("Total · {cat}"),
                &s,
                Role::Value,
                at,
                insets,
                0.0,
            );
            if let Some(p) = out.parts.last_mut() {
                p.kind = kind;
            }
        }
    }
}
