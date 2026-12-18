//! Shaping: the model's styles handed to parley, the lines broken against each
//! paragraph's measure (optical margins included), and the box and [`YMap`] the
//! shaped layout answers with ([`shape()`]).

use super::*;

// ---------------------------------------------------------------------------
// Model → parley
// ---------------------------------------------------------------------------

/// The concrete alignment a paragraph style asks for.
///
/// `Start`/`End` are resolved here under an explicit direction: parley infers the
/// base direction from content, so an empty RTL paragraph would align the wrong way.
fn parley_alignment(align: TextAlign, direction: TextDirection) -> Alignment {
    match (align, direction) {
        (TextAlign::Left, _) => Alignment::Left,
        (TextAlign::Right, _) => Alignment::Right,
        (TextAlign::Center, _) => Alignment::Center,
        (TextAlign::Justify, _) => Alignment::Justify,
        (TextAlign::Start, TextDirection::Auto) => Alignment::Start,
        (TextAlign::End, TextDirection::Auto) => Alignment::End,
        (TextAlign::Start, TextDirection::Ltr) => Alignment::Left,
        (TextAlign::Start, TextDirection::Rtl) => Alignment::Right,
        (TextAlign::End, TextDirection::Ltr) => Alignment::Right,
        (TextAlign::End, TextDirection::Rtl) => Alignment::Left,
    }
}

fn parley_line_height(style: &TextStyle) -> LineHeight {
    match style.line_height {
        // Auto: ascent + descent + leading, as CSS `normal`.
        None => LineHeight::MetricsRelative(1.0),
        Some(Length::Em(m)) => LineHeight::FontSizeRelative(m as f32),
        Some(Length::Px(v)) => LineHeight::Absolute(v as f32),
    }
}

fn parley_wrap(mode: crate::typography::WrapMode) -> parley::TextWrapMode {
    match mode {
        crate::typography::WrapMode::Wrap => parley::TextWrapMode::Wrap,
        crate::typography::WrapMode::NoWrap => parley::TextWrapMode::NoWrap,
    }
}

fn parley_word_break(b: crate::typography::WordBreak) -> parley::WordBreak {
    match b {
        crate::typography::WordBreak::Normal => parley::WordBreak::Normal,
        crate::typography::WordBreak::BreakAll => parley::WordBreak::BreakAll,
        crate::typography::WordBreak::KeepAll => parley::WordBreak::KeepAll,
    }
}

fn parley_overflow_wrap(o: crate::typography::OverflowWrap) -> parley::OverflowWrap {
    match o {
        crate::typography::OverflowWrap::Normal => parley::OverflowWrap::Normal,
        crate::typography::OverflowWrap::Anywhere => parley::OverflowWrap::Anywhere,
        crate::typography::OverflowWrap::BreakWord => parley::OverflowWrap::BreakWord,
    }
}

pub(super) fn parley_tag(tag: Tag) -> parley::setting::Tag {
    parley::setting::Tag::from_bytes(tag.to_u32().to_be_bytes())
}

/// The axis settings to shape a run with — the stored list, plus `opsz` when
/// that axis is on Auto.
///
/// The `opsz` synthesis is ours (CSS `font-optical-sizing: auto`; §15 D571). A
/// stored coordinate reaches the shaper raw (§15 D425); the synthesized value is
/// clamped with `axis.clamp`, not `f64::clamp`, which panics on a bad range.
pub(super) fn axis_settings(style: &TextStyle, axes: &[FontAxis]) -> Vec<FontVariation> {
    let mut out: Vec<FontVariation> = style
        .variations
        .iter()
        .map(|a| FontVariation::new(parley_tag(a.tag), a.value as f32))
        .collect();
    if style.optical_size_is_auto()
        && let Some(axis) = axes.iter().find(|a| a.tag == OPSZ)
    {
        let value = axis.clamp(style.font_size);
        out.push(FontVariation::new(parley_tag(OPSZ), value as f32));
    }
    // Italic on a face that slopes only through `slnt`: fontique's synthesis
    // writes `slnt = +14`, which is a backslant (the axis is counter-clockwise
    // positive) and clamps to 0 on the usual −15…0 range. Written here, after
    // synthesis in parley's order, so it wins; a hand-set `slnt` wins over this.
    if style.italic
        && !axes.iter().any(|a| a.tag == ITAL)
        && !style.variations.iter().any(|a| a.tag == SLNT)
        && let Some(axis) = axes.iter().find(|a| a.tag == SLNT)
    {
        let value = axis.clamp(-ITALIC_SLANT);
        out.push(FontVariation::new(parley_tag(SLNT), value as f32));
    }
    out
}

/// The lean, in degrees, a `slnt`-only face is given for italic — CSS's
/// synthesized oblique, and fontique's.
const ITALIC_SLANT: f64 = 14.0;

/// What every run of one text falls back to after its own family: the bundled
/// family, then the fallbacks of the scripts in the text (`font_stack`), its Han
/// by each run's locale beside the text's other `scripts`.
struct Fallback<'a> {
    family: &'a str,
    subsets: &'a BTreeSet<Subset>,
    scripts: &'a BTreeSet<Subset>,
}

