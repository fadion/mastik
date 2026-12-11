//! Flex's alignment on the **Container** card, drawn instead of listed: the flow
//! well, a sentence reading it, then *Spread*, *Stretch*, *Baseline* and *Lines*.
//!
//! **The picture is the control.** The well draws the flex model, not the frame:
//! generic boxes laid out by the container's own direction, wrap, alignments,
//! gaps and padding — the frame itself is on the canvas, beside it. Nine dots over
//! it set `justify-content` (the dot's place along the flow) and `align-items`
//! (across it) in one click. The dots sit in the frame's own left, right, top and
//! bottom, so they turn with the direction and the wrap as the segment pictures
//! do; the CSS words stay in the tooltips.
//!
//! **No value is lost** from the three dropdowns the rows replace: `flex-start`,
//! `center` and `flex-end` of both are the dots; the three `space-*`
//! justifications are *Spread*; `stretch` and `baseline` are the two toggles;
//! every `align-content` is a cell of *Lines*. Each value keeps its override
//! mark on the one control that shows it, and the undo steps keep their names.
//!
//! **The card never changes height**: the well and the readout are fixed, and
//! *Lines* is always there, disabled with its reason until the children wrap.
//!
//! **On the Item card** the parent is drawn as a representation, read-only
//! (`ui::parent_well`): one stand-in box per in-flow child in flow order, never
//! the frame's own proportions, the selection lit, a child grown past its base
//! size drawn longer with its growth hatched and one squeezed below it amber,
//! with a sentence saying the item's share of the flow.

use super::*;
use crate::ui::{WellBand, WellDot};

/// The well's height: three rows of dots and two wrapped lines of boxes, fixed so
/// the card does not move as values change.
const WELL_H: f32 = 112.0;

use crate::ui::READOUT_H;

/// The boxes the well lays out, each (along the flow, across it) in points: three
/// of unlike sizes on one line, so every alignment moves something visibly; seven
/// smaller ones once wrapping, enough to break onto two lines for *Lines* to move.
const ONE_LINE: [(f32, f32); 3] = [(40.0, 26.0), (58.0, 40.0), (30.0, 18.0)];
const WRAPPING: [(f32, f32); 7] = [
    (40.0, 20.0),
    (58.0, 26.0),
    (30.0, 16.0),
    (46.0, 22.0),
    (34.0, 18.0),
    (52.0, 24.0),
    (28.0, 20.0),
];

/// The most of a padding side or a gap the well draws: past it, the boxes would
/// have no room to move. The fields hold the number; the picture only shows that
/// there is one.
const DRAWN_PAD: f64 = 14.0;
const DRAWN_GAP: f64 = 10.0;

/// `flex`'s boxes as sizes on screen: (along, across) turned for a column, which
/// runs them shorter along, the well being wide and short.
fn stand_ins(flex: &Flex) -> Vec<egui::Vec2> {
    let boxes: &[(f32, f32)] = match flex.wrap {
        FlexWrap::NoWrap => &ONE_LINE,
        _ => &WRAPPING,
    };
    boxes
        .iter()
        .map(|&(along, across)| match flex.direction.is_row() {
            true => egui::vec2(along, across),
            false => egui::vec2(across * 1.4, along * 0.4),
        })
        .collect()
}

/// `flex` with its padding and gaps held to what the well draws.
fn as_drawn(flex: &Flex) -> Flex {
    Flex {
        padding: flex.padding.map(|p| p.clamp(0.0, DRAWN_PAD)),
        row_gap: flex.row_gap.clamp(0.0, DRAWN_GAP),
        column_gap: flex.column_gap.clamp(0.0, DRAWN_GAP),
        ..*flex
    }
}

/// The dots' places along an axis, start to end: `flex-start`, `center`,
/// `flex-end` of both properties.
const PLACE_J: [JustifyContent; 3] = [
    JustifyContent::Start,
    JustifyContent::Center,
    JustifyContent::End,
];
const PLACE_A: [AlignItems; 3] = [AlignItems::Start, AlignItems::Center, AlignItems::End];

/// *Spread*'s cells: packed (the dots place the children), then the three
/// distributions.
const SPREADS: [JustifyContent; 4] = [
    JustifyContent::Start,
    JustifyContent::SpaceBetween,
    JustifyContent::SpaceAround,
    JustifyContent::SpaceEvenly,
];
const SPREAD_TIPS: [&str; 4] = [
    "Packed — the dots place the children (flex start, center or flex end)",
    "Space between — spread to both ends",
    "Space around — spread, with half gaps at the ends",
    "Space evenly — spread with equal gaps",
];

/// *Lines*'s cells, the packings first.
const LINES: [AlignContent; 7] = [
    AlignContent::Start,
    AlignContent::Center,
    AlignContent::End,
    AlignContent::SpaceBetween,
    AlignContent::SpaceAround,
    AlignContent::SpaceEvenly,
    AlignContent::Stretch,
];
const LINE_TIPS: [&str; 7] = [
    "Flex start — lines packed at the start",
    "Center — lines in the middle",
    "Flex end — lines packed at the end",
    "Space between — lines spread to both ends",
    "Space around — lines spread, with half gaps at the ends",
    "Space evenly — lines spread with equal gaps",
    "Stretch — lines grow to fill the container",
];
const NEEDS_WRAP: &str = "Needs wrap — lines only exist when the children wrap";

/// A dot's place along the main axis for a packed justification; `None` for a
/// spread one.
fn packed_at(j: JustifyContent) -> Option<usize> {
    PLACE_J.iter().position(|p| *p == j)
}

/// A dot's place across for an `align-items`; `None` for `stretch` and
/// `baseline`, which no one dot shows.
fn across_at(a: AlignItems) -> Option<usize> {
    PLACE_A.iter().position(|p| *p == a)
}

/// The *Spread* cell a justification lights.
fn spread_cell(j: JustifyContent) -> usize {
    SPREADS.iter().position(|s| *s == j).unwrap_or(0)
}

/// The dot at screen column `c` and row `r` as its places (along, across):
/// a column turns the axes, a reversed direction mirrors along, `wrap-reverse`
/// mirrors across — CSS swaps cross-start and cross-end there.
fn dot_places(flex: &Flex, c: usize, r: usize) -> (usize, usize) {
    let (mut along, mut across) = if flex.direction.is_row() {
        (c, r)
    } else {
        (r, c)
    };
    if reversed(flex.direction) {
        along = 2 - along;
    }
    if flex.wrap == FlexWrap::WrapReverse {
        across = 2 - across;
    }
    (along, across)
}

fn reversed(d: FlexDirection) -> bool {
    matches!(d, FlexDirection::RowReverse | FlexDirection::ColumnReverse)
}

/// The nine dots, in screen order, for what the selection agrees on: lit where
/// both places match (a spread justification or a stretch matching every place
/// on its axis), half where one matches and the other is mixed.
fn dot_states(
    flex: &Flex,
    justify: Option<JustifyContent>,
    align: Option<AlignItems>,
) -> [WellDot; 9] {
    std::array::from_fn(|i| {
        let (along, across) = dot_places(flex, i % 3, i / 3);
        let j = justify.map(|j| packed_at(j).is_none_or(|p| p == along));
        let a = align.map(|a| across_at(a).is_none_or(|p| p == across));
        match (j, a) {
            (Some(true), Some(true)) => WellDot::Lit,
            (Some(true), None) | (None, Some(true)) => WellDot::Half,
            _ => WellDot::Off,
        }
    })
}

/// The children of a flex container as the well draws them, in the well's own
/// space, with the padding and the gaps between them.
#[derive(Debug, Default, PartialEq)]
struct Picture {
    kids: Vec<egui::Rect>,
    /// Top, right, bottom, left, in points: CSS's order.
    pad: [f32; 4],
    /// Between neighbours on a line.
    item_gaps: Vec<egui::Rect>,
    /// Between wrapped lines.
    line_gaps: Vec<egui::Rect>,
}

