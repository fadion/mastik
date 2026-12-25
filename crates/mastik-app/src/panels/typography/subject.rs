//! The Type panel's read model: [`TypeSubject`], what one frame of the panel
//! reads of the text it edits, and how it answers *shown*, *mixed* and *ragged*.

use super::*;

/// Everything the Type panel edits, snapshotted while the document borrow is
/// still open so the controls can mutate afterwards.
#[derive(Clone)]
pub(crate) struct TypeSubject {
    pub id: NodeId,
    pub style: TextStyle,
    pub spans: CharSpans,
    pub paragraph: ParagraphStyle,
    pub block: BlockStyle,
    pub sizing: TextSizing,
    /// The paint the text itself is drawn in — the node's first visible fill, or
    /// `None` where it has no visible fill at all.
    ///
    /// Carried so a decoration's inherit state can be drawn. The whole brush,
    /// gradient included, because the renderer inherits it;
    /// [`TypeSubject::text_color`] collapses it to one colour.
    pub text_paint: Option<Brush>,
    /// What the shaped layout's first line measures, in px, so the line height
    /// field can show what `Auto` is worth. `None` for a node with nothing laid out.
    pub line_height: Option<f64>,
    /// *Auto* line height as a multiple of the size in byte 0's face
    /// (`TextLayout::auto_line_ratio`). `None` for a node with no glyph shaped.
    pub face_line_ratio: Option<f64>,
    /// That ratio for each glyph run, with the bytes it sets
    /// (`TextLayout::line_ratios`).
    pub face_line_ratios: Vec<(Range<usize>, f64)>,
    /// The face's own underline and strikethrough thicknesses in px
    /// (`TextLayout::decoration_sizes`), so the thickness chip seeds from the font
    /// instead of zero, which erased the line.
    pub decoration_sizes: Option<(f64, f64)>,
    /// The bytes a character control acts on — see the module docs.
    pub range: Range<usize>,
    /// Where [`Self::shown`] resolves an attribute when the range disagrees with
    /// itself; `None` means the node's defaults.
    ///
    /// For a selection it is `range.start`; for a bare caret the byte to the caret's
    /// left, because an insertion joins the run that ends there (byte 0 has none).
    /// Readout only: a bare caret's character write still sets the node's default.
    pub resolve_at: Option<usize>,
    /// Whether a live session has a non-empty selection (select-all included) —
    /// the only case in which a character control can read mixed.
    pub partial: bool,
    /// The node's per-paragraph overrides — the live session's own while one is
    /// open, since the document's copy is a commit behind.
    pub para_spans: ParaSpans,
    /// The bytes a paragraph control acts on: the selection snapped outward to
    /// hard breaks.
    pub para_range: Range<usize>,
    /// Whether the write goes into a live session's overrides rather than the
    /// node's paragraph defaults — the paragraph scope's twin of `partial`.
    ///
    /// True for any open session with a paragraph to name, false for an empty node.
    pub para_partial: bool,
    /// The other selected text layers a several-layer Type card writes beside `id`
    /// — each a whole-node, never-partial subject. Empty on a single layer's card.
    ///
    /// [`Self::mixed`] reads them, and [`char_attrs_tx`] writes each its own
    /// defaults with only the one attribute changed.
    pub others: Vec<TypeSubject>,
    /// The node's text bindings: a whole-node write keeps the span lists against
    /// a bound default's literal, not what it draws (`variable::span_defaults`).
    pub text_vars: mastik_core::TextVars,
    /// What the popover derives from the fields above, worked out on first ask:
    /// a frame builds its subject afresh, and asks these many times.
    pub derived: Derived,
}

/// [`TypeSubject`]'s derived values, each computed once.
#[derive(Clone, Default)]
pub(crate) struct Derived {
    style: std::cell::OnceCell<TextStyle>,
    axes: std::cell::OnceCell<Vec<text::FontAxis>>,
    features: std::cell::OnceCell<Vec<text::FaceFeature>>,
}

impl TypeSubject {
    /// The character style the range shows: every attribute as the controls
    /// read it.
    pub(crate) fn char_style(&self) -> &TextStyle {
        self.derived.style.get_or_init(|| {
            let mut style = self.style.clone();
            for kind in CharAttrKind::ALL {
                style.set(self.shown(kind));
            }
            style
        })
    }

    /// The family the range shows.
    fn shown_family(&self) -> String {
        match self.shown(CharAttrKind::Family) {
            CharAttr::Family(f) => f,
            _ => self.style.font_family.clone(),
        }
    }

