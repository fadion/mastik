//! The type popover's pinned specimen: which section it draws, what it draws that
//! section with, the sentence under it, and the pictures its segmented cells wear.
//!
//! The specimen draws the section under the pointer; with the pointer off the body,
//! the section last edited; and on opening, the tab's first section off its
//! default. Character sections set the layer's own words in its font; layout
//! sections set a fixed sample holding what the setting acts on (a long word, a
//! CJK run, an opening quote). Both are laid out by the real text engine, on a
//! scratch document that never reaches the user's, and rendered into a texture
//! once per changed value. The Paragraph tab draws its paragraphs as bars.

use super::{TypeSubject, feature_label, feature_rank, registered};
use crate::app::TypeTab;
use crate::theme::{self, color};
use crate::ui;
use eframe::egui;
use mastik_core::kurbo::{Affine, Size};
use mastik_core::peniko::Color;
use mastik_core::text::{self, TextParts};
use mastik_core::{
    AXES_DRIVEN_ELSEWHERE, BoxTrim, CharAttr, CharAttrKind, Document, FeatureSetting, IdSource,
    JustifyLast, Length, LineStyle, ListMarker, NodeKind, OPSZ, Operation, OverflowWrap, Resolved,
    Tag, TextAlign, TextCase, TextDirection, TextOverflow, TextSizing, TextStyle, Transaction,
    WordBreak, WrapMode, character_variant, stylistic_set,
};
use std::hash::{Hash, Hasher};

/// The specimen's size: the popover's inner width, and tall enough for a 60px
/// glyph with its box drawn round it.
pub(super) const SIZE: egui::Vec2 = egui::vec2(super::MENU_INNER, 128.0);

/// The readout under the specimen: three lines, where a card's readout has two.
pub(super) const READOUT_LINES_H: f32 = ui::READOUT_H * 1.5;

/// What the specimen and its readout add to the popover's height, the gaps above
/// each included.
pub(super) const ADDED_H: f32 = SIZE.y + READOUT_LINES_H + 2.0 * super::SECTION_GAP;

/// The words a character section sets when the layer has none.
const FALLBACK_WORDS: &str = "Quarterly results for the board";

/// The layout samples, each holding what its setting acts on.
const SIZING_SAMPLE: &str = "Quarterly results for the board";
const OVERFLOW_SAMPLE: &str = "Results came in ahead of plan, led by the new subscriptions. Churn held flat for the third quarter running.";
const WRAP_SAMPLE: &str = "Unternehmenskommunikation is long. 日本語の文章を折り返す例です";
const MARGIN_SAMPLE: &str =
    "\u{201c}Every line starts on the edge,\u{201d} the note said, \u{201c}or seems to.\u{201d}";
const SPACING_SAMPLE: &str = "Water is H2O, mostly";
/// The byte range of the `2` in [`SPACING_SAMPLE`], which a baseline shift moves.
const SPACING_SHIFTED: std::ops::Range<usize> = 10..11;
const TRIM_SAMPLE: &str = "Hxg";

/// One section of the type popover, as the specimen knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Spec {
    Colour,
    Case,
    Decoration,
    Spacing,
    OpticalSize,
    Language,
    Axes,
    OpenType,
    /// One OpenType row, hovered or toggled.
    Feature(Tag),
    SpacingIndent,
    List,
    LastLine,
    Direction,
    Sizing,
    Trim,
    Overflow,
    MaxLines,
    Wrap,
    WordBreak,
    LongWords,
    Margins,
}

impl Spec {
    /// The tab's sections in the order they are drawn.
    pub(super) fn of_tab(tab: TypeTab) -> &'static [Spec] {
        match tab {
            TypeTab::Character => &[
                Spec::Colour,
                Spec::Case,
                Spec::Decoration,
                Spec::Spacing,
                Spec::OpticalSize,
                Spec::Language,
                Spec::Axes,
                Spec::OpenType,
            ],
            TypeTab::Paragraph => &[
                Spec::SpacingIndent,
                Spec::List,
                Spec::LastLine,
                Spec::Direction,
            ],
            TypeTab::Block => &[
                Spec::Sizing,
                Spec::Trim,
                Spec::Overflow,
                Spec::MaxLines,
                Spec::Wrap,
                Spec::WordBreak,
                Spec::LongWords,
                Spec::Margins,
            ],
        }
    }

    pub(super) fn tab(self) -> TypeTab {
        match self {
            Spec::Colour
            | Spec::Case
            | Spec::Decoration
            | Spec::Spacing
            | Spec::OpticalSize
            | Spec::Language
            | Spec::Axes
            | Spec::OpenType
            | Spec::Feature(_) => TypeTab::Character,
            Spec::SpacingIndent | Spec::List | Spec::LastLine | Spec::Direction => {
                TypeTab::Paragraph
            }
            _ => TypeTab::Block,
        }
    }

    /// The section whose eyebrow lights while the specimen draws `self`.
    pub(super) fn section(self) -> Spec {
        match self {
            Spec::Feature(_) => Spec::OpenType,
            s => s,
        }
    }
}

// --- which section is shown -------------------------------------------------

/// Whether the section is drawn at all for this layer: a family without `opsz`
/// has no *Optical size*, an unjustified paragraph no *Last line*.
fn present(spec: Spec, s: &TypeSubject) -> bool {
    let family = attr_family(s);
    match spec {
        Spec::OpticalSize => text::family_axes(&family).iter().any(|a| a.tag == OPSZ),
        Spec::Axes => text::family_axes(&family)
            .iter()
            .any(|a| own_axis(a.tag) && !a.hidden),
        Spec::OpenType | Spec::Feature(_) => !text::family_features(&family).is_empty(),
        Spec::LastLine => s.paragraph.align == TextAlign::Justify,
        _ => true,
    }
}

/// An axis the Axes section lists: not `opsz`, nor one a dedicated control drives.
fn own_axis(t: Tag) -> bool {
    t != OPSZ && !AXES_DRIVEN_ELSEWHERE.contains(&t)
}

/// Whether the section holds anything other than what new text is given.
pub(super) fn unusual(spec: Spec, s: &TypeSubject) -> bool {
    let fresh = crate::fonts::FontService::default_text_parts();
    let style = char_style(s);
    let p = s.shown_paragraph();
    match spec {
        Spec::Colour => style.color.is_some(),
        Spec::Case => style.case != TextCase::Original,
        Spec::Decoration => style.underline.is_some() || style.strikethrough.is_some(),
        Spec::Spacing => !style.word_spacing.is_zero() || !style.baseline_shift.is_zero(),
        Spec::OpticalSize => style.variations.iter().any(|a| a.tag == OPSZ),
        Spec::Language => style.locale.is_some(),
        Spec::Axes => style.variations.iter().any(|a| own_axis(a.tag)),
        Spec::OpenType | Spec::Feature(_) => !style.features.is_empty(),
        Spec::SpacingIndent => {
            !p.spacing.is_zero()
                || !p.indent.is_zero()
                || p.hanging
                || !p.indent_start.is_zero()
                || !p.indent_end.is_zero()
        }
        Spec::List => p.marker.is_some(),
        Spec::LastLine => p.justify_last != JustifyLast::Start,
        Spec::Direction => p.direction != TextDirection::Auto,
        Spec::Sizing => s.sizing.cell() != fresh.sizing.cell(),
        Spec::Trim => s.block.trim != fresh.block.trim,
        Spec::Overflow => s.block.overflow != fresh.block.overflow,
        Spec::MaxLines => s.block.max_lines != fresh.block.max_lines,
        Spec::Wrap => s.paragraph.wrap != fresh.paragraph.wrap,
        Spec::WordBreak => s.paragraph.word_break != fresh.paragraph.word_break,
        Spec::LongWords => s.paragraph.overflow_wrap != fresh.paragraph.overflow_wrap,
        Spec::Margins => s.paragraph.optical_margins != fresh.paragraph.optical_margins,
    }
}

/// What a tab opens on: its first section off the default, else its first section.
pub(super) fn opening(tab: TypeTab, s: &TypeSubject) -> Spec {
    let drawn = || Spec::of_tab(tab).iter().copied().filter(|t| present(*t, s));
    drawn()
        .find(|t| unusual(*t, s))
        .or_else(|| drawn().next())
        .unwrap_or(Spec::of_tab(tab)[0])
}

/// The section the specimen draws: under the pointer, else the one last edited on
/// this tab, else the one the tab opened on.
pub(super) fn choose(
    hovered: Option<Spec>,
    last_edit: Option<Spec>,
    tab: TypeTab,
    opened: Spec,
) -> Spec {
    hovered
        .filter(|s| s.tab() == tab)
        .or(last_edit.filter(|s| s.tab() == tab))
        .unwrap_or(opened)
}

/// A fingerprint of what one section shows, to tell an edit from an idle frame.
fn print(spec: Spec, s: &TypeSubject) -> u64 {
    let style = char_style(s);
    let p = s.shown_paragraph();
    let words = match spec {
        Spec::Colour => format!("{:?}", style.color),
        Spec::Case => format!("{:?}", style.case),
        Spec::Decoration => format!("{:?}", (style.underline, style.strikethrough)),
        Spec::Spacing => format!("{:?}", (style.word_spacing, style.baseline_shift)),
        Spec::OpticalSize => format!("{:?}", style.variations.iter().find(|a| a.tag == OPSZ)),
        Spec::Language => format!("{:?}", style.locale),
        Spec::Axes => format!(
            "{:?}",
            style
                .variations
                .iter()
                .filter(|a| own_axis(a.tag))
                .collect::<Vec<_>>()
        ),
        Spec::OpenType | Spec::Feature(_) => format!("{:?}", style.features),
        Spec::SpacingIndent => format!(
            "{:?}",
            (p.spacing, p.indent, p.hanging, p.indent_start, p.indent_end)
        ),
        Spec::List => format!("{:?}", (p.marker, p.level)),
        Spec::LastLine => format!("{:?}", s.paragraph.justify_last),
        Spec::Direction => format!("{:?}", s.paragraph.direction),
        Spec::Sizing => format!("{}", s.sizing.cell()),
        Spec::Trim => format!("{:?}", s.block.trim),
        Spec::Overflow => format!("{:?}", s.block.overflow),
        Spec::MaxLines => format!("{}", s.block.max_lines),
        Spec::Wrap => format!("{:?}", s.paragraph.wrap),
        Spec::WordBreak => format!("{:?}", s.paragraph.word_break),
        Spec::LongWords => format!("{:?}", s.paragraph.overflow_wrap),
        Spec::Margins => format!("{}", s.paragraph.optical_margins),
    };
    hash_of(&words)
}

