//! The Chart card's References tab: lines and bands on an axis, each row and
//! its popover, and where a reference may stand.

use super::*;

/// Where a reference stands, in a row's words.
pub(super) fn at_words(a: &chart::At) -> String {
    use chart::{At, Stat};
    match a {
        At::Value(v) => chart::scale::format(
            *v,
            &chart::NumberFormat::default(),
            chart::scale::decimals_of(*v).min(3),
        ),
        At::Category(c) => c.clone(),
        At::Stat { stat, .. } => match stat {
            Stat::Average => "Average",
            Stat::Median => "Median",
            Stat::Min => "Minimum",
            Stat::Max => "Maximum",
        }
        .to_string(),
        At::AxisStart => "Start".into(),
        At::AxisEnd => "End".into(),
    }
}

/// Whether reference `r` can stand at a typed number on `chart`: on the value
/// axis, or on a scatter's X.
pub(super) fn reference_takes_a_value(chart: &Chart, r: &chart::Reference) -> bool {
    r.axis == chart::RefAxis::Value || chart.kind == ChartKind::Scatter
}

/// The places reference `r`'s *At* (or *To*) dropdown offers, with the one
/// `now` names lit: a typed value where [`reference_takes_a_value`], the
/// statistics on the value axis, the categories on a category axis off a
/// scatter, and a band's axis ends. A place the chart no longer offers (after
/// a kind switch, or a category the data lost) is listed last, lit, so the face
/// says where the reference is.
pub(super) fn reference_places(
    chart: &Chart,
    r: &chart::Reference,
    now: &chart::At,
) -> (Vec<(chart::At, String)>, usize) {
    use chart::{At, Stat};
    let mut options: Vec<(At, String)> = vec![];
    let value_axis = r.axis == chart::RefAxis::Value;
    if reference_takes_a_value(chart, r) {
        let v = match now {
            At::Value(v) => *v,
            _ => 0.0,
        };
        options.push((At::Value(v), "Value".into()));
    }
    if value_axis {
        for (s, n) in [
            (Stat::Average, "Average"),
            (Stat::Median, "Median"),
            (Stat::Min, "Minimum"),
            (Stat::Max, "Maximum"),
        ] {
            let of = match now {
                At::Stat { of, .. } => *of,
                _ => None,
            };
            options.push((At::Stat { stat: s, of }, n.into()));
        }
    } else if chart.kind != ChartKind::Scatter {
        let t = &chart.table;
        if let Some(c) = chart.mapping.category.and_then(|c| t.index_of(c)) {
            for row in &t.rows {
                let n = row[c].trim();
                if !n.is_empty() && !options.iter().any(|(_, o)| o == n) {
                    options.push((At::Category(n.into()), n.into()));
                }
            }
        }
    }
    if r.kind == chart::RefKind::Band {
        options.push((At::AxisStart, "Start".into()));
        options.push((At::AxisEnd, "End".into()));
    }
    let found = options.iter().position(|(a, _)| match (a, now) {
        (At::Value(_), At::Value(_)) => true,
        (At::Stat { stat: x, .. }, At::Stat { stat: y, .. }) => x == y,
        (a, b) => a == b,
    });
    let lit = found.unwrap_or_else(|| {
        options.push((now.clone(), format!("{} (not drawn)", at_words(now))));
        options.len() - 1
    });
    (options, lit)
}

/// The series a statistic's *Of* dropdown offers, every series shown first,
/// with `of` lit: a series the chart does not draw (hidden, or no longer mapped)
/// is listed last, as [`reference_places`] lists a place, so the face says
/// what the reference reads.
pub(super) fn stat_of_options(
    chart: &Chart,
    of: Option<chart::ColumnId>,
) -> (Vec<(Option<chart::ColumnId>, String)>, usize) {
    let mut series: Vec<(Option<chart::ColumnId>, String)> =
        vec![(None, "Every series shown".into())];
    for c in chart.shown_series() {
        if let Some(col) = chart.table.column(c) {
            series.push((Some(c), col.name.clone()));
        }
    }
    let lit = series
        .iter()
        .position(|(c, _)| *c == of)
        .unwrap_or_else(|| {
            let name = of
                .and_then(|c| chart.table.column(c))
                .map_or("A series", |c| c.name.as_str());
            series.push((of, format!("{name} (not drawn)")));
            series.len() - 1
        });
    (series, lit)
}

