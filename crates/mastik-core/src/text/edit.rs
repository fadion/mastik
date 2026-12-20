//! In-canvas text editing: [`TextEdit`], the caret and selection model over a
//! shaped layout.

use super::*;

/// An in-progress text-editing session: content plus a caret/selection over the
/// shaped layout, driven entirely by byte indices and text-local points.
///
/// The model behind in-canvas text editing (§9.3). The app owns when a session
/// starts and ends; this type owns the text in between and never touches the
/// `Document`. Every point goes through the session's [`YMap`].
pub struct TextEdit {
    content: String,
    style: TextStyle,
    spans: CharSpans,
    pub(super) para_spans: ParaSpans,
    pub(super) paragraph: ParagraphStyle,
    /// The defaults the span lists are kept against: `style` and `paragraph`
    /// unless [`Self::keep_spans_against`] says otherwise (a bound default's literal).
    span_style: TextStyle,
    span_paragraph: ParagraphStyle,
    block: BlockStyle,
    sizing: TextSizing,
    /// The rail, carried for the whole session: the caret and hit test are measured
    /// against the layout it produces, so a session on bent type must shape bent.
    on_path: Option<BezPath>,
    /// Which way round the rail runs.
    on_path_flip: bool,
    /// Where along the rail the type starts.
    on_path_offset: f64,
    pub(super) shaped: Shaped,
    /// The bend, rebuilt beside [`Self::shaped`].
    ///
    /// Cached because `TextLayout::warp` would need `extract`, which allocates every
    /// glyph run, on every blink frame.
    warp: Option<PathWarp>,
    selection: Selection,
    /// Attributes set on an empty caret, waiting for the next character typed.
    /// Cleared by any caret movement.
    pending: Vec<crate::typography::CharAttr>,
    /// The x a vertical move aims at, in parley's layout space and corrected as
    /// [`Self::caret_rect`] corrects it, kept across consecutive Up/Downs so a short
    /// line does not pull the caret in (see [`Self::move_line`]).
    sticky_x: Option<f64>,
}

impl TextEdit {
    /// Start editing `content`, caret at the end (what clicking a layer and
    /// typing implies); use [`Self::click`] to place it somewhere else.
    pub fn new(content: impl Into<String>, parts: TextParts) -> Self {
        let content = content.into();
        let shaped = shape(parts.as_ref(&content));
        let selection =
            Selection::from_byte_index(&shaped.layout, content.len(), Affinity::Upstream);
        let warp = warp_for(parts.as_ref(&content), &shaped);
        Self {
            content,
            span_style: parts.style.clone(),
            span_paragraph: parts.paragraph.clone(),
            style: parts.style,
            spans: parts.spans,
            para_spans: parts.para_spans,
            paragraph: parts.paragraph,
            block: parts.block,
            sizing: parts.sizing,
            on_path: parts.on_path,
            on_path_flip: parts.on_path_flip,
            on_path_offset: parts.on_path_offset,
            shaped,
            warp,
            selection,
            pending: Vec::new(),
            sticky_x: None,
        }
    }

    /// Rebuild the bend beside the shaping. Every writer of [`Self::shaped`] calls it:
    /// a stale warp drifts the caret off the ink on a centred rail.
    fn rewarp(&mut self) {
        self.warp = warp_for(self.parts(), &self.shaped);
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    /// The character overrides as editing has left them — what the app commits
    /// alongside the content.
    pub fn spans(&self) -> &CharSpans {
        &self.spans
    }

    /// The paragraph overrides as editing has left them, committed with the content
    /// ([`crate::Operation::SetText`]).
    pub fn para_spans(&self) -> &ParaSpans {
        &self.para_spans
    }

    fn parts(&self) -> TextRef<'_> {
        TextRef {
            content: &self.content,
            style: &self.style,
            spans: &self.spans,
            para_spans: &self.para_spans,
            paragraph: &self.paragraph,
            block: &self.block,
            sizing: &self.sizing,
            on_path: self.on_path.as_ref(),
            on_path_flip: self.on_path_flip,
            on_path_offset: self.on_path_offset,
        }
    }

    /// The shaped result, for previewing the in-progress text.
    pub fn text_layout(&self) -> TextLayout {
        extract(&self.shaped, self.parts())
    }

    /// Keep the span lists against `style` and `paragraph` rather than the
    /// defaults the text is shaped with (`variable::span_defaults`), until the
    /// next [`Self::restyle`].
    pub fn keep_spans_against(&mut self, style: TextStyle, paragraph: ParagraphStyle) {
        self.span_style = style;
        self.span_paragraph = paragraph;
    }

    /// Adopt a style change made while the session is open (the inspector stays
    /// live during editing), keeping the caret where it is.
    pub fn restyle(&mut self, parts: TextParts) {
        self.span_style = parts.style.clone();
        self.span_paragraph = parts.paragraph.clone();
        self.style = parts.style;
        self.spans = parts.spans;
        self.para_spans = parts.para_spans;
        self.paragraph = parts.paragraph;
        self.block = parts.block;
        self.sizing = parts.sizing;
        self.on_path = parts.on_path;
        self.on_path_flip = parts.on_path_flip;
        self.on_path_offset = parts.on_path_offset;
        self.reshape_keeping_selection();
    }

    /// The bytes a paragraph-scoped write from this session acts on: the selection
    /// snapped outward to hard breaks ([`paragraph_bounds`]). Read by the panel
    /// because the session's content is a commit ahead of the document's.
    pub fn paragraph_range(&self) -> Range<usize> {
        paragraph_bounds(&self.content, self.selected_range())
    }

    /// Apply one paragraph attribute to the paragraph(s) the selection touches; the
    /// twin of [`Self::style_selection`] with no `pending`, since a caret is always
    /// in a paragraph.
    pub fn style_paragraph(&mut self, attr: crate::typography::ParaAttr) {
        let range = self.paragraph_range();
        self.para_spans.set(range, attr, &self.span_paragraph);
        self.reshape_keeping_selection();
    }