/// Push one style's properties onto the builder — as defaults when `range` is
/// `None`, otherwise over that byte range — so the two sets cannot drift.
fn push_style(
    builder: &mut parley::RangedBuilder<'_, RunIndex>,
    style: &TextStyle,
    paragraph: &ParagraphStyle,
    fallback: &Fallback<'_>,
    axes: &[FontAxis],
    run_index: RunIndex,
    range: Option<Range<usize>>,
) {
    let mut props: Vec<StyleProperty<'_, RunIndex>> = Vec::with_capacity(20);
    // Requested family first, bundled Inter, then whatever draws the scripts both lack.
    let han = crate::fallback_fonts::han_subset(style.locale.as_deref(), fallback.scripts);
    let stack = font_stack(
        &style.font_family,
        fallback.subsets,
        Some(han),
        fallback.family,
    );
    props.push(StyleProperty::FontFamily(FontFamily::List(Cow::Owned(
        stack.iter().map(|f| FontFamilyName::named(f)).collect(),
    ))));
    props.push(StyleProperty::FontSize(style.font_size as f32));
    props.push(StyleProperty::FontWeight(FontWeight::new(
        style.weight as f32,
    )));
    props.push(StyleProperty::FontStyle(if style.italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    }));
    props.push(StyleProperty::FontVariations(
        parley::style::FontVariations::List(Cow::Owned(axis_settings(style, axes))),
    ));
    props.push(StyleProperty::FontFeatures(
        parley::style::FontFeatures::List(Cow::Owned(
            style
                .features
                .iter()
                .map(|f| FontFeature::new(parley_tag(f.tag), f.value))
                .collect(),
        )),
    ));
    props.push(StyleProperty::Locale(
        style
            .locale
            .as_deref()
            .and_then(|l| Language::parse(l).ok()),
    ));
    props.push(StyleProperty::LineHeight(parley_line_height(style)));
    props.push(StyleProperty::LetterSpacing(
        style.letter_spacing.resolve(style.font_size) as f32,
    ));
    props.push(StyleProperty::WordSpacing(
        style.word_spacing.resolve(style.font_size) as f32,
    ));
    // The brush and both decoration brushes are the run index (see the module docs).
    props.push(StyleProperty::Brush(run_index));
    props.push(StyleProperty::Underline(style.underline.is_some()));
    props.push(StyleProperty::UnderlineBrush(
        style.underline.map(|_| run_index),
    ));
    props.push(StyleProperty::UnderlineOffset(
        style
            .underline
            .and_then(|d| d.offset)
            .map(|l| l.resolve(style.font_size) as f32),
    ));
    props.push(StyleProperty::UnderlineSize(
        style
            .underline
            .and_then(|d| d.thickness)
            .map(|l| l.resolve(style.font_size) as f32),
    ));
    props.push(StyleProperty::Strikethrough(style.strikethrough.is_some()));
    props.push(StyleProperty::StrikethroughBrush(
        style.strikethrough.map(|_| run_index),
    ));
    props.push(StyleProperty::StrikethroughOffset(
        style
            .strikethrough
            .and_then(|d| d.offset)
            .map(|l| l.resolve(style.font_size) as f32),
    ));
    props.push(StyleProperty::StrikethroughSize(
        style
            .strikethrough
            .and_then(|d| d.thickness)
            .map(|l| l.resolve(style.font_size) as f32),
    ));
    // Wrapping is a paragraph attribute but a per-cluster parley property, so it rides along here.
    props.push(StyleProperty::TextWrapMode(parley_wrap(paragraph.wrap)));
    props.push(StyleProperty::WordBreak(parley_word_break(
        paragraph.word_break,
    )));
    props.push(StyleProperty::OverflowWrap(parley_overflow_wrap(
        paragraph.overflow_wrap,
    )));

    for prop in props {
        match &range {
            None => builder.push_default(prop),
            Some(r) => builder.push(prop, r.clone()),
        }
    }
}

/// The string to hand the shaper, when a case transform is in force.
///
/// Length-preserving only: byte indices are the currency of the span list, caret
/// and hit tests. A character whose cased form changes the byte count (`ß`→`SS`)
/// is left alone. Code export writes this string, so the page draws the letters
/// the canvas shaped.
pub fn cased_text(content: &str, runs: &[(Range<usize>, TextStyle)]) -> Option<String> {
    if runs.iter().all(|(_, s)| s.case == TextCase::Original) {
        return None;
    }
    let mut out = String::with_capacity(content.len());
    let mut prev_alnum = false;
    for (range, style) in runs {
        for c in content[range.clone()].chars() {
            let at_word_start = !prev_alnum;
            prev_alnum = c.is_alphanumeric();
            out.push(case_char(c, style.case, at_word_start));
        }
    }
    debug_assert_eq!(
        out.len(),
        content.len(),
        "the case transform must preserve byte length"
    );
    Some(out)
}

fn case_char(c: char, case: TextCase, at_word_start: bool) -> char {
    let up = match case {
        TextCase::Original => return c,
        TextCase::Upper => true,
        TextCase::Lower => false,
        TextCase::Title => at_word_start,
    };
    let mut cased: Box<dyn Iterator<Item = char>> = if up {
        Box::new(c.to_uppercase())
    } else {
        Box::new(c.to_lowercase())
    };
    match (cased.next(), cased.next()) {
        (Some(m), None) if m.len_utf8() == c.len_utf8() => m,
        // Anything that would change the byte count is left as typed.
        _ => c,
    }
}

// ---------------------------------------------------------------------------
// Shaping
// ---------------------------------------------------------------------------

/// A laid-out text node, before it is flattened to glyph runs.
///
/// Held whole by [`TextEdit`], which needs the parley `Layout` for caret motion
/// and the [`YMap`] to turn a canvas point into a layout one.
pub(super) struct Shaped {
    pub(super) layout: Layout<RunIndex>,
    /// Our own runs, indexed by the brush parley carries.
    pub(super) runs: Vec<(Range<usize>, TextStyle)>,
    pub(super) ymap: YMap,
    pub(super) origin: Vec2,
    pub(super) size: Size,
    /// See [`NodeBox::untrimmed`].
    pub(super) untrimmed: Size,
    pub(super) truncated: bool,
    /// See [`TextLayout::absent`].
    pub(super) absent: Vec<String>,
}

impl Shaped {
    /// The layout y to hit-test a text-local y with: the middle of the line whose
    /// local box is nearest to it.
    ///
    /// Not a subtracted shift (§15 D166): a point in a paragraph gap has no layout y
    /// and the subtraction walks into the next paragraph. A point in a gap takes the
    /// nearer bounding line, ties to the line above. The box centre is returned
    /// because `Layout::line_for_offset` searches ink ranges that overlap under
    /// negative leading.
    pub(super) fn layout_y(&self, local_y: f64) -> f64 {
        let mut best: Option<(f64, f64)> = None;
        let mut top = 0.0;
        for (index, line) in self.layout.lines().enumerate() {
            let height = f64::from(line.metrics().line_height);
            let box_top = self.ymap.to_local_on_line(top, index);
            // Zero inside the box, otherwise how far outside it.
            let distance = (box_top - local_y)
                .max(local_y - (box_top + height))
                .max(0.0);
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, top + height / 2.0));
            }
            if distance == 0.0 {
                break;
            }
            top += height;
        }
        // Nothing laid out: the plain inverse of the constant shift.
        best.map_or(local_y - self.ymap.base, |(_, y)| y)
    }
}