fn hash_of(v: &impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// The section an edit between two frames touched: the one whose fingerprint
/// moved, the hovered one first where several did; an OpenType edit names the tag.
pub(super) fn edited(
    before: &[(Spec, u64)],
    after: &[(Spec, u64)],
    features: (&[FeatureSetting], &[FeatureSetting]),
    hovered: Option<Spec>,
) -> Option<Spec> {
    let moved: Vec<Spec> = after
        .iter()
        .filter(|(spec, h)| before.iter().any(|(b, bh)| b == spec && bh != h))
        .map(|(spec, _)| *spec)
        .collect();
    let pick = hovered
        .map(Spec::section)
        .filter(|h| moved.contains(h))
        .or_else(|| moved.first().copied())?;
    if pick != Spec::OpenType {
        return Some(pick);
    }
    let (was, now) = features;
    let value = |list: &[FeatureSetting], t: Tag| list.iter().find(|f| f.tag == t).map(|f| f.value);
    let tag = now
        .iter()
        .map(|f| f.tag)
        .chain(was.iter().map(|f| f.tag))
        .find(|t| value(was, *t) != value(now, *t));
    Some(tag.map_or(Spec::OpenType, Spec::Feature))
}

/// The specimen's state between frames, in the context's temp data: one popover.
#[derive(Clone, Default)]
pub(super) struct Memory {
    /// What the specimen draws this frame; a section's eyebrow lights by it.
    pub shown: Option<Spec>,
    /// The sections drawn this frame and the part of each the body shows.
    drawn: Vec<(Spec, egui::Rect)>,
    hovered: Option<Spec>,
    last_edit: Option<Spec>,
    prints: Vec<(Spec, u64)>,
    features: Vec<FeatureSetting>,
    /// The layer and tab the fingerprints were taken of.
    subject: Option<(mastik_core::NodeId, TypeTab)>,
    /// The pass this was last stored on: a gap is a popover opened afresh.
    pass: u64,
}

fn memory_id() -> egui::Id {
    egui::Id::new("type-specimen")
}

impl Memory {
    pub(super) fn load(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp::<Memory>(memory_id()))
            .unwrap_or_default()
    }

    fn store(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(memory_id(), self));
    }

    /// Start a frame of the popover: forget what a reopen or another layer or tab
    /// makes stale, note an edit, and decide what is shown.
    pub(super) fn begin(ctx: &egui::Context, s: &TypeSubject, tab: TypeTab) -> Spec {
        let pass = ctx.cumulative_pass_nr();
        let mut m = Self::load(ctx);
        let fresh = m.pass + 1 != pass && m.pass != pass;
        let now: Vec<(Spec, u64)> = Spec::of_tab(tab)
            .iter()
            .map(|t| (*t, print(*t, s)))
            .collect();
        let features = char_style(s).features;
        if fresh || m.subject != Some((s.id, tab)) {
            if fresh || m.subject.map(|(id, _)| id) != Some(s.id) {
                m.last_edit = None;
            }
            m.hovered = None;
        } else if let Some(e) = edited(&m.prints, &now, (&m.features, &features), m.hovered) {
            m.last_edit = Some(e);
        }
        m.prints = now;
        m.features = features;
        m.subject = Some((s.id, tab));
        m.pass = pass;
        m.drawn.clear();
        let shown = choose(m.hovered, m.last_edit, tab, opening(tab, s));
        m.shown = Some(shown);
        m.store(ctx);
        shown
    }

    /// Close a frame: the innermost section under the pointer inside `body` is
    /// hovered; between two sections the last one stays; off the body, none.
    pub(super) fn finish(ctx: &egui::Context, body: egui::Rect) {
        let mut m = Self::load(ctx);
        let pointer = ctx.pointer_hover_pos().filter(|p| body.contains(*p));
        let before = m.hovered;
        m.hovered = match pointer {
            None => None,
            Some(p) => m
                .drawn
                .iter()
                .filter(|(_, r)| r.contains(p))
                .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
                .map(|(s, _)| *s)
                .or(m.hovered),
        };
        let changed = before != m.hovered;
        m.store(ctx);
        if changed {
            ctx.request_repaint();
        }
    }

    /// Note that `spec` was drawn at `rect`, seen through `clip`.
    pub(super) fn drew(ctx: &egui::Context, spec: Spec, rect: egui::Rect, clip: egui::Rect) {
        let seen = rect.intersect(clip);
        if !seen.is_positive() {
            return;
        }
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Memory>(memory_id())
                .drawn
                .push((spec, seen));
        });
    }

    /// Whether `spec`'s eyebrow lights this frame.
    pub(super) fn lit(ctx: &egui::Context, spec: Spec) -> bool {
        ctx.data(|d| d.get_temp::<Memory>(memory_id()))
            .and_then(|m| m.shown)
            .is_some_and(|shown| shown.section() == spec)
    }
}

// --- what the subject shows ---------------------------------------------------

fn attr_family(s: &TypeSubject) -> String {
    match s.shown(CharAttrKind::Family) {
        CharAttr::Family(f) => f,
        _ => s.style.font_family.clone(),
    }
}

/// The character style the range shows: every attribute as the controls read it.
pub(super) fn char_style(s: &TypeSubject) -> TextStyle {
    let mut style = s.style.clone();
    for kind in CharAttrKind::ALL {
        style.set(s.shown(kind));
    }
    style
}

/// The first line of `content`, cut at a word to about `max` characters, or the
/// fallback words where there is nothing to set.
pub(super) fn layer_words(content: &str, max: usize) -> String {
    let first = content
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut out = String::new();
    for w in first.split_whitespace() {
        let len = out.chars().count();
        if len > 0 && len + 1 + w.chars().count() > max {
            break;
        }
        if len > 0 {
            out.push(' ');
        }
        out.push_str(w);
    }
    match out.is_empty() {
        true => FALLBACK_WORDS.to_owned(),
        false => out,
    }
}

/// A length as the readout says it: *12%* of the size, or *4 px*.
fn len_words(l: Length) -> String {
    match l {
        Length::Em(m) => format!("{}%", super::mark_num(m * 100.0)),
        Length::Px(v) => format!("{} px", super::mark_num(v)),
    }
}

// --- the sentence -------------------------------------------------------------

