//! The Type panel's `Length` fields: the two-unit field and its optional
//! twin, the unit cycles, each field's bounds and the chords' step sizes.

use super::*;

/// What a [`length_field`] produced.
///
/// The response comes back too, because these fields owe a valve.
pub(super) struct LengthEdit {
    /// The value to write: on the frame it changed, and again on the frame a scrub
    /// ended, which is the one the valve commits on.
    pub(super) next: Option<Length>,
    /// Whether it must commit now. A unit toggle is a click with no drag for a
    /// valve to wait on.
    pub(super) immediate: bool,
    pub(super) resp: egui::Response,
}

/// A `Length` field with a clickable unit, for the paragraph scope.
///
/// `mixed` replaces the digits with a dash and nothing else ([`mixed_text`]): a
/// scrub starts from the value at the range's start and makes the range uniform.
#[allow(clippy::too_many_arguments)]
pub(super) fn length_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    current: Length,
    mixed: bool,
    font_size: f64,
    bounds: Bounds,
    tooltip: &str,
) -> LengthEdit {
    let (mut shown, scrub, typed) = match current {
        Length::Em(m) => (
            m * 100.0,
            Scrub::whole(0.5).range(bounds.pct.clone()),
            expr::Unit::Pct,
        ),
        Length::Px(v) => (
            v,
            Scrub::whole(0.5).range(bounds.px(font_size)),
            expr::Unit::Px,
        ),
    };
    let before = shown;
    let (resp, unit_clicked) = value_field_suffixed(
        ui,
        size,
        prefix,
        Some(Suffix {
            text: current.unit().label(),
            clickable: true,
            tooltip: "Click to switch unit",
        }),
        &mut shown,
        scrub,
        // `mixed_text` last, so its dash wins. The parser is replaced because two
        // units share the field: a `px` typed into its `%` face is a rejection.
        |d| {
            mixed_text(
                d.custom_formatter(ui::number(2))
                    .custom_parser(move |t| expr::eval_in(t, typed)),
                mixed,
            )
        },
    );
    let resp = resp.on_hover_text(tooltip.to_string());
    if unit_clicked {
        return LengthEdit {
            next: Some(current.in_unit(current.unit().other(), font_size)),
            immediate: true,
            resp,
        };
    }
    LengthEdit {
        // `edit_valve` commits on the release frame, when `value_field` has already
        // settled the number: a scrub's, or the frame a typed value loses focus,
        // when the caller reads it back through the preview unchanged. Pinned by
        // `a_scrub_reports_its_value_on_the_release_frame_and_a_click_reports_nothing`.
        next: (shown != before || resp.drag_stopped() || resp.lost_focus()).then(
            || match current {
                Length::Em(_) => Length::Em(shown / 100.0),
                Length::Px(_) => Length::Px(shown),
            },
        ),
        immediate: false,
        resp,
    }
}

/// [`LengthEdit`] for a field whose absent state means "the font decides".
pub(super) struct OptionalLengthEdit {
    /// The value to write. The outer `Option` is whether there is one at all (a field
    /// showing "auto" has nothing to write); the inner is the field's absent state.
    pub(super) next: Option<Option<Length>>,
    /// Whether it must commit now, as [`LengthEdit::immediate`].
    pub(super) immediate: bool,
    pub(super) resp: egui::Response,
}

