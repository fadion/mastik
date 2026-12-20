//! Grid's rows of the **Container** and **Item** cards (§15 D920).
//!
//! **Container**, under `display: grid`: `grid-auto-flow`, then the track map
//! (`map`) — the tracks drawn, each size a chip on its edge, the picked track's
//! kind and fields under it, the areas painted on the same cells — then the two
//! alignment pictures with their toggles, the gaps and the padding, and the
//! template as editable CSS under the closed fold *As CSS*. **Item**, in a grid:
//! the parent's map with the item lit, a drag on it placing the item;
//! `grid-area` where the grid has areas, `grid-column` and `grid-row` as CSS
//! writes them, start and end; then *In its cell* and `justify-self` and
//! `align-self`.
//!
//! Four things differ from flex's rows on purpose:
//!
//! - **`Start` and `End` read *Start* and *End***, not *Flex start*: a grid has no
//!   reversal for `flex-start` to follow, and CSS treats the two alike there (§15
//!   D913's session call).
//! - **`justify-items`, and `normal`**: the first is
//!   the one way to stop every item stretching sideways (§15 D914); the second is
//!   CSS's default for both items rows, holding a shape at the start of its cell
//!   (§15 D915).
//! - **`baseline` on the align rows only**: a grid draws it on its block axis —
//!   taffy shims a row's items to their first baselines, and Chrome agrees — and
//!   treats it as `start` across, its own TODO being the inline axis's alone. So
//!   `align-items` and `align-self` offer it and name it *Baseline* (§15 D939),
//!   and the justify rows leave it out; a justify row **holding** it, carried
//!   from a file, reads *Baseline · Start* with Start's picture, on a row of its
//!   own that is lit: what is held, then what is drawn (§15 D923). Until D939 all
//!   four rows left it out, on the TODO's word (§15 D919).
//! - **Every line is typed as CSS** — `auto`, `2`, `-1`, `span 2` — because a line
//!   is a number *or* a span, and one field that reads both is shorter than two
//!   that each read half.

pub(super) mod map;

use super::*;
use crate::panels::overrides::labelled_marked;
use crate::panels::paint;
pub(crate) use map::CSS_FOLD;
use map::Cells;
use mastik_core::container::{
    AreaName, AutoRepeat, GridArea, GridAutoFlow, GridLines, GridPlacement, LaidTracks,
    RepeatCount, Track, TrackBreadth, TrackSize, area_lines, areas_are_valid, areas_css,
    areas_without_tracks, auto_repeat_refusal, parse_areas, parse_placement, parse_tracks,
    placement_css, repeats_to_fit, track_count, track_size_css, tracks_css,
};

/// A grid item's `justify-self`, in the card — `baseline` left out, the inline
/// axis treating it as `start` (§15 D919, D939); `align-self` is [`ALIGN_SELF`].
const SELF: [Option<AlignItems>; 4] = [
    Some(AlignItems::Stretch),
    Some(AlignItems::Start),
    Some(AlignItems::End),
    Some(AlignItems::Center),
];

/// [`SELF`] for `align-self` — **with `baseline`, which a grid draws on its
/// block axis**: taffy shims a row's items to their first baselines before it
/// aligns them, and a text leaf reports its baseline. Only the inline axis treats
/// `baseline` as `start`, so the justify rows leave it out.
const ALIGN_SELF: [Option<AlignItems>; 5] = [
    Some(AlignItems::Stretch),
    Some(AlignItems::Start),
    Some(AlignItems::End),
    Some(AlignItems::Center),
    Some(AlignItems::Baseline),
];

/// The pictures for the horizontal rows — `justify-*` — turned through the
/// diagonal: every alignment picture is drawn for a row's cross axis, which is
/// vertical, and a grid's `justify` runs across.
const ACROSS: Orient = Orient {
    transpose: true,
    flip_x: false,
    flip_y: false,
};

/// What each `grid-auto-flow` cell does, for its tooltip (§15 D886's rule).
const FLOW_TIPS: [&str; 2] = [
    "Row — auto-placed items fill each row before the next",
    "Column — auto-placed items fill each column before the next",
];

/// An item alignment as the **justify** rows name it: `normal` for none set, and
/// a held `baseline` as what it is and what grid draws for it across —
/// *Baseline · Start*, the face's *Auto · Normal* form (§15 D923). The align rows
/// name it plainly ([`align_items_name`]), the block axis drawing it (§15 D939).
fn items_name(a: Option<AlignItems>) -> &'static str {
    match a {
        None => "Normal",
        Some(AlignItems::Start) => "Start",
        Some(AlignItems::End) => "End",
        Some(AlignItems::Baseline) => "Baseline · Start",
        Some(a) => align_name(a),
    }
}

/// `normal`'s picture is `stretch`'s, which is what it does to every box; a
/// shape it holds at the start is the exception the tooltip names. A held
/// `baseline` wears `start`'s, which is what taffy's grid draws (§15 D923).
fn items_glyph(a: Option<AlignItems>) -> Glyph {
    match a {
        Some(AlignItems::Baseline) => Glyph::Align(AlignItems::Start),
        a => Glyph::Align(a.unwrap_or(AlignItems::Stretch)),
    }
}

/// [`items_name`] for the **align** rows: `baseline` is *Baseline*, since a
/// grid's block axis draws it (§15 D939). This read *Baseline · Start* on both
/// axes, from taffy's TODO rather than from a layout — the TODO is the inline
/// axis's alone, and Chrome draws the block axis the same way taffy does.
fn align_items_name(a: Option<AlignItems>) -> &'static str {
    match a {
        Some(AlignItems::Baseline) => align_name(AlignItems::Baseline),
        a => items_name(a),
    }
}

/// [`items_glyph`] for the align rows: `baseline`'s own picture.
fn align_items_glyph(a: Option<AlignItems>) -> Glyph {
    match a {
        Some(AlignItems::Baseline) => Glyph::Align(AlignItems::Baseline),
        a => items_glyph(a),
    }
}

/// A content distribution as the grid rows name it — *Start*, *End*.
fn grid_content_name(c: AlignContent) -> &'static str {
    match c {
        AlignContent::Start => "Start",
        AlignContent::End => "End",
        c => content_name(c),
    }
}

/// What one track row is, for the kind menu that leads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Px,
    Percent,
    Fr,
    Auto,
    MinContent,
    MaxContent,
    MinMax,
    Repeat,
    AutoFill,
    AutoFit,
}

const KINDS: [Kind; 10] = [
    Kind::Px,
    Kind::Fr,
    Kind::Percent,
    Kind::Auto,
    Kind::MinContent,
    Kind::MaxContent,
    Kind::MinMax,
    Kind::Repeat,
    Kind::AutoFill,
    Kind::AutoFit,
];

impl Kind {
    fn of(t: &Track) -> Kind {
        match t {
            Track::Repeat {
                repeat: RepeatCount::Auto(AutoRepeat::Fill),
                ..
            } => Kind::AutoFill,
            Track::Repeat {
                repeat: RepeatCount::Auto(AutoRepeat::Fit),
                ..
            } => Kind::AutoFit,
            Track::Repeat { .. } => Kind::Repeat,
            Track::Size(TrackSize::MinMax { .. }) => Kind::MinMax,
            Track::Size(TrackSize::Breadth(b)) => Kind::of_breadth(*b),
        }
    }

    fn of_breadth(b: TrackBreadth) -> Kind {
        match b {
            TrackBreadth::Px(_) => Kind::Px,
            TrackBreadth::Percent(_) => Kind::Percent,
            TrackBreadth::Fr(_) => Kind::Fr,
            TrackBreadth::Auto => Kind::Auto,
            TrackBreadth::MinContent => Kind::MinContent,
            TrackBreadth::MaxContent => Kind::MaxContent,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Kind::Px => "px",
            Kind::Percent => "%",
            Kind::Fr => "fr",
            Kind::Auto => "auto",
            Kind::MinContent => "min-content",
            Kind::MaxContent => "max-content",
            Kind::MinMax => "minmax",
            Kind::Repeat => "repeat",
            Kind::AutoFill => "auto-fill",
            Kind::AutoFit => "auto-fit",
        }
    }

