//! Grid on the **Container** and **Item** cards, drawn instead of listed.
//!
//! **Container.** The tracks are the card: a map of the grid laid from its real
//! template (`ui::track_map`), each track's size a chip on its edge. A click on a
//! chip opens that track's fields under the map, a drag along the edge reorders
//! it, a drag on the line between two px chips trades their sizes, and the
//! counts are two scrubbable fields. The areas are a mode of the same map
//! (*Paint areas*), painted on its cells. Alignment is two pictures named by what they
//! move — *In each cell* (`justify-items`, `align-items`) and *Tracks in the
//! frame* (`justify-content`, `align-content`) — and the second says when an
//! `fr` track leaves it nothing to move. The template lines stay one fold away,
//! under *As CSS*.
//!
//! **Item.** The parent's map heads the rows, the item lit among its siblings;
//! a drag across the cells places it, and *In its cell* sets its own
//! alignments with the same dots.
//!
//! **No value is lost** from the rows these replace: every track kind is in the
//! track's fields, every alignment on a dot or a visible toggle, and each override
//! mark on the one control that shows its value.

use super::*;
use crate::ui::{MapArea, MapChip, MapKid, MapTrack, WellDot};
use std::ops::Range;

/// The map's height: the column chips' strip and a grid tall enough to drag
/// across. Fixed, so adding tracks narrows them rather than growing the card.
const MAP_H: f32 = 174.0;

/// The strips the chips sit in: the row chips' across, the column chips' down.
const MAP_EDGE: egui::Vec2 = egui::vec2(34.0, 24.0);

/// The Item card's picture of the parent: shorter than the Container card's,
/// its chips the track numbers, and tall enough that three rows stay cells.
const ITEM_MAP_H: f32 = 132.0;
const ITEM_MAP_EDGE: egui::Vec2 = egui::vec2(22.0, 20.0);

/// The room between two tracks as the map draws them, whatever the gap is: the
/// gap fields hold the number, and a picture of a 40px gap would leave no cells.
const DRAWN_GAP: f32 = 3.0;

/// The fewest points a track is drawn across, so a `0px` track can still be
/// told apart and its chip clicked.
const MIN_TRACK: f32 = 10.0;

use crate::ui::READOUT_H;

/// The two alignment pictures' height.
const PAD_H: f32 = 70.0;
/// The Item card's *In its cell* picture's height, which flow's Item picture shares.
pub(crate) const CELL_WELL_H: f32 = 64.0;

/// The dots' places along an axis: start, center, end of every alignment.
const PLACE_A: [AlignItems; 3] = [AlignItems::Start, AlignItems::Center, AlignItems::End];
const PLACE_C: [AlignContent; 3] = [AlignContent::Start, AlignContent::Center, AlignContent::End];

/// The *Columns* and *Rows* rows' cells: packed (the dots place the tracks), the
/// three distributions, and stretch.
const SPREADS: [AlignContent; 5] = [
    AlignContent::Start,
    AlignContent::SpaceBetween,
    AlignContent::SpaceAround,
    AlignContent::SpaceEvenly,
    AlignContent::Stretch,
];
const SPREAD_TIPS: [&str; 5] = [
    "Packed — the dots place the tracks (start, center or end)",
    "Space between — the tracks spread to both edges",
    "Space around — spread, with half gaps at the edges",
    "Space evenly — spread with equal gaps",
    "Stretch — auto tracks grow to fill the frame",
];

/// The fold the template lines live in, closed by default (`MastikApp`'s
/// `collapsed_panels` starts with it).
pub(crate) const CSS_FOLD: crate::panels::FoldKey = crate::panels::FoldKey::Other("Grid CSS");

/// The most tracks a side the map draws: past it the cells are too narrow to see,
/// and the *As CSS* fold opens by itself.
const MAP_MAX: usize = 24;

// --- geometry ------------------------------------------------------------------

/// One axis of a grid as the map draws it: each track's laid length, how many of
/// them the template made (the rest are implicit, after it), and whether it has
/// none at all, drawn as one empty track.
#[derive(Clone, Debug, PartialEq)]
struct Axis {
    sizes: Vec<f64>,
    explicit: usize,
    none: bool,
}

/// `list`'s axis from what was laid, or — with nothing laid — a track a count,
/// all alike. Leading implicit tracks are left out: CSS's line 1 is the map's
/// first track. `extra` more implicit tracks are added at the laid ones' mean, for
/// the Item card, where a drag past the last track makes one.
fn axis(list: &[Track], laid: Option<&LaidTracks>, extra: usize) -> Axis {
    let (mut sizes, explicit) = match laid {
        Some(l) => (
            l.spans
                .iter()
                .skip(usize::from(l.before))
                .map(|(a, b)| (b - a).max(0.0))
                .collect::<Vec<_>>(),
            usize::from(l.explicit),
        ),
        None => (vec![1.0; track_count(list)], track_count(list)),
    };
    let none = sizes.is_empty();
    if none {
        sizes.push(1.0);
    }
    let mean = sizes.iter().sum::<f64>() / sizes.len() as f64;
    sizes.extend(std::iter::repeat_n(mean.max(1.0), extra));
    Axis {
        sizes,
        explicit: if none { 0 } else { explicit },
        none,
    }
}

/// `sizes` laid across `len` points at their own proportions, [`DRAWN_GAP`] apart
/// and none under [`MIN_TRACK`]; all alike where none has a length.
fn lay(sizes: &[f64], len: f32) -> Vec<(f32, f32)> {
    let n = sizes.len();
    if n == 0 {
        return Vec::new();
    }
    let room = (len - DRAWN_GAP * (n as f32 - 1.0)).max(n as f32);
    let total: f64 = sizes.iter().sum();
    let mut widths: Vec<f32> = sizes
        .iter()
        .map(|s| match total > 0.0 {
            true => (*s / total) as f32 * room,
            false => room / n as f32,
        })
        .collect();
    // Hold the narrow ones up and take it from the rest, in proportion.
    let short: f32 = widths.iter().map(|w| (MIN_TRACK - w).max(0.0)).sum();
    if short > 0.0 {
        let spare: f32 = widths.iter().map(|w| (w - MIN_TRACK).max(0.0)).sum();
        for w in &mut widths {
            *w = match *w < MIN_TRACK {
                true => MIN_TRACK,
                false if spare > 0.0 => *w - (*w - MIN_TRACK) / spare * short,
                false => *w,
            };
        }
    }
    let scale = room / widths.iter().sum::<f32>().max(1.0);
    let mut at = 0.0;
    widths
        .iter()
        .map(|w| {
            let span = (at, at + w * scale);
            at = span.1 + DRAWN_GAP;
            span
        })
        .collect()
}

/// `axis` as map tracks across `len` points.
fn tracks_of(axis: &Axis, len: f32) -> Vec<MapTrack> {
    lay(&axis.sizes, len)
        .into_iter()
        .enumerate()
        .map(|(i, (start, end))| MapTrack {
            start,
            end,
            implicit: axis.none || i >= axis.explicit,
        })
        .collect()
}

/// The tracks each entry of `list` makes, as indices into its axis: one for a
/// size, a count's worth for a repeat, and what is left of `explicit` for a repeat
/// to fit, which CSS allows once in a list.
fn entry_ranges(list: &[Track], explicit: usize) -> Vec<Range<usize>> {
    let fitted = list
        .iter()
        .find_map(|t| match t {
            Track::Repeat {
                repeat: RepeatCount::Auto(_),
                tracks,
            } => Some(tracks.len().max(1)),
            _ => None,
        })
        .map(|len| {
            let fixed = track_count(list) - len;
            (explicit.saturating_sub(fixed) / len).max(1) * len
        });
    let mut at = 0;
    list.iter()
        .map(|t| {
            let n = match t {
                Track::Repeat {
                    repeat: RepeatCount::Auto(_),
                    ..
                } => fitted.unwrap_or(1),
                t => track_count(std::slice::from_ref(t)),
            };
            at += n;
            at - n..at
        })
        .collect()
}

/// A number as a chip reads it: whole where it is, else to two places.
pub(in crate::panels::layout) fn num(v: f64) -> String {
    crate::ui::number_text(v)
}

/// A breadth in a chip's few letters.
fn breadth_word(b: TrackBreadth) -> String {
    match b {
        TrackBreadth::Px(v) => num(v),
        TrackBreadth::Percent(v) => format!("{}%", num(v)),
        TrackBreadth::Fr(v) => format!("{}fr", num(v)),
        TrackBreadth::Auto => "auto".into(),
        TrackBreadth::MinContent => "min".into(),
        TrackBreadth::MaxContent => "max".into(),
    }
}

fn size_word(s: TrackSize) -> String {
    match s {
        TrackSize::Breadth(b) => breadth_word(b),
        TrackSize::MinMax { min, max } => {
            format!("{}–{}", breadth_word(min), breadth_word(max))
        }
    }
}

/// A track entry's chip word: its size; a repeat with its count, or for one to
/// fit with how many it makes now.
fn chip_word(t: &Track, made: usize) -> String {
    let inner = |tracks: &[TrackSize]| match tracks {
        [one] => size_word(*one),
        _ => "…".into(),
    };
    match t {
        Track::Size(s) => size_word(*s),
        Track::Repeat {
            repeat: RepeatCount::Count(n),
            tracks,
        } => format!("{n} × {}", inner(tracks)),
        Track::Repeat {
            repeat: RepeatCount::Auto(a),
            tracks,
        } => {
            let how = match a {
                AutoRepeat::Fill => "auto-fill",
                AutoRepeat::Fit => "auto-fit",
            };
            format!("{how} · {} · {made} now", inner(tracks))
        }
    }
}

/// Whether `t` takes a share of the free space.
fn shares(t: &Track) -> bool {
    let size = |s: &TrackSize| match s {
        TrackSize::Breadth(b) => matches!(b, TrackBreadth::Fr(_)),
        TrackSize::MinMax { max, .. } => matches!(max, TrackBreadth::Fr(_)),
    };
    match t {
        Track::Size(s) => size(s),
        Track::Repeat { tracks, .. } => tracks.iter().any(size),
    }
}