/// A `Length` field whose absent state means "the font decides".
///
/// The suffix cycles `auto → px → % → auto`. Reports as [`length_field`] does.
/// `bounds` is the caller's because the offset is signed and the thickness is not;
/// the model clamps too (`typography::canonical_decoration`).
///
/// `resolved` is what leaving "auto" seeds: a zero thickness is no line. `None` for
/// the offset field, whose sign convention differs from parley's.
#[allow(clippy::too_many_arguments)]
pub(super) fn optional_length_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    current: Option<Length>,
    font_size: f64,
    bounds: Bounds,
    resolved: Option<f64>,
    tooltip: &str,
) -> OptionalLengthEdit {
    let (mut shown, scrub, unit, typed) = match current {
        // The parse unit is arbitrary: the scrub range is zero-width and `next` is
        // withheld while `current` is `None`.
        None => (
            0.0,
            Scrub::whole(1.0).range(0.0..=0.0),
            "auto",
            expr::Unit::Px,
        ),
        Some(Length::Px(v)) => (
            v,
            Scrub::fine(0.1, 2).range(bounds.px(font_size)),
            "px",
            expr::Unit::Px,
        ),
        Some(Length::Em(m)) => (
            m * 100.0,
            Scrub::whole(0.5).range(bounds.pct.clone()),
            "%",
            expr::Unit::Pct,
        ),
    };
    let before = shown;
    let (resp, unit_clicked) = value_field_suffixed(
        ui,
        size,
        prefix,
        Some(Suffix {
            text: unit,
            clickable: true,
            tooltip: "Click to cycle: px, %, or the font's own",
        }),
        &mut shown,
        scrub,
        // Its own parser, as [`length_field`]'s.
        |d| {
            let d = d.custom_parser(move |t| expr::eval_in(t, typed));
            if current.is_none() {
                return d.custom_formatter(|_, _| "Font".into());
            }
            d.custom_formatter(ui::number(2))
        },
    );
    let resp = resp.on_hover_text(tooltip.to_string());
    if unit_clicked {
        return OptionalLengthEdit {
            next: Some(next_optional_length(current, font_size, resolved)),
            immediate: true,
            resp,
        };
    }
    OptionalLengthEdit {
        // Nothing to write while the field shows "auto"; otherwise `length_field`'s rule.
        next: (current.is_some() && (shown != before || resp.drag_stopped() || resp.lost_focus()))
            .then(|| {
                Some(match current {
                    Some(Length::Em(_)) => Length::Em(shown / 100.0),
                    _ => Length::Px(shown),
                })
            }),
        immediate: false,
        resp,
    }
}

/// The next state of [`optional_length_field`]'s three-way unit cycle:
/// auto → px → % → auto.
///
/// Leaving "the font decides" seeds what the font was deciding
/// ([`next_line_height`]'s rule), since a zero seed would remove the line;
/// `resolved` is `None` for the offset field. Unlike line height's
/// `auto → % → px → auto`, the seeded face here is `Px`.
pub(super) fn next_optional_length(
    current: Option<Length>,
    font_size: f64,
    resolved: Option<f64>,
) -> Option<Length> {
    match current {
        None => Some(Length::Px(resolved.unwrap_or(0.0))),
        Some(l @ Length::Px(_)) => Some(l.in_unit(LengthUnit::Em, font_size)),
        Some(Length::Em(_)) => None,
    }
}

/// The next state of the line-height field's three-way unit cycle:
/// auto → % → px → auto.
///
/// Leaving Auto seeds what Auto was worth (`resolved` is the shaped first line's
/// height), so the click changes the unit and not the type; `120%` is the fallback
/// for a node with nothing laid out.
pub(super) fn next_line_height(
    current: Option<Length>,
    font_size: f64,
    resolved: Option<f64>,
) -> Option<Length> {
    match current {
        None => Some(Length::Em(match resolved {
            Some(px) if font_size > 0.0 => (px / font_size).max(0.0),
            _ => 1.2,
        })),
        Some(l @ Length::Em(_)) => Some(l.in_unit(LengthUnit::Px, font_size)),
        Some(Length::Px(_)) => None,
    }
}

/// One layer's line height `current` moved into the state `like` names (Auto, a
/// multiple or px), keeping what it draws where the state allows: the several-layer
/// card's unit click, where `like` is the first layer's [`next_line_height`]. Auto
/// reads the laid line as [`next_line_height`] does.
pub(super) fn line_height_as(
    current: Option<Length>,
    font_size: f64,
    resolved: Option<f64>,
    like: Option<Length>,
) -> Option<Length> {
    let unit = like?.unit();
    let from = current.unwrap_or_else(|| match resolved {
        Some(px) => Length::Px(px.max(0.0)),
        None => Length::Em(1.2),
    });
    Some(from.in_unit(unit, font_size))
}

/// What a `Length` field accepts in each of its two units.
///
/// Only the `%` end is a number; the `px` end is derived from it
/// (`px = pct/100 × font_size`, exactly [`mastik_core::Length::in_unit`]), so a
/// unit click cannot change a legal value.
#[derive(Clone)]
pub(super) struct Bounds {
    pub(super) pct: std::ops::RangeInclusive<f64>,
}