/// Where flex puts boxes of `sizes` in a container of `well`, laid out by
/// `flex`'s own rules and scaled so that the free space alignment moves them
/// through stays in view.
///
/// The scale is one for the boxes, the padding and the gaps alike, and never
/// enlarges. `baseline` is drawn as `flex-start`, the picture having no text to
/// line up.
fn picture(flex: &Flex, sizes: &[egui::Vec2], well: egui::Vec2) -> Picture {
    let row = flex.direction.is_row();
    let wraps = flex.wrap != FlexWrap::NoWrap;
    // (along, across) of a vector.
    let ax = |v: egui::Vec2| if row { (v.x, v.y) } else { (v.y, v.x) };
    let [t, r, b, l] = flex.padding.map(|v| v.max(0.0) as f32);
    let (pad_along, pad_across) = if row { (l + r, t + b) } else { (t + b, l + r) };
    let (gap_along, gap_across) = {
        let (c, rw) = (
            flex.column_gap.max(0.0) as f32,
            flex.row_gap.max(0.0) as f32,
        );
        if row { (c, rw) } else { (rw, c) }
    };
    let (well_along, well_across) = ax(well);
    let axes: Vec<(f32, f32)> = sizes.iter().map(|s| ax(*s)).collect();
    let n = axes.len();
    let total = axes.iter().map(|a| a.0).sum::<f32>() + gap_along * n.saturating_sub(1) as f32;
    let longest = axes.iter().map(|a| a.0).fold(0.0, f32::max);
    let thickest = axes.iter().map(|a| a.1).fold(0.0, f32::max);
    // Room to move along and across: one line uses three quarters of the length,
    // a wrapping one leaves room across for its lines to break onto.
    let fit = |room: f32, need: f32| room / need.max(1.0);
    let s = if wraps {
        fit(0.9 * well_along, longest + pad_along)
            .min(fit(0.45 * well_across, thickest + pad_across))
    } else {
        fit(0.78 * well_along, total + pad_along)
            .min(fit(0.62 * well_across, thickest + pad_across))
    }
    .min(1.0);
    let s = if s.is_finite() { s.max(0.0) } else { 0.0 };
    let pad = [
        (t * s).min(0.2 * well.y),
        (r * s).min(0.2 * well.x),
        (b * s).min(0.2 * well.y),
        (l * s).min(0.2 * well.x),
    ];
    let (gap_along, gap_across) = (gap_along * s, gap_across * s);
    let inner = egui::vec2(
        (well.x - pad[1] - pad[3]).max(0.0),
        (well.y - pad[0] - pad[2]).max(0.0),
    );
    let (in_along, in_across) = ax(inner);
    let items: Vec<(f32, f32)> = axes
        .iter()
        .map(|(a, c)| ((a * s).max(3.0), (c * s).max(3.0)))
        .collect();

    // Break into lines.
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut used = 0.0;
    for (i, (a, _)) in items.iter().enumerate() {
        match lines.last_mut() {
            Some(line) if !(wraps && used + gap_along + a > in_along) => {
                used += gap_along + a;
                line.push(i);
            }
            _ => {
                used = *a;
                lines.push(vec![i]);
            }
        }
    }
    // Each line's thickness, then `align-content` across them. One line that
    // does not wrap is as thick as the container.
    let mut thick: Vec<f32> = lines
        .iter()
        .map(|line| line.iter().map(|i| items[*i].1).fold(0.0, f32::max))
        .collect();
    let count = lines.len();
    let (mut at, mut between) = (0.0, gap_across);
    if !wraps {
        if let Some(t) = thick.first_mut() {
            *t = in_across;
        }
    } else if count > 0 {
        let free = in_across - thick.iter().sum::<f32>() - gap_across * (count - 1) as f32;
        let k = count as f32;
        use AlignContent as C;
        match flex.align_content {
            C::Start => {}
            C::End => at = free,
            C::Center => at = free / 2.0,
            C::Stretch if free > 0.0 => thick.iter_mut().for_each(|t| *t += free / k),
            C::Stretch => {}
            C::SpaceBetween if free > 0.0 && count > 1 => between += free / (k - 1.0),
            C::SpaceBetween => {}
            C::SpaceAround if free > 0.0 => (at, between) = (free / (2.0 * k), between + free / k),
            C::SpaceEvenly if free > 0.0 => {
                (at, between) = (free / (k + 1.0), between + free / (k + 1.0))
            }
            C::SpaceAround | C::SpaceEvenly => at = free / 2.0,
        }
    }

    // From the logical frame — along from main-start, across from cross-start,
    // inside the padding — to the well's.
    let main_rev = reversed(flex.direction);
    let cross_rev = flex.wrap == FlexWrap::WrapReverse;
    let place = |along: f32, across: f32, len: f32, thick: f32| {
        let along = if main_rev {
            in_along - along - len
        } else {
            along
        };
        let across = if cross_rev {
            in_across - across - thick
        } else {
            across
        };
        let origin = egui::pos2(pad[3], pad[0]);
        if row {
            egui::Rect::from_min_size(origin + egui::vec2(along, across), egui::vec2(len, thick))
        } else {
            egui::Rect::from_min_size(origin + egui::vec2(across, along), egui::vec2(thick, len))
        }
    };
    let mut out = Picture {
        kids: vec![egui::Rect::NOTHING; n],
        pad,
        ..Picture::default()
    };
    let mut line_at = at;
    for (li, line) in lines.iter().enumerate() {
        let line_thick = thick[li];
        let k = line.len() as f32;
        let free = in_along - line.iter().map(|i| items[*i].0).sum::<f32>() - gap_along * (k - 1.0);
        let (mut along, mut step) = (0.0, gap_along);
        use JustifyContent as J;
        match flex.justify_content {
            J::Start => {}
            J::End => along = free,
            J::Center => along = free / 2.0,
            J::SpaceBetween if free > 0.0 && line.len() > 1 => step += free / (k - 1.0),
            J::SpaceBetween => {}
            J::SpaceAround if free > 0.0 => (along, step) = (free / (2.0 * k), step + free / k),
            J::SpaceEvenly if free > 0.0 => {
                (along, step) = (free / (k + 1.0), step + free / (k + 1.0))
            }
            J::SpaceAround | J::SpaceEvenly => along = free / 2.0,
        }
        for (pos, i) in line.iter().enumerate() {
            let (len, own) = items[*i];
            let (across, thick) = match flex.align_items {
                AlignItems::Stretch => (0.0, line_thick),
                AlignItems::Start | AlignItems::Baseline => (0.0, own),
                AlignItems::Center => ((line_thick - own) / 2.0, own),
                AlignItems::End => (line_thick - own, own),
            };
            out.kids[*i] = place(along, line_at + across, len, thick);
            if pos + 1 < line.len() {
                let gap = place(along + len, line_at, step, line_thick);
                out.item_gaps.push(gap);
            }
            along += len + step;
        }
        if li + 1 < count {
            let gap = place(0.0, line_at + line_thick, in_along, between);
            out.line_gaps.push(gap);
        }
        line_at += line_thick + between;
    }
    out
}

/// The CSS the well draws, for its tooltip: `justify-content` and `align-items`,
/// and `align-content` once the children wrap.
fn css_line(flex: &Flex) -> String {
    let j = match flex.justify_content {
        JustifyContent::Start => "flex-start",
        JustifyContent::End => "flex-end",
        JustifyContent::Center => "center",
        JustifyContent::SpaceBetween => "space-between",
        JustifyContent::SpaceAround => "space-around",
        JustifyContent::SpaceEvenly => "space-evenly",
    };
    let a = match flex.align_items {
        AlignItems::Stretch => "stretch",
        AlignItems::Start => "flex-start",
        AlignItems::End => "flex-end",
        AlignItems::Center => "center",
        AlignItems::Baseline => "baseline",
    };
    let mut css = format!("justify-content: {j}; align-items: {a}");
    if flex.wrap != FlexWrap::NoWrap {
        let c = match flex.align_content {
            AlignContent::Stretch => "stretch",
            AlignContent::Start => "flex-start",
            AlignContent::End => "flex-end",
            AlignContent::Center => "center",
            AlignContent::SpaceBetween => "space-between",
            AlignContent::SpaceAround => "space-around",
            AlignContent::SpaceEvenly => "space-evenly",
        };
        css.push_str(&format!("; align-content: {c}"));
    }
    css
}

/// The screen names of the three places along `flex`'s main axis, start first.
fn along_names(flex: &Flex) -> [&'static str; 3] {
    match flex.direction {
        FlexDirection::Row => ["left", "middle", "right"],
        FlexDirection::RowReverse => ["right", "middle", "left"],
        FlexDirection::Column => ["top", "middle", "bottom"],
        FlexDirection::ColumnReverse => ["bottom", "middle", "top"],
    }
}

/// The screen names of the three places across, cross-start first.
fn across_names(flex: &Flex) -> [&'static str; 3] {
    let mut names = if flex.direction.is_row() {
        ["top", "middle", "bottom"]
    } else {
        ["left", "middle", "right"]
    };
    if flex.wrap == FlexWrap::WrapReverse {
        names.reverse();
    }
    names
}

/// The layout in plain words: *Left to right, packed at the left, centred top to
/// bottom.* The alignment readout under the well.
fn readout(flex: &Flex) -> String {
    let flow = match flex.direction {
        FlexDirection::Row => "Left to right",
        FlexDirection::RowReverse => "Right to left",
        FlexDirection::Column => "Top to bottom",
        FlexDirection::ColumnReverse => "Bottom to top",
    };
    let along = match packed_at(flex.justify_content) {
        Some(1) => "packed in the middle".to_owned(),
        Some(p) => format!("packed at the {}", along_names(flex)[p]),
        None => match flex.justify_content {
            JustifyContent::SpaceBetween => "spread to both ends".to_owned(),
            JustifyContent::SpaceAround => "spread, with half gaps at the ends".to_owned(),
            _ => "spread with equal gaps".to_owned(),
        },
    };
    let span = if flex.direction.is_row() {
        "top to bottom"
    } else {
        "left to right"
    };
    let across = match flex.align_items {
        AlignItems::Baseline => "aligned on their text baselines".to_owned(),
        AlignItems::Stretch => format!("stretched {span}"),
        AlignItems::Center => format!("centred {span}"),
        a => format!(
            "at the {}",
            across_names(flex)[across_at(a).unwrap_or_default()]
        ),
    };
    let wrapping = match flex.wrap {
        FlexWrap::NoWrap => String::new(),
        w => {
            let lines = match flex.align_content {
                AlignContent::Start => "packed at the start",
                AlignContent::Center => "centred",
                AlignContent::End => "packed at the end",
                AlignContent::SpaceBetween => "spread to both ends",
                AlignContent::SpaceAround => "spread, with half gaps at the ends",
                AlignContent::SpaceEvenly => "spread with equal gaps",
                AlignContent::Stretch => "stretched",
            };
            let back = if w == FlexWrap::WrapReverse {
                " backwards"
            } else {
                ""
            };
            format!(", wrapping{back}, lines {lines}")
        }
    };
    format!("{flow}, {along}, {across}{wrapping}.")
}

/// A dot's tooltip: its two places, then the CSS they write.
fn dot_tip(along: usize, across: usize) -> String {
    const WORD: [&str; 3] = ["Start", "Center", "End"];
    const CSS: [&str; 3] = ["flex-start", "center", "flex-end"];
    format!(
        "{} · {}\njustify-content: {}; align-items: {}",
        WORD[along], WORD[across], CSS[along], CSS[across]
    )
}