    /// The axes of the family the range shows.
    pub(crate) fn face_axes(&self) -> &[text::FontAxis] {
        let axes = || text::family_axes(&self.shown_family());
        self.derived.axes.get_or_init(axes)
    }

    /// The OpenType features of the family the range shows.
    pub(crate) fn face_features(&self) -> &[text::FaceFeature] {
        let features = || text::family_features(&self.shown_family());
        self.derived.features.get_or_init(features)
    }

    /// What the core text-styling builders read of this subject.
    pub(super) fn styling(&self) -> build::TextStyling<'_> {
        build::TextStyling {
            id: self.id,
            style: &self.style,
            spans: &self.spans,
            paragraph: &self.paragraph,
            para_spans: &self.para_spans,
            vars: self.text_vars,
        }
    }

    /// The panel's subject for `id`, or `None` if it is not a text node, read
    /// through the preview so every control tracks a live drag.
    pub(crate) fn of(app: &MastikApp, id: NodeId) -> Option<Self> {
        Self::read(app, id, app.session.display_node(id)?)
    }

    /// [`Self::of`] over the **committed** document, for a write that must not
    /// compare itself against its own preview — see `Session::committed_node`.
    pub(crate) fn committed(app: &MastikApp, id: NodeId) -> Option<Self> {
        Self::read(app, id, app.session.committed_node(id)?)
    }

    fn read(app: &MastikApp, id: NodeId, node: crate::session::DisplayNode<'_>) -> Option<Self> {
        let kind = node.kind().clone();
        let text_paint = node
            .paint()
            .fills
            .iter()
            .find(|f| f.visible)
            .map(|f| app.session.doc.resolve_brush(id, &f.brush).into_owned());
        let parts = TextRef::of(&kind)?;
        let len = parts.content.len();
        // A live session's selection and spans win: the document's copy is a commit behind.
        let live = app.doc_now.text.as_ref().filter(|s| s.id == id);
        let (range, spans, partial, resolve_at) =
            match live.map(|s| (s.editor.selected_range(), s.editor.spans())) {
                Some((sel, spans)) if !sel.is_empty() => {
                    let at = sel.start;
                    (sel, spans.clone(), true, Some(at))
                }
                // The bare caret: the readout describes the run to its left.
                Some((sel, spans)) => (0..len, spans.clone(), false, sel.start.checked_sub(1)),
                None => (0..len, parts.spans.clone(), false, Some(0)),
            };
        // The editor's content is a commit ahead of the document's string.
        let (para_range, para_spans, para_partial) = match live {
            Some(s) => {
                let range = s.editor.paragraph_range();
                let partial = !range.is_empty();
                (range, s.editor.para_spans().clone(), partial)
            }
            None => (0..len, parts.para_spans.clone(), false),
        };
        Some(TypeSubject {
            id,
            style: parts.style.clone(),
            spans,
            paragraph: parts.paragraph.clone(),
            block: *parts.block,
            sizing: *parts.sizing,
            text_paint,
            line_height: app
                .session
                .preview_text_layout(id)
                .map(|l| l.line_height)
                .filter(|h| *h > 0.0),
            face_line_ratio: app
                .session
                .preview_text_layout(id)
                .and_then(|l| l.auto_line_ratio)
                .filter(|r| *r > 0.0),
            face_line_ratios: app
                .session
                .preview_text_layout(id)
                .map(|l| l.line_ratios.clone())
                .unwrap_or_default(),
            decoration_sizes: app
                .session
                .preview_text_layout(id)
                .and_then(|l| l.decoration_sizes),
            range,
            resolve_at,
            partial,
            para_spans,
            para_range,
            para_partial,
            others: Vec::new(),
            text_vars: app
                .session
                .doc
                .get(id)
                .map(|n| n.text_vars())
                .unwrap_or_default(),
            derived: Derived::default(),
        })
    }

    /// The subject of a several-layer Type card: the first text layer of `ids`,
    /// the rest as [`Self::others`]. `None` under two text layers or while a live
    /// session runs, whose selection is one layer's.
    pub(crate) fn several(app: &MastikApp, ids: &[NodeId]) -> Option<Self> {
        if ids.len() < 2 || app.doc_now.text.is_some() {
            return None;
        }
        let mut subjects = ids.iter().filter_map(|id| Self::of(app, *id));
        let mut first = subjects.next()?;
        first.others = subjects.collect();
        (!first.others.is_empty()).then_some(first)
    }

    /// Every layer the subject writes — `id`, then [`Self::others`]'.
    pub(crate) fn ids(&self) -> Vec<NodeId> {
        std::iter::once(self.id)
            .chain(self.others.iter().map(|o| o.id))
            .collect()
    }

    /// The one colour the text's paint collapses to, for controls that hold only
    /// one: the first stop, and black where there is no fill. Both match
    /// [`MastikApp::write_char_slot`]'s collapse and what `scene` paints.
    pub fn text_color(&self) -> Color {
        match &self.text_paint {
            Some(brush) => super::paint::stops_of(brush)
                .first()
                .map_or(Color::BLACK, |(_, c)| *c),
            None => Color::BLACK,
        }
    }

    /// The stops to *draw* the inherited paint with, or `None` when it is a plain
    /// colour that [`Self::text_color`] already covers, built through
    /// `picker::ramp` like every other gradient chip.
    pub(super) fn text_ramp(&self) -> Option<Vec<(f32, egui::Color32)>> {
        let brush = self.text_paint.as_ref()?;
        if matches!(brush, Brush::Solid(_)) {
            return None;
        }
        Some(super::picker::ramp(brush))
    }

    /// The single value of one character attribute over the subject's range, or
    /// `None` when the range disagrees with itself.
    ///
    /// Two zeroes in different units are one value here: `Spans::shared_in`
    /// compares structurally, but `Em(0.0)` and `Px(0.0)` must not read *Mixed*.
    pub(super) fn shared(&self, kind: CharAttrKind) -> Option<CharAttr> {
        let direct = self.spans.shared_in(&self.style, kind, self.range.clone());
        direct.or_else(|| {
            agreed_zero(
                self.spans.values_in(&self.style, kind, self.range.clone()),
                |a| match a {
                    CharAttr::LetterSpacing(l)
                    | CharAttr::WordSpacing(l)
                    | CharAttr::BaselineShift(l) => Some(*l),
                    _ => None,
                },
            )
        })
    }

    /// The value to show for an attribute: the shared one, or the value at
    /// [`Self::resolve_at`] where the range disagrees, so a drag has somewhere to
    /// start. Callers pair this with [`Self::shared`] to decide on "mixed".
    pub(super) fn shown(&self, kind: CharAttrKind) -> CharAttr {
        self.shared(kind).unwrap_or_else(|| match self.resolve_at {
            Some(at) => self.spans.resolve(&self.style, at).get(kind),
            None => self.style.get(kind),
        })
    }

    /// Whether a control may not name one value: a partial range that disagrees
    /// with itself, or — on a several-layer card — layers that disagree (two
    /// zeroes in different units agree, as in [`Self::shared`]).
    pub(super) fn mixed(&self, kind: CharAttrKind) -> bool {
        (self.partial && self.shared(kind).is_none())
            || self.others.iter().any(|o| {
                let (a, b) = (self.shown(kind), o.shown(kind));
                a != b && agreed_zero(vec![a, b], char_length).is_none()
            })
    }

    /// Whether the range disagrees with itself about one attribute.
    ///
    /// Not [`Self::mixed`], which is false over the whole node however ragged the
    /// spans. A reset asks whether there is anything to put back, and `shown` reads
    /// byte 0 only.
    pub(super) fn ragged(&self, kind: CharAttrKind) -> bool {
        self.shared(kind).is_none()
    }

    /// Whether the range disagrees about one OpenType tag.
    ///
    /// Per tag, not per list: [`Self::mixed`] on `Features` is true once any tag
    /// differs, which would dim every row. An absent tag is `0`.
    pub(super) fn feature_mixed(&self, tag: Tag) -> bool {
        if !self.partial {
            return false;
        }
        let mut seen: Option<u16> = None;
        for attr in self
            .spans
            .values_in(&self.style, CharAttrKind::Features, self.range.clone())
        {
            let CharAttr::Features(list) = attr else {
                continue;
            };
            let v = list.iter().find(|f| f.tag == tag).map_or(0, |f| f.value);
            match seen {
                None => seen = Some(v),
                Some(prev) if prev == v => {}
                Some(_) => return true,
            }
        }
        false
    }

    /// Whether the line height field may not name one value: [`Self::mixed`],
    /// and — on a several-layer card all on Auto — layers whose laid lines differ,
    /// since Auto is one stored value but the field shows what it is worth in px.
    pub(super) fn line_height_mixed(&self) -> bool {
        if self.mixed(CharAttrKind::LineHeight) {
            return true;
        }
        let auto = |s: &TypeSubject| {
            matches!(
                s.shown(CharAttrKind::LineHeight),
                CharAttr::LineHeight(None)
            )
        };
        auto(self)
            && self
                .others
                .iter()
                .any(|o| match (self.line_height, o.line_height) {
                    (Some(a), Some(b)) => (a - b).abs() > 0.005,
                    (a, b) => a.is_some() != b.is_some(),
                })
    }

    pub(super) fn font_size(&self) -> f64 {
        match self.shown(CharAttrKind::Size) {
            CharAttr::Size(v) => v,
            _ => self.style.font_size,
        }
    }

    /// The size the layout's first line and first run were measured at: the size
    /// at byte 0, what [`Self::line_height`] and [`Self::decoration_sizes`] scale
    /// with. Their ratio to it is the face's, true at any size.
    fn first_size(&self) -> f64 {
        self.spans.resolve(&self.style, 0).font_size
    }

    /// What *Auto* line height is worth as a multiple of the size: the face's
    /// own ratio, which no other run's size or line height on the first line
    /// moves. Leaving *Auto* seeds each run from it at its own size. A node with
    /// no glyph shaped falls back to the empty first line's height over its size.
    pub(super) fn auto_line_ratio(&self) -> Option<f64> {
        if let Some(r) = self.face_line_ratio {
            return Some(r);
        }
        let size = self.first_size();
        self.line_height.filter(|_| size > 0.0).map(|px| px / size)
    }

    /// [`Self::auto_line_ratio`] in the face of the glyph run that sets the
    /// start of `at`: a line mixing families is worth each face's own *Auto*
    /// where it sits. An empty `at` (the layer's default) reads byte 0's.
    pub(super) fn auto_line_ratio_at(&self, at: &Range<usize>) -> Option<f64> {
        self.face_line_ratios
            .iter()
            .find(|(r, _)| r.contains(&at.start))
            .map(|(_, ratio)| *ratio)
            .filter(|r| *r > 0.0)
            .or_else(|| self.auto_line_ratio())
    }

    /// Where a conversion of `kind` must cut its pieces: a line height's where
    /// the face changes, since *Auto* is worth each face's own ratio.
    pub(super) fn cuts_for(&self, kind: CharAttrKind) -> Vec<usize> {
        match kind {
            CharAttrKind::LineHeight => {
                self.face_line_ratios.iter().map(|(r, _)| r.start).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The face's own underline (`under`) or strikethrough thickness as a multiple
    /// of the size, as [`Self::auto_line_ratio`] is for the line height. `None`
    /// with nothing laid out, or a face that draws none.
    pub(super) fn decoration_ratio(&self, under: bool) -> Option<f64> {
        let size = self.first_size();
        let (u, s) = self.decoration_sizes?;
        let px = if under { u } else { s };
        (px > 0.0 && size > 0.0).then_some(px / size)
    }

    // --- the paragraph scope, mirroring the four above ---------------------

    /// [`Self::shared`] for the paragraph scope, including its zero rule over the
    /// four `ParaAttr` lengths.
    fn para_shared(&self, kind: ParaAttrKind) -> Option<ParaAttr> {
        let direct = self
            .para_spans
            .shared_in(&self.paragraph, kind, self.para_range.clone());
        direct.or_else(|| {
            agreed_zero(
                self.para_spans
                    .values_in(&self.paragraph, kind, self.para_range.clone()),
                |a| match a {
                    ParaAttr::Spacing(l)
                    | ParaAttr::Indent(l)
                    | ParaAttr::IndentStart(l)
                    | ParaAttr::IndentEnd(l) => Some(*l),
                    _ => None,
                },
            )
        })
    }

    pub(super) fn para_mixed(&self, kind: ParaAttrKind) -> bool {
        self.para_partial && self.para_shared(kind).is_none()
    }

    /// Whether the range disagrees with itself about one attribute — [`Self::ragged`]
    /// for the paragraph scope.
    ///
    /// The hanging pair's click needs it: its change test compares against
    /// [`Self::shown_paragraph`], which over a non-partial range reads the first
    /// paragraph, so an override on a later one made the click write nothing.
    pub(super) fn para_ragged(&self, kind: ParaAttrKind) -> bool {
        self.para_shared(kind).is_none()
    }

    /// The paragraph style the tab's spannable controls **show**: the node's
    /// defaults with the current paragraph's overrides applied.
    ///
    /// Not what the node-level controls write from: writing a resolved value back
    /// would promote one paragraph's indent to the node's default. It resolves at
    /// the range's start; [`Self::para_ragged`] answers what this does not.
    pub(super) fn shown_paragraph(&self) -> ParagraphStyle {
        self.para_spans
            .resolve(&self.paragraph, self.para_range.start)
    }
}