impl Bounds {
    /// Letter and word spacing: −50%…200%, the range CSS tracking is useful over.
    pub(super) const TRACKING: Bounds = Bounds {
        pct: MIN_TRACKING_PCT..=MAX_TRACKING_PCT,
    };
    /// Baseline shift, which runs both ways from zero.
    pub(super) const SIGNED_TRACKING: Bounds = Bounds {
        pct: -MAX_TRACKING_PCT..=MAX_TRACKING_PCT,
    };
    /// Space before a paragraph. Unsigned, as the field always was.
    pub(super) const PARAGRAPH_SPACING: Bounds = Bounds {
        pct: 0.0..=MAX_PARAGRAPH_SPACING_PCT,
    };
    /// The three indents (first-line, start, end), each running both ways.
    pub(super) const INDENT: Bounds = Bounds {
        pct: -MAX_INDENT_PCT..=MAX_INDENT_PCT,
    };
    /// A decoration's thickness. Unsigned; the model floors a negative one anyway.
    pub(super) const DECORATION_THICKNESS: Bounds = Bounds {
        pct: 0.0..=MAX_DECORATION_THICKNESS_PCT,
    };
    /// A decoration's offset from the baseline, positive-up, so pushing an
    /// underline clear of the descenders is a negative number.
    pub(super) const DECORATION_OFFSET: Bounds = Bounds {
        pct: -MAX_DECORATION_OFFSET_PCT..=MAX_DECORATION_OFFSET_PCT,
    };
    /// Line height, which is never negative and runs to ten lines.
    pub(super) const LINE_HEIGHT: Bounds = Bounds {
        pct: MIN_LINE_HEIGHT_PCT..=MAX_LINE_HEIGHT_PCT,
    };

    /// The same range in px, at this font size.
    pub(super) fn px(&self, font_size: f64) -> std::ops::RangeInclusive<f64> {
        px_range_for(self.pct.clone(), font_size)
    }

    /// The same range as an em multiple; the `Alt`+arrow chords stop at these ends.
    pub(super) fn em(&self) -> std::ops::RangeInclusive<f64> {
        (self.pct.start() / 100.0)..=(self.pct.end() / 100.0)
    }
}

/// A `%` field range expressed in px at `font_size`.
///
/// The font size is floored at 1: a mixed selection can report 0
/// (`TypeSubject::font_size`), and a `0.0..=0.0` range cannot be typed into.
pub(super) fn px_range_for(
    pct: std::ops::RangeInclusive<f64>,
    font_size: f64,
) -> std::ops::RangeInclusive<f64> {
    let fs = font_size.max(1.0);
    (pct.start() / 100.0 * fs)..=(pct.end() / 100.0 * fs)
}

/// How much one press of `Ctrl+Shift+.` / `,` moves the font size, in px
/// (`docs/shortcuts.md` §10).
pub(super) const FONT_SIZE_STEP: f64 = 2.0;
/// One press of `Alt+←`/`→` on letter spacing, per unit: `0.01em` is the `1%` the
/// field displays; px tracking is the finer adjustment.
pub(super) const TRACKING_STEP_EM: f64 = 0.01;
pub(super) const TRACKING_STEP_PX: f64 = 0.1;
/// One press of `Alt+↑`/`↓` on line height, per unit.
pub(super) const LEADING_STEP_EM: f64 = 0.1;
pub(super) const LEADING_STEP_PX: f64 = 1.0;

/// Step a [`Length`] in whatever unit it already carries; a chord must not
/// silently convert the value.
pub(super) fn step_length(current: Length, step: i8, em: f64, px: f64) -> Length {
    let d = f64::from(step);
    match current {
        Length::Em(v) => Length::Em(v + d * em),
        Length::Px(v) => Length::Px(v + d * px),
    }
    .canonical()
}

/// A chord's stepped value, bounded by `range` widened to admit `from`.
///
/// A bare `clamp` would let the increase key decrease a stored out-of-range value
/// (500% tracking snapping to the 200% cap). Widened, it moves freely toward the
/// range from outside and is pinned at `from` going away.
pub(super) fn stepped_into(from: f64, next: f64, range: std::ops::RangeInclusive<f64>) -> f64 {
    next.clamp(range.start().min(from), range.end().max(from))
}

/// Field bounds, all `%`: caps on what can be typed or scrubbed, not on the model.
/// One constant per quantity, even where several hold the same number, so changing
/// one field's cap moves only that field.
pub(super) const MIN_LINE_HEIGHT_PCT: f64 = 0.0;
pub(super) const MAX_LINE_HEIGHT_PCT: f64 = 1000.0;
pub(super) const MIN_TRACKING_PCT: f64 = -50.0;
pub(super) const MAX_TRACKING_PCT: f64 = 200.0;
/// Ten lines of the type, line height's reach: a heading's space after it or a
/// list's hanging indent runs several ems at a small size, past 200%'s two.
const MAX_PARAGRAPH_SPACING_PCT: f64 = 1000.0;
const MAX_INDENT_PCT: f64 = 1000.0;
/// Two ems either way: a decoration past that is no longer a line under or
/// through the text.
const MAX_DECORATION_THICKNESS_PCT: f64 = 200.0;
const MAX_DECORATION_OFFSET_PCT: f64 = 200.0;
