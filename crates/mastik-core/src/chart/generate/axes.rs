//! A categorical chart's body: the value and category axes, their ticks,
//! labels and titles, the plot's grid, and the reference lines and bands.

use super::*;

/// The category count up to which every label is measured. Past it a long
/// axis writes only every so many, and measuring all of them cost most of a
/// generation (10,000 labels took about 90 ms).
const MEASURE_ALL_CATEGORIES: usize = 256;

/// Each category label's box. Past [`MEASURE_ALL_CATEGORIES`] each label's
/// width is estimated as the sum of its characters' advances, the widest by
/// that estimate are measured, and every other label stands in at the widest
/// and tallest of those and of the estimates: the axis's reach and thinning
/// read the largest box, and the labels written are measured again once thinned.
fn category_boxes(names: &[String], measure: impl Fn(&str) -> Rect) -> Vec<Rect> {
    if names.len() <= MEASURE_ALL_CATEGORIES {
        return names.iter().map(|c| measure(c)).collect();
    }
    // A lone space sets no width, so whitespace is measured between letters.
    let between = measure("xx").width();
    let mut advance: rustc_hash::FxHashMap<char, f64> = Default::default();
    let mut tallest: f64 = 0.0;
    let mut estimate = vec![0.0; names.len()];
    for (e, name) in estimate.iter_mut().zip(names) {
        for c in name.chars() {
            *e += *advance.entry(c).or_insert_with(|| {
                let b = if c.is_whitespace() {
                    let b = measure(&format!("x{c}x"));
                    b.with_size((b.width() - between, b.height()))
                } else {
                    measure(c.encode_utf8(&mut [0; 4]))
                };
                tallest = tallest.max(b.height());
                b.width().max(0.0)
            });
        }
    }
    let mut widest_first: Vec<usize> = (0..names.len()).collect();
    widest_first.sort_by(|a, b| estimate[*b].total_cmp(&estimate[*a]));
    let (exact, rest) = widest_first.split_at(64);
    let measured: Vec<(usize, Rect)> = exact.iter().map(|i| (*i, measure(&names[*i]))).collect();
    let widest = measured
        .iter()
        .map(|(_, b)| b.width())
        .chain(rest.iter().map(|i| estimate[*i]))
        .fold(0.0, f64::max);
    let tallest = measured
        .iter()
        .map(|(_, b)| b.height())
        .fold(tallest, f64::max);
    let mut out = vec![Rect::new(0.0, 0.0, widest, tallest); names.len()];
    for (i, b) in measured {
        out[i] = b;
    }
    out
}

/// A value read along a value axis: 0 at its min, 1 at its max.
pub(super) fn ticks_for(axis: &Axis, lo: f64, hi: f64, length: f64, label_h: f64) -> Ticks {
    let fit = (length / (label_h * 2.2)).floor().max(1.0) as u32;
    let count = axis.tick_count.unwrap_or(5.min(fit));
    let (lo, hi) = if axis.start_at_zero {
        (lo.min(0.0), hi.max(0.0))
    } else {
        (lo, hi)
    };
    scale::ticks(lo, hi, count, axis.range)
}

/// A statistic of the values drawn: of series `of`, else of every series shown;
/// a stacked chart's of each stack's total, a 100% chart's of each value's share
/// of its category, as its axis reads. `None` with no value.
fn stat_of(chart: &Chart, data: &Data, stat: super::Stat, of: Option<ColumnId>) -> Option<f64> {
    let stacking = match chart.kind {
        ChartKind::Column | ChartKind::Bar => chart.options.bars.stacking,
        ChartKind::Area => chart.options.lines.area_stacking,
        _ => Stacking::Apart,
    };
    let stacked = stacking == Stacking::Stacked;
    let shares = stacking == Stacking::Percent;
    let total = |c: usize| -> f64 {
        data.series
            .iter()
            .filter_map(|s| s.values[c])
            .map(f64::abs)
            .sum()
    };
    let shown = |c: usize, v: f64| match total(c) {
        t if shares && t > 0.0 => v / t,
        _ => v,
    };
    let values = |s: &SeriesData| -> Vec<f64> {
        s.values
            .iter()
            .enumerate()
            .filter_map(|(c, v)| v.map(|v| shown(c, v)))
            .collect()
    };
    let mut vs: Vec<f64> = match of {
        Some(col) => data
            .series
            .iter()
            .filter(|s| s.column == col)
            .flat_map(values)
            .collect(),
        None if stacked => (0..data.categories.len())
            .filter_map(|c| {
                let v: Vec<f64> = data.series.iter().filter_map(|s| s.values[c]).collect();
                (!v.is_empty()).then(|| v.iter().sum())
            })
            .collect(),
        None => data.series.iter().flat_map(values).collect(),
    };
    if vs.is_empty() {
        return None;
    }
    vs.sort_by(f64::total_cmp);
    Some(match stat {
        super::Stat::Average => vs.iter().sum::<f64>() / vs.len() as f64,
        super::Stat::Median => {
            let n = vs.len();
            if n % 2 == 1 {
                vs[n / 2]
            } else {
                (vs[n / 2 - 1] + vs[n / 2]) / 2.0
            }
        }
        super::Stat::Min => vs[0],
        super::Stat::Max => vs[vs.len() - 1],
    })
}