pub(super) fn shape(parts: TextRef<'_>) -> Shaped {
    // The one seam every shaping call goes through (see [`shapes`]).
    SHAPES.with(|n| n.set(n.get() + 1));
    let runs = parts.spans.runs(parts.style, parts.content.len());
    let cased = cased_text(parts.content, &runs);
    let text: &str = cased.as_deref().unwrap_or(parts.content);
    // Read once for the whole text, so every run's stack names the same fallbacks;
    // Han by each run's own locale, which also leads its stack's CJK subsets.
    let subsets = crate::fallback_fonts::subsets_in_runs(
        text,
        runs.iter().map(|(r, s)| (r.clone(), s.locale.as_deref())),
    );
    let scripts = crate::fallback_fonts::scripts_in(text);
    let mut absent: Vec<String> = Vec::new();
    for family in
        std::iter::once(&parts.style.font_family).chain(runs.iter().map(|(_, s)| &s.font_family))
    {
        if !absent.contains(family) && !is_family_available(family) {
            absent.push(family.clone());
        }
    }

    let mut layout = ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let default_family = engine.default_family.clone();
        // Axis metadata is gathered before the builder exists; it borrows the whole engine.
        let mut families: Vec<&str> = vec![parts.style.font_family.as_str()];
        for (_, style) in &runs {
            if !families.contains(&style.font_family.as_str()) {
                families.push(&style.font_family);
            }
        }
        // An unknown family shapes with the fallback face, so it needs that face's
        // axes (`opsz`) or the text measures differently once the family appears (§15 D711).
        if !families.contains(&default_family.as_str()) {
            families.push(default_family.as_str());
        }
        // An unknown family with a stand-in loaded is drawn in the stand-in, so it
        // takes the stand-in's axes rather than the fallback's.
        for i in 0..families.len() {
            for stand_in in crate::fallback_fonts::stand_ins(families[i]) {
                if !families.contains(stand_in) {
                    families.push(stand_in);
                }
            }
        }
        // `known` is not `!axes.is_empty()`: empty axes mean either an unknown family
        // (which inherits the fallback's) or a known static face (which must not be
        // asked for a variation it lacks).
        let axes: Vec<(String, Vec<FontAxis>, bool)> = families
            .iter()
            .map(|f| {
                let known = engine.font_cx.collection.family_id(f).is_some();
                ((*f).to_owned(), family_axes_locked(engine, f), known)
            })
            .collect();
        let fallback_axes: &[FontAxis] = axes
            .iter()
            .find(|(f, _, _)| *f == default_family)
            .map_or(&[], |(_, a, _)| a.as_slice());
        let known_axes = |family: &str| -> Option<&[FontAxis]> {
            match axes.iter().find(|(f, _, _)| f == family) {
                Some((_, a, true)) => Some(a.as_slice()),
                _ => None,
            }
        };
        let axes_for = |family: &str| -> &[FontAxis] {
            known_axes(family)
                .or_else(|| {
                    crate::fallback_fonts::stand_ins(family)
                        .iter()
                        .find_map(|s| known_axes(s))
                })
                .unwrap_or(fallback_axes)
        };
        let default_axes = axes_for(&parts.style.font_family);

        let mut builder = engine
            .layout_cx
            .ranged_builder(&mut engine.font_cx, text, 1.0, true);
        let fallback = Fallback {
            family: &default_family,
            subsets: &subsets,
            scripts: &scripts,
        };
        push_style(
            &mut builder,
            parts.style,
            parts.paragraph,
            &fallback,
            default_axes,
            DEFAULT_RUN,
            None,
        );
        for (i, (range, style)) in runs.iter().enumerate() {
            if style == parts.style {
                continue;
            }
            push_style(
                &mut builder,
                style,
                parts.paragraph,
                &fallback,
                axes_for(&style.font_family),
                i as RunIndex,
                Some(range.clone()),
            );
        }
        builder.build(text)
    });

    // Not `Layout::set_text_indent`: with a per-line `line_x` it shrinks the measure twice.
    let paras = Paragraphs::new(parts);

    // On a rail the box is inert: the path's length is the measure and [`bend`]
    // aligns along it, so parley must not centre inside the box too.
    let on_rail = parts.on_path.is_some();
    let wrap_width = if on_rail {
        None
    } else {
        parts.sizing.wrap_width()
    };
    let mut height_limit = match (parts.sizing, parts.block.overflow) {
        // A fixed box truncates only when told to clip or ellipsize; `Visible` lets text hang out.
        (TextSizing::Fixed(s), TextOverflow::Clip | TextOverflow::Ellipsis) => Some(s.height),
        _ => None,
    };
    let mut truncated = break_lines(
        &mut layout,
        &paras,
        parts.style.font_size,
        wrap_width,
        parts.block.max_lines,
        height_limit,
        None,
    );
    // Box trim draws the lines `trim_top` higher and ends the box `trim_bottom`
    // short of the stack, so the trimmed stack is what must fit, as CSS measures
    // a trimmed box: the limit grows by both, read off the first break.
    if let Some(h) = height_limit
        && parts.block.trim != BoxTrim::None
    {
        let (top, bottom) = trim_insets(&layout, parts.block.trim);
        if top + bottom > 0.0 {
            height_limit = Some(h + top + bottom);
            truncated = break_lines(
                &mut layout,
                &paras,
                parts.style.font_size,
                wrap_width,
                parts.block.max_lines,
                height_limit,
                None,
            );
        }
    }
    // Optical margin alignment (§15 D830, D855): a second break pass, only for a node
    // that asked. Every measure grows by its two bearings, so a pass can break
    // somewhere the first did not, and offsets are read per line index; it repeats
    // until every line is corrected by its own bearings, settled from the top (the
    // first mismatch only moves down, which bounds the loop). A line that revisits a
    // guess is pinned (exact left bearing, right zero) to end a cycle; past the cap
    // the node is laid out uncorrected. The auto-width box keeps the uncorrected width.
    let mut natural_width = None;
    if paras.any_optical_margins() {
        natural_width = Some(layout.width());
        let mut used = optical_offsets(&layout);
        let mut pinned = vec![false; used.len()];
        let mut tried: Vec<(usize, (f32, f32))> = Vec::new();
        let mut settled = false;
        for _ in 0..4 + 3 * used.len() {
            truncated = break_lines(
                &mut layout,
                &paras,
                parts.style.font_size,
                wrap_width,
                parts.block.max_lines,
                height_limit,
                Some(&used),
            );
            let found = optical_offsets(&layout);
            let agrees = |i: usize| match (found.get(i), used.get(i)) {
                (Some(f), Some(u)) if pinned.get(i) == Some(&true) => f.0 == u.0,
                (Some(f), Some(u)) => f == u,
                (None, None) => true,
                _ => false,
            };
            let Some(j) = (0..found.len().max(used.len())).find(|&i| !agrees(i)) else {
                settled = true;
                break;
            };
            // Above `j` keep what those lines were given; from `j` down, this pass's readings.
            let mut next = found.clone();
            for (i, slot) in next.iter_mut().enumerate().take(j) {
                if let Some(&u) = used.get(i) {
                    *slot = u;
                }
            }
            pinned.resize(next.len(), false);
            if let Some(&guess) = next.get(j) {
                if tried.contains(&(j, guess)) {
                    next[j] = (guess.0, 0.0);
                    pinned[j] = true;
                } else {
                    tried.push((j, guess));
                }
            }
            used = next;
        }
        if !settled {
            truncated = break_lines(
                &mut layout,
                &paras,
                parts.style.font_size,
                wrap_width,
                parts.block.max_lines,
                height_limit,
                None,
            );
        }
    }

    layout.align(
        // Redundant with the wrap gate above, but both are one decision, "the box is
        // inert on a rail"; removing one double-counts the alignment.
        if on_rail {
            Alignment::Start
        } else {
            parley_alignment(parts.paragraph.align, parts.paragraph.direction)
        },
        AlignmentOptions {
            // `false` start-aligns a line wider than its box: a centred label that outgrew its frame jumps left.
            align_when_overflowing: true,
        },
    );

    let ymap = y_map(&layout, parts, &paras);
    let node_box = box_of(&layout, parts, &ymap, natural_width);
    Shaped {
        layout,
        runs,
        ymap,
        origin: node_box.origin,
        size: node_box.size,
        untrimmed: node_box.untrimmed,
        truncated,
        absent,
    }
}