    /// Set each of `runs` over the paragraphs its range touches: a companion
    /// attribute only some of the selected paragraphs take.
    pub fn style_paragraph_runs(&mut self, runs: Vec<(Range<usize>, crate::typography::ParaAttr)>) {
        for (at, attr) in runs {
            let at = paragraph_bounds(&self.content, at);
            self.para_spans.set(at, attr, &self.span_paragraph);
        }
        self.reshape_keeping_selection();
    }

    /// Nest or un-nest the list items the selection touches: `+1` for `Tab`, `-1`
    /// for `Shift`+`Tab`. Returns whether anything moved.
    ///
    /// Relative per paragraph, where [`Self::style_paragraph`] writes one absolute
    /// value: an item and its sublist must become levels 1 and 2. Only paragraphs
    /// with a marker move.
    ///
    /// [`ParagraphStyle::level`]: crate::typography::ParagraphStyle::level
    pub fn step_list_level(&mut self, delta: i32) -> bool {
        let starts = paragraph_starts(&self.content);
        let last_byte = self.content.len().saturating_sub(1);
        let mut moved = false;
        for index in paragraphs_touched(&self.content, self.selected_range()) {
            let Some(start) = starts.get(index).copied() else {
                continue;
            };
            let style = self
                .para_spans
                .resolve(&self.paragraph, start.min(last_byte));
            if style.marker.is_none() {
                continue;
            }
            let next = (i32::from(style.level) + delta).clamp(0, i32::from(MAX_LIST_LEVEL)) as u8;
            if next == style.level {
                continue;
            }
            // `paragraph_bounds`, so an empty trailing paragraph reaches back over its break.
            let write = paragraph_bounds(&self.content, start..start);
            self.para_spans
                .set(write, ParaAttr::Level(next), &self.span_paragraph);
            moved = true;
        }
        if moved {
            self.reshape_keeping_selection();
        }
        moved
    }

    /// Apply one character attribute to the selection, or — with a bare caret —
    /// hold it for the next character typed.
    ///
    /// The bare-caret half has no caller in the app today (§15 D733); it stays as
    /// designed in `architecture.md` §5.4, pinned by the tests below, and `insert`
    /// consumes `pending` where a `cut` must not (§15 D217).
    pub fn style_selection(&mut self, attr: crate::typography::CharAttr) {
        let range = self.selected_range();
        if range.is_empty() {
            self.pending.retain(|a| a.kind() != attr.kind());
            self.pending.push(attr);
            return;
        }
        self.spans.set(range, attr, &self.span_style);
        self.reshape_keeping_selection();
    }

    /// Rewrite one attribute across the selection run by run, each run's new value
    /// computed from its own old one (§15 D752).
    ///
    /// [`Self::style_selection`] writes one value over everything, which flattens a
    /// list-valued attribute: toggling `liga` over differing runs would put the first
    /// run's other settings on all of them. A bare caret does nothing.
    pub fn style_selection_per_run(
        &mut self,
        kind: crate::typography::CharAttrKind,
        f: impl Fn(&crate::typography::CharAttr) -> crate::typography::CharAttr,
    ) {
        let range = self.selected_range();
        if range.is_empty() {
            return;
        }
        // Collected first: `runs_of` borrows the spans the loop writes.
        let runs = self.spans.runs_of(&self.style, kind, range);
        for (at, old) in runs {
            self.spans.set(at, f(&old), &self.span_style);
        }
        self.reshape_keeping_selection();
    }

    /// [`Self::style_selection_per_run`], each run also cut where the font size
    /// changes and `f` handed that size: a unit switch converts each piece at the
    /// size it is drawn at. Also cut at `cuts`, `f` handed each piece's bytes. A
    /// bare caret does nothing.
    pub fn style_selection_sized(
        &mut self,
        kind: crate::typography::CharAttrKind,
        cuts: &[usize],
        f: impl Fn(
            &crate::typography::CharAttr,
            f64,
            &std::ops::Range<usize>,
        ) -> crate::typography::CharAttr,
    ) {
        let range = self.selected_range();
        if range.is_empty() {
            return;
        }
        let pieces = self.spans.runs_sized(&self.style, kind, range, cuts);
        for (at, old, size) in pieces {
            let next = f(&old, size, &at);
            self.spans.set(at, next, &self.span_style);
        }
        self.reshape_keeping_selection();
    }

    // --- editing ---------------------------------------------------------

    /// Replace the selection (or insert at the caret) with `s`.
    ///
    /// Newlines are normalized on the way in: a `\r\n` pair would raise two breaks
    /// and double-space pasted Windows text (`a_crlf_pair_is_one_line_break_not_two`).
    /// Not in [`Self::new`], which is handed the document's content and must not put
    /// editor and document out of step.
    pub fn insert(&mut self, s: &str) {
        let owned = normalized_newlines(s);
        let s = owned.as_deref().unwrap_or(s);
        let range = self.selected_range();
        let at = range.start;
        let removed = range.len();
        self.content.replace_range(range, s);
        self.spans = self.spans.replaced(at, removed, s.len(), &self.span_style);
        self.para_spans = self
            .para_spans
            .edited(at, removed, s.len(), &self.span_paragraph);
        let pending = std::mem::take(&mut self.pending);
        if !s.is_empty() {
            for attr in pending {
                self.spans.set(at..at + s.len(), attr, &self.span_style);
            }
        }
        self.reshape(at + s.len());
    }

    /// Delete the selection, or the cluster logically before the caret.
    ///
    /// Deletion ranges are logical, never the visual caret movers': at a soft
    /// break or in RTL text a visual step does not cross the cluster behind the
    /// caret.
    pub fn backspace(&mut self) {
        let range = self.selected_range();
        if !range.is_empty() {
            self.replace(range, "");
            return;
        }
        let focus = self.selection.focus();
        let [before, _] = focus.logical_clusters(&self.shaped.layout);
        if let Some(prev) = before.map(|c| c.text_range().start)
            && prev < focus.index()
        {
            self.replace(prev..focus.index(), "");
        }
    }