/// A line `r` left at an axis end, moved where it can be typed: `mids`' value
/// axis middle, or its first category (a scatter's X middle). A band keeps its
/// ends.
fn line_placed(r: &mut chart::Reference, mids: &(chart::At, chart::At)) {
    if r.kind == chart::RefKind::Line && matches!(r.at, chart::At::AxisStart | chart::At::AxisEnd) {
        r.at = match r.axis {
            chart::RefAxis::Value => mids.0.clone(),
            chart::RefAxis::Category => mids.1.clone(),
        };
    }
}

/// The popover's *Kind* pick: `r` made a `kind`, a line placed by
/// [`line_placed`].
pub(super) fn with_kind(
    r: &mut chart::Reference,
    kind: chart::RefKind,
    mids: &(chart::At, chart::At),
) {
    r.kind = kind;
    line_placed(r, mids);
}

/// The popover's *Axis* pick: `r` moved to `axis`, its ends reset to the
/// axis's, a line then placed by [`line_placed`]. The axis it is on is no change.
pub(super) fn with_axis(
    r: &mut chart::Reference,
    axis: chart::RefAxis,
    mids: &(chart::At, chart::At),
) {
    if r.axis != axis {
        r.axis = axis;
        r.at = chart::At::AxisStart;
        r.to = chart::At::AxisEnd;
        line_placed(r, mids);
    }
}

/// The smallest reference id from 1 that `chart` holds none under: ids come
/// from a file or the MCP as any `u32`, so one past the greatest can overflow.
pub(super) fn fresh_reference_id(chart: &Chart) -> u32 {
    (1..=u32::MAX)
        .find(|i| !chart.references.iter().any(|r| r.id == *i))
        .unwrap_or(0)
}

/// The middle of an axis drawn from `lo` to `hi`, where a new line lands:
/// rounded to a hundredth of the span, at most the Value field's two places,
/// so a 0–1 axis puts it at 0.5 and not on an end.
pub(super) fn reference_middle(lo: f64, hi: f64) -> chart::At {
    let places = chart::scale::decimals_of((hi - lo).abs() / 100.0).min(2);
    let k = 10f64.powi(i32::from(places));
    chart::At::Value(((lo + hi) / 2.0 * k).round() / k)
}

impl MastikApp {
    /// *References*: lines and bands on an axis, each row opening its popover,
    /// then *Add reference*, which adds a line at the value axis's middle.
    pub(super) fn chart_references_tab(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        several: bool,
    ) {
        let add = if chart.kind == ChartKind::Radar {
            Err("A radar takes no references")
        } else if !chart.kind.has_axes() {
            Err("Only a chart with axes takes references")
        } else if several {
            Err("Edit references one chart at a time")
        } else if chart.references.len() >= chart::MAX_REFERENCES {
            const _: () = assert!(chart::MAX_REFERENCES == 16, "the reason names the limit");
            Err("At most 16 references")
        } else {
            Ok(())
        };
        // A popover whose row is not drawn this frame goes with it.
        let shown = chart.kind.rect_plot() && !several;
        if self
            .popovers
            .reference
            .is_some_and(|(n, r)| !shown || n != id || !chart.references.iter().any(|x| x.id == r))
        {
            self.popovers.reference = None;
        }
        match add {
            Err(why) if !shown => {
                ui::selection_note(ui, why);
                return;
            }
            _ => {}
        }
        // The eyebrow counts the references held, and waits for the first.
        if !chart.references.is_empty() {
            let head = format!("Lines and bands · {}", chart.references.len());
            ui.label(ui::eyebrow(&head));
        }
        for r in chart.references.clone() {
            self.chart_reference_row(ui, id, chart, &r);
        }
        // One card column wide, after the rows, as the List card's *Add test*.
        let size = egui::vec2(
            (ui.available_width() - ui::CARD_COL_GAP) / 2.0,
            ui::CONTROL_H,
        );
        let state = match add {
            Ok(()) => ui::FieldButton::Off,
            Err(_) => ui::FieldButton::Disabled,
        };
        let button = ui::action_button(ui, icon::PLUS, "Add reference", state, size);
        let added = match add {
            Ok(()) => button
                .on_hover_text("Add a reference line at the middle of the values")
                .clicked(),
            Err(why) => {
                button.on_hover_text(why);
                false
            }
        };
        if added {
            let next_id = fresh_reference_id(chart);
            let (lo, hi) = self.drawn_extent(id, chart, true);
            let mut next = chart.clone();
            next.references.push(chart::Reference {
                id: next_id,
                at: reference_middle(lo, hi),
                ..chart::Reference::default()
            });
            self.chart_commit(id, "Add reference", next);
        }
    }