/// [`family_axes`] with the engine already borrowed.
fn family_axes_locked(engine: &mut Engine, family: &str) -> Vec<FontAxis> {
    use skrifa::MetadataProvider as _;
    let Some(id) = engine.font_cx.collection.family_id(family) else {
        return Vec::new();
    };
    let Some(info) = engine.font_cx.collection.family(id) else {
        return Vec::new();
    };
    let Some(font) = info.default_font().cloned() else {
        return Vec::new();
    };
    let Some(blob) = font.load(Some(&mut engine.font_cx.source_cache)) else {
        return Vec::new();
    };
    let Ok(font_ref) = skrifa::FontRef::from_index(blob.as_ref(), font.index()) else {
        return Vec::new();
    };
    font_ref
        .axes()
        .iter()
        .map(|axis| {
            let tag = Tag::new(axis.tag().to_be_bytes());
            // The name is the tag here and localized in `family_axes`.
            FontAxis::from_fvar(
                tag,
                f64::from(axis.min_value()),
                f64::from(axis.default_value()),
                f64::from(axis.max_value()),
                tag.to_string(),
                axis.is_hidden(),
            )
        })
        .collect()
}

/// The paragraph style in force in each paragraph of one text node.
///
/// A paragraph is the text between hard breaks ([`BreakReason::Explicit`]). The
/// table is built by scanning the text, since `BreakLines` does not hand back a
/// line's `text_range`; `paragraph_starts_agree_with_parleys_hard_breaks` stops the
/// two drifting.
pub(super) struct Paragraphs<'a> {
    /// One resolved style per paragraph, or empty when nothing is overridden
    /// (allocation-free for the per-keystroke path).
    styles: Vec<ParagraphStyle>,
    default: &'a ParagraphStyle,
}

impl<'a> Paragraphs<'a> {
    pub(super) fn new(parts: TextRef<'a>) -> Self {
        let styles = if parts.para_spans.is_empty() {
            Vec::new()
        } else {
            let last_byte = parts.content.len().saturating_sub(1);
            paragraph_starts(parts.content)
                .into_iter()
                // Clamped so a trailing hard break's empty paragraph (no bytes of its
                // own) inherits from the left: Enter at a paragraph's end carries its indent.
                .map(|start| {
                    parts
                        .para_spans
                        .resolve(parts.paragraph, start.min(last_byte))
                })
                .collect()
        };
        Paragraphs {
            styles,
            default: parts.paragraph,
        }
    }

    /// The style of paragraph `index`; past the end is the node default.
    pub(super) fn style(&self, index: usize) -> &ParagraphStyle {
        self.styles.get(index).unwrap_or(self.default)
    }

    /// Whether any paragraph asks for optical margin alignment — the gate on the
    /// second break pass. The second clause is inert today;
    /// `no_paragraph_attribute_reaches_optical_margins` makes the day it is not a
    /// compile error.
    fn any_optical_margins(&self) -> bool {
        self.default.optical_margins || self.styles.iter().any(|s| s.optical_margins)
    }
}

/// The byte each paragraph starts at, in content order. Never empty — an empty
/// node is one empty paragraph.
///
/// The break set is parley's: `\n`, `\r`, U+2028 and U+2029. `\r\n` is two breaks
/// with an empty paragraph between, because parley clusters the CR and LF separately.
pub(super) fn paragraph_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0_usize];
    for (at, c) in text.char_indices() {
        if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            starts.push(at + c.len_utf8());
        }
    }
    starts
}

/// The byte range of every paragraph that `range` touches, snapped outward to
/// hard breaks — what a paragraph-scoped write acts on. `pub` so the panel and
/// [`TextEdit`] share the hard-break set.
///
/// - A selection ending exactly on a boundary does not reach the paragraph after
///   it; a bare caret in the same position does.
/// - A paragraph with no bytes of its own (after a trailing newline) reaches back
///   over its own break, or [`crate::typography::Spans::set`] would no-op and the
///   control would be dead.
pub fn paragraph_bounds(content: &str, range: Range<usize>) -> Range<usize> {
    let len = content.len();
    let starts = paragraph_starts(content);
    let begin = starts
        .iter()
        .rev()
        .find(|s| **s <= range.start.min(len))
        .copied()
        .unwrap_or(0);
    // The last byte covered: a caret covers none and belongs to its paragraph.
    let last = if range.is_empty() {
        range.start.min(len)
    } else {
        range.end.min(len).saturating_sub(1)
    };
    let end = starts.iter().find(|s| **s > last).copied().unwrap_or(len);
    if begin < end {
        return begin..end;
    }
    // An empty trailing paragraph. `next_back` rather than `begin - 1`: the break
    // may be the three-byte U+2028.
    let back = content[..begin]
        .chars()
        .next_back()
        .map(char::len_utf8)
        .unwrap_or(0);
    begin - back..end
}

