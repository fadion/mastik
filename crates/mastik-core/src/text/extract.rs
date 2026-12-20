//! parley → renderable: a shaped layout flattened into the [`TextLayout`] the
//! renderer draws ([`extract()`]), and into the per-line runs the exporters write
//! ([`export_lines`]), with the list markers and the truncation ellipsis both add.

use super::*;

/// One run of a text node as an exporter needs it: the characters and their style.
///
/// It owns its substring because the characters are already case-transformed.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRun {
    /// The characters, case-transformed as the canvas drew them.
    pub text: String,
    /// The style these characters carry.
    pub style: TextStyle,
    /// The family the face that drew them gives itself in its own file, when that
    /// is not `style`'s family: a script fallback, a stand-in, or Inter for a family
    /// nothing has. A run is cut wherever this changes.
    pub face: Option<String>,
    /// The file and face that drew them, `None` for text no glyph run covers. A
    /// run is cut wherever this changes too: one family's subset files all give
    /// themselves the family's name, so only the file tells them apart.
    pub file: Option<FaceFile>,
}

/// A font file by its blob's id, and the face's index within it.
pub type FaceFile = (u64, u32);

/// Whether face `index` of font file `data` maps `c` to a glyph of its own.
pub fn face_covers(data: &[u8], index: u32, c: char) -> bool {
    use skrifa::MetadataProvider as _;
    skrifa::FontRef::from_index(data, index)
        .ok()
        .and_then(|face| face.charmap().map(c))
        .is_some_and(|g| g != skrifa::GlyphId::NOTDEF)
}

/// The family a face's own `name` table gives it — the typographic family, else
/// the family — which is the name a font database built from the file finds it by.
fn file_family(font: &FontData) -> Option<String> {
    let face = skrifa::FontRef::from_index(font.data.as_ref(), font.index).ok()?;
    localized_name(&face, skrifa::string::StringId::TYPOGRAPHIC_FAMILY_NAME)
        .or_else(|| localized_name(&face, skrifa::string::StringId::FAMILY_NAME))
}

/// One line of a text node, as an exporter needs to place it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportLine {
    /// The line's left edge in text-local space, with alignment, indent and
    /// justification already in it.
    pub x: f64,
    /// The line's baseline in text-local space.
    pub baseline: f64,
    /// Its runs, in logical order.
    pub runs: Vec<ExportRun>,
}