/// What a band of the well scrubs: a padding side or pair, or a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scrubbed {
    /// The padding band of side `band` (top, right, bottom, left indices), which
    /// sets the drag's direction, and the sides it writes: itself, or its pair.
    Padding {
        band: usize,
        writes: &'static [usize],
    },
    /// `column-gap` when true, else `row-gap`.
    Gap(bool),
}

impl MastikApp {
    /// The well, its readout, *Spread* with *Stretch* and *Baseline*, and *Lines*,
    /// in place of the three alignment dropdowns. `flexes` are the subjects'
    /// layouts, the first drawn.
    pub(super) fn flow_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        flexes: &[Flex],
        full: f32,
    ) {
        let Some(&first) = flexes.first() else {
            return;
        };
        let justify = shared(flexes, |f| f.justify_content);
        let align = shared(flexes, |f| f.align_items);
        let content = shared(flexes, |f| f.align_content);
        let wraps = shared(flexes, |f| f.wrap) != Some(FlexWrap::NoWrap);
        let disagree = justify.is_none()
            || align.is_none()
            || shared(flexes, |f| (f.direction, f.wrap)).is_none()
            || wraps && content.is_none();
        let spread = shared(flexes, |f| spread_cell(f.justify_content));
        let free_across = align.is_some_and(|a| across_at(a).is_none());

        let justify_mark = self.flex_mark(
            subjects,
            |f| f.justify_content,
            |f, v| f.justify_content = v,
            |v| justify_name(*v).to_owned(),
        );
        let align_mark = self.flex_mark(
            subjects,
            |f| f.align_items,
            |f, v| f.align_items = v,
            |v| align_name(*v).to_owned(),
        );
        let content_mark = self.flex_mark(
            subjects,
            |f| f.align_content,
            |f, v| f.align_content = v,
            |v| content_name(*v).to_owned(),
        );
        // Each mark on the one control that shows its value: a spread justify on
        // *Spread*, a stretch or baseline on its toggle, the rest on the dots.
        let spread_shown = spread.is_some_and(|c| c > 0);
        let (justify_mark, well_justify) = match spread_shown {
            true => (justify_mark, None),
            false => (None, justify_mark),
        };
        let (align_mark, well_align) = match free_across {
            true => (align_mark, None),
            false => (None, align_mark),
        };
        let well_mark = OverrideMark::and_in(&self.session.doc, well_justify, well_align);

        // --- the well -----------------------------------------------------------
        let size = egui::vec2(full, WELL_H);
        let pic = picture(&as_drawn(&first), &stand_ins(&first), size);
        let asked = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(padding_sides_key(subjects)))
            .unwrap_or(false);
        let (mut bands, scrubbed) = self.well_bands(subjects, flexes, &pic, size, wraps, asked);
        if let Some((id, held)) = self.in_flight.well_band
            && id == subjects[0]
        {
            keep_dragged(&mut bands, held);
        }
        let dot_tips: [String; 9] = std::array::from_fn(|i| {
            let (along, across) = dot_places(&first, i % 3, i / 3);
            dot_tip(along, across)
        });
        let css = css_line(&first);
        let out = ui::flow_well(
            ui,
            ui::FlowWell {
                size,
                kids: &pic.kids,
                ghosts: &[],
                faded: disagree,
                dots: dot_states(&first, justify, align),
                dot_tips: &dot_tips,
                dot_inset: (pic.pad[0].min(pic.pad[3]) - 6.0).max(2.0),
                screen: None,
                bands: &bands,
                mark: well_mark.as_ref().map(OverrideMark::field),
                tip: &css,
            },
        );
        self.reset_marked(out.reset, &well_mark);
        for ((what, resp), band) in scrubbed.iter().zip(&out.bands).zip(&bands) {
            self.scrub_band(subjects, *what, resp, band.key);
        }
        let arrows = ui::arrow_keys(ui, &out.resp, true, true);
        if let Some(i) = out.picked {
            let (along, across) = dot_places(&first, i % 3, i / 3);
            self.place_children(subjects, flexes, Some(along), Some(across));
        } else if arrows.any() {
            // An arrow writes only the axis it moves along, and nothing when it
            // cannot move: a stretch or a spread on the other axis stays.
            let states = dot_states(&first, justify, align);
            let from = states.iter().position(|s| *s == WellDot::Lit).unwrap_or(4);
            let step = |v: usize, d: i8| (v as i8 + d).clamp(0, 2) as usize;
            let (col, row) = (step(from % 3, arrows.x), step(from / 3, arrows.y));
            let (along, across) = dot_places(&first, col, row);
            let moved_x = col != from % 3;
            let moved_y = row != from / 3;
            let (along_moved, across_moved) = match first.direction.is_row() {
                true => (moved_x, moved_y),
                false => (moved_y, moved_x),
            };
            if along_moved || across_moved {
                self.place_children(
                    subjects,
                    flexes,
                    along_moved.then_some(along),
                    across_moved.then_some(across),
                );
            }
        }

        // --- the readout ----------------------------------------------------------
        let sentence = if disagree {
            format!(
                "These frames are aligned differently. Drawn: {}, 1 of {}.",
                crate::private::layer(&self.session.doc, subjects[0]),
                subjects.len()
            )
        } else {
            readout(&first)
        };
        readout_line(ui, full, READOUT_H, &sentence);

        // --- spread, stretch, baseline ------------------------------------------
        let gap = ui::CARD_COL_GAP;
        let side = ui::CONTROL_H;
        let orient = |g: Glyph| Orient::of(g, &first);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let (pick, reset) = ui::segmented_marked(
                ui,
                full - 2.0 * (side + gap),
                ui::SEGMENT_CELL_H,
                SPREADS.len(),
                spread.unwrap_or(SPREADS.len()),
                |_| true,
                |i| SPREAD_TIPS[i],
                justify_mark.as_ref().map(OverrideMark::field),
                |p, i, r, on| match spread {
                    None if i == 0 => ui::segment_mixed(p, r),
                    _ => {
                        let g = Glyph::Justify(SPREADS[i]);
                        let ink = ui::segment_ink(on);
                        paint_glyph(p, r.center(), GLYPH_PT, g, orient(g), ink);
                    }
                },
            );
            self.reset_marked(reset, &justify_mark);
            if let Some(i) = pick {
                // Packed keeps a packed justification where a frame has one.
                let tx = self.flex_tx(subjects, |f| {
                    if i > 0 || packed_at(f.justify_content).is_none() {
                        f.justify_content = SPREADS[i];
                    }
                });
                self.session.name_step("Justify content", icon::ALIGN_LEFT);
                self.commit_edit(tx);
            }
            for (value, tip) in [
                (
                    AlignItems::Stretch,
                    "Stretch — every child fills the cross axis (align-items: stretch)",
                ),
                (
                    AlignItems::Baseline,
                    "Baseline — children line up on their first text baselines \
                     (align-items: baseline)",
                ),
            ] {
                let on = align == Some(value);
                let mixed = align.is_none() && flexes.iter().any(|f| f.align_items == value);
                let mark = align_mark.as_ref().filter(|_| on);
                let (resp, reset) = ui::field_button_drawn(
                    ui,
                    egui::Vec2::splat(side),
                    ui::FieldButton::on_if(on),
                    mark.map(OverrideMark::field),
                    |p, r, ink| match mixed {
                        true => ui::segment_mixed(p, r),
                        false => {
                            let g = Glyph::Align(value);
                            paint_glyph(p, r.center(), GLYPH_PT, g, orient(g), ink);
                        }
                    },
                );
                if reset {
                    self.reset_marked(true, &align_mark);
                    continue;
                }
                let resp = match mark {
                    Some(_) => resp,
                    None => resp.on_hover_text(tip),
                };
                if resp.clicked() {
                    let to = if on { AlignItems::Start } else { value };
                    let tx = self.flex_tx(subjects, |f| f.align_items = to);
                    self.session.name_step("Align items", icon::ALIGN_TOP);
                    self.commit_edit(tx);
                }
            }
        });

        // --- lines --------------------------------------------------------------
        // Live while it carries a mark, wrapping or not, so the mark can be reset.
        // Its eyebrow stays lit while the cells are dimmed: a disabled `Ui` would
        // swap the cells' *Needs wrap* tooltip for none.
        let live = wraps || content_mark.is_some();
        let at = content
            .and_then(|c| LINES.iter().position(|x| *x == c))
            .filter(|_| live)
            .unwrap_or(LINES.len());
        let (pick, reset) = ui::labelled(ui, "Lines", |ui| {
            ui::segmented_marked(
                ui,
                full,
                ui::SEGMENT_CELL_H,
                LINES.len(),
                at,
                |_| live,
                |i| if live { LINE_TIPS[i] } else { NEEDS_WRAP },
                content_mark.as_ref().map(OverrideMark::field),
                |p, i, r, on| match content {
                    None if live && i == 0 => ui::segment_mixed(p, r),
                    _ => {
                        let g = Glyph::Content(LINES[i]);
                        let ink = ui::segment_ink_live(on, live);
                        paint_glyph(p, r.center(), GLYPH_PT, g, orient(g), ink);
                    }
                },
            )
        });
        self.reset_marked(reset, &content_mark);
        if let Some(i) = pick.filter(|_| wraps) {
            let tx = self.flex_tx(subjects, |f| f.align_content = LINES[i]);
            self.session.name_step("Align content", icon::ALIGN_TOP);
            self.commit_edit(tx);
        }
    }

    /// A dot picked: `justify-content` set to its place along where a frame packs
    /// its children (a spread one stays spread), `align-items` to its place
    /// across. One step, named for what it changes.
    fn place_children(
        &mut self,
        subjects: &[NodeId],
        flexes: &[Flex],
        along: Option<usize>,
        across: Option<usize>,
    ) {
        let j_moves = along.is_some_and(|along| {
            flexes.iter().any(|f| {
                packed_at(f.justify_content).is_some() && f.justify_content != PLACE_J[along]
            })
        });
        let a_moves =
            across.is_some_and(|across| flexes.iter().any(|f| f.align_items != PLACE_A[across]));
        let tx = self.flex_tx(subjects, |f| {
            if let Some(along) = along
                && packed_at(f.justify_content).is_some()
            {
                f.justify_content = PLACE_J[along];
            }
            if let Some(across) = across {
                f.align_items = PLACE_A[across];
            }
        });
        let (name, glyph) = match (j_moves, a_moves) {
            (true, true) => ("Alignment", icon::ALIGN_CENTER_HORIZONTAL),
            (true, false) => ("Justify content", icon::ALIGN_LEFT),
            _ => ("Align items", icon::ALIGN_TOP),
        };
        self.session.name_step(name, glyph);
        self.commit_edit(tx);
    }

    /// The well's scrubbable strips: the four padding sides — each the pair its
    /// field is, unless the sides are apart (`asked`, or uneven) — then the gaps
    /// between children and between lines. A bound number's strip is shown,
    /// tipped, and not dragged.
    fn well_bands(
        &self,
        subjects: &[NodeId],
        flexes: &[Flex],
        pic: &Picture,
        size: egui::Vec2,
        wraps: bool,
        asked: bool,
    ) -> (Vec<WellBand>, Vec<Scrubbed>) {
        const TOP: usize = 0;
        const RIGHT: usize = 1;
        const BOTTOM: usize = 2;
        const LEFT: usize = 3;
        let Some(flex) = flexes.first() else {
            return (Vec::new(), Vec::new());
        };
        let uneven = flexes.iter().any(|f| {
            let p = f.padding;
            p[LEFT] != p[RIGHT] || p[TOP] != p[BOTTOM]
        });
        let apart = uneven || asked;
        let grab = ui::WELL_BAND_GRAB;
        let [t, r, b, l] = pic.pad;
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let side_band = |side: usize| -> (egui::Rect, egui::Rect) {
            let (shown, hit) = match side {
                TOP => (
                    egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, t)),
                    egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, t.max(grab))),
                ),
                BOTTOM => (
                    egui::Rect::from_min_max(egui::pos2(0.0, size.y - b), full.max),
                    egui::Rect::from_min_max(egui::pos2(0.0, size.y - b.max(grab)), full.max),
                ),
                LEFT => (
                    egui::Rect::from_min_max(egui::pos2(0.0, t), egui::pos2(l, size.y - b)),
                    egui::Rect::from_min_max(
                        egui::pos2(0.0, t.max(grab)),
                        egui::pos2(l.max(grab), size.y - b.max(grab)),
                    ),
                ),
                _ => (
                    egui::Rect::from_min_max(
                        egui::pos2(size.x - r, t),
                        egui::pos2(size.x, size.y - b),
                    ),
                    egui::Rect::from_min_max(
                        egui::pos2(size.x - r.max(grab), t.max(grab)),
                        egui::pos2(size.x, size.y - b.max(grab)),
                    ),
                ),
            };
            (shown, hit)
        };
        let (mut out, mut what) = (Vec::new(), Vec::new());
        for (side, word, pair_word) in [
            (TOP, "Top padding", "Top and bottom padding"),
            (BOTTOM, "Bottom padding", "Top and bottom padding"),
            (LEFT, "Left padding", "Left and right padding"),
            (RIGHT, "Right padding", "Left and right padding"),
        ] {
            let sides: &'static [usize] = match (apart, side) {
                (true, TOP) => &[TOP],
                (true, BOTTOM) => &[BOTTOM],
                (true, LEFT) => &[LEFT],
                (true, _) => &[RIGHT],
                (false, TOP | BOTTOM) => &[TOP, BOTTOM],
                (false, _) => &[LEFT, RIGHT],
            };
            let slots = sides.iter().fold(0u8, |m, s| m | 1u8 << (2 + s));
            let name = if apart { word } else { pair_word };
            let (shown, hit) = side_band(side);
            let value = flex.padding[side];
            let vertical = side == TOP || side == BOTTOM;
            let at = (shown, hit, (0, side));
            out.push(self.band(subjects, slots, name, value, at, true, vertical));
            what.push(Scrubbed::Padding {
                band: side,
                writes: sides,
            });
        }
        let row = flex.direction.is_row();
        for (gaps, is_item) in [(&pic.item_gaps, true), (&pic.line_gaps, false)] {
            if !is_item && !wraps {
                continue;
            }
            // Between items, the gap along the flow: `column-gap` in a row.
            let column = is_item == row;
            let (slots, name, value) = if column {
                (
                    super::super::binding::COLUMN_GAP,
                    "Column gap",
                    flex.column_gap,
                )
            } else {
                (super::super::binding::ROW_GAP, "Row gap", flex.row_gap)
            };
            for (n, g) in gaps.iter().enumerate() {
                let hit = if column {
                    g.expand2(egui::vec2(((grab - g.width()) / 2.0).max(0.0), 0.0))
                } else {
                    g.expand2(egui::vec2(0.0, ((grab - g.height()) / 2.0).max(0.0)))
                };
                let at = (*g, hit, (if is_item { 1 } else { 2 }, n));
                out.push(self.band(subjects, slots, name, value, at, false, !column));
                what.push(Scrubbed::Gap(column));
            }
        }
        (out, what)
    }

    /// One [`WellBand`] over the spacing `slots`, tipped with its name and value,
    /// or with its binding while it is bound; `at` is where it is drawn, where it
    /// is taken, and its key.
    #[allow(clippy::too_many_arguments)]
    fn band(
        &self,
        subjects: &[NodeId],
        slots: u8,
        name: &str,
        value: f64,
        (shown, hit, band_key): (egui::Rect, egui::Rect, (u8, usize)),
        tinted: bool,
        vertical: bool,
    ) -> WellBand {
        let key = FieldKey::Spacing {
            id: subjects[0],
            slots,
        };
        let bound = match self.field_var(key) {
            Some(var) => Some(
                self.session
                    .doc
                    .variables()
                    .get(var)
                    .map_or_else(|| "a variable".to_owned(), |v| v.name.clone()),
            ),
            None => self
                .spacing_partly_bound(subjects, slots)
                .then(|| "variables".to_owned()),
        };
        let tip = match &bound {
            Some(var) => format!("Bound to {var} — detach to edit here"),
            None => format!(
                "{name} · {} — drag to change",
                super::super::overrides::mark_num(value)
            ),
        };
        WellBand {
            shown,
            hit,
            tinted,
            vertical,
            tip,
            live: bound.is_none(),
            key: band_key,
        }
    }

    /// A band of the well dragged: its number scrubbed as its field scrubs — at
    /// the field's rate, whole units, never below zero — inward for a padding side,
    /// right or down for a gap, previewed through the valve and one undo step.
    ///
    /// ⚠️ The drag starts from the **committed** number: the card's layouts carry
    /// the valve's preview, and a drag measured from those would add itself again
    /// every frame.
    fn scrub_band(
        &mut self,
        subjects: &[NodeId],
        what: Scrubbed,
        resp: &egui::Response,
        band: (u8, usize),
    ) {
        if !(resp.dragged() || resp.drag_stopped()) {
            return;
        }
        let Some(first) = self.session.doc.get(subjects[0]).and_then(|n| n.display()) else {
            return;
        };
        let (column, row) = first.gaps();
        let start = match what {
            Scrubbed::Padding { band, .. } => first.padding()[band],
            Scrubbed::Gap(true) => column,
            Scrubbed::Gap(false) => row,
        };
        let key = resp.id.with("scrubbed");
        let v = if resp.dragged() {
            let moved = resp
                .ctx
                .input(|i| Some(i.pointer.interact_pos()? - i.pointer.press_origin()?))
                .unwrap_or_default();
            let along = match what {
                // Inward from the grabbed band, whichever of a pair it is.
                Scrubbed::Padding { band, .. } => match band {
                    0 => moved.y,
                    1 => -moved.x,
                    2 => -moved.y,
                    _ => moved.x,
                },
                Scrubbed::Gap(true) => moved.x,
                Scrubbed::Gap(false) => moved.y,
            };
            // The padding and gap fields' own rate, `Scrub::whole(0.5)`.
            let v = (start + f64::from(along) * ui::scrub(0.5)).round().max(0.0);
            resp.ctx.data_mut(|d| d.insert_temp(key, v));
            self.in_flight.well_band = Some((subjects[0], band));
            v
        } else {
            self.in_flight.well_band = None;
            resp.ctx
                .data_mut(|d| d.remove_temp::<f64>(key))
                .unwrap_or(start)
        };
        let tx = self.display_tx(subjects, |d| match what {
            Scrubbed::Padding { writes, .. } => {
                for s in writes {
                    d.padding_mut()[*s] = v;
                }
            }
            Scrubbed::Gap(column) => {
                let (c, r) = d.gaps_mut();
                *(if column { c } else { r }) = v;
            }
        });
        let (label, glyph) = match what {
            Scrubbed::Padding { .. } => ("Padding", icon::SIDES_SEPARATE),
            Scrubbed::Gap(true) => ("Gap", icon::ARROWS_OUT_LINE_HORIZONTAL),
            Scrubbed::Gap(false) => ("Gap", icon::ARROWS_OUT_LINE_VERTICAL),
        };
        self.named_valve(label, glyph, resp, tx);
    }
}