/// Which paragraphs `range` touches, as indices into [`paragraph_starts`].
///
/// [`paragraph_bounds`]' rule in index space: an empty trailing paragraph shares its
/// break byte with the one above, so a loop intersecting byte ranges would touch
/// both. `the_paragraphs_touched_are_the_ones_paragraph_bounds_spans` pins the agreement.
pub(super) fn paragraphs_touched(content: &str, range: Range<usize>) -> Range<usize> {
    let starts = paragraph_starts(content);
    let len = content.len();
    // There is always at least one start, so the subtraction cannot underflow.
    let index_of = |byte: usize| starts.partition_point(|s| *s <= byte).saturating_sub(1);
    // The last byte covered, as in `paragraph_bounds`.
    let last = if range.is_empty() {
        range.start.min(len)
    } else {
        range.end.min(len).saturating_sub(1)
    };
    index_of(range.start.min(len))..index_of(last) + 1
}

/// Where one line starts and how much measure it gets: `(line_x, line_max_advance)`.
/// Per *line* because the first-line indent lands on one line of the paragraph and
/// [`ParagraphStyle::hanging`] chooses which.
pub(super) fn line_geometry(
    style: &ParagraphStyle,
    font_size: f64,
    max_advance: f32,
    first_line: bool,
) -> (f32, f32) {
    // `start_edge`, not `indent_start`, so a nested item's lines and marker share one function.
    let start = style.start_edge(font_size);
    let end = style.indent_end.resolve(font_size);
    // The indent lands on the paragraph's opening line; `hanging` moves it to the others.
    let extra = if first_line != style.hanging {
        style.indent.resolve(font_size)
    } else {
        0.0
    };
    let x = (start + extra) as f32;
    // The right edge stays at `max_advance - end`, so a negative first-line indent
    // hangs into the margin. Clamped at zero for indents wider than the box.
    let measure = (max_advance - end as f32 - x).max(0.0);
    (x, measure)
}

/// Each line's left and right side bearings, in layout px (§15 D830).
///
/// Read off an already-broken layout, hence the second break pass. A glyph with no
/// ink contributes nothing: a line ending in a space would hang a whole advance past
/// the measure. Blank lines give zero.
fn optical_offsets(layout: &Layout<RunIndex>) -> Vec<(f32, f32)> {
    use skrifa::MetadataProvider as _;
    /// A glyph's ink extent at its own position, or `None` for an empty one.
    fn inked(glyph_run: &parley::GlyphRun<'_, RunIndex>, g: parley::Glyph) -> Option<Rect> {
        let run = glyph_run.run();
        let font = run.font().clone();
        let ff = skrifa::FontRef::from_index(font.data.as_ref(), font.index).ok()?;
        let face = RunFace {
            glyphs: ff.outline_glyphs(),
            coords: run
                .normalized_coords()
                .iter()
                .map(|c| skrifa::instance::NormalizedCoord::from_bits(*c))
                .collect(),
            size: skrifa::instance::Size::new(run.font_size()),
        };
        let mut path = BezPath::new();
        face.draw(g.id, f64::from(g.x), 0.0, 0.0, &mut path);
        let b = path.bounding_box();
        (b.width() > 0.0 && b.height() > 0.0).then_some(b)
    }
    let mut out = Vec::new();
    for line in layout.lines() {
        let runs: Vec<_> = line
            .items()
            .filter_map(|item| match item {
                PositionedLayoutItem::GlyphRun(glyph_run) => Some(glyph_run),
                _ => None,
            })
            .collect();
        // The first inked glyph's left bearing, walking forward.
        let lsb = runs
            .iter()
            .find_map(|r| {
                r.positioned_glyphs()
                    .find_map(|g| inked(r, g).map(|b| (b.x0 - f64::from(g.x)) as f32))
            })
            .unwrap_or(0.0);
        // The last inked glyph's right bearing, walking back (positions only are collected).
        let rsb =
            runs.iter()
                .rev()
                .find_map(|r| {
                    let glyphs: Vec<_> = r.positioned_glyphs().collect();
                    glyphs.into_iter().rev().find_map(|g| {
                        inked(r, g).map(|b| (f64::from(g.x + g.advance) - b.x1) as f32)
                    })
                })
                .unwrap_or(0.0);
        out.push((lsb, rsb));
    }
    out
}

/// Break the lines, giving each the measure its paragraph asks for and stopping
/// early at a line limit or a box height.
///
/// Returns whether anything was left unplaced. Incremental rather than
/// `break_all_lines`: a limit is honoured by [`parley::BreakLines::revert`]ing the
/// line that went too far, and per-paragraph geometry must be set before each
/// `break_next`. Hyphenation, widow/orphan control, tab stops and columns would live
/// here (declined on cost, §15 D399, §15 D825).
pub(super) fn break_lines(
    layout: &mut Layout<RunIndex>,
    paras: &Paragraphs<'_>,
    font_size: f64,
    wrap_width: Option<f64>,
    max_lines: u32,
    height_limit: Option<f64>,
    optical: Option<&[(f32, f32)]>,
) -> bool {
    let max_advance = wrap_width.map(|w| w as f32).unwrap_or(f32::MAX);
    let mut breaker = layout.break_lines();
    // `INFINITY`, not the wrap width: `break_next` asserts the measure is within 1.0
    // of it, so an outdented first line would panic.
    breaker.state_mut().set_layout_max_advance(f32::INFINITY);
    let mut lines = 0_u32;
    let mut truncated = false;
    let mut paragraph = 0_usize;
    let mut first_line = true;
    // The paragraph spacing above the line being broken, which `y_map` adds after
    // the break: the height limit measures the lines where they are drawn.
    let mut spacing = 0.0_f64;
    loop {
        let (mut x, mut measure) =
            line_geometry(paras.style(paragraph), font_size, max_advance, first_line);
        // Optical margins: start the line a left bearing earlier and widen its
        // measure by both bearings, so every alignment puts the ink on the nominal edges.
        if let Some(offs) = optical
            && paras.style(paragraph).optical_margins
            && let Some(&(lsb, rsb)) = offs.get(lines as usize)
        {
            x -= lsb;
            measure += lsb + rsb;
        }
        breaker.state_mut().set_line_x(x);
        breaker.state_mut().set_line_max_advance(measure);
        let Some(yielded) = breaker.break_next() else {
            break;
        };
        let reason = match yielded {
            parley::YieldData::LineBreak(data) => data.reason,
            // Cannot arise (no `line_max_height`, no inline boxes); resuming would loop forever.
            _ => break,
        };
        lines += 1;
        let too_tall = height_limit.is_some_and(|h| breaker.committed_y() + spacing > h);
        // Never revert the first line: an empty layout would lose the caret.
        if too_tall && lines > 1 {
            breaker.revert();
            truncated = true;
            break;
        }
        if max_lines > 0 && lines >= max_lines {
            truncated = !breaker.is_done();
            break;
        }
        if reason == BreakReason::Explicit {
            paragraph += 1;
            first_line = true;
            spacing += paras.style(paragraph).spacing.resolve(font_size).max(0.0);
        } else {
            first_line = false;
        }
    }
    breaker.finish();
    truncated
}

