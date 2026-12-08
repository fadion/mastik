//! The Chart card's Marks tab: each kind's mark rows, the bar and slice rows a
//! chart style never holds, lollipops, waterfall steps, a series' style menu,
//! and the stroke every kind shares.

use super::*;

impl MastikApp {
    /// *Bars* or *Lollipops*, drawn, `width` wide; lollipops disabled on a
    /// stacked chart.
    pub(super) fn chart_bar_shape_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        width: f32,
    ) {
        // One reason on both controls: lollipops don't stack.
        let stacked = self.card_stacks(chart);
        self.chart_drawn_of(
            ui,
            id,
            chart,
            width,
            "Bar shape",
            &[
                (chart::BarShape::Bars, Glyph::Bars, "Bars"),
                (chart::BarShape::Lollipops, Glyph::Lollipops, "Lollipops"),
            ],
            chart.options.bars.shape,
            |i| (i == 1 && stacked).then_some("Lollipops do not stack"),
            |c, v| c.options.bars.shape = v,
        );
    }

    /// *Bar order*, drawn, and what a sorted chart sorts by.
    pub(super) fn chart_bar_order_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        ui::labelled(ui, "Bar order", |ui| {
            let w = ui.available_width();
            self.chart_drawn_of(
                ui,
                id,
                chart,
                w,
                "Bar order",
                ORDERS,
                chart.options.bars.order,
                |_| None,
                |c, v| c.options.bars.order = v,
            );
            self.chart_order_note(ui, chart);
        });
    }

    /// What a sorted column or bar chart sorts by, under its order.
    pub(super) fn chart_order_note(&mut self, ui: &mut egui::Ui, chart: &Chart) {
        if chart.options.bars.order == chart::Order::Table {
            return;
        }
        let by = if chart.options.bars.stacking == chart::Stacking::Apart {
            let first = chart.shown_series().next();
            let name = first
                .and_then(|c| chart.table.column(c))
                .map_or("the first series", |c| c.name.as_str());
            format!("By {name}, the first series shown")
        } else {
            "By each stack's total".to_string()
        };
        ui::selection_note(ui, &by);
    }

    /// *Slice order*, drawn, and *Group small slices* with its threshold.
    pub(super) fn chart_slice_own_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        ui::labelled(ui, "Slice order", |ui| {
            let w = ui.available_width();
            self.chart_drawn_of(
                ui,
                id,
                chart,
                w,
                "Slice order",
                ORDERS,
                chart.options.slices.order,
                |_| None,
                |c, v| c.options.slices.order = v,
            );
        });
        let group = chart.options.slices.group_below.is_some();
        self.chart_switch(ui, id, chart, "Group small slices", group, |c, on| {
            c.options.slices.group_below = on.then_some(3.0);
        });
        if group {
            self.chart_number(
                ui,
                id,
                chart,
                ui.available_width(),
                "Below",
                "Group small slices",
                Scrub::fine(0.1, 1).range(0.0..=100.0),
                1,
                |c| c.options.slices.group_below.unwrap_or(3.0),
                |c, v| c.options.slices.group_below = Some(v),
            );
        }
    }

    /// *Flat* or *Fade*, drawn, `width` wide: areas and bars from their colour at
    /// the value end to a share of it at the baseline. A bound series draws
    /// flat, said on the card's left-out line.
    pub(super) fn chart_fade_choice(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        width: f32,
    ) {
        self.chart_drawn_of(
            ui,
            id,
            chart,
            width,
            "Fade",
            &[(false, Glyph::Flat, "Flat"), (true, Glyph::Fade, "Fade")],
            chart.options.fade.on,
            |_| None,
            |c, v| c.options.fade.on = v,
        );
    }

    /// *Fade to*, while the marks fade.
    pub(super) fn chart_fade_to(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        if chart.options.fade.on {
            let w = ui.available_width();
            self.chart_number(
                ui,
                id,
                chart,
                w,
                "Fade to",
                "Fade to",
                Scrub::whole(0.5).range(0.0..=100.0),
                0,
                |c| c.options.fade.to,
                |c, v| c.options.fade.to = v.clamp(0.0, 100.0),
            );
        }
    }

    /// A lollipop chart's Bars group: the stem and head sizes, the head's shape
    /// and fill, *Connect series* for a dumbbell, and the stems' colour.
    pub(super) fn chart_lollipop_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        self.chart_pair(ui, |app, ui, w| {
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Stem",
                "Stem width",
                Scrub::fine(0.1, 1).range(0.0..=40.0),
                1,
                |c| c.options.bars.stem,
                |c, v| c.options.bars.stem = v.max(0.0),
            );
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Head",
                "Head size",
                Scrub::whole(0.25).range(0.0..=100.0),
                0,
                |c| c.options.bars.head,
                |c, v| c.options.bars.head = v.max(0.0),
            );
        });
        // The head's shape and fill share a line, the shape the wider.
        let room = ui.available_width() - ui::CARD_COL_GAP;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            self.chart_drawn_of(
                ui,
                id,
                chart,
                room * 0.63,
                "Head shape",
                POINT_SHAPES,
                chart.options.bars.head_shape,
                |_| None,
                |c, v| c.options.bars.head_shape = v,
            );
            self.chart_drawn_of(
                ui,
                id,
                chart,
                room * 0.37,
                "Head fill",
                &[
                    (chart::PointStyle::Filled, Glyph::HeadFilled, "Filled"),
                    (chart::PointStyle::Hollow, Glyph::HeadHollow, "Hollow"),
                ],
                chart.options.bars.head_style,
                |_| None,
                |c, v| c.options.bars.head_style = v,
            );
        });
        let many = chart.shown_series().count() > 1;
        let on = chart.options.bars.connect;
        self.chart_switch_if(
            ui,
            if many {
                Ok(())
            } else {
                Err("Connecting needs two series")
            },
            id,
            chart,
            "Connect series",
            on,
            |c, on| c.options.bars.connect = on,
        );
        let swatch = colour_of(&self.session.doc, id, chart, ChartColour::Stem)
            .map_or(ui::Swatch::Mixed, |c| {
                ui::Swatch::Solid(ui::color_to_egui(c))
            });
        let set = chart.options.bars.stem_colour.is_some();
        let chip = (!set).then_some(("Series", "Each series' own colour; pick a colour to set it"));
        let reset = self.chart_restorable_row(
            ui,
            id,
            ChartColour::Stem,
            swatch,
            "Stem colour",
            chip,
            set,
            (
                "Reset to each series' colour",
                "Already each series' colour",
            ),
        );
        if reset {
            self.chart_each(id, chart, "Stem colour", |c| {
                c.options.bars.stem_colour = None
            });
        }
    }

    /// A waterfall's Steps: the three step colours, the totals picked by
    /// category, the final total's name and the connectors.
    pub(super) fn chart_step_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        for (slot, name) in [
            (ChartColour::Step(chart::Step::Increase), "Increase"),
            (ChartColour::Step(chart::Step::Decrease), "Decrease"),
            (ChartColour::Step(chart::Step::Total), "Total"),
        ] {
            self.chart_slot_row(ui, id, chart, slot, name);
        }
        let w = &chart.options.waterfall;
        let cats = totals_listed(chart);
        let shown = match w.totals.len() {
            0 => "None".to_string(),
            1 | 2 => w.totals.join(", "),
            n => format!("{n} totals"),
        };
        let mut pick: Option<String> = None;
        ui::labelled(ui, "Totals at", |ui| {
            ui::combo_height(ui);
            egui::ComboBox::from_id_salt(("chart-waterfall-totals", id))
                .icon(ui::combo_chevron)
                .width(ui.available_width())
                .selected_text(ui::combo_text(&shown))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    for c in &cats {
                        if ui::menu_check(ui, c, w.totals.contains(c), ui::MENU_ROW_H) {
                            pick = Some(c.clone());
                        }
                    }
                });
        });
        if let Some(name) = pick {
            self.chart_each(id, chart, "Waterfall totals", |c| {
                let t = &mut c.options.waterfall.totals;
                match t.iter().position(|n| *n == name) {
                    Some(i) => {
                        t.remove(i);
                    }
                    None => t.push(name.clone()),
                }
            });
        }
        let on = w.final_total.is_some();
        self.chart_switch(ui, id, chart, "Final total", on, |c, on| {
            c.options.waterfall.final_total = on.then(|| "Total".to_string());
        });
        if on {
            let width = ui.available_width();
            self.chart_text(
                ui,
                id,
                chart,
                "chart-final-total",
                width,
                "Name",
                "The final total's name",
                "Final total",
                |c| {
                    Some(
                        c.options
                            .waterfall
                            .final_total
                            .get_or_insert_with(|| "Total".into()),
                    )
                },
            );
        }
        let conn = w.connectors;
        self.chart_switch(ui, id, chart, "Connectors", conn, |c, on| {
            c.options.waterfall.connectors = on;
        });
        if conn {
            let dashed = w.dashed;
            self.chart_switch(ui, id, chart, "Dashed connectors", dashed, |c, on| {
                c.options.waterfall.dashed = on;
            });
        }
    }

    /// A series row's style button: a menu of its line's dash (a line or area)
    /// and its points' shape, each pick one step.
    pub(super) fn chart_series_style(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        col: chart::ColumnId,
    ) {
        let style = chart.series.iter().find(|s| s.column == col);
        let dash = style.map_or(chart::Dash::Solid, |s| s.dash);
        let point = style.and_then(|s| s.point);
        let lined = chart.kind != ChartKind::Scatter;
        let tip = if lined {
            "Line and point style"
        } else {
            "Point shape"
        };
        let button = ui::field_button(ui, icon::DOTS_THREE, ui::CONTROL_H, ui::FieldButton::Off)
            .on_hover_text(tip);
        // The dash, or the point shape (`Err`) picked.
        let mut pick: Option<Result<chart::Dash, Option<PointShape>>> = None;
        egui::Popup::menu(&button)
            .align(egui::RectAlign::BOTTOM_END)
            .gap(ui::MENU_GAP)
            .show(|ui| {
                ui::popup_rows(ui);
                ui.set_min_width(SERIES_MENU_W);
                if lined {
                    ui::menu_eyebrow(ui, "Line");
                    for (d, name) in [
                        (chart::Dash::Solid, "Solid"),
                        (chart::Dash::Dashed, "Dashed"),
                        (chart::Dash::Dotted, "Dotted"),
                    ] {
                        if ui.selectable_label(d == dash, name).clicked() && d != dash {
                            pick = Some(Ok(d));
                        }
                    }
                    ui::menu_sep(ui);
                    ui::menu_eyebrow(ui, "Points");
                }
                // A line's unshaped points are circles, so it lists Circle once;
                // a scatter's take the chart's shape.
                let shapes: &[(Option<PointShape>, &str)] = if lined {
                    &[
                        (None, "Circle"),
                        (Some(PointShape::Square), "Square"),
                        (Some(PointShape::Diamond), "Diamond"),
                        (Some(PointShape::Triangle), "Triangle"),
                    ]
                } else {
                    &[
                        (None, "Chart's shape"),
                        (Some(PointShape::Circle), "Circle"),
                        (Some(PointShape::Square), "Square"),
                        (Some(PointShape::Diamond), "Diamond"),
                        (Some(PointShape::Triangle), "Triangle"),
                    ]
                };
                let point = match point {
                    Some(PointShape::Circle) if lined => None,
                    p => p,
                };
                for (p, name) in shapes {
                    let on = *p == point;
                    if ui.selectable_label(on, *name).clicked() && !on {
                        pick = Some(Err(*p));
                    }
                }
            });
        if let Some(pick) = pick {
            let mut next = chart.clone();
            if !next.series.iter().any(|s| s.column == col) {
                next = chart::with_series_fill(&next, col, None);
            }
            let s = next.series.iter_mut().find(|s| s.column == col);
            let label = match (pick, s) {
                (Ok(d), Some(s)) => {
                    s.dash = d;
                    "Series dash"
                }
                (Err(p), Some(s)) => {
                    s.point = p;
                    "Series point shape"
                }
                (_, None) => return,
            };
            self.chart_commit(id, label, next);
        }
    }

    /// Marks' rows for the kind, then *Colour below zero* and the stroke;
    /// `own` keeps the bar shape and order and a pie's slice order and grouping,
    /// which a chart style never holds.
    pub(super) fn chart_mark_rows(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        own: bool,
    ) {
        match chart.kind {
            ChartKind::Radar => {
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Radar grid",
                    &[
                        (chart::RadarGrid::Polygon, "Polygon"),
                        (chart::RadarGrid::Circle, "Circle"),
                    ],
                    chart.options.radar.grid,
                    |c, v| c.options.radar.grid = v,
                );
                let spokes = chart.options.radar.spokes;
                self.chart_switch(ui, id, chart, "Spokes", spokes, |c, on| {
                    c.options.radar.spokes = on;
                });
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Start",
                        "Radar start angle",
                        Scrub::whole(1.0).range(-360.0..=360.0),
                        0,
                        |c| c.options.radar.start_angle,
                        |c, v| c.options.radar.start_angle = v.clamp(-360.0, 360.0),
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Width",
                        "Line width",
                        Scrub::fine(0.1, 1).range(0.0..=40.0),
                        1,
                        |c| c.options.lines.width,
                        |c, v| c.options.lines.width = v.max(0.0),
                    );
                });
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Points",
                    POINT_STYLES,
                    chart.options.lines.points,
                    |_| None,
                    |c, v| c.options.lines.points = v,
                );
                let filled = chart.options.radar.filled;
                self.chart_number_if(
                    ui,
                    if filled {
                        Ok(())
                    } else {
                        Err("Only a filled radar paints its area")
                    },
                    id,
                    chart,
                    ui.available_width(),
                    "Area",
                    "Area opacity",
                    Scrub::whole(0.5).range(0.0..=100.0),
                    0,
                    |c| c.options.lines.area_opacity * 100.0,
                    |c, v| c.options.lines.area_opacity = (v / 100.0).clamp(0.0, 1.0),
                );
            }
            ChartKind::Column | ChartKind::Bar | ChartKind::Waterfall => {
                let b = &chart.options.bars;
                let waterfall = chart.kind == ChartKind::Waterfall;
                let lollipops = !waterfall && b.shape == chart::BarShape::Lollipops;
                // The shape and the fade share a line; a lollipop has no fade.
                let shape = !waterfall && own;
                let full = ui.available_width();
                let half = (full - ui::CARD_COL_GAP) / 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    let w = if shape && !lollipops { half } else { full };
                    if shape {
                        self.chart_bar_shape_row(ui, id, chart, w);
                    }
                    if !lollipops {
                        self.chart_fade_choice(ui, id, chart, w);
                    }
                });
                // The slots a bar or a lollipop takes, either way.
                let bar_gap = if waterfall {
                    Err("A waterfall draws one bar a step")
                } else if lollipops && b.connect {
                    Err("Connected heads share one place")
                } else {
                    Ok(())
                };
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Group gap",
                        "Group gap",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.bars.group_gap,
                        |c, v| c.options.bars.group_gap = v,
                    );
                    app.chart_number_if(
                        ui,
                        bar_gap,
                        id,
                        chart,
                        w,
                        "Bar gap",
                        "Bar gap",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.bars.bar_gap,
                        |c, v| c.options.bars.bar_gap = v,
                    );
                });
                if lollipops {
                    self.chart_lollipop_rows(ui, id, chart);
                } else {
                    // *Round every corner* is a drawn toggle beside the radius; a
                    // floating step rounds every corner already.
                    let toggle = !waterfall;
                    let field = match toggle {
                        true => full - ui::CONTROL_H - ui::CARD_COL_GAP,
                        false => full,
                    };
                    let mut flip = false;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        self.chart_number(
                            ui,
                            id,
                            chart,
                            field,
                            "Radius",
                            "Bar radius",
                            Scrub::whole(0.25).range(0.0..=100.0),
                            0,
                            |c| c.options.bars.radius,
                            |c, v| c.options.bars.radius = v,
                        );
                        if toggle {
                            let all = chart.options.bars.radius_all;
                            let glyph = if all {
                                Glyph::RoundAll
                            } else {
                                Glyph::RoundTop
                            };
                            let (resp, _) = ui::field_button_drawn(
                                ui,
                                egui::Vec2::splat(ui::CONTROL_H),
                                ui::FieldButton::on_if(all),
                                None,
                                |p, r, ink| chart_glyph::paint(p, r, glyph, ink),
                            );
                            flip = resp.on_hover_text("Round every corner").clicked();
                        }
                    });
                    if flip {
                        let all = chart.options.bars.radius_all;
                        self.chart_each(id, chart, "Round every corner", |c| {
                            c.options.bars.radius_all = !all;
                        });
                    }
                    self.chart_fade_to(ui, id, chart);
                }
                // A waterfall runs in table order: its walk is the order.
                if !waterfall && own {
                    self.chart_bar_order_rows(ui, id, chart);
                }
            }
            ChartKind::Line | ChartKind::Area => {
                // A line picks its curve as its Type variant; an area here, every
                // curve the generator draws for it, beside its fade.
                if chart.kind == ChartKind::Area {
                    let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        self.chart_drawn_of(
                            ui,
                            id,
                            chart,
                            half,
                            "Curve",
                            &[
                                (Curve::Straight, Glyph::Straight, "Straight"),
                                (Curve::Smooth, Glyph::Smooth, "Smooth"),
                                (Curve::Step, Glyph::Step, "Step"),
                            ],
                            chart.options.lines.curve,
                            |_| None,
                            |c, v| c.options.lines.curve = v,
                        );
                        self.chart_fade_choice(ui, id, chart, half);
                    });
                    self.chart_fade_to(ui, id, chart);
                }
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Width",
                        "Line width",
                        Scrub::fine(0.1, 1).range(0.0..=40.0),
                        1,
                        |c| c.options.lines.width,
                        |c, v| c.options.lines.width = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Points",
                        "Point size",
                        Scrub::whole(0.25).range(0.0..=100.0),
                        0,
                        |c| c.options.lines.point_size,
                        |c, v| c.options.lines.point_size = v,
                    );
                });
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Points",
                    POINT_STYLES,
                    chart.options.lines.points,
                    |_| None,
                    |c, v| c.options.lines.points = v,
                );
                if chart.kind == ChartKind::Area {
                    self.chart_number(
                        ui,
                        id,
                        chart,
                        ui.available_width(),
                        "Opacity",
                        "Area opacity",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.lines.area_opacity * 100.0,
                        |c, v| c.options.lines.area_opacity = v / 100.0,
                    );
                }
                let gaps = chart.options.lines.connect_gaps;
                self.chart_switch(ui, id, chart, "Connect gaps", gaps, |c, on| {
                    c.options.lines.connect_gaps = on;
                });
            }
            ChartKind::Pie => {
                let donut = match chart.options.slices.donut {
                    true => Ok(()),
                    false => Err("Only a donut has a hole"),
                };
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number_if(
                        ui,
                        donut,
                        id,
                        chart,
                        w,
                        "Hole",
                        "Donut hole",
                        Scrub::whole(0.5).range(0.0..=95.0),
                        0,
                        |c| c.options.slices.hole,
                        |c, v| c.options.slices.hole = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Pad",
                        "Slice gap",
                        Scrub::fine(0.1, 1).range(0.0..=45.0),
                        1,
                        |c| c.options.slices.pad_angle,
                        |c, v| c.options.slices.pad_angle = v,
                    );
                });
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Radius",
                        "Slice radius",
                        Scrub::whole(0.25).range(0.0..=100.0),
                        0,
                        |c| c.options.slices.radius,
                        |c, v| c.options.slices.radius = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Start",
                        "Start angle",
                        Scrub::whole(1.0).range(-360.0..=360.0),
                        0,
                        |c| c.options.slices.start_angle,
                        |c, v| c.options.slices.start_angle = v,
                    );
                });
                if own {
                    self.chart_slice_own_rows(ui, id, chart);
                }
                if self
                    .chart_card
                    .as_ref()
                    .is_some_and(|c| c.id == id && c.track)
                {
                    self.chart_slot_row(ui, id, chart, ChartColour::Track, "Track colour");
                }
            }
            ChartKind::Scatter => {
                let bubbles = match chart.mapping.size {
                    Some(_) => Ok(()),
                    None => Err("Only bubbles use it: their points take a size column"),
                };
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Size",
                        "Point size",
                        Scrub::whole(0.25).range(0.0..=200.0),
                        0,
                        |c| c.options.points.size,
                        |c, v| c.options.points.size = v,
                    );
                    app.chart_number_if(
                        ui,
                        bubbles,
                        id,
                        chart,
                        w,
                        "Largest",
                        "Largest bubble",
                        Scrub::whole(0.5).range(0.0..=400.0),
                        0,
                        |c| c.options.points.max_size,
                        |c, v| c.options.points.max_size = v,
                    );
                });
                self.chart_number(
                    ui,
                    id,
                    chart,
                    ui.available_width(),
                    "Opacity",
                    "Point opacity",
                    Scrub::whole(0.5).range(0.0..=100.0),
                    0,
                    |c| c.options.points.opacity * 100.0,
                    |c, v| c.options.points.opacity = v / 100.0,
                );
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Point shape",
                    POINT_SHAPES,
                    chart.options.points.shape,
                    |_| None,
                    |c, v| c.options.points.shape = v,
                );
            }
            ChartKind::Sankey => {
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Width",
                        "Node width",
                        Scrub::whole(0.25).range(1.0..=200.0),
                        0,
                        |c| c.options.flows.node_width,
                        |c, v| c.options.flows.node_width = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Gap",
                        "Node gap",
                        Scrub::whole(0.25).range(0.0..=200.0),
                        0,
                        |c| c.options.flows.node_gap,
                        |c, v| c.options.flows.node_gap = v,
                    );
                });
                self.chart_pair(ui, |app, ui, w| {
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Radius",
                        "Node radius",
                        Scrub::whole(0.25).range(0.0..=100.0),
                        0,
                        |c| c.options.flows.node_radius,
                        |c, v| c.options.flows.node_radius = v,
                    );
                    app.chart_number(
                        ui,
                        id,
                        chart,
                        w,
                        "Opacity",
                        "Flow opacity",
                        Scrub::whole(0.5).range(0.0..=100.0),
                        0,
                        |c| c.options.flows.opacity * 100.0,
                        |c, v| c.options.flows.opacity = v / 100.0,
                    );
                });
                self.chart_menu_of(
                    ui,
                    id,
                    chart,
                    "chart-flow-align",
                    "Alignment",
                    &[
                        (FlowAlign::Justify, "Justify"),
                        (FlowAlign::Left, "Left"),
                        (FlowAlign::Right, "Right"),
                        (FlowAlign::Centre, "Centre"),
                    ],
                    chart.options.flows.align,
                    |c, v| c.options.flows.align = v,
                );
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Node order",
                    &[(true, "Automatic"), (false, "Table order")],
                    chart.options.flows.relax,
                    |c, v| c.options.flows.relax = v,
                );
                self.chart_menu_of(
                    ui,
                    id,
                    chart,
                    "chart-flow-colour",
                    "Flow colour",
                    &[
                        (FlowColour::Source, "Source"),
                        (FlowColour::Target, "Target"),
                        (FlowColour::Gradient, "Gradient"),
                        (FlowColour::Neutral, "Neutral"),
                    ],
                    chart.options.flows.colour,
                    |c, v| c.options.flows.colour = v,
                );
                if chart.options.flows.colour == FlowColour::Neutral {
                    self.chart_slot_row(ui, id, chart, ChartColour::Neutral, "Neutral colour");
                }
            }
        }
        // One colour for values under the baseline; a 100% chart's are shares.
        if matches!(
            chart.kind,
            ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area
        ) {
            let percent = match chart.kind {
                ChartKind::Area => chart.options.lines.area_stacking == chart::Stacking::Percent,
                ChartKind::Line => false,
                _ => chart.options.bars.stacking == chart::Stacking::Percent,
            };
            let live = if percent {
                Err("A 100% chart draws shares, none below zero")
            } else {
                Ok(())
            };
            let on = chart.options.below_zero.is_some();
            self.chart_switch_if(ui, live, id, chart, "Colour below zero", on, |c, on| {
                c.options.below_zero = on.then(|| Brush::Solid(chart::ALERT_RED).into());
            });
            // Its own colour only: unset is the switch off, so no reset.
            if on && live.is_ok() {
                let swatch = colour_of(&self.session.doc, id, chart, ChartColour::BelowZero)
                    .map_or(ui::Swatch::Mixed, |c| {
                        ui::Swatch::Solid(ui::color_to_egui(c))
                    });
                let w = ui.available_width();
                self.chart_colour_row(
                    ui,
                    id,
                    ChartColour::BelowZero,
                    w,
                    swatch,
                    "Below zero",
                    true,
                    None,
                );
            }
        }
        // The marks' stroke: on a solid mark (a separator, in the background
        // unless set) or over a tint of it (an outline, in the mark's colour).
        let stroke = &chart.options.stroke;
        ui::labelled(ui, "Stroke", |ui| {
            let full = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    full - CHART_SIDE_FIELD_W - ui::CARD_COL_GAP,
                    "Mark stroke",
                    &[
                        (chart::StrokeStyle::Solid, Glyph::StrokeSolid, "Solid"),
                        (chart::StrokeStyle::Outline, Glyph::StrokeOutline, "Outline"),
                    ],
                    stroke.style,
                    |_| None,
                    |c, v| c.options.stroke.style = v,
                );
                self.chart_number(
                    ui,
                    id,
                    chart,
                    CHART_SIDE_FIELD_W,
                    "Width",
                    "Mark stroke width",
                    Scrub::fine(0.1, 1).range(0.0..=20.0),
                    1,
                    |c| c.options.stroke.width,
                    |c, v| c.options.stroke.width = v.max(0.0),
                );
            });
            let swatch = colour_of(&self.session.doc, id, chart, ChartColour::Stroke)
                .map_or(ui::Swatch::Mixed, |c| {
                    ui::Swatch::Solid(ui::color_to_egui(c))
                });
            // Unset, the stroke is the background's or each mark's own.
            let set = stroke.colour.is_some();
            let chip = match (set, stroke.style) {
                (true, _) => None,
                (false, chart::StrokeStyle::Solid) => Some((
                    "Background",
                    "The background's colour; pick a colour to set it",
                )),
                (false, chart::StrokeStyle::Outline) => {
                    Some(("Series", "Each mark's own colour; pick a colour to set it"))
                }
            };
            let reset = self.chart_restorable_row(
                ui,
                id,
                ChartColour::Stroke,
                swatch,
                "Colour",
                chip,
                set,
                (
                    "Reset to the default stroke colour",
                    "Already the default stroke colour",
                ),
            );
            if reset {
                self.chart_each(id, chart, "Mark stroke colour", |c| {
                    c.options.stroke.colour = None;
                });
            }
        });
    }
}