// --- the Item card's picture of the parent -------------------------------------

/// The Item card's picture of a flex parent: as tall as grid's *In its cell*.
const ITEM_WELL_H: f32 = super::grid::map::CELL_WELL_H;

/// Between the well's edge and the stand-ins drawn in it.
const ITEM_WELL_INSET: f32 = 6.0;

/// The most stand-ins the Item card's well draws, those round the subjects
/// past it: more would leave each too thin to read. Fewer where the room along
/// the flow would draw them under [`ITEM_MIN_ALONG`].
const ITEM_DRAWN: usize = 8;

/// A stand-in's least length along the flow: shorter, its hatch and squeeze
/// cannot be read, so a column's short well draws fewer.
const ITEM_MIN_ALONG: f32 = 6.0;

/// A stand-in's length along the flow at most, (row, column): a column's runs
/// down the well's short side.
const ITEM_ALONG: (f32, f32) = (40.0, 10.0);

/// A stand-in's thickness across the flow, (row, column).
const ITEM_ACROSS: (f32, f32) = (28.0, 96.0);

/// Between neighbouring stand-ins.
const ITEM_GAP: f32 = 4.0;

/// How much longer a grown child is drawn, the share of its base length that is
/// hatched as its growth.
const ITEM_GROWTH: f32 = 0.6;