    /// Delete the selection, or the cluster logically after the caret.
    pub fn delete_forward(&mut self) {
        let range = self.selected_range();
        if !range.is_empty() {
            self.replace(range, "");
            return;
        }
        let focus = self.selection.focus();
        let [_, after] = focus.logical_clusters(&self.shaped.layout);
        if let Some(next) = after.map(|c| c.text_range().end)
            && next > focus.index()
        {
            self.replace(focus.index()..next, "");
        }
    }

    /// Delete the selection, or back to the start of the previous word.
    pub fn delete_word_back(&mut self) {
        let range = self.selected_range();
        if !range.is_empty() {
            self.backspace();
            return;
        }
        let focus = self.selection.focus();
        let prev = focus.previous_logical_word(&self.shaped.layout).index();
        if prev < focus.index() {
            self.replace(prev..focus.index(), "");
        }
    }

    fn replace(&mut self, range: Range<usize>, with: &str) {
        let at = range.start;
        let removed = range.len();
        self.content.replace_range(range, with);
        self.spans = self
            .spans
            .replaced(at, removed, with.len(), &self.span_style);
        self.para_spans = self
            .para_spans
            .edited(at, removed, with.len(), &self.span_paragraph);
        self.reshape(at + with.len());
    }

    // --- caret movement ---------------------------------------------------

    /// Everything a caret move invalidates: the pending style and the sticky
    /// vertical column. [`Self::move_line`] is the one mover that must not call this.
    ///
    /// [`Self::pending`]: TextEdit::pending
    fn caret_moved(&mut self) {
        self.pending.clear();
        self.sticky_x = None;
    }

    /// `extend` grows the selection instead of collapsing it (Shift held).
    pub fn move_left(&mut self, extend: bool, by_word: bool) {
        self.caret_moved();
        self.selection = if by_word {
            self.selection
                .previous_visual_word(&self.shaped.layout, extend)
        } else {
            self.selection.previous_visual(&self.shaped.layout, extend)
        };
    }

    pub fn move_right(&mut self, extend: bool, by_word: bool) {
        self.caret_moved();
        self.selection = if by_word {
            self.selection.next_visual_word(&self.shaped.layout, extend)
        } else {
            self.selection.next_visual(&self.shaped.layout, extend)
        };
    }

    pub fn move_up(&mut self, extend: bool) {
        self.move_line(-1, extend);
    }

    pub fn move_down(&mut self, extend: bool) {
        self.move_line(1, extend);
    }

    /// One line up or down, aiming at the column the caret is visually in.
    ///
    /// Not `Selection::previous_line`/`next_line`: parley seeds its sticky column
    /// from `Cursor::geometry`, which omits the line's start edge, then lands with
    /// `Cursor::from_point`, which reads it, so the caret lands an indent too far
    /// left (see [`Self::caret_rect`]).
    fn move_line(&mut self, delta: isize, extend: bool) {
        // `pending` alone, not `caret_moved`: the sticky column must survive.
        self.pending.clear();
        let index = self.caret_line_index();
        let last = self.shaped.layout.len().saturating_sub(1);
        let x = self.sticky_x.unwrap_or_else(|| self.caret_x());
        self.sticky_x = Some(x);
        let target = index.checked_add_signed(delta).filter(|t| *t <= last);
        let Some(line) = target.and_then(|t| self.shaped.layout.get(t)) else {
            // Past either end, move to the far end as parley does; the column rides along.
            self.selection = if delta < 0 {
                self.selection.line_start(&self.shaped.layout, extend)
            } else {
                self.selection.line_end(&self.shaped.layout, extend)
            };
            return;
        };
        let m = line.metrics();
        let y = m.block_max_coord - m.ascent * 0.5;
        let focus = Cursor::from_point(&self.shaped.layout, x as f32, y);
        self.selection = if extend {
            self.selection.extend(focus)
        } else {
            Selection::new(focus, focus)
        };
    }