/// The whole layout-y ↔ local-y translation: the paragraph-spacing table plus the
/// constant shift box trim and vertical alignment ask for.
///
/// Stored on the shaped layout because the draw and hit-test boundaries both read it
/// (`a_click_in_a_bottom_aligned_box_lands_on_the_line_under_the_pointer`).
fn y_map(layout: &Layout<RunIndex>, parts: TextRef<'_>, paras: &Paragraphs<'_>) -> YMap {
    let mut breaks = Vec::new();
    let mut cumulative = 0.0;
    // A running sum of line heights, not `block_min_coord` (ink extent), which would key the shift early.
    let mut top = 0.0_f64;
    let mut previous_was_hard_break = false;
    let mut paragraph = 0_usize;
    for (index, line) in layout.lines().enumerate() {
        if previous_was_hard_break {
            paragraph += 1;
            // The paragraph below the break owns the gap: `spacing` is space-before.
            let spacing = paras
                .style(paragraph)
                .spacing
                .resolve(parts.style.font_size)
                .max(0.0);
            if spacing > 0.0 {
                cumulative += spacing;
                breaks.push((top, index, cumulative));
            }
        }
        previous_was_hard_break = line.break_reason() == BreakReason::Explicit;
        top += f64::from(line.metrics().line_height);
    }
    let total_spacing = breaks.last().map(|(_, _, s)| *s).unwrap_or(0.0);
    let (trim_top, trim_bottom) = trim_insets(layout, parts.block.trim);
    let content_height = f64::from(layout.height()) + total_spacing;
    let visible_height = (content_height - trim_top - trim_bottom).max(0.0);
    let base = match *parts.sizing {
        // `TextLayout::origin` carries the inset, so trim moves no ink.
        TextSizing::Auto | TextSizing::AutoHeight(_) => 0.0,
        TextSizing::Fixed(size) => vertical_shift(
            parts.block.vertical_align,
            size.height,
            visible_height,
            trim_top,
        ),
    };
    YMap { base, breaks }
}

/// What [`box_of`] answers.
struct NodeBox {
    origin: Vec2,
    size: Size,
    /// The box before trim, always at the local origin. Equal to `size` exactly when
    /// trim did nothing, including every `Fixed` box (§15 D78); the canvas tests
    /// that equality before drawing a second outline.
    untrimmed: Size,
}

/// The node's box and its offset from the local origin.
///
/// `natural_width` is the layout's width before optical margin alignment shifted
/// any line: an auto-width box is sized by it, so the box never moves.
fn box_of(
    layout: &Layout<RunIndex>,
    parts: TextRef<'_>,
    ymap: &YMap,
    natural_width: Option<f32>,
) -> NodeBox {
    let content_height = f64::from(layout.height()) + ymap.total_spacing();
    let content_width = f64::from(natural_width.unwrap_or_else(|| layout.width()));
    let (trim_top, trim_bottom) = trim_insets(layout, parts.block.trim);
    let visible_height = (content_height - trim_top - trim_bottom).max(0.0);

    match *parts.sizing {
        // Trimming tightens an emergent box around ink that does not move.
        TextSizing::Auto => NodeBox {
            origin: Vec2::new(0.0, trim_top),
            size: Size::new(content_width, visible_height),
            untrimmed: Size::new(content_width, content_height),
        },
        TextSizing::AutoHeight(w) => NodeBox {
            origin: Vec2::new(0.0, trim_top),
            size: Size::new(w, visible_height),
            untrimmed: Size::new(w, content_height),
        },
        // Trim only changes the datum vertical alignment measures.
        TextSizing::Fixed(size) => NodeBox {
            origin: Vec2::ZERO,
            size,
            untrimmed: size,
        },
    }
}

/// The shift that puts the (possibly trimmed) text where vertical alignment asks
/// for it inside a box of `height`.
fn vertical_shift(
    align: VerticalAlign,
    box_height: f64,
    visible_height: f64,
    trim_top: f64,
) -> f64 {
    let free = box_height - visible_height;
    match align {
        VerticalAlign::Top => -trim_top,
        VerticalAlign::Middle => free / 2.0 - trim_top,
        VerticalAlign::Bottom => free - trim_top,
    }
}

/// How far the trimmed box is inset from the top and bottom of the line box.
///
/// Reads the first line's rise and the last line's drop only.
fn trim_insets(layout: &Layout<RunIndex>, trim: BoxTrim) -> (f64, f64) {
    if trim == BoxTrim::None {
        return (0.0, 0.0);
    }
    let first = layout.lines().next();
    let last = layout.lines().last();
    let (Some(first), Some(last)) = (first, last) else {
        return (0.0, 0.0);
    };
    // Per-run metrics, because a line mixing two faces takes the tallest.
    let rise = first
        .runs()
        .map(|run| {
            let m = run.metrics();
            match trim {
                BoxTrim::CapToBaseline => f64::from(m.cap_height.unwrap_or(m.ascent)),
                _ => f64::from(m.ascent),
            }
        })
        .fold(0.0_f64, f64::max);
    let drop = match trim {
        BoxTrim::CapToBaseline => 0.0,
        _ => last
            .runs()
            .map(|run| f64::from(run.metrics().descent))
            .fold(0.0_f64, f64::max),
    };
    let top = (f64::from(first.metrics().baseline) - rise).max(0.0);
    let bottom = (f64::from(layout.height()) - f64::from(last.metrics().baseline) - drop).max(0.0);
    (top, bottom)
}