/// A text node's content as the shaper broke it: one [`ExportLine`] per line, each
/// carrying its runs, a style run cut where the face drawing it changes
/// ([`ExportRun::face`]).
///
/// For the exporters, not the render path: SVG needs one `<text>` per line with
/// `<tspan>`s for its runs, which the cached [`TextLayout`] cannot give (glyph ids
/// do not map back to characters). [`cased_text`] preserves byte length, so the
/// cased text and `content` share one index space.
pub fn export_lines(parts: TextRef<'_>) -> Vec<ExportLine> {
    let shaped = shape(parts);
    // Recomputed rather than carried in `Shaped`, keeping the allocation off the cached path.
    let spans = parts.spans.runs(parts.style, parts.content.len());
    let cased = cased_text(parts.content, &spans);
    let text: &str = cased.as_deref().unwrap_or(parts.content);

    let ymap = &shaped.ymap;
    let justify = (parts.paragraph.align == TextAlign::Justify)
        .then_some(parts.paragraph.justify_last)
        .filter(|j| *j != JustifyLast::Start);
    let line_count = shaped.layout.len();
    let markers = ListMarkers::of(parts);
    // A face's family by blob id: read once, not once per glyph run.
    let mut names: HashMap<u64, Option<String>> = HashMap::new();
    let mut paragraph = 0_usize;
    let mut first_line = true;
    let mut lines: Vec<ExportLine> = Vec::new();
    // The last laid line's left and right ends, for the ellipsis's room.
    let mut last_ends: Option<(f64, f64)> = None;
    for (index, line) in shaped.layout.lines().enumerate() {
        // A marker is a line of its own: tspans flow, so one inside the line would
        // sit against the first word. Its x is the left edge (`ListMarkers::at` gives the right).
        if let Some(markers) = markers.as_ref().filter(|_| first_line)
            && let Some((text, style, right)) = markers.at(paragraph)
        {
            lines.push(ExportLine {
                x: right - marker_advance(&style, &text),
                baseline: ymap.to_local_on_line(f64::from(line.metrics().baseline), index),
                runs: vec![ExportRun {
                    text,
                    style,
                    face: None,
                    file: None,
                }],
            });
        }
        if line.break_reason() == BreakReason::Explicit {
            paragraph += 1;
            first_line = true;
        } else {
            first_line = false;
        }
        // The same justification shift `extract` applies to a justified paragraph's last line.
        let dx = justify
            .filter(|_| index + 1 == line_count || line.break_reason() == BreakReason::Explicit)
            .map(|j| justify_shift(&line, j))
            .unwrap_or(0.0);
        // The leftmost glyph run is the line's left edge; `offset` includes `Layout::align`.
        let x = line
            .items()
            .filter_map(|item| match item {
                PositionedLayoutItem::GlyphRun(g) => Some(f64::from(g.offset())),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min);
        if !x.is_finite() {
            continue;
        }
        if index + 1 == line_count {
            // The last glyph run's end, as `extract` reads the line's right end.
            let right = line
                .items()
                .filter_map(|item| match item {
                    PositionedLayoutItem::GlyphRun(g) => {
                        Some(f64::from(g.offset()) + f64::from(g.advance()))
                    }
                    _ => None,
                })
                .last();
            last_ends = right.map(|r| (x + dx, r + dx));
        }
        let span = line.text_range();
        // The line's glyph runs in text order, each with the family its face names
        // itself and its file: where a run's characters change face, the run is cut.
        let mut drawn: Vec<(Range<usize>, Option<String>, Option<FaceFile>)> = line
            .items()
            .filter_map(|item| match item {
                PositionedLayoutItem::GlyphRun(g) => {
                    let font = g.run().font();
                    let name = names
                        .entry(font.data.id())
                        .or_insert_with(|| file_family(font))
                        .clone();
                    Some((
                        g.run().text_range(),
                        name,
                        Some((font.data.id(), font.index)),
                    ))
                }
                _ => None,
            })
            .collect();
        drawn.sort_by_key(|(r, ..)| r.start);
        let mut runs: Vec<ExportRun> = Vec::new();
        for (range, style) in &spans {
            let piece = range.start.max(span.start)..range.end.min(span.end);
            if piece.start >= piece.end {
                continue;
            }
            for (cut, face, file) in faces_over(&piece, &drawn, &style.font_family) {
                // Guarded rather than indexed: a non-char-edge boundary would panic.
                let Some(slice) = text.get(cut) else {
                    continue;
                };
                runs.push(ExportRun {
                    text: slice.to_owned(),
                    style: style.clone(),
                    face,
                    file,
                });
            }
        }
        if runs.is_empty() {
            continue;
        }
        lines.push(ExportLine {
            x: x + dx,
            baseline: ymap.to_local_on_line(f64::from(line.metrics().baseline), index),
            runs,
        });
    }
    // The truncation ellipsis is appended to the last line's runs, not placed: tspans
    // flow. Its style is the one at the last visible byte, as in `extract`.
    if shaped.truncated
        && parts.block.overflow == TextOverflow::Ellipsis
        && let Some(last) = lines.last_mut()
        && let Some(visible_end) = shaped.layout.lines().last().map(|l| l.text_range().end)
    {
        let style = spans
            .iter()
            .rev()
            .find(|(r, _)| r.start < visible_end)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| parts.style.clone());
        // The room `extract` makes, so the `…` ends where the canvas's does.
        if let (Some(w), Some((left, right))) = (parts.sizing.wrap_width(), last_ends) {
            last.x -= ellipsis_room(&style, right, left, w);
        }
        last.runs.push(ExportRun {
            text: "…".into(),
            style,
            face: None,
            file: None,
        });
    }
    lines
}

/// How far left a truncated last line moves to make room for its ellipsis in
/// a box `wrap` wide: the line runs `left..right`, the `…` set in `style`.
/// Never past the line's own left edge, or a narrow box drags the ink out of
/// the node. One rule for [`extract()`] and [`export_lines`], so the canvas and
/// the SVG put the line and its `…` in one place.
fn ellipsis_room(style: &TextStyle, right: f64, left: f64, wrap: f64) -> f64 {
    (right + marker_advance(style, ELLIPSIS) - wrap)
        .min(left)
        .max(0.0)
}

