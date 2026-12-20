//! The typography popup's Character tab: colour, case, decoration, spacing,
//! optical size, language, the variable axes and the OpenType features.

use super::*;

impl MastikApp {
    // --- tab 1: Character -------------------------------------------------

    /// Case, the one decoration, the two spacings — and everything the family
    /// offers: the optical-size mode, the language, the variable axes and the
    /// OpenType features.
    ///
    /// The lower half builds itself from the font, and comes last so a family
    /// change does not move the top of the tab. `locked` greys the sections a text
    /// style holds and leaves Colour and Language live (`style::type_part` clears both).
    pub(super) fn type_character_tab(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        locked: bool,
    ) {
        let held = |app: &mut Self, ui: &mut egui::Ui, f: &dyn Fn(&mut Self, &mut egui::Ui)| {
            if locked {
                ui.scope(|ui| {
                    super::styles::lock(ui);
                    f(app, ui);
                });
            } else {
                f(app, ui);
            }
        };
        self.color_section(ui, subject);
        held(self, ui, &|app, ui| {
            app.case_section(ui, subject);
            app.decoration_section(ui, subject);
            app.spacing_section(ui, subject);
        });

        let axes = subject.face_axes();
        let coords = attr!(subject, Variations, Variations);
        held(self, ui, &|app, ui| {
            app.optical_size_section(ui, subject, axes, &coords);
        });
        self.language_section(ui, subject);
        held(self, ui, &|app, ui| {
            app.axes_section(ui, subject, axes, &coords);
            app.features_section(ui, subject, subject.face_features());
        });
    }

