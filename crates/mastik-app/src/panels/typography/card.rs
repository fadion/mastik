//! The Type card: the content, family, variant, size, line-height, letter-spacing
//! and alignment rows, and the typography popup's frame and pinned specimen.

use super::*;

impl MastikApp {
    /// The Type panel: family, variant and size, the two `Length` fields, and the
    /// alignment row with the popup's button on the end. In Motion mode every
    /// control in it says why it takes no key.
    pub(crate) fn inspector_type(&mut self, ui: &mut egui::Ui, subject: TypeSubject) {
        let why = self.refusal(super::inspector::TYPE_NOT_KEYABLE);
        ui::refusing(ui, why, |ui| self.type_card(ui, subject));
    }

    /// [`Self::inspector_type`]'s card.
    fn type_card(&mut self, ui: &mut egui::Ui, subject: TypeSubject) {
        // The button's rect reaches the popup so the dismiss test forgives the click
        // that opens it.
        let mut menu_button: Option<egui::Rect> = None;
        // Over several layers the card has no marks, *Content* row or popup: each is one layer's.
        let several = !subject.others.is_empty();
        let marks = match several {
            false => self.type_marks(subject.id),
            true => TypeMarks::default(),
        };
        // Over a session's selection a write is spans, which keep the style.
        let targets = subject.ids();
        let live = subject.partial;
        self.style_card_live(
            ui,
            super::Card::Type,
            StyleSlot::Text,
            &targets,
            None,
            live,
            |app, ui| {
                app.type_family_row(ui, &subject, marks.family.as_ref());
                let half = egui::vec2((ui.available_width() - GAP) / 2.0, ROW_H);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    app.type_variant_field(ui, &subject, half, marks.variant.as_ref());
                    let (_, hit) = app.type_size_field(ui, &subject, half, marks.size.as_ref());
                    app.reset_marked(hit, &marks.size);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    app.type_line_height_field(ui, &subject, half, marks.line_height.as_ref());
                    app.type_letter_spacing_field(
                        ui,
                        &subject,
                        half,
                        marks.letter_spacing.as_ref(),
                    );
                });
            },
            // No text style holds the content, paragraph or box, so they stay live.
            |app, ui| {
                if !several {
                    app.type_content_row(ui, &subject, &marks.content);
                }
                menu_button = app.type_alignment_row(ui, &subject, [&marks.align, &marks.valign]);
            },
        );
        self.type_menu_popup(ui, &subject, menu_button);
    }

    /// The *Content* row: the text itself, one line, and the door to binding it to
    /// a string variable.
    ///
    /// Unbound, `--` opens the variable list, `Enter` or a click away writes, `Escape`
    /// abandons. The write is the one edit the typing made (common head and tail
    /// kept), so spans over the rest are re-based. Read-only over several lines and
    /// while the canvas edits this layer. `mark` is [`Self::content_mark`]'s.
    pub(super) fn type_content_row(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        mark: &Option<OverrideMark>,
    ) {
        let id = subject.id;
        let key = super::binding::FieldKey::Content { id };
        let w = ui.available_width();
        let live = self.doc_now.text.as_ref().is_some_and(|s| s.id == id);
        if !live && self.bound_field_ui(ui, key, w, mark) {
            return;
        }
        let Some(mastik_core::NodeKind::Text {
            content,
            style,
            spans,
            para_spans,
            paragraph,
            ..
        }) = self.session.doc.get(id).map(|n| n.kind().clone())
        else {
            return;
        };
        let shown = match self.session.doc.resolved_kind(id).map(|k| k.into_owned()) {
            Some(mastik_core::NodeKind::Text { content, .. }) => content,
            _ => content.clone(),
        };
        let filled = crate::panels::variants::filled_layer(
            &self.session.doc,
            id,
            mastik_core::variant::PropKind::Text,
        );
        let read_only =
            live || filled.is_some() || self.field_var(key).is_some() || shown.contains('\n');
        let edit_id = egui::Id::unique(("type-content", id));
        let focused = ui.memory(|m| m.has_focus(edit_id));
        let mut text = match focused {
            true => ui
                .data(|d| d.get_temp::<String>(edit_id))
                .unwrap_or_else(|| shown.clone()),
            false => shown.replace(['\r', '\n'], " "),
        };
        let mut field = None;
        let mut reset_hit = false;
        let mut badge_menu = false;
        let row = field_row(ui, egui::vec2(w, ROW_H), |ui| {
            let over = ui.rect_contains_pointer(ui.max_rect());
            match mark {
                None => {
                    // Clicked for its right-click alone, and no tab stop.
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "the field's own key glyph, sensed without a tab stop; ui::label_act would add one"
                    )]
                    let badge = ui.add(
                        egui::Label::new(theme::icon_text(key.badge(), 14.0, theme::text::faint()))
                            .sense(egui::Sense::CLICK),
                    );
                    badge_menu = badge.secondary_clicked();
                }
                Some(m) => {
                    let glyph = if over {
                        icon::ARROW_COUNTER_CLOCKWISE
                    } else {
                        key.badge()
                    };
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "the field's key glyph turned ↺ under the pointer; its hover is the swapped glyph, not a ground"
                    )]
                    let badge = ui.add(
                        egui::Label::new(theme::icon_text(glyph, 14.0, theme::text::strong()))
                            .sense(egui::Sense::click()),
                    );
                    if !over {
                        crate::ui::override_dot(
                            ui.painter(),
                            badge.rect.right_top() + egui::vec2(1.5, 3.0),
                        );
                    }
                    badge_menu = badge.secondary_clicked();
                    reset_hit = badge.on_hover_text(&m.tip).clicked();
                }
            }
            let font = egui::FontId::proportional(ui::CONTROL_PT);
            let pad = ui::edit_frame(ui, &font, ROW_H - ui::FIELD_BORDER_H, 0.0);
            let out = ui
                .add_enabled_ui(!read_only, |ui| {
                    pad.add(
                        ui,
                        f32::INFINITY,
                        pad.single_line(&mut text).id(edit_id).font(font),
                    )
                })
                .inner;
            field = Some(out);
            ui.max_rect()
        });
        let Some(field) = field else { return };
        // The ↺ is the user's last act and wins over the field's own typing.
        if reset_hit {
            ui.data_mut(|d| d.remove::<String>(edit_id));
            self.reset_marked(true, mark);
            return;
        }
        // A disabled field reports no hover, so the reason and the right-click hang
        // off a sense of the row's own; over an editable field that sense, laid
        // after it, would take its click, so it hovers only.
        let sense = match read_only {
            true => egui::Sense::click(),
            false => egui::Sense::hover(),
        };
        let hover = ui.interact(row, edit_id.with("hover"), sense);
        if read_only {
            let why = match &filled {
                _ if live => "Being edited on the canvas",
                Some(why) => why.as_str(),
                None => "Text of several lines — edit it on the canvas",
            };
            let _ = hover.clone().on_hover_text(why);
        }
        if (hover.secondary_clicked() || field.secondary_clicked() || badge_menu)
            && let Some(at) = ui.input(|i| i.pointer.interact_pos())
        {
            self.vars.field_menu = Some((key, at, row));
        }
        if field.has_focus() {
            ui.data_mut(|d| d.insert_temp(edit_id, text.clone()));
            // `--` hands the text to the retype buffer, which binds.
            self.bind_typing(ui.ctx(), key, &text, field.rect);
            if text.starts_with("--") {
                self.vars.retype = Some(super::binding::Retype {
                    key,
                    text,
                    focus: true,
                });
            }
            return;
        }
        if ui::defocus_commits(&field) && text != shown && !text.starts_with("--") {
            let (old, new) = (content.as_bytes(), text.as_bytes());
            let mut head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
            while !content.is_char_boundary(head) || !text.is_char_boundary(head) {
                head -= 1;
            }
            let room = old.len().min(new.len()) - head;
            let mut tail = old
                .iter()
                .rev()
                .zip(new.iter().rev())
                .take(room)
                .take_while(|(a, b)| a == b)
                .count();
            while !content.is_char_boundary(old.len() - tail)
                || !text.is_char_boundary(new.len() - tail)
            {
                tail -= 1;
            }
            let removed = old.len() - head - tail;
            let inserted = new.len() - head - tail;
            self.session.name_step("Edit text", icon::TEXT_T);
            self.commit_edit(Transaction(vec![Operation::SetText {
                id,
                content: text,
                spans: spans.edited(head, removed, inserted, &style),
                para_spans: para_spans.edited(head, removed, inserted, &paragraph),
            }]));
        }
        if field.lost_focus() {
            ui.data_mut(|d| d.remove::<String>(edit_id));
        }
    }

    // --- main panel -------------------------------------------------------

    /// The family dropdown — virtualized, with every row set in its own face (§9.2).
    ///
    /// Only the rows in view are built (the catalog is ~1900 families), which is why
    /// [`FAMILY_ROW_H`] is a constant. Drawing a row asks for that family's regular
    /// face, so scrolling prefetches what picking needs.
    pub(super) fn type_family_row(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        mark: Option<&OverrideMark>,
    ) {
        // Bound, the row is the chip, unless a session's selection is what it edits.
        let key = super::binding::FieldKey::Family { id: subject.id };
        // Over several layers the row is the picker whatever is bound.
        let several = !subject.others.is_empty();
        if !subject.partial
            && !several
            && let Some(var) = self.field_var(key)
        {
            let w = ui.available_width();
            if self.number_chip(ui, key, var, w, mark)
                && let Some(m) = mark
            {
                self.commit_reset(m.tx.clone());
            }
            return;
        }
        let shown = attr!(subject, Family, Family);
        let mixed = subject.mixed(CharAttrKind::Family);
        let current = shown.clone();
        // A family still downloading gets an ellipsis; one that can never be had
        // wears its glyph in `warn()`.
        let status = (!mixed).then(|| self.fonts.family_status(&shown));
        let label = if mixed {
            "Mixed".to_string()
        } else if self.fonts.is_loading(&shown) {
            format!("{shown}…")
        } else {
            shown
        };
        let missing = status == Some(crate::fonts::FamilyStatus::Missing);
        let head = family_face(&label, missing);
        let mut chosen: Option<String> = None;
        let mut reset = false;
        let mut menu_at: Option<(egui::Pos2, egui::Rect)> = None;
        let width = ui.available_width();
        // A combo paints exactly `interact_size.y`; the `scope` keeps that off the fields below.
        ui.scope(|ui| {
            ui::combo_height(ui);
            let combo = egui::ComboBox::from_id_salt("font-family")
                .icon(ui::combo_chevron)
                .width(width)
                // The popup holds a search field, so a click inside must not dismiss it.
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .height(FAMILY_POPUP_H)
                .selected_text(head)
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    if let Some(m) = mark
                        && super::overrides::menu_reset_row(ui, m)
                    {
                        reset = true;
                        ui.close();
                    }
                    chosen = self.family_list(ui, &current);
                })
                .response;
            if mark.is_some() {
                super::overrides::combo_dot(ui.painter(), combo.rect);
            }
            // The door to a binding is the field menu (a picker takes no `--`).
            if combo.secondary_clicked()
                && !subject.partial
                && !several
                && let Some(at) = combo.interact_pointer_pos()
            {
                menu_at = Some((at, combo.rect));
            }
            // The tooltip must hang off the combo's response; the `ui.scope`'s never fires.
            if missing {
                combo.on_hover_text(missing_font_tip(FALLBACK_DRAWN));
            }
        });
        if let Some((at, rect)) = menu_at
            && self
                .session
                .doc
                .get(subject.id)
                .is_some_and(|n| n.styles().text.is_none())
        {
            self.vars.field_menu = Some((key, at, rect));
        }
        if reset && let Some(m) = mark {
            self.commit_reset(m.tx.clone());
            return;
        }
        if let Some(family) = family_actually_changed(chosen, &current, mixed) {
            self.fonts.ensure_loaded(&family);
            // Axis and feature tags mean something different in the next typeface.
            self.apply_char_attrs(
                subject,
                vec![
                    CharAttr::Family(family),
                    CharAttr::Variations(Vec::new()),
                    CharAttr::Features(Vec::new()),
                ],
            );
        }
    }

    /// The variant dropdown: the family's named instances, or its faces, plus an
    /// inert `Custom` row when the settings match no variant — classified from the
    /// values, so a hand-tuned axis cannot leave the field claiming "Bold".
    fn type_variant_field(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        size: egui::Vec2,
        mark: Option<&OverrideMark>,
    ) {
        // Bound, the field is the weight's chip; picking a face would detach it.
        let key = self.type_key(subject, mastik_core::variable::TEXT_WEIGHT);
        if self.type_bound(key) {
            self.type_bound_ui(ui, key, size.x, mark);
            return;
        }
        let family = attr!(subject, Family, Family);
        let variants = text::family_variants(&family);
        let weight = attr!(subject, Weight, Weight);
        let italic = attr!(subject, Italic, Italic);
        let coords = attr!(subject, Variations, Variations);
        let current = variants
            .iter()
            .position(|v| matches_variant(v, weight, italic, &coords));
        // Over several layers a layer on another face makes the field *Mixed*.
        let faces_differ = faces_disagree(&variants, subject);
        let current = current.filter(|_| !faces_differ);
        let label = if faces_differ
            || subject.mixed(CharAttrKind::Weight)
            || subject.mixed(CharAttrKind::Italic)
        {
            "Mixed".to_string()
        } else {
            match current {
                Some(i) => variants[i].name.clone(),
                None => "Custom".to_string(),
            }
        };
        // A family with one face, or families that disagree across layers, fall
        // back to the bold/italic pair.
        if variants.len() < 2 || subject.mixed(CharAttrKind::Family) {
            self.type_weight_toggles(ui, subject, size);
            return;
        }
        let mut pick: Option<usize> = None;
        let mut reset = false;
        let mut menu_at = None;
        ui.scope(|ui| {
            // The combo paints its border inside its rect, so its height is `size.y` whole.
            ui.spacing_mut().interact_size.y = size.y;
            ui.spacing_mut().button_padding.y = 0.0;
            let face = egui::ComboBox::from_id_salt("font-variant")
                .icon(ui::combo_chevron)
                .width(size.x)
                .selected_text(ui::glyph_and_text(icon::STROKE_WEIGHT, &label))
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    if let Some(m) = mark {
                        reset = super::overrides::menu_reset_row(ui, m);
                    }
                    for (i, v) in variants.iter().enumerate() {
                        if ui.selectable_label(current == Some(i), &v.name).clicked() {
                            pick = Some(i);
                        }
                    }
                    // Inert: a readout of "none of the above", not a choice.
                    if current.is_none() && !faces_differ {
                        ui::disable_unless(ui, false, |ui| ui.selectable_label(false, "Custom"));
                    }
                })
                .response;
            if mark.is_some() {
                super::overrides::combo_dot(ui.painter(), face.rect);
            }
            // The door to a binding is the field menu (a picker takes no `--`).
            if let Some(key) = key
                && face.secondary_clicked()
                && let Some(at) = face.interact_pointer_pos()
            {
                menu_at = Some((key, at, face.rect));
            }
        });
        if let Some(menu) = menu_at {
            self.vars.field_menu = Some(menu);
        }
        if reset && let Some(m) = mark {
            self.commit_reset(m.tx.clone());
            return;
        }
        if let Some(i) = pick {
            self.apply_variant(subject, &variants[i]);
        }
    }

    /// Variant `v` picked over `subject`: its weight, slope and axes, each
    /// layer's own other axes kept.
    pub(super) fn apply_variant(&mut self, subject: &TypeSubject, v: &text::FontVariant) {
        // So the first layer's hand-set axes do not land on the rest.
        self.apply_char_attrs_each(subject, |m| {
            variant_attrs(v, &attr!(m, Variations, Variations))
        });
    }

    /// *Bold* (`bold`) or *Italic* over `subject`, as `Ctrl+B`/`Ctrl+I` and the
    /// panel's two toggles do it: the family's own face in that direction
    /// (`text::bold_step`, `text::italic_step`), or a status line saying it has none.
    ///
    /// Each layer steps from its own weight and slope, the on/off decision shared.
    /// Over a range whose other attribute is ragged only the toggled one is
    /// written, so Italic never flattens the weights and Bold never the slopes.
    pub(crate) fn toggle_face(&mut self, subject: &TypeSubject, bold: bool) {
        let family = attr!(subject, Family, Family);
        let weight = attr!(subject, Weight, Weight);
        let italic = attr!(subject, Italic, Italic);
        // Over several families one family's faces would land on the others' layers,
        // so mixed is the bare weight or flag, as for a family core does not know.
        let offer = match subject.mixed(CharAttrKind::Family) {
            true => text::FaceOffer::default(),
            false => text::FaceOffer::of(&family),
        };
        let mixed_weight = subject.mixed(CharAttrKind::Weight);
        let mixed_italic = subject.mixed(CharAttrKind::Italic);
        let step = |weight, italic| match bold {
            true => text::bold_step(&offer, weight, italic, mixed_weight),
            false => text::italic_step(&offer, weight, italic, mixed_italic),
        };
        match step(weight, italic) {
            Some(_) => self.apply_char_attrs_each(subject, |m| {
                let Some(v) = step(attr!(m, Weight, Weight), attr!(m, Italic, Italic)) else {
                    return Vec::new();
                };
                match bold {
                    true if m.ragged(CharAttrKind::Italic) => vec![CharAttr::Weight(v.weight)],
                    false if m.ragged(CharAttrKind::Weight) => vec![CharAttr::Italic(v.italic)],
                    _ => variant_attrs(&v, &attr!(m, Variations, Variations)),
                }
            }),
            None => self.session.info(match bold {
                true if weight >= text::BOLD_FROM && !mixed_weight => {
                    format!("{family} has nothing lighter")
                }
                true => format!("{family} has no bold"),
                false => format!("{family} has no italic"),
            }),
        }
    }

    /// The bold/italic pair, for a family that offers no variant list.
    ///
    /// Each button carries an instance's override mark on its own value (weight on
    /// Bold, slant on Italic), and a click on a marked one is its reset
    /// (`ui::field_button_marked`).
    pub(super) fn type_weight_toggles(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        size: egui::Vec2,
    ) {
        let weight = attr!(subject, Weight, Weight);
        let italic = attr!(subject, Italic, Italic);
        let cell = (size.x - 2.0) / 2.0;
        let bold_mark = self.style_mark(
            subject.id,
            |s| s.weight,
            |s, v| s.weight = v,
            |w| w.to_string(),
        );
        let italic_mark = self.style_mark(
            subject.id,
            |s| s.italic,
            |s, v| s.italic = v,
            |i| match i {
                true => "italic".to_owned(),
                false => "upright".to_owned(),
            },
        );
        // One layer's override marks cannot speak for several.
        let (bold_mark, italic_mark) = match subject.others.is_empty() {
            true => (bold_mark, italic_mark),
            false => (None, None),
        };
        let side = egui::Vec2::splat(cell.min(size.y));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let bold_on = bold_lit(weight, subject.mixed(CharAttrKind::Weight));
            let (resp, reset) = ui::field_button_marked(
                ui,
                icon::TEXT_BOLD,
                side,
                ui::FieldButton::on_if(bold_on),
                bold_mark.as_ref().map(OverrideMark::field),
            );
            if reset {
                self.reset_marked(true, &bold_mark);
            } else if tip_unless_marked(resp, &bold_mark, "Bold").clicked() {
                self.toggle_face(subject, true);
            }
            let italic_on = italic && !subject.mixed(CharAttrKind::Italic);
            let (resp, reset) = ui::field_button_marked(
                ui,
                icon::TEXT_ITALIC,
                side,
                ui::FieldButton::on_if(italic_on),
                italic_mark.as_ref().map(OverrideMark::field),
            );
            if reset {
                self.reset_marked(true, &italic_mark);
            } else if tip_unless_marked(resp, &italic_mark, "Italic").clicked() {
                self.toggle_face(subject, false);
            }
        });
    }

    /// The binding key of `subject`'s type number `slot` (`variable::TextVars`),
    /// where one binds: one layer's default, not a session's selection or
    /// paragraphs, and a character number not under a text style, which holds
    /// plain values.
    pub(super) fn type_key(
        &self,
        subject: &TypeSubject,
        slot: usize,
    ) -> Option<super::binding::FieldKey> {
        let styled = self
            .session
            .doc
            .get(subject.id)
            .is_some_and(|n| n.styles().text.is_some());
        let refused = styled && mastik_core::variable::TEXT_STYLED.contains(&slot);
        // The paragraph spacing's scope is the session's paragraphs, a caret's too.
        let partial = match slot {
            mastik_core::variable::TEXT_PARAGRAPH_SPACING => subject.para_partial,
            _ => subject.partial,
        };
        (!partial && subject.others.is_empty() && !refused).then_some(
            super::binding::FieldKey::Type {
                id: subject.id,
                slot,
            },
        )
    }

    /// Whether `key`'s field draws its bound face: bound, or its chip typed over
    /// (a typed field only — the weight is picked).
    pub(super) fn type_bound(&self, key: Option<super::binding::FieldKey>) -> bool {
        key.is_some_and(|k| self.typed_over(k) || self.field_var(k).is_some())
    }

    fn typed_over(&self, key: super::binding::FieldKey) -> bool {
        key.typed() && self.vars.retype.as_ref().is_some_and(|r| r.key == key)
    }

    /// A type number's bound face in a field `w` wide — the buffer a key on its
    /// chip began, else the chip — `true` when it drew one and the plain field is
    /// not drawn. `mark` is the field's override mark, whose ↺ resets.
    pub(super) fn type_bound_ui(
        &mut self,
        ui: &mut egui::Ui,
        key: Option<super::binding::FieldKey>,
        w: f32,
        mark: Option<&OverrideMark>,
    ) -> bool {
        let Some(key) = key else { return false };
        if self.typed_over(key)
            && let Some(rt) = self.vars.retype.clone()
        {
            self.number_retype(ui, key, rt, w);
            return true;
        }
        let Some(var) = self.field_var(key) else {
            return false;
        };
        if self.number_chip(ui, key, var, w, mark)
            && let Some(m) = mark
        {
            self.commit_reset(m.tx.clone());
        }
        true
    }

    /// Size: `T` prefix, px only, no unit toggle (a size in ems would be relative
    /// to itself).
    ///
    /// Returns the field's own `Response` so a test can find its rect; the second
    /// value is whether the instance override mark's ↺ was clicked.
    pub(super) fn type_size_field(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        size: egui::Vec2,
        mark: Option<&OverrideMark>,
    ) -> (egui::Response, bool) {
        let key = self.type_key(subject, mastik_core::variable::TEXT_SIZE);
        if self.type_bound(key) {
            let r = ui.scope(|ui| self.type_bound_ui(ui, key, size.x, mark));
            return (r.response, false);
        }
        let mut value = subject.font_size();
        let (resp, hit) = ui::value_field_marked(
            ui,
            size,
            Prefix::Icon(icon::TEXT_SIZE),
            mark.map(OverrideMark::field),
            &mut value,
            Scrub::whole(0.5).range(MIN_FONT_SIZE..=MAX_FONT_SIZE),
            |d| {
                let d = d.custom_formatter(ui::number(2));
                mixed_text(d, subject.mixed(CharAttrKind::Size))
            },
        );
        self.char_valve(&resp, subject, CharAttr::Size(value));
        if let Some(key) = key {
            self.field_doors(ui, key, &resp);
        }
        (resp, hit)
    }

    /// Line height: `Auto`, a percentage of the font size, or absolute px.
    ///
    /// Three states on one field, cycled by the unit suffix. Auto is the font's own
    /// line height (CSS `normal`).
    pub(super) fn type_line_height_field(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        size: egui::Vec2,
        mark: Option<&OverrideMark>,
    ) {
        let key = self.type_key(subject, mastik_core::variable::TEXT_LINE_HEIGHT);
        if self.type_bound(key) {
            self.type_bound_ui(ui, key, size.x, mark);
            return;
        }
        let current = match subject.shown(CharAttrKind::LineHeight) {
            CharAttr::LineHeight(v) => v,
            _ => None,
        };
        let mixed = subject.line_height_mixed();
        let font_size = subject.font_size();
        let (unit_label, tooltip) = match current {
            // A number typed over layers that disagree is px for them all.
            _ if mixed => (
                "px",
                "Mixed — a number typed sets every layer in px; click to move each to the first layer's next unit",
            ),
            None => ("auto", "The font's own line height — click for %"),
            Some(Length::Em(_)) => ("%", "Percent of the font size — click for px"),
            Some(Length::Px(_)) => ("px", "Absolute — click for auto"),
        };
        let suffix = Some(Suffix {
            text: unit_label,
            clickable: true,
            tooltip,
        });
        // In Auto the digits show what Auto is worth in px; only a node with nothing
        // laid out falls back to the word "Auto".
        let resolved = subject.line_height;
        let (mut shown, scrub, typed) = match current {
            _ if mixed => (
                resolved.unwrap_or(0.0),
                Scrub::whole(0.5).range(Bounds::LINE_HEIGHT.px(font_size)),
                expr::Unit::Px,
            ),
            // Auto cannot be typed into: a zero-width scrub range, and the write
            // below is gated on `current` being `Some`.
            None => (
                resolved.unwrap_or(0.0),
                Scrub::whole(1.0).range(0.0..=0.0),
                expr::Unit::Px,
            ),
            Some(Length::Em(m)) => (
                m * 100.0,
                Scrub::whole(0.5).range(Bounds::LINE_HEIGHT.pct),
                expr::Unit::Pct,
            ),
            Some(Length::Px(v)) => (
                v,
                Scrub::whole(0.5).range(Bounds::LINE_HEIGHT.px(font_size)),
                expr::Unit::Px,
            ),
        };
        let (resp, unit, hit) = ui::value_field_unit_marked(
            ui,
            size,
            Prefix::Icon(icon::ARROWS_VERTICAL),
            suffix,
            mark.map(OverrideMark::field),
            &mut shown,
            scrub,
            // Its own parser: px and % share one field, so the unit not shown is refused.
            |d| {
                let d = d
                    .custom_formatter(ui::number(2))
                    .custom_parser(move |t| expr::eval_in(t, typed));
                if mixed {
                    return d.custom_formatter(|_, _| "–".into());
                }
                // Nothing laid out to report, so the state is all there is to say.
                if current.is_none() && resolved.is_none() {
                    return d.custom_formatter(|_, _| "Auto".into());
                }
                d
            },
        );
        if let Some(key) = key {
            self.field_doors(ui, key, &resp);
        }
        // The valve below still runs: it owns the latch.
        if hit && let Some(m) = mark {
            self.commit_reset(m.tx.clone());
        }
        let unit_clicked = unit.is_some_and(|u| u.clicked());
        if unit_clicked {
            // The first layer's next state, and every layer into it from its own value.
            let like = next_line_height(current, font_size, resolved);
            self.apply_char_attrs_each(subject, |m| {
                let own = match m.shown(CharAttrKind::LineHeight) {
                    CharAttr::LineHeight(v) => v,
                    _ => None,
                };
                vec![CharAttr::LineHeight(line_height_as(
                    own,
                    m.font_size(),
                    m.line_height,
                    like,
                ))]
            });
            return;
        }
        let next = match current {
            _ if mixed => Some(Length::Px(shown)),
            Some(Length::Em(_)) => Some(Length::Em(shown / 100.0)),
            Some(Length::Px(_)) => Some(Length::Px(shown)),
            None => None,
        };
        let Some(next) = next else { return };
        // A Mixed field writes only once its number has moved, or a click in and out
        // would put the first layer's value on every other.
        if mixed {
            let key = resp.id.with("line-height-moved");
            if resp.changed() {
                ui.ctx().data_mut(|d| d.insert_temp(key, true));
            }
            if !ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false) {
                return;
            }
            if !(resp.dragged() || resp.has_focus()) {
                ui.ctx().data_mut(|d| d.insert_temp(key, false));
            }
        }
        self.char_valve(&resp, subject, CharAttr::LineHeight(Some(next)));
    }

    /// Letter spacing: `%` by default, with a `px` alternative.
    ///
    /// `%` is the default because tracking has to scale with size: one style used
    /// at 12pt and 48pt wants the same proportional tracking.
    pub(super) fn type_letter_spacing_field(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        size: egui::Vec2,
        mark: Option<&OverrideMark>,
    ) {
        self.length_char_field_marked(
            ui,
            subject,
            size,
            CharAttrKind::LetterSpacing,
            Prefix::Icon(icon::ARROWS_HORIZONTAL),
            Bounds::TRACKING,
            "Letter spacing",
            mark,
        );
    }

    /// Horizontal and vertical alignment, and the button that opens the popup.
    ///
    /// Both alignments live here and nowhere else; they are daily controls.
    ///
    /// Returns the popup button's rect, which [`Self::type_menu_popup`] needs.
    pub(super) fn type_alignment_row(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        marks: [&Option<OverrideMark>; 2],
    ) -> Option<egui::Rect> {
        let [align_mark, valign_mark] = marks;
        // The row sits on the column grid of the fields above it, not on its own module.
        let full = ui.available_width();
        let horizontal_w = (full - GAP) / 2.0;
        // The remainder puts the popup button's right edge on the margin.
        let vertical_w = full - horizontal_w - ROW_H - GAP * 2.0;
        let gap = GAP;
        let mut button = None;
        // Over several layers a track lights only the cell they all agree on, and
        // with no popup the tracks take the button's room.
        let members: Vec<&TypeSubject> = std::iter::once(subject).chain(&subject.others).collect();
        let several = members.len() > 1;
        let vertical_w = if several {
            full - horizontal_w - GAP
        } else {
            vertical_w
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let align = subject.paragraph.align;
            let align_cell = match members.iter().all(|m| m.paragraph.align == align) {
                true => align.cell(),
                false => TextAlign::OFFERED.len(),
            };
            let (pick, reset) = ui::segmented_marked(
                ui,
                horizontal_w,
                SEG_CELL_H,
                4,
                align_cell,
                |_| true,
                |_| "",
                align_mark.as_ref().map(OverrideMark::field),
                |p, i, rect, on| {
                    segment_glyph(p, rect, ALIGN_GLYPHS[i], on);
                },
            );
            self.reset_marked(reset, align_mark);
            if several && let Some(i) = pick {
                let to = TextAlign::OFFERED[i];
                let ops: Vec<Operation> = members
                    .iter()
                    .filter(|m| m.paragraph.align != to)
                    .map(|m| Operation::SetParagraphStyle {
                        id: m.id,
                        paragraph: ParagraphStyle {
                            align: to,
                            ..m.paragraph.clone()
                        },
                        spans: None,
                    })
                    .collect();
                if !ops.is_empty() {
                    self.session.name_step("Text align", icon::TEXT_ALIGN_LEFT);
                    self.commit_edit(Transaction(ops));
                }
            } else if let Some(i) = pick
                && TextAlign::OFFERED[i] != align
            {
                let mut next = subject.paragraph.clone();
                next.align = TextAlign::OFFERED[i];
                self.session.name_step("Text align", icon::TEXT_ALIGN_LEFT);
                self.commit_paragraph(subject.id, next);
            }
            let valign = subject.block.vertical_align;
            let current = match members.iter().all(|m| m.block.vertical_align == valign) {
                true => VerticalAlign::ALL
                    .iter()
                    .position(|v| *v == valign)
                    .unwrap_or(0),
                false => VerticalAlign::ALL.len(),
            };
            let enabled = members.iter().all(|m| m.sizing.height_is_authored());
            let resp = ui.scope(|ui| {
                // An auto-height box is as tall as its text: no free space to align in.
                if !enabled {
                    ui.disable();
                }
                let (pick, reset) = ui::segmented_marked(
                    ui,
                    vertical_w,
                    SEG_CELL_H,
                    3,
                    current,
                    |_| true,
                    |_| "",
                    valign_mark.as_ref().map(OverrideMark::field),
                    |p, i, rect, on| {
                        segment_glyph(p, rect, VALIGN_GLYPHS[i], on);
                    },
                );
                self.reset_marked(reset, valign_mark);
                if several && let Some(i) = pick {
                    let to = VerticalAlign::ALL[i];
                    let ops: Vec<Operation> = members
                        .iter()
                        .filter(|m| m.block.vertical_align != to)
                        .map(|m| Operation::SetBlockStyle {
                            id: m.id,
                            block: BlockStyle {
                                vertical_align: to,
                                ..m.block
                            },
                        })
                        .collect();
                    if !ops.is_empty() {
                        self.session
                            .name_step("Vertical align", icon::ALIGN_CENTER_VERTICAL);
                        self.commit_edit(Transaction(ops));
                    }
                } else if let Some(i) = pick
                    && VerticalAlign::ALL[i] != valign
                {
                    let next = BlockStyle {
                        vertical_align: VerticalAlign::ALL[i],
                        ..subject.block
                    };
                    self.session
                        .name_step("Vertical align", icon::ALIGN_CENTER_VERTICAL);
                    self.commit_block(subject.id, next);
                }
            });
            // A `Ui::scope`'s response never reports a hover, hence a claimant of its own.
            if !enabled {
                ui.interact(
                    resp.response.rect,
                    ui.scope_id().with("dimmed-valign-row"),
                    egui::Sense::empty(),
                )
                .on_hover_text("Only a fixed-height box has room to align in");
            }
            if several {
                return;
            }
            let open = self.popovers.type_menu.is_some();
            let head = field_button(
                ui,
                icon::SLIDERS_HORIZONTAL,
                ROW_H,
                ui::FieldButton::on_if(open),
            )
            .on_hover_text("Typography options");
            if head.clicked() {
                self.popovers.type_menu = if open { None } else { Some(TypeTab::default()) };
            }
            button = Some(head.rect);
        });
        button
    }

    // --- the popup --------------------------------------------------------

    /// The three-tab overflow panel, an `Area` rather than inline rows so it does
    /// not push every panel below it down the page.
    ///
    /// `head` is the rect of the button that opens it, which the dismiss test needs.
    fn type_menu_popup(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        head: Option<egui::Rect>,
    ) {
        let Some(tab) = self.popovers.type_menu else {
            return;
        };
        // The popup goes with its button: a collapsed Type panel draws none.
        let Some(head) = head else {
            self.popovers.type_menu = None;
            return;
        };
        let ctx = ui.ctx().clone();
        let mut close = false;
        // On a styled layer, outside a selection and the style's own *Edit*, the
        // Character tab is read-only: its writes would detach the style.
        let char_locked = !subject.partial
            && self
                .session
                .doc
                .get(subject.id)
                .and_then(|n| n.styles().text)
                .is_some_and(|s| self.session.style_edit != Some(s));
        let anchor = MastikApp::popover_anchor(&ctx, head, MENU_W);
        // The combo lists inside this popup are their own `Area`s, so a click in one
        // misses `menu.contains_pointer()`.
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let screen = ctx.input(|i| i.content_rect());
        // The window less the chrome around the body; the border counts because a
        // `Frame`'s stroke grows its outer rect on both axes.
        let body_max_h = (screen.height()
            - ui::SCREEN_MARGIN * 2.0
            - crate::ui::MENU_BORDER * 2.0
            - ui::POPOVER_PAD * 2.0
            - TAB_STRIP_H
            - SECTION_GAP
            - specimen::ADDED_H)
            .max(0.0);
        let shown = specimen::Memory::begin(&ctx, subject, tab);
        // The specimen draws no picture: a font landing is all beside the
        // document that moves it.
        let fonts = self.session.shaped();
        let words = self
            .session
            .display_node(subject.id)
            .and_then(|n| TextRef::of(n.kind()).map(|t| t.content.to_owned()))
            .unwrap_or_default();
        let menu = egui::Area::new(egui::Id::unique("type-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain_to(screen.shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    ui.set_width(MENU_INNER);
                    ui.spacing_mut().item_spacing.y = SECTION_GAP;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = COL_GAP;
                        let track = MENU_INNER - ui::CLOSE_BUTTON_W - COL_GAP;
                        let current = TypeTab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
                        if let Some(i) =
                            segmented(ui, track, SEG_CELL_H, 3, current, |p, i, rect, on| {
                                segment_label(p, rect, TypeTab::ALL[i].label(), on)
                            })
                        {
                            self.popovers.type_menu = Some(TypeTab::ALL[i]);
                        }
                        if ui::close_button(ui).clicked() {
                            close = true;
                        }
                    });
                    // Pinned above the body, which scrolls under it.
                    Self::type_specimen(ui, subject, &words, shown, fonts);
                    // An explicit rect: a `ScrollArea` inside an `Area` sizes from the
                    // area's last-frame size, so the height would ratchet down per tab switch.
                    let body = egui::Rect::from_min_size(
                        ui.cursor().min,
                        egui::vec2(MENU_INNER, body_max_h),
                    );
                    let drawn = ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("type-menu-body")
                            .auto_shrink([true, true])
                            .show(ui, |ui| {
                                ui.set_width(MENU_INNER);
                                ui.spacing_mut().item_spacing.y = SECTION_GAP;
                                match tab {
                                    TypeTab::Character => {
                                        if char_locked {
                                            ui::note_line(
                                                ui,
                                                icon::LOCK_SIMPLE,
                                                theme::text::dim(),
                                                "From the style · Detach to edit",
                                                None,
                                            );
                                        }
                                        self.type_character_tab(ui, subject, char_locked);
                                    }
                                    TypeTab::Paragraph => self.type_paragraph_tab(ui, subject),
                                    TypeTab::Block => self.type_block_tab(ui, subject),
                                }
                            });
                    });
                    specimen::Memory::finish(&ctx, drawn.response.rect);
                });
            })
            .response;
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        let on_head = ctx.pointer_interact_pos().is_some_and(|p| head.contains(p));
        // The picker is an `egui::Window` at `Order::Middle`, neither the popup's rect
        // nor an overlay; asked by layer identity because `picker_ui` runs later.
        let on_picker = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.id == super::picker::layer_id());
        // Recorded every frame, never from inside a short-circuiting `&&`.
        let press_away = super::press_began_away(&ctx, menu.layer_id.id, menu.rect, head);
        if close
            || dismissed_by_click(ClickAway {
                // Primary only: a right-click cancels a gesture and must not close the popup.
                clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
                over_overlay,
                on_menu: menu.contains_pointer(),
                on_head,
                on_picker,
                // A drag, or a cancel waiting for its button to come up.
                in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
                press_away,
            })
        {
            self.popovers.type_menu = None;
        } else if ui::popover_escaped(&ctx) {
            // Closed after the body: its fields read the same press as given up.
            self.popovers.type_menu = None;
        } else {
            ui::keep_popover_escape(&ctx);
        }
    }

    /// The popover's pinned specimen of `spec`: set by the text engine into a
    /// texture redrawn only when what it shows changes, or for the Paragraph tab
    /// painted as bars. `fonts` moves when fonts land (`EditorSession::shaped`).
    fn type_specimen(
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        words: &str,
        spec: Spec,
        fonts: u64,
    ) {
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let plan = specimen::plan(spec, subject, words);
        let id = egui::Id::unique("type-specimen-tile");
        let mut marks = None;
        let image = plan.as_ref().map(|plan| {
            let key = specimen::plan_key(plan, ppp, fonts);
            let image = ui::tile_image(&ctx, id, key, || {
                let (rgba, m) = specimen::draw(plan, ppp);
                marks = Some(m);
                rgba
            });
            // The overlays are measured with the texture, so they share its key.
            let held = id.with("marks");
            marks = match marks.take() {
                Some(m) => {
                    ctx.data_mut(|d| d.insert_temp(held, (key, m.clone())));
                    Some(m)
                }
                None => ctx
                    .data(|d| d.get_temp::<(u64, specimen::Marks)>(held))
                    .filter(|(k, _)| *k == key)
                    .map(|(_, m)| m),
            };
            image
        });
        let tile = ui::preview_tile(ui, specimen::SIZE, image.as_ref(), egui::Sense::hover());
        let painter = ui.painter_at(tile.rect);
        match &plan {
            Some(plan) => {
                specimen::paint_overlays(&painter, tile.rect, plan, &marks.unwrap_or_default())
            }
            None => specimen::paint_bars(&painter, tile.rect, spec, subject),
        }
    }

    // --- writing ----------------------------------------------------------

    /// One `Length` character attribute as a field with a `%`/`px` suffix, with
    /// an instance's override mark.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn length_char_field_marked(
        &mut self,
        ui: &mut egui::Ui,
        subject: &TypeSubject,
        size: egui::Vec2,
        kind: CharAttrKind,
        prefix: Prefix,
        bounds: Bounds,
        tooltip: &str,
        mark: Option<&OverrideMark>,
    ) {
        // Letter spacing binds; word spacing and baseline shift do not.
        let key = match kind {
            CharAttrKind::LetterSpacing => {
                self.type_key(subject, mastik_core::variable::TEXT_LETTER_SPACING)
            }
            _ => None,
        };
        if self.type_bound(key) {
            self.type_bound_ui(ui, key, size.x, mark);
            return;
        }
        let pct_range = bounds.pct.clone();
        let current = match subject.shown(kind) {
            CharAttr::LetterSpacing(l) | CharAttr::WordSpacing(l) | CharAttr::BaselineShift(l) => l,
            _ => Length::ZERO,
        };
        let mixed = subject.mixed(kind);
        let font_size = subject.font_size();
        let (mut shown, scrub, typed) = match current {
            Length::Em(m) => (
                m * 100.0,
                Scrub::whole(0.5).range(pct_range),
                expr::Unit::Pct,
            ),
            Length::Px(v) => (
                v,
                Scrub::whole(0.5).range(bounds.px(font_size)),
                expr::Unit::Px,
            ),
        };
        let (resp, unit, hit) = ui::value_field_unit_marked(
            ui,
            size,
            prefix,
            Some(Suffix {
                text: current.unit().label(),
                clickable: true,
                tooltip: "Click to switch unit",
            }),
            mark.map(OverrideMark::field),
            &mut shown,
            scrub,
            // Its own parser: two units share one field, so the unit not shown is refused.
            |d| {
                let d = d
                    .custom_formatter(ui::number(2))
                    .custom_parser(move |t| expr::eval_in(t, typed));
                mixed_text(d, mixed)
            },
        );
        if let Some(key) = key {
            self.field_doors(ui, key, &resp);
        }
        // A marked field's tip names the main's value instead.
        let resp = match mark {
            None => resp.on_hover_text(tooltip),
            Some(m) => {
                if hit {
                    self.commit_reset(m.tx.clone());
                }
                resp
            }
        };
        if unit.is_some_and(|u| u.clicked()) {
            let to = current.unit().other();
            self.apply_char_attrs_each(subject, |m| {
                let own = char_length(&m.shown(kind)).unwrap_or(Length::ZERO);
                vec![length_attr(kind, own.in_unit(to, m.font_size()))]
            });
            return;
        }
        let next = match current {
            Length::Em(_) => Length::Em(shown / 100.0),
            Length::Px(_) => Length::Px(shown),
        };
        self.char_valve(&resp, subject, length_attr(kind, next));
    }
}