/// `piece` cut where the face drawing it changes, by the line's glyph runs
/// (`drawn`, in text order, each with its face's own family and its file), each
/// cut with that family when it is not `family`, and with its file. Text no glyph
/// run covers keeps `family` and no file; neighbouring cuts of one file are one.
pub(super) fn faces_over(
    piece: &Range<usize>,
    drawn: &[(Range<usize>, Option<String>, Option<FaceFile>)],
    family: &str,
) -> Vec<(Range<usize>, Option<String>, Option<FaceFile>)> {
    let other = |name: &Option<String>| {
        name.as_ref()
            .filter(|n| !n.eq_ignore_ascii_case(family))
            .cloned()
    };
    let mut out: Vec<(Range<usize>, Option<String>, Option<FaceFile>)> = Vec::new();
    let mut push = |cut: Range<usize>, face: Option<String>, file: Option<FaceFile>| {
        if cut.start >= cut.end {
            return;
        }
        match out.last_mut() {
            Some((last, f, k)) if *f == face && *k == file && last.end == cut.start => {
                last.end = cut.end;
            }
            _ => out.push((cut, face, file)),
        }
    };
    let mut at = piece.start;
    for (range, name, file) in drawn {
        let start = range.start.max(at);
        let end = range.end.min(piece.end);
        if start >= end {
            continue;
        }
        push(at..start, None, None);
        push(start..end, other(name), *file);
        at = end;
    }
    push(at..piece.end, None, None);
    out
}

