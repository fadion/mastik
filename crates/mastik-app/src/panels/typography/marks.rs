//! The Type card's and popup's override marks: each field compared with the
//! main's, and the reset that puts the main's value back.

use super::*;

/// The Type card's override marks — `MastikApp::type_marks`.
#[derive(Default)]
pub(super) struct TypeMarks {
    pub(super) family: Option<OverrideMark>,
    pub(super) variant: Option<OverrideMark>,
    pub(super) size: Option<OverrideMark>,
    pub(super) line_height: Option<OverrideMark>,
    pub(super) letter_spacing: Option<OverrideMark>,
    pub(super) align: Option<OverrideMark>,
    pub(super) valign: Option<OverrideMark>,
    pub(super) content: Option<OverrideMark>,
}

/// A `Length` as a mark's tooltip names it: *120%*, *4*.
pub(super) fn length_words(l: &Length) -> String {
    match *l {
        Length::Em(m) => format!("{}%", mark_num(m * 100.0)),
        Length::Px(v) => mark_num(v),
    }
}

impl MastikApp {
    /// One text style field's override mark on text `id`, compared on the node's
    /// own style (the one `reset::overrides` compares), not a run's.
    pub(super) fn style_mark<V: PartialEq + Clone>(
        &self,
        id: NodeId,
        get: impl Fn(&TextStyle) -> V,
        put: impl Fn(&mut TextStyle, V),
        say: impl Fn(&V) -> String,
    ) -> Option<OverrideMark> {
        self.sub_mark(
            &[id],
            |op| match op {
                Operation::SetTextStyle { style, .. } => Some(style.clone()),
                _ => None,
            },
            |n| match n.kind() {
                mastik_core::NodeKind::Text { style, .. } => Some((**style).clone()),
                _ => None,
            },
            get,
            put,
            |id, style| Operation::SetTextStyle {
                id,
                style,
                spans: None,
            },
            say,
        )
    }

    /// The family's override mark on text `id`, comparing the binding with the
    /// literal: a bound family's literal is empty on both sides, so a copy bound
    /// apart from its main differs by its binding alone, and the reset writes the
    /// main's binding beside its literal.
    fn family_mark(&self, id: NodeId) -> Option<OverrideMark> {
        let doc = &self.session.doc;
        let resets = self.resets_of(id);
        let node = doc.get(id)?;
        let mastik_core::NodeKind::Text { style, .. } = node.kind() else {
            return None;
        };
        let theirs_family = resets.iter().find_map(|op| match op {
            Operation::SetTextStyle { style, .. } => Some(style.font_family.clone()),
            _ => None,
        });
        let theirs_var = resets.iter().find_map(|op| match op {
            Operation::SetTextVars { vars, .. } => Some(vars[1]),
            _ => None,
        });
        if theirs_family.is_none() && theirs_var.is_none() {
            return None;
        }
        let family = theirs_family.unwrap_or_else(|| style.font_family.clone());
        let var = theirs_var.unwrap_or(node.text_vars()[1]);
        if family == style.font_family && var == node.text_vars()[1] {
            return None;
        }
        let shown = match var {
            Some(v) => doc
                .variables()
                .get(v)
                .map_or_else(|| "a variable".to_owned(), |x| x.name.clone()),
            None => family.clone(),
        };
        let mut next = (**style).clone();
        next.font_family = family;
        let mut vars = node.text_vars();
        vars[1] = var;
        Some(OverrideMark {
            tip: format!("Reset to main · {shown}"),
            tx: Transaction(vec![
                Operation::SetTextStyle {
                    id,
                    style: next,
                    spans: None,
                },
                Operation::SetTextVars { id, vars },
            ]),
        })
    }

    /// A type number's override mark on text `id` — [`Self::family_mark`]'s rule
    /// for `variable::TextVars` slot `slot`: where the copy is bound apart from its
    /// main, a mark resetting the main's binding beside its literal; else
    /// `literal`, the field's own mark on the stored value.
    pub(super) fn binding_mark(
        &self,
        id: NodeId,
        slot: usize,
        literal: Option<OverrideMark>,
    ) -> Option<OverrideMark> {
        let doc = &self.session.doc;
        let resets = self.resets_of(id);
        let node = doc.get(id)?;
        let own = node.text_vars();
        let theirs = resets.iter().find_map(|op| match op {
            Operation::SetTextVars { vars, .. } => Some(vars[slot]),
            _ => None,
        });
        let Some(var) = theirs.filter(|v| *v != own[slot]) else {
            return literal;
        };
        // The main's literal for this slot alone, over the copy's own values.
        let mut main = node.kind().clone();
        for op in resets.iter() {
            if let mastik_core::NodeKind::Text {
                style, paragraph, ..
            } = &mut main
            {
                match op {
                    Operation::SetTextStyle { style: s, .. } => **style = s.clone(),
                    Operation::SetParagraphStyle { paragraph: p, .. } => *paragraph = p.clone(),
                    _ => {}
                }
            }
        }
        let mut kind = node.kind().clone();
        mastik_core::variable::copy_text_slot(slot, &main, &mut kind);
        let mastik_core::NodeKind::Text {
            style, paragraph, ..
        } = kind
        else {
            return literal;
        };
        let shown = match var {
            Some(v) => doc
                .variables()
                .get(v)
                .map_or_else(|| "a variable".to_owned(), |x| x.name.clone()),
            None => mastik_core::variable::text_slot_number(slot, &style, &paragraph)
                .map_or_else(|| "auto".to_owned(), mark_num),
        };
        let mut vars = own;
        vars[slot] = var;
        let write = match slot {
            mastik_core::variable::TEXT_PARAGRAPH_SPACING => Operation::SetParagraphStyle {
                id,
                paragraph,
                spans: None,
            },
            _ => Operation::SetTextStyle {
                id,
                style: *style,
                spans: None,
            },
        };
        Some(OverrideMark {
            tip: format!("Reset to main · {shown}"),
            tx: Transaction(vec![write, Operation::SetTextVars { id, vars }]),
        })
    }