/// What the readout under the specimen says of `spec` on this subject.
pub(super) fn readout(spec: Spec, s: &TypeSubject) -> String {
    let style = char_style(s);
    let p = s.shown_paragraph();
    let size = super::mark_num(style.font_size);
    match spec {
        Spec::Colour => match style.color {
            Some(c) => format!(
                "Its own colour, {}: the text keeps it whatever the layer's fill.",
                ui::hex_of(c)
            ),
            None => "No colour of its own: the text is drawn in the layer's fill.".to_owned(),
        },
        Spec::Case => match style.case {
            TextCase::Original => "As typed: the letters are drawn as they were typed.".to_owned(),
            TextCase::Title => {
                "Each word starts with a capital; the typed text is unchanged.".to_owned()
            }
            TextCase::Upper => {
                "All capitals, drawn over the typed text, which is unchanged.".to_owned()
            }
            TextCase::Lower => {
                "All lower case, drawn over the typed text, which is unchanged.".to_owned()
            }
        },
        Spec::Decoration => {
            let (line, d) = match (style.underline, style.strikethrough) {
                (Some(d), _) => ("Underline", d),
                (None, Some(d)) => ("Strikethrough", d),
                (None, None) => {
                    return "No line. Thickness, offset, style and skip-ink apply once a line is chosen."
                        .to_owned();
                }
            };
            let thick = d.thickness.map_or_else(
                || "the font's own thickness".to_owned(),
                |t| format!("{} thick", len_words(t)),
            );
            let offset = match d.offset {
                None => "at the font's own offset".to_owned(),
                Some(o) if o.resolve(style.font_size) < 0.0 => {
                    format!("{} below the font's place", len_words(negated(o)))
                }
                Some(o) => format!("{} above the font's place", len_words(o)),
            };
            let tail = match (line, d.skip_ink) {
                ("Underline", true) => "; it breaks around the descenders.",
                ("Underline", false) => "; it crosses the descenders.",
                _ => ".",
            };
            format!(
                "{line}, {}, {thick}, {offset}{tail}",
                d.style.label().to_lowercase()
            )
        }
        Spec::Spacing => {
            let word = match style.word_spacing.is_zero() {
                true => "Word spacing as the font sets it".to_owned(),
                false => format!("Word spacing {} wider", len_words(style.word_spacing)),
            };
            let shift = style.baseline_shift.resolve(style.font_size);
            let shift = match shift {
                v if v > 0.0 => format!(
                    "raised {} off the baseline",
                    len_words(style.baseline_shift)
                ),
                v if v < 0.0 => format!(
                    "lowered {} under the baseline",
                    len_words(negated(style.baseline_shift))
                ),
                _ => "on the baseline".to_owned(),
            };
            format!("{word}; the selection sits {shift}. Shown on the 2.")
        }
        Spec::OpticalSize => match style.variations.iter().find(|a| a.tag == OPSZ) {
            None => format!(
                "Auto: drawn with the font's cut for its own size, {size} px. Shown large and \
                 small above, each in its own cut."
            ),
            Some(a) => format!(
                "Manual: the cut made for {} px text, used at {size} px. {}",
                super::mark_num(a.value),
                match a.value > 40.0 {
                    true => "Display cuts have fine hairlines that thin out at small sizes.",
                    false => "Text cuts are sturdier and looser.",
                }
            ),
        },
        Spec::Language => match style.locale.as_deref() {
            None => "No language: shaped by each script's own rules. A language picks the \
                     font's localised letters and the hyphenation rules."
                .to_owned(),
            Some(tag) => {
                let name = super::LANGUAGES
                    .iter()
                    .find(|(t, _)| *t == tag)
                    .map_or(tag, |(_, n)| *n);
                format!(
                    "{name}: the font's letters localised for it, where it has them, and its \
                     hyphenation. Rarely visible at a glance."
                )
            }
        },
        Spec::Axes => {
            let family = attr_family(s);
            let listed: Vec<String> = text::family_axes(&family)
                .iter()
                .filter(|a| own_axis(a.tag) && !a.hidden)
                .map(|a| {
                    let v = style
                        .variations
                        .iter()
                        .find(|c| c.tag == a.tag)
                        .map_or(a.default, |c| c.value);
                    format!("{} {}", a.name.to_lowercase(), super::mark_num(v))
                })
                .collect();
            match listed.is_empty() {
                true => "This font has no axes of its own.".to_owned(),
                false => format!("Drawn at {}.", listed.join(", ")),
            }
        }
        Spec::OpenType => {
            let set = style.features.iter().filter(|f| f.value > 0).count();
            match set {
                0 => "No feature switched on. Move over one to see it drawn.".to_owned(),
                1 => "One feature switched on. Move over one to see it drawn.".to_owned(),
                n => format!("{n} features switched on. Move over one to see it drawn."),
            }
        }
        Spec::Feature(tag) => {
            let on = style.features.iter().any(|f| f.tag == tag && f.value > 0);
            let state = match on {
                true => "On for this layer.",
                false => "Off for this layer.",
            };
            let what = registered(tag).map(|r| r.what).filter(|w| !w.is_empty());
            let name = feature_name(&attr_family(s), tag);
            match (what, sample(tag)) {
                (Some(w), _) => format!("{name}: {}. {state}", w.trim_end_matches('.')),
                (None, Some(_)) => format!("{name}. {state}"),
                (None, None) => {
                    format!("{name}: the font's own tag, with no sample to draw. {state}")
                }
            }
        }
        Spec::SpacingIndent => {
            let indent = match (p.indent.is_zero(), p.hanging) {
                (true, _) => "no indent".to_owned(),
                (false, true) => {
                    format!("lines after the first hang in by {}", len_words(p.indent))
                }
                (false, false) => format!("the first line in by {}", len_words(p.indent)),
            };
            let mut out = format!(
                "{} before each paragraph but the first; {indent}",
                len_words(p.spacing)
            );
            if !p.indent_start.is_zero() {
                out.push_str(&format!(
                    "; every line {} from the start",
                    len_words(p.indent_start)
                ));
            }
            if !p.indent_end.is_zero() {
                out.push_str(&format!(" and {} from the end", len_words(p.indent_end)));
            }
            out.push('.');
            out
        }
        Spec::List => match p.marker {
            None => "Not a list. Pick a marker to make each paragraph an item.".to_owned(),
            Some(m) => format!(
                "Each paragraph an item marked {}, at level {}: each level steps in by one more \
                 start indent.",
                m.label(),
                p.level
            ),
        },
        Spec::LastLine => format!(
            "Justified: every line runs edge to edge but the last, which sits at the {}.",
            s.paragraph.justify_last.label().to_lowercase()
        ),
        Spec::Direction => match s.paragraph.direction {
            TextDirection::Auto => "Auto: each paragraph runs the way its first strong letter \
                                    does. Drawn: an English paragraph, then a Hebrew one."
                .to_owned(),
            TextDirection::Ltr => {
                "Left to right for every paragraph, whatever its script.".to_owned()
            }
            TextDirection::Rtl => {
                "Right to left for every paragraph: lines start at the right edge.".to_owned()
            }
        },
        Spec::Sizing => match s.sizing {
            TextSizing::Auto => {
                "Auto width: one line per paragraph; the box grows sideways with the text."
                    .to_owned()
            }
            TextSizing::AutoHeight(_) => {
                "Auto height: the width is fixed and the text wraps; the box grows down.".to_owned()
            }
            TextSizing::Fixed(_) => "Fixed: the box keeps its size; text that does not fit \
                                     overflows, as Overflow says."
                .to_owned(),
        },
        Spec::Trim => match s.block.trim {
            BoxTrim::None => "None: the box is the whole line box, half the leading above the \
                              first line and below the last."
                .to_owned(),
            BoxTrim::CapToBaseline => "Cap: the box runs from the cap height to the baseline, \
                                       so it lines up with the letters' visible top and bottom."
                .to_owned(),
            BoxTrim::AscentToDescent => {
                "Ascent: the box runs from the font's ascent to its descent; the leading is \
                 trimmed."
                    .to_owned()
            }
        },
        Spec::Overflow => {
            let what = match s.block.overflow {
                TextOverflow::Visible => "Visible: lines past the box are drawn outside it.",
                TextOverflow::Clip => "Clip: cut at the box's edge, through a line if need be.",
                TextOverflow::Ellipsis => {
                    "Ellipsis: the last line that fits ends in \u{201c}\u{2026}\u{201d}."
                }
            };
            match s.block.max_lines {
                0 => what.to_owned(),
                1 => format!("{what} At most 1 line is laid out."),
                n => format!("{what} At most {n} lines are laid out."),
            }
        }
        Spec::MaxLines => match s.block.max_lines {
            0 => "No limit: every line is laid out.".to_owned(),
            1 => "At most 1 line is laid out; the rest are dropped.".to_owned(),
            n => format!("At most {n} lines are laid out; the rest are dropped."),
        },
        Spec::Wrap => match s.paragraph.wrap {
            WrapMode::NoWrap => "No wrap: one line per paragraph, running past the box.".to_owned(),
            WrapMode::Wrap => "Wraps at the box; Word break and Long words say where.".to_owned(),
        },
        Spec::WordBreak => {
            let what = match s.paragraph.word_break {
                WordBreak::Normal => {
                    "By script: between words, and between the characters of \
                                      scripts written without spaces."
                }
                WordBreak::BreakAll => {
                    "Break all: a line may break between any two letters, in \
                                        every script."
                }
                WordBreak::KeepAll => {
                    "Keep all: Chinese, Japanese and Korean break only at \
                                       spaces and punctuation, as words do."
                }
            };
            gated(what, s)
        }
        Spec::LongWords => {
            let what = match s.paragraph.overflow_wrap {
                OverflowWrap::Normal => "Never: a word wider than the box runs past it.",
                OverflowWrap::BreakWord => {
                    "Break word: a word wider than the box is cut, only \
                                            where it has no other break."
                }
                OverflowWrap::Anywhere => {
                    "Anywhere: a word wider than the box is cut at any \
                                           letter, and the box is sized as if it might be."
                }
            };
            gated(what, s)
        }
        Spec::Margins => match s.paragraph.optical_margins {
            true => "Optical margins: the opening quote hangs past the edge, so the letters \
                     line up with the line below."
                .to_owned(),
            false => "Off: the quote sits inside the edge, so the first line looks indented by \
                      its width."
                .to_owned(),
        },
    }
}

/// `what`, with the reason it does nothing under *No wrap*.
fn gated(what: &str, s: &TypeSubject) -> String {
    match s.paragraph.wrap {
        WrapMode::NoWrap => format!("{what} Nothing breaks now: the lines do not wrap."),
        WrapMode::Wrap => what.to_owned(),
    }
}

fn negated(l: Length) -> Length {
    match l {
        Length::Em(m) => Length::Em(-m),
        Length::Px(v) => Length::Px(-v),
    }
}

/// A feature's row name, as the OpenType list names it.
fn feature_name(family: &str, tag: Tag) -> String {
    text::family_features(family)
        .iter()
        .find(|f| f.tag == tag)
        .map_or_else(|| tag.to_string(), |f| feature_label(f).name)
}

// --- the OpenType samples -------------------------------------------------------

/// What a feature changes, set small on its row and large in the specimen:
/// `(tag, the row's sample, the specimen's)`.
const SAMPLES: &[(&str, &str, &str)] = &[
    ("liga", "fi", "office fluff"),
    ("dlig", "st", "first strict"),
    ("clig", "fi", "office fluff"),
    ("hlig", "ct", "act strict"),
    ("calt", "->", "a -> b"),
    ("frac", "1/2", "1/2  3/4"),
    ("afrc", "1/2", "1/2  3/4"),
    ("tnum", "111", "1,111\n8,808"),
    ("pnum", "111", "1,111\n8,808"),
    ("lnum", "1984", "1984 2026"),
    ("onum", "1984", "1984 2026"),
    ("zero", "0", "O0O0"),
    ("smcp", "Ab", "Small caps"),
    ("c2sc", "AB", "SMALL CAPS"),
    ("pcap", "Ab", "Petite caps"),
    ("c2pc", "AB", "PETITE CAPS"),
    ("unic", "Ab", "Unicase"),
    ("case", "(H)", "[H-O]"),
    ("cpsp", "HO", "HOLD"),
    ("sups", "x2", "x2 + y3"),
    ("subs", "H2", "H2O CO2"),
    ("sinf", "H2", "H2O CO2"),
    ("ordn", "1a", "1a 2o"),
    ("swsh", "Q", "Quest"),
    ("titl", "AT", "TITLE"),
    ("salt", "ag", "agile"),
    ("hist", "s", "Longest"),
    ("kern", "AV", "AVATAR"),
    ("ss", "ag", "Rag & gale"),
    ("cv", "ag", "Rag & gale"),
];

/// The row's sample and the specimen's for `tag`; `None` for a tag with none.
pub(super) fn sample(tag: Tag) -> Option<(&'static str, &'static str)> {
    let key = match (stylistic_set(tag), character_variant(tag)) {
        (Some(_), _) => "ss",
        (_, Some(_)) => "cv",
        _ => tag.as_str(),
    };
    SAMPLES
        .iter()
        .find(|(t, ..)| *t == key)
        .map(|(_, row, large)| (*row, *large))
}

/// `features` with `tag` set to `value`, an explicit off included.
pub(super) fn with_feature(
    features: &[FeatureSetting],
    tag: Tag,
    value: u16,
) -> Vec<FeatureSetting> {
    let mut next: Vec<FeatureSetting> = features.iter().copied().filter(|f| f.tag != tag).collect();
    next.push(FeatureSetting { tag, value });
    next.sort_by_key(|f| f.tag);
    next
}

/// The feature an OpenType hover without a row draws: the first one the layer
/// sets, else the first in the list's order that has a sample.
fn default_feature(family: &str, style: &TextStyle) -> Option<Tag> {
    let mut face: Vec<Tag> = text::family_features(family)
        .iter()
        .map(|f| f.tag)
        .collect();
    face.sort_by_key(|t| (feature_rank(*t), t.to_string()));
    face.iter()
        .copied()
        .find(|t| style.features.iter().any(|f| f.tag == *t && f.value > 0))
        .or_else(|| face.iter().copied().find(|t| sample(*t).is_some()))
}

// --- the picture --------------------------------------------------------------