    /// Whether this kind is a function, with no breadth of its own.
    fn is_function(self) -> bool {
        matches!(
            self,
            Kind::MinMax | Kind::Repeat | Kind::AutoFill | Kind::AutoFit
        )
    }

    fn describe(self) -> &'static str {
        match self {
            Kind::Px => "A fixed length",
            Kind::Percent => "A share of the grid's content box",
            Kind::Fr => "A share of the free space, by weight",
            Kind::Auto => "As wide as its content, and grows into free space",
            Kind::MinContent => "As narrow as its content can go",
            Kind::MaxContent => "As wide as its content wants",
            Kind::MinMax => "Between a minimum and a maximum",
            Kind::Repeat => "The same tracks, a fixed number of times",
            Kind::AutoFill => "As many as fit",
            Kind::AutoFit => "As many as fit, and close the empty ones",
        }
    }

    /// A breadth of this kind — `number` where it takes one, else the kind's
    /// default. `None` for the two function kinds.
    fn breadth(self, number: Option<f64>) -> Option<TrackBreadth> {
        Some(match self {
            Kind::Px => TrackBreadth::Px(number.unwrap_or(100.0)),
            Kind::Percent => TrackBreadth::Percent(number.unwrap_or(25.0)),
            Kind::Fr => TrackBreadth::Fr(number.unwrap_or(1.0)),
            Kind::Auto => TrackBreadth::Auto,
            Kind::MinContent => TrackBreadth::MinContent,
            Kind::MaxContent => TrackBreadth::MaxContent,
            Kind::MinMax | Kind::Repeat | Kind::AutoFill | Kind::AutoFit => return None,
        })
    }
}

/// `s` with a fixed part, as an automatic repeat needs: kept where it has one,
/// else given a 100px minimum under what it had as its maximum.
fn fixed(s: TrackSize) -> TrackSize {
    if s.is_fixed() {
        return s;
    }
    let max = match s {
        TrackSize::Breadth(b) => b,
        TrackSize::MinMax { max, .. } => max,
    };
    TrackSize::MinMax {
        min: TrackBreadth::Px(100.0),
        max,
    }
}

/// A breadth's number, where it has one.
fn number_of(b: TrackBreadth) -> Option<f64> {
    match b {
        TrackBreadth::Px(v) | TrackBreadth::Percent(v) | TrackBreadth::Fr(v) => Some(v),
        _ => None,
    }
}

/// `t` turned into a track of kind `k`, keeping what carries over: **the number
/// between px, % and fr is not kept** — 200px is not 200fr — and each kind starts
/// at its default instead; a single `fr` becomes `minmax()`'s maximum over a
/// 100px minimum and any other single size its minimum under `1fr`, and a single
/// size becomes `repeat()`'s track; a function's lead size — a `repeat()`'s first
/// track, a `minmax()`'s maximum — comes back out where it is of kind `k`. A
/// repeat keeps its tracks between a count and `auto-fill`/`auto-fit`, each
/// given a fixed part on the way to an automatic one ([`fixed`]).
fn converted(t: &Track, k: Kind) -> Track {
    let repeated = |repeat: RepeatCount| {
        let tracks = match t {
            Track::Size(s) => vec![*s],
            Track::Repeat { tracks, .. } => tracks.clone(),
        };
        Track::Repeat {
            repeat,
            tracks: match repeat {
                RepeatCount::Auto(_) => tracks.into_iter().map(fixed).collect(),
                RepeatCount::Count(_) => tracks,
            },
        }
    };
    match k {
        Kind::Repeat => return repeated(RepeatCount::Count(2)),
        Kind::AutoFill => return repeated(RepeatCount::Auto(AutoRepeat::Fill)),
        Kind::AutoFit => return repeated(RepeatCount::Auto(AutoRepeat::Fit)),
        _ => {}
    }
    let size = match t {
        Track::Size(s) => *s,
        Track::Repeat { tracks, .. } => tracks
            .first()
            .copied()
            .unwrap_or(TrackSize::Breadth(TrackBreadth::Auto)),
    };
    let lead = match size {
        TrackSize::Breadth(b) => b,
        TrackSize::MinMax { max, .. } => max,
    };
    let same = |b: TrackBreadth| (Kind::of_breadth(b) == k).then_some(b);
    match k {
        Kind::MinMax => Track::Size(match size {
            m @ TrackSize::MinMax { .. } => m,
            TrackSize::Breadth(b @ TrackBreadth::Fr(_)) => TrackSize::MinMax {
                min: TrackBreadth::Px(100.0),
                max: b,
            },
            TrackSize::Breadth(b) => TrackSize::MinMax {
                min: b,
                max: TrackBreadth::Fr(1.0),
            },
        }),
        _ => Track::Size(TrackSize::Breadth(
            same(lead)
                .or_else(|| k.breadth(None))
                .unwrap_or(TrackBreadth::Auto),
        )),
    }
}

/// What a [`breadth_field`] did this frame — [`SizeEdit`](super::size::SizeEdit)'s
/// shape for a track.
struct BreadthEdit {
    resp: egui::Response,
    picked: Option<TrackBreadth>,
    typed: Option<TrackBreadth>,
}

/// One breadth — a `minmax()` end, a `repeat()`'s track — as a value field whose
/// unit is a menu of the breadth kinds ([`size_field`]'s shape): the number in
/// px, % or fr, or a keyword standing in the digits with no unit (§15 D906's
/// rule), where typing a number leaves it for px and brings the menu back — the
/// way from one keyword to another, as it is for the Item card's basis. `fr` is
/// offered only where it may go — never as a `minmax()` minimum.
///
/// ⚠️ **No clickable `–` under a keyword**: a size field showing a keyword in its
/// digits has no unit (§15 D906, D920).
fn breadth_field(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    prefix: Prefix,
    b: TrackBreadth,
    fr: bool,
) -> BreadthEdit {
    let kind = Kind::of_breadth(b);
    let number = number_of(b);
    let mut v = number.unwrap_or(0.0);
    let start = v;
    let word = number.is_none().then(|| kind.word());
    let (resp, unit) = ui::value_field_unit(
        ui,
        size,
        prefix,
        // No unit under a keyword (§15 D906).
        word.is_none().then_some(Suffix {
            text: kind.word(),
            clickable: true,
            tooltip: "How this size is set",
        }),
        &mut v,
        match kind {
            Kind::Fr => Scrub::fine(0.05, 2).range(0.0..=f64::MAX),
            Kind::Percent => Scrub::fine(0.25, 1).range(0.0..=f64::MAX),
            _ => Scrub::whole(0.5).range(0.0..=f64::MAX),
        },
        |d| match word {
            Some(w) => d.custom_formatter(move |_, _| w.into()),
            None => d.custom_formatter(ui::number(2)),
        },
    );
    // The lit row picks nothing: a click of its own `px` would reset
    // `minmax(200px, 1fr)` to `minmax(100px, 1fr)`.
    let picked = unit.and_then(|unit| {
        let kinds: Vec<Kind> = KINDS
            .into_iter()
            .filter(|k| !k.is_function())
            .filter(|k| fr || *k != Kind::Fr)
            .collect();
        let rows: Vec<_> = kinds.iter().map(|k| (k.word(), k.describe())).collect();
        let lit = kinds.iter().position(|k| *k == kind);
        ui::unit_menu(&unit, &rows, lit).and_then(|i| kinds[i].breadth(None))
    });
    // **Under a keyword, a keystroke is an edit too** (§15 D941): the hidden
    // number there is 0, so a typed `0` never moved it and `minmax(0, 1fr)` —
    // CSS's idiom for an `fr` track that may shrink below its content — could not
    // be typed. A click in and out types nothing, so D885's rule holds. **Only
    // what can be part of a number counts**: a letter typed over `auto` leaves
    // the hidden 0 in place, and counting it wrote `0px`.
    let keystroke = word.is_some()
        && resp.has_focus()
        && ui.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Text(t)
                    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.'))
            })
        });
    let typed = edited(&resp, v != start || keystroke).then(|| match kind {
        Kind::Percent => TrackBreadth::Percent(v.max(0.0)),
        Kind::Fr => TrackBreadth::Fr(v.max(0.0)),
        _ => TrackBreadth::Px(v.max(0.0)),
    });
    BreadthEdit {
        resp,
        picked,
        typed,
    }
}