/// Entries `i` and `i + 1` of `list` when both are plain px sizes: the two
/// tracks whose shared edge a drag moves.
fn px_pair(list: &[Track], i: usize) -> Option<(f64, f64)> {
    let px = |t: &Track| match t {
        Track::Size(TrackSize::Breadth(TrackBreadth::Px(v))) => Some(*v),
        _ => None,
    };
    Some((px(list.get(i)?)?, px(list.get(i + 1)?)?))
}

/// The most tracks the *Cols* and *Rows* fields go to.
const COUNT_MAX: usize = 100;

/// `list` grown or cut to `n` tracks: a count repeat at the end gives up one
/// repeat at a time, and where a whole repeat is too many its last one is
/// spelled out so its tracks go one by one from the end; any other entry goes
/// whole, and the tracks added copy the last size (`1fr` for an empty list).
fn resized(list: &[Track], n: usize) -> Vec<Track> {
    let mut l = list.to_vec();
    while track_count(&l) > n {
        let count = track_count(&l);
        match l.last_mut() {
            Some(Track::Repeat {
                repeat: RepeatCount::Count(k),
                tracks,
            }) if *k > 1 && count - tracks.len() >= n => *k -= 1,
            Some(Track::Repeat {
                repeat: RepeatCount::Count(k),
                tracks,
            }) if !tracks.is_empty() => {
                let (k, sizes) = (*k, tracks.clone());
                l.pop();
                match k {
                    0 | 1 => {}
                    2 => l.extend(sizes.iter().copied().map(Track::Size)),
                    _ => l.push(Track::Repeat {
                        repeat: RepeatCount::Count(k - 1),
                        tracks: sizes.clone(),
                    }),
                }
                l.extend(sizes.into_iter().map(Track::Size));
            }
            _ => {
                l.pop();
            }
        }
    }
    while track_count(&l) < n {
        let size = match l.last() {
            Some(Track::Size(s)) => *s,
            Some(Track::Repeat { tracks, .. }) => tracks
                .last()
                .copied()
                .unwrap_or(TrackSize::Breadth(TrackBreadth::Fr(1.0))),
            None => TrackSize::Breadth(TrackBreadth::Fr(1.0)),
        };
        l.push(Track::Size(size));
    }
    l
}

/// The pair `(a, b)` with their edge moved by `by` px, in whole px, their sum
/// kept and neither below zero. An edge not moved keeps the pair as it is, so a
/// plain click rewrites no fractional size; `+ 0.0` turns a rounded `-0` to `0`.
fn moved_edge((a, b): (f64, f64), by: f64) -> (f64, f64) {
    if by == 0.0 {
        return (a, b);
    }
    let total = a + b;
    let a = (a + by).round().clamp(0.0, total.max(0.0)) + 0.0;
    (a, total - a)
}

/// The map-space rectangle over 1-based lines `[c0, c1)` × `[r0, r1)` of
/// `columns` and `rows`, clamped to the tracks drawn.
fn cell_span(columns: &[MapTrack], rows: &[MapTrack], c: [i32; 2], r: [i32; 2]) -> egui::Rect {
    let pick = |t: &[MapTrack], [a, b]: [i32; 2]| -> (f32, f32) {
        let last = t.len().saturating_sub(1) as i32;
        let a = (a - 1).clamp(0, last) as usize;
        let b = (b - 2).clamp(a as i32, last) as usize;
        (
            t.get(a).map_or(0.0, |x| x.start),
            t.get(b).map_or(0.0, |x| x.end),
        )
    };
    let (x0, x1) = pick(columns, c);
    let (y0, y1) = pick(rows, r);
    egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
}

/// The track under `v` on an axis, or the nearest: past either end, the end one.
fn track_at(tracks: &[MapTrack], v: f32) -> usize {
    tracks
        .iter()
        .rposition(|t| v >= t.start - DRAWN_GAP / 2.0)
        .unwrap_or(0)
}

/// A child's box in `area`, placed by its alignments across (`x`) and down (`y`):
/// filling the axis for `stretch` and `normal`, else a stand-in's share of it at
/// the start, centre or end. A baseline sits at the start, the picture having no
/// text to line up.
fn kid_in(area: egui::Rect, x: Option<AlignItems>, y: Option<AlignItems>) -> egui::Rect {
    let place = |lo: f32, len: f32, frac: f32, least: f32, a: Option<AlignItems>| {
        let own = (len * frac).max(least).min(len);
        match a {
            None | Some(AlignItems::Stretch) => (lo, len),
            Some(AlignItems::Start | AlignItems::Baseline) => (lo, own),
            Some(AlignItems::Center) => (lo + (len - own) / 2.0, own),
            Some(AlignItems::End) => (lo + len - own, own),
        }
    };
    let inner = area.shrink(2.0);
    let (x0, w) = place(inner.left(), inner.width(), 0.55, 14.0, x);
    let (y0, h) = place(inner.top(), inner.height(), 0.6, 12.0, y);
    egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(w, h))
}

/// Two boxes along one axis of the *Tracks in the frame* picture: `len` long,
/// each `size`, `gap` apart, placed by `c` — or filling it while `dead`, an `fr`
/// track there taking every point.
fn content_axis(c: AlignContent, dead: bool, len: f32, size: f32, gap: f32) -> [(f32, f32); 2] {
    let fill = (len - gap) / 2.0;
    if dead || c == AlignContent::Stretch {
        return [(0.0, fill), (fill + gap, fill)];
    }
    let free = (len - 2.0 * size - gap).max(0.0);
    let (at, between) = match c {
        AlignContent::Start => (0.0, gap),
        AlignContent::Center => (free / 2.0, gap),
        AlignContent::End => (free, gap),
        AlignContent::SpaceBetween => (0.0, gap + free),
        AlignContent::SpaceAround => (free / 4.0, gap + free / 2.0),
        AlignContent::SpaceEvenly => (free / 3.0, gap + free / 3.0),
        AlignContent::Stretch => (0.0, gap),
    };
    [(at, size), (at + size + between, size)]
}

/// A dot's place for an item alignment: `None` (every place lit) for `normal`,
/// `stretch` and `baseline`, which no one dot shows.
fn item_place(a: Option<AlignItems>) -> Option<usize> {
    a.and_then(|a| PLACE_A.iter().position(|p| *p == a))
}

/// A dot's place for a content alignment; `None` for a spread or stretch.
fn content_place(c: AlignContent) -> Option<usize> {
    PLACE_C.iter().position(|p| *p == c)
}

/// The nine dots for places across (`x`) and down (`y`): the outer `None` is a
/// selection that disagrees, the inner one every place on that axis.
fn dots(x: Option<Option<usize>>, y: Option<Option<usize>>) -> [WellDot; 9] {
    std::array::from_fn(|i| {
        let on = |p: Option<Option<usize>>, at: usize| p.map(|p| p.is_none_or(|p| p == at));
        match (on(x, i % 3), on(y, i / 3)) {
            (Some(true), Some(true)) => WellDot::Lit,
            (Some(true), None) | (None, Some(true)) => WellDot::Half,
            _ => WellDot::Off,
        }
    })
}

fn dot_tip(css: [&str; 2], c: usize, r: usize) -> String {
    const ACROSS: [&str; 3] = ["Left", "Centre", "Right"];
    const DOWN: [&str; 3] = ["top", "middle", "bottom"];
    const CSS: [&str; 3] = ["start", "center", "end"];
    format!(
        "{} · {}\n{}: {}; {}: {}",
        ACROSS[c], DOWN[r], css[0], CSS[c], css[1], CSS[r]
    )
}

/// The grid in words, under the map: *3 columns, 2 sharing what is left × 2 rows,
/// filled row by row. Items fill their cells.*
fn readout(g: &Grid, columns: usize, rows: usize) -> String {
    let fit = repeats_to_fit(&g.columns);
    let shared_cols = g.columns.iter().filter(|t| shares(t)).count();
    let cols = match columns {
        0 => "No columns".to_owned(),
        1 => "1 column".to_owned(),
        n => format!("{n} columns"),
    };
    let cols = if fit {
        format!("{cols}, repeating to fit")
    } else if columns > 0 && shared_cols == g.columns.len() && shared_cols > 0 {
        format!("{cols} sharing the width")
    } else if shared_cols > 0 {
        format!("{cols}, {shared_cols} sharing what is left")
    } else {
        cols
    };
    let rows = match rows {
        0 => "rows made as needed".to_owned(),
        1 => "1 row".to_owned(),
        n => format!("{n} rows"),
    };
    let flow = match g.auto_flow {
        GridAutoFlow::Row => "filled row by row",
        GridAutoFlow::Column => "filled column by column",
    };
    format!("{cols} × {rows}, {flow}. {}.", items_words(g))
}

/// How the items sit in their cells, in words.
fn items_words(g: &Grid) -> String {
    let fills = |a: Option<AlignItems>| matches!(a, None | Some(AlignItems::Stretch));
    if fills(g.justify_items) && fills(g.align_items) {
        return "Items fill their cells".into();
    }
    let across = match g.justify_items {
        None | Some(AlignItems::Stretch) => "fill the width",
        Some(AlignItems::Center) => "centred across",
        Some(AlignItems::End) => "at the right",
        Some(AlignItems::Start | AlignItems::Baseline) => "at the left",
    };
    let down = match g.align_items {
        None | Some(AlignItems::Stretch) => "fill the height",
        Some(AlignItems::Center) => "centred down",
        Some(AlignItems::End) => "at the bottom",
        Some(AlignItems::Start) => "at the top",
        Some(AlignItems::Baseline) => "on a shared text baseline",
    };
    format!("Items {across} and {down} of their cells")
}