/// One scratch text layer of a specimen.
#[derive(Clone, Debug)]
struct Piece {
    parts: TextParts,
    content: String,
    /// The tile rect the box is placed in: centred in it, or at its top-left.
    within: egui::Rect,
    centred: bool,
    /// Shrink the type until the laid box is no wider than `within`.
    fit: bool,
    /// Outline the laid box, and dash its first baseline.
    mark_box: bool,
    mark_baseline: bool,
}

/// Everything a specimen's texture is drawn from: its key is a hash of this.
#[derive(Clone, Debug)]
pub(super) struct Plan {
    pieces: Vec<Piece>,
    ink: [u8; 4],
    /// A dashed vertical at this x: the box's start edge.
    edge: Option<f32>,
    /// A hairline down the middle, between an Off and an On half.
    halves: bool,
    labels: Vec<(egui::Align2, egui::Rect, String)>,
}

/// What the renderer measured that the overlays are drawn from, in tile points.
#[derive(Clone, Debug, Default)]
pub(super) struct Marks {
    boxes: Vec<egui::Rect>,
    baselines: Vec<(f32, f32, f32)>,
}

/// The tile's whole rect, in its own space.
fn tile() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)
}

/// `style` with its own colour and decoration colours dropped, so the specimen
/// draws in the chrome's ink.
fn inked(mut style: TextStyle, keep_colour: bool) -> TextStyle {
    if !keep_colour {
        style.color = None;
    }
    for d in [&mut style.underline, &mut style.strikethrough]
        .into_iter()
        .flatten()
    {
        d.color = None;
    }
    style
}

/// The layer's face in a sample's style: family, weight, slant and axes, nothing else.
fn face_only(style: &TextStyle, size: f64) -> TextStyle {
    TextStyle {
        font_family: style.font_family.clone(),
        weight: style.weight,
        italic: style.italic,
        variations: style.variations.clone(),
        font_size: size,
        ..TextStyle::default()
    }
}

fn piece(style: TextStyle, content: &str, within: egui::Rect) -> Piece {
    Piece {
        parts: TextParts {
            style,
            ..TextParts::default()
        },
        content: content.to_owned(),
        within,
        centred: true,
        fit: true,
        mark_box: false,
        mark_baseline: false,
    }
}

/// A run of words set centred and wrapped in the tile, at most two lines.
fn wrapped(style: TextStyle, content: &str) -> Piece {
    let mut p = piece(style, content, tile().shrink2(egui::vec2(16.0, 8.0)));
    p.parts.style.line_height = Some(Length::Em(1.25));
    p.parts.sizing = TextSizing::AutoHeight(f64::from(SIZE.x - 32.0));
    p.parts.paragraph.align = TextAlign::Center;
    p.parts.block.max_lines = 2;
    p.parts.block.overflow = TextOverflow::Ellipsis;
    p.fit = false;
    p
}

/// The engine's plan for `spec`, or `None` where the specimen is painted rather
/// than set (the Paragraph tab's bars).
pub(super) fn plan(spec: Spec, s: &TypeSubject, words: &str) -> Option<Plan> {
    let style = char_style(s);
    let ink = color::text().to_srgba_unmultiplied();
    let mut labels = Vec::new();
    let mut halves = false;
    let mut edge = None;
    let pieces = match spec {
        Spec::SpacingIndent | Spec::List | Spec::LastLine | Spec::Direction => return None,
        Spec::Colour => {
            let mut st = inked(style.clone(), true);
            st.font_size = 22.0;
            if st.color.is_none() {
                st.color = Some(s.text_color());
            }
            vec![wrapped(st, &layer_words(words, 40))]
        }
        Spec::Case | Spec::Language => {
            let mut st = inked(style.clone(), false);
            st.font_size = 22.0;
            vec![wrapped(st, &layer_words(words, 40))]
        }
        Spec::Decoration => {
            let mut st = inked(style.clone(), false);
            st.font_size = 40.0;
            st.baseline_shift = Length::ZERO;
            let mut p = piece(st, &layer_words(words, 12), tile().shrink(16.0));
            p.mark_baseline = true;
            labels.push((
                egui::Align2::RIGHT_BOTTOM,
                tile(),
                "Dashed: the baseline".to_owned(),
            ));
            vec![p]
        }
        Spec::Spacing => {
            let mut st = inked(face_only(&style, 24.0), false);
            st.word_spacing = style.word_spacing;
            let mut p = piece(st.clone(), SPACING_SAMPLE, tile().shrink(16.0));
            p.parts.spans.set(
                SPACING_SHIFTED,
                CharAttr::BaselineShift(style.baseline_shift),
                &st,
            );
            p.mark_baseline = true;
            labels.push((
                egui::Align2::RIGHT_BOTTOM,
                tile(),
                "Dashed: the baseline".to_owned(),
            ));
            vec![p]
        }
        Spec::OpticalSize => {
            let big =
                egui::Rect::from_min_size(egui::pos2(16.0, 14.0), egui::vec2(SIZE.x - 32.0, 62.0));
            let small =
                egui::Rect::from_min_size(egui::pos2(16.0, 80.0), egui::vec2(SIZE.x - 32.0, 30.0));
            let mut st = inked(style.clone(), false);
            st.line_height = None;
            st.font_size = 44.0;
            let first = layer_words(words, 1);
            let mut small_st = st.clone();
            small_st.font_size = 14.0;
            labels.push((
                egui::Align2::LEFT_TOP,
                tile(),
                match style.variations.iter().find(|a| a.tag == OPSZ) {
                    None => "opsz auto".to_owned(),
                    Some(a) => format!("opsz {}", super::mark_num(a.value)),
                },
            ));
            vec![
                piece(st, &first, big),
                piece(small_st, &layer_words(words, 40), small),
            ]
        }
        Spec::Axes => {
            let mut st = inked(style.clone(), false);
            st.font_size = 38.0;
            st.line_height = None;
            vec![piece(st, &layer_words(words, 14), tile().shrink(16.0))]
        }
        Spec::OpenType | Spec::Feature(_) => {
            let family = attr_family(s);
            let tag = match spec {
                Spec::Feature(t) => Some(t),
                _ => default_feature(&family, &style),
            };
            let Some((tag, (_, large))) = tag.and_then(|t| sample(t).map(|smp| (t, smp))) else {
                let mut st = inked(style.clone(), false);
                st.font_size = 22.0;
                return Some(Plan {
                    pieces: vec![wrapped(st, &layer_words(words, 40))],
                    ink,
                    edge,
                    halves,
                    labels,
                });
            };
            let set = style
                .features
                .iter()
                .find(|f| f.tag == tag)
                .map_or(1, |f| f.value.max(1));
            let mut base = inked(style.clone(), false);
            base.font_size = 28.0;
            base.line_height = Some(Length::Em(1.15));
            base.case = TextCase::Original;
            let half_w = SIZE.x / 2.0;
            let left = egui::Rect::from_min_size(
                egui::pos2(8.0, 20.0),
                egui::vec2(half_w - 16.0, SIZE.y - 28.0),
            );
            let right = left.translate(egui::vec2(half_w, 0.0));
            let mut off = base.clone();
            off.features = with_feature(&base.features, tag, 0);
            let mut on = base;
            on.features = with_feature(&on.features, tag, set);
            halves = true;
            let top = |r: egui::Rect| {
                egui::Rect::from_min_max(egui::pos2(r.left(), 0.0), egui::pos2(r.right(), r.top()))
            };
            labels.push((
                egui::Align2::LEFT_TOP,
                top(left.expand2(egui::vec2(2.0, 0.0))),
                "Off".to_owned(),
            ));
            labels.push((
                egui::Align2::LEFT_TOP,
                top(right.expand2(egui::vec2(2.0, 0.0))),
                "On".to_owned(),
            ));
            vec![piece(off, large, left), piece(on, large, right)]
        }
        Spec::Sizing => {
            let mut st = face_only(&style, 18.0);
            st.line_height = Some(Length::Em(1.25));
            let mut p = piece(st, SIZING_SAMPLE, tile().shrink2(egui::vec2(12.0, 10.0)));
            p.fit = false;
            p.parts.sizing = match s.sizing {
                TextSizing::Auto => TextSizing::Auto,
                TextSizing::AutoHeight(_) => TextSizing::AutoHeight(150.0),
                TextSizing::Fixed(_) => TextSizing::Fixed(Size::new(150.0, 40.0)),
            };
            p.mark_box = true;
            labels.push((
                egui::Align2::RIGHT_BOTTOM,
                tile(),
                "Outlined: the box".to_owned(),
            ));
            vec![p]
        }
        Spec::Trim => {
            let mut st = face_only(&style, 60.0);
            st.line_height = match style.line_height {
                Some(Length::Px(v)) => Some(Length::Em(v / style.font_size.max(1.0))),
                other => other,
            };
            let mut p = piece(st, TRIM_SAMPLE, tile().shrink(8.0));
            p.parts.block.trim = s.block.trim;
            p.fit = false;
            p.mark_box = true;
            p.mark_baseline = true;
            labels.push((
                egui::Align2::RIGHT_BOTTOM,
                tile(),
                "Outlined: the box".to_owned(),
            ));
            vec![p]
        }
        Spec::Overflow | Spec::MaxLines => {
            let mut st = face_only(&style, 13.0);
            st.line_height = Some(Length::Px(20.0));
            let at = egui::Rect::from_min_size(egui::pos2(24.0, 16.0), egui::vec2(200.0, 60.0));
            let mut p = piece(st, OVERFLOW_SAMPLE, at);
            p.centred = false;
            p.fit = false;
            p.parts.sizing = TextSizing::Fixed(Size::new(200.0, 60.0));
            p.parts.block.overflow = s.block.overflow;
            p.parts.block.max_lines = s.block.max_lines;
            p.mark_box = true;
            vec![p]
        }
        Spec::Wrap | Spec::WordBreak | Spec::LongWords => {
            let mut st = face_only(&style, 13.0);
            st.line_height = Some(Length::Px(18.0));
            let at = egui::Rect::from_min_size(egui::pos2(24.0, 14.0), egui::vec2(120.0, 100.0));
            let mut p = piece(st, WRAP_SAMPLE, at);
            p.centred = false;
            p.fit = false;
            p.parts.sizing = TextSizing::Fixed(Size::new(120.0, 100.0));
            p.parts.paragraph.wrap = s.paragraph.wrap;
            p.parts.paragraph.word_break = s.paragraph.word_break;
            p.parts.paragraph.overflow_wrap = s.paragraph.overflow_wrap;
            p.mark_box = true;
            vec![p]
        }
        Spec::Margins => {
            let mut st = face_only(&style, 17.0);
            st.line_height = Some(Length::Em(1.4));
            let at = egui::Rect::from_min_size(egui::pos2(28.0, 22.0), egui::vec2(196.0, 90.0));
            let mut p = piece(st, MARGIN_SAMPLE, at);
            p.centred = false;
            p.fit = false;
            p.parts.sizing = TextSizing::AutoHeight(196.0);
            p.parts.paragraph.optical_margins = s.paragraph.optical_margins;
            edge = Some(at.left());
            labels.push((
                egui::Align2::RIGHT_BOTTOM,
                tile(),
                "Dashed: the box's edge".to_owned(),
            ));
            vec![p]
        }
    };
    Some(Plan {
        pieces,
        ink,
        edge,
        halves,
        labels,
    })
}