/// A single-line CSS text field that **commits on the way out and never on
/// `Escape`** (`ui::defocus_commits`, §15 D841): the text is held in a buffer
/// while it has focus, so a half-typed value is not a live one, and handed back
/// only on a defocus that commits and only when it differs from what was shown.
/// `shown` is `None` for a selection that disagrees — the field reads empty,
/// with "Mixed" as its hint.
fn css_field(
    ui: &mut egui::Ui,
    key: egui::Id,
    size: egui::Vec2,
    shown: Option<&str>,
    tip: &str,
) -> Option<String> {
    // A `ui::Draft`, so text typed into a field that went undrawn mid-edit (its
    // frame deleted, its display changed) is dropped rather than shown again.
    let mut slot = ui.ctx().data(|d| d.get_temp::<ui::Draft<egui::Id>>(key));
    let held = ui::Draft::live(&mut slot, ui.ctx(), key).map(|d| d.text.clone());
    if held.is_none() {
        ui.ctx().data_mut(|d| d.remove::<ui::Draft<egui::Id>>(key));
    }
    let mut text = held.unwrap_or_else(|| shown.unwrap_or_default().to_owned());
    let resp = ui::text_field(
        ui,
        size,
        &mut text,
        if shown.is_none() { ui::MIXED_WORD } else { "" },
    )
    .on_hover_text(tip);
    ui::select_all_on_focus(ui, &resp, &text);
    if resp.has_focus() {
        let draft = ui::Draft::<egui::Id>::new(ui.ctx(), key, text.clone());
        ui.ctx().data_mut(|d| d.insert_temp(key, draft));
    }
    // A refusal is about the text that was refused, and a new edit is a new try.
    if resp.gained_focus() {
        ui.ctx()
            .data_mut(|d| d.remove::<Refused>(key.with(REFUSED)));
    }
    let mut out = None;
    // The buffer goes on every way out, `Escape` included — a cancelled edit
    // must not sit in the field for the next look. Only the write is gated.
    if resp.lost_focus() {
        ui.ctx().data_mut(|d| d.remove::<ui::Draft<egui::Id>>(key));
        // **Against what the field was seeded with**, not against `shown` (§15
        // D941): a mixed selection seeds it empty with `shown` `None`, and
        // `Some("") != None` read the untouched buffer as typed — a click in and
        // out of a *Mixed* template line wrote `none` to every selected grid, and
        // an item's line field raised a refusal nobody typed. D885's rule: a
        // click in and out writes nothing.
        if ui::defocus_commits(&resp) && text != shown.unwrap_or_default() {
            out = Some(text);
        }
    }
    out
}

/// Why the last text typed into a [`css_field`] was not applied, and what the
/// field read when it was refused — `(shown, why)`.
type Refused = (Option<String>, String);

/// The salt of a [`css_field`]'s refusal, under the field's own key.
const REFUSED: &str = "refused";

/// Remember that the text typed into the field at `key` was refused, `why`, while
/// the field read `shown`.
fn refuse(ctx: &egui::Context, key: egui::Id, shown: Option<&str>, why: String) {
    let r: Refused = (shown.map(str::to_owned), why);
    ctx.data_mut(|d| d.insert_temp(key.with(REFUSED), r));
}

/// Why a track list would be refused, in words the CSS line shows: its
/// automatic repeat ([`auto_repeat_refusal`]) or more tracks than a list
/// holds. `None` leaves any other refusal to the caller's own words.
fn list_refusal(tracks: &[Track]) -> Option<String> {
    let max = mastik_core::container::MAX_TEMPLATE_TRACKS;
    auto_repeat_refusal(tracks).or_else(|| {
        let n = mastik_core::container::track_count(tracks);
        (n > max).then(|| format!("{n} tracks is more than the {max} a list may hold"))
    })
}

/// The key of a track list's CSS line, under which a refusal of the list is
/// shown whichever control made it.
fn css_key(rows: bool, subjects: &[NodeId]) -> egui::Id {
    egui::Id::unique(("grid-track-css", rows, subjects.first().copied()))
}

/// The refusal to show under the field at `key`, **only while the field still
/// reads what it read when the text was refused** — an apply through any other
/// door (a `+`, a cross, an undo) makes it about a list no longer there — and
/// never once the field has been engaged again ([`css_field`] drops it).
fn refusal(ui: &egui::Ui, key: egui::Id, shown: Option<&str>) -> Option<String> {
    let (about, why) = ui
        .ctx()
        .data(|d| d.get_temp::<Refused>(key.with(REFUSED)))?;
    (about.as_deref() == shown).then_some(why)
}

/// The key of the areas' CSS line, under which a refusal of the areas is shown
/// whether it was typed or painted.
fn areas_key(subjects: &[NodeId]) -> egui::Id {
    egui::Id::unique(("grid-areas-css", subjects.first().copied()))
}

/// A grid track list with `list` in place of the one `rows` names.
fn with_list(g: &mut Grid, rows: bool, list: &[Track]) {
    if rows {
        g.rows = list.to_vec();
    } else {
        g.columns = list.to_vec();
    }
}

/// The area whose name the map is editing, and the text typed so far; `fresh`
/// until the field has been given focus. `fold` is the undo step a drag just
/// made the area in, which the name joins (`EditorSession::commit_into_last`).
#[derive(Clone, Debug)]
struct Renaming {
    name: AreaName,
    text: String,
    fresh: bool,
    fold: Option<(usize, u64)>,
}

/// The columns and rows the areas' CSS line pads to: the template's tracks, or
/// as many as the areas reach past them — CSS sizes the explicit grid by the
/// larger. A repeat counts once (`track_count`), so the text does not change as
/// the frame is resized.
fn map_tracks(g: &Grid) -> (usize, usize) {
    let reach = |f: fn(&GridArea) -> u16| {
        g.areas
            .iter()
            .filter(|a| a.is_valid())
            .map(|a| usize::from(f(a)) - 1)
            .max()
            .unwrap_or(0)
    };
    (
        track_count(&g.columns).max(reach(|a| a.columns[1])),
        track_count(&g.rows).max(reach(|a| a.rows[1])),
    )
}

/// A grid's track list, the rows' when `rows`.
fn with_rows(g: &Grid, rows: bool) -> &[Track] {
    if rows { &g.rows } else { &g.columns }
}

/// The undo step of every edit to a grid's areas.
const AREAS_STEP: &str = "Grid areas";

/// Past this many entries in a list, the *As CSS* fold opens by itself: the
/// chips narrow to their words, and every size stays readable somewhere.
const CSS_OPENS_PAST: usize = 12;
impl MastikApp {
    /// Every subject's grid with `f` applied — [`Self::display_tx`] for a grid.
    fn grid_tx(&self, subjects: &[NodeId], f: impl Fn(&mut Grid)) -> Transaction {
        self.display_tx(subjects, |d| {
            if let Display::Grid(g) = d {
                f(g);
            }
        })
    }