/// Where the tracks sit in the frame, in words, beside *Tracks in the frame*: an
/// axis an `fr` track fills says so rather than naming an alignment it ignores.
fn content_words(x: AlignContent, y: AlignContent, dead_x: bool, dead_y: bool) -> String {
    let word = |c: AlignContent, ends: [&'static str; 2], dead: bool, fills: &'static str| {
        if dead {
            return fills;
        }
        match c {
            AlignContent::Start => ends[0],
            AlignContent::Center => "centred",
            AlignContent::End => ends[1],
            AlignContent::SpaceBetween => "spread to the edges",
            AlignContent::SpaceAround => "spread around",
            AlignContent::SpaceEvenly => "spread evenly",
            AlignContent::Stretch => "stretched",
        }
    };
    format!(
        "Columns {}; rows {}.",
        word(
            x,
            ["at the left", "at the right"],
            dead_x,
            "fill the width (fr)"
        ),
        word(
            y,
            ["at the top", "at the bottom"],
            dead_y,
            "fill the height (fr)"
        )
    )
}

/// Why content alignment can do nothing on an axis, or on both.
fn dead_words(x: bool, y: bool) -> Option<&'static str> {
    match (x, y) {
        (true, true) => Some(
            "Tracks in the frame: an fr column and an fr row take all the free space, so \
             there is nothing to move",
        ),
        (true, false) => Some("Left to right does nothing: an fr column takes the free width"),
        (false, true) => Some("Top to bottom does nothing: an fr row takes the free height"),
        (false, false) => None,
    }
}

/// A toggle whose face is a word, for the *Cell* row: `ui::field_button_drawn`
/// with the word painted at the segment labels' size.
fn word_toggle(
    ui: &mut egui::Ui,
    w: f32,
    word: &str,
    on: bool,
    mixed: bool,
    mark: Option<&OverrideMark>,
) -> (egui::Response, bool) {
    ui::field_button_drawn(
        ui,
        egui::vec2(w, ui::CONTROL_H),
        ui::FieldButton::on_if(on),
        mark.map(OverrideMark::field),
        |p, r, ink| match mixed {
            true => ui::segment_mixed(p, r),
            false => {
                p.text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    word,
                    egui::FontId::proportional(ui::SEGMENT_LABEL_PT),
                    ink,
                );
            }
        },
    )
}

/// The track picked on the map, whose fields show under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Picked {
    rows: bool,
    entry: usize,
}

fn picked_key(subjects: &[NodeId]) -> egui::Id {
    egui::Id::unique(("grid-track-picked", subjects.first().copied()))
}

/// Whether the map is painting areas, kept per first subject.
pub(super) fn painting_key(subjects: &[NodeId]) -> egui::Id {
    egui::Id::unique(("grid-painting", subjects.first().copied()))
}