    /// One reference's row: its swatch, label and where it stands, its eye and
    /// its ×; the row opens its popover.
    pub(super) fn chart_reference_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        r: &chart::Reference,
    ) {
        let swatch = colour_of(&self.session.doc, id, chart, ChartColour::Reference(r.id))
            .map_or(ui::Swatch::Mixed, |c| {
                ui::Swatch::Solid(ui::color_to_egui(c))
            });
        let at = at_words(&r.at);
        let at = match r.kind {
            chart::RefKind::Line => at,
            chart::RefKind::Band => format!("{at}–{}", at_words(&r.to)),
        };
        let name = if r.label.trim().is_empty() {
            "Reference".to_string()
        } else {
            r.label.replace("{value}", "").trim().to_string()
        };
        let buttons = 2.0 * (ui::CONTROL_H + ui::CARD_COL_GAP);
        let w = ui.available_width() - buttons;
        let rid = r.id;
        let (mut delete, mut eye) = (false, false);
        let row = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let (_, resp) = ui::field_row_pressable(
                    ui,
                    egui::vec2(w, ui::CONTROL_H),
                    false,
                    r.visible,
                    |ui, ground| {
                        colour_row_face(ui, ground, swatch, &name, color::text(), |ui| {
                            detail_text(ui, &at);
                        });
                    },
                );
                let glyph = if r.visible {
                    icon::EYE
                } else {
                    icon::EYE_SLASH
                };
                eye = ui::field_button(ui, glyph, ui::CONTROL_H, ui::FieldButton::Off)
                    .on_hover_text(if r.visible {
                        "Hide this reference"
                    } else {
                        "Show this reference"
                    })
                    .clicked();
                delete = ui::field_button(ui, icon::X, ui::CONTROL_H, ui::FieldButton::Off)
                    .on_hover_text("Remove this reference")
                    .clicked();
                resp
            })
            .inner;
        if row.clicked() {
            let open = self.popovers.reference == Some((id, rid));
            if !open {
                // One popover in the lane at a time.
                self.close_inspector_popovers();
            }
            self.popovers.reference = (!open).then_some((id, rid));
        }
        if self.popovers.reference == Some((id, rid)) {
            self.chart_reference_card(ui, &row, id, chart, rid);
        }
        if eye {
            let step = if r.visible {
                "Hide reference"
            } else {
                "Show reference"
            };
            self.chart_each(id, chart, step, |c| {
                if let Some(r) = c.references.iter_mut().find(|r| r.id == rid) {
                    r.visible = !r.visible;
                }
            });
        }
        if delete {
            self.chart_each(id, chart, "Remove reference", |c| {
                c.references.retain(|r| r.id != rid);
            });
        }
    }

    /// Reference `rid`'s popover, in the inspector's popover lane level with
    /// its `row`, as the effect popover sits; a colour it opens takes the lane
    /// left of it. Its ×, a click away or Escape closes it.
    pub(super) fn chart_reference_card(
        &mut self,
        ui: &egui::Ui,
        row: &egui::Response,
        id: NodeId,
        chart: &Chart,
        rid: u32,
    ) {
        const MENU_W: f32 = crate::app::POPOVER_W;
        let ctx = ui.ctx().clone();
        // A dropdown's list is its own `Area` above this one, so a pick there
        // misses `contains_pointer`; asked by layer order.
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let anchor = Self::popover_anchor(&ctx, row.rect, MENU_W);
        let menu = egui::Area::new(egui::Id::unique(("chart-reference", id, rid)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD)
                    .show(ui, |ui| {
                        ui.set_width(ui::menu_inner_w(MENU_W, ui::POPOVER_PAD));
                        ui.spacing_mut().item_spacing.y = ui::POPOVER_SECTION_GAP;
                        self.chart_reference_popover(ui, id, chart, rid)
                    })
                    .inner
            });
        let closed = menu.inner;
        let menu = menu.response;
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        let on_picker = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.id == super::picker::layer_id());
        // Recorded every frame, never from inside the short-circuiting `&&`.
        let press_away = super::press_began_away(&ctx, menu.layer_id.id, menu.rect, row.rect);
        // Not on its first frame: a canvas double-click opens it with a click
        // that began away from it.
        let pass = ctx.cumulative_pass_nr();
        let seen = menu.layer_id.id.with("drawn-at");
        let fresh = ctx.data(|d| d.get_temp::<u64>(seen)) != Some(pass.wrapping_sub(1));
        ctx.data_mut(|d| d.insert_temp(seen, pass));
        if closed
            || !fresh
                && super::dismissed_by_click(super::ClickAway {
                    clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
                    over_overlay,
                    on_menu: menu.contains_pointer(),
                    on_head: row.contains_pointer(),
                    on_picker,
                    in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
                    press_away,
                })
            || ui::popover_escaped(&ctx)
        {
            self.popovers.reference = None;
        } else {
            ui::keep_popover_escape(&ctx);
        }
    }

    /// A reference's popover: its kind, axis, where it stands (and a band's
    /// far end), its label, colour, width, dash, label place and *Take into
    /// the range*. Every field one step named for it. Answers whether its ×
    /// was pressed.
    pub(super) fn chart_reference_popover(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        rid: u32,
    ) -> bool {
        let Some(r) = chart.references.iter().find(|r| r.id == rid).cloned() else {
            return false;
        };
        let with = move |c: &mut Chart, f: &dyn Fn(&mut chart::Reference)| {
            if let Some(r) = c.references.iter_mut().find(|r| r.id == rid) {
                f(r);
            }
        };
        // Where a line lands on each axis: an axis end is a band's alone, and a
        // line left there would show no place to type.
        let value_mid = {
            let (lo, hi) = self.drawn_extent(id, chart, true);
            reference_middle(lo, hi)
        };
        let category_first = if chart.kind == ChartKind::Scatter {
            let (lo, hi) = self.drawn_extent(id, chart, false);
            reference_middle(lo, hi)
        } else {
            let t = &chart.table;
            chart
                .mapping
                .category
                .and_then(|c| t.index_of(c))
                .and_then(|c| {
                    t.rows
                        .iter()
                        .map(|row| row[c].trim())
                        .find(|n| !n.is_empty())
                })
                .map_or(chart::At::AxisStart, |n| chart::At::Category(n.into()))
        };
        let mids = (value_mid, category_first);
        let mids_kind = mids.clone();
        // The kind strip heads the popover, with the × beside it, as the colour
        // picker's tabs have.
        let mut closed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::TABS_CLOSE_GAP;
            let w = ui.available_width() - ui::CLOSE_BUTTON_W - ui::TABS_CLOSE_GAP;
            ui.allocate_ui(egui::vec2(w, ui::SEGMENT_CELL_H), |ui| {
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Reference kind",
                    &[
                        (chart::RefKind::Line, "Line"),
                        (chart::RefKind::Band, "Band"),
                    ],
                    r.kind,
                    move |c, v| with(c, &|r| with_kind(r, v, &mids_kind)),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                closed = ui::close_button(ui).clicked();
            });
        });
        let axes: &[(chart::RefAxis, &str)] = &[
            (chart::RefAxis::Value, "Value"),
            (chart::RefAxis::Category, "Category"),
        ];
        self.chart_segments_of(
            ui,
            id,
            chart,
            "Reference axis",
            axes,
            r.axis,
            move |c, v| with(c, &|r| with_axis(r, v, &mids)),
        );
        self.chart_reference_at(ui, id, chart, &r, false);
        // Only a band has a far end; the popover settles its height as the kind changes.
        if r.kind == chart::RefKind::Band {
            self.chart_reference_at(ui, id, chart, &r, true);
        }
        let w = ui.available_width();
        self.chart_text(
            ui,
            id,
            chart,
            ("chart-ref-label", rid),
            w,
            "Label",
            "Reference label: {value} writes where it stands",
            "Reference label",
            move |c| {
                c.references
                    .iter_mut()
                    .find(|r| r.id == rid)
                    .map(|r| &mut r.label)
            },
        );
        let swatch = colour_of(&self.session.doc, id, chart, ChartColour::Reference(rid))
            .map_or(ui::Swatch::Mixed, |c| {
                ui::Swatch::Solid(ui::color_to_egui(c))
            });
        let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            self.chart_colour_row(
                ui,
                id,
                ChartColour::Reference(rid),
                half,
                swatch,
                "Colour",
                true,
                None,
            );
            self.chart_number(
                ui,
                id,
                chart,
                half,
                "Width",
                "Reference width",
                Scrub::fine(0.05, 1).range(0.5..=16.0),
                1,
                move |c| {
                    c.references
                        .iter()
                        .find(|r| r.id == rid)
                        .map_or(1.5, |r| r.width)
                },
                move |c, v| with(c, &|r| r.width = v.clamp(0.5, 16.0)),
            );
        });
        self.chart_segments_of(
            ui,
            id,
            chart,
            "Reference dash",
            &[
                (chart::Dash::Solid, "Solid"),
                (chart::Dash::Dashed, "Dashed"),
                (chart::Dash::Dotted, "Dotted"),
            ],
            r.dash,
            move |c, v| with(c, &|r| r.dash = v),
        );
        self.chart_segments_of(
            ui,
            id,
            chart,
            "Reference label place",
            &[
                (chart::LabelAt::Start, "Start"),
                (chart::LabelAt::Middle, "Middle"),
                (chart::LabelAt::End, "End"),
            ],
            r.label_at,
            move |c, v| with(c, &|r| r.label_at = v),
        );
        let typed = r.typed_values().next().is_some();
        self.chart_switch_if(
            ui,
            if typed {
                Ok(())
            } else {
                Err("A computed or category reference is inside the data")
            },
            id,
            chart,
            "Take into the range",
            r.in_range,
            move |c, on| with(c, &|r| r.in_range = on),
        );
        closed
    }

    /// Where a reference stands (`to`: a band's far end): on the value axis a
    /// typed value or a statistic of every series shown or one; on the category
    /// axis a category, or a number on a scatter's X; either end of the axis.
    pub(super) fn chart_reference_at(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        r: &chart::Reference,
        to: bool,
    ) {
        use chart::At;
        let rid = r.id;
        let now = if to { r.to.clone() } else { r.at.clone() };
        let label: &'static str = if to {
            "To"
        } else if r.kind == chart::RefKind::Band {
            "From"
        } else {
            "At"
        };
        let value_offered = reference_takes_a_value(chart, r);
        let (options, lit) = reference_places(chart, r, &now);
        let names: Vec<&str> = options.iter().map(|(_, n)| n.as_str()).collect();
        let picks: Vec<At> = options.iter().map(|(a, _)| a.clone()).collect();
        let salt: &'static str = if to { "chart-ref-to" } else { "chart-ref-at" };
        self.chart_menu(ui, id, chart, salt, label, &names, lit, move |c, i| {
            if let Some(r) = c.references.iter_mut().find(|r| r.id == rid) {
                let a = picks[i].clone();
                if to {
                    r.to = a;
                } else {
                    r.at = a;
                }
            }
        });
        match now {
            At::Value(v) if value_offered => {
                let w = ui.available_width();
                self.chart_number(
                    ui,
                    id,
                    chart,
                    w,
                    "Value",
                    "Reference value",
                    Scrub::whole(0.25),
                    2,
                    move |_| v,
                    move |c, v| {
                        if let Some(r) = c.references.iter_mut().find(|r| r.id == rid) {
                            let a = At::Value(v);
                            if to {
                                r.to = a;
                            } else {
                                r.at = a;
                            }
                        }
                    },
                );
            }
            At::Stat { stat, of } if !to => {
                let (series, lit) = stat_of_options(chart, of);
                let names: Vec<&str> = series.iter().map(|(_, n)| n.as_str()).collect();
                let cols: Vec<Option<chart::ColumnId>> = series.iter().map(|(c, _)| *c).collect();
                self.chart_menu(
                    ui,
                    id,
                    chart,
                    "chart-ref-of",
                    "Of",
                    &names,
                    lit,
                    move |c, i| {
                        if let Some(r) = c.references.iter_mut().find(|r| r.id == rid) {
                            r.at = At::Stat { stat, of: cols[i] };
                        }
                    },
                );
            }
            // Every pick keeps one row under it, so the popover holds its size.
            ref other => {
                let why = match other {
                    At::Stat { .. } => "A far end's statistic is over every series shown",
                    At::Category(_) | At::Value(_) => "A category reference stands at its category",
                    _ => "It stands at the axis's end",
                };
                let w = ui.available_width();
                self.chart_number_if(
                    ui,
                    Err(why),
                    id,
                    chart,
                    w,
                    "Value",
                    "Reference value",
                    Scrub::whole(0.25),
                    2,
                    |_| 0.0,
                    |_, _| {},
                );
            }
        }
    }
}