/// Flatten a shaped layout into the box, glyph runs and decoration ink the
/// renderer draws.
pub(super) fn extract(shaped: &Shaped, parts: TextRef<'_>) -> TextLayout {
    // The one map, as the hit test reads it (see [`y_map`]).
    let ymap = &shaped.ymap;

    let justify = (parts.paragraph.align == TextAlign::Justify)
        .then_some(parts.paragraph.justify_last)
        .filter(|j| *j != JustifyLast::Start);

    let mut runs: Vec<GlyphRun> = Vec::new();
    let mut decorations: Vec<DecorationInk> = Vec::new();
    // Which bands are underlines, in push order — `skip_ink` cannot recover that from geometry.
    let mut underlines: Vec<usize> = Vec::new();
    let mut last_line_end: Option<(f64, f64, usize)> = None;
    // Where the last line's ink starts in `runs` and `decorations`, and how far left
    // it reaches: the ellipsis makes room by moving that line (§15 D610).
    let mut last_line_from = (usize::MAX, usize::MAX, f64::INFINITY);
    // Taken here because the `decoration_ink` calls below run only for decorations that exist.
    let mut decoration_sizes: Option<(f64, f64)> = None;
    let mut auto_line_ratio: Option<f64> = None;
    let mut line_ratios: Vec<(Range<usize>, f64)> = Vec::new();

    // List markers ride this walk (a third `Explicit` counter would be a third thing
    // to keep in agreement, §15 D163); shaping happens afterwards.
    let markers = ListMarkers::of(parts);
    let mut paragraph_heads: Vec<(usize, f64)> = Vec::new();
    let mut paragraph = 0_usize;
    let mut first_line = true;

    let line_count = shaped.layout.len();
    let mut baselines: Vec<f64> = Vec::with_capacity(line_count);
    for (index, line) in shaped.layout.lines().enumerate() {
        // Mapped by its line, as the caret is: under tight leading a baseline can
        // pass the next line's box top, where `to_local` would add its spacing.
        let baseline = ymap.to_local_on_line(f64::from(line.metrics().baseline), index);
        baselines.push(baseline);
        if markers.is_some() && first_line {
            paragraph_heads.push((paragraph, baseline));
        }
        if line.break_reason() == BreakReason::Explicit {
            paragraph += 1;
            first_line = true;
        } else {
            first_line = false;
        }
        let dx = justify
            .filter(|_| index + 1 == line_count || line.break_reason() == BreakReason::Explicit)
            .map(|j| justify_shift(&line, j))
            .unwrap_or(0.0);
        if index + 1 == line_count {
            last_line_from = (runs.len(), decorations.len(), f64::INFINITY);
        }
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            decoration_sizes.get_or_insert_with(|| {
                let m = run.metrics();
                (f64::from(m.underline_size), f64::from(m.strikethrough_size))
            });
            if run.font_size() > 0.0 {
                // `descent` is positive here: parley flips the face's sign.
                let m = run.metrics();
                let ratio =
                    f64::from(m.ascent + m.descent + m.leading) / f64::from(run.font_size());
                auto_line_ratio.get_or_insert(ratio);
                line_ratios.push((run.text_range(), ratio));
            }
            // `DEFAULT_RUN` is out of range on purpose: it resolves to the defaults.
            let style = shaped
                .runs
                .get(glyph_run.style().brush as usize)
                .map(|(_, s)| s)
                .unwrap_or(parts.style);
            // Baseline shift is a draw offset, not a metric, so the line box does not grow.
            let shift = style.baseline_shift.resolve(style.font_size);
            let baseline = ymap.to_local_on_line(f64::from(glyph_run.baseline()), index) - shift;
            let glyphs: Vec<Glyph> = glyph_run
                .positioned_glyphs()
                .map(|g| Glyph {
                    id: g.id,
                    x: g.x + dx as f32,
                    // Re-based on the mapped baseline, which moves the whole run.
                    y: (f64::from(g.y) - f64::from(glyph_run.baseline()) + baseline) as f32,
                    // Flat here; only `bend` writes this.
                    rot: 0.0,
                })
                .collect();
            let x0 = f64::from(glyph_run.offset()) + dx;
            let x1 = x0 + f64::from(glyph_run.advance());
            if let Some(ink) = decoration_ink(
                glyph_run.style().underline.as_ref(),
                style.underline.as_ref(),
                run.metrics().underline_offset,
                run.metrics().underline_size,
                baseline,
                x0,
                x1,
                style.color,
            ) {
                // Skip-ink off means not listing the band (§15 D357).
                if style.underline.as_ref().is_some_and(|d| d.skip_ink) {
                    underlines.push(decorations.len());
                }
                decorations.push(ink);
            }
            if let Some(ink) = decoration_ink(
                glyph_run.style().strikethrough.as_ref(),
                style.strikethrough.as_ref(),
                run.metrics().strikethrough_offset,
                run.metrics().strikethrough_size,
                baseline,
                x0,
                x1,
                style.color,
            ) {
                decorations.push(ink);
            }
            if index + 1 == line_count {
                // The third field is the last visible byte, which says whose type the
                // ellipsis is set in. `line.text_range()`, not `run.text_range()`: a
                // parley run spans every line it was broken over.
                last_line_end = Some((x1, baseline, line.text_range().end));
                last_line_from.2 = last_line_from.2.min(x0);
            }
            runs.push(GlyphRun {
                font: run.font().clone(),
                font_size: run.font_size(),
                coords: run.normalized_coords().to_vec(),
                glyphs,
                color: style.color,
            });
        }
    }

    // Taken before the markers are appended: the ellipsis shift must not move one.
    let last_line_to = runs.len();

    if let Some(markers) = &markers {
        for (paragraph, baseline) in paragraph_heads {
            let Some((text, style, right)) = markers.at(paragraph) else {
                continue;
            };
            if let Some(run) = marker_run(&style, &text, right, baseline) {
                runs.push(run);
            }
        }
    }

    if shaped.truncated
        && parts.block.overflow == TextOverflow::Ellipsis
        && let Some((x, baseline, visible_end)) = last_line_end
    {
        // The style at the last drawn byte (§15 D490): a span in the invisible tail
        // must not restyle the ellipsis. Not containment: that byte can fall in a gap
        // between spans.
        let style = shaped
            .runs
            .iter()
            .rev()
            .find(|(r, _)| r.start < visible_end)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| parts.style.clone());
        // The line makes room for the ellipsis (§15 D610): clamping the glyph's x alone
        // pushed the `…` over the last characters under `Center` and `End`. `Start`
        // ends short of the box, so nothing moves. The ellipsis goes at the right
        // edge even for an RTL line (not fixed).
        let mut at = x;
        if let Some(w) = parts.sizing.wrap_width() {
            let over = ellipsis_room(&style, x, last_line_from.2, w);
            if over > 0.0 {
                let (from_run, from_decor, _) = last_line_from;
                for run in &mut runs[from_run..last_line_to] {
                    for g in &mut run.glyphs {
                        g.x -= over as f32;
                    }
                }
                // `skip_ink` runs below this block; above it the gaps would be stale by `over`.
                for ink in &mut decorations[from_decor..] {
                    let b = ink.band;
                    ink.band = Rect::new(b.x0 - over, b.y0, b.x1 - over, b.y1);
                }
                at = x - over;
            }
        }
        if let Some(run) = ellipsis_run(&style, at, baseline) {
            runs.push(run);
        }
    }

    // After the markers and the ellipsis, which are ink too.
    skip_ink(&runs, &mut decorations, &underlines);

    let mut out = TextLayout {
        size: shaped.size,
        origin: shaped.origin,
        untrimmed: shaped.untrimmed,
        runs,
        decorations,
        truncated: shaped.truncated,
        // Zero for an empty node, which the panel reads as "nothing resolved".
        line_height: shaped
            .layout
            .lines()
            .next()
            .map_or(0.0, |l| f64::from(l.metrics().line_height)),
        decoration_sizes,
        auto_line_ratio,
        line_ratios: {
            line_ratios.sort_by_key(|(r, _)| r.start);
            line_ratios
        },
        baselines,
        warp: None,
        ink: None,
        absent: shaped.absent.clone(),
    };
    // Last, and after `skip_ink` on purpose: the pipeline stays flat until here (see [`bend`]).
    if let Some(warp) = warp_for(parts, shaped) {
        bend(&mut out, warp);
    }
    // After the bend, which moves and turns every glyph.
    out.ink = layout_ink(&out);
    out
}