impl MastikApp {
    /// The map under its eyebrow and *Paint areas*, its readout, the counts, and
    /// the picked track's fields. `grids` are the subjects' layouts, the first
    /// drawn.
    pub(super) fn track_map_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        grids: &[Grid],
        full: f32,
    ) {
        let g = grids[0].clone();
        let tracks_agree = grids
            .iter()
            .all(|o| o.columns == g.columns && o.rows == g.rows);
        let areas_agree = tracks_agree && grids.iter().all(|o| o.areas == g.areas);
        // Laid as the canvas draws it while a gesture previews it, so an edge
        // drag's tracks and line follow the pointer; else as committed, at the
        // share a stretched group gives it.
        let laid = match self.session.has_gesture_preview() {
            true => {
                let (doc, res, ov) = self.session.render_inputs();
                ov.laid_grid(doc, res, subjects[0])
            }
            false => mastik_core::build::drop_grid(
                &self.session.doc,
                &self.session.resolved,
                subjects[0],
            ),
        };
        let cols = axis(&g.columns, laid.as_ref().map(|l| &l.columns), 0);
        let rows = axis(&g.rows, laid.as_ref().map(|l| &l.rows), 0);
        let too_many = cols.sizes.len() > MAP_MAX || rows.sizes.len() > MAP_MAX;
        let ctx = ui.ctx().clone();
        let paint_key = painting_key(subjects);
        let can_paint = areas_agree && cols.explicit > 0 && rows.explicit > 0 && !too_many;
        let painting = can_paint && ctx.data(|d| d.get_temp::<bool>(paint_key)).unwrap_or(false);

        // The picked track, held to a list that still has it.
        let list_of = |rows: bool| if rows { &g.rows } else { &g.columns };
        let pick_key = picked_key(subjects);
        let picked = ctx
            .data(|d| d.get_temp::<Picked>(pick_key))
            .filter(|p| p.entry < list_of(p.rows).len())
            .or_else(|| {
                [false, true]
                    .into_iter()
                    .find(|r| !list_of(*r).is_empty())
                    .map(|rows| Picked { rows, entry: 0 })
            });
        let act_tip = if !areas_agree {
            "These grids have different areas — edit them under As CSS"
        } else if cols.explicit == 0 || rows.explicit == 0 {
            "Areas are drawn on the tracks — add a column and a row"
        } else if too_many {
            "Too many tracks to draw — edit the areas under As CSS"
        } else if painting {
            "Stop painting areas (Escape)"
        } else {
            "Paint areas on the map — drag across cells to make one"
        };
        let act_word = if painting { "Done" } else { "Paint areas" };
        let areas_mark = self.grid_mark(
            subjects,
            |g| g.areas.clone(),
            |g, v| g.areas = v,
            |v| areas_css(v, 0, 0),
        );
        let (act, ()) = ui::labelled_act(ui, "Tracks", act_word, can_paint, act_tip, |ui| {
            // --- the map ---------------------------------------------------------------
            let size = egui::vec2(full, MAP_H);
            let grid_size = size - MAP_EDGE - egui::Vec2::splat(ui::MAP_INSET);
            let col_tracks = tracks_of(&cols, grid_size.x);
            let row_tracks = tracks_of(&rows, grid_size.y);
            let col_ranges = entry_ranges(&g.columns, cols.explicit);
            let row_ranges = entry_ranges(&g.rows, rows.explicit);
            // A carried chip shows at its landing.
            let anchor = subjects.first().copied();
            let carried = self
                .in_flight
                .track_drag
                .as_ref()
                .filter(|d| d.anchor == anchor)
                .map(|d| (d.rows, d.from, d.to));
            let chips_of = |on_rows: bool, axis: &Axis, ranges: &[Range<usize>]| -> Vec<MapChip> {
                let list = list_of(on_rows);
                let name = if on_rows { "Row" } else { "Column" };
                let mut out: Vec<MapChip> = list
                    .iter()
                    .zip(ranges)
                    .enumerate()
                    .map(|(i, (t, r))| {
                        let lit = picked
                            == Some(Picked {
                                rows: on_rows,
                                entry: i,
                            })
                            || carried.is_some_and(|(cr, _, to)| cr == on_rows && to == i);
                        MapChip {
                            tracks: r.clone(),
                            word: chip_word(t, r.len()),
                            tip: format!(
                                "{name} {} · {} — {}\nClick to edit it, drag to move it",
                                i + 1,
                                tracks_css(std::slice::from_ref(t)),
                                Kind::of(t).describe()
                            ),
                            share: shares(t),
                            faint: false,
                            lit,
                            live: tracks_agree,
                            edge: px_pair(list, i).map(|_| {
                                format!(
                                    "Drag to move the line between {}s {} and {} — one grows as \
                                     the other shrinks",
                                    name.to_lowercase(),
                                    i + 1,
                                    i + 2
                                )
                            }),
                        }
                    })
                    .collect();
                let made = ranges.last().map_or(0, |r| r.end);
                for i in made..axis.sizes.len() {
                    let (word, tip) = match axis.none {
                        true => (
                            "none",
                            format!("No {}s — click to add one", name.to_lowercase()),
                        ),
                        false => (
                            "auto",
                            format!(
                                "{name} {} · made for children past the template — click to add \
                             it to the template",
                                i + 1
                            ),
                        ),
                    };
                    out.push(MapChip {
                        tracks: i..i + 1,
                        word: word.into(),
                        tip,
                        share: false,
                        faint: true,
                        lit: false,
                        live: tracks_agree,
                        edge: None,
                    });
                }
                out
            };
            let col_chips = chips_of(false, &cols, &col_ranges);
            let row_chips = chips_of(true, &rows, &row_ranges);
            let areas: Vec<MapArea> = match areas_agree {
                true => g
                    .areas
                    .iter()
                    .filter(|a| a.is_valid())
                    .map(|a| MapArea {
                        rect: cell_span(
                            &col_tracks,
                            &row_tracks,
                            a.columns.map(i32::from),
                            a.rows.map(i32::from),
                        ),
                        name: a.name.to_string(),
                    })
                    .collect(),
                false => Vec::new(),
            };
            let kids: Vec<MapKid> = laid
                .as_ref()
                .map(|l| {
                    l.areas
                        .iter()
                        .enumerate()
                        // A track the grid adds before the first is not drawn, so
                        // neither is an item starting in one, as on the Item map.
                        .filter(|(_, (_, [c0, _, r0, _]))| *c0 >= 1 && *r0 >= 1)
                        .map(|(n, (id, [c0, c1, r0, r1]))| {
                            let own = self.session.display_node(*id).map(|n| n.item());
                            let x = own.and_then(|i| i.justify_self).or(g.justify_items);
                            let y = own.and_then(|i| i.align_self).or(g.align_items);
                            let area = cell_span(&col_tracks, &row_tracks, [*c0, *c1], [*r0, *r1]);
                            MapKid {
                                rect: kid_in(area, x, y),
                                label: (n + 1).to_string(),
                                lit: true,
                                auto_placed: false,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let tip = match (painting, too_many) {
                (true, _) => {
                    "Drag across cells to make an area · double-click one to rename it, or clear \
                 its name to remove it"
                        .to_owned()
                }
                (false, true) => "Too many tracks to draw them all — edit them under As CSS".into(),
                (false, false) => format!(
                    "grid-template-columns: {}\ngrid-template-rows: {}",
                    tracks_css(&g.columns),
                    tracks_css(&g.rows)
                ),
            };
            let (col_chips, row_chips, kids) = match too_many {
                true => (Vec::new(), Vec::new(), Vec::new()),
                false => (col_chips, row_chips, kids),
            };
            let (col_tracks_drawn, row_tracks_drawn) = match too_many {
                true => (Vec::new(), Vec::new()),
                false => (col_tracks.clone(), row_tracks.clone()),
            };
            let out = ui::track_map(
                ui,
                ui::TrackMap {
                    size,
                    edge: MAP_EDGE,
                    columns: &col_tracks_drawn,
                    rows: &row_tracks_drawn,
                    column_chips: &col_chips,
                    row_chips: &row_chips,
                    areas: &areas,
                    painting,
                    kids: &kids,
                    faded: !tracks_agree,
                    drags: painting,
                    tip: &tip,
                    mark: areas_mark.as_ref().map(OverrideMark::field),
                },
            );
            self.reset_marked(out.reset, &areas_mark);
            if too_many {
                ui.painter_at(out.grid).text(
                    out.grid.center(),
                    egui::Align2::CENTER_CENTER,
                    "Too many tracks to draw",
                    egui::FontId::proportional(ui::SMALL_PT),
                    theme::text::faint(),
                );
            }

            // --- the chips: pick, carry, make explicit -------------------------------------
            for (on_rows, chips, resps, ranges, edges, drawn) in [
                (
                    false,
                    &col_chips,
                    &out.column_chips,
                    &col_ranges,
                    &out.column_edges,
                    &col_tracks,
                ),
                (
                    true,
                    &row_chips,
                    &out.row_chips,
                    &row_ranges,
                    &out.row_edges,
                    &row_tracks,
                ),
            ] {
                let list = list_of(on_rows).clone();
                let n = list.len();
                for (i, edge) in edges.iter().enumerate() {
                    if let Some(edge) = edge {
                        self.drag_track_edge(subjects, on_rows, i, edge, ranges, drawn);
                    }
                }
                for (i, (chip, resp)) in chips.iter().zip(resps).enumerate() {
                    if i >= n {
                        // An implicit track, or none: into the template, with those
                        // before it.
                        if resp.clicked() {
                            // The chips hold one per entry, then one per implicit
                            // track: chip `i` is the `i - n + 1`th implicit track.
                            let more = i + 1 - n;
                            let add = match chip.word.as_str() {
                                "none" => Track::Size(TrackSize::Breadth(TrackBreadth::Fr(1.0))),
                                _ => Track::Size(TrackSize::Breadth(TrackBreadth::Auto)),
                            };
                            let mut l = list.clone();
                            l.extend(std::iter::repeat_n(add, more));
                            let tx = self.list_tx(ui.ctx(), subjects, on_rows, &list, &l);
                            self.name_add_step(on_rows);
                            if self.commit_edit(tx) {
                                ctx.data_mut(|d| {
                                    d.insert_temp(
                                        pick_key,
                                        Picked {
                                            rows: on_rows,
                                            entry: n,
                                        },
                                    )
                                });
                            }
                        }
                        continue;
                    }
                    if resp.clicked() {
                        ctx.data_mut(|d| {
                            d.insert_temp(
                                pick_key,
                                Picked {
                                    rows: on_rows,
                                    entry: i,
                                },
                            )
                        });
                    }
                    if resp.drag_started() && n > 1 {
                        self.in_flight.track_drag = Some(paint::TrackDrag {
                            anchor,
                            rows: on_rows,
                            from: i,
                            to: i,
                            slots: paint::Slots::default(),
                        });
                    }
                }
                // The carried chip lands where the pointer has passed the middle of
                // the chips before it, measured on the chips' own rects.
                let ours = |d: &&mut paint::TrackDrag| d.anchor == anchor && d.rows == on_rows;
                if let Some(d) = self.in_flight.track_drag.as_mut().filter(ours) {
                    let mut slots = paint::Slots::default();
                    for r in resps.iter().take(n) {
                        let (a, b) = match on_rows {
                            true => (r.rect.top(), r.rect.bottom()),
                            false => (r.rect.left(), r.rect.right()),
                        };
                        slots.push(a, b);
                    }
                    if let Some(p) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                        let v = if on_rows { p.y } else { p.x };
                        d.to = paint::forward_landing(n, d.from, slots.gap(v));
                    }
                    if ui.input(|i| i.pointer.primary_down()) {
                        ui::carry_cursor(ui.ctx());
                    } else if let Some(d) = self.in_flight.track_drag.take()
                        && d.to != d.from
                    {
                        let moved = paint::reordered(&list, d.from, d.to);
                        let tx = self.grid_tx(subjects, |g| with_list(g, on_rows, &moved));
                        self.name_tracks_step(on_rows);
                        if self.commit_edit(tx) {
                            ctx.data_mut(|data| {
                                data.insert_temp(
                                    pick_key,
                                    Picked {
                                        rows: on_rows,
                                        entry: d.to,
                                    },
                                )
                            });
                        }
                    }
                }
            }

            // --- painting areas ----------------------------------------------------------
            if painting {
                let explicit_cols = &col_tracks[..cols.explicit.min(col_tracks.len())];
                let explicit_rows = &row_tracks[..rows.explicit.min(row_tracks.len())];
                let cells = Cells {
                    grid: out.grid,
                    columns: explicit_cols.to_vec(),
                    rows: explicit_rows.to_vec(),
                };
                // The areas line's key and text, so a refusal shows under it.
                let key = areas_key(subjects);
                let (c, r) = map_tracks(&g);
                let shown = areas_css(&g.areas, c, r);
                self.paint_areas(ui, subjects, &g, &cells, &out.resp, key, &shown);
            }

            // --- the readout -------------------------------------------------------------
            let sentence = match tracks_agree {
                true => readout(&g, cols.explicit, rows.explicit),
                false => format!(
                    "These grids have different tracks. Drawn: {}, 1 of {}.",
                    crate::private::layer(&self.session.doc, subjects[0]),
                    subjects.len()
                ),
            };
            readout_line(ui, full, READOUT_H, &sentence);

            // --- the counts --------------------------------------------------------------
            let gap = ui::CARD_COL_GAP;
            let side = ui::CONTROL_H;
            let half = (full - gap) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for on_rows in [false, true] {
                    self.count_field(ui, subjects, grids, on_rows, half, tracks_agree);
                }
            });

            // --- the picked track's fields -----------------------------------------------
            match (tracks_agree, picked) {
                (true, Some(p)) => {
                    let list = list_of(p.rows).clone();
                    let laid = match p.rows {
                        true => row_ranges.get(p.entry),
                        false => col_ranges.get(p.entry),
                    };
                    let laid = laid.cloned().unwrap_or_else(|| {
                        track_count(&list[..p.entry])..track_count(&list[..=p.entry])
                    });
                    self.track_row(ui, subjects, p.rows, &list, p.entry, laid);
                }
                (true, None) => {
                    ui.allocate_ui(egui::vec2(full, side), |ui| {
                        ui::selection_note(ui, "No tracks yet — scrub or type Cols or Rows");
                    });
                }
                (false, _) => {
                    ui.allocate_ui(egui::vec2(full, side), |ui| {
                        ui::selection_note(
                            ui,
                            "These grids have different tracks — edit them under As CSS",
                        );
                    });
                }
            }
        });
        if act.clicked() && can_paint {
            ctx.data_mut(|d| d.insert_temp(paint_key, !painting));
        }
        if painting && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.data_mut(|d| d.insert_temp(paint_key, false));
        }
    }

    /// The edge after entry `i` of a track list dragged: the two px tracks either
    /// side of it trade size as the pointer moves, at the map's own scale so the
    /// line stays under it, previewed through the valve and one undo step.
    ///
    /// ⚠️ The pair and the scale are read when the drag starts, from the
    /// **committed** grid: the card's grids carry the valve's preview, and a drag
    /// measured from those would add itself again every frame. They are held in
    /// `InFlight::track_edge` for this edge only, which a release drops however it
    /// was seen.
    fn drag_track_edge(
        &mut self,
        subjects: &[NodeId],
        rows: bool,
        i: usize,
        edge: &egui::Response,
        ranges: &[Range<usize>],
        drawn: &[MapTrack],
    ) {
        if !(edge.dragged() || edge.drag_stopped()) {
            return;
        }
        let at = (subjects[0], rows, i);
        let held = self.in_flight.track_edge.filter(|h| h.edge == at);
        let Some((pair, scale)) = held.map(|h| (h.start, h.scale)).or_else(|| {
            let doc = self.session.doc.get(subjects[0])?;
            let Some(Display::Grid(g)) = doc.display() else {
                return None;
            };
            let pair = px_pair(with_rows(g, rows), i)?;
            let first = drawn.get(ranges.get(i)?.start)?;
            let second = drawn.get(ranges.get(i + 1)?.start)?;
            let span = f64::from(second.end - first.start - DRAWN_GAP).max(1.0);
            Some((pair, (pair.0 + pair.1) / span))
        }) else {
            return;
        };
        // The release frame has no press origin: it commits the last pair dragged.
        let (a, b) = match edge.dragged() {
            true => {
                let moved = edge
                    .ctx
                    .input(|p| Some(p.pointer.interact_pos()? - p.pointer.press_origin()?))
                    .unwrap_or_default();
                let along = f64::from(if rows { moved.y } else { moved.x });
                let now = moved_edge(pair, along * scale);
                self.in_flight.track_edge = Some(crate::app::EdgeDrag {
                    edge: at,
                    start: pair,
                    scale,
                    now,
                });
                now
            }
            false => {
                self.in_flight.track_edge = None;
                held.map_or(pair, |h| h.now)
            }
        };
        let px = |v| Track::Size(TrackSize::Breadth(TrackBreadth::Px(v)));
        let tx = self.grid_tx(subjects, |g| {
            let list = if rows { &mut g.rows } else { &mut g.columns };
            if px_pair(list, i).is_some() {
                list[i] = px(a);
                list[i + 1] = px(b);
            }
        });
        self.named_valve(tracks_label(rows), tracks_glyph(rows), edge, tx);
    }

    /// One list's track count as a scrubbable field, *Cols* or *Rows*: more copies
    /// the last size, fewer drops tracks from the end (the areas over them
    /// shrinking). Off for a list that repeats to fit or a selection that
    /// disagrees. The list's override mark is on the field.
    fn count_field(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        grids: &[Grid],
        rows: bool,
        w: f32,
        agree: bool,
    ) {
        let get = |g: &Grid| -> Vec<Track> { with_rows(g, rows).to_vec() };
        let list = get(&grids[0]);
        let mark = self.grid_mark(
            subjects,
            get,
            |g, l| with_list(g, rows, &l),
            |l| tracks_css(l),
        );
        let fits = grids.iter().any(|g| repeats_to_fit(&get(g)));
        let n = track_count(&list);
        // Past the field's range a click in and out would clamp the count and
        // cut the list, so a longer list is edited under As CSS.
        let over = n > COUNT_MAX;
        let live = agree && !fits && !over;
        let mut v = n as f64;
        let word = match (agree, fits) {
            (false, _) => Some(ui::MIXED_WORD),
            (true, true) => Some("fit"),
            (true, false) => None,
        };
        let (resp, reset) = ui::disable_unless(ui, live, |ui| {
            ui::value_field_marked(
                ui,
                egui::vec2(w, ui::CONTROL_H),
                Prefix::Label(if rows { "Rows" } else { "Cols" }),
                mark.as_ref().map(OverrideMark::field),
                &mut v,
                Scrub::whole(0.1).range(0.0..=COUNT_MAX as f64),
                |d| match word {
                    Some(w) => d.custom_formatter(move |_, _| w.into()),
                    None => d.custom_formatter(ui::number(0)),
                },
            )
        })
        .inner;
        let resp = match (agree, fits) {
            (false, _) => resp.on_disabled_hover_text(
                "These grids have different tracks — edit them under As CSS",
            ),
            (true, true) => resp.on_disabled_hover_text(
                "This list repeats to fit — type any other tracks under As CSS",
            ),
            (true, false) if over => resp.on_disabled_hover_text(format!(
                "More than {COUNT_MAX} tracks — edit them under As CSS"
            )),
            (true, false) => resp.on_hover_text(if rows {
                "Row tracks — more copies the last, fewer drops them from the end"
            } else {
                "Column tracks — more copies the last, fewer drops them from the end"
            }),
        };
        self.reset_marked(reset, &mark);
        let to = v.round().clamp(0.0, COUNT_MAX as f64) as usize;
        // From each grid's committed list and areas, not the card's preview: a
        // scrub down and back up gives back the areas the way down cut.
        let tx = match live && edited(&resp, to != n) {
            true => self.grid_tx(subjects, |g| {
                let was = with_rows(g, rows).to_vec();
                let old = track_count(&was);
                with_list(g, rows, &resized(&was, to));
                if to < old {
                    g.areas = areas_without_tracks(&g.areas, rows, to, old);
                }
            }),
            false => Transaction(Vec::new()),
        };
        self.named_valve(tracks_label(rows), tracks_glyph(rows), &resp, tx);
    }

    /// Name the next step after a track added to the list `rows` names.
    fn name_add_step(&mut self, rows: bool) {
        self.session.name_step(
            if rows {
                "Add row track"
            } else {
                "Add column track"
            },
            icon::PLUS,
        );
    }

    /// *In each cell* with its toggles, then *Tracks in the frame* with the
    /// *Columns* and *Rows* spreads: each picture under its eyebrow with its words
    /// beside it, and why content alignment does nothing where an `fr` track takes
    /// the space.
    pub(super) fn grid_align_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        grids: &[Grid],
        full: f32,
    ) {
        let g = grids[0].clone();
        let gap = ui::CARD_COL_GAP;
        let half = (full - gap) / 2.0;
        let ji = shared(grids, |g| g.justify_items);
        let ai = shared(grids, |g| g.align_items);
        let jc = shared(grids, |g| g.justify_content);
        let ac = shared(grids, |g| g.align_content);
        let dead = |g: &Grid, rows: bool| {
            let list = if rows { &g.rows } else { &g.columns };
            list.iter().any(shares)
        };
        let dead_x = grids.iter().all(|g| dead(g, false));
        let dead_y = grids.iter().all(|g| dead(g, true));

        let mark = |app: &Self, rows_axis: bool, items: bool| -> Option<OverrideMark> {
            match (items, rows_axis) {
                (true, false) => app.grid_mark(
                    subjects,
                    |g| g.justify_items,
                    |g, v| g.justify_items = v,
                    |v| items_name(*v).to_owned(),
                ),
                (true, true) => app.grid_mark(
                    subjects,
                    |g| g.align_items,
                    |g, v| g.align_items = v,
                    |v| align_items_name(*v).to_owned(),
                ),
                (false, false) => app.grid_mark(
                    subjects,
                    |g| g.justify_content,
                    |g, v| g.justify_content = v,
                    |v| grid_content_name(*v).to_owned(),
                ),
                (false, true) => app.grid_mark(
                    subjects,
                    |g| g.align_content,
                    |g, v| g.align_content = v,
                    |v| grid_content_name(*v).to_owned(),
                ),
            }
        };
        let ji_mark = mark(self, false, true);
        let ai_mark = mark(self, true, true);
        let jc_mark = mark(self, false, false);
        let ac_mark = mark(self, true, false);
        // Each mark on the one control that shows its value.
        let on_dots_items =
            |v: Option<Option<AlignItems>>| v.is_some_and(|v| item_place(v).is_some());
        let on_dots_content =
            |v: Option<AlignContent>| v.is_some_and(|v| content_place(v).is_some());
        // A held `justify-items: baseline`, which no control offers, is drawn
        // as start on the picture and keeps its mark there.
        let held = ji == Some(Some(AlignItems::Baseline));
        let items_mark = OverrideMark::and_in(
            &self.session.doc,
            ji_mark.clone().filter(|_| on_dots_items(ji) || held),
            ai_mark.clone().filter(|_| on_dots_items(ai)),
        );
        let content_mark = OverrideMark::and_in(
            &self.session.doc,
            jc_mark.clone().filter(|_| on_dots_content(jc) && !dead_x),
            ac_mark.clone().filter(|_| on_dots_content(ac) && !dead_y),
        );

        let pad = egui::vec2(half, PAD_H);
        let well = egui::Rect::from_min_size(egui::Pos2::ZERO, pad);
        let items_tips: [String; 9] =
            std::array::from_fn(|i| dot_tip(["justify-items", "align-items"], i % 3, i / 3));
        let content_tips: [String; 9] =
            std::array::from_fn(|i| dot_tip(["justify-content", "align-content"], i % 3, i / 3));
        let mut picked_items = None;
        let mut picked_content = None;
        let mut resets = (false, false);
        // Each picture under its eyebrow, its words beside it: the Item card's
        // *In its cell*.
        ui::labelled(ui, "In each cell", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                {
                    let cell = well.shrink(9.0);
                    let kid = kid_in(cell, g.justify_items, g.align_items);
                    let out = ui::flow_well(
                        ui,
                        ui::FlowWell {
                            size: pad,
                            kids: &[kid],
                            ghosts: &[cell],
                            faded: ji.is_none() || ai.is_none(),
                            dots: dots(ji.map(item_place), ai.map(item_place)),
                            dot_tips: &items_tips,
                            dot_inset: 3.0,
                            screen: None,
                            bands: &[],
                            mark: items_mark.as_ref().map(OverrideMark::field),
                            tip: &format!(
                                "justify-items: {}; align-items: {}",
                                css_items(g.justify_items),
                                css_items(g.align_items)
                            ),
                        },
                    );
                    resets.0 = out.reset;
                    picked_items = out.picked.or_else(|| {
                        arrowed(ui, &out.resp, &dots(ji.map(item_place), ai.map(item_place)))
                    });
                }
                let words = match (ji, ai) {
                    (Some(_), Some(_)) => format!("{}.", items_words(&g)),
                    _ => "These grids place their items differently.".to_owned(),
                };
                readout_line(ui, half, PAD_H, &words);
            });
        });
        self.reset_marked(resets.0, &items_mark);
        if let Some(i) = picked_items {
            self.place_items(subjects, grids, i % 3, i / 3);
        }

        // --- the cell: normal, fill width, fill height, baseline ----------------------
        let w4 = (full - gap * 3.0) / 4.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let normal = ji == Some(None) && ai == Some(None);
            let normal_mixed = !normal
                && (ji.is_none() || ai.is_none())
                && grids
                    .iter()
                    .any(|g| g.justify_items.is_none() && g.align_items.is_none());
            let normal_mark = OverrideMark::and_in(
                &self.session.doc,
                ji_mark.clone().filter(|_| ji == Some(None)),
                ai_mark.clone().filter(|_| ai == Some(None)),
            );
            let (resp, reset) =
                word_toggle(ui, w4, "Normal", normal, normal_mixed, normal_mark.as_ref());
            self.reset_marked(reset, &normal_mark);
            let resp = match normal_mark {
                Some(_) => resp,
                None => resp.on_hover_text(
                    "Normal — CSS's unset value: a box fills its cell and a shape sits at its \
                     start (justify-items and align-items: normal)",
                ),
            };
            if !reset && resp.clicked() {
                let to = if normal {
                    Some(AlignItems::Start)
                } else {
                    None
                };
                let tx = self.grid_tx(subjects, |g| {
                    g.justify_items = to;
                    g.align_items = to;
                });
                self.session
                    .name_step("Alignment", icon::ALIGN_CENTER_HORIZONTAL);
                self.commit_edit(tx);
            }
            for (word, across, value, tip) in [
                (
                    "Fill width",
                    true,
                    AlignItems::Stretch,
                    "Fill width — every item stretches across its cell (justify-items: stretch)",
                ),
                (
                    "Fill height",
                    false,
                    AlignItems::Stretch,
                    "Fill height — every item stretches down its cell (align-items: stretch)",
                ),
                (
                    "Baseline",
                    false,
                    AlignItems::Baseline,
                    "Baseline — items in a row line up on their first text baselines \
                     (align-items: baseline)",
                ),
            ] {
                let shown = if across { ji } else { ai };
                let own = |g: &Grid| {
                    if across {
                        g.justify_items
                    } else {
                        g.align_items
                    }
                };
                let on = shown == Some(Some(value));
                let mixed = shown.is_none() && grids.iter().any(|g| own(g) == Some(value));
                let m = if across { &ji_mark } else { &ai_mark };
                let m = m.clone().filter(|_| on);
                let (resp, reset) = word_toggle(ui, w4, word, on, mixed, m.as_ref());
                self.reset_marked(reset, &m);
                let resp = match m {
                    Some(_) => resp,
                    None => resp.on_hover_text(tip),
                };
                if !reset && resp.clicked() {
                    let to = Some(if on { AlignItems::Start } else { value });
                    let tx = self.grid_tx(subjects, |g| {
                        if across {
                            g.justify_items = to;
                        } else {
                            g.align_items = to;
                        }
                    });
                    match across {
                        true => self.session.name_step("Justify items", icon::ALIGN_LEFT),
                        false => self.session.name_step("Align items", icon::ALIGN_TOP),
                    }
                    self.commit_edit(tx);
                }
            }
        });

        // --- tracks in the frame --------------------------------------------------------
        ui::labelled(ui, "Tracks in the frame", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                {
                    let area = well.shrink(6.0);
                    let xs =
                        content_axis(g.justify_content, dead(&g, false), area.width(), 18.0, 3.0);
                    let ys =
                        content_axis(g.align_content, dead(&g, true), area.height(), 14.0, 3.0);
                    let kids: Vec<egui::Rect> = ys
                        .iter()
                        .flat_map(|(y, h)| {
                            xs.iter().map(move |(x, w)| {
                                egui::Rect::from_min_size(
                                    area.min + egui::vec2(*x, *y),
                                    egui::vec2(*w, *h),
                                )
                            })
                        })
                        .collect();
                    let x = jc.map(|c| content_place(c).filter(|_| !dead_x));
                    let y = ac.map(|c| content_place(c).filter(|_| !dead_y));
                    let out = ui::flow_well(
                        ui,
                        ui::FlowWell {
                            size: pad,
                            kids: &kids,
                            ghosts: &[],
                            faded: jc.is_none() || ac.is_none() || dead_x && dead_y,
                            dots: dots(x, y),
                            dot_tips: &content_tips,
                            dot_inset: 3.0,
                            screen: None,
                            bands: &[],
                            mark: content_mark.as_ref().map(OverrideMark::field),
                            tip: &format!(
                                "justify-content: {}; align-content: {}",
                                css_content(g.justify_content, dead(&g, false)),
                                css_content(g.align_content, dead(&g, true))
                            ),
                        },
                    );
                    resets.1 = out.reset;
                    picked_content = out.picked.or_else(|| arrowed(ui, &out.resp, &dots(x, y)));
                }
                let words = match (jc, ac) {
                    (Some(x), Some(y)) => content_words(x, y, dead_x, dead_y),
                    _ => "These grids place their tracks differently.".to_owned(),
                };
                readout_line(ui, half, PAD_H, &words);
            });
        });
        self.reset_marked(resets.1, &content_mark);
        if let Some(i) = picked_content {
            self.place_tracks(subjects, i % 3, i / 3);
        }

        // --- columns and rows: the tracks' spreads -------------------------------------
        for (rows_axis, label, value, dead_axis, m) in [
            (false, "Columns", jc, dead_x, jc_mark),
            (true, "Rows", ac, dead_y, ac_mark),
        ] {
            let spread = value.map(|c| SPREADS.iter().position(|s| *s == c).unwrap_or(0));
            let m = m.filter(|_| value.is_some_and(|c| content_place(c).is_none()) || dead_axis);
            let live = !dead_axis || m.is_some();
            let why = match rows_axis {
                true => "An fr row takes the free height — there is nothing to spread",
                false => "An fr column takes the free width — there is nothing to spread",
            };
            let orient = match rows_axis {
                true => Orient::default(),
                false => ACROSS,
            };
            let (pick, reset) = ui::labelled(ui, label, |ui| {
                ui::segmented_marked(
                    ui,
                    full,
                    ui::SEGMENT_CELL_H,
                    SPREADS.len(),
                    match (live, spread) {
                        (true, Some(s)) => s,
                        _ => SPREADS.len(),
                    },
                    |_| live,
                    |i| if dead_axis { why } else { SPREAD_TIPS[i] },
                    m.as_ref().map(OverrideMark::field),
                    |p, i, r, on| match spread {
                        None if live && i == 0 => ui::segment_mixed(p, r),
                        _ => {
                            let gl = Glyph::Content(SPREADS[i]);
                            let ink = ui::segment_ink_live(on, live);
                            paint_glyph(p, r.center(), GLYPH_PT, gl, orient, ink);
                        }
                    },
                )
            });
            self.reset_marked(reset, &m);
            if let Some(i) = pick.filter(|_| !dead_axis) {
                // Packed keeps a packed alignment where a grid has one.
                let tx = self.grid_tx(subjects, |g| {
                    let c = if rows_axis {
                        &mut g.align_content
                    } else {
                        &mut g.justify_content
                    };
                    if i > 0 || content_place(*c).is_none() {
                        *c = SPREADS[i];
                    }
                });
                match rows_axis {
                    true => self.session.name_step("Align content", icon::ALIGN_TOP),
                    false => self.session.name_step("Justify content", icon::ALIGN_LEFT),
                }
                self.commit_edit(tx);
            }
        }
        if let Some(why) = dead_words(dead_x, dead_y) {
            ui::note_line(ui, icon::WARNING, color::warn(), why, None);
        }
    }

    /// An *In each cell* dot picked: both item alignments to its places. One step,
    /// named for what it changes.
    fn place_items(&mut self, subjects: &[NodeId], grids: &[Grid], c: usize, r: usize) {
        let (x, y) = (Some(PLACE_A[c]), Some(PLACE_A[r]));
        let x_moves = grids.iter().any(|g| g.justify_items != x);
        let y_moves = grids.iter().any(|g| g.align_items != y);
        let tx = self.grid_tx(subjects, |g| {
            g.justify_items = x;
            g.align_items = y;
        });
        let (name, glyph) = match (x_moves, y_moves) {
            (true, true) => ("Alignment", icon::ALIGN_CENTER_HORIZONTAL),
            (true, false) => ("Justify items", icon::ALIGN_LEFT),
            _ => ("Align items", icon::ALIGN_TOP),
        };
        self.session.name_step(name, glyph);
        self.commit_edit(tx);
    }

    /// A *Tracks in the frame* dot picked: both content alignments to its places,
    /// leaving an axis an `fr` track fills as it is.
    fn place_tracks(&mut self, subjects: &[NodeId], c: usize, r: usize) {
        let doc = &self.session.doc;
        let grids: Vec<Grid> = subjects
            .iter()
            .filter_map(|id| match doc.get(*id).and_then(|n| n.display()) {
                Some(Display::Grid(g)) => Some(g.clone()),
                _ => None,
            })
            .collect();
        let live =
            |g: &Grid, rows: bool| !(if rows { &g.rows } else { &g.columns }).iter().any(shares);
        let x_moves = grids
            .iter()
            .any(|g| live(g, false) && g.justify_content != PLACE_C[c]);
        let y_moves = grids
            .iter()
            .any(|g| live(g, true) && g.align_content != PLACE_C[r]);
        if !x_moves && !y_moves {
            return;
        }
        let tx = self.grid_tx(subjects, |g| {
            if live(g, false) {
                g.justify_content = PLACE_C[c];
            }
            if live(g, true) {
                g.align_content = PLACE_C[r];
            }
        });
        let (name, glyph) = match (x_moves, y_moves) {
            (true, true) => ("Alignment", icon::ALIGN_CENTER_HORIZONTAL),
            (true, false) => ("Justify content", icon::ALIGN_LEFT),
            _ => ("Align content", icon::ALIGN_TOP),
        };
        self.session.name_step(name, glyph);
        self.commit_edit(tx);
    }

    /// The Item card's picture of the parent grid: its tracks numbered on the
    /// edges, the siblings in grey where they sit and the selection lit; a drag
    /// across the cells places a single item there, and one past the last track
    /// makes it a track of its own. Then a sentence on where it is.
    pub(super) fn item_map_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        items: &[LayoutItem],
        parent_id: NodeId,
        parent: &Grid,
        full: f32,
    ) {
        let laid =
            mastik_core::build::drop_grid(&self.session.doc, &self.session.resolved, parent_id);
        let cols = axis(&parent.columns, laid.as_ref().map(|l| &l.columns), 1);
        let rows = axis(&parent.rows, laid.as_ref().map(|l| &l.rows), 1);
        let size = egui::vec2(full, ITEM_MAP_H);
        let grid_size = size - ITEM_MAP_EDGE - egui::Vec2::splat(ui::MAP_INSET);
        let col_tracks = tracks_of(&cols, grid_size.x);
        let row_tracks = tracks_of(&rows, grid_size.y);
        let numbers = |tracks: &[MapTrack], name: &str| -> Vec<MapChip> {
            tracks
                .iter()
                .enumerate()
                .map(|(i, t)| MapChip {
                    tracks: i..i + 1,
                    word: (i + 1).to_string(),
                    tip: match t.implicit {
                        true => format!("{name} {} — made when something is placed in it", i + 1),
                        false => format!("{name} {}", i + 1),
                    },
                    share: false,
                    faint: t.implicit,
                    lit: false,
                    live: false,
                    edge: None,
                })
                .collect()
        };
        let col_chips = numbers(&col_tracks, "Column");
        let row_chips = numbers(&row_tracks, "Row");
        let in_area = items.iter().any(|i| i.grid_area.is_some());
        let doc = &self.session.doc;
        let auto_placed = |doc: &mastik_core::Document, id: NodeId| {
            let item = doc.get(id).map(|n| *n.item()).unwrap_or_default();
            item.grid_area.is_none()
                && item.grid_column == GridLines::default()
                && item.grid_row == GridLines::default()
        };
        let mut lit_area = None;
        let kids: Vec<MapKid> = laid
            .as_ref()
            .map(|l| {
                l.areas
                    .iter()
                    .filter_map(|(id, [c0, c1, r0, r1])| {
                        let lit = subjects.contains(id);
                        if lit && lit_area.is_none() {
                            lit_area = Some((*id, [*c0, *c1, *r0, *r1]));
                        }
                        // A track the grid adds before the first is not drawn, so
                        // neither is an item starting in one.
                        if *c0 < 1 || *r0 < 1 {
                            return None;
                        }
                        let area = cell_span(&col_tracks, &row_tracks, [*c0, *c1], [*r0, *r1]);
                        Some(MapKid {
                            rect: area.shrink(1.0),
                            label: String::new(),
                            lit,
                            auto_placed: auto_placed(doc, *id),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let drags = subjects.len() == 1 && !in_area;
        let tip = match (subjects.len(), in_area) {
            (1, false) => "Drag across the cells to place it there",
            (_, true) => "Placed by an area — set Grid area to None to place it by dragging",
            _ => "Drag places one item at a time",
        };
        let out = ui::track_map(
            ui,
            ui::TrackMap {
                size,
                edge: ITEM_MAP_EDGE,
                columns: &col_tracks,
                rows: &row_tracks,
                column_chips: &col_chips,
                row_chips: &row_chips,
                areas: &[],
                painting: false,
                kids: &kids,
                faded: false,
                drags,
                tip,
                mark: None,
            },
        );

        // --- a drag places the item ------------------------------------------------
        // The anchor is held in `InFlight`, so Escape mid-drag cancels the
        // placement and only that.
        let at = |p: egui::Pos2| {
            let v = p - out.grid.min;
            (track_at(&col_tracks, v.x), track_at(&row_tracks, v.y))
        };
        let mut placing = None;
        if drags {
            if out.resp.drag_started_by(egui::PointerButton::Primary)
                && let Some(p) = ui.input(|i| i.pointer.press_origin())
            {
                self.in_flight.grid_place = Some((subjects[0], at(p)));
            }
            let anchor = self
                .in_flight
                .grid_place
                .filter(|(n, _)| *n == subjects[0])
                .map(|(_, a)| a);
            if let (Some((ac, ar)), Some(p)) = (anchor, out.resp.interact_pointer_pos()) {
                let (pc, pr) = at(p);
                let c = [ac.min(pc), ac.max(pc)];
                let r = [ar.min(pr), ar.max(pr)];
                placing = Some((c, r));
                let span = cell_span(
                    &col_tracks,
                    &row_tracks,
                    [c[0] as i32 + 1, c[1] as i32 + 2],
                    [r[0] as i32 + 1, r[1] as i32 + 2],
                )
                .translate(out.grid.min.to_vec2());
                ui.painter().rect_stroke(
                    span,
                    3.0,
                    egui::Stroke::new(1.5, color::accent()),
                    egui::StrokeKind::Inside,
                );
                if out.resp.drag_stopped_by(egui::PointerButton::Primary) {
                    self.in_flight.grid_place = None;
                    let lines = |[a, b]: [usize; 2]| GridLines {
                        start: GridPlacement::Line(a as i16 + 1),
                        end: match b - a {
                            0 => GridPlacement::Auto,
                            n => GridPlacement::Span(n as u16 + 1),
                        },
                    };
                    let (gc, gr) = (lines(c), lines(r));
                    let tx = self.item_tx(subjects, |i| {
                        i.grid_column = gc;
                        i.grid_row = gr;
                    });
                    self.session.name_step("Grid placement", icon::GRID_LAYOUT);
                    self.commit_edit(tx);
                    placing = None;
                }
            } else if anchor.is_some() && !ui.input(|i| i.pointer.any_down()) {
                self.in_flight.grid_place = None;
            }
        }

        // --- where it is, in words ----------------------------------------------------
        let name = crate::private::layer(&self.session.doc, subjects[0]);
        let span_words = |c: [usize; 2], r: [usize; 2]| {
            let one = |[a, b]: [usize; 2], word: &str, words: &str| match a == b {
                true => format!("{word} {}", a + 1),
                false => format!("{words} {} to {}", a + 1, b + 1),
            };
            // Into the one track drawn past the laid ones.
            let past = |t: &[usize; 2], axis: &Axis| t[1] + 1 >= axis.sizes.len();
            let makes = if past(&c, &cols) || past(&r, &rows) {
                " — makes a track of its own"
            } else {
                ""
            };
            format!(
                "{}, {}. Spans {} × {}{makes}.",
                one(c, "column", "columns"),
                one(r, "row", "rows"),
                c[1] - c[0] + 1,
                r[1] - r[0] + 1
            )
        };
        let sentence = if let Some((c, r)) = placing {
            format!("{name}: {}", span_words(c, r))
        } else if subjects.len() > 1 {
            format!("{} items. Drawn lit where each sits.", subjects.len())
        } else if let Some(a) = items[0].grid_area.filter(|_| in_area) {
            format!("{name}: in the area \u{201c}{a}\u{201d}.")
        } else {
            match lit_area {
                Some((id, [c0, c1, r0, r1])) => {
                    let to = |a: i32, b: i32| {
                        [(a - 1).max(0) as usize, (b - 2).max(a - 1).max(0) as usize]
                    };
                    let auto = laid
                        .iter()
                        .flat_map(|l| l.areas.iter())
                        .position(|(kid_id, _)| {
                            *kid_id == id && auto_placed(&self.session.doc, id)
                        });
                    let before = |axis: &str| {
                        format!("{name}: in a {axis} the grid adds before {axis} 1, off the map.")
                    };
                    match auto {
                        Some(n) => {
                            format!("{name}: placed automatically, {} in order.", ordinal(n + 1))
                        }
                        None if c0 < 1 => before("column"),
                        None if r0 < 1 => before("row"),
                        None => format!("{name}: {}", span_words(to(c0, c1), to(r0, r1))),
                    }
                }
                None => format!("{name}: not laid out yet."),
            }
        };
        readout_line(ui, full, READOUT_H, &sentence);
    }

    /// *In its cell*: the item's own alignments as dots in a picture of one cell,
    /// `auto` read off the container's items, and a sentence beside it.
    pub(super) fn item_cell_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        items: &[LayoutItem],
        parent: &Grid,
        full: f32,
    ) {
        let gap = ui::CARD_COL_GAP;
        let half = (full - gap) / 2.0;
        let js = shared(items, |i| i.justify_self);
        let als = shared(items, |i| i.align_self);
        let x = js.map(|v| v.or(parent.justify_items));
        let y = als.map(|v| v.or(parent.align_items));
        let mark = |app: &Self, across: bool| {
            app.item_mark(
                subjects,
                move |i| if across { i.justify_self } else { i.align_self },
                move |i, v| {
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
            )
        };
        let on_dots = |v: Option<Option<AlignItems>>| {
            v.flatten().is_some_and(|a| item_place(Some(a)).is_some())
        };
        let m = OverrideMark::and_in(
            &self.session.doc,
            mark(self, true).filter(|_| on_dots(js)),
            mark(self, false).filter(|_| on_dots(als)),
        );
        let tips: [String; 9] =
            std::array::from_fn(|i| dot_tip(["justify-self", "align-self"], i % 3, i / 3));
        let well = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(half, CELL_WELL_H));
        let cell = well.shrink(9.0);
        let states = dots(x.map(item_place), y.map(item_place));
        let mut picked = None;
        let mut reset = false;
        ui::labelled(ui, "In its cell", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let out = ui::flow_well(
                    ui,
                    ui::FlowWell {
                        size: well.size(),
                        kids: &[kid_in(cell, x.flatten(), y.flatten())],
                        ghosts: &[cell],
                        faded: js.is_none() || als.is_none(),
                        dots: states,
                        dot_tips: &tips,
                        dot_inset: 3.0,
                        screen: None,
                        bands: &[],
                        mark: m.as_ref().map(OverrideMark::field),
                        tip: "Where it sits in its own cell",
                    },
                );
                reset = out.reset;
                picked = out.picked.or_else(|| arrowed(ui, &out.resp, &states));
                let words = match (js, als) {
                    (Some(j), Some(a)) => self_words(j, a, parent),
                    _ => "These items sit differently in their cells.".to_owned(),
                };
                readout_line(ui, half, CELL_WELL_H, &words);
            });
        });
        self.reset_marked(reset, &m);
        if let Some(i) = picked {
            let (c, r) = (Some(PLACE_A[i % 3]), Some(PLACE_A[i / 3]));
            let x_moves = items.iter().any(|it| it.justify_self != c);
            let y_moves = items.iter().any(|it| it.align_self != r);
            let tx = self.item_tx(subjects, |it| {
                it.justify_self = c;
                it.align_self = r;
            });
            let (name, glyph) = match (x_moves, y_moves) {
                (true, true) => ("Alignment", icon::ALIGN_CENTER_HORIZONTAL),
                (true, false) => ("Justify self", icon::ALIGN_LEFT),
                _ => ("Align self", icon::ALIGN_TOP),
            };
            self.session.name_step(name, glyph);
            self.commit_edit(tx);
        }
    }
}

/// The geometry of a grid's explicit cells on screen, for painting areas.
pub(super) struct Cells {
    pub grid: egui::Rect,
    pub columns: Vec<MapTrack>,
    pub rows: Vec<MapTrack>,
}

impl Cells {
    pub fn count(&self) -> (usize, usize) {
        (self.columns.len(), self.rows.len())
    }

    /// The screen rectangle over 1-based lines `[c0, c1)` × `[r0, r1)`.
    pub fn span(&self, c: [u16; 2], r: [u16; 2]) -> egui::Rect {
        cell_span(
            &self.columns,
            &self.rows,
            c.map(i32::from),
            r.map(i32::from),
        )
        .translate(self.grid.min.to_vec2())
    }

    /// The 1-based cell under `p`, or the nearest.
    pub fn cell_at(&self, p: egui::Pos2) -> (u16, u16) {
        let v = p - self.grid.min;
        (
            track_at(&self.columns, v.x) as u16 + 1,
            track_at(&self.rows, v.y) as u16 + 1,
        )
    }
}

/// The arrows on a focused picture move its lit dot.
fn arrowed(ui: &egui::Ui, resp: &egui::Response, states: &[WellDot; 9]) -> Option<usize> {
    let arrows = ui::arrow_keys(ui, resp, true, true);
    if !arrows.any() {
        return None;
    }
    let from = states.iter().position(|s| *s == WellDot::Lit).unwrap_or(4);
    let step = |v: usize, d: i8| (v as i8 + d).clamp(0, 2) as usize;
    Some(step(from / 3, arrows.y) * 3 + step(from % 3, arrows.x))
}

fn css_items(a: Option<AlignItems>) -> &'static str {
    match a {
        None => "normal",
        Some(AlignItems::Stretch) => "stretch",
        Some(AlignItems::Start) => "start",
        Some(AlignItems::End) => "end",
        Some(AlignItems::Center) => "center",
        Some(AlignItems::Baseline) => "baseline",
    }
}

