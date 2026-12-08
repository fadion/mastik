//! The Chart card's Axes tab: an axis's line and ticks, gridlines, range and
//! labels, and the extent an axis starts at when its range is typed.

use super::*;

/// Gridline cell `i` (*None*, *Solid*, *Dashed*) picked over gridlines that
/// `show` and are `dashed`: whether they show, whether dashed, and whether the
/// show changed (the step is then *‹Axis› gridlines*, else the dashed one's).
/// *None* keeps the dash, so turning the gridlines back on restores it.
pub(super) fn gridlines_at(show: bool, dashed: bool, i: usize) -> (bool, bool, bool) {
    let (on, dash) = match i {
        0 => (false, dashed),
        1 => (true, false),
        _ => (true, true),
    };
    (on, dash, on != show)
}

/// Whether `chart`'s value axis (`value`) or category axis runs up the side:
/// every axis does but a horizontal chart's value axis (a bar chart's, a Bar
/// waterfall's) and any other chart's category axis.
pub(super) fn axis_upright(chart: &Chart, value: bool) -> bool {
    let across = chart.kind == ChartKind::Bar
        || (chart.kind == ChartKind::Waterfall && chart.options.waterfall.horizontal);
    value != across
}

/// Why a radar's axis line and ticks are disabled: it draws none.
const RADAR_AXIS: &str = "A radar draws no axis line or ticks";

/// Why a radar's label angle and side are disabled: its labels sit round the
/// ring and up the first spoke.
const RADAR_LABELS: &str = "A radar sets its labels round the ring";

/// The range an axis starts at when *Auto range* is turned off: its data's
/// extent on nice steps, with zero where the kind or *Start at zero* holds it,
/// so the chart looks as it did until a bound is typed. `value` is the value
/// axis; the other is a scatter's X.
pub(super) fn auto_extent(chart: &Chart, value: bool) -> (f64, f64) {
    let t = &chart.table;
    let numbers = |col: chart::ColumnId| -> Vec<Option<f64>> {
        t.index_of(col).map_or_else(Vec::new, |i| {
            t.rows.iter().map(|r| chart::parse_number(&r[i])).collect()
        })
    };
    let shown: Vec<chart::ColumnId> = chart.shown_series().collect();
    let o = &chart.options;
    let stacking = match chart.kind {
        ChartKind::Column | ChartKind::Bar => o.bars.stacking,
        ChartKind::Area => o.lines.area_stacking,
        _ => Stacking::Apart,
    };
    let mut seen: Vec<f64> = Vec::new();
    if !value {
        seen.extend(
            chart
                .mapping
                .category
                .map_or_else(Vec::new, numbers)
                .into_iter()
                .flatten(),
        );
    } else if stacking == Stacking::Percent {
        seen.extend([0.0, 1.0]);
    } else if stacking == Stacking::Stacked {
        let mut ups = vec![0.0; t.rows.len()];
        let mut downs = vec![0.0; t.rows.len()];
        for col in &shown {
            for (r, v) in numbers(*col).into_iter().enumerate() {
                match v {
                    Some(v) if v >= 0.0 => ups[r] += v,
                    Some(v) => downs[r] += v,
                    None => {}
                }
            }
        }
        seen.extend(ups.into_iter().chain(downs));
    } else {
        for col in &shown {
            seen.extend(numbers(*col).into_iter().flatten());
        }
    }
    let axis = if value {
        &o.value_axis
    } else {
        &o.category_axis
    };
    let zero = axis.start_at_zero
        || (value && !matches!(chart.kind, ChartKind::Line | ChartKind::Scatter));
    if zero {
        seen.push(0.0);
    }
    let lo = seen.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = seen.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let ticks = chart::scale::ticks(lo, hi, axis.tick_count.unwrap_or(5), None);
    (ticks.min, ticks.max)
}