/// [`TextLayout::ink`]. Each distinct glyph is outlined once per run and its box
/// is placed, turned with the glyph, at every use.
fn layout_ink(layout: &TextLayout) -> Option<Rect> {
    let mut ink: Option<Rect> = None;
    let mut add = |r: Rect| ink = Some(ink.map_or(r, |i| i.union(r)));
    for run in &layout.runs {
        let Some(face) = RunFace::of(run) else {
            continue;
        };
        let mut memo: rustc_hash::FxHashMap<u32, Option<Rect>> = Default::default();
        for g in &run.glyphs {
            let Some(b) = *memo.entry(g.id).or_insert_with(|| face.outline_box(g.id)) else {
                continue;
            };
            let (x, y) = (f64::from(g.x), f64::from(g.y));
            if g.rot == 0.0 {
                add(b + Vec2::new(x, y));
            } else {
                let turn =
                    kurbo::Affine::translate((x, y)) * kurbo::Affine::rotate(f64::from(g.rot));
                add(turn.transform_rect_bbox(b));
            }
        }
    }
    for d in &layout.decorations {
        // A wavy band swings one thickness either side of its own (the
        // renderer's `wave`); the other styles stay inside it.
        let swing = match d.style {
            LineStyle::Wavy => d.band.height(),
            _ => 0.0,
        };
        let band = d.band.inflate(0.0, swing);
        match &layout.warp {
            None => add(band),
            Some(w) => {
                let bent = w.warp(&band.to_path(0.1));
                if bent.elements().len() > 1 {
                    add(bent.bounding_box());
                }
            }
        }
    }
    ink
}

/// How far a justified paragraph's last line moves; it is translated, not re-spaced.
pub(super) fn justify_shift(line: &parley::Line<'_, RunIndex>, j: JustifyLast) -> f64 {
    let m = line.metrics();
    let width = f64::from(m.inline_max_coord - m.inline_min_coord);
    let ink = f64::from(m.advance - m.trailing_whitespace);
    let free = width - ink;
    if free <= 0.0 {
        return 0.0;
    }
    match j {
        JustifyLast::Start => 0.0,
        JustifyLast::Center => free / 2.0,
        JustifyLast::End => free,
    }
}