fn css_content(c: AlignContent, dead: bool) -> &'static str {
    if dead {
        return "normal (an fr track fills it)";
    }
    match c {
        AlignContent::Stretch => "stretch",
        AlignContent::Start => "start",
        AlignContent::End => "end",
        AlignContent::Center => "center",
        AlignContent::SpaceBetween => "space-between",
        AlignContent::SpaceAround => "space-around",
        AlignContent::SpaceEvenly => "space-evenly",
    }
}

/// An item's place in its cell in words, `auto` named with what it takes from
/// the container: *Right in its cell; centred down, from the container.*
fn self_words(j: Option<AlignItems>, a: Option<AlignItems>, parent: &Grid) -> String {
    let across = |v: Option<AlignItems>| match v {
        None | Some(AlignItems::Stretch) => "fills the width",
        Some(AlignItems::Center) => "centred across",
        Some(AlignItems::End) => "at the right",
        Some(AlignItems::Start | AlignItems::Baseline) => "at the left",
    };
    let down = |v: Option<AlignItems>| match v {
        None | Some(AlignItems::Stretch) => "fills the height",
        Some(AlignItems::Center) => "centred down",
        Some(AlignItems::End) => "at the bottom",
        Some(AlignItems::Start) => "at the top",
        Some(AlignItems::Baseline) => "on the row's baseline",
    };
    let from = |own: Option<AlignItems>| {
        if own.is_none() {
            ", from the container"
        } else {
            ""
        }
    };
    let x = across(j.or(parent.justify_items));
    let y = down(a.or(parent.align_items));
    let mut s = format!("{x}{}; {y}{}.", from(j), from(a));
    if let Some(first) = s.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    s
}