    /// The *Content* row's override mark on text `id` — [`Self::family_mark`]'s
    /// binding-with-the-literal rule for the other half of `TextVars`. The reset is
    /// the main's `SetText` (its spans with it) and its content binding.
    fn content_mark(&self, id: NodeId) -> Option<OverrideMark> {
        let doc = &self.session.doc;
        let resets = self.resets_of(id);
        let node = doc.get(id)?;
        let mastik_core::NodeKind::Text { content, .. } = node.kind() else {
            return None;
        };
        let theirs_text = resets
            .iter()
            .find(|op| matches!(op, Operation::SetText { .. }))
            .cloned();
        let theirs_var = resets.iter().find_map(|op| match op {
            Operation::SetTextVars { vars, .. } => Some(vars[0]),
            _ => None,
        });
        let own_var = node.text_vars()[0];
        let var = theirs_var.unwrap_or(own_var);
        let text_differs = matches!(
            &theirs_text,
            Some(Operation::SetText { content: c, .. }) if c != content
        );
        if !text_differs && var == own_var {
            return None;
        }
        let shown = match (var, &theirs_text) {
            (Some(v), _) => doc
                .variables()
                .get(v)
                .map_or_else(|| "a variable".to_owned(), |x| x.name.clone()),
            (None, Some(Operation::SetText { content: c, .. })) => c.clone(),
            (None, _) => content.clone(),
        };
        let shown: String = match shown.chars().count() > 32 {
            true => shown.chars().take(31).chain(['…']).collect(),
            false => shown,
        };
        let mut tx = Vec::new();
        if let Some(op) = theirs_text {
            tx.push(op);
        }
        let mut vars = node.text_vars();
        vars[0] = var;
        tx.push(Operation::SetTextVars { id, vars });
        Some(OverrideMark {
            tip: format!("Reset to main · {}", shown.replace(['\r', '\n'], " ")),
            tx: Transaction(tx),
        })
    }

    /// One paragraph style field's override mark on text `id`, the paragraph twin
    /// of [`Self::style_mark`].
    pub(super) fn para_mark<V: PartialEq + Clone>(
        &self,
        id: NodeId,
        get: impl Fn(&ParagraphStyle) -> V,
        put: impl Fn(&mut ParagraphStyle, V),
        say: impl Fn(&V) -> String,
    ) -> Option<OverrideMark> {
        self.sub_mark(
            &[id],
            |op| match op {
                Operation::SetParagraphStyle { paragraph, .. } => Some(paragraph.clone()),
                _ => None,
            },
            |n| match n.kind() {
                mastik_core::NodeKind::Text { paragraph, .. } => Some(paragraph.clone()),
                _ => None,
            },
            get,
            put,
            |id, paragraph| Operation::SetParagraphStyle {
                id,
                paragraph,
                spans: None,
            },
            say,
        )
    }

    /// One text box field's override mark on text `id`.
    pub(super) fn block_mark<V: PartialEq + Clone>(
        &self,
        id: NodeId,
        get: impl Fn(&BlockStyle) -> V,
        put: impl Fn(&mut BlockStyle, V),
        say: impl Fn(&V) -> String,
    ) -> Option<OverrideMark> {
        self.sub_mark(
            &[id],
            |op| match op {
                Operation::SetBlockStyle { block, .. } => Some(*block),
                _ => None,
            },
            |n| match n.kind() {
                mastik_core::NodeKind::Text { block, .. } => Some(*block),
                _ => None,
            },
            get,
            put,
            |id, block| Operation::SetBlockStyle { id, block },
            say,
        )
    }

