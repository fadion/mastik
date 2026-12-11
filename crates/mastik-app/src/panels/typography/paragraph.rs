//! The typography popup's Paragraph and Box tabs: spacing and indents, the
//! justified last line, direction, and the box's sizing, trim, overflow and wrap.

use super::*;

impl MastikApp {
    // --- tab 2: Paragraph -------------------------------------------------

    /// Spacing, the three indents and which lines the first-line one reaches, the
    /// last line of a justified paragraph, and the base direction.
    ///
    /// Two scopes in one tab: the first section acts on the paragraphs the selection
    /// touches and can read *mixed*; the two below act on the whole layer. `shown`
    /// is what the spannable controls display and `p` the node's own defaults;
    /// building a node-level transaction from `shown` would promote one
    /// paragraph's indent.
    pub(super) fn type_paragraph_tab(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let p = subject.paragraph.clone();
        let shown = subject.shown_paragraph();
        // The size every paragraph length resolves at when drawn: the node default, not
        // the selection's run, or a unit switch would change the drawn length.
        let font_size = subject.style.font_size;
        let spacing_mark = self.para_mark(
            subject.id,
            |p| (p.spacing, p.indent, p.hanging, p.indent_start, p.indent_end),
            |p, (s, i, h, a, b)| {
                p.spacing = s;
                p.indent = i;
                p.hanging = h;
                p.indent_start = a;
                p.indent_end = b;
            },
            |(s, i, h, a, b)| {
                let i = match h {
                    true => format!("hanging {}", length_words(i)),
                    false => format!("first line {}", length_words(i)),
                };
                format!(
                    "space {}, {i}, start {}, end {}",
                    length_words(s),
                    length_words(a),
                    length_words(b)
                )
            },
        );
        let spacing_mark = self.binding_mark(
            subject.id,
            mastik_core::variable::TEXT_PARAGRAPH_SPACING,
            spacing_mark,
        );
        let (_, hit) = section_marked(
            ui,
            Spec::SpacingIndent,
            "Spacing & indent",
            spacing_mark.as_ref(),
            |ui| {
                let half = (MENU_INNER - COL_GAP) / 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL_GAP;
                    // The section's mark is the chip's reset too.
                    let key = self.type_key(subject, mastik_core::variable::TEXT_PARAGRAPH_SPACING);
                    if self.type_bound(key) {
                        self.type_bound_ui(ui, key, half, None);
                    } else {
                        let e = length_field(
                            ui,
                            egui::vec2(half, CELL),
                            Prefix::Icon(icon::PARAGRAPH),
                            shown.spacing,
                            subject.para_mixed(ParaAttrKind::Spacing),
                            font_size,
                            Bounds::PARAGRAPH_SPACING,
                            "Space before this paragraph",
                        );
                        self.paragraph_length(subject, &e, ParaAttr::Spacing);
                        if let Some(key) = key {
                            self.field_doors(ui, key, &e.resp);
                        }
                    }
                    let e = length_field(
                        ui,
                        egui::vec2(half, CELL),
                        Prefix::Icon(if shown.hanging {
                            icon::TEXT_OUTDENT
                        } else {
                            icon::TEXT_INDENT
                        }),
                        shown.indent,
                        subject.para_mixed(ParaAttrKind::Indent),
                        font_size,
                        Bounds::INDENT,
                        if shown.hanging {
                            "Hanging indent — how far the continuation lines come in"
                        } else {
                            "First-line indent"
                        },
                    );
                    self.paragraph_length(subject, &e, ParaAttr::Indent);
                });
                // Which lines the indent reaches (`ParagraphStyle::indent`), drawn. No
                // cell lit when the range disagrees: this pair's mixed state.
                let hanging_mixed = subject.para_mixed(ParaAttrKind::Hanging);
                if let Some(i) = ui::segmented_tipped(
                    ui,
                    MENU_INNER,
                    SEG_CELL_H,
                    2,
                    match hanging_mixed {
                        true => usize::MAX,
                        false => usize::from(shown.hanging),
                    },
                    |_| true,
                    |i| {
                        [
                            "Indent the first line of each paragraph",
                            "Hanging — indent the continuation lines instead",
                        ][i]
                    },
                    |p, i, rect, on| specimen::paint_indent_cell(p, rect, i == 1, on),
                ) && (subject.para_ragged(ParaAttrKind::Hanging) || shown.hanging != (i == 1))
                {
                    self.apply_para_attrs(subject, vec![ParaAttr::Hanging(i == 1)]);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL_GAP;
                    let e = length_field(
                        ui,
                        egui::vec2(half, CELL),
                        Prefix::Icon(icon::ARROW_LINE_LEFT),
                        shown.indent_start,
                        subject.para_mixed(ParaAttrKind::IndentStart),
                        font_size,
                        Bounds::INDENT,
                        "Indent from the start edge — every line",
                    );
                    self.paragraph_length(subject, &e, ParaAttr::IndentStart);
                    let e = length_field(
                        ui,
                        egui::vec2(half, CELL),
                        Prefix::Icon(icon::ARROW_LINE_RIGHT),
                        shown.indent_end,
                        subject.para_mixed(ParaAttrKind::IndentEnd),
                        font_size,
                        Bounds::INDENT,
                        // An auto-width node has no wrap width for an end indent to narrow.
                        if matches!(subject.sizing, TextSizing::Auto) {
                            "Indent from the end edge — needs a box to measure from"
                        } else {
                            "Indent from the end edge — every line"
                        },
                    );
                    self.paragraph_length(subject, &e, ParaAttr::IndentEnd);
                });
            },
        );
        if hit {
            self.reset_marked(hit, &spacing_mark);
            return;
        }

        self.list_section(ui, subject, &shown);

        if p.align == TextAlign::Justify {
            let mark = self.para_mark(
                subject.id,
                |p| p.justify_last,
                |p, v| p.justify_last = v,
                |v| v.label().to_owned(),
            );
            let (row, hit) = section_marked(ui, Spec::LastLine, "Last line", mark.as_ref(), |ui| {
                ui.scope(|ui| {
                    let current = JustifyLast::ALL
                        .iter()
                        .position(|j| *j == p.justify_last)
                        .unwrap_or(0);
                    if let Some(i) = ui::segmented_tipped(
                        ui,
                        MENU_INNER,
                        SEG_CELL_H,
                        3,
                        current,
                        |_| true,
                        |i| JustifyLast::ALL[i].label(),
                        |painter, i, rect, on| {
                            specimen::paint_last_line_cell(painter, rect, JustifyLast::ALL[i], on)
                        },
                    ) && JustifyLast::ALL[i] != p.justify_last
                    {
                        self.session
                            .name_step("Last line", icon::TEXT_ALIGN_JUSTIFY);
                        self.commit_paragraph(
                            subject.id,
                            ParagraphStyle {
                                justify_last: JustifyLast::ALL[i],
                                ..p.clone()
                            },
                        );
                    }
                })
                .response
            });
            row.on_hover_text(WHOLE_LAYER);
            if hit {
                self.reset_marked(hit, &mark);
                return;
            }
        }

        let mark = self.para_mark(
            subject.id,
            |p| p.direction,
            |p, v| p.direction = v,
            |v| v.label().to_owned(),
        );
        let (row, hit) =
            section_marked(ui, Spec::Direction, "Text direction", mark.as_ref(), |ui| {
                ui.scope(|ui| {
                    let current = TextDirection::ALL
                        .iter()
                        .position(|d| *d == p.direction)
                        .unwrap_or(0);
                    if let Some(i) = ui::segmented_tipped(
                        ui,
                        MENU_INNER,
                        SEG_CELL_H,
                        3,
                        current,
                        |_| true,
                        |i| ["Auto", "Left to right", "Right to left"][i],
                        |painter, i, rect, on| {
                            specimen::paint_direction_cell(painter, rect, TextDirection::ALL[i], on)
                        },
                    ) && TextDirection::ALL[i] != p.direction
                    {
                        self.session.name_step("Text direction", icon::SWAP);
                        self.commit_paragraph(
                            subject.id,
                            ParagraphStyle {
                                direction: TextDirection::ALL[i],
                                ..p.clone()
                            },
                        );
                    }
                })
                .response
            });
        row.on_hover_text(WHOLE_LAYER);
        self.reset_marked(hit, &mark);
    }

    /// Route one of the four spannable `Length` fields: a unit click commits now, a
    /// scrub goes through the valve.
    ///
    /// `into` builds the [`ParaAttr`], the only thing the four fields differ in.
    fn paragraph_length(
        &mut self,
        subject: &TypeSubject,
        e: &LengthEdit,
        into: fn(Length) -> ParaAttr,
    ) {
        let Some(next) = e.next else {
            return;
        };
        if e.immediate {
            self.apply_para_attrs(subject, vec![into(next)]);
        } else {
            self.valve_paragraph(&e.resp, subject, into(next));
        }
    }

    /// The list marker: a track of `None` plus the eight kinds, each drawn as it draws.
    ///
    /// Turning a marker on also opens a gutter for it, once: the marker is
    /// right-aligned on the paragraph's start edge, so at `indent_start` 0 it draws
    /// outside the box. The nesting level sits under the track, where there is a list.
    pub(super) fn list_section(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        shown: &ParagraphStyle,
    ) {
        let current = shown.marker;
        let mixed = subject.para_mixed(ParaAttrKind::Marker);
        let mut pick: Option<Option<ListMarker>> = None;
        let mut nest: Option<(egui::Response, u8)> = None;
        // The marker and its level; the gutter a pick opens is marked by Spacing & indent.
        let mark = self.para_mark(
            subject.id,
            |p| (p.marker, p.level),
            |p, (m, l)| {
                p.marker = m;
                p.level = l;
            },
            |(m, _)| m.map_or_else(|| "None".to_owned(), |m| m.label().to_owned()),
        );
        let (_, hit) = section_marked(ui, Spec::List, "List", mark.as_ref(), |ui| {
            // `None`, then the eight markers as they draw; no cell lit when mixed.
            let cell = |i: usize| i.checked_sub(1).map(|k| ListMarker::ALL[k]);
            let lit = match mixed {
                true => usize::MAX,
                false => current.map_or(0, |m| {
                    1 + ListMarker::ALL.iter().position(|x| *x == m).unwrap_or(0)
                }),
            };
            if let Some(i) = ui::segmented_tipped(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                ListMarker::ALL.len() + 1,
                lit,
                |_| true,
                |i| cell(i).map_or("None", ListMarker::label),
                |p, i, rect, on| match mixed && i == 0 {
                    true => segment_mixed(p, rect),
                    false => specimen::paint_marker_cell(p, rect, cell(i), on),
                },
            ) {
                pick = Some(cell(i));
            }
            if mixed || current.is_some() {
                let level_mixed = subject.para_mixed(ParaAttrKind::Level);
                let mut level = f64::from(shown.level);
                let resp = value_field(
                    ui,
                    egui::vec2(MENU_INNER, CELL),
                    // A word: every "indent" glyph is taken by the section above.
                    Prefix::Label("Level"),
                    &mut level,
                    Scrub::whole(0.05).range(0.0..=f64::from(MAX_LIST_LEVEL)),
                    |d| mixed_text(d.max_decimals(0), level_mixed),
                )
                .on_hover_text("Nesting depth — each level steps in by one more start indent");
                nest = Some((
                    resp,
                    level.round().clamp(0.0, f64::from(MAX_LIST_LEVEL)) as u8,
                ));
            }
        });
        if hit {
            self.reset_marked(hit, &mark);
            return;
        }
        // The frame the scrub ended on, or a typed value lost focus, carries no new
        // value and is the one the valve commits on.
        if let Some((resp, level)) =
            nest.filter(|(r, l)| *l != shown.level || r.drag_stopped() || r.lost_focus())
        {
            self.valve_paragraph(&resp, subject, ParaAttr::Level(level));
        }
        let Some(next) = pick else {
            return;
        };
        // `para_ragged`: over a non-partial range `shown` reads the first paragraph,
        // so picking the shown value must still write when another disagrees.
        if !subject.para_ragged(ParaAttrKind::Marker) && current == next {
            return;
        }
        let attrs = marker_attrs(next, shown.indent_start, subject.style.font_size);
        self.apply_para_attrs(subject, attrs);
    }

    // --- tab 3: Box -------------------------------------------------------

    /// Put `id`'s box into the panel's sizing cell `i` — auto width, auto height,
    /// fixed.
    ///
    /// A method because the context menu is a second door onto the same states
    /// (`context-menus.md` §5.6). The switch adopts the shaped size, read from the
    /// preview layout, so a mode change does not move the text, and goes through
    /// `text_session_restyled` so a live editor re-shapes.
    pub(crate) fn set_text_sizing(&mut self, id: NodeId, i: usize) {
        let Some(sizing) = self.session.display_node(id).and_then(|n| match n.kind() {
            mastik_core::NodeKind::Text { sizing, .. } => Some(*sizing),
            _ => None,
        }) else {
            return;
        };
        if sizing.cell() == i {
            return;
        }
        let shaped = self
            .session
            .preview_text_layout(id)
            .map(|l| l.size)
            .unwrap_or(Size::new(200.0, 60.0));
        self.session.name_step("Sizing", icon::ARROWS_OUT);
        self.commit_edit(Transaction(vec![Operation::SetGeometry {
            id,
            geometry: GeometryPatch::TextSizing(sizing.to_cell(i, shaped)),
        }]));
        self.text_session_restyled();
    }

    /// The box itself: how it is sized, what it is measured to, what happens to
    /// text that does not fit, and where lines may break.
    pub(super) fn type_block_tab(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let b = subject.block;
        // A reset ends the tab's frame so no later section acts on the `b` it replaced.
        let mark = self.sizing_mark(subject.id);
        let (_, hit) = section_marked(ui, Spec::Sizing, "Sizing", mark.as_ref(), |ui| {
            if let Some(i) = ui::segmented_tipped(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                3,
                subject.sizing.cell(),
                |_| true,
                |i| ["Auto width", "Auto height", "Fixed"][i],
                |p, i, rect, on| specimen::paint_sizing_cell(p, rect, i, on),
            ) && i != subject.sizing.cell()
            {
                self.set_text_sizing(subject.id, i);
            }
        });
        if hit {
            self.reset_marked(hit, &mark);
            return;
        }

        let trim_index = BoxTrim::ALL.iter().position(|t| *t == b.trim).unwrap_or(0);
        let mark = self.block_mark(
            subject.id,
            |b| b.trim,
            |b, v| b.trim = v,
            |v| v.label().to_owned(),
        );
        let (_, hit) = section_marked(ui, Spec::Trim, "Box trim", mark.as_ref(), |ui| {
            ui.scope(|ui| {
                if let Some(i) = ui::segmented_tipped(
                    ui,
                    MENU_INNER,
                    SEG_CELL_H,
                    3,
                    trim_index,
                    |_| true,
                    |i| BoxTrim::ALL[i].label(),
                    |p, i, rect, on| specimen::paint_trim_cell(p, rect, BoxTrim::ALL[i], on),
                ) && BoxTrim::ALL[i] != b.trim
                {
                    self.session.name_step("Box trim", icon::CROP);
                    self.commit_trim(
                        subject.id,
                        BlockStyle {
                            trim: BoxTrim::ALL[i],
                            ..b
                        },
                    );
                }
            })
            .response
        });
        if hit {
            self.reset_marked(hit, &mark);
            return;
        }

        let mark = self.block_mark(
            subject.id,
            |b| b.overflow,
            |b, v| b.overflow = v,
            |v| v.label().to_owned(),
        );
        let (_, hit) = section_marked(ui, Spec::Overflow, "Overflow", mark.as_ref(), |ui| {
            let over_index = TextOverflow::ALL
                .iter()
                .position(|o| *o == b.overflow)
                .unwrap_or(0);
            if let Some(i) = ui::segmented_tipped(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                3,
                over_index,
                |_| true,
                |i| TextOverflow::ALL[i].label(),
                |p, i, rect, on| specimen::paint_overflow_cell(p, rect, TextOverflow::ALL[i], on),
            ) && TextOverflow::ALL[i] != b.overflow
            {
                self.session.name_step("Overflow", icon::TEXT_T);
                self.commit_block(
                    subject.id,
                    BlockStyle {
                        overflow: TextOverflow::ALL[i],
                        ..b
                    },
                );
            }
        });
        if hit {
            self.reset_marked(hit, &mark);
            return;
        }

        let mark = self.block_mark(
            subject.id,
            |b| b.max_lines,
            |b, v| b.max_lines = v,
            |v| match v {
                0 => "no limit".to_owned(),
                n => n.to_string(),
            },
        );
        let (_, hit) = section_marked(ui, Spec::MaxLines, "Max lines", mark.as_ref(), |ui| {
            let mut lines = f64::from(b.max_lines);
            let resp = value_field(
                ui,
                egui::vec2(MENU_INNER, CELL),
                Prefix::Icon(icon::LIST_NUMBERS),
                &mut lines,
                Scrub::whole(0.25).range(0.0..=f64::from(MAX_LINE_LIMIT)),
                |d| {
                    if b.max_lines == 0 {
                        return d.custom_formatter(|_, _| "No limit".into());
                    }
                    d.max_decimals(0)
                },
            )
            .on_hover_text("Most lines to lay out; 0 is no limit");
            let next = BlockStyle {
                max_lines: lines.round().clamp(0.0, f64::from(MAX_LINE_LIMIT)) as u32,
                ..b
            };
            self.named_valve(
                "Max lines",
                icon::LIST_NUMBERS,
                &resp,
                Transaction(vec![Operation::SetBlockStyle {
                    id: subject.id,
                    block: next,
                }]),
            );
            if b.overflow == TextOverflow::Ellipsis
                && b.max_lines == 0
                && !subject.sizing.height_is_authored()
            {
                ui.label(
                    egui::RichText::new("An ellipsis needs a line limit or a fixed height.")
                        .size(ui::CAPTION_PT)
                        .color(theme::text::faint()),
                );
            }
        });
        if hit {
            self.reset_marked(hit, &mark);
            return;
        }

        self.wrap_section(ui, subject);
        self.optical_margin_section(ui, subject);
    }

    /// The three wrapping controls, stacked, each with its own label.
    ///
    /// Word break and Long words dim under `NoWrap`, which suppresses line breaking
    /// outright. They are dimmed, not reset: a stored `word_break` survives a trip
    /// through `NoWrap`. The gate stops there, since hard breaks still break.
    pub(super) fn wrap_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let p = subject.paragraph.clone();
        let wraps = p.wrap != WrapMode::NoWrap;
        // The two inside the gate dim with it and take no click: under `NoWrap`
        // their reset is the card header's.
        let wrap_mark = self.para_mark(
            subject.id,
            |p| p.wrap,
            |p, v| p.wrap = v,
            |v| v.label().to_owned(),
        );
        let break_mark = self.para_mark(
            subject.id,
            |p| p.word_break,
            |p, v| p.word_break = v,
            |v| v.label().to_owned(),
        );
        let long_mark = self.para_mark(
            subject.id,
            |p| p.overflow_wrap,
            |p, v| p.overflow_wrap = v,
            |v| v.label().to_owned(),
        );
        let mut inner_hit = None;
        let (_, hit) = section_marked(ui, Spec::Wrap, "Wrap", wrap_mark.as_ref(), |ui| {
            let current = WrapMode::ALL.iter().position(|w| *w == p.wrap).unwrap_or(0);
            if let Some(i) = ui::segmented_tipped(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                2,
                current,
                |_| true,
                |i| WrapMode::ALL[i].label(),
                |painter, i, rect, on| {
                    specimen::paint_wrap_cell(painter, rect, WrapMode::ALL[i], on)
                },
            ) && WrapMode::ALL[i] != p.wrap
            {
                self.session.name_step("Wrap", icon::WRAP);
                self.commit_paragraph(
                    subject.id,
                    ParagraphStyle {
                        wrap: WrapMode::ALL[i],
                        ..p.clone()
                    },
                );
            }

            let gated = ui.scope(|ui| {
                if !wraps {
                    ui.disable();
                }
                // The two sections share this scope only for the dimming rule.
                ui.spacing_mut().item_spacing.y = SECTION_GAP;
                let (_, hit) = section_marked(
                    ui,
                    Spec::WordBreak,
                    "Word break",
                    break_mark.as_ref(),
                    |ui| {
                        let current = WordBreak::ALL
                            .iter()
                            .position(|w| *w == p.word_break)
                            .unwrap_or(0);
                        if let Some(i) = segmented(
                            ui,
                            MENU_INNER,
                            SEG_CELL_H,
                            3,
                            current,
                            |painter, i, rect, on| {
                                segment_label(painter, rect, WordBreak::ALL[i].label(), on)
                            },
                        ) && WordBreak::ALL[i] != p.word_break
                        {
                            self.session.name_step("Word break", icon::PARAGRAPH);
                            self.commit_paragraph(
                                subject.id,
                                ParagraphStyle {
                                    word_break: WordBreak::ALL[i],
                                    ..p.clone()
                                },
                            );
                        }
                    },
                );
                if hit {
                    inner_hit = Some(&break_mark);
                }
                let (_, hit) = section_marked(
                    ui,
                    Spec::LongWords,
                    "Long words",
                    long_mark.as_ref(),
                    |ui| {
                        let current = OverflowWrap::ALL
                            .iter()
                            .position(|w| *w == p.overflow_wrap)
                            .unwrap_or(0);
                        if let Some(i) = segmented(
                            ui,
                            MENU_INNER,
                            SEG_CELL_H,
                            3,
                            current,
                            |painter, i, rect, on| {
                                segment_label(painter, rect, OverflowWrap::ALL[i].label(), on)
                            },
                        ) && OverflowWrap::ALL[i] != p.overflow_wrap
                        {
                            self.session.name_step("Long words", icon::PARAGRAPH);
                            self.commit_paragraph(
                                subject.id,
                                ParagraphStyle {
                                    overflow_wrap: OverflowWrap::ALL[i],
                                    ..p.clone()
                                },
                            );
                        }
                    },
                );
                if hit {
                    inner_hit = Some(&long_mark);
                }
            });
            // A claimant of its own: a scope's response never hovers.
            if !wraps {
                ui.interact(
                    gated.response.rect,
                    ui.scope_id().with("dimmed-wrap-section"),
                    egui::Sense::empty(),
                )
                .on_hover_text("Nothing to break: the lines do not wrap");
            }
        });
        if hit {
            self.reset_marked(hit, &wrap_mark);
        } else if let Some(mark) = inner_hit {
            self.reset_marked(true, mark);
        }
    }

    /// Optical margins: place each line by its ink rather than by its advance.
    ///
    /// Not inside `wrap_section`'s gate: it is most useful on a node that never
    /// wraps, such as a single-line label.
    fn optical_margin_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let p = subject.paragraph.clone();
        // A switch row's mark is the dot after its label and no ↺: its toggle is the reset.
        let mark = self.para_mark(
            subject.id,
            |p| p.optical_margins,
            |p, v| p.optical_margins = v,
            |v| match v {
                true => "on".to_owned(),
                false => "off".to_owned(),
            },
        );
        section(ui, Spec::Margins, "Margins", |ui| {
            let resp = ui::switch_row_marked(
                ui,
                "Optical margins",
                p.optical_margins,
                SEG_CELL_H,
                mark.is_some(),
            );
            if resp.clicked() {
                self.session.name_step("Optical margins", icon::TEXT_INDENT);
                self.commit_paragraph(
                    subject.id,
                    ParagraphStyle {
                        optical_margins: !p.optical_margins,
                        ..p.clone()
                    },
                );
            }
            match &mark {
                Some(m) => resp.on_hover_text(&m.tip),
                None => resp.on_hover_text("Line the text up by its ink"),
            };
        });
    }
}