    /// The rows under `display: grid`, in this order: the flow, the track map,
    /// the alignment pictures and their rows, the gaps, the padding, and *As CSS*.
    /// Not `grid_rows`, which is the layout
    /// grids' (§5.3b's chrome) in `panels::inspector` — the name "grid" is two
    /// things in this project, and this is the CSS one.
    pub(super) fn grid_container_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        grids: &[Grid],
        laid: &[Display],
    ) {
        if grids.is_empty() {
            return;
        }
        let full = ui.available_width();

        // --- grid-auto-flow ------------------------------------------------------
        let flow = shared(grids, |g| g.auto_flow);
        let flows = [GridAutoFlow::Row, GridAutoFlow::Column];
        let at = flow
            .and_then(|f| flows.iter().position(|x| *x == f))
            .unwrap_or(flows.len());
        // An instance's overridden grid fields (§15 D981), each its own mark.
        let flow_mark = self.grid_mark(
            subjects,
            |g| g.auto_flow,
            |g, v| g.auto_flow = v,
            move |v| ["Row", "Column"][usize::from(*v == GridAutoFlow::Column)].to_owned(),
        );
        let (pick, reset) = ui::segmented_marked(
            ui,
            full,
            ui::SEGMENT_CELL_H,
            2,
            at,
            |_| true,
            |i| FLOW_TIPS[i],
            flow_mark.as_ref().map(OverrideMark::field),
            |p, i, r, on| match flow {
                None if i == 0 => ui::segment_mixed(p, r),
                _ => ui::segment_label(p, r, ["Row", "Column"][i], on),
            },
        );
        self.reset_marked(reset, &flow_mark);
        if let Some(i) = pick {
            let tx = self.grid_tx(subjects, |g| g.auto_flow = flows[i]);
            self.session.name_step("Auto flow", icon::GRID_LAYOUT);
            self.commit_edit(tx);
        }

        self.track_map_rows(ui, subjects, grids, full);
        // Opens by itself where the map cannot say it all: a selection that
        // disagrees, or more tracks than it draws.
        let forced = !grids.iter().all(|g| {
            g.columns == grids[0].columns && g.rows == grids[0].rows && g.areas == grids[0].areas
        }) || grids[0].columns.len().max(grids[0].rows.len()) > CSS_OPENS_PAST;
        self.grid_align_rows(ui, subjects, grids, full);
        ui::labelled(ui, "Gap", |ui| {
            self.gap_row(ui, subjects, laid, true, true, full);
        });
        ui::labelled(ui, "Padding", |ui| {
            self.padding_rows(ui, subjects, laid, full)
        });
        let open = forced || !self.collapsed_panels.contains(&CSS_FOLD);
        if ui::fold_rule(ui, "As CSS", open, 0).clicked() && !forced {
            if open {
                self.collapsed_panels.insert(CSS_FOLD);
            } else {
                self.collapsed_panels.remove(&CSS_FOLD);
            }
        }
        if open {
            for rows in [false, true] {
                ui::labelled(ui, if rows { "Rows" } else { "Columns" }, |ui| {
                    self.track_css_line(ui, subjects, grids, rows, full)
                });
            }
            ui::labelled(ui, "Areas", |ui| {
                self.areas_css_line(ui, subjects, grids, full)
            });
        } else {
            // A refusal from a chip's fields is said here while its line is folded.
            for rows in [false, true] {
                let shown = grids
                    .iter()
                    .all(|g| with_rows(g, rows) == with_rows(&grids[0], rows))
                    .then(|| tracks_css(with_rows(&grids[0], rows)));
                if let Some(why) = refusal(ui, css_key(rows, subjects), shown.as_deref()) {
                    ui::note_line(ui, icon::WARNING, color::danger(), &why, None);
                }
            }
            // And one from painting or naming an area.
            let (c, r) = map_tracks(&grids[0]);
            let shown = areas_css(&grids[0].areas, c, r);
            if let Some(why) = refusal(ui, areas_key(subjects), Some(&shown)) {
                ui::note_line(ui, icon::WARNING, color::danger(), &why, None);
            }
        }
    }

    /// One track list's CSS line — `grid-template-columns`, or `-rows` when
    /// `rows` — which is also how a selection that disagrees is edited (it reads
    /// *Mixed* and takes a typed or pasted list for all of them).
    fn track_css_line(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        grids: &[Grid],
        rows: bool,
        full: f32,
    ) {
        let get = |g: &Grid| -> Vec<Track> { with_rows(g, rows).to_vec() };
        let list = get(&grids[0]);
        let agreed = grids.iter().all(|g| get(g) == list);
        let side = ui::CONTROL_H;
        let key = css_key(rows, subjects);
        let shown = agreed.then(|| tracks_css(&list));
        if let Some(text) = css_field(
            ui,
            key,
            egui::vec2(full, side),
            shown.as_deref(),
            "The whole list as CSS — type or paste a template, Enter to apply",
        ) {
            match parse_tracks(&text) {
                Ok(parsed)
                    if Grid {
                        columns: parsed.clone(),
                        ..Grid::default()
                    }
                    .is_valid() =>
                {
                    let tx = self.grid_tx(subjects, |g| with_list(g, rows, &parsed));
                    self.name_tracks_step(rows);
                    self.commit_edit(tx);
                }
                Ok(parsed) => refuse(
                    ui.ctx(),
                    key,
                    shown.as_deref(),
                    list_refusal(&parsed).unwrap_or_else(|| "CSS does not accept that list".into()),
                ),
                Err(e) => refuse(ui.ctx(), key, shown.as_deref(), e),
            }
        }
        if let Some(why) = refusal(ui, key, shown.as_deref()) {
            ui::note_line(ui, icon::WARNING, color::danger(), &why, None);
        } else if grids.iter().zip(subjects).any(|(g, id)| {
            repeats_to_fit(&get(g)) && self.hugs_axis(*id, rows) && self.laid_once(*id, rows)
        }) {
            // Valid, with a consequence worth naming: CSS repeats once.
            let said = match rows {
                true => "Fit content gives no height to fill — it repeats once",
                false => "Fit content gives no width to fill — it repeats once",
            };
            ui::note_line(ui, icon::WARNING, color::warn(), said, None);
        }
    }

    /// Every subject's track list `rows` names set to `now`, replacing the shared
    /// `was` — or nothing, with the reason under the list's CSS line, where `now`
    /// holds an automatic repeat CSS refuses. Said rather than left to the
    /// operation, which refuses it in silence.
    fn list_tx(
        &self,
        ctx: &egui::Context,
        subjects: &[NodeId],
        rows: bool,
        was: &[Track],
        now: &[Track],
    ) -> Transaction {
        if let Some(why) = list_refusal(now) {
            let shown = tracks_css(was);
            refuse(ctx, css_key(rows, subjects), Some(&shown), why);
            return Transaction(Vec::new());
        }
        self.grid_tx(subjects, |g| with_list(g, rows, now))
    }

    /// `grid-template-areas` as CSS — which is also how a selection that
    /// disagrees is edited.
    fn areas_css_line(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        grids: &[Grid],
        full: f32,
    ) {
        let g = grids[0].clone();
        let agreed = grids
            .iter()
            .all(|o| o.areas == g.areas && o.columns == g.columns && o.rows == g.rows);
        let (cols, rows) = map_tracks(&g);
        let key = areas_key(subjects);
        let shown = agreed.then(|| areas_css(&g.areas, cols, rows));
        if let Some(text) = css_field(
            ui,
            key,
            egui::vec2(full, ui::CONTROL_H),
            shown.as_deref(),
            "The areas as CSS — a quoted row per track row, . for an empty cell, Enter to apply",
        ) {
            match parse_areas(&text) {
                Ok(parsed) if areas_are_valid(&parsed) => {
                    let tx = self.grid_tx(subjects, |g| g.areas.clone_from(&parsed));
                    self.session.name_step(AREAS_STEP, icon::GRID_LAYOUT);
                    self.commit_edit(tx);
                }
                Ok(_) => refuse(
                    ui.ctx(),
                    key,
                    shown.as_deref(),
                    "CSS does not accept those areas".into(),
                ),
                Err(e) => refuse(ui.ctx(), key, shown.as_deref(), e),
            }
        }
        if let Some(why) = refusal(ui, key, shown.as_deref()) {
            ui::note_line(ui, icon::WARNING, color::danger(), &why, None);
        }
    }

    /// Areas painted on the track map's explicit `cells` (`resp` is the map's
    /// grid): a drag across empty cells makes an area and opens its name; a
    /// double-click opens an area's name, and clearing it removes the area. `key`
    /// and `shown` are the areas' CSS line's, where a refusal is said.
    #[allow(clippy::too_many_arguments)]
    fn paint_areas(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        g: &Grid,
        cells: &Cells,
        resp: &egui::Response,
        key: egui::Id,
        shown: &str,
    ) {
        let shown = Some(shown);
        let (cols, rows) = cells.count();
        if cols == 0 || rows == 0 {
            return;
        }
        let h = ui::CONTROL_H;
        let span = |c: [u16; 2], r: [u16; 2]| cells.span(c, r);
        let cell_at = |p: egui::Pos2| cells.cell_at(p);
        let painter = ui.painter_at(cells.grid);
        let radius = egui::CornerRadius::same(3);
        let renaming_key = key.with("rename");
        let renaming = ui
            .ctx()
            .data(|d| d.get_temp::<Renaming>(renaming_key))
            .filter(|n| g.area(n.name).is_some());

        // --- a left drag across empty cells makes an area -------------------------
        // Left only: egui starts a drag for any button. A right-click mid-drag
        // ends egui's drag, so no release follows to make the area.
        let anchor_key = key.with("anchor");
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let at = cell_at(p);
            ui.ctx().data_mut(|d| d.insert_temp(anchor_key, at));
        }
        let anchor = ui.ctx().data(|d| d.get_temp::<(u16, u16)>(anchor_key));
        if let (Some((ac, ar)), Some(p)) = (anchor, resp.interact_pointer_pos()) {
            let (pc, pr) = cell_at(p);
            let new = GridArea {
                name: AreaName::new(""),
                columns: [ac.min(pc), ac.max(pc) + 1],
                rows: [ar.min(pr), ar.max(pr) + 1],
            };
            painter.rect_stroke(
                span(new.columns, new.rows),
                radius,
                egui::Stroke::new(1.5, color::accent()),
                egui::StrokeKind::Inside,
            );
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                ui.ctx().data_mut(|d| d.remove::<(u16, u16)>(anchor_key));
                if g.areas.iter().any(|a| a.overlaps(&new)) {
                    refuse(
                        ui.ctx(),
                        key,
                        shown,
                        "Areas cannot overlap — clear an area's name to remove it".into(),
                    );
                } else {
                    let name = (1..)
                        .map(|n| match n {
                            1 => AreaName::new("area"),
                            n => AreaName::new(&format!("area-{n}")),
                        })
                        .find(|n| g.area(*n).is_none())
                        .unwrap_or_else(|| AreaName::new("area"));
                    let area = GridArea { name, ..new };
                    let tx = self.grid_tx(subjects, |g| g.areas.push(area));
                    self.session.name_step(AREAS_STEP, icon::GRID_LAYOUT);
                    if self.commit_edit(tx) {
                        let fold =
                            Some((self.session.history.undo_depth(), self.session.commits()));
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                renaming_key,
                                Renaming {
                                    name,
                                    text: name.as_str().to_owned(),
                                    fresh: true,
                                    fold,
                                },
                            )
                        });
                    }
                }
            }
        } else if anchor.is_some() && !ui.input(|i| i.pointer.any_down()) {
            ui.ctx().data_mut(|d| d.remove::<(u16, u16)>(anchor_key));
        }
        // --- a double-click opens an area's name ----------------------------------
        if ui::double_clicked(ui, resp)
            && let Some(p) = resp.interact_pointer_pos()
        {
            let (c, r) = cell_at(p);
            if let Some(a) = g.areas.iter().find(|a| a.holds(c, r)) {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        renaming_key,
                        Renaming {
                            name: a.name,
                            text: a.name.as_str().to_owned(),
                            fresh: true,
                            fold: None,
                        },
                    )
                });
            }
        }

        // --- the name being typed ----------------------------------------------------
        let Some(mut n) = renaming else {
            return;
        };
        let Some(area) = g.area(n.name).copied() else {
            return;
        };
        let at = span(area.columns, area.rows);
        let at = egui::Rect::from_min_size(at.min, egui::vec2(at.width(), h.min(at.height())));
        // Over the map in a child that allocates nothing: `Ui::put` would move the
        // card's cursor up to the area, and lay every row after it over the map.
        let field = {
            let mut over = ui.new_child(egui::UiBuilder::new().max_rect(at));
            let resp = ui::text_field(&mut over, at.size(), &mut n.text, "");
            ui::select_all_on_focus(&over, &resp, &n.text);
            resp
        };
        if n.fresh {
            field.request_focus();
            ui::select_all(ui, &field, &n.text);
            n.fresh = false;
        }
        if field.lost_focus() {
            ui.ctx().data_mut(|d| d.remove::<Renaming>(renaming_key));
            let typed = n.text.trim();
            if !ui::defocus_commits(&field) || typed == area.name.as_str() {
                return;
            }
            let to = AreaName::new(typed);
            let why = if typed.is_empty() {
                None
            } else if !to.is_valid() {
                Some(format!("\"{typed}\" is not a name CSS reads"))
            } else if g.area(to).is_some() {
                Some(format!("Another area is called \"{typed}\""))
            } else {
                None
            };
            if let Some(why) = why {
                refuse(ui.ctx(), key, shown, why);
                return;
            }
            let tx = self.grid_tx(subjects, |g| {
                if typed.is_empty() {
                    g.areas.retain(|a| a.name != area.name);
                } else if let Some(a) = g.areas.iter_mut().find(|a| a.name == area.name) {
                    a.name = to;
                }
            });
            self.session.name_step(AREAS_STEP, icon::GRID_LAYOUT);
            match n.fold {
                Some(at) => {
                    self.note_edit(None, &tx);
                    self.session.commit_into_last(tx, at);
                }
                None => {
                    self.commit_edit(tx);
                }
            }
        } else {
            ui.ctx().data_mut(|d| d.insert_temp(renaming_key, n));
        }
    }

    /// Whether container `id` has no size of its own across `rows`' axis for an
    /// automatic repeat to fill: a frame asked to fit its content, or a group whose
    /// size is not typed — unless two insets stretch it on that axis.
    fn hugs_axis(&self, id: NodeId, rows: bool) -> bool {
        let Some(node) = self.session.doc.get(id) else {
            return false;
        };
        let item = node.item();
        let insets = node.insets();
        let (size, pinned) = if rows {
            (item.height, insets.top.is_some() && insets.bottom.is_some())
        } else {
            (item.width, insets.left.is_some() && insets.right.is_some())
        };
        !pinned
            && match node.kind() {
                NodeKind::Group => matches!(size, Dimension::Auto | Dimension::FitContent),
                _ => size == Dimension::FitContent,
            }
    }

    /// Whether grid container `id`'s automatic repeat across `rows`' axis was laid
    /// once — read from the layout, since a row parent can grow a frame that fits
    /// its content to a width the repeat then fills.
    fn laid_once(&self, id: NodeId, rows: bool) -> bool {
        let Some(Display::Grid(g)) = self.session.doc.get(id).and_then(|n| n.display()) else {
            return false;
        };
        // As committed, at the share a stretched group draws it at, as the canvas.
        let doc = &self.session.doc;
        let Some(laid) = mastik_core::build::drop_grid(doc, &self.session.resolved, id) else {
            return true;
        };
        let (list, axis) = match rows {
            true => (&g.rows, &laid.rows),
            false => (&g.columns, &laid.columns),
        };
        usize::from(axis.explicit) <= track_count(list)
    }

    /// Entry `i` of a track list, the chip picked on the map (lit there), under
    /// its name with *Remove* beside it: the kind menu, and the kind's fields —
    /// a number beside the menu, a function's two fields on a row of their own,
    /// nothing for a keyword. `laid` is the lines the entry lays out at, an
    /// automatic repeat's every track, as the map's chips count them.
    fn track_row(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        rows: bool,
        list: &[Track],
        i: usize,
        laid: std::ops::Range<usize>,
    ) {
        let gap = ui::CARD_COL_GAP;
        let full = ui.available_width();
        let half = (full - gap) / 2.0;
        let track = list[i].clone();
        let (number, keyword) = match &track {
            Track::Size(TrackSize::Breadth(b)) => {
                (number_of(*b).is_some(), number_of(*b).is_none())
            }
            _ => (false, false),
        };
        let name = if rows { "row" } else { "column" };
        let (remove, ()) = ui::labelled_act(
            ui,
            &format!("{} {}", if rows { "Row" } else { "Column" }, i + 1),
            "Remove",
            true,
            &format!("Remove this track — {name} {}", i + 1),
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    self.track_kind(
                        ui,
                        subjects,
                        rows,
                        list,
                        i,
                        if number { half } else { full },
                    );
                    if number {
                        self.track_fields(ui, subjects, rows, list, i, &track, half);
                    }
                });
                if !number && !keyword {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        self.track_fields(ui, subjects, rows, list, i, &track, full);
                    });
                }
            },
        );
        if remove.clicked() {
            let mut l = list.to_vec();
            l.remove(i);
            // The tracks entry `i` laid: every area crossing them shrinks, and
            // `keep_area_names` sends an emptied one's items back to their lines.
            let (from, to) = (laid.start, laid.end);
            let tx = self.grid_tx(subjects, |g| {
                with_list(g, rows, &l);
                g.areas = areas_without_tracks(&g.areas, rows, from, to);
            });
            self.session.name_step(
                if rows {
                    "Remove row track"
                } else {
                    "Remove column track"
                },
                icon::X,
            );
            self.commit_edit(tx);
        }
    }

    /// Entry `i`'s kind menu, `w` wide: a pick converts the track ([`converted`]).
    fn track_kind(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        rows: bool,
        list: &[Track],
        i: usize,
        w: f32,
    ) {
        let side = ui::CONTROL_H;
        let track = list[i].clone();
        let kind = Kind::of(&track);
        let put = |t: Track| -> Vec<Track> {
            let mut l = list.to_vec();
            l[i] = t;
            l
        };
        let mut picked = None;
        {
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = side;
                ui.spacing_mut().button_padding.y = 0.0;
                egui::ComboBox::from_id_salt(("grid-track-kind", rows, i))
                    .icon(ui::combo_chevron)
                    .width(w)
                    .selected_text(ui::combo_text(kind.word()))
                    .show_ui(ui, |ui| {
                        ui::menu_rows(ui);
                        for k in KINDS {
                            if ui
                                .selectable_label(k == kind, k.word())
                                .on_hover_text(k.describe())
                                .clicked()
                            {
                                picked = Some(k);
                            }
                        }
                    });
            });
            if let Some(k) = picked.filter(|k| *k != kind) {
                let l = put(converted(&track, k));
                let tx = self.list_tx(ui.ctx(), subjects, rows, list, &l);
                if !tx.0.is_empty() {
                    self.name_tracks_step(rows);
                    self.commit_edit(tx);
                }
            }
        }
    }

    /// The fields of entry `i`, `track`, in `room` points: a number for a length,
    /// a share or `fr`; nothing for a keyword; `minmax()`'s two ends; `repeat()`'s
    /// count and its track — or, for a repeat of several, the tracks as CSS, which
    /// the list's CSS line edits.
    #[allow(clippy::too_many_arguments)]
    fn track_fields(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        rows: bool,
        list: &[Track],
        i: usize,
        track: &Track,
        room: f32,
    ) {
        let gap = ui::CARD_COL_GAP;
        let side = ui::CONTROL_H;
        let ctx = ui.ctx().clone();
        let commit_list = |app: &mut Self, t: Track| {
            let mut l = list.to_vec();
            l[i] = t;
            app.list_tx(&ctx, subjects, rows, list, &l)
        };
        match track {
            Track::Size(TrackSize::Breadth(b)) => match number_of(*b) {
                Some(n) => {
                    let mut v = n;
                    let kind = Kind::of_breadth(*b);
                    let (resp, _) = ui::value_field_suffixed(
                        ui,
                        egui::vec2(room, side),
                        Prefix::Text(""),
                        Some(Suffix {
                            text: kind.word(),
                            clickable: false,
                            tooltip: "",
                        }),
                        &mut v,
                        match kind {
                            Kind::Fr => Scrub::fine(0.05, 2).range(0.0..=f64::MAX),
                            Kind::Percent => Scrub::fine(0.25, 1).range(0.0..=f64::MAX),
                            _ => Scrub::whole(0.5).range(0.0..=f64::MAX),
                        },
                        |d| d.custom_formatter(ui::number(2)),
                    );
                    let tx = if edited(&resp, v != n) {
                        commit_list(
                            self,
                            Track::Size(TrackSize::Breadth(
                                kind.breadth(Some(v.max(0.0))).unwrap_or(*b),
                            )),
                        )
                    } else {
                        Transaction(Vec::new())
                    };
                    self.named_valve(tracks_label(rows), tracks_glyph(rows), &resp, tx);
                }
                None => {
                    ui.allocate_exact_size(egui::vec2(room, side), egui::Sense::hover());
                }
            },
            Track::Size(TrackSize::MinMax { min, max }) => {
                let half = egui::vec2((room - gap) / 2.0, side);
                for is_min in [true, false] {
                    let b = if is_min { *min } else { *max };
                    let prefix = Prefix::Label(if is_min { "Min" } else { "Max" });
                    let edit = breadth_field(ui, half, prefix, b, !is_min);
                    let to = |nb: TrackBreadth| {
                        Track::Size(if is_min {
                            TrackSize::MinMax { min: nb, max: *max }
                        } else {
                            TrackSize::MinMax { min: *min, max: nb }
                        })
                    };
                    if let Some(nb) = edit.picked {
                        let tx = commit_list(self, to(nb));
                        self.name_tracks_step(rows);
                        self.commit_edit(tx);
                        continue;
                    }
                    let tx = match edit.typed {
                        Some(nb) => commit_list(self, to(nb)),
                        None => Transaction(Vec::new()),
                    };
                    self.named_valve(tracks_label(rows), tracks_glyph(rows), &edit.resp, tx);
                }
            }
            // An automatic repeat takes no count: the repeated size alone, so no
            // field ever shows a keyword where its digits go.
            Track::Repeat {
                repeat: repeat @ RepeatCount::Auto(_),
                tracks,
            } => self.repeated_fields(
                ui,
                rows,
                *repeat,
                tracks,
                egui::vec2(room, side),
                &commit_list,
            ),
            Track::Repeat {
                repeat: RepeatCount::Count(repeat),
                tracks,
            } => {
                let count_w = (room - gap) / 2.0;
                let mut v = f64::from(*repeat);
                let (resp, _) = ui::value_field_suffixed(
                    ui,
                    egui::vec2(count_w, side),
                    Prefix::Text(""),
                    Some(Suffix {
                        text: "×",
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut v,
                    Scrub::whole(0.1).range(1.0..=1000.0),
                    |d| d.custom_formatter(ui::number(0)),
                );
                let count = v.round().clamp(1.0, 1000.0) as u16;
                let tx = if edited(&resp, count != *repeat) {
                    commit_list(
                        self,
                        Track::Repeat {
                            repeat: RepeatCount::Count(count),
                            tracks: tracks.clone(),
                        },
                    )
                } else {
                    Transaction(Vec::new())
                };
                self.named_valve(tracks_label(rows), tracks_glyph(rows), &resp, tx);
                let rest = egui::vec2((room - count_w - gap).max(20.0), side);
                self.repeated_fields(
                    ui,
                    rows,
                    RepeatCount::Count(*repeat),
                    tracks,
                    rest,
                    &commit_list,
                );
            }
        }
    }

    /// A repeat's tracks in `size`: one breadth as a field, several as their CSS,
    /// which the list's CSS line edits.
    fn repeated_fields(
        &mut self,
        ui: &mut egui::Ui,
        rows: bool,
        repeat: RepeatCount,
        tracks: &[TrackSize],
        size: egui::Vec2,
        commit_list: &dyn Fn(&mut Self, Track) -> Transaction,
    ) {
        match tracks {
            [TrackSize::Breadth(b)] => {
                let edit = breadth_field(ui, size, Prefix::Text(""), *b, true);
                let to = |nb| Track::Repeat {
                    repeat,
                    tracks: vec![TrackSize::Breadth(nb)],
                };
                if let Some(nb) = edit.picked {
                    let tx = commit_list(self, to(nb));
                    self.name_tracks_step(rows);
                    self.commit_edit(tx);
                } else {
                    let tx = match edit.typed {
                        Some(nb) => commit_list(self, to(nb)),
                        None => Transaction(Vec::new()),
                    };
                    self.named_valve(tracks_label(rows), tracks_glyph(rows), &edit.resp, tx);
                }
            }
            several => {
                let text = several
                    .iter()
                    .map(|s| track_size_css(*s))
                    .collect::<Vec<_>>()
                    .join(" ");
                ui.add_sized(
                    size,
                    egui::Label::new(
                        egui::RichText::new(text)
                            .size(ui::SMALL_PT)
                            .color(theme::text::dim()),
                    )
                    .truncate(),
                )
                .on_hover_text(if several.len() == 1 {
                    "A minmax track repeated — edit it in the CSS line"
                } else {
                    "Several tracks repeated — edit them in the CSS line"
                });
            }
        }
    }

    /// The Item card's rows for an item of a grid: the parent's map, its lines,
    /// then *In its cell* and `justify-self` and `align-self`, each `auto` reading
    /// what the container's items resolve to. Where flex has grow, shrink and basis.
    ///
    /// `flipped` is justify, align: the two self-alignments the last resize's
    /// receipt names, each outlined while it does, as flex's are.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn grid_item_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        items: &[LayoutItem],
        parent_id: NodeId,
        parent: &Grid,
        full: f32,
        flipped: [bool; 2],
    ) {
        let gap = ui::CARD_COL_GAP;
        let side = ui::CONTROL_H;

        self.item_map_rows(ui, subjects, items, parent_id, parent, full);

        // --- grid-area: offered where the grid has areas or an item names one ------
        // `parent` is the first subject's; its areas are offered only to a
        // selection that is all in that one grid.
        let doc = &self.session.doc;
        let first_parent = doc.get(subjects[0]).and_then(|n| n.parent());
        let one_grid = subjects
            .iter()
            .all(|id| doc.get(*id).and_then(|n| n.parent()) == first_parent);
        let area = shared(items, |i| i.grid_area);
        let in_area = items.iter().any(|i| i.grid_area.is_some());
        if one_grid && (!parent.areas.is_empty() || in_area) {
            let mark = self.item_mark(
                subjects,
                |i| i.grid_area,
                |i, v| i.grid_area = v,
                |v| v.map_or_else(|| "None".to_owned(), |n| n.to_string()),
            );
            let mut picked = None;
            let ((), hit) = labelled_marked(ui, "Grid area", mark.as_ref(), |ui| {
                ui.spacing_mut().interact_size.y = side;
                ui.spacing_mut().button_padding.y = 0.0;
                let face = match area {
                    None => ui::MIXED_WORD.to_owned(),
                    Some(None) => "None".to_owned(),
                    Some(Some(n)) => n.to_string(),
                };
                egui::ComboBox::from_id_salt(("grid-area", subjects.first().copied()))
                    .icon(ui::combo_chevron)
                    .width(full)
                    .selected_text(ui::combo_text(&face))
                    .show_ui(ui, |ui| {
                        ui::menu_rows(ui);
                        if ui
                            .selectable_label(area == Some(None), "None")
                            .on_hover_text("Placed by its lines")
                            .clicked()
                        {
                            picked = Some(None);
                        }
                        for a in &parent.areas {
                            if ui
                                .selectable_label(area == Some(Some(a.name)), a.name.as_str())
                                .clicked()
                            {
                                picked = Some(Some(a.name));
                            }
                        }
                    });
            });
            self.reset_marked(hit, &mark);
            if let Some(to) = picked.filter(|to| area != Some(*to)) {
                let tx = self.item_tx(subjects, |i| i.grid_area = to);
                self.session.name_step("Grid area", icon::GRID_LAYOUT);
                self.commit_edit(tx);
            }
        }
        // While every item fills one area, the lines rows show the area's; while
        // any fills one, they wait, as a typed line would not move it.
        let by_area = area.flatten().filter(|_| one_grid);

        for (label, rows) in [("Grid column", false), ("Grid row", true)] {
            let lines = |i: &LayoutItem| match by_area {
                Some(name) => {
                    let (c, r) = area_lines(name, parent);
                    if rows { r } else { c }
                }
                None if rows => i.grid_row,
                None => i.grid_column,
            };
            // An instance's overridden lines (§15 D981), on the row's label: both
            // ends are one property, `grid-column` or `grid-row`.
            let mark = self.item_mark(
                subjects,
                lines,
                |i, v| {
                    if rows {
                        i.grid_row = v;
                    } else {
                        i.grid_column = v;
                    }
                },
                |v| format!("{} / {}", placement_css(v.start), placement_css(v.end)),
            );
            let mut refused = None;
            let mut hit = false;
            let row = ui::disable_unless(ui, !in_area, |ui| {
                hit = labelled_marked(ui, label, mark.as_ref(), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        let half = egui::vec2((full - gap) / 2.0, side);
                        for is_start in [true, false] {
                            let end = |l: GridLines| if is_start { l.start } else { l.end };
                            let shown = shared(items, |i| end(lines(i))).map(placement_css);
                            let key = egui::Id::unique((
                                "grid-item-line",
                                rows,
                                is_start,
                                subjects.first().copied(),
                            ));
                            let tip = if is_start {
                                "Where it starts — auto, a line (2, or -1 from the end), or span n"
                            } else {
                                "Where it ends — auto, a line (2, or -1 from the end), or span n"
                            };
                            if let Some(text) = css_field(ui, key, half, shown.as_deref(), tip) {
                                match parse_placement(&text) {
                                    Some(p) => {
                                        let tx = self.item_tx(subjects, |i| {
                                            let l = if rows {
                                                &mut i.grid_row
                                            } else {
                                                &mut i.grid_column
                                            };
                                            if is_start {
                                                l.start = p;
                                            } else {
                                                l.end = p;
                                            }
                                        });
                                        self.session.name_step(label, tracks_glyph(rows));
                                        self.commit_edit(tx);
                                    }
                                    // Said, not dropped: an unreadable line is never thrown
                                    // away in silence.
                                    None => refuse(
                                        ui.ctx(),
                                        key,
                                        shown.as_deref(),
                                        format!(
                                            "\"{}\" is not a line — auto, 2, -1 or span 2",
                                            text.trim()
                                        ),
                                    ),
                                }
                            }
                            if refused.is_none() {
                                refused = refusal(ui, key, shown.as_deref());
                            }
                        }
                    });
                })
                .1;
            })
            .response;
            self.reset_marked(hit, &mark);
            match by_area {
                Some(name) => {
                    row.on_disabled_hover_text(format!(
                        "Placed by the area \u{201c}{name}\u{201d} — set Grid area to None to \
                         place by lines"
                    ));
                }
                None if in_area => {
                    row.on_disabled_hover_text(
                        "Some are placed by an area — set Grid area to None to place by lines",
                    );
                }
                None => {}
            }
            if let Some(why) = refused {
                ui::note_line(ui, icon::WARNING, color::danger(), &why, None);
            }
        }

        // --- the self-alignments ----------------------------------------------------
        self.item_cell_rows(ui, subjects, items, parent, full);
        for (salt, label, across, flipped) in [
            ("grid-justify-self", "Justify self", true, flipped[0]),
            ("grid-align-self", "Align self", false, flipped[1]),
        ] {
            let at = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(full, side));
            let own = |i: &LayoutItem| if across { i.justify_self } else { i.align_self };
            let inherited = if across {
                parent.justify_items
            } else {
                parent.align_items
            };
            // `T` is the row's value with `normal` in it, so the face can read
            // *Auto · Normal*; an item's own value is never `normal`.
            let shown = shared(items, |i| own(i).map(Some));
            let mark = self.item_mark(
                subjects,
                own,
                |i, v| {
                    if across {
                        i.justify_self = v;
                    } else {
                        i.align_self = v;
                    }
                },
                move |v| match v {
                    None => "Auto".to_owned(),
                    Some(_) if across => items_name(*v).to_owned(),
                    Some(_) => align_items_name(*v).to_owned(),
                },
            );
            let (pick, reset) = glyph_combo(
                ui,
                salt,
                label,
                full,
                shown,
                if across { &SELF } else { &ALIGN_SELF },
                if across { items_name } else { align_items_name },
                move |a| {
                    if across {
                        items_glyph(a)
                    } else {
                        align_items_glyph(a)
                    }
                },
                move |_| if across { ACROSS } else { Orient::default() },
                Some(inherited),
                true,
                None,
                mark.as_ref(),
            );
            self.reset_marked(reset, &mark);
            if let Some(pick) = pick {
                let to = pick.flatten();
                let tx = self.item_tx(subjects, |i| {
                    if across {
                        i.justify_self = to;
                    } else {
                        i.align_self = to;
                    }
                });
                self.session.name_step(
                    label,
                    if across {
                        icon::ALIGN_LEFT
                    } else {
                        icon::ALIGN_TOP
                    },
                );
                self.commit_edit(tx);
            }
            if flipped {
                ui::paint_set_ring(ui.painter(), at);
            }
        }
    }

    /// Name the next step after the track list it edits.
    fn name_tracks_step(&mut self, rows: bool) {
        self.session
            .name_step(tracks_label(rows), tracks_glyph(rows));
    }
}