impl Axes {
    /// Where `a` stands along reference axis `axis`, as a share of the plot
    /// from the axis's start, and the value or name it writes; `None` when the
    /// data gives none.
    fn ref_share(
        &self,
        chart: &Chart,
        data: &Data,
        axis: super::RefAxis,
        a: &super::At,
    ) -> Option<(f64, String)> {
        use super::At;
        match (axis, a) {
            (_, At::AxisStart) => Some((0.0, String::new())),
            (_, At::AxisEnd) => Some((1.0, String::new())),
            (super::RefAxis::Value, At::Value(v)) => Some((self.t.t(*v), self.value_text(*v))),
            (super::RefAxis::Value, At::Stat { stat, of }) => {
                let v = stat_of(chart, data, *stat, *of)?;
                Some((self.t.t(v), self.value_text(v)))
            }
            (super::RefAxis::Category, At::Value(v)) => {
                let xt = self.x.as_ref()?;
                Some((
                    xt.t(*v),
                    scale::format(*v, &chart.options.category_axis.format, xt.decimals()),
                ))
            }
            (super::RefAxis::Category, At::Category(name)) => {
                let c = data.categories.iter().position(|n| n == name)?;
                let along = (c as f64 + 0.5) * self.band / self.across_len.max(1e-9);
                // Down a bar chart's category axis from the top.
                Some((
                    if self.horizontal { 1.0 - along } else { along },
                    name.clone(),
                ))
            }
            _ => None,
        }
    }

    fn value_text(&self, v: f64) -> String {
        let d = if self.value_fmt.percent {
            scale::decimals_of(self.t.step * 100.0)
        } else {
            self.t.decimals()
        };
        scale::format(v, &self.value_fmt, d)
    }

    /// Whether a reference on `axis` runs up the plot (a vertical line).
    fn ref_vertical(&self, axis: super::RefAxis) -> bool {
        (axis == super::RefAxis::Value) == self.horizontal
    }