/// One decoration band, or `None` where the run carries no decoration.
///
/// `parley` supplies the geometry; our own attribute supplies the line style and
/// colour: the decoration's own, else `run_color`, else `None` for the fill stack.
#[allow(clippy::too_many_arguments)]
fn decoration_ink(
    resolved: Option<&parley::Decoration<RunIndex>>,
    ours: Option<&crate::typography::Decoration>,
    metric_offset: f32,
    metric_size: f32,
    baseline: f64,
    x0: f64,
    x1: f64,
    run_color: Option<Color>,
) -> Option<DecorationInk> {
    let resolved = resolved?;
    let ours = ours?;
    // Offsets are measured from the baseline upwards (parley's convention).
    let offset = f64::from(resolved.offset.unwrap_or(metric_offset));
    let size = f64::from(resolved.size.unwrap_or(metric_size)).max(0.0);
    let top = baseline - offset;
    Some(DecorationInk {
        band: Rect::new(x0.min(x1), top, x0.max(x1), top + size),
        style: ours.style,
        color: ours.color.or(run_color),
        // Filled in by [`skip_ink`], and only for underlines.
        gaps: Vec::new(),
    })
}

/// The list markers a text node draws, answered per paragraph.
///
/// Two passes walk these lines (`extract`, `export_lines`, §15 D81); one decision
/// here keeps them agreeing on which paragraph is an item, its number and gutter.
struct ListMarkers<'a> {
    parts: TextRef<'a>,
    paras: Paragraphs<'a>,
    /// The byte each paragraph starts at, to resolve an item's character style there.
    starts: Vec<usize>,
    /// The marker and its ordinal per paragraph — see [`Self::ordinals`].
    ordinals: Vec<Option<(ListMarker, usize)>>,
}

impl<'a> ListMarkers<'a> {
    /// `None`, with no allocation, when nothing in the node asks for a marker.
    fn of(parts: TextRef<'a>) -> Option<Self> {
        let wanted = parts.paragraph.marker.is_some()
            || parts
                .para_spans
                .as_slice()
                .iter()
                .any(|s| s.attr.kind() == ParaAttrKind::Marker);
        if !wanted {
            return None;
        }
        let paras = Paragraphs::new(parts);
        let starts = paragraph_starts(parts.content);
        let ordinals = Self::ordinals(&paras, starts.len());
        Some(ListMarkers {
            parts,
            paras,
            starts,
            ordinals,
        })
    }

    /// What each paragraph's marker draws, or `None` where it has no marker.
    ///
    /// Consecutive paragraphs belong to one list only if they ask for the same marker
    /// at the same level; anything else ends the run, and each run counts from one.
    /// One counter per open level ([`ParagraphStyle::level`]); going back out
    /// truncates the deeper ones, so `1, (a, b), 2, (a, b)` restarts each sublist.
    fn ordinals(paras: &Paragraphs<'_>, count: usize) -> Vec<Option<(ListMarker, usize)>> {
        let mut out = Vec::with_capacity(count);
        // `None` is a level skipped on the way in, which must not lend a count to a later item.
        let mut open: Vec<Option<(ListMarker, usize)>> = Vec::new();
        for index in 0..count {
            let style = paras.style(index);
            let Some(marker) = style.marker else {
                // A non-item ends every list at every level (see `ParagraphStyle::level`).
                open.clear();
                out.push(None);
                continue;
            };
            let level = usize::from(style.level);
            open.truncate(level + 1);
            if open.len() <= level {
                open.resize(level + 1, None);
            }
            let counter = &mut open[level];
            *counter = match *counter {
                Some((previous, n)) if previous == marker => Some((marker, n + 1)),
                // This level had not opened, or was a different list.
                _ => Some((marker, 1)),
            };
            out.push(*counter);
        }
        out
    }

    /// What paragraph `index` draws: the marker text, the character style to set it
    /// in, and the x its right edge lands on.
    fn at(&self, index: usize) -> Option<(String, TextStyle, f64)> {
        let (marker, n) = self.ordinals.get(index).copied().flatten()?;
        // Resolved at the item's first byte, so restyling an item takes its marker along.
        let last_byte = self.parts.content.len().saturating_sub(1);
        let start = self.starts.get(index).copied().unwrap_or(0).min(last_byte);
        let style = self.parts.spans.resolve(self.parts.style, start);
        // Against the node's font size, as `line_geometry` does; the item's own would split the gutters.
        let right = self
            .paras
            .style(index)
            .start_edge(self.parts.style.font_size);
        Some((marker.text(n), style, right))
    }
}