/// A track list's name as an undo step.
fn tracks_label(rows: bool) -> &'static str {
    if rows { "Grid rows" } else { "Grid columns" }
}

/// The glyph beside a track list's undo step.
fn tracks_glyph(rows: bool) -> &'static str {
    if rows { icon::ROWS } else { icon::COLUMNS }
}

/// The track row's two pure pieces — the kind menu's conversion and the grip's
/// reorder — pinned apart from the card, which `layout`'s tests drive whole.
///
/// Plain backticks throughout, per §15 D319 — a `#[cfg(test)]` module.
#[cfg(test)]
mod tests {
    use super::*;

    fn b(b: TrackBreadth) -> Track {
        Track::Size(TrackSize::Breadth(b))
    }

    /// Text typed into a CSS line whose field then went undrawn without losing
    /// focus is not shown again as if saved: the field reads what is stored.
    ///
    /// flip: `css_field` seeding from its buffer without `Draft::live` → fails
    /// at "the stored line".
    #[test]
    fn a_css_line_left_undrawn_drops_its_typed_text() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let key = egui::Id::unique("css-line-test");
        let draw = |show: bool| {
            ctx.run_ui(Default::default(), |ui| {
                if show {
                    let size = egui::vec2(160.0, ui::CONTROL_H);
                    let _ = css_field(ui, key, size, Some("1fr"), "");
                }
            })
            .shapes
        };
        draw(true);
        let typed = ui::Draft::<egui::Id>::new(&ctx, key, "1fr 1fr 1fr".to_string());
        ctx.data_mut(|d| d.insert_temp(key, typed));
        // The frame went away mid-edit, then came back.
        draw(false);
        draw(false);
        let shapes = draw(true);
        let shows = |s: &str| {
            shapes
                .iter()
                .any(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == s))
        };
        assert!(!shows("1fr 1fr 1fr") && shows("1fr"), "the stored line");
    }

    /// **A kind picked from the menu turns the track into one of that kind, and
    /// carries over what means the same** — a single size becomes `minmax()`'s
    /// maximum when it is `fr` and its minimum otherwise, and `repeat()`'s track;
    /// a `repeat()`'s track comes back out; between px, %
    /// and fr the number does not travel (200px is not 200fr) and the kind's
    /// default stands; a keyword kind is the keyword.
    #[test]
    fn a_picked_kind_keeps_what_means_the_same() {
        let px = b(TrackBreadth::Px(200.0));
        let fr = b(TrackBreadth::Fr(2.0));
        assert_eq!(converted(&px, Kind::Fr), b(TrackBreadth::Fr(1.0)));
        assert_eq!(converted(&px, Kind::Auto), b(TrackBreadth::Auto));
        assert_eq!(
            converted(&px, Kind::MinMax),
            Track::Size(TrackSize::MinMax {
                min: TrackBreadth::Px(200.0),
                max: TrackBreadth::Fr(1.0),
            })
        );
        assert_eq!(
            converted(&fr, Kind::MinMax),
            Track::Size(TrackSize::MinMax {
                min: TrackBreadth::Px(100.0),
                max: TrackBreadth::Fr(2.0),
            }),
            "a share is the maximum, never an fr minimum"
        );
        assert_eq!(
            converted(&fr, Kind::Repeat),
            Track::Repeat {
                repeat: RepeatCount::Count(2),
                tracks: vec![TrackSize::Breadth(TrackBreadth::Fr(2.0))],
            }
        );
        let rep = converted(&fr, Kind::Repeat);
        assert_eq!(converted(&rep, Kind::Fr), fr, "its track back out");
        // A maximum of 3fr, so its coming back out is not the default standing
        // (a 1fr maximum could not tell the two apart).
        let mm = Track::Size(TrackSize::MinMax {
            min: TrackBreadth::Px(200.0),
            max: TrackBreadth::Fr(3.0),
        });
        assert_eq!(
            converted(&mm, Kind::Fr),
            b(TrackBreadth::Fr(3.0)),
            "its maximum back out"
        );
        assert_eq!(converted(&mm, Kind::MinMax), mm, "the same kind is itself");
    }

    /// **An automatic repeat gets a fixed part on the way in, and keeps its
    /// tracks between a count and `auto-fit`**: `1fr` becomes `minmax(100px,
    /// 1fr)`, a px track stays as it is, and a repeat's tracks travel whole.
    /// flip: `fixed` returning its input → fails at the first assert.
    #[test]
    fn an_automatic_repeat_gets_a_fixed_part() {
        let fr = b(TrackBreadth::Fr(1.0));
        let fill = converted(&fr, Kind::AutoFill);
        assert_eq!(
            fill,
            Track::Repeat {
                repeat: RepeatCount::Auto(AutoRepeat::Fill),
                tracks: vec![TrackSize::MinMax {
                    min: TrackBreadth::Px(100.0),
                    max: TrackBreadth::Fr(1.0),
                }],
            }
        );
        assert_eq!(auto_repeat_refusal(std::slice::from_ref(&fill)), None);
        let px = b(TrackBreadth::Px(160.0));
        assert_eq!(
            converted(&px, Kind::AutoFit),
            Track::Repeat {
                repeat: RepeatCount::Auto(AutoRepeat::Fit),
                tracks: vec![TrackSize::Breadth(TrackBreadth::Px(160.0))],
            }
        );
        let Track::Repeat { tracks, .. } = converted(&fill, Kind::Repeat) else {
            panic!("a repeat");
        };
        assert_eq!(tracks.len(), 1);
        assert!(matches!(tracks[0], TrackSize::MinMax { .. }), "kept whole");
    }
}