/// The texture key for `plan` at `ppp`: changes with every value the drawing reads.
pub(super) fn plan_key(plan: &Plan, ppp: f32) -> u64 {
    hash_of(&(format!("{plan:?}"), ppp.to_bits()))
}

/// Lay out `content` in `parts`, shrinking the type to `max_w` when asked.
fn laid(parts: &mut TextParts, content: &str, max_w: Option<f64>) -> text::TextLayout {
    let first = text::layout(parts.as_ref(content));
    let Some(max_w) = max_w.filter(|w| first.size.width > *w && first.size.width > 0.0) else {
        return first;
    };
    let k = max_w / first.size.width;
    parts.style.font_size = (parts.style.font_size * k).max(mastik_core::MIN_FONT_SIZE);
    text::layout(parts.as_ref(content))
}

/// A scratch document holding `pieces`, each at its offset, filled in `ink`.
fn scratch(
    pieces: &[(TextParts, String, (f64, f64))],
    ink: [u8; 4],
) -> (Document, Vec<mastik_core::NodeId>) {
    let mut ids = IdSource::new(1);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let mut made = Vec::new();
    let mut ops = Vec::new();
    for (i, (parts, content, at)) in pieces.iter().enumerate() {
        let id = ids.mint();
        made.push(id);
        ops.push(Operation::CreateNode {
            id,
            parent: root,
            index: i,
            kind: NodeKind::Text {
                content: content.clone(),
                style: Box::new(parts.style.clone()),
                spans: parts.spans.clone(),
                para_spans: parts.para_spans.clone(),
                paragraph: parts.paragraph.clone(),
                block: parts.block,
                sizing: parts.sizing,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: Some(Affine::translate(*at)),
            name: None,
        });
    }
    let [r, g, b, a] = ink;
    let fill = mastik_core::Fill {
        brush: mastik_core::Brush::Solid(Color::from_rgba8(r, g, b, a)).into(),
        visible: true,
    };
    for id in &made {
        ops.push(Operation::SetFills {
            id: *id,
            fills: mastik_core::keyed_by_position([fill.clone()]),
        });
    }
    // A scratch document of fresh nodes cannot refuse its own creation.
    let _ = doc.apply(&Transaction(ops));
    (doc, made)
}

fn render(
    doc: &Document,
    ids: &[mastik_core::NodeId],
    view: mastik_core::kurbo::Rect,
    ppp: f32,
) -> (Vec<u8>, u32, u32) {
    let res = Resolved::rebuild(doc);
    let w = ((view.width() as f32 * ppp).round() as u32).max(1);
    let h = ((view.height() as f32 * ppp).round() as u32).max(1);
    let vp = mastik_render::Viewport {
        view,
        pixel_size: (w, h),
    };
    mastik_render::VelloCpuRenderer::new().render_subtrees_with(
        doc,
        &res,
        &vp,
        &mastik_render::ImageStore::default(),
        ids,
        &mastik_render::RenderOverrides::default(),
    )
}

/// Draw `plan` into the tile at `ppp`: the RGBA8 and what the overlays need.
pub(super) fn draw(plan: &Plan, ppp: f32) -> ((Vec<u8>, u32, u32), Marks) {
    let mut marks = Marks::default();
    let mut placed = Vec::new();
    for p in &plan.pieces {
        let mut parts = p.parts.clone();
        let fit = p.fit.then_some(f64::from(p.within.width()));
        let l = laid(&mut parts, &p.content, fit);
        let (w, h) = (l.size.width as f32, l.size.height as f32);
        let top_left = match p.centred {
            true => p.within.center() - egui::vec2(w, h) / 2.0,
            false => p.within.min,
        };
        let at = (
            f64::from(top_left.x) - l.origin.x,
            f64::from(top_left.y) - l.origin.y,
        );
        if p.mark_box {
            marks
                .boxes
                .push(egui::Rect::from_min_size(top_left, egui::vec2(w, h)));
        }
        if p.mark_baseline
            && let Some(b) = l.baselines.first()
        {
            let y = (at.1 + b) as f32;
            marks.baselines.push((y, top_left.x, top_left.x + w));
        }
        placed.push((parts, p.content.clone(), at));
    }
    let (doc, ids) = scratch(&placed, plan.ink);
    let view = mastik_core::kurbo::Rect::new(0.0, 0.0, f64::from(SIZE.x), f64::from(SIZE.y));
    (render(&doc, &ids, view, ppp), marks)
}

/// A row sample: `content` in the layer's face with `features`, drawn tight
/// round its box at `size` px.
pub(super) fn draw_row_sample(
    style: &TextStyle,
    content: &str,
    features: Vec<FeatureSetting>,
    size: f64,
    ink: [u8; 4],
    ppp: f32,
) -> (Vec<u8>, u32, u32) {
    let mut st = face_only(style, size);
    st.features = features;
    st.line_height = None;
    let parts = TextParts {
        style: st,
        ..TextParts::default()
    };
    let l = text::layout(parts.as_ref(content));
    let at = (-l.origin.x, -l.origin.y);
    let (doc, ids) = scratch(&[(parts, content.to_owned(), at)], ink);
    let view =
        mastik_core::kurbo::Rect::new(0.0, 0.0, l.size.width.max(1.0), l.size.height.max(1.0));
    render(&doc, &ids, view, ppp)
}

/// The key of a row sample's texture.
pub(super) fn row_sample_key(
    style: &TextStyle,
    content: &str,
    tag: Tag,
    value: u16,
    ink: [u8; 4],
    ppp: f32,
) -> u64 {
    hash_of(&(
        format!("{:?}", face_only(style, 0.0)),
        content,
        tag,
        value,
        ink,
        ppp.to_bits(),
    ))
}

/// Paint the overlays of an engine specimen over its tile at `tile_rect`.
pub(super) fn paint_overlays(p: &egui::Painter, tile_rect: egui::Rect, plan: &Plan, marks: &Marks) {
    let at = |r: egui::Rect| r.translate(tile_rect.min.to_vec2());
    let mark = egui::Stroke::new(1.0, color::accent_400());
    for b in &marks.boxes {
        p.rect_stroke(
            at(*b),
            egui::CornerRadius::ZERO,
            mark,
            egui::StrokeKind::Outside,
        );
    }
    for (y, x0, x1) in &marks.baselines {
        let o = tile_rect.min;
        let line = [
            egui::pos2(o.x + x0 - 8.0, o.y + y),
            egui::pos2(o.x + x1 + 8.0, o.y + y),
        ];
        p.extend(egui::Shape::dashed_line(&line, mark, 3.0, 2.0));
    }
    if let Some(x) = plan.edge {
        let x = tile_rect.left() + x;
        let line = [
            egui::pos2(x, tile_rect.top() + 8.0),
            egui::pos2(x, tile_rect.bottom() - 8.0),
        ];
        p.extend(egui::Shape::dashed_line(&line, mark, 3.0, 2.0));
    }
    if plan.halves {
        let x = tile_rect.center().x;
        p.line_segment(
            [
                egui::pos2(x, tile_rect.top()),
                egui::pos2(x, tile_rect.bottom()),
            ],
            egui::Stroke::new(1.0, color::field_border()),
        );
    }
    for (align, r, text) in &plan.labels {
        ui::tile_corner_label(p, at(*r), *align, text);
    }
}

// --- the Paragraph tab's bars ---------------------------------------------------

/// The bars' box: its start edge and width in the tile.
const BARS_L: f32 = 24.0;
const BARS_W: f32 = 200.0;
/// One line of bars: its bar's height and the pitch to the next.
const BAR_H: f32 = 5.0;
const BAR_PITCH: f32 = 11.0;
/// Between the two paragraphs at no paragraph spacing, so they read as two.
const PARA_GAP: f32 = 4.0;

/// A length on the bars' scale: a line of type is one [`BAR_PITCH`].
fn bar_len(l: Length, font_size: f64, line: f64) -> f32 {
    let px = l.resolve(font_size);
    ((px / line.max(1.0)) as f32 * BAR_PITCH).clamp(-BARS_W / 2.0, BARS_W / 2.0)
}

/// Paint the Paragraph tab's specimen for `spec`: two paragraphs as bars, what
/// the section sets shaded.
pub(super) fn paint_bars(p: &egui::Painter, tile_rect: egui::Rect, spec: Spec, s: &TypeSubject) {
    let para = s.shown_paragraph();
    let size = s.font_size();
    let line = s.line_height.unwrap_or(size * 1.2);
    let o = tile_rect.min.to_vec2();
    let ink = theme::text::muted();
    let band = color::accent_a(70);
    let edge = egui::Stroke::new(1.0, color::accent_400());
    let len = |l: Length| bar_len(l, size, line).max(0.0);
    let (start_i, end_i) = match spec {
        Spec::SpacingIndent | Spec::List => (len(para.indent_start), len(para.indent_end)),
        _ => (0.0, 0.0),
    };
    let first = match spec {
        Spec::SpacingIndent => len(para.indent),
        _ => 0.0,
    };
    let before = match spec {
        Spec::SpacingIndent => len(para.spacing).min(24.0),
        _ => 0.0,
    };
    let marker = para.marker.filter(|_| spec == Spec::List);
    let level = marker.map_or(0.0, |_| start_i * f32::from(para.level));
    let justified = spec == Spec::LastLine;
    let ragged = [1.0, 0.93, 0.56];
    // Six lines and the space between the two paragraphs, centred down the tile.
    let mut y = (SIZE.y - (6.0 * BAR_PITCH + before + PARA_GAP)) / 2.0;
    let top = y - PARA_GAP;
    let mut bands: Vec<egui::Rect> = Vec::new();
    let mut bars: Vec<egui::Rect> = Vec::new();
    let mut marks: Vec<(egui::Pos2, String)> = Vec::new();
    for k in 0..2 {
        if k == 1 {
            if before > 0.0 {
                bands.push(egui::Rect::from_min_size(
                    egui::pos2(BARS_L, y),
                    egui::vec2(BARS_W, before),
                ));
            }
            y += before + PARA_GAP;
        }
        let rtl = match (spec, s.paragraph.direction) {
            (Spec::Direction, TextDirection::Rtl) => true,
            (Spec::Direction, TextDirection::Auto) => k == 1,
            _ => false,
        };
        for i in 0..3 {
            let full = BARS_W - start_i - end_i - level;
            let ind = match para.hanging {
                true if i > 0 => first,
                false if i == 0 => first,
                _ => 0.0,
            };
            let mut x = BARS_L + start_i + level + ind;
            let share = match (justified, i) {
                (true, 2) => 0.5,
                (true, _) => 1.0,
                (false, i) => ragged[i],
            };
            let w = (full * share).min(full - ind).max(8.0);
            if justified && i == 2 {
                let room = full - ind - w;
                x += match s.paragraph.justify_last {
                    JustifyLast::Start => 0.0,
                    JustifyLast::Center => room / 2.0,
                    JustifyLast::End => room,
                };
            }
            if rtl {
                x = BARS_L + BARS_W - (x - BARS_L) - w;
            }
            if spec == Spec::SpacingIndent && ind > 0.0 {
                let bx = if rtl { x + w } else { x - ind };
                bands.push(egui::Rect::from_min_size(
                    egui::pos2(bx, y - 1.0),
                    egui::vec2(ind, BAR_H + 2.0),
                ));
            }
            bars.push(egui::Rect::from_min_size(
                egui::pos2(x, y),
                egui::vec2(w, BAR_H),
            ));
            if let Some(m) = marker.filter(|_| i == 0) {
                marks.push((egui::pos2(x - ind - 4.0, y + BAR_H / 2.0), m.text(k + 1)));
            }
            y += BAR_PITCH;
        }
    }
    if start_i > 0.0 {
        bands.push(egui::Rect::from_min_max(
            egui::pos2(BARS_L, top),
            egui::pos2(BARS_L + start_i, y),
        ));
    }
    if end_i > 0.0 {
        bands.push(egui::Rect::from_min_max(
            egui::pos2(BARS_L + BARS_W - end_i, top),
            egui::pos2(BARS_L + BARS_W, y),
        ));
    }
    for b in bands {
        p.rect_filled(b.translate(o), egui::CornerRadius::ZERO, band);
    }
    for b in bars {
        p.rect_filled(b.translate(o), egui::CornerRadius::same(2), ink);
    }
    for (at, text) in marks {
        p.text(
            at + o,
            egui::Align2::RIGHT_CENTER,
            text,
            egui::FontId::proportional(ui::EYEBROW_PT),
            ink,
        );
    }
    for x in [BARS_L, BARS_L + BARS_W] {
        let x = tile_rect.left() + x;
        let line = [
            egui::pos2(x, tile_rect.top() + 8.0),
            egui::pos2(x, tile_rect.bottom() - 8.0),
        ];
        p.extend(egui::Shape::dashed_line(&line, edge, 3.0, 2.0));
    }
    let tag = match spec {
        Spec::SpacingIndent => "Shaded: the space and indents",
        Spec::List => "Each item marked",
        Spec::LastLine => "Justified",
        Spec::Direction => "Dashed: the box's edges",
        _ => "",
    };
    ui::tile_corner_label(p, tile_rect, egui::Align2::RIGHT_BOTTOM, tag);
}

// --- the drawn segment cells ----------------------------------------------------

/// A bar of a cell's picture, `h` tall, from `(x, y)` in the cell's centred box.
fn cell_bar(p: &egui::Painter, at: egui::Pos2, w: f32, h: f32, ink: egui::Color32) {
    p.rect_filled(
        egui::Rect::from_min_size(at, egui::vec2(w, h)),
        egui::CornerRadius::same(1),
        ink,
    );
}

/// The picture box centred in a cell: `w` × `h`, its top-left.
fn cell_box(rect: egui::Rect, w: f32, h: f32) -> egui::Pos2 {
    rect.center() - egui::vec2(w, h) / 2.0
}

/// *Ab*, plain, underlined or struck through: the decoration cells.
pub(super) fn paint_decoration_cell(p: &egui::Painter, rect: egui::Rect, i: usize, on: bool) {
    let ink = ui::segment_ink(on);
    let r = p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "Ab",
        egui::FontId::proportional(ui::CONTROL_PT),
        ink,
    );
    let y = match i {
        1 => r.bottom() - 2.0,
        2 => r.center().y + 1.0,
        _ => return,
    };
    p.line_segment(
        [
            egui::pos2(r.left() - 1.0, y),
            egui::pos2(r.right() + 1.0, y),
        ],
        egui::Stroke::new(1.0, ink),
    );
}

