//! The Chart card's words: a typed text option, the number *Format*
//! dropdown, value labels, the legend, and the chart's type by role.

use super::*;

/// Whether `chart` draws its values as lollipops, whose labels sit past the
/// head wherever the position puts them.
fn lollipops(chart: &Chart) -> bool {
    matches!(chart.kind, ChartKind::Column | ChartKind::Bar)
        && chart.options.bars.shape == chart::BarShape::Lollipops
}

impl MastikApp {
    /// A text option typed into a field `width` wide, committed as `label` when
    /// the field lets go; `slot` finds the text in a description.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chart_text(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        salt: impl Hash + std::fmt::Debug,
        width: f32,
        hint: &str,
        tip: &str,
        label: &'static str,
        slot: impl Fn(&mut Chart) -> Option<&mut String>,
    ) {
        let mut probe = chart.clone();
        // A chart without the slot (a reference gone) has nothing to edit.
        let Some(stored) = slot(&mut probe).cloned() else {
            return;
        };
        let key = egui::Id::unique(("chart-text", id, salt));
        let mut text = ui
            .data(|d| d.get_temp::<String>(key))
            .unwrap_or_else(|| stored.clone());
        let resp = ui::text_field(ui, egui::vec2(width, ui::CONTROL_H), &mut text, hint)
            .on_hover_text(tip);
        if resp.has_focus() {
            ui.data_mut(|d| d.insert_temp(key, text.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(key));
        }
        if ui::defocus_commits(&resp) && text != stored {
            let text: String = text.chars().take(chart::MAX_TEXT_CHARS).collect();
            self.chart_each(id, chart, label, |c| {
                if let Some(s) = slot(c) {
                    *s = text.clone();
                }
            });
        }
    }

    /// The *Format* dropdown over one number format: closed, a sample written
    /// through it; open, its prefix and suffix, decimals, and the three
    /// switches, the same rows whatever is set so the popup keeps its size.
    pub(super) fn chart_format(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        salt: &'static str,
        slot: fn(&mut Chart) -> &mut chart::NumberFormat,
    ) {
        let mut probe = chart.clone();
        let f = slot(&mut probe).clone();
        let sample = chart::scale::format(FORMAT_SAMPLE, &f, 1);
        ui::labelled(ui, "Format", |ui| {
            ui::combo_height(ui);
            egui::ComboBox::from_id_salt((salt, id))
                .icon(ui::combo_chevron)
                .width(ui.available_width())
                // The popup holds text fields, so a click inside must not dismiss it.
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .selected_text(ui::combo_text(&sample))
                .show_ui(ui, |ui| {
                    // As wide as the dropdown, so the rows reach its right edge.
                    ui.set_width(ui.available_width().max(FORMAT_POPUP_W));
                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                    let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        self.chart_text(
                            ui,
                            id,
                            chart,
                            (salt, "prefix"),
                            half,
                            "Prefix",
                            "Written before the number, as $",
                            "Number prefix",
                            move |c| Some(&mut slot(c).prefix),
                        );
                        self.chart_text(
                            ui,
                            id,
                            chart,
                            (salt, "suffix"),
                            half,
                            "Suffix",
                            "Written after the number, as kg",
                            "Number suffix",
                            move |c| Some(&mut slot(c).suffix),
                        );
                    });
                    ui::labelled(ui, "Decimals", |ui| {
                        self.chart_segments_of(
                            ui,
                            id,
                            chart,
                            "Decimals",
                            &[
                                (None, "Auto"),
                                (Some(0), "0"),
                                (Some(1), "1"),
                                (Some(2), "2"),
                                (Some(3), "3"),
                            ],
                            f.decimals,
                            move |c, v| slot(c).decimals = v,
                        );
                    });
                    for (name, on, set) in [
                        (
                            "Thousands separator",
                            f.thousands,
                            (|f, on| f.thousands = on) as fn(&mut chart::NumberFormat, bool),
                        ),
                        ("Compact", f.compact, |f, on| f.compact = on),
                        ("Percent", f.percent, |f, on| f.percent = on),
                    ] {
                        self.chart_switch(ui, id, chart, name, on, move |c, on| {
                            set(slot(c), on);
                        });
                    }
                });
        });
    }

    pub(super) fn chart_value_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        if chart.kind == ChartKind::Pie {
            let off = chart.options.values.position == ValuePosition::Off;
            self.chart_switch(ui, id, chart, "Slice labels", !off, |c, on| {
                c.options.values.position = if on {
                    ValuePosition::Inside
                } else {
                    ValuePosition::Off
                };
            });
            if !off {
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Slice label",
                    &[
                        (PieLabel::Value, "Value"),
                        (PieLabel::Percent, "Percent"),
                        (PieLabel::Category, "Category"),
                    ],
                    chart.options.values.pie,
                    |c, v| c.options.values.pie = v,
                );
                let outside = chart.options.values.pie_outside;
                self.chart_switch(
                    ui,
                    id,
                    chart,
                    "Outside with a leader line",
                    outside,
                    |c, on| {
                        c.options.values.pie_outside = on;
                    },
                );
            }
        } else {
            let w = ui.available_width();
            // A lollipop's label sits past its head whatever the position.
            let lollipops = lollipops(chart);
            self.chart_drawn_of(
                ui,
                id,
                chart,
                w,
                "Value labels",
                &[
                    (ValuePosition::Off, Glyph::ValuesOff, "No values"),
                    (ValuePosition::Inside, Glyph::ValuesInside, "Inside"),
                    (ValuePosition::Outside, Glyph::ValuesOutside, "Outside"),
                    (ValuePosition::End, Glyph::ValuesEnd, "End"),
                ],
                chart.options.values.position,
                |i| (lollipops && matches!(i, 1 | 3)).then_some("A lollipop has no inside"),
                |c, v| c.options.values.position = v,
            );
        }
        if matches!(chart.kind, ChartKind::Column | ChartKind::Bar) {
            let live = totals_live(chart.options.bars.stacking);
            let on = chart.options.values.totals;
            self.chart_switch_if(ui, live, id, chart, "Stack totals", on, |c, on| {
                c.options.values.totals = on;
            });
        }
        // Offered while some label can sit inside its mark.
        let v = &chart.options.values;
        let inside = match chart.kind {
            ChartKind::Pie => v.position != ValuePosition::Off && !v.pie_outside,
            ChartKind::Column | ChartKind::Bar if lollipops(chart) => false,
            ChartKind::Column | ChartKind::Bar => {
                v.position == ValuePosition::Inside
                    || v.position == ValuePosition::End
                    || (v.position == ValuePosition::Outside
                        && chart.options.bars.stacking != chart::Stacking::Apart)
            }
            ChartKind::Waterfall => {
                matches!(v.position, ValuePosition::Inside | ValuePosition::End)
            }
            _ => false,
        };
        if inside {
            ui::labelled(ui, "Inside ink", |ui| {
                self.chart_segments_of(
                    ui,
                    id,
                    chart,
                    "Inside ink",
                    &[
                        (chart::InsideInk::Auto, "Auto"),
                        (chart::InsideInk::Text, "Text"),
                    ],
                    chart.options.values.inside_ink,
                    |c, v| c.options.values.inside_ink = v,
                );
            });
        }
        self.chart_format(ui, id, chart, "chart-values-format", |c| {
            &mut c.options.values.format
        });
    }

    pub(super) fn chart_legend_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let w = ui.available_width();
        self.chart_drawn_of(
            ui,
            id,
            chart,
            w,
            "Legend position",
            &[
                (LegendPosition::Off, Glyph::LegendOff, "No legend"),
                (LegendPosition::Top, Glyph::LegendTop, "Top"),
                (LegendPosition::Bottom, Glyph::LegendBottom, "Bottom"),
                (LegendPosition::Left, Glyph::LegendLeft, "Left"),
                (LegendPosition::Right, Glyph::LegendRight, "Right"),
            ],
            chart.options.legend.position,
            |_| None,
            |c, v| c.options.legend.position = v,
        );
        let position = chart.options.legend.position;
        if position != LegendPosition::Off {
            // A legend at the side aligns down it, so its cells turn upright.
            let side = matches!(position, LegendPosition::Left | LegendPosition::Right);
            let cells: &[(Align, Glyph, &str)] = match side {
                true => &[
                    (Align::Start, Glyph::AlignTop, "Start"),
                    (Align::Centre, Glyph::AlignMiddle, "Centre"),
                    (Align::End, Glyph::AlignFoot, "End"),
                ],
                false => &[
                    (Align::Start, Glyph::AlignStart, "Start"),
                    (Align::Centre, Glyph::AlignCentre, "Centre"),
                    (Align::End, Glyph::AlignEnd, "End"),
                ],
            };
            self.chart_drawn_of(
                ui,
                id,
                chart,
                w,
                "Legend alignment",
                cells,
                chart.options.legend.align,
                |_| None,
                |c, v| c.options.legend.align = v,
            );
        }
        let lined = matches!(chart.kind, ChartKind::Line | ChartKind::Area);
        let ends = chart.options.legend.line_ends;
        self.chart_switch_if(
            ui,
            line_ends_live(chart.kind),
            id,
            chart,
            "Label line ends",
            ends,
            |c, on| c.options.legend.line_ends = on,
        );
        if lined && ends {
            self.chart_segments_of(
                ui,
                id,
                chart,
                "Line end label",
                &[
                    (chart::EndLabel::Name, "Name"),
                    (chart::EndLabel::NameValue, "Name, value"),
                ],
                chart.options.legend.end_label,
                |c, v| c.options.legend.end_label = v,
            );
            self.chart_segments_of(
                ui,
                id,
                chart,
                "Line end ink",
                &[
                    (chart::EndInk::Series, "Series"),
                    (chart::EndInk::Text, "Text"),
                ],
                chart.options.legend.end_ink,
                |c, v| c.options.legend.end_ink = v,
            );
        }
        if chart.options.legend.position != LegendPosition::Off {
            ui::labelled(ui, "With a legend box", |ui| {
                let shapes: &[(chart::Swatch, Glyph, &str)] = if lined {
                    &[
                        (chart::Swatch::Square, Glyph::SwatchSquare, "Square"),
                        (chart::Swatch::Circle, Glyph::SwatchCircle, "Circle"),
                        (chart::Swatch::Line, Glyph::SwatchLine, "Line"),
                    ]
                } else {
                    &[
                        (chart::Swatch::Square, Glyph::SwatchSquare, "Square"),
                        (chart::Swatch::Circle, Glyph::SwatchCircle, "Circle"),
                    ]
                };
                let w = ui.available_width();
                self.chart_drawn_of(
                    ui,
                    id,
                    chart,
                    w,
                    "Legend swatch",
                    shapes,
                    chart.drawn_swatch(),
                    |_| None,
                    |c, v| c.options.legend.swatch = v,
                );
            });
        }
    }

    pub(super) fn chart_text_rows(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        // Empty is the document's default family, which the chart is drawn in.
        let shown = match chart.options.text.family.as_str() {
            "" => mastik_core::typography::TextStyle::default().font_family,
            f => f.to_string(),
        };
        let picked = self.family_dropdown(
            ui,
            ("chart-family", id),
            egui::vec2(ui.available_width(), ui::CONTROL_H),
            &shown,
            super::typography::FALLBACK_DRAWN,
        );
        // The family shown picked again still brings the other charts to it.
        // A chart drawn in it already, by name or as the default, keeps its own.
        if let Some(family) = picked {
            self.fonts.ensure_loaded(&family);
            let default = mastik_core::typography::TextStyle::default().font_family;
            self.chart_each(id, chart, "Chart font", |c| {
                let drawn = match c.options.text.family.as_str() {
                    "" => default.as_str(),
                    f => f,
                };
                if drawn != family {
                    c.options.text.family = family.clone();
                }
            });
        }
        self.chart_slot_row(ui, id, chart, ChartColour::Ink, "Text colour");
        self.chart_pair(ui, |app, ui, w| {
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Ticks",
                "Tick label size",
                Scrub::whole(0.25).range(1.0..=200.0),
                0,
                |c| c.options.text.tick_size,
                |c, v| c.options.text.tick_size = v,
            );
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Values",
                "Value label size",
                Scrub::whole(0.25).range(1.0..=200.0),
                0,
                |c| c.options.text.value_size,
                |c, v| c.options.text.value_size = v,
            );
        });
        self.chart_pair(ui, |app, ui, w| {
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Legend",
                "Legend size",
                Scrub::whole(0.25).range(1.0..=200.0),
                0,
                |c| c.options.text.legend_size,
                |c, v| c.options.text.legend_size = v,
            );
            app.chart_number(
                ui,
                id,
                chart,
                w,
                "Titles",
                "Axis title size",
                Scrub::whole(0.25).range(1.0..=200.0),
                0,
                |c| c.options.text.title_size,
                |c, v| c.options.text.title_size = v,
            );
        });
        // The weight is picked from the family's upright faces, as the Type
        // card's variant dropdown picks a text's; a family the app cannot read
        // faces from keeps the number.
        let mut faces: Vec<(u16, String)> = Vec::new();
        for v in mastik_core::text::family_variants(&shown) {
            if !v.italic && !faces.iter().any(|(w, _)| *w == v.weight) {
                faces.push((v.weight, v.name));
            }
        }
        if faces.is_empty() {
            self.chart_number(
                ui,
                id,
                chart,
                ui.available_width(),
                "Weight",
                "Chart text weight",
                Scrub::whole(2.0).range(1.0..=1000.0),
                0,
                |c| f64::from(c.options.text.weight),
                |c, v| c.options.text.weight = v.round().clamp(1.0, 1000.0) as u16,
            );
        } else {
            let now = chart.options.text.weight;
            let mut options: Vec<(u16, &str)> =
                faces.iter().map(|(w, n)| (*w, n.as_str())).collect();
            // A weight no face has reads *Custom*, as the Type card's does.
            if !faces.iter().any(|(w, _)| *w == now) {
                options.push((now, "Custom"));
            }
            self.chart_menu_of(
                ui,
                id,
                chart,
                "chart-weight",
                "Weight",
                &options,
                now,
                |c, w| c.options.text.weight = w,
            );
        }
        // Each kind of label's own ink and weight, the chart's while unset.
        ui::labelled(ui, "By role", |ui| {
            for (i, (r, (name, colour_step, weight_step))) in
                chart::TextRole::ALL.into_iter().zip(ROLE_STEPS).enumerate()
            {
                let slot = ChartColour::Role(r);
                let own = r.of(&chart.options.text);
                let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
                let swatch =
                    colour_of(&self.session.doc, id, chart, slot).map_or(ui::Swatch::Mixed, |c| {
                        // Inheriting, the chart's ink shows faint.
                        let c = ui::color_to_egui(c);
                        ui::Swatch::Solid(if own.ink.is_some() {
                            c
                        } else {
                            c.gamma_multiply(INHERITED_SWATCH_FADE)
                        })
                    });
                let mut pick: Option<Option<u16>> = None;
                let mut reset = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    // The reset is always there, dimmed while the role follows the
                    // chart, so the colour row keeps one width.
                    let w = half - ui::CONTROL_H - ui::CARD_COL_GAP;
                    self.chart_colour_row(ui, id, slot, w, swatch, name, true, None);
                    reset = ui::reset_button(
                        ui,
                        ui::CONTROL_H,
                        own.ink.is_some(),
                        ("Reset to the chart's colour", "Already the chart's colour"),
                    );
                    let shown = own.weight.map_or_else(
                        || "Chart's".to_string(),
                        |w| {
                            faces
                                .iter()
                                .find(|(fw, _)| *fw == w)
                                .map_or_else(|| w.to_string(), |(_, n)| n.clone())
                        },
                    );
                    ui.scope(|ui| {
                        ui::combo_height(ui);
                        egui::ComboBox::from_id_salt(("chart-role-weight", id, i))
                            .icon(ui::combo_chevron)
                            .width(ui.available_width())
                            .selected_text(ui::combo_text(&shown))
                            .show_ui(ui, |ui| {
                                ui::menu_rows(ui);
                                if ui
                                    .selectable_label(own.weight.is_none(), "Chart's")
                                    .clicked()
                                {
                                    pick = Some(None);
                                }
                                for (w, n) in &faces {
                                    if ui.selectable_label(own.weight == Some(*w), n).clicked() {
                                        pick = Some(Some(*w));
                                    }
                                }
                            })
                            .response
                            .on_hover_text(format!("{name} weight"));
                    });
                });
                if reset {
                    self.chart_each(id, chart, colour_step, |c| {
                        r.of_mut(&mut c.options.text).ink = None;
                    });
                }
                if let Some(w) = pick {
                    self.chart_each(id, chart, weight_step, |c| {
                        r.of_mut(&mut c.options.text).weight = w;
                    });
                }
            }
        });
    }
}