#[cfg(test)]
mod optical_margin_tests {
    //! Optical margin alignment places a line by its ink. The three strings differ in
    //! left side bearing (`W` 2.34%, `H` 8.59%, `'` 10.06% of the font size); three
    //! `H` words would already agree.
    use super::*;
    use crate::typography::TextAlign;

    /// The union of every run's ink, not the layout's advance extents.
    fn ink(tl: &TextLayout) -> Rect {
        let mut b: Option<Rect> = None;
        for r in &tl.runs {
            let rb = run_outline(r).bounding_box();
            if rb.width() > 0.0 {
                b = Some(b.map_or(rb, |a: Rect| a.union(rb)));
            }
        }
        b.expect("the fixture must draw something")
    }

    fn label(s: &str, align: TextAlign, optical: bool, sizing: TextSizing) -> TextLayout {
        let d = TextStyle::default();
        let mut p = super::tests::parts(&d, &sizing);
        p.paragraph.align = align;
        p.paragraph.optical_margins = optical;
        layout(p.as_ref(s))
    }

    /// Three auto-width labels starting with different letters line their ink up on
    /// the start edge.
    ///
    /// flip: dropping `x -= lsb` from the optical arm in `break_lines` → fails at the all-equal assertion (and overshoots the end test)
    #[test]
    fn optical_margins_put_every_labels_ink_on_the_start_edge() {
        let off: Vec<f64> = ["Wamburg", "Hamburg", "'amburg"]
            .iter()
            .map(|s| ink(&label(s, TextAlign::Start, false, TextSizing::Auto)).x0)
            .collect();
        assert!(
            off.windows(2).any(|w| (w[0] - w[1]).abs() > 0.5),
            "the fixture is not in the state this test is about — these three \
             strings must disagree without the setting, or the assertion below is \
             true of nothing: {off:?}"
        );

        let on: Vec<f64> = ["Wamburg", "Hamburg", "'amburg"]
            .iter()
            .map(|s| ink(&label(s, TextAlign::Start, true, TextSizing::Auto)).x0)
            .collect();
        for x in &on {
            assert!(
                x.abs() < 0.01,
                "every label's ink starts on the edge, not its advance origin: {on:?}"
            );
        }
    }

    /// The node's box does not move when optical margins are switched on, neither
    /// its start edge nor its width (a line started earlier pulls parley's width in).
    ///
    /// flip: `box_of` reading `layout.width()` instead of the natural width → fails at "the box's width changed"
    #[test]
    fn optical_margins_leave_the_box_where_it_was() {
        for s in ["Wamburg", "Hamburg", "'amburg"] {
            let off = label(s, TextAlign::Start, false, TextSizing::Auto).bounds();
            let on = label(s, TextAlign::Start, true, TextSizing::Auto).bounds();
            assert!(
                (off.x0 - on.x0).abs() < 0.01,
                "{s}: the box's start edge moved, {} to {}",
                off.x0,
                on.x0
            );
            assert!(
                (off.width() - on.width()).abs() < 0.01,
                "{s}: the box's width changed, {} to {}",
                off.width(),
                on.width()
            );
        }
    }

    /// An end-aligned line hangs its last glyph's ink out to the measure.
    ///
    /// flip: widening the measure by `lsb` alone instead of `lsb + rsb` → fails at the ink-reaches-the-edge assertion (198.789 against 200)
    #[test]
    fn optical_margins_hang_an_end_aligned_line_out_to_the_measure() {
        let box_ = TextSizing::Fixed(kurbo::Size::new(200.0, 80.0));
        for s in ["Wamburg", "Hamburg", "'amburg"] {
            let off = ink(&label(s, TextAlign::End, false, box_)).x1;
            assert!(
                off < 199.5,
                "the fixture: without the setting the ink stops short of the \
                 measure, which is the gap this closes ({s} at {off})"
            );
            let on = ink(&label(s, TextAlign::End, true, box_)).x1;
            assert!(
                (on - 200.0).abs() < 0.01,
                "{s}: the last glyph's ink should reach the measure, not its \
                 advance — got {on}"
            );
        }
    }

    /// A justified block spans its measure by ink at both ends: the correction goes
    /// into the measure before parley justifies, since shifting a justified line
    /// cannot work. Every width from 120 to 300 is swept to reach the re-broken lines.
    ///
    /// flip: shifting the line (`x -= lsb`) without `measure += lsb + rsb` → fails at the right-edge assertion (199.023 against 200)
    /// flip: one correcting pass with offsets read by line index → fails at width 123
    #[test]
    fn a_justified_block_spans_its_measure_by_ink() {
        let s = "Hamburg quick brown fox jumps over lazy dogs and runs away fast";
        let tl = label(
            s,
            TextAlign::Justify,
            false,
            TextSizing::Fixed(kurbo::Size::new(200.0, 80.0)),
        );
        assert!(
            tl.runs.iter().map(|r| r.glyphs.len()).sum::<usize>() > 20,
            "the fixture must actually wrap, or there is no justification to test"
        );

        for w in 120..=300 {
            let w = f64::from(w);
            let box_ = TextSizing::Fixed(kurbo::Size::new(w, 400.0));
            let on = ink(&label(s, TextAlign::Justify, true, box_));
            assert!(
                on.x0.abs() < 0.01,
                "at {w} the justified block starts on the edge: {}",
                on.x0
            );
            assert!(
                (on.x1 - w).abs() < 0.01,
                "and at {w} reaches it at the far end, which a shift alone cannot do: {}",
                on.x1
            );
            // No line leaves the box; a pinned line (see `shape`) may end up to one
            // bearing short of the far edge, which is the allowed direction.
            let lines = line_inks(&label(s, TextAlign::Justify, true, box_));
            for (i, (x0, x1)) in lines.iter().enumerate() {
                assert!(
                    *x0 > -0.01 && *x1 < w + 0.01,
                    "at {w}, line {i}'s ink {x0}..{x1} leaves its box: {lines:?}"
                );
            }
        }
    }