/// One in-flow child of a flex parent as the layout left it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LaidKid {
    pub(super) id: NodeId,
    /// Its box in the parent's box, from the parent's top left.
    pub(super) rect: mastik_core::kurbo::Rect,
    /// Its flex base size along the flow, before growing or shrinking.
    pub(super) base: f64,
    pub(super) grow: f64,
}

impl LaidKid {
    /// Its laid length along the flow.
    fn now(&self, row: bool) -> f64 {
        if row {
            self.rect.width()
        } else {
            self.rect.height()
        }
    }

    /// Growing, and laid longer than its base.
    fn grown(&self, row: bool) -> bool {
        self.grow > 0.0 && self.now(row) - self.base > 0.5
    }

    /// Laid shorter than its base.
    pub(super) fn squeezed(&self, row: bool) -> bool {
        self.base - self.now(row) > 0.5
    }
}

/// `bands` with the dragged band's key `held` kept drawn: a gap drag that
/// rewrapped the well leaves fewer bands of its kind, so the last of them takes
/// the key, and the drag goes on rather than freezing with its widget gone.
fn keep_dragged(bands: &mut [ui::WellBand], held: (u8, usize)) {
    if bands.iter().any(|b| b.key == held) {
        return;
    }
    if let Some(last) = bands.iter_mut().rev().find(|b| b.key.0 == held.0) {
        last.key = held;
    }
}

/// A flex item's base size along the flow (`row`): its basis, or under `auto` its
/// width or height, held to its px limits. `inner` is the parent's content length,
/// for a percentage. `now`, its laid length, stands in for a size only the layout
/// knows (a text's, a hugging frame's), so such an item never reads as grown.
fn base_size(kind: &NodeKind, item: &LayoutItem, row: bool, inner: Option<f64>, now: f64) -> f64 {
    let dim = match item.basis {
        Dimension::Auto if row => item.width,
        Dimension::Auto => item.height,
        d => d,
    };
    let mut base = specified_along(kind, dim, row, inner, Some(now)).unwrap_or(now);
    let (min, max) = match row {
        true => (item.min_width, item.max_width),
        false => (item.min_height, item.max_height),
    };
    // CSS's order: the max first, so a min past it wins.
    if let Dimension::Px(m) = max {
        base = base.min(m);
    }
    if let Dimension::Px(m) = min {
        base = base.max(m);
    }
    base
}

/// `kids` as the Item card's well draws them: a representation, not the frame.
/// Each child is a stand-in of one size, in flow order from the flow's start (the
/// far end for a reversed direction), centred across; `lit` ones in the accent; a
/// grown child drawn [`ITEM_GROWTH`] longer, that part marked at the end of the
/// flow it grew toward. Past [`ITEM_DRAWN`] children, or as many as the room
/// draws at [`ITEM_MIN_ALONG`], a window spanning the lit ones where it can,
/// else round the first.
fn item_kids(kids: &[LaidKid], flex: &Flex, lit: &[NodeId], well: egui::Vec2) -> Vec<ui::WellKid> {
    let row = flex.direction.is_row();
    let rev = reversed(flex.direction);
    let inner = well - egui::Vec2::splat(2.0 * ITEM_WELL_INSET);
    let (room, thick) = if row {
        (inner.x, inner.y)
    } else {
        (inner.y, inner.x)
    };
    let (most, across) = if row {
        (ITEM_ALONG.0, ITEM_ACROSS.0)
    } else {
        (ITEM_ALONG.1, ITEM_ACROSS.1)
    };
    let lit_at: Vec<usize> = (0..kids.len())
        .filter(|i| lit.contains(&kids[*i].id))
        .collect();
    let (first, last) = (
        lit_at.first().copied().unwrap_or(0),
        lit_at.last().copied().unwrap_or(0),
    );
    let weight = |k: &LaidKid| if k.grown(row) { 1.0 + ITEM_GROWTH } else { 1.0 };
    // The widest window whose stand-ins keep the least length.
    let mut n = kids.len().min(ITEM_DRAWN);
    let (shown, weights, unit) = loop {
        let from = match last - first < n {
            // Centred on the span of the lit ones.
            true => (first + last + 1).saturating_sub(n) / 2,
            false => first.saturating_sub(n / 2),
        }
        .min(kids.len().saturating_sub(n));
        let shown = &kids[from..kids.len().min(from + n)];
        let weights: Vec<f32> = shown.iter().map(weight).collect();
        let gaps = ITEM_GAP * shown.len().saturating_sub(1) as f32;
        let unit = ((room - gaps) / weights.iter().sum::<f32>().max(1.0)).clamp(1.0, most);
        if unit >= ITEM_MIN_ALONG || n <= 1 {
            break (shown, weights, unit);
        }
        n -= 1;
    };
    let across = across.min(thick);
    let mid = ITEM_WELL_INSET + thick / 2.0;
    let mut at = 0.0;
    shown
        .iter()
        .zip(&weights)
        .map(|(k, w)| {
            let len = unit * w;
            // Along the flow from its start, mirrored for a reversed direction.
            let (a0, a1) = match rev {
                false => (ITEM_WELL_INSET + at, ITEM_WELL_INSET + at + len),
                true => (
                    ITEM_WELL_INSET + room - at - len,
                    ITEM_WELL_INSET + room - at,
                ),
            };
            at += len + ITEM_GAP;
            let (c0, c1) = (mid - across / 2.0, mid + across / 2.0);
            let rect = match row {
                true => egui::Rect::from_min_max(egui::pos2(a0, c0), egui::pos2(a1, c1)),
                false => egui::Rect::from_min_max(egui::pos2(c0, a0), egui::pos2(c1, a1)),
            };
            let grown = (*w > 1.0).then(|| {
                let base = unit;
                match (row, rev) {
                    (true, false) => egui::Rect::from_min_max(
                        egui::pos2(rect.left() + base, rect.top()),
                        rect.max,
                    ),
                    (true, true) => egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2(rect.right() - base, rect.bottom()),
                    ),
                    (false, false) => egui::Rect::from_min_max(
                        egui::pos2(rect.left(), rect.top() + base),
                        rect.max,
                    ),
                    (false, true) => egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2(rect.right(), rect.bottom() - base),
                    ),
                }
            });
            ui::WellKid {
                rect,
                lit: lit.contains(&k.id),
                grown,
                squeezed: k.squeezed(row),
            }
        })
        .collect()
}

/// The Item card's readout for `n` subjects under one parent, `drawn` of them
/// on the well's picture: it claims only those it draws.
fn several_items(n: usize, drawn: usize) -> String {
    match n - drawn.min(n) {
        0 => format!("{n} items. Drawn lit where each sits."),
        1 => format!("{n} items, {drawn} drawn lit; 1 sits past the picture."),
        off => format!("{n} items, {drawn} drawn lit; {off} sit past the picture."),
    }
}

/// A share of the free space in words, ready for *gets … the free width*: *half*,
/// *a third of*, … or a percentage.
fn share_words(f: f64) -> String {
    const WORDS: [(f64, &str); 5] = [
        (1.0 / 2.0, "half"),
        (1.0 / 3.0, "a third of"),
        (2.0 / 3.0, "two thirds of"),
        (1.0 / 4.0, "a quarter of"),
        (3.0 / 4.0, "three quarters of"),
    ];
    match WORDS.iter().find(|(v, _)| (f - v).abs() < 0.01) {
        Some((_, w)) => (*w).to_owned(),
        None => format!("{}% of", (f * 100.0).round()),
    }
}