    /// The text's own colour, over whatever range a character control acts on.
    ///
    /// Absence means the layer's fill stack, so the swatch can show a gradient while
    /// the slot holds one colour: a run cannot be filled with a ramp but can inherit one.
    fn color_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let mark = self.style_mark(
            subject.id,
            |s| s.color,
            |s, v| s.color = v,
            |v| v.map_or_else(|| "the layer's fill".to_owned(), ui::hex_of),
        );
        let (_, hit) = section_marked(ui, Spec::Colour, "Colour", mark.as_ref(), |ui| {
            self.char_color_row(ui, subject, CharSlot::Color);
        });
        self.reset_marked(hit, &mark);
    }

    /// Case is a display transform; small caps is not here because drawn small
    /// capitals are the `smcp` OpenType feature, a different thing.
    pub(super) fn case_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let case = attr!(subject, Case, Case);
        let mixed = subject.mixed(CharAttrKind::Case);
        let current = TextCase::ALL.iter().position(|c| *c == case).unwrap_or(0);
        let mark = self.style_mark(
            subject.id,
            |s| s.case,
            |s, v| s.case = v,
            |v| v.label().to_owned(),
        );
        let (_, hit) = section_marked(ui, Spec::Case, "Case", mark.as_ref(), |ui| {
            if let Some(i) = segmented(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                4,
                if mixed { usize::MAX } else { current },
                |p, i, rect, on| {
                    if mixed && i == 0 {
                        segment_mixed(p, rect);
                    } else {
                        segment_label(p, rect, TextCase::ALL[i].label(), on);
                    }
                },
            ) && TextCase::ALL[i] != case
            {
                self.apply_char_attrs(subject, vec![CharAttr::Case(TextCase::ALL[i])]);
            }
        });
        self.reset_marked(hit, &mark);
    }

    /// A decoration length's unit click: every run into the state `like`, the
    /// first run's next, from its own value at its own size. Leaving *Font* seeds
    /// each run's face `ratio` at its size, so no run's line changes weight.
    fn decoration_unit(
        &mut self,
        subject: &TypeSubject,
        kind: CharAttrKind,
        like: Option<Length>,
        field: fn(&mut Decoration) -> &mut Option<Length>,
        ratio: impl Fn(&TypeSubject) -> Option<f64>,
    ) {
        self.apply_char_converted(subject, kind, |m, old, size, _| {
            let mut next = old.clone();
            if let CharAttr::Underline(Some(d)) | CharAttr::Strikethrough(Some(d)) = &mut next {
                let slot = field(d);
                let seed = Length::Px(ratio(m).map_or(0.0, |r| r * size));
                *slot = like.map(|l| slot.unwrap_or(seed).in_unit(l.unit(), size));
            }
            next
        });
    }

    /// The decoration, and everything under it: thickness, offset, line style and
    /// colour, shown only when there is one.
    ///
    /// One of three, though the model can hold both an underline and a
    /// strikethrough. Picking a decoration clears the other and carries the tuning
    /// across; each number's `None` state, "the font decides", survives a font swap.
    pub(super) fn decoration_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let under = decoration_of(subject, CharAttrKind::Underline);
        let strike = decoration_of(subject, CharAttrKind::Strikethrough);
        let mixed =
            subject.mixed(CharAttrKind::Underline) || subject.mixed(CharAttrKind::Strikethrough);
        let current = decoration_cell(under, strike);
        // Both lines and everything in the `Decoration` under them.
        let mark = self.style_mark(
            subject.id,
            |s| (s.underline, s.strikethrough),
            |s, (u, k)| {
                s.underline = u;
                s.strikethrough = k;
            },
            |(u, k)| match (u, k) {
                (Some(_), _) => "underline".to_owned(),
                (None, Some(_)) => "strikethrough".to_owned(),
                (None, None) => "none".to_owned(),
            },
        );
        let (_, hit) = section_marked(ui, Spec::Decoration, "Decoration", mark.as_ref(), |ui| {
            let picked = ui::segmented_tipped(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                3,
                if mixed { usize::MAX } else { current },
                |_| true,
                |i| ["None", "Underline", "Strikethrough"][i],
                |p, i, rect, on| {
                    if mixed && i == 1 {
                        segment_mixed(p, rect);
                    } else {
                        specimen::paint_decoration_cell(p, rect, i, on);
                    }
                },
            );
            if let Some(i) = picked.filter(|i| mixed || *i != current) {
                let carried = under.or(strike).unwrap_or_default();
                self.apply_char_attrs(subject, decoration_write(i, carried));
                return;
            }
            // Mixed has no one decoration to detail.
            let Some(d) = under.or(strike).filter(|_| !mixed) else {
                return;
            };
            let kind = if under.is_some() {
                CharAttrKind::Underline
            } else {
                CharAttrKind::Strikethrough
            };
            let font_size = subject.font_size();
            let half = (MENU_INNER - COL_GAP) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL_GAP;
                let e = optional_length_field(
                    ui,
                    egui::vec2(half, CELL),
                    Prefix::Icon(icon::LINE_VERTICAL),
                    d.thickness,
                    font_size,
                    Bounds::DECORATION_THICKNESS,
                    // What the face draws, so leaving *Font* keeps the line; zero would erase it.
                    subject
                        .decoration_sizes
                        .map(|(u, s)| if under.is_some() { u } else { s })
                        .filter(|v| *v > 0.0),
                    "Thickness — the font's own unless set",
                );
                if let Some(next) = e.next {
                    let under = under.is_some();
                    match e.immediate {
                        true => self.decoration_unit(
                            subject,
                            kind,
                            next,
                            |d| &mut d.thickness,
                            |m| m.decoration_ratio(under),
                        ),
                        false => {
                            let mut d = d;
                            d.thickness = next;
                            self.decoration_write(&e, subject, decoration_attr(kind, Some(d)));
                        }
                    }
                }
                let e = optional_length_field(
                    ui,
                    egui::vec2(half, CELL),
                    Prefix::Icon(icon::ARROW_UP),
                    d.offset,
                    font_size,
                    Bounds::DECORATION_OFFSET,
                    // Nothing to seed from: the face's offset sign is parley's, not ours.
                    None,
                    "Offset, positive upwards — the font's own unless set",
                );
                if let Some(next) = e.next {
                    match e.immediate {
                        true => {
                            self.decoration_unit(subject, kind, next, |d| &mut d.offset, |_| None)
                        }
                        false => {
                            let mut d = d;
                            d.offset = next;
                            self.decoration_write(&e, subject, decoration_attr(kind, Some(d)));
                        }
                    }
                }
            });
            // The line style is ours, not parley's (§6.3). The skip-ink pair is
            // underline-only (`skip_ink` is never read for a strikethrough), so the
            // style cells take the width back there.
            let skips = under.is_some();
            let style_w = if skips {
                MENU_INNER - COL_GAP - SKIP_TRACK_W
            } else {
                MENU_INNER
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL_GAP;
                let current = LineStyle::ALL
                    .iter()
                    .position(|s| *s == d.style)
                    .unwrap_or(0);
                if let Some(i) = ui::segmented_tipped(
                    ui,
                    style_w,
                    SEG_CELL_H,
                    LineStyle::ALL.len(),
                    current,
                    |_| true,
                    |i| LineStyle::ALL[i].label(),
                    |p, i, rect, on| {
                        specimen::paint_line_style_cell(p, rect, LineStyle::ALL[i], on)
                    },
                ) && LineStyle::ALL[i] != d.style
                {
                    let mut d = d;
                    d.style = LineStyle::ALL[i];
                    self.apply_char_attrs(subject, vec![decoration_attr(kind, Some(d))]);
                }
                if !skips {
                    return;
                }
                if let Some(i) = ui::segmented_tipped(
                    ui,
                    SKIP_TRACK_W,
                    SEG_CELL_H,
                    2,
                    usize::from(d.skip_ink),
                    |_| true,
                    |i| ["Crosses the letters", "Skip-ink"][i],
                    |p, i, rect, on| specimen::paint_skip_cell(p, rect, i == 1, on),
                ) && (i == 1) != d.skip_ink
                {
                    let mut d = d;
                    d.skip_ink = i == 1;
                    self.apply_char_attrs(subject, vec![decoration_attr(kind, Some(d))]);
                }
            });
            if let Some(side) = DecorationSide::of(kind) {
                self.char_color_row(ui, subject, CharSlot::Decoration(side));
            }
        });
        self.reset_marked(hit, &mark);
    }

    /// The decoration's colour: a swatch, its hex, its opacity, and a reset.
    ///
    /// Absence means the text's own colour ([`TypeSubject::text_color`]).
    ///
    /// The hex is buffered like the paint rows' (half of `9184D9` is a legal colour,
    /// so per-keystroke parsing would leave several undo steps); the opacity goes
    /// through the drag valve. The swatch opens the picker through a `PaintSlot` of
    /// its own ([`crate::panels::paint::PaintSlot::TextDecoration`]).
    pub(super) fn char_color_row(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        slot: CharSlot,
    ) {
        let kind = slot.kind();
        let own = match slot {
            CharSlot::Color => attr!(subject, Color, Color),
            CharSlot::Decoration(side) => decoration_of(subject, side.kind()).and_then(|d| d.color),
        };
        let targeted = self
            .doc_now
            .picker
            .as_ref()
            .is_some_and(|p| p.node == subject.id && p.slot == slot.paint_slot());
        let shown = own.unwrap_or_else(|| subject.text_color());
        let ramp = own.is_none().then(|| subject.text_ramp()).flatten();
        // Runs of different colours: the swatch says so, and a typed colour equal to
        // the first run's still writes, as it makes the others that colour.
        let mixed = slot == CharSlot::Color && subject.mixed(kind);
        // Committed at once.
        let mut now: Option<Option<Color>> = None;
        // Valved: a scrub is one undo step.
        let mut opacity: Option<(egui::Response, f64)> = None;
        let mut open = false;
        let anchor = ui.cursor().min;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL_GAP;
            ui::field_row_active(
                ui,
                egui::vec2(MENU_INNER - CELL - COL_GAP, CELL),
                targeted,
                |ui| {
                    ui.spacing_mut().item_spacing.x = ui::COLOUR_CHIP_GAP;
                    if ui::swatch(
                        ui,
                        ui::COLOUR_CHIP,
                        theme::color::field(),
                        match &ramp {
                            _ if mixed => ui::Swatch::Mixed,
                            Some(stops) => ui::Swatch::Ramp(stops),
                            None => ui::Swatch::Solid(ui::color_to_egui(shown)),
                        },
                    )
                    .on_hover_text(slot.swatch_tooltip(own.is_some(), ramp.is_some()))
                    .clicked()
                    {
                        open = true;
                    }
                    // Over *Mixed* the word, as the paint rows show it, so a click
                    // through the field parses nothing and writes nothing.
                    let mut text = match &self.char_hex {
                        Some((s, buf)) if *s == slot => buf.clone(),
                        _ if mixed => ui::MIXED_WORD.to_string(),
                        _ => ui::hex_of(shown),
                    };
                    let resp = ui::hex_edit(ui, ui::HEX_FIELD_W, CELL, &mut text);
                    ui::select_all_on_focus(ui, &resp, &text);
                    if resp.gained_focus() || resp.changed() {
                        self.char_hex = Some((slot, text.clone()));
                    }
                    // `Escape` drops the buffer and writes nothing: the clear is outside
                    // the guard, the write inside.
                    if resp.lost_focus() {
                        self.char_hex = None;
                        if ui::defocus_commits(&resp) {
                            // A typed alpha sets the opacity; a colour without one keeps it.
                            // Compared as bytes, so a click through the field writes nothing.
                            match crate::colour_text::parse(&text) {
                                Some(_) if !mixed && crate::colour_text::matches(&text, shown) => {}
                                Some(t) => {
                                    let c = t.color(shown.components[3]);
                                    self.remember_colour(c);
                                    now = Some(Some(c));
                                }
                                None => {
                                    if let Some(why) = crate::colour_text::refusal(&text) {
                                        self.session.info(why);
                                    }
                                }
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut pct = f64::from(shown.components[3]) * 100.0;
                        let resp = ui::bare_drag_value(ui, &mut pct, |d| {
                            d.suffix("%")
                                .speed(ui::scrub(0.5))
                                .max_decimals(0)
                                .range(0.0..=100.0)
                        });
                        opacity = Some((resp, pct));
                    });
                },
            );
            // Live while there is anything to put back (`TypeSubject::ragged`).
            if reset_slot(ui, own.is_some() || subject.ragged(kind), slot.reset_tip()) {
                now = Some(None);
            }
        });
        if let Some(color) = now {
            if let Some(attr) = char_color_attr(subject, slot, color) {
                self.apply_char_colour(subject, attr);
            }
        } else if let Some((resp, pct)) = opacity
            // Only while the field is in use: an idle frame would build a transaction
            // from a stale snapshot whose `SetTextStyle` could undo another commit.
            //
            // valve-gate-not-a-commit: the commit is `char_valve`'s, on its own
            // engagement latch; this only decides whether to reach it.
            && (resp.dragged()
                || resp.drag_stopped()
                || resp.changed()
                || resp.lost_focus())
        {
            // Fading an inherited colour adopts it: the alpha lives in the slot's `color`.
            let faded = Some(shown.with_alpha((pct / 100.0) as f32));
            if let Some(attr) = char_color_attr(subject, slot, faded) {
                self.char_valve(&resp, subject, attr);
            }
        }
        // The picker needs a colour in the slot to point at.
        if open {
            if own.is_none()
                && let Some(attr) = char_color_attr(subject, slot, Some(shown))
            {
                self.apply_char_attrs(subject, vec![attr]);
            }
            self.open_picker(ui, subject.id, slot.paint_slot(), anchor);
        }
    }

    /// Word spacing and baseline shift, side by side.
    ///
    /// Baseline shift is signed and a draw offset: it moves the run without changing
    /// the line box.
    fn spacing_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let word = self.style_mark(
            subject.id,
            |s| s.word_spacing,
            |s, v| s.word_spacing = v,
            length_words,
        );
        let shift = self.style_mark(
            subject.id,
            |s| s.baseline_shift,
            |s, v| s.baseline_shift = v,
            length_words,
        );
        section(ui, Spec::Spacing, "Baseline & word spacing", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL_GAP;
                let half = (MENU_INNER - COL_GAP) / 2.0;
                self.length_char_field_marked(
                    ui,
                    subject,
                    egui::vec2(half, CELL),
                    CharAttrKind::WordSpacing,
                    Prefix::Icon(icon::ARROWS_IN_LINE_HORIZONTAL),
                    Bounds::TRACKING,
                    "Word spacing",
                    word.as_ref(),
                );
                self.length_char_field_marked(
                    ui,
                    subject,
                    egui::vec2(half, CELL),
                    CharAttrKind::BaselineShift,
                    Prefix::Icon(icon::TEXT_SUPERSCRIPT),
                    Bounds::SIGNED_TRACKING,
                    "Baseline shift",
                    shift.as_ref(),
                );
            });
        });
    }

    /// `opsz`, above the axis list and with a mode of its own. Auto writes no
    /// coordinate, so the shaper takes the font size; Manual pins a value.
    pub(super) fn optical_size_section(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        axes: &[FontAxis],
        coords: &[AxisSetting],
    ) {
        let Some(opsz) = axes.iter().find(|a| a.tag == OPSZ) else {
            return;
        };
        let auto = !coords.iter().any(|a| a.tag == OPSZ);
        // The one coordinate, absent for Auto; the Axes section marks the rest.
        let mark = self.style_mark(
            subject.id,
            |s| AxesOf {
                shown: opsz_of(&s.variations),
                whole: s.variations.clone(),
            },
            |s, v| s.variations = axes_reset(&s.variations, &v.whole, |t| t == OPSZ),
            |v| v.shown.map_or_else(|| "auto".to_owned(), mark_num),
        );
        let (_, hit) = section_marked(ui, Spec::OpticalSize, "Optical size", mark.as_ref(), |ui| {
            if let Some(i) = segmented(
                ui,
                MENU_INNER,
                SEG_CELL_H,
                2,
                usize::from(!auto),
                |p, i, rect, on| segment_label(p, rect, if i == 0 { "Auto" } else { "Manual" }, on),
            ) && (i == 0) != auto
            {
                let mut next: Vec<AxisSetting> =
                    coords.iter().copied().filter(|a| a.tag != OPSZ).collect();
                if i == 1 {
                    // `FontAxis::clamp`, not `f64::clamp`, which panics on reversed `fvar` ends.
                    next.push(AxisSetting::new(OPSZ, opsz.clamp(subject.font_size())));
                }
                self.apply_char_attrs(subject, vec![CharAttr::Variations(next)]);
                return;
            }
            if auto {
                return;
            }
            // No name and no reset: the section label names the axis and Auto is the reset.
            self.opsz_row(ui, subject, opsz, coords);
        });
        self.reset_marked(hit, &mark);
    }

    pub(super) fn language_section(&mut self, ui: &mut egui::Ui, subject: &TypeSubject) {
        let current = match subject.shown(CharAttrKind::Locale) {
            CharAttr::Locale(v) => v,
            _ => None,
        };
        // An unlisted tag (an imported `xml:lang`) shows as itself, not *None*.
        let label = match current.as_deref() {
            None => "None".to_string(),
            Some(tag) => LANGUAGES
                .iter()
                .find(|(t, _)| *t == tag)
                .map_or_else(|| tag.to_string(), |(_, name)| (*name).to_string()),
        };
        let mut pick: Option<Option<String>> = None;
        let mark = self.style_mark(
            subject.id,
            |s| s.locale.clone(),
            |s, v| s.locale = v,
            |v| match v.as_deref() {
                None => "None".to_owned(),
                Some(tag) => LANGUAGES
                    .iter()
                    .find(|(t, _)| *t == tag)
                    .map_or_else(|| tag.to_owned(), |(_, name)| (*name).to_owned()),
            },
        );
        let (_, hit) = section_marked(ui, Spec::Language, "Language", mark.as_ref(), |ui| {
            ui.scope(|ui| {
                // `CELL` whole: a combo strokes inside its own rect.
                ui::combo_height(ui);
                egui::ComboBox::from_id_salt("type-language")
                    .icon(ui::combo_chevron)
                    .width(MENU_INNER)
                    .selected_text(ui::glyph_and_text(icon::TRANSLATE, &label))
                    .show_ui(ui, |ui| {
                        ui::menu_rows(ui);
                        if ui.selectable_label(current.is_none(), "None").clicked() {
                            pick = Some(None);
                        }
                        for (tag, name) in LANGUAGES {
                            let on = current.as_deref() == Some(*tag);
                            if ui.selectable_label(on, *name).clicked() {
                                pick = Some(Some((*tag).to_string()));
                            }
                        }
                    });
            });
        });
        if hit {
            self.reset_marked(hit, &mark);
        } else if let Some(next) = pick {
            self.apply_char_attrs(subject, vec![CharAttr::Locale(next)]);
        }
    }

    /// Every `fvar` axis with a value of its own, minus the ones a dedicated
    /// control already drives, in a list that scrolls rather than growing the card.
    pub(super) fn axes_section(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        axes: &[FontAxis],
        coords: &[AxisSetting],
    ) {
        let listed: Vec<&FontAxis> = axes
            .iter()
            .filter(|a| a.tag != OPSZ && !AXES_DRIVEN_ELSEWHERE.contains(&a.tag) && !a.hidden)
            .collect();
        if listed.is_empty() {
            return;
        }
        // Not `opsz` (Optical size's) nor the axes the variant drives.
        let own = |t: Tag| t != OPSZ && !AXES_DRIVEN_ELSEWHERE.contains(&t);
        let mark = self.style_mark(
            subject.id,
            move |s| AxesOf {
                shown: s
                    .variations
                    .iter()
                    .copied()
                    .filter(|a| own(a.tag))
                    .collect::<Vec<_>>(),
                whole: s.variations.clone(),
            },
            move |s, v| s.variations = axes_reset(&s.variations, &v.whole, own),
            |v| match v.shown.len() {
                0 => "the font's defaults".to_owned(),
                1 => "1 axis set".to_owned(),
                n => format!("{n} axes set"),
            },
        );
        let (_, hit) = section_marked(ui, Spec::Axes, "Axes", mark.as_ref(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("type-axes")
                .max_height(LIST_MAX_H)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                    for axis in listed {
                        self.axis_row(ui, subject, axis, coords, MENU_INNER - LIST_GUTTER);
                    }
                });
        });
        self.reset_marked(hit, &mark);
    }

    /// The face's OpenType features as curated switches over a search field; a
    /// `cvXX` with more than one named value draws a [`feature_choice_row`] instead.
    ///
    /// The well-known tags (`tnum` first) sort to the top. The list leaves out the
    /// tags the shaper requires or applies per script, since a switch for them only
    /// mis-shapes text; [`REGISTRY`] carries the verdict per tag and *Show all
    /// features* restores the rest. The search field is unconditional so the card's
    /// layout does not depend on the family.
    ///
    /// [`REGISTRY`]: super::opentype::REGISTRY
    pub(super) fn features_section(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        available: &[FaceFeature],
    ) {
        if available.is_empty() {
            return;
        }
        let fonts = self.session.shaped();
        // `set` resolves at the first run, so a disagreeing tag draws
        // `ui::switch_row_mixed` and a toggle writes into each run (`write_feature_tag`).
        let set = attr!(subject, Features, Features);
        let mut ordered: Vec<(Tag, FeatureLabel)> = available
            .iter()
            .map(|f| (f.tag, feature_label(f)))
            .collect();
        ordered.sort_by_key(|(tag, _)| (feature_rank(*tag), tag.to_string()));
        // A withheld feature the document sets is shown anyway: a state nobody can undo is a trap.
        let shown = |tag: &Tag, l: &FeatureLabel| l.offered || set.iter().any(|f| f.tag == *tag);
        // One writer for both kinds of row: two would make two `apply_char_attrs`
        // calls off one `set` clone, dropping the first.
        let mut written: Option<(Tag, u16)> = None;
        let mark = self.style_mark(
            subject.id,
            |s| s.features.clone(),
            |s, v| s.features = v,
            |v| match v.len() {
                0 => "none set".to_owned(),
                1 => "1 feature set".to_owned(),
                n => format!("{n} features set"),
            },
        );
        let (_, hit) = section_marked(ui, Spec::OpenType, "OpenType", mark.as_ref(), |ui| {
            ui::search_box(
                ui,
                egui::vec2(MENU_INNER, CELL),
                &mut self.feature_filter,
                "Search features",
                egui::Id::unique("type-feature-search"),
            );
            let needle = self.feature_filter.to_lowercase();
            // Written once: the row loop and the reveal's count must agree.
            let matches = |tag: &Tag, l: &FeatureLabel| {
                needle.is_empty()
                    || l.name.to_lowercase().contains(&needle)
                    || tag.to_string().contains(&needle)
            };
            // Exactly the rows *Show all features* would add: withheld, and matching.
            let hidden = ordered
                .iter()
                .filter(|(t, l)| !shown(t, l) && matches(t, l))
                .count();
            let listed = ordered
                .iter()
                .any(|(t, l)| (self.show_all_features || shown(t, l)) && matches(t, l));
            if !listed && !needle.is_empty() {
                ui::empty_note(ui, "No features match");
            }
            egui::ScrollArea::vertical()
                .id_salt("type-features")
                .max_height(LIST_MAX_H)
                .show(ui, |ui| {
                    ui.set_width(MENU_INNER - LIST_GUTTER);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (tag, label) in &ordered {
                        if !self.show_all_features && !shown(tag, label) {
                            continue;
                        }
                        if !matches(tag, label) {
                            continue;
                        }
                        let value = set.iter().find(|f| f.tag == *tag).map_or(0, |f| f.value);
                        let mixed = subject.feature_mixed(*tag);
                        if label.values.len() > 1 {
                            if let Some(v) = feature_choice_row(ui, *tag, label, value, mixed) {
                                written = Some((*tag, v));
                            }
                            continue;
                        }
                        let (row, slot) = ui::switch_row_sampled(
                            ui,
                            &label.name,
                            (!mixed).then_some(value > 0),
                            ui::SWITCH_ROW_H,
                            FEATURE_SAMPLE_W,
                        );
                        specimen::Memory::drew(
                            ui.ctx(),
                            Spec::Feature(*tag),
                            row.rect,
                            ui.clip_rect(),
                        );
                        feature_row_sample(ui, slot, subject, *tag, &label.name, fonts);
                        // A mixed row has no position, so the tooltip says what a click does.
                        let row = if mixed {
                            row.on_hover_text(format!(
                                "{}\n\nMixed — some of the selection has this on. \
                                 Click to turn it on for all of it",
                                label.hover.as_str()
                            ))
                        } else {
                            row.on_hover_text(label.hover.as_str())
                        };
                        if row.clicked() {
                            // An explicit `0`, not a removal: absent means the font's default.
                            // A mixed row turns the feature on.
                            written = Some((*tag, if mixed { 1 } else { u16::from(value == 0) }));
                        }
                    }
                });
            // Under the list, not beside the search, so it does not read as a filter.
            if let Some(text) = features_reveal(self.show_all_features, hidden)
                && reveal_link(ui, text)
                    .on_hover_text(
                        "The rest are required, applied per script by the shaper, or belong to \
                         vertical writing — switching one by hand mis-shapes text",
                    )
                    .clicked()
            {
                self.show_all_features = !self.show_all_features;
            }
        });
        if hit {
            self.reset_marked(hit, &mark);
        } else if let Some((tag, value)) = written {
            self.write_feature_tag(subject, tag, value);
        }
    }

    /// Set one OpenType tag across the selection, leaving every other tag in each
    /// run as it was.
    ///
    /// Over a selection each run keeps its own list
    /// (`EditorSession::style_selection_per_run`); over a whole node a write
    /// flattens the spans. The merge lives here because core knows nothing about
    /// OpenType.
    pub(super) fn write_feature_tag(&mut self, subject: &TypeSubject, tag: Tag, value: u16) {
        let merge = move |list: &[FeatureSetting]| {
            let mut next = list.to_vec();
            match next.iter_mut().find(|f| f.tag == tag) {
                Some(existing) => existing.value = value,
                None => next.push(FeatureSetting { tag, value }),
            }
            next
        };
        if subject.partial {
            if let Some(s) = self.doc_now.text.as_mut().filter(|s| s.id == subject.id) {
                s.editor
                    .style_selection_per_run(CharAttrKind::Features, |old| {
                        let CharAttr::Features(list) = old else {
                            return old.clone();
                        };
                        CharAttr::Features(merge(list))
                    });
            }
            self.preview_session();
            return;
        }
        let set = attr!(subject, Features, Features);
        self.apply_char_attrs(subject, vec![CharAttr::Features(merge(&set))]);
    }

    /// One row of the axis list: the axis's name and its value on one line, its
    /// slider under them, since the slider needs the whole width to be aimable.
    fn axis_row(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        axis: &FontAxis,
        coords: &[AxisSetting],
        width: f32,
    ) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = LABEL_GAP;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL_GAP;
                ui.allocate_ui_with_layout(
                    egui::vec2(width - AXIS_FIELD_W - CELL - COL_GAP * 2.0, CELL),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(axis.name.as_str())
                                    .size(ui::SMALL_PT)
                                    .color(theme::text::muted()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(match axis_sign_hint(axis.tag) {
                            Some(hint) => format!("{} ({}) — {hint}", axis.name, axis.tag),
                            None => format!("{} ({})", axis.name, axis.tag),
                        });
                    },
                );
                self.axis_field(ui, subject, axis, coords, AXIS_FIELD_W, true);
            });
            self.axis_slider(ui, subject, axis, coords, width, true);
        });
    }

    /// `opsz`'s slider and its readout on one line; the section's label names the axis.
    fn opsz_row(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        axis: &FontAxis,
        coords: &[AxisSetting],
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL_GAP;
            // `false`: an absent `opsz` coordinate is the Auto state.
            self.axis_slider(
                ui,
                subject,
                axis,
                coords,
                MENU_INNER - AXIS_FIELD_W - COL_GAP,
                false,
            );
            self.axis_field(ui, subject, axis, coords, AXIS_FIELD_W, false);
        });
    }

    /// The numeric field of one axis, and — when `resettable` — the 26×26 slot
    /// that puts it back to the font's own value.
    pub(super) fn axis_field(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        axis: &FontAxis,
        coords: &[AxisSetting],
        width: f32,
        resettable: bool,
    ) {
        let current = axis_value(axis, coords);
        let mut value = current;
        // The slider keeps its knob: it has nowhere to mean "mixed".
        let mixed = subject.mixed(CharAttrKind::Variations);
        let resp = value_field(
            ui,
            egui::vec2(width, CELL),
            Prefix::Text(axis_prefix(axis.tag)),
            &mut value,
            Scrub::fine(0.5, 1).range(axis.min..=axis.max),
            |d| mixed_text(d.custom_formatter(ui::number(1)), mixed),
        );
        if resettable
            && reset_slot(
                ui,
                current != axis.default || subject.ragged(CharAttrKind::Variations),
                ("Reset to the font's default", "Already the font's default"),
            )
        {
            self.write_axis(subject, axis, coords, current, axis.default, resettable);
            return;
        }
        // Valved: the prefix strip is a scrub, and `write_axis`'s `value == current`
        // guard cannot absorb it (`apply_char_attrs` sets no preview).
        self.axis_valve(&resp, subject, axis, coords, value, resettable);
    }

    pub(super) fn axis_slider(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        axis: &FontAxis,
        coords: &[AxisSetting],
        width: f32,
        clear_at_default: bool,
    ) {
        let current = axis_value(axis, coords);
        let mut value = current;
        let resp = ui::slider(ui, width, &mut value, axis.min..=axis.max);
        // An arrow step commits at once, the steps of one run one undo step, as the
        // picker's do: held in the valve until the focus left, a save or an undo in
        // between would miss it.
        if resp.changed() && resp.interact_pointer_pos().is_none() {
            let next = axis_coords_after(axis, coords, value, clear_at_default);
            self.apply_char_attrs_as(subject, vec![CharAttr::Variations(next)], Some("axis-keys"));
            return;
        }
        // Handed over every frame: `current` reads through the preview, so a
        // `value != current` guard would be false on the release frame. Engaged by
        // the press, not the focus: its keys commit above, so a click or drag of a
        // slider that already has the focus commits on release rather than when the
        // focus leaves. `dragged()` alone misses a still click, which jumps the knob.
        let next = axis_coords_after(axis, coords, value, clear_at_default);
        let engaged = resp.is_pointer_button_down_on() || resp.dragged();
        self.char_valve_engaged(&resp, Some(engaged), subject, CharAttr::Variations(next));
    }

    /// Write one axis coordinate, if it moved.
    ///
    /// The decision is [`axis_coords_after`]; [`Self::axis_valve`] valves it instead.
    fn write_axis(
        &mut self,
        subject: &TypeSubject,
        axis: &FontAxis,
        coords: &[AxisSetting],
        current: f64,
        value: f64,
        clear_at_default: bool,
    ) {
        if value == current {
            return;
        }
        let next = axis_coords_after(axis, coords, value, clear_at_default);
        self.apply_char_attrs(subject, vec![CharAttr::Variations(next)]);
    }

    /// The same write, routed through the drag valve: a preview while the control
    /// is held, one commit on release.
    ///
    /// `clear_at_default` means what it means in [`Self::write_axis`]: an absent
    /// coordinate differs from one equal to the font's value (for `opsz`, a
    /// different mode), and both controls must save the same file for the same number.
    fn axis_valve(
        &mut self,
        resp: &egui::Response,
        subject: &TypeSubject,
        axis: &FontAxis,
        coords: &[AxisSetting],
        value: f64,
        clear_at_default: bool,
    ) {
        let next = axis_coords_after(axis, coords, value, clear_at_default);
        self.char_valve(resp, subject, CharAttr::Variations(next));
    }
}