/// The value axis's and the category axis's names, as `kind` calls them: the
/// Axes strip's tips and the picture's corner. Never a side, which the axis
/// may be moved off.
pub(super) fn axis_titles(kind: ChartKind) -> (&'static str, &'static str) {
    match kind {
        ChartKind::Scatter => ("Y axis", "X axis"),
        _ => ("Value axis", "Category axis"),
    }
}

impl MastikApp {
    /// Axes' rows for the value axis (`value`) or the category axis: its line
    /// and ticks, its gridlines, its range and its labels. `own` keeps its typed
    /// range and title, which a chart style never holds.
    pub(super) fn chart_axis_rows(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        value: bool,
        own: bool,
    ) {
        let pick = move |c: &Chart| {
            if value {
                c.options.value_axis.clone()
            } else {
                c.options.category_axis.clone()
            }
        };
        let put = move |c: &mut Chart, a: chart::Axis| {
            if value {
                c.options.value_axis = a
            } else {
                c.options.category_axis = a
            }
        };
        let axis = pick(chart);
        let label = if value { "Value axis" } else { "Category axis" };
        self.chart_switch(
            ui,
            id,
            chart,
            if value {
                "Show value axis"
            } else {
                "Show category axis"
            },
            axis.show,
            move |c, on| {
                let mut a = pick(c);
                a.show = on;
                put(c, a);
            },
        );
        // A radar's category axis styles its spokes, which draw while the axis
        // is hidden; everything else goes with the axis.
        let spokes_axis = !value && chart.kind == ChartKind::Radar;
        if !axis.show && !spokes_axis {
            return;
        }
        let upright = axis_upright(chart, value);
        // A radar draws its labels round the ring and up the first spoke, with
        // no axis line, ticks or title.
        let radar = chart.kind == ChartKind::Radar;
        if axis.show {
            self.chart_block(ui, "Line and ticks", |app, ui| {
                let off = ui::disable_unless(ui, !radar, |ui| {
                    let drawn = axis.line || axis.ticks;
                    let (line_label, tick_label) = match value {
                        true => ("Value axis line", "Value tick marks"),
                        false => ("Category axis line", "Category tick marks"),
                    };
                    let mut flip: Option<(&'static str, bool)> = None;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        let square = egui::Vec2::splat(ui::CONTROL_H);
                        for (is_line, on, label, glyph) in [
                            (true, axis.line, line_label, Glyph::AxisLine(upright)),
                            (false, axis.ticks, tick_label, Glyph::AxisTicks(upright)),
                        ] {
                            let (resp, _) = ui::field_button_drawn(
                                ui,
                                square,
                                ui::FieldButton::on_if(on),
                                None,
                                |p, r, ink| chart_glyph::paint(p, r, glyph, ink),
                            );
                            if resp.on_hover_text(label).clicked() {
                                flip = Some((label, is_line));
                            }
                        }
                        // Not snapped to halves: a slow scrub's tenth would round
                        // back to where it started every frame and never move.
                        app.chart_number_if(
                            ui,
                            if drawn {
                                Ok(())
                            } else {
                                Err("No axis line or ticks to size")
                            },
                            id,
                            chart,
                            ui.available_width(),
                            "Width",
                            "Axis line width",
                            Scrub::fine(0.05, 1).range(0.5..=8.0),
                            1,
                            move |c| pick(c).line_width,
                            move |c, v| {
                                let mut a = pick(c);
                                a.line_width = v.clamp(0.5, 8.0);
                                put(c, a);
                            },
                        );
                    });
                    if let Some((label, is_line)) = flip {
                        app.chart_each(id, chart, label, |c| {
                            let mut a = pick(c);
                            match is_line {
                                true => a.line = !axis.line,
                                false => a.ticks = !axis.ticks,
                            }
                            put(c, a);
                        });
                    }
                    let name = if value {
                        "Value axis colour"
                    } else {
                        "Category axis colour"
                    };
                    let held = ui::disable_unless(ui, drawn, |ui| {
                        app.chart_slot_row(ui, id, chart, ChartColour::Axis(value), name);
                    });
                    if !drawn {
                        held.response
                            .on_disabled_hover_text("No axis line or ticks to colour");
                    }
                });
                if radar {
                    off.response.on_disabled_hover_text(RADAR_AXIS);
                }
            });
        }
        // A band axis (columns, bars, lines, areas) draws no gridlines of its
        // own: only a scatter's X axis is a scale with ticks to rule.
        // A radar's category gridlines are its spokes.
        let grid = match value || matches!(chart.kind, ChartKind::Scatter | ChartKind::Radar) {
            true => Ok(()),
            false => Err("Only a scatter's X axis and a radar's spokes draw category gridlines"),
        };
        // A radar's spokes are switched in Marks; here they are only styled.
        let spokes = spokes_axis && chart.options.radar.spokes;
        let spokes_off = spokes_axis && !spokes;
        self.chart_block(ui, "Gridlines", |app, ui| {
            let shown = (axis.grid.show || spokes) && grid.is_ok() && !spokes_off;
            let at = match (shown, axis.grid.dashed) {
                (false, _) => 0,
                (true, false) => 1,
                (true, true) => 2,
            };
            let (show_step, dash_step) = match value {
                true => ("Value gridlines", "Dashed value gridlines"),
                false => ("Category gridlines", "Dashed category gridlines"),
            };
            let off = |i: usize| match grid {
                Err(why) => Some(why),
                Ok(()) if spokes_off => Some("The spokes are off: turn them on in Marks"),
                Ok(()) if spokes && i == 0 => Some("The spokes are on: turn them off in Marks"),
                Ok(()) => None,
            };
            let full = ui.available_width();
            let mut pick_at = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let cells = [
                    (Glyph::GridNone, "No gridlines"),
                    (Glyph::GridSolid, "Solid gridlines"),
                    (Glyph::GridDashed, "Dashed gridlines"),
                ];
                pick_at = ui::segmented_tipped(
                    ui,
                    full - CHART_SIDE_FIELD_W - ui::CARD_COL_GAP,
                    ui::SEGMENT_CELL_H,
                    3,
                    at,
                    |i| off(i).is_none(),
                    |i| off(i).unwrap_or(cells[i].1),
                    |p, i, r, on| {
                        let ink = ui::segment_ink_live(on, off(i).is_none());
                        chart_glyph::paint(p, r, cells[i].0, ink);
                    },
                );
                app.chart_number_if(
                    ui,
                    if shown {
                        Ok(())
                    } else {
                        Err("No gridlines to size")
                    },
                    id,
                    chart,
                    CHART_SIDE_FIELD_W,
                    "Width",
                    "Gridline width",
                    Scrub::fine(0.05, 1).range(0.5..=8.0),
                    1,
                    move |c| pick(c).grid.width,
                    move |c, v| {
                        let mut a = pick(c);
                        a.grid.width = v.clamp(0.5, 8.0);
                        put(c, a);
                    },
                );
            });
            if let Some(i) = pick_at {
                let (show, dashed, shows) =
                    gridlines_at(axis.grid.show || spokes, axis.grid.dashed, i);
                let step = if shows { show_step } else { dash_step };
                app.chart_each(id, chart, step, |c| {
                    let mut a = pick(c);
                    if !spokes {
                        a.grid.show = show;
                    }
                    a.grid.dashed = dashed;
                    put(c, a);
                });
            }
            if let Err(why) = grid {
                ui::selection_note(ui, why);
            }
            if shown {
                let name = if value {
                    "Value gridline colour"
                } else {
                    "Category gridline colour"
                };
                app.chart_slot_row(ui, id, chart, ChartColour::Grid(value), name);
            }
        });
        if !axis.show {
            return;
        }
        if value || chart.kind == ChartKind::Scatter {
            ui::labelled(ui, "Range", |ui| {
                let zero_held = !matches!(chart.kind, ChartKind::Line | ChartKind::Scatter);
                if !zero_held {
                    self.chart_switch(
                        ui,
                        id,
                        chart,
                        if value {
                            "Start at zero"
                        } else {
                            "Start X at zero"
                        },
                        axis.start_at_zero,
                        move |c, on| {
                            let mut a = pick(c);
                            a.start_at_zero = on;
                            put(c, a);
                        },
                    );
                }
                if own {
                    self.chart_axis_range(ui, id, chart, value);
                }
                if value {
                    self.chart_format(ui, id, chart, "chart-value-format", |c| {
                        &mut c.options.value_axis.format
                    });
                } else {
                    self.chart_format(ui, id, chart, "chart-x-format", |c| {
                        &mut c.options.category_axis.format
                    });
                }
                let auto = axis.tick_count.is_none();
                self.chart_switch(
                    ui,
                    id,
                    chart,
                    if value { "Auto ticks" } else { "Auto X ticks" },
                    auto,
                    move |c, on| {
                        let mut a = pick(c);
                        a.tick_count = (!on).then_some(5);
                        put(c, a);
                    },
                );
                if !auto {
                    self.chart_number(
                        ui,
                        id,
                        chart,
                        ui.available_width(),
                        "Ticks",
                        if value { "Tick count" } else { "X tick count" },
                        Scrub::whole(0.1).range(1.0..=100.0),
                        0,
                        move |c| f64::from(pick(c).tick_count.unwrap_or(5)),
                        move |c, v| {
                            let mut a = pick(c);
                            a.tick_count = Some(v.round().clamp(1.0, 100.0) as u32);
                            put(c, a);
                        },
                    );
                }
            });
        }
        // The axis's labels: their angle and side, drawn, then its title.
        self.chart_block(ui, "Labels", |app, ui| {
            let full = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let side_w = ui::segmented_square_w(2);
                let angles = [
                    (LabelAngle::Auto, "Auto"),
                    (LabelAngle::Flat, "0°"),
                    (LabelAngle::Slanted, "45°"),
                    (LabelAngle::Upright, "90°"),
                ];
                let glyphs = [
                    None,
                    Some(Glyph::AngleFlat),
                    Some(Glyph::AngleSlanted),
                    Some(Glyph::AngleUpright),
                ];
                let at = lit(&angles, axis.angle);
                let label = if value {
                    "Value label angle"
                } else {
                    "Category label angle"
                };
                let pick_at = ui::segmented_tipped(
                    ui,
                    full - side_w - ui::CARD_COL_GAP,
                    ui::SEGMENT_CELL_H,
                    4,
                    at,
                    |_| !radar,
                    |i| if radar { RADAR_LABELS } else { angles[i].1 },
                    |p, i, r, on| match glyphs[i] {
                        Some(g) => {
                            let ink = ui::segment_ink_live(on, !radar);
                            chart_glyph::paint(p, r, g, ink);
                        }
                        None => ui::segment_label(p, r, angles[i].1, on),
                    },
                );
                if let Some(i) = pick_at {
                    let v = angles[i].0;
                    app.chart_pick(id, chart, label, i, |c, _| {
                        let mut a = pick(c);
                        a.angle = v;
                        put(c, a);
                    });
                }
                // The sides the axis can stand on, by the way it runs.
                let sides = match upright {
                    true => [
                        (AxisSide::Start, Glyph::SideLeft, "Left"),
                        (AxisSide::End, Glyph::SideRight, "Right"),
                    ],
                    false => [
                        (AxisSide::Start, Glyph::SideBottom, "Bottom"),
                        (AxisSide::End, Glyph::SideTop, "Top"),
                    ],
                };
                app.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    side_w,
                    if value {
                        "Value axis side"
                    } else {
                        "Category axis side"
                    },
                    &sides,
                    axis.side,
                    |_| radar.then_some(RADAR_LABELS),
                    move |c, v| {
                        let mut a = pick(c);
                        a.side = v;
                        put(c, a);
                    },
                );
            });
            if own {
                let off = ui::disable_unless(ui, !radar, |ui| {
                    app.chart_axis_title(ui, id, chart, value, label);
                });
                if radar {
                    off.response
                        .on_disabled_hover_text("A radar draws no axis title");
                }
            }
        });
    }

    /// An axis's *Auto range* switch and, off, its Min and Max: the value axis's
    /// (`value`), or a scatter's X axis's.
    pub(super) fn chart_axis_range(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        value: bool,
    ) {
        let pick = move |c: &Chart| {
            if value {
                c.options.value_axis.clone()
            } else {
                c.options.category_axis.clone()
            }
        };
        let put = move |c: &mut Chart, a: chart::Axis| {
            if value {
                c.options.value_axis = a
            } else {
                c.options.category_axis = a
            }
        };
        let axis = pick(chart);
        {
            {
                let auto_range = axis.range.is_none();
                let label = if value { "Auto range" } else { "Auto X range" };
                if ui::switch_row(ui, label, auto_range).clicked() {
                    // Turned off, each chart starts at the extent it draws now.
                    let doc = &self.session.doc;
                    let mut ops = Vec::new();
                    let others = self
                        .chart_others
                        .iter()
                        .filter_map(|n| Some((*n, doc.get(*n).and_then(|x| x.chart())?.clone())));
                    for (n, own) in std::iter::once((id, chart.clone())).chain(others) {
                        let mut next = own.clone();
                        let mut a = pick(&next);
                        a.range = auto_range.then(|| self.drawn_extent(n, &own, value));
                        put(&mut next, a);
                        if doc.get(n).and_then(|x| x.chart()) != Some(&next) {
                            ops.push(Operation::SetChart {
                                id: n,
                                chart: Some(Box::new(next)),
                            });
                        }
                    }
                    if !ops.is_empty() {
                        self.session.name_step(label, icon::CHART);
                        self.commit_edit(Transaction(ops));
                    }
                }
                if let Some((lo, hi)) = axis.range {
                    // A drag settles on whole numbers unless the span is small
                    // enough to need fractions; a typed fraction still shows.
                    let span = (hi - lo).abs();
                    let step = (span / 100.0).max(0.01);
                    let fine = chart::scale::decimals_of(step).min(3);
                    let places = if span >= 10.0 { 0 } else { fine };
                    let decimals = usize::from(fine.max(2));
                    let scrub = Scrub::fine(step, u32::from(places));
                    self.chart_pair(ui, |app, ui, w| {
                        app.chart_number(
                            ui,
                            id,
                            chart,
                            w,
                            "Min",
                            if value { "Axis minimum" } else { "X minimum" },
                            scrub.clone(),
                            decimals,
                            move |c| pick(c).range.map_or(lo, |r| r.0),
                            move |c, v| {
                                let mut a = pick(c);
                                if let Some(r) = a.range.as_mut().filter(|r| v < r.1) {
                                    r.0 = v;
                                }
                                put(c, a);
                            },
                        );
                        app.chart_number(
                            ui,
                            id,
                            chart,
                            w,
                            "Max",
                            if value { "Axis maximum" } else { "X maximum" },
                            scrub,
                            decimals,
                            move |c| pick(c).range.map_or(hi, |r| r.1),
                            move |c, v| {
                                let mut a = pick(c);
                                if let Some(r) = a.range.as_mut().filter(|r| v > r.0) {
                                    r.1 = v;
                                }
                                put(c, a);
                            },
                        );
                    });
                }
            }
        }
    }

    /// An axis's title, typed; committed when the field lets go.
    pub(super) fn chart_axis_title(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        value: bool,
        label: &'static str,
    ) {
        let width = ui.available_width();
        self.chart_text(
            ui,
            id,
            chart,
            ("chart-axis-title", value),
            width,
            "Title",
            &format!("{label} title"),
            "Axis title",
            move |c| {
                Some(if value {
                    &mut c.options.value_axis.title
                } else {
                    &mut c.options.category_axis.title
                })
            },
        );
    }
}