/// What the Item card's readout says of `me` among its parent's `kids`: its share
/// of the flow from the laid sizes, then where it sits across, *from the
/// container* while its `align-self` is `auto`. `name` gives a layer's name.
fn item_readout(
    me: &LaidKid,
    kids: &[LaidKid],
    item: &LayoutItem,
    flex: &Flex,
    name: &dyn Fn(NodeId) -> String,
) -> String {
    let row = flex.direction.is_row();
    let px = |v: f64| super::super::overrides::mark_num(v.round());
    let factor = |v: f64| ui::number(2)(v, 0..=2);
    let (free, line, short) = match row {
        true => ("width", "row", "narrow"),
        false => ("height", "column", "short"),
    };
    // A px max it is laid at: what stops its growing.
    let max = match if row { item.max_width } else { item.max_height } {
        Dimension::Px(m) => Some(m).filter(|m| (me.now(row) - m).abs() < 0.5),
        _ => None,
    };
    // Free space is shared per line: under wrap, only the kids on its own line.
    // A line is told along the main axis, where each kid starts past the one
    // before it until the flow wraps; across, kids aligned apart need not overlap.
    let wraps = !matches!(flex.wrap, mastik_core::container::FlexWrap::NoWrap);
    let reverse = matches!(
        flex.direction,
        mastik_core::container::FlexDirection::RowReverse
            | mastik_core::container::FlexDirection::ColumnReverse
    );
    let lines: Vec<(NodeId, usize)> = kids
        .iter()
        .scan((0, None::<f64>), |(line, prev), k| {
            let start = match (row, reverse) {
                (true, false) => k.rect.x0,
                (true, true) => -k.rect.x1,
                (false, false) => k.rect.y0,
                (false, true) => -k.rect.y1,
            };
            if prev.is_some_and(|p| start <= p + 0.5) {
                *line += 1;
            }
            *prev = Some(start);
            Some((k.id, *line))
        })
        .collect();
    let line_of = |id: NodeId| lines.iter().find(|(k, _)| *k == id).map(|(_, l)| *l);
    let on_its_line = |k: &LaidKid| !wraps || line_of(k.id) == line_of(me.id);
    let along = if me.grown(row)
        && let Some(m) = max
    {
        format!(
            "{} to start, then grows until its max {free} of {}",
            px(me.base),
            px(m)
        )
    } else if me.grown(row) {
        let others: Vec<&LaidKid> = kids
            .iter()
            .filter(|k| k.id != me.id && k.grown(row) && on_its_line(k))
            .collect();
        let all = me.grow + others.iter().map(|k| k.grow).sum::<f64>();
        let against = match others.as_slice() {
            [] => None,
            [o] => Some(format!("{}'s {}", name(o.id), factor(o.grow))),
            many => Some(format!(
                "the {} others' {}",
                many.len(),
                factor(all - me.grow)
            )),
        };
        match against {
            None => format!("{} to start, then takes all the free {free}", px(me.base)),
            Some(a) => format!(
                "grows {} against {a}, so it gets {} the free {free}",
                factor(me.grow),
                share_words(me.grow / all)
            ),
        }
    } else if item.grow > 0.0
        && let Some(m) = max
    {
        format!(
            "{}, and may grow, but its max {free} of {} holds it",
            px(me.now(row)),
            px(m)
        )
    } else if me.squeezed(row) {
        format!(
            "{} wanted, squeezed to {} because it may shrink and the {line} is too {short}",
            px(me.base),
            px(me.now(row))
        )
    } else if item.grow > 0.0 {
        format!(
            "{}, and may grow, but the {line} has no free {free}",
            px(me.now(row))
        )
    } else {
        let side = if row { "wide" } else { "tall" };
        format!("{} {side}, its own size", px(me.now(row)))
    };
    let across = match item.align_self.unwrap_or(flex.align_items) {
        AlignItems::Stretch => "Stretched across".to_owned(),
        AlignItems::Center => "Centred across".to_owned(),
        AlignItems::Baseline => "On the text baseline".to_owned(),
        a => format!(
            "At the {}",
            across_names(flex)[across_at(a).unwrap_or_default()]
        ),
    };
    let from = match item.align_self {
        None => ", from the container",
        Some(_) => "",
    };
    format!("{}: {along}. {across}{from}.", name(me.id))
}

impl MastikApp {
    /// The Item card's picture of a flex item's parent, read-only, and its readout:
    /// a stand-in for each of the parent's in-flow children, the subjects lit.
    /// Spanning several parents, it draws the first subject's, faded, and says so.
    pub(super) fn item_well_rows(
        &self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        items: &[LayoutItem],
        flex: &Flex,
        full: f32,
    ) {
        let doc = &self.session.doc;
        let Some(parent) = doc.get(subjects[0]).and_then(|n| n.parent()) else {
            return;
        };
        let mut parents: Vec<NodeId> = Vec::new();
        for p in subjects.iter().filter_map(|id| doc.get(*id)?.parent()) {
            if !parents.contains(&p) {
                parents.push(p);
            }
        }
        let Some(laid) = self.laid_kids(parent, flex.direction.is_row()) else {
            return;
        };
        let size = egui::vec2(full, ITEM_WELL_H);
        let kids = item_kids(&laid, flex, subjects, size);
        let parent_name = crate::private::layer(doc, parent);
        let tip = format!(
            "{parent_name}, its parent. Solid is each child; hatched, one that \
             grows; amber, one squeezed below its base"
        );
        ui::parent_well(ui, size, &kids, parents.len() > 1, &tip);

        let name = |id: NodeId| crate::private::layer(doc, id).into_owned();
        let sentence = if parents.len() > 1 {
            format!(
                "{} items in {} frames. Drawn: {parent_name}, the first's.",
                subjects.len(),
                parents.len()
            )
        } else if subjects.len() > 1 {
            several_items(subjects.len(), kids.iter().filter(|k| k.lit).count())
        } else {
            match laid.iter().find(|k| k.id == subjects[0]) {
                // Its limits as laid, so a bound max reads at its number.
                Some(me) => {
                    let item = doc.limits_drawn_in(doc.variables(), subjects[0], items[0]);
                    item_readout(me, &laid, &item, flex, &name)
                }
                None => format!("{}: not laid out yet.", name(subjects[0])),
            }
        };
        readout_line(ui, full, READOUT_H, &sentence);
    }

    /// The flex `parent`'s in-flow children as the preview lays them, each with
    /// its base size along the flow (`row`).
    pub(super) fn laid_kids(&self, parent: NodeId, row: bool) -> Option<Vec<LaidKid>> {
        let doc = &self.session.doc;
        let inner = self.content_extent(parent, row);
        let frame = self.session.preview_local_box(parent)?;
        let laid = doc
            .get(parent)?
            .children()
            .iter()
            .filter(|id| self.out_of_flow(**id).is_none())
            .filter_map(|id| {
                let node = doc.get(*id)?;
                // As laid: a bound limit at its variable's number, not its 0.
                let item = doc.limits_drawn_in(
                    doc.variables(),
                    *id,
                    self.session.display_node(*id)?.item(),
                );
                let local = self.session.preview_local_box(*id)?;
                let t = self.session.preview_local_transform(*id)?;
                let rect = t.transform_rect_bbox(local) - frame.origin().to_vec2();
                let now = if row { rect.width() } else { rect.height() };
                Some(LaidKid {
                    id: *id,
                    rect,
                    base: base_size(node.kind(), &item, row, inner, now),
                    grow: item.grow,
                })
            })
            .collect();
        Some(laid)
    }
}

#[cfg(test)]
mod tests {
    //! Plain backticks throughout: `cargo doc` builds without the `test` cfg.
    use super::*;

    const WELL: egui::Vec2 = egui::vec2(284.0, WELL_H);

    /// A dragged gap band whose key a rewrap took away is drawn on its kind's
    /// last band; a key still drawn, or of a kind no longer drawn, moves nothing.
    /// flip: `keep_dragged` returning at once → fails at "kept".
    #[test]
    fn a_dragged_gap_band_outlives_a_rewrap() {
        let band = |key| ui::WellBand {
            shown: egui::Rect::NOTHING,
            hit: egui::Rect::NOTHING,
            tinted: false,
            vertical: false,
            tip: String::new(),
            live: true,
            key,
        };
        let keys = |b: &[ui::WellBand]| b.iter().map(|b| b.key).collect::<Vec<_>>();
        let mut bands = vec![band((0, 0)), band((1, 0)), band((1, 1)), band((2, 0))];
        keep_dragged(&mut bands, (1, 4));
        assert_eq!(keys(&bands), [(0, 0), (1, 0), (1, 4), (2, 0)], "kept");
        keep_dragged(&mut bands, (1, 0));
        assert_eq!(keys(&bands), [(0, 0), (1, 0), (1, 4), (2, 0)], "drawn");
        keep_dragged(&mut bands, (3, 0));
        assert_eq!(keys(&bands), [(0, 0), (1, 0), (1, 4), (2, 0)], "no kind");
    }

    fn row(f: impl FnOnce(&mut Flex)) -> Flex {
        let mut flex = Flex {
            column_gap: 8.0,
            padding: [10.0; 4],
            ..Flex::default()
        };
        f(&mut flex);
        flex
    }

    const KIDS: [egui::Vec2; 3] = [
        egui::vec2(40.0, 20.0),
        egui::vec2(60.0, 30.0),
        egui::vec2(30.0, 20.0),
    ];

    /// `center` puts the children's run in the middle of the well, and a reversed
    /// row puts the first child at the right.
    ///
    /// flip: `picture`'s `main_rev` mirror dropped → fails at *"row-reverse: the
    /// first child rightmost"*.
    #[test]
    fn the_picture_lays_the_children_out_as_flex_would() {
        let p = picture(
            &row(|f| f.justify_content = JustifyContent::Center),
            &KIDS,
            WELL,
        );
        let left = p.kids.iter().map(|k| k.left()).fold(f32::MAX, f32::min);
        let right = p.kids.iter().map(|k| k.right()).fold(0.0, f32::max);
        assert!(
            ((left + right) / 2.0 - WELL.x / 2.0).abs() < 0.5,
            "centred: {left}..{right}"
        );
        assert_eq!(p.item_gaps.len(), 2, "a gap between each pair");

        let p = picture(
            &row(|f| f.direction = FlexDirection::RowReverse),
            &KIDS,
            WELL,
        );
        assert!(
            p.kids[0].right() > p.kids[1].right() && p.kids[1].right() > p.kids[2].right(),
            "row-reverse: the first child rightmost: {:?}",
            p.kids
        );
        assert!(
            (p.kids[0].right() - (WELL.x - p.pad[1])).abs() < 0.5,
            "against the padding"
        );
    }