    /// The chart's reference bands, under the marks, in a *References* frame.
    pub(super) fn reference_bands(&self, chart: &Chart, data: &Data, out: &mut Out) {
        let bands: Vec<&super::Reference> = chart
            .references
            .iter()
            .filter(|r| r.visible && r.kind == super::RefKind::Band)
            .collect();
        if bands.is_empty() {
            return;
        }
        let plot = self.plot;
        let frame = key(PartRole::References, 0, 0);
        out.frame_pinned(
            frame,
            Some(self.plot_key),
            "References",
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for r in bands {
            let (Some((a, ta)), Some((b, tb))) = (
                self.ref_share(chart, data, r.axis, &r.at),
                self.ref_share(chart, data, r.axis, &r.to),
            ) else {
                continue;
            };
            let (s0, s1) = (a.min(b).clamp(0.0, 1.0), a.max(b).clamp(0.0, 1.0));
            if s1 <= s0 {
                continue;
            }
            let (x0, x1, y0, y1) = if self.ref_vertical(r.axis) {
                (s0, s1, 0.0, 1.0)
            } else {
                (0.0, 1.0, 1.0 - s1, 1.0 - s0)
            };
            let bx = Rect::new(
                x0 * plot.width,
                y0 * plot.height,
                x1 * plot.width,
                y1 * plot.height,
            );
            out.rect(
                key(PartRole::Band, 0, r.id),
                frame,
                format!("Band · {}", r.label),
                bx,
                Spec {
                    fill: tinted(&r.colour, BAND_TINT),
                    radii: RoundedRectRadii::default(),
                    insets: Insets {
                        left: pct(x0 * 100.0),
                        right: pct((1.0 - x1) * 100.0),
                        top: pct(y0 * 100.0),
                        bottom: pct((1.0 - y1) * 100.0),
                        margin_auto: AutoMargins::default(),
                    },
                },
            );
            // A band's `{value}` writes both ends, an axis end left out.
            let ends: Vec<&str> = [&ta, &tb]
                .into_iter()
                .map(String::as_str)
                .filter(|t| !t.is_empty())
                .collect();
            let words = r.label.replace("{value}", &ends.join("–"));
            self.reference_label(r, &words, bx, true, out, frame);
        }
    }

    /// The chart's reference lines over the marks, in a *Reference lines*
    /// frame, each with its label; a line outside the axis's range is left out
    /// and said.
    pub(super) fn reference_lines(&self, chart: &Chart, data: &Data, out: &mut Out) {
        let lines: Vec<&super::Reference> = chart
            .references
            .iter()
            .filter(|r| r.visible && r.kind == super::RefKind::Line)
            .collect();
        if lines.is_empty() {
            return;
        }
        let plot = self.plot;
        let frame = key(PartRole::References, 1, 0);
        out.frame_pinned(
            frame,
            Some(self.plot_key),
            "Reference lines",
            Rect::from_origin_size(Point::ZERO, plot),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for r in lines {
            let Some((s, text)) = self.ref_share(chart, data, r.axis, &r.at) else {
                continue;
            };
            let name = if r.label.trim().is_empty() {
                "Reference".to_string()
            } else {
                r.label.replace("{value}", "").trim().to_string()
            };
            if !(-1e-9..=1.0 + 1e-9).contains(&s) {
                out.left_out
                    .push(format!("{name} is outside the axis's range"));
                continue;
            }
            let vertical = self.ref_vertical(r.axis);
            let k = key(PartRole::Reference, 0, r.id);
            let (bx, insets) = rule_at(vertical, s, plot, r.width.max(0.5));
            if r.dash == super::Dash::Solid {
                out.rect(
                    k,
                    frame,
                    format!("Reference · {name}"),
                    bx,
                    Spec {
                        fill: r.colour.clone(),
                        radii: RoundedRectRadii::default(),
                        insets,
                    },
                );
            } else {
                let mut p = kurbo::BezPath::new();
                if vertical {
                    p.move_to((s * plot.width, 0.0));
                    p.line_to((s * plot.width, plot.height));
                } else {
                    let y = (1.0 - s) * plot.height;
                    p.move_to((0.0, y));
                    p.line_to((plot.width, y));
                }
                let mut stroke = line_stroke(r.colour.clone(), r.width, r.dash);
                stroke.cap = kurbo::Cap::Butt;
                out.path(
                    k,
                    frame,
                    format!("Reference · {name}"),
                    p,
                    plot,
                    Vec::new(),
                    vec![stroke],
                    1.0,
                );
            }
            let words = r.label.replace("{value}", &text);
            self.reference_label(r, &words, bx, false, out, frame);
        }
    }

    /// A reference's label in its colour and the value labels' type: along a
    /// line on the side away from the plot's edge, at its start, middle or end;
    /// inside a band at its top-left. One that would cover a label already
    /// placed takes the line's other side, else is left out and said. Empty
    /// writes none.
    fn reference_label(
        &self,
        r: &super::Reference,
        words: &str,
        bx: Rect,
        band: bool,
        out: &mut Out,
        parent: PartKey,
    ) {
        let words = words.trim();
        if words.is_empty() {
            return;
        }
        let plot = self.plot;
        let b = out.text.measure(words, Role::Value);
        let (w, h) = (b.width(), b.height());
        let pad = VALUE_GAP;
        let vertical = bx.width() < bx.height() && !band;
        // Where the label may sit, the side it prefers first.
        let sides: Vec<(f64, f64)> = if band {
            vec![(bx.x0 + pad, bx.y0 + pad)]
        } else if vertical {
            let y = match r.label_at {
                super::LabelAt::End => pad,
                super::LabelAt::Middle => (plot.height - h) / 2.0,
                super::LabelAt::Start => plot.height - h - pad,
            };
            // Right of the line, unless that runs past the plot.
            let (right, left) = (bx.x1 + pad, bx.x0 - pad - w);
            if right + w <= plot.width {
                vec![(right, y), (left, y)]
            } else {
                vec![(left, y), (right, y)]
            }
        } else {
            let x = match r.label_at {
                super::LabelAt::End => plot.width - w - pad,
                super::LabelAt::Middle => (plot.width - w) / 2.0,
                super::LabelAt::Start => pad,
            };
            // Above the line, unless that runs past the plot's top.
            let (above, below) = (bx.y0 - pad - h, bx.y1 + pad);
            if above >= 0.0 {
                vec![(x, above), (x, below)]
            } else {
                vec![(x, below), (x, above)]
            }
        };
        // The first side clear of the labels already placed; none clear, it is left out.
        let rect = |(x, y): (f64, f64)| Rect::from_origin_size(Point::new(x, y), Size::new(w, h));
        let free = sides.iter().map(|s| rect(*s)).find(|lb| {
            out.ref_labels
                .iter()
                .all(|t| t.intersect(*lb).area() <= 0.0)
        });
        let Some(lb) = free else {
            out.left_out.push(format!(
                "{words}: its label would cover another reference's"
            ));
            return;
        };
        out.ref_labels.push(lb);
        let (x, y) = (lb.x0, lb.y0);
        out.label(
            key(PartRole::ReferenceLabel, 0, r.id),
            parent,
            format!("Label · {words}"),
            words,
            Role::Value,
            Point::new(x - b.x0, y - b.y0),
            centred(
                lb.center().x / plot.width.max(1e-9) * 100.0,
                lb.center().y / plot.height.max(1e-9) * 100.0,
            ),
            0.0,
        );
        if let Some(p) = out.parts.last_mut() {
            p.fills = fill(r.colour.clone());
        }
    }
}

/// The share of its colour a reference band is filled with.
const BAND_TINT: f32 = 0.07;

/// A categorical chart's body: its grid with the value axis's track and labels,
/// the category axis's track, and the plot with its gridlines and baseline.
pub(super) fn axes(
    chart: &Chart,
    data: &Data,
    body: Size,
    body_at: Point,
    out: &mut Out,
    spec: AxisSpec,
) -> Axes {
    let o = &chart.options;
    let AxisSpec {
        horizontal,
        lo,
        hi,
        zero,
        percent,
        x,
        ends,
    } = spec;
    let n_cat = data.categories.len();
    // The line-end labels' track past the plot: the widest label and a gap.
    let end_w = ends
        .iter()
        .map(|(_, s, ..)| out.text.measure(s, Role::Legend).width() + AXIS_GAP)
        .fold(0.0, f64::max);
    // The value axis's labels decide its thickness, and the category labels
    // the other axis's.
    let va = &o.value_axis;
    let ca = &o.category_axis;
    let label_h = out.text.measure("0", Role::Tick).height();
    let mut value_fmt = va.format.clone();
    if percent {
        value_fmt.percent = true;
    }
    // A first guess of the plot's length along the value axis, for the count.
    let along = if horizontal { body.width } else { body.height } * 0.8;
    let mut axis_va = va.clone();
    axis_va.start_at_zero = zero || va.start_at_zero;
    let (spec_lo, spec_hi) = (lo, hi);
    // An Auto range takes in each typed value-axis reference that asks to be.
    let (mut lo, mut hi) = (lo, hi);
    if va.range.is_none() {
        for r in chart
            .references
            .iter()
            .filter(|r| r.visible && r.in_range && r.axis == super::RefAxis::Value)
        {
            for a in [&r.at, &r.to] {
                if let super::At::Value(v) = a
                    && (r.kind == super::RefKind::Band || std::ptr::eq(a, &r.at))
                {
                    lo = lo.min(*v);
                    hi = hi.max(*v);
                }
            }
        }
    }
    let t = ticks_for(&axis_va, lo, hi, along, label_h);
    out.extents[0] = Some((t.min, t.max));
    // What the marks span, zero included where they stand on it.
    let (mark_lo, mark_hi) = if zero {
        (spec_lo.min(0.0), spec_hi.max(0.0))
    } else {
        (spec_lo, spec_hi)
    };
    let mut cut = va.range.is_some() && past_range(&t, mark_lo, mark_hi);
    let tick_text: Vec<String> = t
        .values
        .iter()
        .map(|v| {
            // A percent axis counts places in the shares it writes, not the step.
            let d = if value_fmt.percent {
                scale::decimals_of(t.step * 100.0)
            } else {
                t.decimals()
            };
            scale::format(*v, &value_fmt, d)
        })
        .collect();
    let tick_boxes: Vec<Rect> = tick_text
        .iter()
        .map(|s| out.text.measure(s, Role::Tick))
        .collect();
    let va_show = va.show && va.labels;
    let ca_show = ca.show && ca.labels;
    // Tick marks stand between the plot and the labels, pushing them out.
    let va_tick = if va.show && va.ticks { TICK_LEN } else { 0.0 };
    let ca_tick = if ca.show && ca.ticks { TICK_LEN } else { 0.0 };
    let (va_gap, ca_gap) = (AXIS_GAP + va_tick, AXIS_GAP + ca_tick);
    let va_turn = set_turn(va.angle);
    let va_thick = if !va_show {
        va_tick
    } else if horizontal && va_turn == 0.0 {
        label_h + va_gap
    } else {
        tick_boxes
            .iter()
            .map(|b| {
                let (across, down) = turned_reach(*b, va_turn);
                if horizontal { down } else { across }
            })
            .fold(0.0, f64::max)
            + va_gap
    };
    // A title's text and box, in its own track past its axis's labels.
    let title_of = |a: &Axis| {
        let t = a.title.trim();
        (a.show && !t.is_empty()).then(|| (t.to_string(), out.text.measure(t, Role::Title)))
    };
    let (va_title, ca_title) = (title_of(va), title_of(ca));
    let title_thick =
        |t: &Option<(String, Rect)>| t.as_ref().map_or(0.0, |(_, b)| b.height() + AXIS_GAP);

    // A scatter's X axis is numbers on ticks, spaced for labels four high.
    let x_ticks = x.map(|(lo, hi)| {
        let fit = ((body.width - va_thick) / (label_h * 4.0)).floor().max(1.0) as u32;
        let count = ca.tick_count.unwrap_or(5.min(fit));
        let (lo, hi) = if ca.start_at_zero {
            (lo.min(0.0), hi.max(0.0))
        } else {
            (lo, hi)
        };
        scale::ticks(lo, hi, count, ca.range)
    });
    out.extents[1] = x_ticks.as_ref().map(|t| (t.min, t.max));
    if let (Some(xt), Some((lo, hi))) = (&x_ticks, x) {
        cut |= ca.range.is_some() && past_range(xt, lo, hi);
    }
    if cut {
        out.left_out
            .push("Values past the axis's range are cut at the plot's edge".into());
    }
    let x_text: Vec<String> = x_ticks.as_ref().map_or_else(Vec::new, |xt| {
        xt.values
            .iter()
            .map(|v| scale::format(*v, &ca.format, xt.decimals()))
            .collect()
    });
    // Category labels: flat, or turned and thinned where they would touch.
    let mut cat_boxes: Vec<Rect> = match &x_ticks {
        Some(_) => x_text
            .iter()
            .map(|s| out.text.measure(s, Role::Tick))
            .collect(),
        None => category_boxes(&data.categories, |c| out.text.measure(c, Role::Tick)),
    };
    let band_len_guess = if horizontal {
        body.height
    } else {
        body.width - va_thick
    } / n_cat.max(1) as f64;
    let (turn, every) = if x_ticks.is_some() {
        (set_turn(ca.angle), 1)
    } else if horizontal {
        // Beside the plot a turned label takes more of its band, so it thins
        // by how far it reaches down.
        let turn = set_turn(ca.angle);
        let need = if turn == 0.0 {
            label_h * 1.2
        } else {
            cat_boxes
                .iter()
                .map(|b| turned_reach(*b, turn).1)
                .fold(0.0, f64::max)
                + 4.0
        };
        (turn, thin_every(need, band_len_guess))
    } else {
        category_turn(ca.angle, &cat_boxes, band_len_guess, label_h)
    };
    // The labels written are measured exactly, wherever `category_boxes`
    // stood in its widest guess.
    if x_ticks.is_none() && data.categories.len() > MEASURE_ALL_CATEGORIES {
        for (c, name) in data.categories.iter().enumerate().step_by(every.max(1)) {
            cat_boxes[c] = out.text.measure(name, Role::Tick);
        }
    }
    let ca_thick = if !ca_show {
        ca_tick
    } else {
        cat_boxes
            .iter()
            .map(|b| {
                let (across, down) = turned_reach(*b, turn);
                if horizontal { across } else { down }
            })
            .fold(0.0, f64::max)
            + ca_gap
    };

    // The body grid: the value axis beside the plot, the category axis under it
    // (a bar chart has them the other way round), each title in a track past
    // its axis's. An axis frame spans its title's track too.
    let (side_title, under_title) = if horizontal {
        (&ca_title, &va_title)
    } else {
        (&va_title, &ca_title)
    };
    let (side_axis_w, under_axis_h) = if horizontal {
        (ca_thick, va_thick)
    } else {
        (va_thick, ca_thick)
    };
    let (side_title_w, under_title_h) = (title_thick(side_title), title_thick(under_title));
    let (left_w, bottom_h) = (side_axis_w + side_title_w, under_axis_h + under_title_h);
    let left_at_end = if horizontal {
        ca.side == AxisSide::End
    } else {
        va.side == AxisSide::End
    };
    let bottom_at_top = if horizontal {
        va.side == AxisSide::End
    } else {
        ca.side == AxisSide::End
    };
    let plot = Size::new(
        (body.width - left_w - end_w).max(0.0),
        (body.height - bottom_h).max(0.0),
    );
    let px_track = |v: f64| Track::Size(TrackSize::Breadth(TrackBreadth::Px(v)));
    // `minmax(0, 1fr)`: a bare `1fr` keeps the plot's stored size as its least
    // (`auto`'s minimum), so a chart made smaller would not shrink its plot.
    let fr = Track::Size(TrackSize::MinMax {
        min: TrackBreadth::Px(0.0),
        max: TrackBreadth::Fr(1.0),
    });
    // An axis's tracks out from the plot: its labels', then its title's.
    let outward = |axis: f64, title: &Option<(String, Rect)>, title_w: f64| {
        let mut t = vec![px_track(axis)];
        if title.is_some() {
            t.push(px_track(title_w));
        }
        t
    };
    let side_tracks = outward(side_axis_w, side_title, side_title_w);
    let under_tracks = outward(under_axis_h, under_title, under_title_h);
    let (side_span, under_span) = (side_tracks.len() as u16, under_tracks.len() as u16);
    let lay = |at_end: bool, mut tracks: Vec<Track>| {
        if at_end {
            tracks.insert(0, fr.clone());
        } else {
            tracks.reverse();
            tracks.push(fr.clone());
        }
        tracks
    };
    let mut columns = lay(left_at_end, side_tracks);
    let rows = lay(!bottom_at_top, under_tracks);
    let (n_cols, n_rows) = (columns.len() as i16, rows.len() as i16);
    // Past everything else on the right, outside a right-hand axis.
    if end_w > 0.0 {
        columns.push(px_track(end_w));
    }
    let body_key = key(PartRole::Body, 0, 0);
    out.frame(
        body_key,
        None,
        "Body",
        Rect::from_origin_size(body_at, body),
        Some(Display::Grid(Grid {
            columns,
            rows,
            ..Grid::default()
        })),
        body_item(
            matches!(
                o.legend.position,
                LegendPosition::Left | LegendPosition::Right
            ) && !data.series.is_empty(),
        ),
    );
    let (plot_col, side_col) = if left_at_end { (1, 2) } else { (n_cols, 1) };
    let (plot_row, under_row) = if bottom_at_top { (n_rows, 1) } else { (1, 2) };
    let lines = |start: i16, span: u16| GridLines {
        start: GridPlacement::Line(start),
        end: if span > 1 {
            GridPlacement::Span(span)
        } else {
            GridPlacement::Auto
        },
    };
    let cell = |(col, col_span): (i16, u16), (row, row_span): (i16, u16)| LayoutItem {
        width: Dimension::Percent(100.0),
        height: Dimension::Percent(100.0),
        grid_column: lines(col, col_span),
        grid_row: lines(row, row_span),
        ..LayoutItem::default()
    };
    let plot_x = if left_at_end { 0.0 } else { left_w };
    let plot_y = if bottom_at_top { bottom_h } else { 0.0 };
    let plot_box = Rect::from_origin_size(Point::new(plot_x, plot_y), plot);
    let side_box = Rect::from_origin_size(
        Point::new(if left_at_end { plot.width } else { 0.0 }, plot_y),
        Size::new(left_w, plot.height),
    );
    let under_box = Rect::from_origin_size(
        Point::new(plot_x, if bottom_at_top { 0.0 } else { plot.height }),
        Size::new(plot.width, bottom_h),
    );

    // Keys and names of the two axis frames, by which one is the value axis.
    let (side_role, under_role) = if horizontal {
        (PartRole::CategoryAxis, PartRole::ValueAxis)
    } else {
        (PartRole::ValueAxis, PartRole::CategoryAxis)
    };
    let side_key = key(side_role, 0, 0);
    let under_key = key(under_role, 0, 0);
    let plot_key = key(PartRole::Plot, 0, 0);
    let axis_name = |r: PartRole| {
        if r == PartRole::ValueAxis {
            "Value axis"
        } else {
            "Category axis"
        }
    };
    out.frame(
        side_key,
        Some(body_key),
        axis_name(side_role),
        side_box,
        None,
        cell((side_col, side_span), (plot_row, 1)),
    );
    out.frame(
        under_key,
        Some(body_key),
        axis_name(under_role),
        under_box,
        None,
        cell((plot_col, 1), (under_row, under_span)),
    );
    out.frame(
        plot_key,
        Some(body_key),
        "Plot",
        plot_box,
        None,
        cell((plot_col, 1), (plot_row, 1)),
    );

    // Along the value axis, as a share of the plot from its start: up from the
    // bottom for columns, right from the left for bars.
    let across_len = if horizontal { plot.height } else { plot.width };
    let value_share = |v: f64| t.t(v);

    // Each line named at its last value, beside the plot: centred there, then
    // pushed apart down and back up inside the plot's height.
    if end_w > 0.0 {
        let ends_key = key(PartRole::EndLabel, 0, 0);
        let ends_box = Rect::from_origin_size(
            Point::new(left_w + plot.width, plot_y),
            Size::new(end_w, plot.height),
        );
        out.frame(
            ends_key,
            Some(body_key),
            "Line ends",
            ends_box,
            None,
            cell((n_cols + 1, 1), (plot_row, 1)),
        );
        let mut placed: Vec<(usize, Rect, f64)> = ends
            .iter()
            .enumerate()
            .map(|(i, (_, s, v, _))| {
                let b = out.text.measure(s, Role::Legend);
                (i, b, (1.0 - value_share(*v)) * plot.height)
            })
            .collect();
        placed.sort_by(|a, b| a.2.total_cmp(&b.2));
        let h = |b: &Rect| b.height();
        // Down: each at least a label below the one above.
        for i in 1..placed.len() {
            let least = placed[i - 1].2 + (h(&placed[i - 1].1) + h(&placed[i].1)) / 2.0;
            placed[i].2 = placed[i].2.max(least);
        }
        // Up: the last inside the plot, each at most a label above the one below.
        if let Some(last) = placed.last_mut() {
            last.2 = last.2.min(plot.height - h(&last.1) / 2.0);
        }
        for i in (0..placed.len().saturating_sub(1)).rev() {
            let most = placed[i + 1].2 - (h(&placed[i].1) + h(&placed[i + 1].1)) / 2.0;
            placed[i].2 = placed[i].2.min(most).max(h(&placed[i].1) / 2.0);
        }
        for (i, b, y) in placed {
            let (col, text, _, fill_) = &ends[i];
            let mut insets = centred_y(y / plot.height.max(1e-9) * 100.0);
            insets.left = px(AXIS_GAP);
            out.label(
                key(PartRole::EndLabel, *col, 1),
                ends_key,
                format!("End · {text}"),
                text,
                Role::Legend,
                Point::new(AXIS_GAP - b.x0, y - b.height() / 2.0 - b.y0),
                insets,
                0.0,
            );
            // Under *Text* the label keeps the legend's ink `out.label` gave it.
            if o.legend.end_ink == super::EndInk::Series
                && let Some(p) = out.parts.last_mut()
            {
                p.fills = fill(fill_.clone());
            }
        }
    }

    // Value tick labels.
    let value_axis_key = key(PartRole::ValueAxis, 0, 0);
    if va_show {
        let (frame_w, frame_h) = if horizontal {
            (under_box.width(), under_box.height())
        } else {
            (side_box.width(), side_box.height())
        };
        for (i, (s, b)) in tick_text.iter().zip(&tick_boxes).enumerate() {
            let share = value_share(t.values[i]);
            let name = format!("Tick {s}");
            let k = key(PartRole::TickLabel, 0, i as u32);
            let frame = Size::new(frame_w, frame_h);
            let (at, insets) = if horizontal {
                let centre = share * frame_w;
                turned_label(*b, va_turn, true, centre, va_gap, frame, !bottom_at_top)
            } else {
                let centre = (1.0 - share) * frame_h;
                turned_label(*b, va_turn, false, centre, va_gap, frame, left_at_end)
            };
            out.label(k, value_axis_key, name, s, Role::Tick, at, insets, va_turn);
        }
    }
    // Value tick marks, out from the plot's edge at each tick.
    if va_tick > 0.0 {
        let (frame, from_start) = if horizontal {
            (under_box.size(), !bottom_at_top)
        } else {
            (side_box.size(), left_at_end)
        };
        for (i, v) in t.values.iter().enumerate() {
            let share = value_share(*v);
            let along = if horizontal { share } else { 1.0 - share };
            let (bx, insets) = tick_mark(!horizontal, along, from_start, frame, va.line_width);
            out.rect(
                key(PartRole::Tick, 0, i as u32),
                value_axis_key,
                format!("Tick mark {}", tick_text[i]),
                bx,
                Spec {
                    fill: set(&va.colour),
                    radii: RoundedRectRadii::default(),
                    insets,
                },
            );
        }
    }
    // Each title in its own track, centred on the plot along its axis.
    let titles = [
        (side_title, side_key, true, left_at_end),
        (under_title, under_key, false, !bottom_at_top),
    ];
    for (title, axis_key, turned, edge) in titles {
        let Some((text, b)) = title else { continue };
        let series = u32::from(axis_key.role == PartRole::CategoryAxis);
        let frame = if turned { side_box } else { under_box };
        let length = if turned {
            frame.height()
        } else {
            frame.width()
        };
        let (shown, b) = within(text, *b, length, out.text, Role::Title);
        let (at, insets, turn) = title_place(b, frame.size(), turned, edge);
        out.label(
            key(PartRole::AxisTitle, series, 0),
            axis_key,
            format!("Title {text}"),
            &shown,
            Role::Title,
            at,
            insets,
            turn,
        );
    }

    // The plot's own background under everything in it.
    if let Some(ground) = &o.plot.fill {
        let r = o.plot.radius;
        out.rect(
            key(PartRole::Ground, 0, 0),
            plot_key,
            "Ground".into(),
            Rect::from_origin_size(Point::ZERO, plot),
            Spec {
                fill: ground.clone(),
                radii: RoundedRectRadii::from_single_radius(r),
                insets: fill_insets(),
            },
        );
    }
    // The plot's grid and its lines.
    let grid_key = key(PartRole::Grid, 0, 0);
    out.frame_pinned(
        grid_key,
        Some(plot_key),
        "Grid",
        Rect::from_origin_size(Point::ZERO, plot),
        None,
        LayoutItem::default(),
        fill_insets(),
    );
    if va.show && va.grid.show {
        for (i, v) in t.values.iter().enumerate() {
            let share = value_share(*v);
            let name = format!("Gridline {}", tick_text[i]);
            let k = key(PartRole::Gridline, 0, i as u32);
            out.gridline(k, grid_key, name, horizontal, share, plot, &va.grid);
        }
    }
    if let Some(xt) = &x_ticks
        && ca.show
        && ca.grid.show
    {
        for (i, v) in xt.values.iter().enumerate() {
            out.gridline(
                key(PartRole::Gridline, 1, i as u32),
                grid_key,
                format!("Gridline {}", x_text[i]),
                true,
                xt.t(*v),
                plot,
                &ca.grid,
            );
        }
    }
    if ca.show && ca.line {
        // The baseline at zero; at the plot's edge on its axis's side when zero
        // is out of range.
        let zero = value_share(0.0);
        let at_zero = (-1e-9..=1.0 + 1e-9).contains(&zero);
        let edge = if horizontal {
            left_at_end
        } else {
            bottom_at_top
        };
        let share = if at_zero {
            zero
        } else {
            f64::from(u8::from(edge))
        };
        let (bx, insets) = rule_at(horizontal, share, plot, ca.line_width);
        out.rect(
            key(PartRole::AxisLine, 1, 0),
            grid_key,
            if at_zero { "Baseline" } else { "Axis line" }.into(),
            bx,
            Spec {
                fill: set(&ca.colour),
                radii: RoundedRectRadii::default(),
                insets,
            },
        );
    }
    if va.show && va.line {
        // Along the plot's edge on the value axis's side.
        let edge = if horizontal {
            bottom_at_top
        } else {
            left_at_end
        };
        let (bx, insets) = rule_at(!horizontal, f64::from(u8::from(edge)), plot, va.line_width);
        out.rect(
            key(PartRole::AxisLine, 0, 0),
            grid_key,
            "Value axis line".into(),
            bx,
            Spec {
                fill: set(&va.colour),
                radii: RoundedRectRadii::default(),
                insets,
            },
        );
    }

    Axes {
        horizontal,
        t,
        plot,
        plot_key,
        across_len,
        band: across_len / n_cat.max(1) as f64,
        ca_show,
        every,
        cat_boxes,
        turn,
        side_box,
        under_box,
        left_at_end,
        bottom_at_top,
        ca_gap,
        ca_ticks: (ca_tick > 0.0).then(|| (set(&ca.colour), ca.line_width)),
        x: x_ticks,
        x_text,
        value_fmt,
        cut,
    }
}

/// Whether marks spanning `lo..=hi` reach past `t`'s domain, which only a
/// typed range allows.
fn past_range(t: &Ticks, lo: f64, hi: f64) -> bool {
    let slack = (t.max - t.min).abs() * 1e-9;
    lo < t.min - slack || hi > t.max + slack
}

impl Axes {
    /// The category labels, every `every`th, centred on their band.
    pub(super) fn category_labels(&self, data: &Data, out: &mut Out) {
        let (horizontal, left_at_end, bottom_at_top) =
            (self.horizontal, self.left_at_end, self.bottom_at_top);
        let (band, across_len, every, turn) =
            (self.band, self.across_len.max(1e-9), self.every, self.turn);
        let (side_box, under_box, cat_boxes) = (self.side_box, self.under_box, &self.cat_boxes);
        let cat_axis_key = key(PartRole::CategoryAxis, 0, 0);
        let frame = if horizontal { side_box } else { under_box };
        // Tick marks: at a scatter's X ticks, else at the centre of every
        // category a label is written for, so a long axis draws no more ticks
        // than labels.
        if let Some((colour, width)) = &self.ca_ticks {
            let at: Vec<(usize, f64, String)> = match &self.x {
                Some(xt) => xt
                    .values
                    .iter()
                    .zip(&self.x_text)
                    .enumerate()
                    .map(|(i, (v, s))| (i, xt.t(*v), s.clone()))
                    .collect(),
                None => data
                    .categories
                    .iter()
                    .enumerate()
                    .filter(|(c, _)| c % every == 0)
                    .map(|(c, name)| (c, (c as f64 + 0.5) * band / across_len, name.clone()))
                    .collect(),
            };
            let from_start = if horizontal {
                left_at_end
            } else {
                !bottom_at_top
            };
            for (i, along, name) in at {
                let (bx, insets) = tick_mark(horizontal, along, from_start, frame.size(), *width);
                out.rect(
                    key(PartRole::Tick, 1, i as u32),
                    cat_axis_key,
                    format!("Tick mark {name}"),
                    bx,
                    Spec {
                        fill: colour.clone(),
                        radii: RoundedRectRadii::default(),
                        insets,
                    },
                );
            }
        }
        if !self.ca_show {
            return;
        }
        let gap = self.ca_gap;
        // A scatter's X axis writes number ticks at their place; any other,
        // every `every`th category at its band's centre.
        let items: Vec<(f64, &String, Rect, PartKey, String)> = match &self.x {
            Some(xt) => self
                .x_text
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    (
                        xt.t(xt.values[i]) * across_len,
                        s,
                        cat_boxes[i],
                        key(PartRole::TickLabel, 1, i as u32),
                        format!("Tick {s}"),
                    )
                })
                .collect(),
            None => data
                .categories
                .iter()
                .enumerate()
                .filter(|(c, _)| c % every == 0)
                .map(|(c, name)| {
                    (
                        (c as f64 + 0.5) * band,
                        name,
                        cat_boxes[c],
                        key(PartRole::CategoryLabel, 0, c as u32),
                        format!("Category {name}"),
                    )
                })
                .collect(),
        };
        for (centre, name, b, k, label_name) in items {
            let (at, insets) = if horizontal {
                turned_label(b, turn, false, centre, gap, frame.size(), left_at_end)
            } else {
                turned_label(b, turn, true, centre, gap, frame.size(), !bottom_at_top)
            };
            out.label(
                k,
                cat_axis_key,
                label_name,
                name,
                Role::Tick,
                at,
                insets,
                turn,
            );
        }
    }
}