    /// Each line's ink as `(x0, x1)`, keyed by the baseline of a run's first glyph.
    fn line_inks(tl: &TextLayout) -> Vec<(f64, f64)> {
        let mut lines: Vec<(f64, Rect)> = Vec::new();
        for r in &tl.runs {
            let Some(y) = r.glyphs.first().map(|g| f64::from(g.y)) else {
                continue;
            };
            let rb = run_outline(r).bounding_box();
            if rb.width() <= 0.0 {
                continue;
            }
            match lines.iter_mut().find(|(ly, _)| (ly - y).abs() < 0.5) {
                Some((_, b)) => *b = b.union(rb),
                None => lines.push((y, rb)),
            }
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        lines.into_iter().map(|(_, b)| (b.x0, b.x1)).collect()
    }

    /// Every line of a wrapped, start-aligned block starts its ink on the edge at
    /// every width, though the second break pass moves words across lines.
    ///
    /// flip: one correcting pass → fails at width 123 on line 2
    /// flip: settling without pinning → fails at width 160 (the cap runs out and the fallback is uncorrected)
    #[test]
    fn every_line_of_a_wrapped_block_starts_on_the_edge() {
        let s = "Hamburg quick brown fox jumps over lazy dogs and runs away fast";
        for w in 120..=300 {
            let w = f64::from(w);
            let box_ = TextSizing::Fixed(kurbo::Size::new(w, 400.0));
            let lines = line_inks(&label(s, TextAlign::Start, true, box_));
            assert!(lines.len() > 1, "at {w} the fixture must wrap");
            for (i, (x0, _)) in lines.iter().enumerate() {
                assert!(
                    x0.abs() < 0.01,
                    "at {w}, line {i}'s ink starts at {x0}, not on the edge: {lines:?}"
                );
            }
        }
    }

    /// The SVG writer's `ExportLine::x` carries the correction too, since the
    /// correction is applied inside `shape`; asserted on `x`, not emitted markup.
    ///
    /// flip: gating the second pass off in `shape` → fails here and nowhere above (they all read `layout`)
    #[test]
    fn the_svg_writers_line_x_carries_the_correction_too() {
        let d = TextStyle::default();
        let mut p = super::tests::parts(&d, &TextSizing::Auto);
        let off = export_lines(p.as_ref("Hamburg"))[0].x;
        p.paragraph.optical_margins = true;
        let on = export_lines(p.as_ref("Hamburg"))[0].x;
        assert!(
            (off - on - 1.375).abs() < 0.01,
            "the exported line must start a left bearing earlier — `H` measures \
             1.375px at 16px, and the writer got {off} then {on}"
        );
    }

    /// `optical_offsets`' documented edges: a trailing space hangs nothing, a blank
    /// paragraph costs neither neighbour its correction, right-to-left text is
    /// corrected at its right edge, and empty content lays out.
    ///
    /// flip: `optical_offsets` taking the last glyph whatever its ink → fails at "a trailing space hangs nothing"
    #[test]
    fn optical_offsets_documented_edges_hold() {
        use crate::typography::TextDirection;
        let box_ = TextSizing::Fixed(kurbo::Size::new(200.0, 80.0));
        let x1 = |s: &str| ink(&label(s, TextAlign::End, true, box_)).x1;

        assert!(
            (x1("Hamburg ") - x1("Hamburg")).abs() < 0.01,
            "a trailing space hangs nothing: {} against {}",
            x1("Hamburg "),
            x1("Hamburg")
        );

        let blank = line_inks(&label("Hamburg\n\nWamburg", TextAlign::End, true, box_));
        assert_eq!(
            blank.len(),
            2,
            "the fixture: two inked lines around a blank one"
        );
        for (x0, x1) in &blank {
            assert!(
                (x1 - 200.0).abs() < 0.01,
                "a blank paragraph between them costs neither its hang: {x0}..{x1}"
            );
        }

        let rtl = |optical: bool| {
            let d = TextStyle::default();
            let mut p = super::tests::parts(&d, &box_);
            p.paragraph.align = TextAlign::Start;
            p.paragraph.direction = TextDirection::Rtl;
            p.paragraph.optical_margins = optical;
            ink(&layout(p.as_ref("שלום עולם")))
        };
        assert!(
            rtl(false).x1 < 199.5,
            "the fixture: a right-to-left start edge is the right one, and it is short \
             of the measure without the setting ({})",
            rtl(false).x1
        );
        assert!(
            (rtl(true).x1 - 200.0).abs() < 0.01,
            "and with it the ink reaches the right edge: {}",
            rtl(true).x1
        );

        let empty = label("", TextAlign::Start, true, TextSizing::Auto);
        assert!(
            empty.runs.is_empty(),
            "empty content lays out, with nothing in it"
        );
    }

    /// No paragraph attribute reaches optical margins, so the per-paragraph clauses in
    /// `Paragraphs::any_optical_margins` and `break_lines` are inert; the exhaustive
    /// `match` fails to compile when a new `ParaAttrKind` might change that.
    #[test]
    fn no_paragraph_attribute_reaches_optical_margins() {
        use crate::typography::{Length, ParaAttr, ParaAttrKind, ParaSpans};
        for default_on in [false, true] {
            let default = ParagraphStyle {
                optical_margins: default_on,
                ..ParagraphStyle::default()
            };
            let mut spans = ParaSpans::default();
            for kind in ParaAttrKind::ALL {
                let attr = match kind {
                    ParaAttrKind::Spacing => ParaAttr::Spacing(Length::Px(9.0)),
                    ParaAttrKind::Indent => ParaAttr::Indent(Length::Px(9.0)),
                    ParaAttrKind::Hanging => ParaAttr::Hanging(true),
                    ParaAttrKind::IndentStart => ParaAttr::IndentStart(Length::Px(9.0)),
                    ParaAttrKind::IndentEnd => ParaAttr::IndentEnd(Length::Px(9.0)),
                    ParaAttrKind::Marker => ParaAttr::Marker(None),
                    ParaAttrKind::Level => ParaAttr::Level(2),
                };
                spans.set(0..5, attr, &default);
            }
            let resolved = spans.resolve(&default, 0);
            assert_eq!(
                resolved.optical_margins, default_on,
                "every paragraph attribute set, and the node's setting still decides"
            );
            assert_ne!(
                resolved, default,
                "the fixture: the spans did override something"
            );
        }
    }
}