    /// A wrapping row breaks onto lines that stay inside the well, with a band
    /// between each two; `stretch` makes every child the height of its line.
    ///
    /// flip: `picture` never starting a new line → fails at *"more than one line"*.
    #[test]
    fn a_wrapping_picture_breaks_into_lines() {
        let seven = [egui::vec2(70.0, 24.0); 7];
        let p = picture(
            &row(|f| {
                f.wrap = FlexWrap::Wrap;
                f.align_items = AlignItems::Stretch;
                f.row_gap = 6.0;
            }),
            &seven,
            WELL,
        );
        assert!(!p.line_gaps.is_empty(), "more than one line: {:?}", p.kids);
        let well = egui::Rect::from_min_size(egui::Pos2::ZERO, WELL);
        assert!(
            p.kids.iter().all(|k| well.contains_rect(*k)),
            "inside: {:?}",
            p.kids
        );
        assert!(
            p.kids
                .windows(2)
                .all(|w| (w[0].height() - w[1].height()).abs() < 0.01),
            "stretched to their lines"
        );
    }

    /// The lines of a wrapping picture sit where *Lines* puts them: packed at
    /// the start, at the end the same distance from the bottom, spread to both
    /// edges, and under `wrap-reverse` the first line lowest.
    /// flip: `picture`'s `End` arm placing lines as `Start` does → fails at
    /// *"at the end"*.
    #[test]
    fn a_wrapping_pictures_lines_follow_align_content() {
        use AlignContent as C;
        let seven = [egui::vec2(70.0, 24.0); 7];
        let kids = |content: C, wrap: FlexWrap| {
            picture(
                &row(|f| {
                    f.wrap = wrap;
                    f.align_items = AlignItems::Start;
                    f.align_content = content;
                    f.row_gap = 6.0;
                }),
                &seven,
                WELL,
            )
            .kids
        };
        let top = |k: &[egui::Rect]| k.iter().map(|r| r.min.y).fold(f32::MAX, f32::min);
        let bottom = |k: &[egui::Rect]| k.iter().map(|r| r.max.y).fold(f32::MIN, f32::max);
        let start = kids(C::Start, FlexWrap::Wrap);
        assert!(
            start[0].min.y < start[6].min.y,
            "the fixture: two lines or more"
        );
        let end = kids(C::End, FlexWrap::Wrap);
        assert!(
            (top(&start) - (WELL.y - bottom(&end))).abs() < 0.01,
            "at the end: {} from the top against {} from the bottom",
            top(&start),
            WELL.y - bottom(&end)
        );
        let spread = kids(C::SpaceBetween, FlexWrap::Wrap);
        assert!(
            (top(&spread) - top(&start)).abs() < 0.01,
            "spread: the first at the top"
        );
        assert!(
            (bottom(&spread) - bottom(&end)).abs() < 0.01,
            "spread: the last at the bottom"
        );
        let reversed = kids(C::Start, FlexWrap::WrapReverse);
        assert!(
            (reversed[0].max.y - bottom(&reversed)).abs() < 0.01,
            "wrap-reverse: the first line lowest"
        );
    }

    /// The well's own boxes stay inside it on one line, and once wrapping break
    /// onto at least two lines, for a row and a column, at the most padding and
    /// gap it draws — so *Lines* always has lines to move.
    ///
    /// flip: `stand_ins` giving the one-line three when wrapping → fails at
    /// *"wrapping: two lines"*.
    #[test]
    fn the_stand_ins_fit_and_wrap_in_the_well() {
        let well = egui::Rect::from_min_size(egui::Pos2::ZERO, WELL);
        for direction in [FlexDirection::Row, FlexDirection::Column] {
            for wrap in [FlexWrap::NoWrap, FlexWrap::Wrap] {
                let flex = Flex {
                    direction,
                    wrap,
                    row_gap: 100.0,
                    column_gap: 100.0,
                    padding: [100.0; 4],
                    ..Flex::default()
                };
                let p = picture(&as_drawn(&flex), &stand_ins(&flex), WELL);
                assert!(
                    p.kids.iter().all(|k| well.contains_rect(*k)),
                    "{direction:?} {wrap:?}: inside: {:?}",
                    p.kids
                );
                assert_eq!(
                    p.line_gaps.is_empty(),
                    wrap == FlexWrap::NoWrap,
                    "{direction:?} {wrap:?}: wrapping: two lines"
                );
            }
        }
    }

    /// The dots light where the children sit: one for a packed corner, the middle
    /// row across a spread row, the middle row along a stretched column, the
    /// bottom for cross-start under `wrap-reverse` — and half where one axis is
    /// mixed.
    #[test]
    fn the_dots_light_where_the_children_sit() {
        let lit = |f: &Flex| -> Vec<usize> {
            dot_states(f, Some(f.justify_content), Some(f.align_items))
                .iter()
                .enumerate()
                .filter(|(_, s)| **s == WellDot::Lit)
                .map(|(i, _)| i)
                .collect()
        };
        let f = row(|f| f.align_items = AlignItems::End);
        assert_eq!(lit(&f), [6], "bottom left");
        let f = row(|f| {
            f.justify_content = JustifyContent::SpaceBetween;
            f.align_items = AlignItems::Center;
        });
        assert_eq!(lit(&f), [3, 4, 5], "the middle row");
        let f = row(|f| {
            f.direction = FlexDirection::Column;
            f.justify_content = JustifyContent::Center;
        });
        assert_eq!(lit(&f), [3, 4, 5], "a stretched column: across its middle");
        let f = row(|f| {
            f.wrap = FlexWrap::WrapReverse;
            f.align_items = AlignItems::Start;
        });
        assert_eq!(lit(&f), [6], "wrap-reverse: cross-start at the bottom");
        assert_eq!(
            dot_states(&f, None, Some(AlignItems::Start))[6],
            WellDot::Half,
            "a mixed justify leaves its row half lit"
        );
    }

    /// The readout says the layout in the frame's own words.
    #[test]
    fn the_readout_reads_the_layout() {
        assert_eq!(
            readout(&row(|f| f.align_items = AlignItems::Center)),
            "Left to right, packed at the left, centred top to bottom."
        );
        assert_eq!(
            readout(&row(|f| {
                f.direction = FlexDirection::ColumnReverse;
                f.align_items = AlignItems::End;
                f.wrap = FlexWrap::Wrap;
                f.align_content = AlignContent::SpaceBetween;
            })),
            "Bottom to top, packed at the bottom, at the right, wrapping, \
             lines spread to both ends."
        );
    }

    fn id(seq: u64) -> NodeId {
        NodeId { actor: 1, seq }
    }

    fn kid(seq: u64, x0: f64, x1: f64, base: f64, grow: f64) -> LaidKid {
        LaidKid {
            id: id(seq),
            rect: mastik_core::kurbo::Rect::new(x0, 0.0, x1, 40.0),
            base,
            grow,
        }
    }

    /// A grown child is drawn longer, its growth marked past its base at the end it
    /// grew toward (the left in a reversed row, which starts at the right); a child
    /// under its base is squeezed, and only the subject is lit.
    ///
    /// flip: `item_kids` ignoring `rev` → fails at *"row-reverse: grown at the left"*.
    #[test]
    fn the_item_picture_marks_growth_and_a_squeeze() {
        let well = egui::vec2(300.0, ITEM_WELL_H);
        let kids = [
            kid(1, 0.0, 200.0, 60.0, 1.0),
            kid(2, 200.0, 276.0, 160.0, 0.0),
        ];
        let drawn = item_kids(&kids, &Flex::default(), &[id(1)], well);
        let (me, next) = (drawn[0].rect, drawn[1].rect);
        let grown = drawn[0].grown.expect("the first grew");
        let base = ITEM_ALONG.0;
        assert!(
            (me.left() - ITEM_WELL_INSET).abs() < 0.01
                && (me.width() - base * (1.0 + ITEM_GROWTH)).abs() < 0.01,
            "row: from the start, drawn longer: {me:?}"
        );
        assert!(
            (grown.left() - (me.left() + base)).abs() < 0.01
                && (grown.right() - me.right()).abs() < 0.01,
            "row: grown past its base to its end: {grown:?}"
        );
        assert!(
            (next.left() - (me.right() + ITEM_GAP)).abs() < 0.01,
            "in flow order"
        );
        assert!(drawn[0].lit && !drawn[1].lit, "the subject lit");
        assert!(
            drawn[1].squeezed && drawn[1].grown.is_none(),
            "160 laid at 76"
        );

        let rev = Flex {
            direction: FlexDirection::RowReverse,
            ..Flex::default()
        };
        let drawn = item_kids(&kids, &rev, &[], well);
        let me = drawn[0].rect;
        let grown = drawn[0].grown.expect("the first grew");
        assert!(
            (me.right() - (well.x - ITEM_WELL_INSET)).abs() < 0.01,
            "row-reverse: the first at the right: {me:?}"
        );
        assert!(
            (grown.left() - me.left()).abs() < 0.01
                && (grown.right() - (me.right() - base)).abs() < 0.01,
            "row-reverse: grown at the left: {grown:?}"
        );
    }

    /// A child's picture never takes the parent's proportions: three 44-tall
    /// children of an 844-tall column are each a readable box, and past
    /// `ITEM_DRAWN` children those round the subject are drawn, it among them.
    ///
    /// flip: `item_kids` sizing a stand-in by its laid length over the parent's →
    /// fails at "readable".
    #[test]
    fn the_item_picture_is_a_representation_not_the_frame() {
        let well = egui::vec2(300.0, ITEM_WELL_H);
        let column = Flex {
            direction: FlexDirection::Column,
            ..Flex::default()
        };
        let tall = |seq: u64, y0: f64| LaidKid {
            id: id(seq),
            rect: mastik_core::kurbo::Rect::new(24.0, y0, 366.0, y0 + 44.0),
            base: 44.0,
            grow: 0.0,
        };
        let kids = [tall(1, 24.0), tall(2, 84.0), tall(3, 144.0)];
        let drawn = item_kids(&kids, &column, &[id(3)], well);
        for k in &drawn {
            assert!(
                k.rect.height() >= ITEM_ALONG.1 - 0.01 && k.rect.width() >= ITEM_ACROSS.1 - 0.01,
                "readable: {:?}",
                k.rect
            );
            assert!(
                well.x > k.rect.right() && well.y > k.rect.bottom(),
                "inside"
            );
        }
        assert!(drawn[0].rect.top() < drawn[1].rect.top(), "down the column");

        let many: Vec<LaidKid> = (1..=20).map(|s| kid(s, 0.0, 10.0, 10.0, 0.0)).collect();
        let drawn = item_kids(&many, &Flex::default(), &[id(15)], well);
        assert_eq!(drawn.len(), ITEM_DRAWN, "capped");
        assert_eq!(
            drawn.iter().filter(|k| k.lit).count(),
            1,
            "the subject drawn"
        );
        assert!(drawn.iter().all(|k| k.rect.right() < well.x), "inside");
    }