#[cfg(test)]
mod category_box_tests {
    use super::*;

    /// A width where `W` is three times `i`, and leading and trailing spaces
    /// set nothing, as in a laid line.
    fn weighted(s: &str) -> Rect {
        let w: f64 = s
            .trim()
            .chars()
            .map(|c| if c == 'W' { 3.0 } else { 1.0 })
            .sum();
        Rect::new(0.0, 0.0, w, 10.0)
    }

    /// Past the cap only 64 labels are measured whole, and no box is under its
    /// label's real size, though the labels longest by characters are the
    /// narrowest and the widest are wide only with their spaces.
    /// flip: `category_boxes` measuring a space alone, or picking the labels
    /// longest by characters with the stand-in from those alone → fails at
    /// "never under a label's size". Either the ranking or the stand-in alone
    /// keeps the boxes covered.
    #[test]
    fn many_labels_measure_only_the_widest() {
        let names: Vec<String> = (0..1000)
            .map(|i| match i % 3 {
                0 => "i".repeat(12),
                1 => "W".repeat(7),
                _ => "W W W W W W".to_string(),
            })
            .collect();
        let real: Vec<f64> = names[..3].iter().map(|n| weighted(n).width()).collect();
        assert_eq!(real, [12.0, 21.0, 23.0], "the fixture's widths");
        let whole = std::cell::Cell::new(0);
        let boxes = category_boxes(&names, |s| {
            if names.iter().any(|n| n == s) {
                whole.set(whole.get() + 1);
            }
            weighted(s)
        });
        assert_eq!(whole.get(), 64, "measured whole");
        for (b, n) in boxes.iter().zip(&names) {
            assert!(
                b.width() >= weighted(n).width(),
                "never under a label's size: {n}"
            );
        }
    }
}