    pub fn move_line_start(&mut self, extend: bool) {
        self.caret_moved();
        self.selection = self.selection.line_start(&self.shaped.layout, extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        self.caret_moved();
        self.selection = self.selection.line_end(&self.shaped.layout, extend);
    }

    pub fn select_all(&mut self) {
        self.select_range(0..self.content.len());
    }

    /// Select the bytes `r` of the content, clamped to it — what find and replace
    /// opens the editor on.
    pub fn select_range(&mut self, r: Range<usize>) {
        self.caret_moved();
        self.selection = self.range_selection(r);
    }

    /// The highlight of the bytes `r` as convex quads in text-local space, as
    /// [`Self::selection_quads`] draws a selection — without selecting them.
    pub fn range_quads(&self, r: Range<usize>) -> Vec<[Point; 4]> {
        self.range_selection(r)
            .geometry(&self.shaped.layout)
            .into_iter()
            .flat_map(|(b, line)| self.warped(self.to_local_rect(b, line)))
            .collect()
    }

    /// Where a spelling squiggle under the bytes `r` runs: quads whose bottom edge
    /// sits two fifths of the line's descent below its baseline. The line box's
    /// foot is no guide, since line height and a fixed box move it away from the ink.
    pub fn squiggle_quads(&self, r: Range<usize>) -> Vec<[Point; 4]> {
        let layout = &self.shaped.layout;
        self.range_selection(r)
            .geometry(layout)
            .into_iter()
            .filter_map(|(mut b, line)| {
                let m = *layout.get(line)?.metrics();
                b.y0 = f64::from(m.baseline);
                b.y1 = f64::from(m.baseline + m.descent * 0.4);
                Some(self.to_local_rect(b, line))
            })
            .flat_map(|rect| self.warped(rect))
            .collect()
    }

    /// The byte index a click at text-local `p` would put the caret at, without
    /// moving it — what a right-click on a word asks.
    pub fn index_at(&self, p: Point) -> usize {
        let (x, y) = self.to_layout(p);
        Selection::from_point(&self.shaped.layout, x, y)
            .focus()
            .index()
    }

    /// The content in maximal runs of one language tag (`TextStyle::locale`), in
    /// order and covering it — what picks a run's spelling dictionary.
    pub fn locale_runs(&self) -> Vec<(Range<usize>, Option<String>)> {
        let mut out: Vec<(Range<usize>, Option<String>)> = Vec::new();
        for (r, style) in self.spans.runs(&self.span_style, self.content.len()) {
            match out.last_mut() {
                Some((last, tag)) if *tag == style.locale => last.end = r.end,
                _ => out.push((r, style.locale)),
            }
        }
        out
    }

    fn range_selection(&self, r: Range<usize>) -> Selection {
        let len = self.content.len();
        let (start, end) = (r.start.min(len), r.end.min(len));
        Selection::from_byte_index(&self.shaped.layout, start, Affinity::Downstream).extend(
            Selection::from_byte_index(&self.shaped.layout, end, Affinity::Upstream).focus(),
        )
    }

    // --- pointer ----------------------------------------------------------

    /// A text-local point in parley's own layout space.
    ///
    /// The inverse half of the one translation (see [`YMap`]): every pointer
    /// question comes through here, so ink and hit test agree. It resolves the line
    /// first ([`Shaped::layout_y`], §15 D166). The rail is un-bent first, since the
    /// bend was applied on top of the flat offsets.
    fn to_layout(&self, p: Point) -> (f32, f32) {
        let p = match &self.warp {
            Some(w) => {
                let (x, y) = w.nearest(p);
                Point::new(w.shortest_way_round(x), y)
            }
            None => p,
        };
        (p.x as f32, self.shaped.layout_y(p.y) as f32)
    }

    /// Place the caret at a text-local point (a click).
    pub fn click(&mut self, p: Point) {
        self.caret_moved();
        let (x, y) = self.to_layout(p);
        self.selection = Selection::from_point(&self.shaped.layout, x, y);
    }

    /// Select the word under a text-local point (a double-click).
    pub fn select_word_at(&mut self, p: Point) {
        self.caret_moved();
        let (x, y) = self.to_layout(p);
        self.selection = Selection::word_from_point(&self.shaped.layout, x, y);
    }

    /// Extend the selection to a text-local point (a drag, or shift-click).
    pub fn drag_to(&mut self, p: Point) {
        self.sticky_x = None;
        let (x, y) = self.to_layout(p);
        self.selection = self.selection.extend_to_point(&self.shaped.layout, x, y);
    }

    // --- geometry ---------------------------------------------------------

    /// The caret's rectangle in text-local space, `width` units wide.
    ///
    /// Shifted by the line's own start edge, which `Cursor::geometry` leaves out (it
    /// never reads `inline_min_coord`, where a paragraph indent lives, §15 D163).
    /// `Selection::geometry`, `Cursor::from_point` and the glyph runs include it.
    pub fn caret_rect(&self, width: f64) -> Rect {
        let b = self
            .selection
            .focus()
            .geometry(&self.shaped.layout, width as f32);
        let line = self.caret_line_index();
        let dx = self.line_start_x(line);
        let r = self.to_local_rect(b, line);
        Rect::new(r.x0 + dx, r.y0, r.x1 + dx, r.y1)
    }

    /// The index of the line the caret is on.
    ///
    /// The last line at or above the caret's `y0` (that line's `block_min_coord`),
    /// not the first containing it: the ranges overlap under tight line height.
    pub(super) fn caret_line_index(&self) -> usize {
        let y = self.selection.focus().geometry(&self.shaped.layout, 0.0).y0;
        let last = self.shaped.layout.len().saturating_sub(1);
        self.shaped
            .layout
            .lines()
            .rposition(|line| f64::from(line.metrics().block_min_coord) <= y)
            .unwrap_or(last)
    }

    /// Line `index`'s start edge — the term [`Self::caret_rect`] explains.
    fn line_start_x(&self, index: usize) -> f64 {
        self.shaped
            .layout
            .get(index)
            .map(|line| f64::from(line.metrics().inline_min_coord))
            .unwrap_or(0.0)
    }

    /// The caret's x in parley's layout space, corrected the way
    /// [`Self::caret_rect`] corrects it — the column a vertical move aims at.
    fn caret_x(&self) -> f64 {
        self.selection.focus().geometry(&self.shaped.layout, 0.0).x0
            + self.line_start_x(self.caret_line_index())
    }

    /// The caret as convex quads in text-local space, `width` units wide — what a
    /// canvas draws. The bent counterpart of [`Self::caret_rect`]: on a rail a caret
    /// is a short segment across the curve. Ordinary type comes back as one quad.
    pub fn caret_quads(&self, width: f64) -> Vec<[Point; 4]> {
        self.warped(self.caret_rect(width))
    }

    /// The selection highlight as convex quads in text-local space; empty for a
    /// bare caret. [`Self::caret_quads`]'s twin.
    pub fn selection_quads(&self) -> Vec<[Point; 4]> {
        self.selection_rects()
            .into_iter()
            .flat_map(|r| self.warped(r))
            .collect()
    }

    /// One text-local rectangle as the quads that draw it — bent if this session is
    /// on a rail, and its own four corners if it is not.
    fn warped(&self, r: Rect) -> Vec<[Point; 4]> {
        match &self.warp {
            Some(w) => w.warp_rect(r),
            None => vec![[
                Point::new(r.x0, r.y0),
                Point::new(r.x1, r.y0),
                Point::new(r.x1, r.y1),
                Point::new(r.x0, r.y1),
            ]],
        }
    }

    /// Highlight rectangles for the selected range, in text-local space; empty for
    /// a bare caret. Always flat; [`Self::selection_quads`] follows a rail.
    pub fn selection_rects(&self) -> Vec<Rect> {
        self.selection
            .geometry(&self.shaped.layout)
            .into_iter()
            .map(|(b, line)| self.to_local_rect(b, line))
            .collect()
    }

    /// A parley rectangle in text-local space.
    ///
    /// The line is named, not inferred from the y (see [`YMap::shift_for_line`]).
    fn to_local_rect(&self, b: BoundingBox, line: usize) -> Rect {
        Rect::new(
            b.x0,
            self.shaped.ymap.to_local_on_line(b.y0, line),
            b.x1,
            self.shaped.ymap.to_local_on_line(b.y1, line),
        )
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.is_collapsed()
    }

    /// The selected byte range, empty when the selection is a bare caret.
    pub fn selected_range(&self) -> Range<usize> {
        self.selection.text_range()
    }

    /// The selected text, empty for a bare caret — what a copy takes. Indexing
    /// cannot panic: every mover goes through parley's cluster boundaries.
    pub fn selected_text(&self) -> &str {
        &self.content[self.selected_range()]
    }

    /// Remove the selection and hand it back — the model half of a cut.
    ///
    /// `None` for a bare caret. [`Self::replace`], not `insert("")`: `insert`
    /// consumes [`Self::pending`], and a cut must leave a pending bold in place.
    pub fn cut(&mut self) -> Option<String> {
        let range = self.selected_range();
        if range.is_empty() {
            return None;
        }
        let text = self.content[range.clone()].to_string();
        self.replace(range, "");
        Some(text)
    }

    /// Re-shape after a content or style change and put the caret at `at`.
    fn reshape(&mut self, at: usize) {
        self.shaped = shape(self.parts());
        self.rewarp();
        let at = at.min(self.content.len());
        self.selection = Selection::from_byte_index(&self.shaped.layout, at, Affinity::Downstream);
        self.sticky_x = None;
    }

    /// Re-shape after a change that moved no text, keeping the selection.
    ///
    /// [`Self::reshape`]'s counterpart: `from_byte_index` builds a collapsed caret,
    /// wrong after a restyle, where every byte is still there.
    fn reshape_keeping_selection(&mut self) {
        let (anchor, focus) = (
            self.selection.anchor().index(),
            self.selection.focus().index(),
        );
        self.shaped = shape(self.parts());
        self.rewarp();
        let at = |i: usize| {
            Cursor::from_byte_index(
                &self.shaped.layout,
                i.min(self.content.len()),
                Affinity::Downstream,
            )
        };
        self.selection = Selection::new(at(anchor), at(focus));
        self.sticky_x = None;
    }
}

/// `s` with every `\r\n` pair and lone `\r` collapsed to a single `\n`, or `None`
/// when it holds no `\r`, which keeps the per-keystroke case allocation-free.
fn normalized_newlines(s: &str) -> Option<String> {
    if !s.contains('\r') {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    Some(out)
}

#[cfg(test)]
mod edit_tests {
    //! The caret model behind in-canvas text editing: cluster boundaries,
    //! selection replacement, and vertical movement through a shaped layout.

    use super::*;
    use crate::typography::CharAttr;

    fn editor(content: &str) -> TextEdit {
        TextEdit::new(
            content,
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.2)),
                    ..TextStyle::default()
                },
                ..TextParts::default()
            },
        )
    }

    #[test]
    fn a_new_session_puts_the_caret_at_the_end() {
        let mut e = editor("abc");
        e.insert("d");
        assert_eq!(e.content(), "abcd");
    }

    #[test]
    fn backspace_deletes_whole_characters_not_bytes() {
        let mut e = editor("aé漢");
        e.backspace();
        assert_eq!(e.content(), "aé");
        e.backspace();
        assert_eq!(e.content(), "a");
        e.backspace();
        assert_eq!(e.content(), "");
        e.backspace();
        assert_eq!(e.content(), "", "backspace at the start is a no-op");
    }

    #[test]
    fn caret_moves_by_character_and_inserts_in_the_middle() {
        let mut e = editor("hello");
        e.move_left(false, false);
        e.move_left(false, false);
        e.insert("X");
        assert_eq!(e.content(), "helXlo");
    }

    #[test]
    fn shift_arrow_extends_a_selection_that_typing_replaces() {
        let mut e = editor("hello");
        e.move_left(true, false);
        e.move_left(true, false);
        assert!(e.has_selection());
        assert_eq!(e.selected_range(), 3..5);
        e.insert("p!");
        assert_eq!(e.content(), "help!");
        assert!(!e.has_selection());
    }

    #[test]
    fn select_all_then_typing_replaces_everything() {
        let mut e = editor("throw this away");
        e.select_all();
        assert_eq!(e.selected_range(), 0..15);
        e.insert("new");
        assert_eq!(e.content(), "new");
    }

    #[test]
    fn word_deletion_removes_a_whole_word() {
        let mut e = editor("one two three");
        e.delete_word_back();
        assert!(
            !e.content().contains("three"),
            "expected the last word gone, got {:?}",
            e.content()
        );
        assert!(e.content().starts_with("one two"));
    }

    /// Backspace and Delete pick their range logically, not by visual caret
    /// motion: at the start of a soft-wrapped line Backspace takes the space
    /// before it, at the end of the line above Delete takes the next line's
    /// first letter, and in RTL and
    /// mixed text Backspace takes the last letter. Flip: `fn backspace` back on
    /// `previous_visual` → the wrapped and RTL cases stay unchanged.
    #[test]
    fn deletion_ranges_are_logical_at_soft_breaks_and_in_rtl() {
        let wrapped = || {
            TextEdit::new(
                "aaaa bbbb",
                TextParts {
                    style: TextStyle {
                        font_size: 20.0,
                        ..TextStyle::default()
                    },
                    sizing: TextSizing::AutoHeight(70.0),
                    ..TextParts::default()
                },
            )
        };
        let mut e = wrapped();
        assert_eq!(
            e.shaped.layout.lines().count(),
            2,
            "the fixture: bbbb wraps"
        );
        e.move_line_start(false);
        e.backspace();
        assert_eq!(e.content(), "aaaabbbb", "Home then Backspace on line 2");

        let mut e = wrapped();
        e.move_up(false);
        e.move_line_end(false);
        e.delete_forward();
        assert_eq!(
            e.content(),
            "aaaa bbb",
            "End on line 1 sits past its trailing space; Delete takes the first b"
        );

        let mut e = editor("ابت");
        e.backspace();
        assert_eq!(e.content(), "اب");
        e.move_line_start(false);
        e.delete_forward();
        assert_eq!(e.content(), "ب");

        let mut e = editor("abc ابت");
        e.backspace();
        assert_eq!(e.content(), "abc اب");
        e.delete_word_back();
        assert_eq!(e.content(), "abc ");
    }

    #[test]
    fn delete_forward_at_the_end_is_a_no_op() {
        let mut e = editor("ab");
        e.delete_forward();
        assert_eq!(e.content(), "ab");
        e.move_left(false, false);
        e.delete_forward();
        assert_eq!(e.content(), "a");
    }

    #[test]
    fn vertical_movement_crosses_lines() {
        let mut e = editor("first\nsecond");
        e.move_up(false);
        e.move_line_start(false);
        e.insert(">");
        assert_eq!(e.content(), ">first\nsecond");
    }

    #[test]
    fn clicking_positions_the_caret_at_that_point() {
        let mut e = editor("wide enough to click into");
        e.click(Point::new(-100.0, 5.0));
        e.insert("[");
        assert!(e.content().starts_with('['), "got {:?}", e.content());

        e.click(Point::new(10_000.0, 5.0));
        e.insert("]");
        assert!(e.content().ends_with(']'), "got {:?}", e.content());
    }

    #[test]
    fn double_click_selects_a_word() {
        let mut e = editor("alpha beta gamma");
        e.click(Point::new(0.0, 5.0));
        e.select_word_at(Point::new(2.0, 5.0));
        assert!(e.has_selection());
        e.insert("X");
        assert!(
            e.content().starts_with('X') && e.content().contains("beta"),
            "expected only the first word replaced, got {:?}",
            e.content()
        );
    }

    #[test]
    fn caret_rect_rises_a_line_when_the_caret_does() {
        let mut e = editor("line one\nline two");
        e.move_line_start(false);
        let on_second = e.caret_rect(1.0);
        e.move_up(false);
        let on_first = e.caret_rect(1.0);
        assert!(
            on_first.y0 < on_second.y0,
            "caret should rise a line: {on_first:?} vs {on_second:?}"
        );
    }

    #[test]
    fn selection_rects_appear_only_when_something_is_selected() {
        let mut e = editor("highlight me");
        assert!(e.selection_rects().is_empty());
        e.select_all();
        assert!(!e.selection_rects().is_empty());
    }

    #[test]
    fn editing_reshapes_so_the_box_follows_the_content() {
        let mut e = editor("i");
        let narrow = e.text_layout().size.width;
        e.insert("mmmmmmmmmm");
        assert!(
            e.text_layout().size.width > narrow,
            "layout must be rebuilt after an edit"
        );
    }

    #[test]
    fn restyle_keeps_the_caret_and_reshapes() {
        let mut e = editor("abc");
        e.move_left(false, false);
        let before = e.text_layout().size.width;
        e.restyle(TextParts {
            style: TextStyle {
                font_size: 80.0,
                ..TextStyle::default()
            },
            ..TextParts::default()
        });
        assert!(e.text_layout().size.width > before);
        e.insert("X");
        assert_eq!(e.content(), "abXc", "caret survived the restyle");
    }

    // --- styling a range while editing ------------------------------------

    #[test]
    fn styling_a_selection_records_a_span_and_reshapes() {
        let mut e = editor("hello world");
        e.click(Point::new(0.0, 5.0));
        e.select_word_at(Point::new(2.0, 5.0));
        let before = e.text_layout().size.width;
        e.style_selection(CharAttr::Weight(900));
        assert!(!e.spans().is_empty(), "the span should have been recorded");
        assert!(
            e.text_layout().size.width > before,
            "the bolder word should be wider"
        );
    }

    #[test]
    fn styling_an_empty_caret_applies_to_the_next_thing_typed() {
        // "Bold, then type" is the only exception to inherit-from-the-left.
        let mut e = editor("ab");
        e.style_selection(CharAttr::Weight(900));
        assert!(e.spans().is_empty(), "nothing to style yet");
        e.insert("X");
        let spans = e.spans().as_slice();
        assert_eq!(spans.len(), 1, "got {spans:?}");
        assert_eq!(spans[0].range(), 2..3);
    }

    #[test]
    fn a_pending_style_does_not_survive_moving_the_caret() {
        let mut e = editor("ab");
        e.style_selection(CharAttr::Weight(900));
        e.move_left(false, false);
        e.insert("X");
        assert!(
            e.spans().is_empty(),
            "the pending style belonged to where the caret was"
        );
    }

    #[test]
    fn typing_inside_a_styled_run_inherits_it() {
        let mut e = editor("bold");
        e.select_all();
        e.style_selection(CharAttr::Weight(900));
        e.move_line_end(false);
        e.insert("er");
        assert_eq!(e.content(), "bolder");
        assert_eq!(
            e.spans().as_slice()[0].range(),
            0..6,
            "the run grows over what was typed at its edge"
        );
    }

    /// Typing over a selection takes the style of its first byte, not of a run inside it.
    /// flip: `insert` re-basing with `Spans::edited` → fails at the empty spans.
    #[test]
    fn typing_over_a_selection_takes_its_first_bytes_style() {
        let mut e = editor("small teams!");
        e.select_range(6..11);
        e.style_selection(CharAttr::Weight(900));
        e.select_range(0..11);
        e.insert("s");
        assert_eq!(e.content(), "s!");
        assert!(
            e.spans().is_empty(),
            "the typed byte is regular like `small`: {:?}",
            e.spans().as_slice()
        );
    }

    /// A `\r\n` pair is one line break, not two.
    ///
    /// flip: `insert` as a plain copy → only the CRLF case fails; the lone-CR case shows the `\r` is not swallowed
    #[test]
    fn a_crlf_pair_is_one_line_break_not_two() {
        let height = |c: &str| {
            let mut e = editor("");
            e.insert(c);
            e.text_layout().size.height
        };
        let one = height("ab");
        let two = height("a\nb");
        assert!(
            two > one,
            "the fixture: a bare newline already breaks the line"
        );

        assert_eq!(height("a\r\nb"), two, "a CRLF pair is one break");
        assert_eq!(
            height("a\rb"),
            two,
            "and a lone CR is still a break, not nothing"
        );
        assert_eq!(
            height("a\nb\nc"),
            two + (two - one),
            "three lines, for scale"
        );
    }

    // --- what a cut and a copy take ---------------------------------------

    /// A cut hands back exactly what it removed and a bare caret cuts `None`, so an
    /// empty cut never overwrites the system clipboard.
    ///
    /// flip: `cut` returning `Some(String::new())` for an empty range → only the `None` assertion fails
    #[test]
    fn cutting_a_selection_returns_it_and_a_bare_caret_returns_nothing() {
        let mut e = editor("hello world");
        e.select_all();
        assert_eq!(e.selected_text(), "hello world", "the fixture is selected");

        assert_eq!(e.cut().as_deref(), Some("hello world"));
        assert_eq!(e.content(), "");
        assert!(!e.has_selection(), "a cut leaves a caret, not a selection");

        assert_eq!(e.cut(), None, "there is nothing left to cut");
        assert_eq!(e.selected_text(), "", "and nothing to copy either");
    }

    /// A cut must not eat a pending style. `drag_to` is the only mover that does not
    /// call `caret_moved`, so it is the only route to a selection with a pending style.
    ///
    /// flip: `cut` as `insert("")` → fails at the last assertion (0 spans)
    #[test]
    fn a_cut_keeps_a_pending_style_where_an_insert_would_eat_it() {
        let mut e = editor("ab");
        e.click(Point::new(0.0, 5.0));
        e.style_selection(CharAttr::Weight(900));
        e.drag_to(Point::new(500.0, 5.0));
        assert_eq!(
            e.selected_text(),
            "ab",
            "the fixture holds a selection *and* a pending style"
        );
        assert!(e.spans().is_empty(), "the style is pending, not applied");

        assert_eq!(e.cut().as_deref(), Some("ab"));
        e.insert("X");
        assert_eq!(
            e.spans().as_slice().len(),
            1,
            "the pending bold outlived the cut and landed on what was typed next"
        );
    }

    /// The caret sits under the ink inside a paragraph indent (block and first-line):
    /// `caret_rect` corrects for the start edge `Cursor::geometry` omits.
    ///
    /// flip: removing the correction in `caret_rect` → the caret moves 0 instead of +60
    #[test]
    fn the_caret_sits_inside_a_paragraph_indent() {
        let content = "one two\nthree";
        for (attr, why) in [
            (
                crate::typography::ParaAttr::IndentStart(Length::Px(60.0)),
                "a block indent",
            ),
            (
                crate::typography::ParaAttr::Indent(Length::Px(60.0)),
                "a first-line indent, which used to follow for free",
            ),
        ] {
            let mut edit = TextEdit::new(
                content,
                TextParts {
                    style: TextStyle {
                        font_size: 20.0,
                        line_height: Some(Length::Em(1.0)),
                        ..TextStyle::default()
                    },
                    sizing: TextSizing::AutoHeight(400.0),
                    ..TextParts::default()
                },
            );
            edit.move_up(false);
            edit.move_line_start(false);
            assert_eq!(
                edit.selected_range(),
                0..0,
                "{why}: at the start of line one"
            );
            let flush = edit.caret_rect(1.0).x0;
            edit.style_paragraph(attr);
            let indented = edit.caret_rect(1.0).x0;
            assert!(
                (indented - flush - 60.0).abs() < 0.01,
                "{why}: the caret went from {flush} to {indented}, wanted +60"
            );
            edit.move_down(false);
            edit.move_line_start(false);
            assert!(
                (edit.caret_rect(1.0).x0 - flush).abs() < 0.01,
                "{why}: paragraph two should be where it was"
            );
        }
    }

    /// The selection highlight needs no indent correction: `Selection::geometry`
    /// already adds `inline_min_coord`, so correcting it too would push it one indent
    /// right. It must agree with the corrected caret.
    #[test]
    fn the_selection_highlight_already_follows_an_indent() {
        let mut edit = TextEdit::new(
            "one two\nthree",
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.0)),
                    ..TextStyle::default()
                },
                sizing: TextSizing::AutoHeight(400.0),
                ..TextParts::default()
            },
        );
        edit.move_up(false);
        edit.move_line_start(false);
        edit.move_line_end(true);
        let flush = edit.selection_rects();
        assert_eq!(flush.len(), 1, "one line selected: {flush:?}");
        edit.style_paragraph(crate::typography::ParaAttr::IndentStart(Length::Px(60.0)));
        let indented = edit.selection_rects();
        assert_eq!(indented.len(), 1, "{indented:?}");
        assert!(
            (indented[0].x0 - flush[0].x0 - 60.0).abs() < 0.01,
            "the highlight moves with the ink on its own: {} to {}",
            flush[0].x0,
            indented[0].x0
        );
        edit.move_line_start(false);
        assert!(
            (edit.caret_rect(1.0).x0 - indented[0].x0).abs() < 0.01,
            "the caret and the highlight have to agree about the line's start edge"
        );
    }

    /// Moving down inside an indented paragraph keeps the column: parley seeds the
    /// sticky column from `Cursor::geometry` but lands with `Cursor::from_point`,
    /// which reads the start edge, so each Down would drift one indent left.
    #[test]
    fn moving_down_inside_an_indented_paragraph_keeps_the_column() {
        let mut edit = TextEdit::new(
            "alpha bravo charlie delta echo foxtrot golf hotel",
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.0)),
                    ..TextStyle::default()
                },
                sizing: TextSizing::AutoHeight(260.0),
                ..TextParts::default()
            },
        );
        edit.style_paragraph(crate::typography::ParaAttr::IndentStart(Length::Px(60.0)));
        edit.move_up(false);
        edit.move_up(false);
        edit.move_up(false);
        edit.move_line_start(false);
        for _ in 0..6 {
            edit.move_right(false, false);
        }
        let from = edit.caret_rect(1.0);
        edit.move_down(false);
        let to = edit.caret_rect(1.0);
        assert!(to.y0 > from.y0, "it should be a line down: {from:?} {to:?}");
        assert!(
            (to.x0 - from.x0).abs() < 12.0,
            "the column should be held across the move, not pulled left by the \
             indent: {} to {}",
            from.x0,
            to.x0
        );
        assert!(
            to.x0 > 60.0,
            "and certainly not left of the indent itself: {}",
            to.x0
        );
    }

    /// Vertical motion survives paragraph spacing, the only thing that makes layout
    /// space (`caret_line_index`) differ from local space (`caret_rect` through the
    /// `YMap`, which is keyed on line-box tops, not ink).
    #[test]
    fn vertical_motion_survives_paragraph_spacing() {
        let mut edit = TextEdit::new(
            "one\ntwo\nsix",
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.0)),
                    ..TextStyle::default()
                },
                paragraph: ParagraphStyle {
                    spacing: Length::Px(40.0),
                    ..ParagraphStyle::default()
                },
                sizing: TextSizing::AutoHeight(400.0),
                ..TextParts::default()
            },
        );
        edit.move_line_start(false);
        assert_eq!(edit.selected_range(), 8..8, "the third paragraph");
        edit.move_up(false);
        assert_eq!(edit.selected_range(), 4..4, "up one line, not two");
        edit.move_up(false);
        assert_eq!(edit.selected_range(), 0..0);
        let mut tops = Vec::new();
        for _ in 0..3 {
            tops.push(edit.caret_rect(1.0).y0);
            edit.move_down(false);
        }
        for pair in tops.windows(2) {
            let step = pair[1] - pair[0];
            assert!(
                (step - 60.0).abs() < 1.0,
                "a 20pt line and a 40pt gap: got {step} from {tops:?}"
            );
        }

        // The highlight takes two shifts (top and bottom) and must not reach up
        // through the gap.
        edit.move_up(false);
        edit.move_line_start(false);
        edit.move_line_end(true);
        let rects = edit.selection_rects();
        assert_eq!(rects.len(), 1, "one line selected: {rects:?}");
        assert!(
            rects[0].height() < 30.0,
            "a 20pt line's highlight must not reach up through the 40pt gap above \
             it: {:?}",
            rects[0]
        );
    }

    /// The sticky column survives a short line: walking down through it must not pull
    /// the caret in (the job `Selection::h_pos` did before `move_line`).
    #[test]
    fn a_short_line_does_not_pull_the_column_in() {
        let mut edit = TextEdit::new(
            "aaaaaaaaaaaa\nbb\ncccccccccccc",
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.0)),
                    ..TextStyle::default()
                },
                sizing: TextSizing::AutoHeight(400.0),
                ..TextParts::default()
            },
        );
        edit.move_up(false);
        edit.move_up(false);
        edit.move_line_end(false);
        assert_eq!(edit.selected_range(), 12..12, "the end of the first line");
        edit.move_down(false);
        assert_eq!(
            edit.selected_range(),
            15..15,
            "the short middle line can only offer its end"
        );
        edit.move_down(false);
        // Asserted on the byte offset: twelve `c`s and twelve `a`s measure
        // differently, so an x tolerance would hide the bug.
        assert_eq!(
            edit.selected_range(),
            28..28,
            "the column the first line was in has to survive the short one, or the \
             caret comes back two characters in rather than twelve"
        );
    }

    /// The panel's write path below the app crate: `paragraph_range` and
    /// `style_paragraph` agree about the range, and the re-shape puts the indent
    /// where the caret was.
    #[test]
    fn styling_the_paragraph_under_the_caret_indents_that_paragraph_only() {
        let content = "one\ntwo\nsix";
        let mut edit = TextEdit::new(
            content,
            TextParts {
                style: TextStyle {
                    font_size: 20.0,
                    line_height: Some(Length::Em(1.0)),
                    ..TextStyle::default()
                },
                sizing: TextSizing::AutoHeight(300.0),
                ..TextParts::default()
            },
        );
        edit.move_up(false);
        edit.move_line_start(false);
        assert_eq!(edit.paragraph_range(), 4..8, "the caret is in the second");

        edit.style_paragraph(crate::typography::ParaAttr::IndentStart(Length::Px(50.0)));
        let lines: Vec<f64> = edit
            .text_layout()
            .runs
            .iter()
            .map(|r| f64::from(r.glyphs[0].x))
            .collect();
        assert_eq!(lines.len(), 3, "one run per line: {lines:?}");
        assert!((lines[0] - 0.0).abs() < 0.01, "{lines:?}");
        assert!(
            (lines[1] - 50.0).abs() < 0.01,
            "only the paragraph under the caret should have moved: {lines:?}"
        );
        assert!((lines[2] - 0.0).abs() < 0.01, "{lines:?}");
        assert_eq!(edit.selected_range(), 4..4);
    }

    /// A later paragraph's indent stays on it through both edit paths (`replace` via
    /// the deletes, and `insert`), each of which re-bases on its own. The exact range
    /// is asserted because a containment check passes without the re-basing.
    #[test]
    fn editing_one_paragraph_keeps_a_later_paragraphs_indent_on_it() {
        let content = "first\nsecond";
        let second = content.find('\n').expect("two paragraphs") + 1;
        let mut p = TextParts {
            style: TextStyle {
                font_size: 20.0,
                ..TextStyle::default()
            },
            sizing: TextSizing::AutoHeight(300.0),
            ..TextParts::default()
        };
        p.para_spans.set(
            second..content.len(),
            crate::typography::ParaAttr::IndentStart(Length::Px(50.0)),
            &p.paragraph,
        );
        let mut edit = TextEdit::new(content, p);
        let span_over_paragraph_two = |e: &TextEdit| {
            let range = e.para_spans().as_slice()[0].range();
            let starts = paragraph_starts(e.content());
            assert_eq!(starts.len(), 2, "still two paragraphs: {starts:?}");
            assert!(
                range.contains(&starts[1]),
                "paragraph two starts at byte {} and its override covers {range:?} \
                 — a paragraph reads its style at its first byte, so this is the \
                 whole of whether the indent survived",
                starts[1]
            );
            range
        };

        edit.move_up(false);
        edit.move_line_start(false);
        edit.move_line_end(true);
        edit.backspace();
        assert_eq!(
            edit.content(),
            "\nsecond",
            "the first paragraph is empty now"
        );
        assert_eq!(span_over_paragraph_two(&edit), 1..7);

        edit.insert("ab");
        assert_eq!(edit.content(), "ab\nsecond");
        assert_eq!(span_over_paragraph_two(&edit), 3..9);
    }
}