    /// A column's short well draws fewer stand-ins than a row's, each at least
    /// `ITEM_MIN_ALONG` long, the subject among them; several subjects are
    /// drawn together where they fit, and the readout claims only those drawn.
    ///
    /// flip: `item_kids` drawing `ITEM_DRAWN` whatever the room → fails at
    /// "readable in a column".
    #[test]
    fn a_columns_item_picture_draws_what_it_can_read() {
        let well = egui::vec2(300.0, ITEM_WELL_H);
        let column = Flex {
            direction: FlexDirection::Column,
            ..Flex::default()
        };
        let eight: Vec<LaidKid> = (1..=8).map(|s| kid(s, 0.0, 10.0, 10.0, 1.0)).collect();
        let drawn = item_kids(&eight, &column, &[id(8)], well);
        assert!(
            drawn
                .iter()
                .all(|k| k.rect.height() >= ITEM_MIN_ALONG - 0.01),
            "readable in a column: {:?}",
            drawn.iter().map(|k| k.rect.height()).collect::<Vec<_>>()
        );
        assert!(drawn.iter().any(|k| k.lit), "the subject drawn");

        let many: Vec<LaidKid> = (1..=20).map(|s| kid(s, 0.0, 10.0, 10.0, 0.0)).collect();
        let row = Flex::default();
        let near = item_kids(&many, &row, &[id(2), id(7)], well);
        assert_eq!(near.iter().filter(|k| k.lit).count(), 2, "both drawn");
        let far = item_kids(&many, &row, &[id(2), id(15)], well);
        let lit = far.iter().filter(|k| k.lit).count();
        assert_eq!(lit, 1, "13 apart, one drawn");
        assert_eq!(
            several_items(2, lit),
            "2 items, 1 drawn lit; 1 sits past the picture."
        );
        assert_eq!(several_items(2, 2), "2 items. Drawn lit where each sits.");
    }

    /// The readout names a lone grower's start and its taking the rest, two
    /// growers' shares, a squeeze, and an inherited cross alignment.
    #[test]
    fn the_item_readout_says_its_share_of_the_row() {
        let name = |id: NodeId| ["", "Search", "Main", "Label"][id.seq as usize].to_owned();
        let centred = Flex {
            align_items: AlignItems::Center,
            ..Flex::default()
        };
        let grows = LayoutItem {
            grow: 1.0,
            ..LayoutItem::default()
        };
        let lone = [
            kid(1, 0.0, 200.0, 60.0, 1.0),
            kid(3, 200.0, 240.0, 40.0, 0.0),
        ];
        assert_eq!(
            item_readout(&lone[0], &lone, &grows, &centred, &name),
            "Search: 60 to start, then takes all the free width. \
             Centred across, from the container."
        );
        let two = [kid(1, 0.0, 100.0, 0.0, 1.0), kid(2, 100.0, 300.0, 0.0, 2.0)];
        let own = LayoutItem {
            align_self: Some(AlignItems::End),
            ..grows
        };
        assert_eq!(
            item_readout(&two[0], &two, &own, &centred, &name),
            "Search: grows 1 against Main's 2, so it gets a third of the free width. \
             At the bottom."
        );
        let squeezed = [kid(3, 0.0, 76.0, 160.0, 0.0)];
        assert_eq!(
            item_readout(
                &squeezed[0],
                &squeezed,
                &LayoutItem::default(),
                &centred,
                &name
            ),
            "Label: 160 wanted, squeezed to 76 because it may shrink and the row is too \
             narrow. Centred across, from the container."
        );
    }

    /// The readout names a px max that holds a grower, and under wrap counts only
    /// the growers on its own line.
    /// flip: `item_readout` without its `max` arm → fails at "until its max";
    /// counting growers on every line → fails at "its line alone".
    #[test]
    fn the_item_readout_minds_a_max_and_its_line() {
        let name = |id: NodeId| ["", "Search", "Main", "Label"][id.seq as usize].to_owned();
        let flex = Flex::default();
        let capped = LayoutItem {
            grow: 1.0,
            max_width: Dimension::Px(100.0),
            ..LayoutItem::default()
        };
        let grew = [kid(1, 0.0, 100.0, 40.0, 1.0)];
        assert!(
            item_readout(&grew[0], &grew, &capped, &flex, &name)
                .starts_with("Search: 40 to start, then grows until its max width of 100."),
            "until its max"
        );
        let held = [kid(1, 0.0, 100.0, 100.0, 1.0)];
        assert!(
            item_readout(&held[0], &held, &capped, &flex, &name)
                .starts_with("Search: 100, and may grow, but its max width of 100 holds it"),
            "held by it"
        );
        let wrapped = Flex {
            wrap: mastik_core::container::FlexWrap::Wrap,
            ..Flex::default()
        };
        let mut second = kid(2, 0.0, 200.0, 150.0, 1.0);
        second.rect = mastik_core::kurbo::Rect::new(0.0, 50.0, 200.0, 90.0);
        let lines = [kid(1, 0.0, 200.0, 150.0, 1.0), second];
        let grows = LayoutItem {
            grow: 1.0,
            ..LayoutItem::default()
        };
        assert!(
            item_readout(&lines[0], &lines, &grows, &wrapped, &name)
                .contains("then takes all the free width"),
            "its line alone"
        );
    }

    /// Under wrap, two growers on one line aligned apart across it, so their
    /// boxes do not overlap, still share its free width.
    /// flip: `item_readout` telling lines by cross-axis overlap → fails at "one
    /// line".
    #[test]
    fn growers_aligned_apart_share_their_line() {
        let name = |id: NodeId| ["", "Search", "Main", "Label"][id.seq as usize].to_owned();
        let wrapped = Flex {
            wrap: mastik_core::container::FlexWrap::Wrap,
            ..Flex::default()
        };
        let grows = LayoutItem {
            grow: 1.0,
            ..LayoutItem::default()
        };
        let mut start = kid(1, 0.0, 100.0, 10.0, 1.0);
        start.rect = mastik_core::kurbo::Rect::new(0.0, 0.0, 100.0, 10.0);
        let mut end = kid(2, 100.0, 200.0, 10.0, 1.0);
        end.rect = mastik_core::kurbo::Rect::new(100.0, 30.0, 200.0, 40.0);
        let tall = kid(3, 200.0, 240.0, 40.0, 0.0);
        let kids = [start, end, tall];
        let said = item_readout(&kids[0], &kids, &grows, &wrapped, &name);
        assert!(
            said.contains("grows 1 against Main's 1"),
            "one line: {said}"
        );
    }

    /// In a reversed direction under wrap a line runs from the far end, so
    /// growers laid right to left (or bottom to top) still share one line.
    /// flip: `item_readout` reading a reversed line's start at its near edge →
    /// fails at *"one line, RowReverse"*.
    #[test]
    fn growers_share_a_reversed_line() {
        use mastik_core::container::{FlexDirection, FlexWrap};
        use mastik_core::kurbo::Rect;
        let name = |id: NodeId| ["", "Search", "Main", "Label"][id.seq as usize].to_owned();
        let grows = LayoutItem {
            grow: 1.0,
            ..LayoutItem::default()
        };
        for direction in [FlexDirection::RowReverse, FlexDirection::ColumnReverse] {
            let row = direction == FlexDirection::RowReverse;
            // (along0, across0, along1, across1), turned for a column.
            let r = |a0: f64, c0: f64, a1: f64, c1: f64| match row {
                true => Rect::new(a0, c0, a1, c1),
                false => Rect::new(c0, a0, c1, a1),
            };
            let mut start = kid(1, 0.0, 100.0, 10.0, 1.0);
            start.rect = r(140.0, 0.0, 240.0, 10.0);
            let mut end = kid(2, 0.0, 100.0, 10.0, 1.0);
            end.rect = r(40.0, 30.0, 140.0, 40.0);
            let mut tall = kid(3, 0.0, 40.0, 40.0, 0.0);
            tall.rect = r(0.0, 0.0, 40.0, 40.0);
            let kids = [start, end, tall];
            let flex = Flex {
                direction,
                wrap: FlexWrap::Wrap,
                ..Flex::default()
            };
            let said = item_readout(&kids[0], &kids, &grows, &flex, &name);
            assert!(
                said.contains("grows 1 against Main's 1"),
                "one line, {direction:?}: {said}"
            );
        }
    }

    /// A base size is the basis, else the stored side, held to a px max.
    #[test]
    fn a_base_size_is_the_basis_or_the_stored_side() {
        let rect = NodeKind::Rect {
            size: Size::new(80.0, 30.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let auto = LayoutItem::default();
        assert_eq!(base_size(&rect, &auto, true, Some(400.0), 200.0), 80.0);
        assert_eq!(base_size(&rect, &auto, false, Some(400.0), 200.0), 30.0);
        let basis = LayoutItem {
            basis: Dimension::Percent(25.0),
            max_width: Dimension::Px(90.0),
            ..auto
        };
        assert_eq!(base_size(&rect, &basis, true, Some(400.0), 200.0), 90.0);
    }
}