/// A short line in the style it names.
pub(super) fn paint_line_style_cell(
    p: &egui::Painter,
    rect: egui::Rect,
    style: LineStyle,
    on: bool,
) {
    let ink = ui::segment_ink(on);
    let (w, y) = (26.0, rect.center().y);
    let x0 = rect.center().x - w / 2.0;
    let stroke = egui::Stroke::new(1.4, ink);
    let line = [egui::pos2(x0, y), egui::pos2(x0 + w, y)];
    match style {
        LineStyle::Solid => {
            p.line_segment(line, stroke);
        }
        LineStyle::Dashed => p.extend(egui::Shape::dashed_line(&line, stroke, 5.0, 3.0)),
        LineStyle::Dotted => {
            let mut x = x0 + 1.0;
            while x <= x0 + w {
                p.circle_filled(egui::pos2(x, y), 1.0, ink);
                x += 4.0;
            }
        }
        LineStyle::Wavy => {
            let pts: Vec<egui::Pos2> = (0..=26)
                .map(|k| {
                    let t = k as f32;
                    egui::pos2(x0 + t, y + 2.0 * (t / 6.0 * std::f32::consts::TAU).sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, stroke));
        }
    }
}

/// *gyp* with its underline crossing the descenders, or broken round them.
pub(super) fn paint_skip_cell(p: &egui::Painter, rect: egui::Rect, skips: bool, on: bool) {
    let ink = ui::segment_ink(on);
    let r = p.text(
        rect.center() - egui::vec2(0.0, 2.0),
        egui::Align2::CENTER_CENTER,
        "gyp",
        egui::FontId::proportional(ui::CONTROL_PT),
        ink,
    );
    let y = r.bottom() - 3.0;
    let stroke = egui::Stroke::new(1.0, ink);
    let (x0, x1) = (r.left() - 2.0, r.right() + 2.0);
    if !skips {
        p.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
        return;
    }
    // A gap round each of the three descenders, at a third of the word each.
    let third = r.width() / 3.0;
    let mut from = x0;
    for k in 0..3 {
        let mid = r.left() + third * (k as f32 + 0.5);
        p.line_segment([egui::pos2(from, y), egui::pos2(mid - 2.5, y)], stroke);
        from = mid + 2.5;
    }
    p.line_segment([egui::pos2(from, y), egui::pos2(x1, y)], stroke);
}

/// The three sizings: a box that grows sideways, one that grows down, one held.
pub(super) fn paint_sizing_cell(p: &egui::Painter, rect: egui::Rect, i: usize, on: bool) {
    let ink = ui::segment_ink(on);
    let stroke = egui::Stroke::new(1.0, ink);
    let c = rect.center();
    let arrow = |from: egui::Pos2, to: egui::Pos2| {
        p.arrow(from, to - from, stroke);
    };
    match i {
        0 => {
            let b = egui::Rect::from_center_size(c, egui::vec2(14.0, 8.0));
            p.rect_stroke(
                b,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
            arrow(
                egui::pos2(b.left() - 2.0, c.y),
                egui::pos2(b.left() - 7.0, c.y),
            );
            arrow(
                egui::pos2(b.right() + 2.0, c.y),
                egui::pos2(b.right() + 7.0, c.y),
            );
        }
        1 => {
            let b = egui::Rect::from_center_size(c - egui::vec2(0.0, 3.0), egui::vec2(14.0, 9.0));
            p.rect_stroke(
                b,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
            arrow(
                egui::pos2(c.x, b.bottom() + 1.0),
                egui::pos2(c.x, b.bottom() + 6.0),
            );
        }
        _ => {
            let b = egui::Rect::from_center_size(c, egui::vec2(14.0, 12.0));
            p.rect_stroke(
                b,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
            for corner in [
                b.left_top(),
                b.right_top(),
                b.left_bottom(),
                b.right_bottom(),
            ] {
                p.rect_filled(
                    egui::Rect::from_center_size(corner, egui::vec2(3.0, 3.0)),
                    egui::CornerRadius::ZERO,
                    ink,
                );
            }
        }
    }
}

/// *Hg* with the box a trim gives it drawn round it.
pub(super) fn paint_trim_cell(p: &egui::Painter, rect: egui::Rect, trim: BoxTrim, on: bool) {
    let ink = ui::segment_ink(on);
    let pt = ui::CONTROL_PT;
    let r = p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "Hg",
        egui::FontId::proportional(pt),
        ink,
    );
    // Inter's proportions at `pt`: the baseline sits a fifth of the line above
    // the row's bottom; caps rise 0.73 em, ascent 0.97, descent 0.24.
    let base = r.bottom() - r.height() * 0.2;
    let (top, bottom) = match trim {
        BoxTrim::None => (rect.top() + 3.0, rect.bottom() - 3.0),
        BoxTrim::CapToBaseline => (base - 0.73 * pt, base),
        BoxTrim::AscentToDescent => (base - 0.97 * pt, base + 0.24 * pt),
    };
    let b = egui::Rect::from_min_max(
        egui::pos2(r.left() - 2.0, top),
        egui::pos2(r.right() + 2.0, bottom),
    );
    p.rect_stroke(
        b,
        egui::CornerRadius::ZERO,
        egui::Stroke::new(1.0, ink),
        egui::StrokeKind::Outside,
    );
}

/// A box with three lines of text: past its bottom, cut at it, or ending in dots.
pub(super) fn paint_overflow_cell(p: &egui::Painter, rect: egui::Rect, o: TextOverflow, on: bool) {
    let ink = ui::segment_ink(on);
    let at = cell_box(rect, 22.0, 18.0);
    let b = egui::Rect::from_min_size(at, egui::vec2(22.0, 11.0));
    p.rect_stroke(
        b,
        egui::CornerRadius::ZERO,
        egui::Stroke::new(1.0, ink),
        egui::StrokeKind::Inside,
    );
    let row = |k: f32| egui::pos2(at.x + 3.0, at.y + 2.5 + k * 4.0);
    cell_bar(p, row(0.0), 16.0, 2.0, ink);
    match o {
        TextOverflow::Visible => {
            cell_bar(p, row(1.0), 16.0, 2.0, ink);
            cell_bar(p, row(2.0), 12.0, 2.0, ink);
            cell_bar(p, row(3.0), 9.0, 2.0, ink);
        }
        TextOverflow::Clip => {
            cell_bar(p, row(1.0), 16.0, 2.0, ink);
        }
        TextOverflow::Ellipsis => {
            cell_bar(p, row(1.0), 10.0, 2.0, ink);
            for k in 0..3 {
                p.circle_filled(row(1.0) + egui::vec2(12.0 + 2.0 * k as f32, 1.0), 0.7, ink);
            }
        }
    }
}

/// Dashed box edges with a line running past them, or lines held inside.
pub(super) fn paint_wrap_cell(p: &egui::Painter, rect: egui::Rect, w: WrapMode, on: bool) {
    let ink = ui::segment_ink(on);
    let at = cell_box(rect, 28.0, 14.0);
    let stroke = egui::Stroke::new(1.0, ink);
    for x in [at.x, at.x + 18.0] {
        let line = [egui::pos2(x, at.y), egui::pos2(x, at.y + 14.0)];
        p.extend(egui::Shape::dashed_line(&line, stroke, 1.5, 1.5));
    }
    match w {
        WrapMode::NoWrap => cell_bar(p, egui::pos2(at.x + 1.5, at.y + 6.0), 26.0, 2.0, ink),
        WrapMode::Wrap => {
            cell_bar(p, egui::pos2(at.x + 1.5, at.y + 2.0), 15.0, 2.0, ink);
            cell_bar(p, egui::pos2(at.x + 1.5, at.y + 6.0), 15.0, 2.0, ink);
            cell_bar(p, egui::pos2(at.x + 1.5, at.y + 10.0), 8.0, 2.0, ink);
        }
    }
}

/// Two full lines and a short last one at the start, the centre or the end.
pub(super) fn paint_last_line_cell(p: &egui::Painter, rect: egui::Rect, j: JustifyLast, on: bool) {
    let ink = ui::segment_ink(on);
    let at = cell_box(rect, 22.0, 12.0);
    cell_bar(p, at, 22.0, 2.0, ink);
    cell_bar(p, at + egui::vec2(0.0, 5.0), 22.0, 2.0, ink);
    let x = match j {
        JustifyLast::Start => 0.0,
        JustifyLast::Center => 5.5,
        JustifyLast::End => 11.0,
    };
    cell_bar(p, at + egui::vec2(x, 10.0), 11.0, 2.0, ink);
}

/// *Auto* in words; left to right and right to left as ragged lines.
pub(super) fn paint_direction_cell(
    p: &egui::Painter,
    rect: egui::Rect,
    d: TextDirection,
    on: bool,
) {
    let ink = ui::segment_ink(on);
    if d == TextDirection::Auto {
        return ui::segment_label(p, rect, d.label(), on);
    }
    let at = cell_box(rect, 22.0, 12.0);
    for (k, w) in [16.0, 11.0, 19.0].into_iter().enumerate() {
        let x = match d {
            TextDirection::Rtl => 22.0 - w,
            _ => 0.0,
        };
        cell_bar(p, at + egui::vec2(x, 5.0 * k as f32), w, 2.0, ink);
    }
}

/// A first line indented, or the lines after it hanging in.
pub(super) fn paint_indent_cell(p: &egui::Painter, rect: egui::Rect, hanging: bool, on: bool) {
    let ink = ui::segment_ink(on);
    let at = cell_box(rect, 22.0, 12.0);
    for k in 0..3 {
        let inset = match (hanging, k) {
            (false, 0) | (true, 1 | 2) => 6.0,
            _ => 0.0,
        };
        cell_bar(
            p,
            at + egui::vec2(inset, 5.0 * k as f32),
            22.0 - inset,
            2.0,
            ink,
        );
    }
}

/// A list marker as it draws, or a dash for none.
pub(super) fn paint_marker_cell(
    p: &egui::Painter,
    rect: egui::Rect,
    m: Option<ListMarker>,
    on: bool,
) {
    let text = m.map_or_else(|| "\u{2013}".to_owned(), |m| m.text(1));
    ui::segment_label(p, rect, &text, on);
}

#[cfg(test)]
mod tests {
    //! Names in this module's prose use plain backticks: `cargo doc` cannot see it.

    use super::*;
    use crate::app::MastikApp;
    use mastik_core::{BlockStyle, CharSpans, NodeId, ParaSpans, ParagraphStyle};

    fn subject(app: &MastikApp, id: NodeId) -> TypeSubject {
        TypeSubject::of(app, id).expect("a text subject")
    }

    fn tag(s: &str) -> Tag {
        Tag::parse(s).expect("a four-letter tag")
    }

    /// A headless app holding text layers made by `parts`, all selected.
    fn app_of(
        parts: &[(&str, BlockStyle, ParagraphStyle)],
    ) -> (egui::Context, MastikApp, Vec<NodeId>) {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let mut made = Vec::new();
        for (i, (content, block, paragraph)) in parts.iter().enumerate() {
            let id = ids.mint();
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Text {
                    content: (*content).into(),
                    style: Box::new(TextStyle {
                        font_family: "Inter".into(),
                        font_size: 20.0,
                        ..TextStyle::default()
                    }),
                    spans: CharSpans::default(),
                    para_spans: ParaSpans::default(),
                    paragraph: paragraph.clone(),
                    block: *block,
                    sizing: TextSizing::Auto,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: Some(Affine::translate((40.0 + 200.0 * i as f64, 40.0))),
                name: Some(format!("Heading {}", i + 1)),
            }]))
            .expect("a text node");
            made.push(id);
        }
        app.session.adopt_document(doc, None);
        app.session.selection.set(made.clone());
        (ctx, app, made)
    }

    fn trimmed() -> BlockStyle {
        crate::fonts::FontService::default_text_parts().block
    }

    /// One whole app frame on a tall screen.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1320.0, 1600.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame))
    }

    fn settle(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let _ = frame(ctx, app, events);
        let _ = frame(ctx, app, Vec::new());
        frame(ctx, app, Vec::new())
    }

    fn drawn_rect(ctx: &egui::Context, spec: Spec) -> egui::Rect {
        Memory::load(ctx)
            .drawn
            .iter()
            .find(|(s, _)| *s == spec)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("{spec:?} was drawn"))
    }

    fn popover(ctx: &egui::Context) -> egui::Rect {
        ctx.memory(|m| m.area_rect(egui::Id::new("type-menu")))
            .expect("the type popover is up")
    }

    fn texts(out: &egui::FullOutput) -> Vec<(String, egui::Color32)> {
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.job.text.clone(),
                    t.galley
                        .job
                        .sections
                        .first()
                        .map_or(t.fallback_color, |s| s.format.color),
                )),
                _ => None,
            })
            .collect()
    }

    /// The pointer's section wins, then the last edit on this tab, then the
    /// section the tab opened on; another tab's hover or edit is passed over.
    /// flip: `choose` trying `last_edit` before `hovered` → fails at "the pointer wins".
    #[test]
    fn the_specimen_follows_the_pointer_then_the_last_edit_then_the_opening() {
        let block = TypeTab::Block;
        assert_eq!(
            choose(Some(Spec::Wrap), Some(Spec::Trim), block, Spec::Sizing),
            Spec::Wrap,
            "the pointer wins"
        );
        assert_eq!(
            choose(None, Some(Spec::Trim), block, Spec::Sizing),
            Spec::Trim,
            "then the edit"
        );
        assert_eq!(
            choose(None, None, block, Spec::Sizing),
            Spec::Sizing,
            "then the opening"
        );
        assert_eq!(
            choose(Some(Spec::Case), Some(Spec::List), block, Spec::Sizing),
            Spec::Sizing,
            "another tab's hover and edit are not this tab's"
        );
    }

    /// An edit is named by the section whose value moved, the hovered one first
    /// where several did; an OpenType edit names its tag.
    /// flip: `edited` ignoring `hovered` → fails at "the hovered one".
    #[test]
    fn an_edit_is_named_by_the_section_whose_value_moved() {
        let before = [(Spec::Trim, 1), (Spec::Overflow, 1), (Spec::Wrap, 1)];
        let one = [(Spec::Trim, 1), (Spec::Overflow, 2), (Spec::Wrap, 1)];
        assert_eq!(
            edited(&before, &before, (&[], &[]), None),
            None,
            "an idle frame is no edit"
        );
        assert_eq!(
            edited(&before, &one, (&[], &[]), None),
            Some(Spec::Overflow)
        );
        let two = [(Spec::Trim, 2), (Spec::Overflow, 2), (Spec::Wrap, 1)];
        assert_eq!(
            edited(&before, &two, (&[], &[]), Some(Spec::Overflow)),
            Some(Spec::Overflow),
            "the hovered one"
        );
        let liga = FeatureSetting {
            tag: tag("liga"),
            value: 0,
        };
        let frac = FeatureSetting {
            tag: tag("frac"),
            value: 1,
        };
        let was = [(Spec::OpenType, 1)];
        let now = [(Spec::OpenType, 2)];
        assert_eq!(
            edited(
                &was,
                &now,
                (&[liga], &[liga, frac]),
                Some(Spec::Feature(tag("liga")))
            ),
            Some(Spec::Feature(tag("frac"))),
            "the tag that moved, not the one under the pointer"
        );
    }

    /// A tab opens on its first section off what new text is given, else on its
    /// first section.
    /// flip: `unusual(Spec::Trim)` comparing against `BlockStyle::default()` → fails at "new text's trim".
    #[test]
    fn a_tab_opens_on_its_first_section_off_the_default() {
        let (_ctx, app, ids) = app_of(&[("hello", trimmed(), ParagraphStyle::default())]);
        let s = subject(&app, ids[0]);
        assert_eq!(
            opening(TypeTab::Block, &s),
            Spec::Sizing,
            "new text's trim is not unusual"
        );
        assert_eq!(opening(TypeTab::Character, &s), Spec::Colour);

        let untrimmed = BlockStyle {
            trim: BoxTrim::None,
            ..trimmed()
        };
        let listed = ParagraphStyle {
            marker: Some(ListMarker::Decimal),
            ..Default::default()
        };
        let (_ctx, app, ids) = app_of(&[("hello", untrimmed, listed)]);
        let s = subject(&app, ids[0]);
        assert_eq!(opening(TypeTab::Block, &s), Spec::Trim);
        assert_eq!(opening(TypeTab::Paragraph, &s), Spec::List);
    }

    /// The readout says in words what the value does.
    /// flip: the `Ellipsis` arm's sentence moved under `Clip` → fails at "the ellipsis".
    #[test]
    fn the_readout_says_what_the_value_does() {
        let block = BlockStyle {
            overflow: TextOverflow::Ellipsis,
            max_lines: 2,
            ..trimmed()
        };
        let (_ctx, app, ids) = app_of(&[("hello", block, ParagraphStyle::default())]);
        let s = subject(&app, ids[0]);
        assert!(readout(Spec::Trim, &s).starts_with("Cap: the box runs from the cap height"));
        let over = readout(Spec::Overflow, &s);
        assert!(over.starts_with("Ellipsis:"), "the ellipsis: {over}");
        assert!(over.ends_with("At most 2 lines are laid out."), "{over}");
        assert!(readout(Spec::Decoration, &s).starts_with("No line."));
        assert!(readout(Spec::Language, &s).starts_with("No language"));
        assert!(
            readout(Spec::Feature(tag("zzzz")), &s).contains("the font's own tag"),
            "an unregistered tag is named as itself"
        );
    }

    /// A registered feature carries a before → after sample, stylistic sets share
    /// one, and an unregistered tag has none, so its row shows the tag only.
    /// flip: `sample` skipping the `ss` fold → fails at "a stylistic set".
    #[test]
    fn a_registered_feature_has_a_sample_and_a_private_tag_has_none() {
        assert_eq!(sample(tag("liga")).map(|s| s.0), Some("fi"));
        assert_eq!(sample(tag("frac")).map(|s| s.0), Some("1/2"));
        assert!(sample(tag("ss07")).is_some(), "a stylistic set");
        assert!(sample(tag("cv12")).is_some(), "a character variant");
        assert_eq!(sample(tag("zzzz")), None);
        let on = with_feature(
            &[FeatureSetting {
                tag: tag("liga"),
                value: 1,
            }],
            tag("liga"),
            0,
        );
        assert_eq!(
            on,
            vec![FeatureSetting {
                tag: tag("liga"),
                value: 0
            }],
            "an explicit off"
        );
    }

    /// The texture key moves with the value the specimen shows, and holds still
    /// on a frame that changes nothing.
    /// flip: `plan` for `Spec::Trim` not copying `s.block.trim` → fails at "a new trim".
    #[test]
    fn the_texture_key_moves_with_the_value_and_only_with_it() {
        let (_ctx, app, ids) = app_of(&[
            ("hello", trimmed(), ParagraphStyle::default()),
            (
                "hello",
                BlockStyle {
                    trim: BoxTrim::None,
                    ..trimmed()
                },
                ParagraphStyle::default(),
            ),
        ]);
        let key = |id: NodeId, spec: Spec, ppp: f32| {
            let s = subject(&app, id);
            plan_key(&plan(spec, &s, "hello").expect("an engine specimen"), ppp)
        };
        assert_eq!(
            key(ids[0], Spec::Trim, 2.0),
            key(ids[0], Spec::Trim, 2.0),
            "still"
        );
        assert_ne!(
            key(ids[0], Spec::Trim, 2.0),
            key(ids[1], Spec::Trim, 2.0),
            "a new trim"
        );
        assert_ne!(
            key(ids[0], Spec::Trim, 2.0),
            key(ids[0], Spec::Trim, 1.0),
            "a new scale"
        );
        assert_ne!(
            key(ids[0], Spec::Trim, 2.0),
            key(ids[0], Spec::Overflow, 2.0),
            "a new section"
        );
        assert!(
            plan(Spec::List, &subject(&app, ids[0]), "hello").is_none(),
            "bars are painted"
        );
    }

    /// The specimen is set by the text engine: ink lands in the texture, and the
    /// box a trim gives is measured for its outline.
    /// flip: `draw` handing the renderer no ids → fails at "ink".
    #[test]
    fn the_specimen_is_set_by_the_text_engine() {
        let (_ctx, app, ids) = app_of(&[("hello", trimmed(), ParagraphStyle::default())]);
        let s = subject(&app, ids[0]);
        let p = plan(Spec::Trim, &s, "hello").expect("an engine specimen");
        let ((rgba, w, h), marks) = draw(&p, 1.0);
        assert_eq!((w, h), (SIZE.x as u32, SIZE.y as u32));
        assert!(rgba.chunks(4).any(|px| px[3] > 0), "ink");
        assert_eq!(marks.boxes.len(), 1, "the trimmed box is outlined");
        assert_eq!(marks.baselines.len(), 1);
    }

    /// In the open popover the specimen draws the section under the pointer and
    /// lights its eyebrow; off the body it falls back to the opening section; the
    /// popover keeps its height whichever it draws.
    /// flip: `Memory::finish` ignoring the pointer → fails at "the pointer's section".
    #[test]
    fn the_popover_specimen_follows_the_pointer_and_keeps_its_height() {
        let (ctx, mut app, _) = app_of(&[("hello", trimmed(), ParagraphStyle::default())]);
        settle(&ctx, &mut app, Vec::new());
        app.type_menu = Some(TypeTab::Block);
        settle(&ctx, &mut app, Vec::new());
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::Sizing),
            "fixture: opens on Sizing"
        );
        let tall = popover(&ctx).height();

        let wrap = drawn_rect(&ctx, Spec::Wrap);
        let out = settle(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(
                wrap.left_top() + egui::vec2(4.0, 4.0),
            )],
        );
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::Wrap),
            "the pointer's section"
        );
        let eyebrow = texts(&out)
            .into_iter()
            .find(|(t, _)| t == "WRAP")
            .expect("the Wrap eyebrow");
        assert_eq!(eyebrow.1, color::accent_300(), "its eyebrow lights");
        assert_eq!(popover(&ctx).height(), tall, "the popover keeps its height");

        let inner = drawn_rect(&ctx, Spec::LongWords);
        settle(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(inner.center())],
        );
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::LongWords),
            "the innermost section"
        );
        assert_eq!(popover(&ctx).height(), tall);

        settle(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(5.0, 1500.0))],
        );
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::Sizing),
            "off the body: the opening"
        );
    }

    /// With the pointer off the body, the section last edited is drawn.
    /// flip: `Memory::begin` never noting an edit → fails at "the last edit".
    #[test]
    fn off_the_body_the_last_edit_is_drawn() {
        let (ctx, mut app, ids) = app_of(&[("hello", trimmed(), ParagraphStyle::default())]);
        app.type_menu = Some(TypeTab::Block);
        settle(&ctx, &mut app, Vec::new());
        let p = subject(&app, ids[0]).paragraph;
        app.commit_paragraph(
            ids[0],
            ParagraphStyle {
                optical_margins: !p.optical_margins,
                ..p
            },
        );
        settle(&ctx, &mut app, Vec::new());
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::Margins),
            "the last edit"
        );
    }

    /// An OpenType row carries its before → after, set by the engine, and the
    /// pointer on the row draws that feature large.
    /// flip: `feature_row_sample` returning before the textures → fails at "the row's before".
    #[test]
    fn an_opentype_row_carries_its_sample_and_draws_it_large_under_the_pointer() {
        let (ctx, mut app, _) = app_of(&[("hello", trimmed(), ParagraphStyle::default())]);
        app.type_menu = Some(TypeTab::Character);
        settle(&ctx, &mut app, Vec::new());
        let rows: Vec<(Spec, egui::Rect)> = Memory::load(&ctx)
            .drawn
            .into_iter()
            .filter(|(s, _)| matches!(s, Spec::Feature(t) if sample(*t).is_some()))
            .collect();
        let Some(&(Spec::Feature(t), row)) = rows.first() else {
            panic!("fixture: Inter lists a feature with a sample");
        };
        for value in [0, 1] {
            let id = egui::Id::new(("type-feature-sample", t, value));
            assert!(
                ctx.data(|d| d.get_temp::<ui::TileImage>(id)).is_some(),
                "the row's before and after, {t} = {value}"
            );
        }
        settle(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(row.center())],
        );
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::Feature(t)),
            "drawn large"
        );
        let eyebrow = texts(&frame(&ctx, &mut app, Vec::new()))
            .into_iter()
            .find(|(s, _)| s == "OPENTYPE")
            .expect("the OpenType eyebrow");
        assert_eq!(
            eyebrow.1,
            color::accent_300(),
            "the section's eyebrow lights for its row"
        );
    }

    /// On a styled layer the Character tab is locked, and the specimen still
    /// draws and still follows the pointer over its greyed rows.
    /// flip: `Memory::finish` ignoring the pointer → fails at "follows the pointer".
    #[test]
    fn a_styled_layers_specimen_still_draws() {
        let (ctx, mut app, ids) = app_of(&[("hello", trimmed(), ParagraphStyle::default())]);
        let style = app.session.ids.mint_style();
        let slot = mastik_core::style::StyleSlot::Text;
        let ops =
            mastik_core::style::create_ops(&app.session.doc, style, "Body", ids[0], slot, &ids)
                .expect("a text style from the layer");
        assert!(
            app.session.commit(Transaction(ops)),
            "fixture: the layer is styled"
        );
        app.type_menu = Some(TypeTab::Character);
        let out = settle(&ctx, &mut app, Vec::new());
        let note = "The text style holds the greyed rows. Detach to edit";
        assert!(
            texts(&out).iter().any(|(t, _)| t == note),
            "fixture: the tab is locked"
        );
        let case = drawn_rect(&ctx, Spec::Case);
        settle(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(case.center())],
        );
        assert_eq!(
            Memory::load(&ctx).shown,
            Some(Spec::Case),
            "follows the pointer"
        );
        let id = egui::Id::new("type-specimen-tile");
        assert!(
            ctx.data(|d| d.get_temp::<ui::TileImage>(id)).is_some(),
            "and draws a texture"
        );
    }
}