/// *1st*, *2nd*, *3rd*, *4th*…
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    //! Plain backticks throughout: `cargo doc` builds without the `test` cfg.
    use super::*;

    fn tracks(css: &str) -> Vec<Track> {
        parse_tracks(css).unwrap()
    }

    /// Fewer tracks drop them from the end: a trailing repeat that cannot lose
    /// a whole repeat spells its last one out, so the tracks before keep their
    /// sizes.
    /// flip: `resized` popping such a repeat whole → fails at "6".
    #[test]
    fn fewer_tracks_drop_from_the_end_of_a_repeat() {
        let cut = |css: &str, n| resized(&tracks(css), n);
        assert_eq!(
            cut("100px repeat(3, 1fr 2fr)", 6),
            tracks("100px repeat(2, 1fr 2fr) 1fr"),
            "6"
        );
        assert_eq!(
            cut("100px repeat(3, 1fr 2fr)", 5),
            tracks("100px repeat(2, 1fr 2fr)")
        );
        assert_eq!(cut("repeat(2, 1fr 2fr)", 3), tracks("1fr 2fr 1fr"));
        assert_eq!(cut("repeat(2, 1fr)", 1), tracks("repeat(1, 1fr)"));
    }

    /// An edge not moved keeps a fractional pair as it is, and a track dragged
    /// just past zero is stored and read as `0`, never `-0`.
    ///
    /// flip: `moved_edge` rounding an unmoved pair → fails at *"a click keeps
    /// the pair"*; dropping its `+ 0.0` → fails at *"no negative zero"*.
    #[test]
    fn an_edge_click_keeps_its_pair_and_zero_has_no_sign() {
        assert_eq!(
            moved_edge((120.5, 79.5), 0.0),
            (120.5, 79.5),
            "a click keeps the pair"
        );
        let (a, b) = moved_edge((10.0, 90.0), -10.3);
        assert!(a == 0.0 && a.is_sign_positive(), "no negative zero: {a:?}");
        assert_eq!(b, 100.0);
        assert_eq!(num(-0.0), "0");
        assert_eq!(num(12.5), "12.5");
    }

    /// The map's tracks keep their laid proportions inside the room they are
    /// given, never under the least width, and a gap apart.
    ///
    /// flip: `lay` skipping the hold-up of narrow tracks → fails at *"none under
    /// the least"*.
    #[test]
    fn tracks_are_laid_at_their_proportions() {
        let laid = lay(&[100.0, 200.0, 0.0], 220.0);
        assert_eq!(laid.len(), 3);
        assert!((laid[2].1 - 220.0).abs() < 0.5, "fills the room: {laid:?}");
        assert!(
            laid.iter().all(|(a, b)| b - a >= MIN_TRACK - 0.01),
            "none under the least: {laid:?}"
        );
        let (w0, w1) = (laid[0].1 - laid[0].0, laid[1].1 - laid[1].0);
        assert!(
            (w1 / w0 - 2.0).abs() < 0.15,
            "at their proportions: {w0} {w1}"
        );
        assert!(
            (laid[1].0 - laid[0].1 - DRAWN_GAP).abs() < 0.01,
            "a gap apart"
        );
    }

    /// A repeat's chip spans the tracks it makes, and one that repeats to fit
    /// spans what the frame's size lays.
    #[test]
    fn a_repeat_chip_spans_its_tracks() {
        assert_eq!(
            entry_ranges(&tracks("100px repeat(3, 1fr) auto"), 5),
            [0..1, 1..4, 4..5]
        );
        assert_eq!(
            entry_ranges(&tracks("repeat(auto-fill, 44px) 1fr"), 7),
            [0..6, 6..7],
            "six laid by the repeat"
        );
        assert_eq!(
            chip_word(&tracks("repeat(auto-fill, minmax(44px, 1fr))")[0], 4),
            "auto-fill · 44–1fr · 4 now"
        );
    }

    /// An axis with no tracks at all draws one empty track, implicit, so the map
    /// has something to click; implicit tracks after the template are marked.
    ///
    /// flip: `axis` leaving `sizes` empty for none → fails at *"one empty track"*.
    #[test]
    fn an_empty_axis_draws_one_track() {
        let a = axis(&[], None, 0);
        assert!(a.none && a.sizes.len() == 1, "one empty track: {a:?}");
        assert!(tracks_of(&a, 100.0)[0].implicit);
        let laid = LaidTracks {
            spans: vec![(0.0, 50.0), (50.0, 100.0), (100.0, 120.0)],
            before: 0,
            explicit: 2,
        };
        let t = tracks_of(&axis(&tracks("50px 50px"), Some(&laid), 0), 200.0);
        assert_eq!(
            t.iter().map(|t| t.implicit).collect::<Vec<_>>(),
            [false, false, true]
        );
    }

    /// The *Tracks in the frame* boxes move with the alignment, and fill the axis
    /// an `fr` track fills, whatever it says.
    #[test]
    fn content_boxes_follow_the_alignment_unless_an_fr_fills_it() {
        let end = content_axis(AlignContent::End, false, 100.0, 18.0, 3.0);
        assert!(
            (end[1].0 + end[1].1 - 100.0).abs() < 0.01,
            "packed at the end"
        );
        let between = content_axis(AlignContent::SpaceBetween, false, 100.0, 18.0, 3.0);
        assert_eq!(between[0].0, 0.0);
        assert!((between[1].0 + 18.0 - 100.0).abs() < 0.01, "to both edges");
        let dead = content_axis(AlignContent::End, true, 100.0, 18.0, 3.0);
        assert_eq!(dead[0].0, 0.0, "an fr track fills it");
        assert!((dead[1].0 + dead[1].1 - 100.0).abs() < 0.01);
    }

    /// The dots light one place, a whole axis for a value no dot shows, and half
    /// where the other axis disagrees.
    #[test]
    fn the_dots_light_where_the_items_sit() {
        let lit =
            |d: [WellDot; 9]| -> Vec<usize> { (0..9).filter(|i| d[*i] == WellDot::Lit).collect() };
        assert_eq!(lit(dots(Some(Some(2)), Some(Some(0)))), [2], "top right");
        assert_eq!(
            lit(dots(Some(None), Some(Some(1)))),
            [3, 4, 5],
            "filling across"
        );
        assert_eq!(dots(None, Some(Some(0)))[0], WellDot::Half);
    }

    /// The readout says the grid in words.
    #[test]
    fn the_readout_reads_the_grid() {
        let g = Grid {
            columns: tracks("1fr 1fr 64px"),
            rows: tracks("44px 44px"),
            justify_items: Some(AlignItems::Center),
            align_items: Some(AlignItems::Stretch),
            ..Grid::default()
        };
        assert_eq!(
            readout(&g, 3, 2),
            "3 columns, 2 sharing what is left × 2 rows, filled row by row. Items centred \
             across and fill the height of their cells."
        );
        assert_eq!(
            self_words(None, Some(AlignItems::End), &g),
            "Centred across, from the container; at the bottom."
        );
        assert_eq!(ordinal(3), "3rd");
        assert_eq!(ordinal(12), "12th");
    }
}