/// A list marker's own advance, for `export_lines`, whose `<text x>` names the
/// ink's left edge.
pub(super) fn marker_advance(style: &TextStyle, text: &str) -> f64 {
    let spans = CharSpans::default();
    let para_spans = ParaSpans::default();
    let paragraph = ParagraphStyle::default();
    let block = BlockStyle::default();
    let sizing = TextSizing::Auto;
    measure(TextRef {
        content: text,
        style,
        spans: &spans,
        para_spans: &para_spans,
        paragraph: &paragraph,
        block: &block,
        sizing: &sizing,
        // Flat: `bend` maps the finished layout, so bending here would bend twice.
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    })
    .width()
}

/// A shaped list marker, right-aligned so its right edge lands on `right`.
///
/// Right-aligned so `1.` and `10.` start their text in the same column. No gap
/// constant: the user sizes the gutter with `indent_start`. The marker follows
/// neither the paragraph's alignment nor its first-line indent.
fn marker_run(style: &TextStyle, text: &str, right: f64, baseline: f64) -> Option<GlyphRun> {
    let spans = CharSpans::default();
    let para_spans = ParaSpans::default();
    // The default carries no marker, so this cannot recurse.
    let paragraph = ParagraphStyle::default();
    let block = BlockStyle::default();
    let sizing = TextSizing::Auto;
    let shaped = shape(TextRef {
        content: text,
        style,
        spans: &spans,
        para_spans: &para_spans,
        paragraph: &paragraph,
        block: &block,
        sizing: &sizing,
        // Flat — see [`marker_advance`].
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    });
    let mut run = extract_flat(&shaped)?;
    let at = right - shaped.size.width;
    for g in &mut run.glyphs {
        g.x += at as f32;
        g.y += baseline as f32;
    }
    // The item's own ink; `extract_flat` leaves this `None` for the font picker.
    run.color = style.color;
    Some(run)
}

/// The truncation mark, named once because `extract` measures it and
/// [`ellipsis_run`] shapes it; two spellings would open a gap silently.
pub(super) const ELLIPSIS: &str = "…";

/// A shaped `…` placed at `at`, the end of a truncated line.
///
/// Shaped on its own so it never enters the byte space of the caret and spans.
fn ellipsis_run(style: &TextStyle, at: f64, baseline: f64) -> Option<GlyphRun> {
    let parts_style = style.clone();
    let spans = CharSpans::default();
    let para_spans = ParaSpans::default();
    let paragraph = ParagraphStyle::default();
    let block = BlockStyle::default();
    let sizing = TextSizing::Auto;
    let shaped = shape(TextRef {
        content: ELLIPSIS,
        style: &parts_style,
        spans: &spans,
        para_spans: &para_spans,
        paragraph: &paragraph,
        block: &block,
        sizing: &sizing,
        // Flat — see [`marker_advance`].
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    });
    let mut run = extract_flat(&shaped)?;
    for g in &mut run.glyphs {
        g.x += at as f32;
        g.y += baseline as f32;
    }
    // The ink of the type it follows, as in `marker_run` (§15 D490).
    run.color = style.color;
    Some(run)
}

/// The single glyph run of a trivially-shaped string, with its glyphs still at
/// the layout origin.
pub(super) fn extract_flat(shaped: &Shaped) -> Option<GlyphRun> {
    let line = shaped.layout.lines().next()?;
    for item in line.items() {
        let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
            continue;
        };
        let run = glyph_run.run();
        return Some(GlyphRun {
            font: run.font().clone(),
            font_size: run.font_size(),
            coords: run.normalized_coords().to_vec(),
            glyphs: glyph_run
                .positioned_glyphs()
                .map(|g| Glyph {
                    id: g.id,
                    x: g.x,
                    y: g.y - glyph_run.baseline(),
                    rot: 0.0,
                })
                .collect(),
            // A family preview draws in the picker's own text colour.
            color: None,
        });
    }
    None
}