    /// The Sizing section's override mark on text `id`: compared on the mode (auto
    /// width, auto height, fixed) and reset to the main's whole sizing. The widths
    /// and heights are marked on the Transform card (`MastikApp::transform_marks`);
    /// comparing them here would mark one difference twice.
    pub(super) fn sizing_mark(&self, id: NodeId) -> Option<OverrideMark> {
        // The sizing as the mark compares it: equal when the modes are.
        #[derive(Clone)]
        struct Mode(TextSizing);
        impl PartialEq for Mode {
            fn eq(&self, other: &Self) -> bool {
                self.0.cell() == other.0.cell()
            }
        }
        self.sub_mark(
            &[id],
            |op| match op {
                Operation::SetGeometry {
                    geometry: GeometryPatch::TextSizing(s),
                    ..
                } => Some(*s),
                _ => None,
            },
            |n| match n.kind() {
                mastik_core::NodeKind::Text { sizing, .. } => Some(*sizing),
                _ => None,
            },
            |s| Mode(*s),
            |s, Mode(from)| *s = from,
            |id, sizing| Operation::SetGeometry {
                id,
                geometry: GeometryPatch::TextSizing(sizing),
            },
            |Mode(s)| TextSizing::LABELS[s.cell()].to_owned(),
        )
    }

    /// The Type card's override marks for text `id`: the five style fields, the
    /// paragraph's alignment and the box's vertical alignment.
    ///
    /// On a text-styled layer the five style fields carry no mark: the card's own
    /// mark resets a difference, and a field's reset would write the whole
    /// `SetTextStyle` and make `style::settle` detach it.
    pub(super) fn type_marks(&self, id: NodeId) -> TypeMarks {
        let styled = self
            .session
            .doc
            .get(id)
            .is_some_and(|n| n.styles().get(StyleSlot::Text).is_some());
        if styled {
            return TypeMarks {
                family: None,
                variant: None,
                size: None,
                line_height: None,
                letter_spacing: None,
                ..self.unstyled_marks(id)
            };
        }
        self.unstyled_marks(id)
    }

    /// [`Self::type_marks`] whatever the layer's text style. A type number bound
    /// apart from its main is marked by its binding ([`Self::binding_mark`]).
    pub(super) fn unstyled_marks(&self, id: NodeId) -> TypeMarks {
        use mastik_core::variable::{
            TEXT_LETTER_SPACING, TEXT_LINE_HEIGHT, TEXT_SIZE, TEXT_WEIGHT,
        };
        let bound = |slot, literal| self.binding_mark(id, slot, literal);
        TypeMarks {
            family: self.family_mark(id),
            content: self.content_mark(id),
            // The face: weight, italic and the axes they drive, as one.
            variant: bound(
                TEXT_WEIGHT,
                self.style_mark(
                    id,
                    |s| AxesOf {
                        shown: (
                            s.weight,
                            s.italic,
                            s.variations
                                .iter()
                                .copied()
                                .filter(|a| AXES_DRIVEN_ELSEWHERE.contains(&a.tag))
                                .collect::<Vec<_>>(),
                        ),
                        whole: s.variations.clone(),
                    },
                    |s, v| {
                        (s.weight, s.italic) = (v.shown.0, v.shown.1);
                        s.variations = axes_reset(&s.variations, &v.whole, |t| {
                            AXES_DRIVEN_ELSEWHERE.contains(&t)
                        });
                    },
                    |AxesOf {
                         shown: (w, i, _), ..
                     }| match i {
                        true => format!("{w} italic"),
                        false => w.to_string(),
                    },
                ),
            ),
            size: bound(
                TEXT_SIZE,
                self.style_mark(
                    id,
                    |s| s.font_size,
                    |s, v| s.font_size = v,
                    |v| mark_num(*v),
                ),
            ),
            line_height: bound(
                TEXT_LINE_HEIGHT,
                self.style_mark(
                    id,
                    |s| s.line_height,
                    |s, v| s.line_height = v,
                    |v| v.as_ref().map_or_else(|| "auto".to_owned(), length_words),
                ),
            ),
            letter_spacing: bound(
                TEXT_LETTER_SPACING,
                self.style_mark(
                    id,
                    |s| s.letter_spacing,
                    |s, v| s.letter_spacing = v,
                    length_words,
                ),
            ),
            align: self.sub_mark(
                &[id],
                |op| match op {
                    Operation::SetParagraphStyle { paragraph, .. } => Some(paragraph.clone()),
                    _ => None,
                },
                |n| match n.kind() {
                    mastik_core::NodeKind::Text { paragraph, .. } => Some(paragraph.clone()),
                    _ => None,
                },
                |p| p.align,
                |p, v| p.align = v,
                |id, paragraph| Operation::SetParagraphStyle {
                    id,
                    paragraph,
                    spans: None,
                },
                |v| format!("{v:?}"),
            ),
            valign: self.sub_mark(
                &[id],
                |op| match op {
                    Operation::SetBlockStyle { block, .. } => Some(*block),
                    _ => None,
                },
                |n| match n.kind() {
                    mastik_core::NodeKind::Text { block, .. } => Some(*block),
                    _ => None,
                },
                |b| b.vertical_align,
                |b, v| b.vertical_align = v,
                |id, block| Operation::SetBlockStyle { id, block },
                |v| format!("{v:?}"),
            ),
        }
    }
}
