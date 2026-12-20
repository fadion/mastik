//! Styles in the inspector (§5.3f, D1038; §15 D1063).
//!
//! The four style slots' cards — Fill, Stroke, Effects and Type (§15 D1068) —
//! wear a `⋯` in their header, always last: *Apply style…*, *Create style…* and
//! *Detach style*. A styled card **collapses to one capsule** — caret,
//! preview, name and a short summary, *Detach* in the summary's place on hover
//! — and opened it shows the card's rows greyed and inert, *Read-only —
//! Detach to edit*: the inspector is the one door that does not detach
//! (D1038 (1)). Its `+` hides while any card in scope is styled, and nothing
//! moves.
//!
//! A style's values change through the browser's *Edit*, which here opens
//! **an edit mode on the style's users** rather than a card inside the browser
//! (§15 D1063): the browser selects them, the card opens live under an *editing*
//! capsule, and the commit door turns its writes into an edit of the style
//! (`style::edit_through`), which the commit writes back onto every user.

use super::Card;
use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use crate::ui;
use eframe::egui;
use mastik_core::style::{self, Style, StyleId, StyleSlot, StyleValue};
use mastik_core::{Brush, Document, NodeId, Operation, Transaction};

/// The capsule's height and its corner — fully rounded, the reference shape.
const CAPSULE_H: f32 = ui::CONTROL_H;
/// The *Apply style* picker's width, fixed: it holds a search field over a list
/// that scrolls, and a field's width does not follow what it filters.
const PICKER_W: f32 = 256.0;
/// The height of the picker's list, which its rows scroll past.
const STYLE_LIST_H: f32 = 300.0;
/// The read-only lock on `ui`: inert and greyed as any disabled control is
/// (D1038 (1)). An `Area` opened from a locked row inherits neither, so a
/// popover takes it itself.
pub(crate) fn lock(ui: &mut egui::Ui) {
    ui.disable();
}

/// How a card's targets stand towards styles in one slot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StyleShown {
    /// None of them is styled here.
    Plain,
    /// Every one is bound to this style.
    One(StyleId),
    /// Every one is styled, not all alike — the styles, in id order.
    Mixed(Vec<StyleId>),
    /// Some are styled and some are not.
    Partial,
}

impl StyleShown {
    pub(crate) fn any(&self) -> bool {
        !matches!(self, StyleShown::Plain)
    }
}

/// Where `targets` stand in `slot`.
pub(crate) fn shown(doc: &Document, targets: &[NodeId], slot: StyleSlot) -> StyleShown {
    let refs: Vec<Option<StyleId>> = targets
        .iter()
        .filter_map(|t| doc.get(*t))
        .map(|n| n.styles().get(slot))
        .collect();
    if refs.is_empty() || refs.iter().all(Option::is_none) {
        return StyleShown::Plain;
    }
    if refs.iter().any(Option::is_none) {
        return StyleShown::Partial;
    }
    let mut ids: Vec<StyleId> = refs.into_iter().flatten().collect();
    ids.sort();
    ids.dedup();
    match ids.as_slice() {
        [one] => StyleShown::One(*one),
        _ => StyleShown::Mixed(ids),
    }
}

/// The `⋯` menu, open under a card's header.
pub(crate) struct StyleMenu {
    slot: StyleSlot,
    targets: Vec<NodeId>,
    under: egui::Rect,
}

/// *Apply style…*'s picker, hung under the card's header.
pub(crate) struct StylePicker {
    slot: StyleSlot,
    targets: Vec<NodeId>,
    under: egui::Rect,
    query: String,
    focus: bool,
    highlight: usize,
}

/// A style just made by *Create style…*, its name being typed in the
/// capsule: `Enter` keeps, `Escape` undoes.
pub(crate) struct StyleNaming {
    pub(crate) style: StyleId,
    text: String,
    focus: bool,
    refusal: Option<String>,
    /// The session's commit count once the create committed: while it stands,
    /// the create is the last step, and `Escape`'s undo is the create's.
    commits: u64,
}

/// What a capsule was asked this frame.
#[derive(Default)]
struct CapsuleOut {
    toggled: bool,
    detach: bool,
}

/// The values a card's targets agree on in `slot`, if they do — what *Create
/// style from this…* makes a style of.
fn agreed(doc: &Document, targets: &[NodeId], slot: StyleSlot) -> Option<StyleValue> {
    // A layer with no layout has no layout value, so a set holding one agrees on
    // none (§15 D1075). As drawn, so two layers bound to different families do
    // not agree on the empty literal they both store (§15 D1077).
    let mut values = targets
        .iter()
        .filter(|t| doc.get(**t).is_some())
        .map(|t| style::value_drawn(doc, *t, slot));
    let first = values.next()??;
    values
        .all(|v| v.is_some_and(|v| v.same_look(&first)))
        .then_some(first)
}

/// A layout's glyph, the one its *Flex layout* / *Grid layout* step wears:
/// [`icon::FLEX_LAYOUT`] in either direction, which the summary names, and
/// [`icon::GRID_LAYOUT`] for a grid.
pub(crate) fn layout_glyph(display: &mastik_core::container::Display) -> &'static str {
    use mastik_core::container::Display;
    match display {
        Display::Flex(_) => icon::FLEX_LAYOUT,
        Display::Grid(_) => icon::GRID_LAYOUT,
    }
}

/// A style's short summary: `1 fill`, `1 · inside`, `2 shadows`.
fn summary(doc: &Document, value: &StyleValue) -> String {
    match value {
        StyleValue::Fills(v) => ui::count(v.len(), "fill"),
        StyleValue::Strokes(v) => match v.as_slice() {
            [one] => format!(
                "{} · {}",
                number(width_shown(doc, one)),
                format!("{:?}", one.align).to_lowercase()
            ),
            v => ui::count(v.len(), "stroke"),
        },
        StyleValue::Effects(v) => {
            use mastik_core::EffectKind as K;
            let shadows = v
                .iter()
                .all(|e| matches!(e.kind, K::DropShadow(_) | K::InnerShadow(_)));
            if shadows && !v.is_empty() {
                ui::count(v.len(), "shadow")
            } else {
                ui::count(v.len(), "effect")
            }
        }
        // `Inter · 16` — the family and the size, what a type style is read by.
        StyleValue::Text(t) => format!("{} · {}", t.font_family, number(t.font_size)),
        // `Column · 12` — the direction and the main-axis gap; a grid its track
        // counts, `Grid · 3 × 2` (§15 D1076).
        StyleValue::Layout(l) => {
            use mastik_core::container::{Display, FlexDirection};
            match &l.display {
                Display::Flex(f) => {
                    // The main axis's gap: a row's column gap (slot 0), a
                    // column's row gap (slot 1), `SpacingVars`' order.
                    let (word, gap, slot) = match f.direction {
                        FlexDirection::Row | FlexDirection::RowReverse => ("Row", f.column_gap, 0),
                        FlexDirection::Column | FlexDirection::ColumnReverse => {
                            ("Column", f.row_gap, 1)
                        }
                    };
                    match l.spacing_vars[slot].is_some() {
                        // A bound gap's literal is its 0: the summary names the
                        // binding rather than a number the layout never lays.
                        true => format!("{word} · bound gap"),
                        false => format!("{word} · {}", number(gap)),
                    }
                }
                Display::Grid(g) => format!(
                    "Grid · {} × {}",
                    g.columns.len().max(1),
                    g.rows.len().max(1)
                ),
            }
        }
        StyleValue::Chart(o) => chart_summary(o),
    }
}

/// A chart style's summary: `Soft · Fade · Dark` — the preset its look is
/// nearest to, and up to two things set past every preset.
fn chart_summary(o: &mastik_core::chart::Options) -> String {
    use mastik_core::chart::{ChartKind, Preset, Theme};
    let mut words = vec![Preset::nearest(ChartKind::Column, o).label()];
    let extras = [
        (o.fade.on, "Fade"),
        (!o.palette_group.is_empty(), "Variables"),
        (o.theme == Theme::Dark, "Dark"),
        (o.theme == Theme::Light, "Light"),
        (!o.text.family.is_empty(), "Own font"),
    ];
    words.extend(extras.into_iter().filter(|e| e.0).map(|e| e.1).take(2));
    words.join(" · ")
}

/// A chart style's first three colours: its *From variables* palette as drawn
/// in the document's default mode, else its palette for the theme it picks.
fn chart_colours(doc: &Document, o: &mastik_core::chart::Options) -> [egui::Color32; 3] {
    use mastik_core::chart::{self, Theme};
    std::array::from_fn(|i| {
        if !o.palette_group.is_empty() {
            let b = &o.palette_group[i % o.palette_group.len()];
            if let Brush::Solid(c) = doc.resolve_brush(NodeId::NOWHERE, b).into_owned() {
                return ui::color_to_egui(c);
            }
        }
        let p = chart::palette(o.palette, o.theme == Theme::Dark);
        let [r, g, b] = p[i % p.len()];
        egui::Color32::from_rgb(r, g, b)
    })
}

/// A stroke style's width as drawn in the document's default mode, the colour's
/// rule in [`preview_colour`]: a bound width's literal is its 0 (§15 D1073), and
/// the summary read `0 · inside` and the ring drew the clamp's 1 over a style
/// whose layers draw its variable's width.
fn width_shown(doc: &Document, s: &mastik_core::Stroke) -> f64 {
    match s.width_var {
        Some(v) => doc.stroke_width_drawn_in(doc.variables(), NodeId::NOWHERE, v),
        None => s.width,
    }
}

/// The colour a fill or stroke style is previewed in — its top visible paint
/// as drawn in the document's default mode, a gradient's first stop.
fn preview_colour(doc: &Document, value: &StyleValue) -> Option<mastik_core::peniko::Color> {
    let brushes: Vec<&mastik_core::BrushSource> = match value {
        StyleValue::Fills(v) => v
            .iter()
            .rev()
            .filter(|f| f.visible)
            .map(|f| &f.brush)
            .collect(),
        StyleValue::Strokes(v) => v
            .iter()
            .rev()
            .filter(|s| s.visible)
            .map(|s| &s.brush)
            .collect(),
        StyleValue::Effects(_)
        | StyleValue::Text(_)
        | StyleValue::Layout(_)
        | StyleValue::Chart(_) => return None,
    };
    let b = brushes.first()?;
    match doc.resolve_brush(NodeId::NOWHERE, b).into_owned() {
        Brush::Solid(c) => Some(c),
        other => crate::panels::paint::stops_of(&other)
            .first()
            .map(|(_, c)| *c),
    }
}

/// A style's preview: a 14×14 swatch for a fill, a ring for a stroke, a small
/// shadowed square for effects, and *Ag* for a text style (§15 D1068)
/// — in the chrome's face, since a document's families are not the UI's fonts.
pub(crate) fn paint_preview(p: &egui::Painter, doc: &Document, style: &Style, rect: egui::Rect) {
    let ink = |a: u8| color::text_a(a);
    match &style.value {
        StyleValue::Fills(_) => {
            // The Fill row's chip (§15 D1082); a style with no colour to show
            // reads as the checkerboard alone.
            let c = preview_colour(doc, &style.value)
                .map_or(egui::Color32::TRANSPARENT, ui::color_to_egui);
            ui::paint_colour_chip(p, rect, c);
        }
        StyleValue::Strokes(v) => {
            let c = preview_colour(doc, &style.value)
                .map(ui::color_to_egui)
                .unwrap_or(ink(178));
            let w = v
                .first()
                .map_or(1.0, |s| width_shown(doc, s).clamp(1.0, 3.0)) as f32;
            p.rect_stroke(rect, 4, egui::Stroke::new(w, c), egui::StrokeKind::Inside);
        }
        StyleValue::Effects(_) => {
            let sq = egui::Rect::from_center_size(rect.center(), egui::vec2(11.0, 11.0));
            p.rect_filled(
                sq.translate(egui::vec2(0.0, 2.0)).expand(1.5),
                4,
                egui::Color32::from_black_alpha(140),
            );
            p.rect_filled(sq, 3, ink(178));
        }
        StyleValue::Text(_) => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Ag",
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::muted(),
            );
        }
        // The display glyph turned with the direction (§15 D1076).
        StyleValue::Layout(l) => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                layout_glyph(&l.display),
                theme::icon_font(13.0),
                theme::text::muted(),
            );
        }
        // Three columns in the style's first three colours, rising and falling
        // as a column chart's do.
        StyleValue::Chart(o) => {
            let colours = chart_colours(doc, o);
            let w = (rect.width() - 2.0 * 1.5) / 3.0;
            for (i, (c, h)) in colours.iter().zip([0.55, 1.0, 0.75]).enumerate() {
                let x = rect.left() + i as f32 * (w + 1.5);
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x, rect.bottom() - rect.height() * h),
                    egui::pos2(x + w, rect.bottom()),
                );
                p.rect_filled(bar, 1, *c);
            }
        }
    }
}

/// A capsule's frame: the fully rounded ground, `hover` lifting it.
fn capsule_ground(
    ui: &mut egui::Ui,
    id: egui::Id,
    sense: egui::Sense,
) -> (egui::Rect, egui::Response) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, CAPSULE_H), egui::Sense::hover());
    let resp = ui.interact(rect, id, sense);
    (rect, resp)
}

/// A styled card's capsule, or the *editing* one: caret, preview, name and
/// summary; on hover, *Detach* — or while editing, *Done* — in the summary's
/// place. The capsule's own click opens or closes the card under it.
fn capsule(
    ui: &mut egui::Ui,
    doc: &Document,
    style: &Style,
    open: bool,
    editing: bool,
) -> CapsuleOut {
    let mut out = CapsuleOut::default();
    let (rect, resp) = capsule_ground(
        ui,
        ui.scope_id().with(("style-capsule", style.id)),
        egui::Sense::click(),
    );
    let chip_id = ui.scope_id().with(("style-capsule-chip", style.id));
    // The keyboard on the capsule or its chip opens it as the pointer does, so `Tab`
    // reaches the chip and keeps it drawn while it holds the focus.
    // Last frame's focus too: on the frame `Tab` leaves the capsule, the chip must
    // already be drawn to be the next stop.
    let keyboard = ui.ctx().memory(|m| {
        m.has_focus(chip_id) || m.has_focus(resp.id) || m.had_focus_last_frame(resp.id)
    });
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect) || keyboard;
    let p = ui.painter();
    p.rect_filled(
        rect,
        CAPSULE_H / 2.0,
        color::text_a(if hovered { 38 } else { 26 }),
    );
    if editing {
        p.rect_stroke(
            rect,
            CAPSULE_H / 2.0,
            egui::Stroke::new(1.0, color::accent_700()),
            egui::StrokeKind::Inside,
        );
    }
    let mid = rect.center().y;
    let mut x = rect.left() + 9.0;
    ui::fold_caret(p, egui::pos2(x, mid), open, theme::text::dim());
    x += ui::FOLD_CARET_PT + 8.0;
    let sw = egui::Rect::from_min_size(egui::pos2(x, mid - 7.0), egui::vec2(14.0, 14.0));
    paint_preview(p, doc, style, sw);
    x += 14.0 + 8.0;

    // The right-hand end: the summary at rest, the chip on hover.
    let chip_label = if editing { "Done" } else { "Detach" };
    let chip_glyph = if editing {
        icon::CHECK
    } else {
        icon::LINK_BREAK
    };
    let font = egui::FontId::proportional(ui::CAPTION_PT);
    let chip_w = p
        .layout_no_wrap(chip_label.into(), font.clone(), theme::text::strong())
        .size()
        .x
        + 11.0
        + 5.0
        + 16.0;
    let chip = egui::Rect::from_min_size(
        egui::pos2(rect.right() - 4.0 - chip_w, mid - 10.0),
        egui::vec2(chip_w, 20.0),
    );
    let tail = if editing {
        "editing".to_string()
    } else {
        summary(doc, &style.value)
    };
    let tail_w = p
        .layout_no_wrap(tail.clone(), font.clone(), theme::text::dim())
        .size()
        .x;
    let name_right = if hovered {
        chip.left() - 6.0
    } else {
        rect.right() - 4.0 - 6.0 - tail_w - 6.0
    };
    let font_name = egui::FontId::proportional(ui::CONTROL_PT);
    let (name, cut) = ui::cut_line(
        p,
        &style.name,
        font_name,
        theme::text::strong(),
        name_right - x,
    );
    p.galley(
        egui::pos2(x, mid - name.size().y / 2.0),
        name,
        theme::text::strong(),
    );
    if hovered {
        let target = ui.interact(chip, chip_id, egui::Sense::click());
        let p = ui.painter();
        p.rect_filled(
            chip,
            10.0,
            color::text_a(if target.hovered() { 48 } else { 36 }),
        );
        p.text(
            egui::pos2(chip.left() + 8.0 + 5.5, mid),
            egui::Align2::CENTER_CENTER,
            chip_glyph,
            theme::icon_font(11.0),
            theme::text::muted(),
        );
        p.text(
            egui::pos2(chip.left() + 8.0 + 11.0 + 5.0, mid),
            egui::Align2::LEFT_CENTER,
            chip_label,
            font,
            theme::text::strong(),
        );
        if target.clicked() {
            out.detach = true;
            return out;
        }
    } else {
        ui.painter().text(
            egui::pos2(rect.right() - 4.0 - 6.0, mid),
            egui::Align2::RIGHT_CENTER,
            tail,
            font,
            theme::text::dim(),
        );
    }
    out.toggled = ui::say_whole_if_cut(resp, cut, &style.name).clicked();
    out
}

/// The capsule over several layers styled differently: no caret, a split
/// swatch, *Mixed* and the count, its tooltip naming them.
fn mixed_capsule(ui: &mut egui::Ui, doc: &Document, styles: &[StyleId]) {
    let (rect, resp) = capsule_ground(ui, ui.scope_id().with("style-mixed"), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CAPSULE_H / 2.0, color::text_a(26));
    let mid = rect.center().y;
    let x = rect.left() + 9.0;
    let sw = egui::Rect::from_min_size(egui::pos2(x, mid - 7.0), egui::vec2(14.0, 14.0));
    let found: Vec<&Style> = styles.iter().filter_map(|s| doc.styles().get(*s)).collect();
    if let [a, b, ..] = found.as_slice() {
        let (l, r) = sw.split_left_right_at_fraction(0.5);
        paint_preview(&p.with_clip_rect(l), doc, a, sw);
        paint_preview(&p.with_clip_rect(r), doc, b, sw);
    }
    p.text(
        egui::pos2(x + 22.0, mid),
        egui::Align2::LEFT_CENTER,
        "Mixed",
        egui::FontId::proportional(ui::CONTROL_PT),
        theme::text::muted(),
    );
    p.text(
        egui::pos2(rect.right() - 10.0, mid),
        egui::Align2::RIGHT_CENTER,
        format!("{} styles", styles.len()),
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::dim(),
    );
    let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
    resp.on_hover_text(names.join("\n"));
}

/// The footer under a read-only card, and under one being edited: a plain
/// notice.
fn footer(ui: &mut egui::Ui, glyph: &str, text: &str) {
    ui::note_line(ui, glyph, theme::text::dim(), text, None);
}

impl MastikApp {
    /// A style slot's card: [`MastikApp::panel_full`] with its `⋯`, and, while its
    /// targets are styled, the capsule in place of the rows — the
    /// rows themselves `body`. Answers whether the header's `+` was pressed,
    /// which a styled card never offers.
    pub(super) fn style_card(
        &mut self,
        ui: &mut egui::Ui,
        card: Card,
        slot: StyleSlot,
        targets: &[NodeId],
        action: Option<ui::HeadAction>,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> bool {
        self.style_card_live(ui, card, slot, targets, action, false, body, |_, _| {})
    }

    /// [`Self::style_card`] whose rows stay **live** under a styled capsule when
    /// `live` — the Type card over a live session's selection (§15 D1068): its
    /// writes there are spans, the text's own marks over the style, which keep
    /// the style (§15 D1067), so the inspector still detaches nothing.
    ///
    /// `tail` is the card's rows **the style does not hold**, drawn live under
    /// whatever `body` is in — the Type card's alignment row and its popup's
    /// opener, since a text style holds the character defaults and not the
    /// paragraph or the box (§15 D1067). Without it a styled card would lock
    /// fields its style never writes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn style_card_live(
        &mut self,
        ui: &mut egui::Ui,
        card: Card,
        slot: StyleSlot,
        targets: &[NodeId],
        action: Option<ui::HeadAction>,
        live: bool,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
        tail: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> bool {
        self.style_card_parts(ui, card, slot, targets, action, live, |_, _| {}, body, tail)
    }

    /// [`Self::style_card_live`] with `head`, rows the style does not hold drawn
    /// live **above** the capsule — the Chart card's type, which a chart style
    /// never carries and which leads the card styled or not.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn style_card_parts(
        &mut self,
        ui: &mut egui::Ui,
        card: Card,
        slot: StyleSlot,
        targets: &[NodeId],
        action: Option<ui::HeadAction>,
        live: bool,
        head: impl FnOnce(&mut Self, &mut egui::Ui),
        body: impl FnOnce(&mut Self, &mut egui::Ui),
        tail: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> bool {
        let state = shown(&self.session.doc, targets, slot);
        let editing = matches!(state, StyleShown::One(s) if self.session.style_edit == Some(s));
        // The `+` hides while any card in scope is styled, and nothing moves:
        // the `⋯` keeps its corner.
        let action = if state.any() && !editing {
            None
        } else {
            action
        };
        let clicks = self.panel_full(ui, card, None, action, None, true, None, |app, ui| {
            head(app, ui);
            app.style_rows(ui, &state, slot, targets, editing, live, body);
            tail(app, ui);
        });
        if clicks.more
            && let Some(under) = clicks.more_rect
        {
            // **The `⋯` toggles its menu** (§15 D1087): a second click on it
            // closes what the first opened. The menu's own press-away test spares
            // the button, so without this the click only opened it again.
            let open = self
                .vars
                .style_menu
                .as_ref()
                .is_some_and(|m| m.slot == slot && m.targets == targets);
            self.vars.style_menu = (!open).then(|| StyleMenu {
                slot,
                targets: targets.to_vec(),
                under,
            });
        }
        clicks.acted
    }

    /// The rows a style card draws for `state`: the capsule and its greyed,
    /// editing or live rows, the mixed capsule, or `body` plain.
    #[allow(clippy::too_many_arguments)]
    fn style_rows(
        &mut self,
        ui: &mut egui::Ui,
        state: &StyleShown,
        slot: StyleSlot,
        targets: &[NodeId],
        editing: bool,
        live: bool,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let app = self;
        match state {
            StyleShown::One(s) => {
                let Some(style) = app.session.doc.styles().get(*s).cloned() else {
                    return;
                };
                if app
                    .vars
                    .style_naming
                    .as_ref()
                    .is_some_and(|n| n.style == *s)
                {
                    app.naming_capsule(ui, &style);
                    return;
                }
                let open = editing || live || app.vars.style_open.contains(&slot);
                let out = capsule(ui, &app.session.doc, &style, open, editing);
                if out.detach {
                    if editing {
                        app.session.style_edit = None;
                    } else {
                        app.detach_styles(slot, targets);
                    }
                    return;
                }
                if out.toggled && !editing && !app.vars.style_open.remove(&slot) {
                    app.vars.style_open.insert(slot);
                }
                if !open {
                    return;
                }
                ui.add_space(2.0);
                if editing && !live {
                    body(app, ui);
                    let n = style::users(&app.session.doc, *s).len();
                    let what = match n {
                        1 => "Changes reach its 1 layer as you type".to_string(),
                        n => format!("Changes reach its {n} layers as you type"),
                    };
                    footer(ui, icon::INFO, &what);
                } else if live {
                    // Over a selection — under an *Edit* too: what the rows
                    // write there is the one layer's spans, which `edit_through`
                    // passes by, so the edit's footer would promise a reach
                    // they do not have.
                    body(app, ui);
                    footer(ui, icon::INFO, "Styles the selection — the style stays");
                } else {
                    // Greyed and inert — the inspector's read-only door (D1038
                    // (1)); a bound variable inside still draws its chip.
                    ui.scope(|ui| {
                        lock(ui);
                        body(app, ui);
                    });
                    footer(ui, icon::LOCK_SIMPLE, "From the style · Detach to edit");
                }
            }
            StyleShown::Mixed(list) => mixed_capsule(ui, &app.session.doc, list),
            // Some styled and some not: the rows greyed and inert, as a
            // styled card's are — the inspector is the one door that does
            // not detach (D1038 (1)); the `⋯` detaches or applies to them all.
            StyleShown::Partial => {
                ui.scope(|ui| {
                    lock(ui);
                    body(app, ui);
                });
                footer(ui, icon::LOCK_SIMPLE, "From the style · Detach to edit");
            }
            StyleShown::Plain => body(app, ui),
        }
    }

    /// The naming capsule: the new style's name being typed, the capsule wearing
    /// the typing edge; `Enter` keeps the name, `Escape` undoes the create.
    fn naming_capsule(&mut self, ui: &mut egui::Ui, style: &Style) {
        let Some(mut n) = self.vars.style_naming.take() else {
            return;
        };
        let (rect, _) =
            capsule_ground(ui, ui.scope_id().with("style-naming"), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CAPSULE_H / 2.0, color::text_a(26));
        // `ui::typing_edge`'s ink at the capsule's own round corner, which
        // `typing_edge` (a field's corner) would not follow; a refused name rings
        // it as any refused field is (`ui::refused_stroke`).
        let edge = match n.refusal {
            Some(_) => ui::refused_stroke(),
            None => egui::Stroke::new(1.0, color::accent_700()),
        };
        p.rect_stroke(rect, CAPSULE_H / 2.0, edge, egui::StrokeKind::Inside);
        let mid = rect.center().y;
        let sw = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 12.0, mid - 7.0),
            egui::vec2(14.0, 14.0),
        );
        paint_preview(p, &self.session.doc, style, sw);
        // **The capsule's whole height, its row centred in it**: `place`
        // stretches the edit over the box, and padding that is the edit's takes
        // a press anywhere on it.
        // `place`, not `put`: the capsule is allocated already.
        let font = egui::FontId::proportional(ui::CONTROL_PT);
        let field = egui::Rect::from_min_max(
            egui::pos2(sw.right() + 8.0, rect.top()),
            egui::pos2(rect.right() - 12.0, rect.bottom()),
        );
        let id = ui.scope_id().with(("style-naming-field", style.id));
        let pad = ui::edit_frame(ui, &font, field.height(), 0.0);
        // A refused name in the error colour, as every refused field's text is.
        let ink = match n.refusal {
            Some(_) => color::error(),
            None => theme::text::strong(),
        };
        let edit = ui.place(
            field,
            pad.single_line(&mut n.text)
                .id(id)
                .font(font)
                .text_color(ink),
        );
        if n.focus {
            edit.request_focus();
            n.focus = false;
        }
        let (enter, escape) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if escape {
            // `Escape` undoes the create, as `escape_styles` does: only while it
            // is still the last step, so an agent's edit landed this frame stays.
            if self.session.commits() == n.commits {
                self.undo();
            }
            return;
        }
        if let Some(why) = &n.refusal {
            ui::field_refusal(ui, why);
        } else {
            ui.label(
                egui::RichText::new(crate::input::keys("Enter to create · Esc to cancel"))
                    .size(ui::CAPTION_PT)
                    .color(theme::text::dim()),
            );
        }
        if enter || edit.lost_focus() {
            match style::rename_ops(self.session.doc.styles(), style.id, &n.text) {
                Err(why) => {
                    n.refusal = Some(why);
                    n.focus = true;
                    self.vars.style_naming = Some(n);
                }
                Ok(ops) if !ops.is_empty() => {
                    self.session.name_step("Rename style", icon::CURSOR_TEXT);
                    self.commit_edit(Transaction(ops));
                }
                Ok(_) => {}
            }
            return;
        }
        self.vars.style_naming = Some(n);
    }

    /// Detach `targets`' `slot` from whatever style each is bound to, their
    /// values kept — the capsule's *Detach* and the menu's *Detach style*.
    fn detach_styles(&mut self, slot: StyleSlot, targets: &[NodeId]) {
        let doc = &self.session.doc;
        let ops: Vec<Operation> = targets
            .iter()
            .filter(|t| doc.get(**t).is_some_and(|n| n.styles().get(slot).is_some()))
            .map(|t| style::bind_op(*t, slot, None))
            .collect();
        if !ops.is_empty() {
            self.session.name_step("Detach style", icon::LINK_BREAK);
            self.commit_edit(Transaction(ops));
        }
    }

    /// The operations applying `s` to `targets`, and the values the commit will
    /// write beside them — what the picker's highlight previews.
    fn apply_tx(
        &self,
        s: StyleId,
        slot: StyleSlot,
        targets: &[NodeId],
        preview: bool,
    ) -> Transaction {
        let mut ops: Vec<Operation> = targets
            .iter()
            .map(|t| style::bind_op(*t, slot, Some(s)))
            .collect();
        let doc = &self.session.doc;
        if preview && let Some(st) = doc.styles().get(s) {
            ops.extend(
                targets
                    .iter()
                    .filter_map(|t| doc.get(*t))
                    .flat_map(|n| st.value.write_ops(n)),
            );
        }
        Transaction(ops)
    }

    /// *Create style…*: the agreed list made a style under a
    /// free name, every target bound to it, and the capsule opened on its name.
    fn create_style(&mut self, slot: StyleSlot, targets: &[NodeId]) {
        let Some(&from) = targets.first() else { return };
        let base = format!("{} style", slot.title());
        let name = style::free_name(self.session.doc.styles(), slot, &base);
        let id = self.session.ids.mint_style();
        let Some(ops) = style::create_ops(&self.session.doc, id, &name, from, slot, targets) else {
            return;
        };
        self.session.name_step("Create style", icon::PLUS_SQUARE);
        if self.commit_edit(Transaction(ops)) {
            // Open, or the name is typed in a card nobody can see.
            self.open_paint_panel(Card::of_slot(slot));
            self.vars.style_naming = Some(StyleNaming {
                style: id,
                text: name,
                focus: true,
                refusal: None,
                commits: self.session.commits(),
            });
        }
    }

    /// The `⋯` menu and the *Apply style…* picker, drawn over everything.
    pub(crate) fn style_popups_ui(&mut self, ctx: &egui::Context) {
        // An edit whose style is gone, or none of whose users is selected any
        // more, is over.
        if let Some(s) = self.session.style_edit {
            let doc = &self.session.doc;
            let users = style::users(doc, s);
            let selected = self.session.selection.ids();
            // Every selected layer a user: one that is not would read the card
            // as *Partial* while the door still turned its writes into the
            // style's.
            if doc.styles().get(s).is_none()
                || selected.is_empty()
                || !selected.iter().all(|n| users.contains(n))
            {
                self.session.style_edit = None;
            }
        }
        // A naming is over once its style is gone, or once anything else has
        // committed — a refused name left behind while the user went on to
        // edit elsewhere, whose `Escape` would otherwise undo that edit.
        if let Some(n) = &self.vars.style_naming
            && (self.session.doc.styles().get(n.style).is_none()
                || self.session.commits() != n.commits)
        {
            self.vars.style_naming = None;
        }
        self.style_menu_ui(ctx);
        self.style_picker_ui(ctx);
    }

    fn style_menu_ui(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.vars.style_menu.take() else {
            return;
        };
        let doc = &self.session.doc;
        let state = shown(doc, &menu.targets, menu.slot);
        let n = menu.targets.len();
        let styled = menu
            .targets
            .iter()
            .filter(|t| {
                doc.get(**t)
                    .is_some_and(|x| x.styles().get(menu.slot).is_some())
            })
            .count();
        let apply = match n {
            1 => "Apply style…".to_string(),
            n => format!("Apply style to {n} layers…"),
        };
        // Create is the agreed list's — off over several styles or a mix.
        let can_create = match &state {
            StyleShown::Plain => agreed(doc, &menu.targets, menu.slot).is_some(),
            StyleShown::One(_) => true,
            StyleShown::Mixed(_) | StyleShown::Partial => false,
        };
        // Every row names how many layers it acts on — *Create* too, which
        // binds them all. One layer's rows are the maintainer's shorter words,
        // *Create style* and *Create style as a copy* (§15 D1086).
        let create = match (&state, n) {
            (StyleShown::One(_), 1) => "Create style as a copy…".to_string(),
            (StyleShown::One(_), n) => format!("Create style from these {n} as a copy…"),
            (_, 1) => "Create style…".to_string(),
            (_, n) => format!("Create style from these {n} layers…"),
        };
        let detach = match (n, styled) {
            (1, _) | (_, 0) => "Detach style".to_string(),
            (_, 1) => "Detach style from 1 layer".to_string(),
            (_, k) => format!("Detach style from {k} layers"),
        };
        let rows = [
            (apply.as_str(), None),
            (create.as_str(), None),
            (detach.as_str(), None),
        ];
        let menu_w = ui::menu_card_width(ctx, &rows, true, ui::MENU_PAD, 0.0);
        let size = egui::vec2(menu_w, ui::menu_height(3, 0));
        // Right edge 8pt past the `⋯`, placed as a dropdown from that span so short
        // of room below it opens above the header instead of over it.
        let right = menu.under.right() + 8.0;
        let head = egui::Rect::from_x_y_ranges(right - menu_w..=right, menu.under.y_range());
        let pos = ui::dropdown_place(ctx, head, size, ui::PopupGap::Menu);
        let mut act: Option<u8> = None;
        let rect = egui::Area::new(egui::Id::unique("style-card-menu"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui::menu_frame(ui::MENU_PAD).show(ui, |ui| {
                    ui.set_width(ui::menu_inner_w(menu_w, ui::MENU_PAD));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let a =
                        ui::menu_row(ui, ui::MenuRow::new(icon::SWATCHES, &apply), ui::MENU_ROW_H);
                    if a.clicked() {
                        act = Some(0);
                    }
                    let c = ui::menu_row(
                        ui,
                        ui::MenuRow::new(icon::PLUS_SQUARE, &create).enabled(can_create),
                        ui::MENU_ROW_H,
                    );
                    if c.clicked() && can_create {
                        act = Some(1);
                    }
                    let d = ui::menu_row(
                        ui,
                        ui::MenuRow::new(icon::LINK_BREAK, &detach).enabled(styled > 0),
                        ui::MENU_ROW_H,
                    );
                    if d.clicked() && styled > 0 {
                        act = Some(2);
                    }
                });
            })
            .response
            .rect;
        match act {
            Some(0) => {
                self.vars.style_picker = Some(StylePicker {
                    slot: menu.slot,
                    targets: menu.targets,
                    under: menu.under,
                    query: String::new(),
                    focus: true,
                    highlight: 0,
                });
            }
            Some(1) => self.create_style(menu.slot, &menu.targets),
            Some(2) => self.detach_styles(menu.slot, &menu.targets),
            _ => {
                let away = ctx.input(|i| {
                    i.pointer.any_pressed()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|p| !rect.contains(p) && !menu.under.contains(p))
                });
                if !away {
                    self.vars.style_menu = Some(menu);
                }
            }
        }
    }

    fn style_picker_ui(&mut self, ctx: &egui::Context) {
        let Some(mut pk) = self.vars.style_picker.take() else {
            return;
        };
        let doc = &self.session.doc;
        let query = pk.query.trim().to_lowercase();
        // Grouped by the path before the last `/`, groups and rows by name.
        let mut rows: Vec<&Style> = doc
            .styles()
            .of_slot(pk.slot)
            .filter(|s| query.is_empty() || s.name.to_lowercase().contains(&query))
            .collect();
        // *Kit groups last* (§15 D1065): the document's own, then each kit's
        // under its name, then its id, so two kits of one name never interleave.
        let kit_of = |s: &Style| {
            s.kit()
                .map(|k| (super::binding::kit_name(doc, k), k.to_string()))
        };
        rows.sort_by(|a, b| {
            let g = |s: &Style| s.name.rsplit_once('/').map(|(g, _)| g.to_string());
            kit_of(a)
                .cmp(&kit_of(b))
                .then(g(a).cmp(&g(b)))
                .then(a.name.cmp(&b.name))
        });
        // Counted as the browser counts: a kit's frozen mains are not users.
        let counts: Vec<usize> = rows
            .iter()
            .map(|s| {
                style::users(doc, s.id)
                    .into_iter()
                    .filter(|u| !doc.in_vault(*u))
                    .count()
            })
            .collect();
        pk.highlight = pk.highlight.min(rows.len().saturating_sub(1));
        let (up, down, enter, escape) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        // The search holds the keyboard, so the app's `Escape` ladder never hears
        // the key while it does — the picker answers it here, in one press.
        if escape {
            self.session.clear_gesture_preview();
            return;
        }
        if down && pk.highlight + 1 < rows.len() {
            pk.highlight += 1;
        }
        if up {
            pk.highlight = pk.highlight.saturating_sub(1);
        }
        let mut pick: Option<StyleId> = enter
            .then(|| rows.get(pk.highlight).map(|s| s.id))
            .flatten();
        // Placed as a dropdown, from the head's span at the picker's width, so short
        // of room below it opens above the head instead of over it.
        let left = menu_left(pk.under);
        let head = egui::Rect::from_x_y_ranges(left..=left + PICKER_W, pk.under.y_range());
        let pos = ui::dropdown_place(
            ctx,
            head,
            egui::vec2(PICKER_W, STYLE_LIST_H + 40.0),
            ui::PopupGap::Menu,
        );
        let slot_word = pk.slot.title().to_lowercase();
        let rect = egui::Area::new(egui::Id::unique("style-picker"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::MENU_PAD).show(ui, |ui| {
                    ui.set_width(ui::menu_inner_w(PICKER_W, ui::MENU_PAD));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let search = ui::search_box(
                        ui,
                        egui::vec2(ui.available_width(), ui::CONTROL_H),
                        &mut pk.query,
                        &format!("Search {slot_word} styles"),
                        egui::Id::unique("style-picker-search"),
                    );
                    if pk.focus {
                        search.request_focus();
                        pk.focus = false;
                    }
                    ui.add_space(4.0);
                    if rows.is_empty() {
                        let text = if doc.styles().of_slot(pk.slot).next().is_none() {
                            format!("No {slot_word} styles yet")
                        } else {
                            "No styles match".to_string()
                        };
                        let note = ui::empty_note(ui, &text);
                        // The list's room, so the next search's rows fit.
                        let gap = ui.spacing().item_spacing.y;
                        ui.add_space((STYLE_LIST_H - note.rect.height() - gap).max(0.0));
                        return;
                    }
                    // One height whatever the search matches: an egui popup can
                    // shrink but never grows back.
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(STYLE_LIST_H)
                        .min_scrolled_height(STYLE_LIST_H)
                        .show(ui, |ui| {
                            let mut last_group: Option<(Option<&str>, Option<&str>)> = None;
                            let mut last_kit: Option<&str> = None;
                            for (i, s) in rows.iter().enumerate() {
                                let (group, leaf) = match s.name.rsplit_once('/') {
                                    Some((g, l)) => (Some(g), l),
                                    None => (None, s.name.as_str()),
                                };
                                if let Some(k) = s.kit()
                                    && last_kit != Some(k)
                                {
                                    last_kit = Some(k);
                                    super::binding::kit_header(
                                        ui,
                                        &super::binding::kit_name(doc, k),
                                        ui.available_width(),
                                    );
                                }
                                if last_group != Some((s.kit(), group)) {
                                    last_group = Some((s.kit(), group));
                                    if let Some(g) = group {
                                        let w = ui.available_width();
                                        super::binding::face_header(ui, g, w);
                                    }
                                }
                                let (r, resp) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), ui::MENU_ROW_H),
                                    egui::Sense::click(),
                                );
                                if resp.hovered()
                                    && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO)
                                {
                                    pk.highlight = i;
                                }
                                let p = ui.painter();
                                ui::list_row_ground(p, r, i == pk.highlight, resp.hovered());
                                let sw = egui::Rect::from_min_size(
                                    egui::pos2(r.left() + 8.0, r.center().y - 7.0),
                                    egui::vec2(14.0, 14.0),
                                );
                                paint_preview(p, doc, s, sw);
                                let count = p.text(
                                    egui::pos2(r.right() - 8.0, r.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    counts[i].to_string(),
                                    egui::FontId::proportional(ui::CAPTION_PT),
                                    theme::text::faint(),
                                );
                                // Short of the count, so a long name never runs under it.
                                let x = sw.right() + 8.0;
                                let (name, cut) = ui::cut_line(
                                    p,
                                    leaf,
                                    egui::FontId::proportional(ui::SMALL_PT),
                                    theme::text::strong(),
                                    count.left() - 8.0 - x,
                                );
                                let at = egui::pos2(x, r.center().y - name.size().y / 2.0);
                                p.galley(at, name, theme::text::strong());
                                let resp = match (cut, s.description.is_empty()) {
                                    (false, true) => resp,
                                    (false, false) => resp.on_hover_text(&s.description),
                                    (true, true) => resp.on_hover_text(leaf),
                                    (true, false) => {
                                        resp.on_hover_text(format!("{leaf}\n{}", s.description))
                                    }
                                };
                                if resp.clicked() {
                                    pick = Some(s.id);
                                }
                            }
                            ui::keep_focus_in_view(ui);
                        });
                });
            })
            .response
            .rect;
        if let Some(s) = pick {
            self.session.clear_gesture_preview();
            let tx = self.apply_tx(s, pk.slot, &pk.targets, false);
            self.session.name_step("Apply style", icon::SWATCHES);
            self.commit_edit(tx);
            // A text style applied over a live session writes its node's defaults
            // in the commit (`style::settle`), which the editor's layout cannot
            // see: re-open it on them, the editor's spans kept (§15 D1068).
            if pk.slot == StyleSlot::Text
                && self
                    .doc_now
                    .text
                    .as_ref()
                    .is_some_and(|t| pk.targets.contains(&t.id))
            {
                self.text_session_restyled();
                self.preview_session();
            }
            return;
        }
        let away = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))
        });
        if away {
            self.session.clear_gesture_preview();
            return;
        }
        // The highlighted row previews on the canvas.
        match rows.get(pk.highlight) {
            Some(s) => {
                let tx = self.apply_tx(s.id, pk.slot, &pk.targets, true);
                self.session.set_preview(&tx);
            }
            None => self.session.clear_gesture_preview(),
        }
        self.vars.style_picker = Some(pk);
    }

    /// `Escape` over the styles' chrome, one thing a press: the picker, the
    /// menu, a name being typed (undone), an edit. Whether it took the key.
    pub(crate) fn escape_styles(&mut self) -> bool {
        if self.vars.style_picker.take().is_some() {
            self.session.clear_gesture_preview();
            return true;
        }
        if self.vars.style_menu.take().is_some() {
            return true;
        }
        if let Some(n) = self.vars.style_naming.take() {
            // The create's undo only while it is still the last step.
            if self.session.commits() == n.commits {
                self.undo();
            }
            return true;
        }
        self.session.style_edit.take().is_some()
    }

    /// The browser's *Edit* (§15 D1063): select the style's users and open
    /// their card on the style, live.
    pub(crate) fn edit_style(&mut self, s: StyleId) {
        let users = style::users(&self.session.doc, s);
        // A kit's style is edited in its kit (§15 D1065): read-only here, as its
        // vendored mains are.
        let kits = self
            .session
            .doc
            .styles()
            .get(s)
            .is_some_and(|st| st.origin.is_some());
        if users.is_empty() || kits {
            return;
        }
        let slot = self.session.doc.styles().get(s).map(Style::slot);
        // Every user on this page, a text style's too: the Type card draws over
        // several text layers. A selection never spans pages, so a style used only
        // elsewhere arms nothing and says where its users are.
        if !self.select_on_page(users) {
            return;
        }
        self.session.style_edit = Some(s);
        if let Some(slot) = slot {
            self.vars.style_open.insert(slot);
        }
    }
}

/// `x` to two places, its trailing zeros dropped: `1`, `1.5`, `0.25`.
fn number(x: f64) -> String {
    crate::ui::number_text(x)
}

/// The picker's left edge: under the card, its right edge at the `⋯`'s.
fn menu_left(under: egui::Rect) -> f32 {
    under.right() - PICKER_W + 8.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::item::Keyed;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::peniko::Color;
    use mastik_core::{Fill, IdSource, NodeKind};

    const RED: Color = Color::from_rgba8(200, 30, 30, 255);
    const GREEN: Color = Color::from_rgba8(20, 200, 40, 255);

    /// Two red 80×60 rects, the first selected.
    fn app(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let mut ops = Vec::new();
        for id in [a, b] {
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(80.0, 60.0),
                    corner_radii: RoundedRectRadii::from_single_radius(0.0),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
            ops.push(Operation::SetFills {
                id,
                fills: vec![Keyed::new(
                    ids.mint_item(),
                    Fill {
                        brush: Brush::Solid(RED).into(),
                        visible: true,
                    },
                )],
            });
        }
        doc.apply(&Transaction(ops)).expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a]);
        (app, a, b)
    }

    /// One frame of the inspector and the styles' popups, its shapes returned.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |_| {
            app.inspector_panel(ctx);
            app.style_popups_ui(ctx);
        })
        .shapes
    }

    fn drawn(shapes: &[egui::epaint::ClippedShape], s: &str) -> bool {
        fn find(shape: &egui::Shape, s: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text() == s,
                egui::Shape::Vec(v) => v.iter().any(|x| find(x, s)),
                _ => false,
            }
        }
        shapes.iter().any(|c| find(&c.shape, s))
    }

    fn fill_colour(app: &MastikApp, id: NodeId) -> Brush {
        app.session.doc.get(id).unwrap().paint().fills[0]
            .brush
            .literal()
            .cloned()
            .unwrap()
    }

    fn fill_style(app: &MastikApp, id: NodeId) -> Option<StyleId> {
        app.session.doc.get(id).unwrap().styles().fills
    }

    /// **A styled Fill card is its capsule, and *Detach* keeps the values**:
    /// after *Create style…*, the card draws the style's name and its summary
    /// where the rows were, and detaching leaves the red.
    #[test]
    fn a_styled_card_draws_its_capsule_and_detaching_keeps_its_values() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        let s = fill_style(&app, a).expect("bound by the create");
        assert_eq!(app.session.doc.styles().get(s).unwrap().name, "Fill style");
        app.vars.style_naming = None;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&ctx, &mut app, vec![]);
        }
        assert!(drawn(&shapes, "1 fill"), "the capsule's summary is drawn");
        app.detach_styles(StyleSlot::Fills, &[a]);
        assert_eq!(fill_style(&app, a), None);
        assert_eq!(fill_colour(&app, a), Brush::Solid(RED));
        // Asked for, so no status.
        assert!(!app.session.status().text.starts_with("Detached"));
        let shapes = frame(&ctx, &mut app, vec![]);
        assert!(!drawn(&shapes, "1 fill"), "the plain card is back");
    }

    /// **The Container card is a style card** (§15 D1075, D1076): a column
    /// frame's layout made a style through *Create style…*, the card
    /// draws its capsule — *Column · 6* — where the rows were; applied to a plain
    /// frame it gives it the column; detached, the frame keeps it.
    ///
    /// Flip, run: `inspector_container` drawn through `self.panel` again (no
    /// `style_card`) fails *"the capsule's summary is drawn"*.
    #[test]
    fn the_container_card_is_a_layout_style_card() {
        use mastik_core::container::{Display, Flex, FlexDirection};
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x5F);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let mut ops = Vec::new();
        for (i, id) in [a, b].into_iter().enumerate() {
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Artboard {
                    size: Size::new(120.0, 120.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        ops.push(Operation::SetDisplay {
            id: a,
            display: Some(Display::Flex(Flex {
                direction: FlexDirection::Column,
                row_gap: 6.0,
                ..Default::default()
            })),
        });
        doc.apply(&Transaction(ops)).expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a]);
        let layout = |app: &MastikApp, id| app.session.doc.get(id).unwrap().styles().layout;

        app.create_style(StyleSlot::Layout, &[a]);
        let s = layout(&app, a).expect("bound by the create");
        app.vars.style_naming = None;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&ctx, &mut app, vec![]);
        }
        assert!(
            drawn(&shapes, "Column · 6"),
            "the capsule's summary is drawn"
        );

        assert!(app.commit_edit(Transaction(vec![style::bind_op(
            b,
            StyleSlot::Layout,
            Some(s)
        )])));
        assert_eq!(
            app.session.doc.get(b).unwrap().display(),
            app.session.doc.get(a).unwrap().display(),
            "b takes the column"
        );
        app.detach_styles(StyleSlot::Layout, &[b]);
        assert_eq!(layout(&app, b), None);
        assert!(
            app.session.doc.get(b).unwrap().display().is_some(),
            "and keeps it"
        );
    }

    /// **`Escape` while the new style's name is typed undoes the create**.
    #[test]
    fn escape_on_a_new_styles_name_undoes_the_create() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        assert!(app.vars.style_naming.is_some());
        assert!(app.escape_styles());
        assert!(app.session.doc.styles().is_empty(), "the create is undone");
        assert_eq!(fill_style(&app, a), None);
    }

    /// **The browser's *Edit* makes a card's write an edit of the style, which
    /// reaches every user** (§15 D1063). Outside the edit the same write detaches
    /// the one layer.
    ///
    /// Flip, run: the commit door's `edit_through` dropped fails at *"b follows
    /// the edit"* — `a` detached and green, `b` still the style's red.
    #[test]
    fn an_edit_of_a_styles_user_edits_the_style() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a, b]);
        app.vars.style_naming = None;
        let s = fill_style(&app, a).unwrap();
        app.edit_style(s);
        assert_eq!(app.session.selection.ids().len(), 2, "its users selected");
        let mut fills = app.session.doc.get(a).unwrap().paint().fills.clone();
        fills[0].value.brush = Brush::Solid(GREEN).into();
        assert!(app.commit_edit(Transaction(vec![Operation::SetFills {
            id: a,
            fills: fills.clone(),
        }])));
        assert_eq!(
            fill_colour(&app, b),
            Brush::Solid(GREEN),
            "b follows the edit"
        );
        assert_eq!(fill_style(&app, a), Some(s), "a stays styled");
        // A selection holding a layer that does not use the style ends the edit.
        let c = app.session.ids.mint();
        let root = app.session.doc.first_page();
        assert!(app.commit_edit(Transaction(vec![Operation::CreateNode {
            id: c,
            parent: root,
            index: 0,
            kind: NodeKind::Ellipse {
                size: Size::new(10.0, 10.0),
                arc: mastik_core::EllipseArc::default(),
            },
            transform: None,
            name: None,
        }])));
        app.session.selection.set(vec![a, b, c]);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.session.style_edit, None, "a non-user selected ends it");
        fills[0].value.brush = Brush::Solid(RED).into();
        app.commit_edit(Transaction(vec![Operation::SetFills { id: a, fills }]));
        assert_eq!(fill_style(&app, a), None);
        assert_eq!(fill_colour(&app, b), Brush::Solid(GREEN));
        // And says so, as a door's detach does (D1038 (2)).
        assert_eq!(app.session.status().text, "Detached Fill style");
    }

    /// **`Escape` closes the picker in one press, its preview with it**, though
    /// its search holds the keyboard the app's ladder would otherwise answer.
    #[test]
    fn escape_closes_the_picker_and_its_preview() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        app.vars.style_naming = None;
        app.vars.style_picker = Some(StylePicker {
            slot: StyleSlot::Fills,
            targets: vec![b],
            under: egui::Rect::from_min_size(egui::pos2(900.0, 100.0), egui::vec2(20.0, 20.0)),
            query: String::new(),
            focus: true,
            highlight: 0,
        });
        frame(&ctx, &mut app, vec![]);
        assert!(app.session.has_gesture_preview());
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut app, vec![escape]);
        assert!(app.vars.style_picker.is_none(), "one press closes it");
        assert!(!app.session.has_gesture_preview(), "and its preview");
        assert_eq!(fill_style(&app, b), None, "nothing applied");
    }

    /// The picker is one height whether its search matches or not, so clearing a
    /// search that matched nothing brings the rows back into a full list.
    /// flip: dropping the space `style_picker_ui` leaves after "No styles match"
    /// → fails at "matching nothing".
    #[test]
    fn the_picker_keeps_one_height_whatever_it_matches() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        app.vars.style_naming = None;
        app.vars.style_picker = Some(StylePicker {
            slot: StyleSlot::Fills,
            targets: vec![b],
            under: egui::Rect::from_min_size(egui::pos2(300.0, 100.0), egui::vec2(20.0, 20.0)),
            query: String::new(),
            focus: false,
            highlight: 0,
        });
        let height = |app: &mut MastikApp, query: &str| {
            app.vars.style_picker.as_mut().expect("open").query = query.to_owned();
            for _ in 0..2 {
                frame(&ctx, app, vec![]);
            }
            ctx.memory(|m| m.area_rect(egui::Id::unique("style-picker")))
                .expect("drawn")
                .height()
        };
        let full = height(&mut app, "");
        assert!(full > STYLE_LIST_H, "fixture: the list is laid out, {full}");
        assert_eq!(height(&mut app, "zzz"), full, "matching nothing");
        assert_eq!(height(&mut app, ""), full, "and cleared again");
    }

    /// Short of room below, the picker opens above the head it hangs from rather
    /// than over it, and it paints the width it was placed for.
    /// flip: `style_picker_ui` placing with `menu_place` → fails at "above the head".
    #[test]
    fn the_picker_opens_above_a_head_near_the_bottom() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        app.vars.style_naming = None;
        let under = egui::Rect::from_min_size(egui::pos2(900.0, 740.0), egui::vec2(20.0, 20.0));
        app.vars.style_picker = Some(StylePicker {
            slot: StyleSlot::Fills,
            targets: vec![b],
            under,
            query: String::new(),
            focus: false,
            highlight: 0,
        });
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        let card = ctx
            .memory(|m| m.area_rect(egui::Id::unique("style-picker")))
            .expect("drawn");
        assert!(card.bottom() <= under.top(), "above the head: {card:?}");
        assert_eq!(card.width(), PICKER_W, "the width it was placed for");
    }

    /// Short of room below, the `⋯` menu opens above its header, right edge 8pt
    /// past the button.
    /// flip: `style_menu_ui` placing with `menu_place` → fails at "above the header".
    #[test]
    fn the_style_menu_opens_above_a_header_near_the_bottom() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        let under = egui::Rect::from_min_size(egui::pos2(900.0, 760.0), egui::vec2(20.0, 20.0));
        app.vars.style_menu = Some(StyleMenu {
            slot: StyleSlot::Fills,
            targets: vec![a],
            under,
        });
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        let card = ctx
            .memory(|m| m.area_rect(egui::Id::unique("style-card-menu")))
            .expect("drawn");
        assert!(card.bottom() <= under.top(), "above the header: {card:?}");
        assert_eq!(card.right(), under.right() + 8.0, "right edge kept");
    }

    /// Over one styled layer and one plain, the style menu's *Create* is off
    /// and a click on it makes nothing, while *Detach* counts the styled one and
    /// unbinds it in one step.
    ///
    /// flip: `style_menu_ui` taking *Create* over a partial selection → fails at
    /// "no new style".
    #[test]
    fn the_style_menu_gates_create_and_counts_detach() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        app.vars.style_naming = None;
        let styles = app.session.doc.styles().iter().count();
        let open = |app: &mut MastikApp| {
            app.vars.style_menu = Some(StyleMenu {
                slot: StyleSlot::Fills,
                targets: vec![a, b],
                under: egui::Rect::from_min_size(egui::pos2(900.0, 100.0), egui::vec2(20.0, 20.0)),
            });
        };
        let at = |shapes: &[egui::epaint::ClippedShape], s: &str| {
            shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == s => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
        };
        let click = |app: &mut MastikApp, p: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(&ctx, app, vec![egui::Event::PointerMoved(p), press(true)]);
            frame(&ctx, app, vec![press(false)]);
            frame(&ctx, app, vec![]);
        };
        open(&mut app);
        frame(&ctx, &mut app, vec![]);
        let shapes = frame(&ctx, &mut app, vec![]);
        let create = at(&shapes, "Create style from these 2 layers…").expect("the row");
        click(&mut app, create);
        assert_eq!(
            app.session.doc.styles().iter().count(),
            styles,
            "no new style"
        );
        assert_eq!(fill_style(&app, b), None, "nothing bound");

        open(&mut app);
        frame(&ctx, &mut app, vec![]);
        let shapes = frame(&ctx, &mut app, vec![]);
        let detach = at(&shapes, "Detach style from 1 layer").expect("the row");
        let depth = app.session.history.undo_depth();
        click(&mut app, detach);
        assert_eq!(fill_style(&app, a), None, "detached");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// **The picker's highlight previews on the canvas and `Enter` applies it**.
    #[test]
    fn the_pickers_highlight_previews_and_enter_applies() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        app.vars.style_naming = None;
        let s = fill_style(&app, a).unwrap();
        app.vars.style_picker = Some(StylePicker {
            slot: StyleSlot::Fills,
            targets: vec![b],
            under: egui::Rect::from_min_size(egui::pos2(900.0, 100.0), egui::vec2(20.0, 20.0)),
            query: String::new(),
            focus: true,
            highlight: 0,
        });
        frame(&ctx, &mut app, vec![]);
        assert!(app.session.has_gesture_preview(), "the highlight previews");
        assert_eq!(fill_style(&app, b), None, "nothing committed yet");
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut app, vec![enter]);
        assert_eq!(fill_style(&app, b), Some(s));
        assert!(!app.session.has_gesture_preview());
        assert!(app.vars.style_picker.is_none());
    }

    /// Two text layers, `a` at 40px and `b` at 12px, `a` selected.
    fn text_app(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5F);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let ops = [(a, 40.0, "Heading"), (b, 12.0, "Some body text")]
            .into_iter()
            .map(|(id, size, content)| Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Text {
                    content: content.into(),
                    style: Box::new(mastik_core::TextStyle {
                        font_size: size,
                        ..Default::default()
                    }),
                    spans: Default::default(),
                    para_spans: Default::default(),
                    paragraph: Default::default(),
                    block: Default::default(),
                    sizing: mastik_core::TextSizing::Auto,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                },
                transform: None,
                name: None,
            })
            .collect();
        doc.apply(&Transaction(ops)).expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a]);
        (app, a, b)
    }

    /// `frame` on a screen tall enough for the Type card's footer: a `Label`
    /// below the visible area paints nothing, and a text layer's cards run long.
    fn tall_frame(ctx: &egui::Context, app: &mut MastikApp) -> Vec<egui::epaint::ClippedShape> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 2400.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |_| {
            app.inspector_panel(ctx);
            app.style_popups_ui(ctx);
        })
        .shapes
    }

    fn font_size(app: &MastikApp, id: NodeId) -> f64 {
        match app.session.doc.get(id).unwrap().kind() {
            NodeKind::Text { style, .. } => style.font_size,
            _ => panic!("text"),
        }
    }

    /// **A styled Type card is read-only, and live over a session's selection**
    /// (§15 D1068): what its rows write there is spans, which keep the style
    /// (§15 D1067), so the one door that does not detach still does not.
    ///
    /// Flip, run: `style_card_live` called with `live: false` fails at *"live over
    /// a selection"* — the selection's card is the read-only one.
    #[test]
    fn a_styled_type_card_is_read_only_and_live_over_a_selection() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = text_app(&ctx);
        app.create_style(StyleSlot::Text, &[a]);
        app.vars.style_naming = None;
        assert!(app.session.doc.get(a).unwrap().styles().text.is_some());
        // Three passes, as the fill capsule's test: the first lays out no text.
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&ctx, &mut app, vec![]);
        }
        assert!(drawn(&shapes, "Type style"), "the capsule names the style");
        assert!(drawn(&shapes, "Inter · 40"), "its summary");
        app.vars.style_open.insert(StyleSlot::Text);
        let shapes = tall_frame(&ctx, &mut app);
        assert!(drawn(&shapes, "From the style · Detach to edit"));

        app.begin_edit_text(Some(a), None);
        app.doc_now
            .text
            .as_mut()
            .expect("a live session")
            .editor
            .select_all();
        let shapes = tall_frame(&ctx, &mut app);
        assert!(
            drawn(&shapes, "Styles the selection — the style stays"),
            "live over a selection"
        );
        assert!(!drawn(&shapes, "From the style · Detach to edit"));
    }

    /// **A styled Type card leaves live what its style does not hold** (§15
    /// D1068's amendment): the alignment row and the popup's opener sit in the
    /// card's tail, drawn under a collapsed capsule too, so the popup stays open
    /// for its Paragraph and Box tabs — and its Character tab, the style's, is
    /// read-only.
    ///
    /// Flip, run: the alignment row moved back into the card's `body` fails at
    /// *"the popup outlives the collapse"* — a collapsed capsule draws no opener,
    /// and `type_menu_popup` closes a popup with none.
    #[test]
    fn a_styled_type_card_leaves_its_paragraph_live_and_locks_the_character_tab() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = text_app(&ctx);
        app.create_style(StyleSlot::Text, &[a]);
        app.vars.style_naming = None;
        app.popovers.type_menu = Some(crate::app::TypeTab::Paragraph);
        for _ in 0..3 {
            tall_frame(&ctx, &mut app);
        }
        assert!(
            app.popovers.type_menu.is_some(),
            "the popup outlives the collapse: the opener is in the tail"
        );
        app.popovers.type_menu = Some(crate::app::TypeTab::Character);
        let shapes = tall_frame(&ctx, &mut app);
        let note = "From the style · Detach to edit";
        assert!(drawn(&shapes, note), "the Character tab is the style's");

        app.begin_edit_text(Some(a), None);
        app.doc_now
            .text
            .as_mut()
            .expect("a live session")
            .editor
            .select_all();
        let shapes = tall_frame(&ctx, &mut app);
        assert!(!drawn(&shapes, note), "and live over a selection");
    }

    /// **A text style applied over a live session re-opens its editor** on the
    /// defaults the commit wrote (`style::settle`), as a Type reset does
    /// (`a_type_reset_restyles_a_live_text_session`): the editor's own layout
    /// is what the next keystroke draws, and the document cannot see it.
    ///
    /// Flip, run: the picker's `text_session_restyled` dropped fails at *"the
    /// editor lays out at 40"* — the document is 40 and the editor still 12.
    #[test]
    fn applying_a_text_style_over_a_live_session_restyles_its_editor() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = text_app(&ctx);
        app.create_style(StyleSlot::Text, &[a]);
        app.vars.style_naming = None;
        app.session.selection.set(vec![b]);
        app.begin_edit_text(Some(b), None);
        let height = |app: &MastikApp| {
            app.doc_now
                .text
                .as_ref()
                .unwrap()
                .editor
                .text_layout()
                .size
                .height
        };
        let before = height(&app);
        app.vars.style_picker = Some(StylePicker {
            slot: StyleSlot::Text,
            targets: vec![b],
            under: egui::Rect::from_min_size(egui::pos2(900.0, 100.0), egui::vec2(20.0, 20.0)),
            query: String::new(),
            focus: true,
            highlight: 0,
        });
        frame(&ctx, &mut app, vec![]);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut app, vec![enter]);
        assert_eq!(font_size(&app, b), 40.0, "the document took the style");
        assert!(
            height(&app) > before * 2.0,
            "the editor lays out at 40: {} against {before}",
            height(&app)
        );
    }

    /// **A stroke style's bound width reads as drawn** in its summary — `4 · …`
    /// for a width bound to a variable of 4, not the literal's `0` (§15 D1073's
    /// reading (e), fixed in its third amendment). The ring reads the same
    /// `width_shown`, untested — it is pixels.
    ///
    /// Flip: `width_shown` returning `s.width` for a bound width fails on the
    /// summary, at `0 · center`.
    #[test]
    fn a_stroke_styles_bound_width_reads_as_drawn() {
        use mastik_core::variable::{Cell, Mode, VarKind, Variable};
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app(&ctx);
        let mode = app.session.ids.mint_mode();
        let v = app.session.ids.mint_var();
        assert!(app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: v,
                    name: "stroke/thick".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(4.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        let stroke = mastik_core::Stroke {
            width: 0.0,
            width_var: Some(v),
            ..Default::default()
        };
        let value = StyleValue::Strokes(vec![Keyed::new(app.session.ids.mint_item(), stroke)]);
        let text = summary(&app.session.doc, &value);
        assert!(text.starts_with("4 · "), "summary {text:?}");
    }

    /// **Two layers bound to different family variables do not agree** (§15
    /// D1077), so *Create* is off over them; bound to the same one, they do.
    ///
    /// Both store the empty literal a bound family keeps, so compared on the
    /// literal they agreed, and the style — made from the first layer's family as
    /// drawn — rewrote the second one's *Georgia* to *Inter*.
    ///
    /// Flip: `agreed` reading `StyleValue::of(n, slot)` again fails on
    /// *"Inter and Georgia agreed"*.
    #[test]
    fn layers_bound_to_different_families_do_not_agree() {
        use mastik_core::variable::{Cell, Mode, VarKind, Variable};
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = text_app(&ctx);
        let mode = app.session.ids.mint_mode();
        let (inter, georgia) = (app.session.ids.mint_var(), app.session.ids.mint_var());
        let var = |id, name: &str, family: &str| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind: VarKind::String,
                cells: [(mode, Cell::String(family.into()))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        assert!(app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            var(inter, "font/ui", "Inter"),
            var(georgia, "font/serif", "Georgia"),
        ])));
        // The same size on both, so the family is the one difference.
        let size = Transaction(
            [a, b]
                .into_iter()
                .map(|id| Operation::SetTextStyle {
                    id,
                    style: mastik_core::TextStyle {
                        font_size: 16.0,
                        ..Default::default()
                    },
                    spans: None,
                })
                .collect(),
        );
        assert!(app.session.commit(size));
        for (id, v) in [(a, inter), (b, georgia)] {
            let vars = mastik_core::variable::text_vars_at(mastik_core::variable::TEXT_FAMILY, v);
            let ops = mastik_core::build::bind_text_ops(&app.session.doc, id, vars);
            assert!(app.session.commit(Transaction(ops)));
        }
        let doc = &app.session.doc;
        assert!(
            agreed(doc, &[a, b], StyleSlot::Text).is_none(),
            "Inter and Georgia agreed"
        );
        let vars = mastik_core::variable::text_vars_at(mastik_core::variable::TEXT_FAMILY, inter);
        let ops = mastik_core::build::bind_text_ops(&app.session.doc, b, vars);
        assert!(app.session.commit(Transaction(ops)));
        assert!(
            agreed(&app.session.doc, &[a, b], StyleSlot::Text).is_some(),
            "two layers on one family disagreed"
        );
    }

    /// **A text style's *Edit* selects every user**, as the paint styles' does
    /// — the Type card draws over several text layers (§15 D1077), where it once
    /// drew for one and this selected the first user alone (§15 D1068) — and the
    /// several-layer card's write goes into the style, both users still bound.
    ///
    /// Flip: `edit_style` selecting `users.into_iter().take(1)` again fails on
    /// *"every user selected"*.
    #[test]
    fn a_text_styles_edit_selects_every_user_and_writes_the_style() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = text_app(&ctx);
        app.create_style(StyleSlot::Text, &[a, b]);
        app.vars.style_naming = None;
        let s = app.session.doc.get(a).unwrap().styles().text.unwrap();
        assert_eq!(font_size(&app, b), 40.0, "the fixture: b took the style");
        app.edit_style(s);
        let selected = app.session.selection.ids().to_vec();
        assert_eq!(selected.len(), 2, "every user selected");
        let subject =
            super::super::TypeSubject::several(&app, &selected).expect("a several-layer subject");
        app.apply_char_attrs(&subject, vec![mastik_core::CharAttr::Size(20.0)]);
        assert_eq!(font_size(&app, a), 20.0);
        assert_eq!(font_size(&app, b), 20.0);
        for id in [a, b] {
            assert_eq!(app.session.doc.get(id).unwrap().styles().text, Some(s));
        }
        match &app.session.doc.styles().get(s).unwrap().value {
            mastik_core::style::StyleValue::Text(t) => assert_eq!(t.font_size, 20.0),
            other => panic!("not a text style: {other:?}"),
        }
    }

    /// Where `s` is drawn: the centre of its galley.
    fn text_at(shapes: &[egui::epaint::ClippedShape], s: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, s: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == s => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(v) => v.iter().find_map(|x| find(x, s)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| find(&c.shape, s))
    }

    /// **Image editing's card is read-only under a styled Fill card** (§15
    /// D1080, D1038 (1)): the card is an `Area`, which inherits neither the
    /// styled rows' disable nor their grey, so its every control wrote the fills
    /// and the commit detached the style. A picture fill made a style, its
    /// capsule open, image editing entered, and the card's *Fit* segment
    /// clicked: the style stays and the picture keeps its mode.
    ///
    /// Flip, run: the card's `if locked { ui.disable(); … }` taken out fails at
    /// *"the style stays"*, the click having written *Fit* and cut the style.
    #[test]
    fn the_image_card_is_read_only_under_a_styled_fill() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        let bytes = vec![7u8; 8];
        let image = crate::app::content_hash(&bytes);
        let item = app.session.doc.get(a).unwrap().paint().fills[0].id;
        assert!(app.session.commit(Transaction(vec![
            Operation::AddImage {
                id: image.clone(),
                entry: mastik_core::ImageEntry {
                    source: mastik_core::ImageSource::Embedded(bytes.into()),
                    format: mastik_core::ImageFormat::Png,
                    width: 4,
                    height: 4,
                },
            },
            Operation::SetFills {
                id: a,
                fills: vec![Keyed::new(
                    item,
                    Fill {
                        brush: mastik_core::image::image_brush(image).into(),
                        visible: true,
                    },
                )],
            },
        ])));
        app.create_style(StyleSlot::Fills, &[a]);
        app.vars.style_naming = None;
        let s = fill_style(&app, a).expect("the fixture: styled");
        app.vars.style_open.insert(StyleSlot::Fills);
        app.begin_image_edit(a);
        assert_eq!(app.edited_image(), Some((a, 0)), "the fixture: editing");
        let mode = |app: &MastikApp| match app.session.doc.get(a).unwrap().paint().fills[0]
            .brush
            .literal()
        {
            Some(Brush::Image(img)) => img.image.fit,
            other => panic!("a picture, got {other:?}"),
        };
        let before = mode(&app);
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = tall_frame(&ctx, &mut app);
        }
        let at = text_at(&shapes, "Fit").expect("the card's mode strip is drawn");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        // On the screen the strip was found on: the card hangs off its row, and
        // a shorter screen lays the panel out elsewhere.
        let tall = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |_| {
                app.inspector_panel(&ctx);
                app.style_popups_ui(&ctx);
            });
        };
        tall(&mut app, vec![egui::Event::PointerMoved(at)]);
        tall(&mut app, vec![button(true)]);
        tall(&mut app, vec![button(false)]);
        tall(&mut app, vec![]);
        assert_eq!(fill_style(&app, a), Some(s), "the style stays");
        assert_eq!(mode(&app), before, "and the picture keeps its mode");
    }

    /// **`Escape` after a style's naming was left behind undoes nothing else**:
    /// a create's name refused and abandoned, another layer recoloured, then
    /// `Escape` — the recolour stays.
    ///
    /// flip: `escape_styles`' commit-count check removed → fails *"B stays
    /// green"*, the undo taking B's recolour.
    #[test]
    fn escape_after_an_abandoned_naming_undoes_nothing_else() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.create_style(StyleSlot::Fills, &[a]);
        assert!(app.vars.style_naming.is_some(), "the fixture: naming");
        app.session.selection.set(vec![b]);
        let item = app.session.doc.get(b).unwrap().paint().fills[0].id;
        let green = mastik_core::peniko::Color::from_rgba8(20, 200, 40, 255);
        assert!(app.session.commit(Transaction(vec![Operation::SetFills {
            id: b,
            fills: vec![Keyed::new(
                item,
                Fill {
                    brush: Brush::Solid(green).into(),
                    visible: true,
                },
            )],
        }])));
        assert!(app.escape_styles(), "the key is the naming's");
        assert_eq!(
            app.session.doc.get(b).unwrap().paint().fills[0].brush,
            Brush::Solid(green).into(),
            "B stays green"
        );
    }

    /// **The effect popover left open when a style lands is read-only** (§15
    /// D1080's lock, at the popover's `Area`): typing into its X field writes
    /// nothing, and the style stays.
    ///
    /// flip: `effect_menu_popup`'s `if locked { lock(ui) }` taken out → fails
    /// *"the style stays"*, the typed X having cut it.
    #[test]
    fn the_effect_popover_is_read_only_under_a_styled_effects_card() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        let item = app.session.ids.mint_item();
        assert!(app.session.commit(Transaction(vec![Operation::SetEffects {
            id: a,
            effects: vec![Keyed::new(
                item,
                mastik_core::Effect::new(mastik_core::EffectKind::DropShadow(
                    mastik_core::Shadow::default()
                )),
            )],
        }])));
        app.create_style(StyleSlot::Effects, &[a]);
        app.vars.style_naming = None;
        let s = app.session.doc.get(a).unwrap().styles().effects;
        assert!(s.is_some(), "the fixture: styled");
        app.vars.style_open.insert(StyleSlot::Effects);
        app.popovers.effect_menu = Some((a, 0));
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = tall_frame(&ctx, &mut app);
        }
        // The popover hangs left of the inspector, whose Transform card has an
        // X of its own: the leftmost.
        fn all_at(shape: &egui::Shape, s: &str, out: &mut Vec<egui::Pos2>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == s => {
                    out.push(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(v) => v.iter().for_each(|x| all_at(x, s, out)),
                _ => {}
            }
        }
        let mut xs = Vec::new();
        shapes.iter().for_each(|c| all_at(&c.shape, "X", &mut xs));
        // On the number beside the prefix.
        let at = xs
            .into_iter()
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .expect("the popover's X field is drawn")
            + egui::vec2(24.0, 0.0);
        let tall = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |_| {
                app.inspector_panel(&ctx);
                app.style_popups_ui(&ctx);
            });
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        tall(&mut app, vec![egui::Event::PointerMoved(at)]);
        tall(&mut app, vec![button(true)]);
        tall(&mut app, vec![button(false)]);
        tall(&mut app, vec![]);
        tall(&mut app, vec![egui::Event::Text("9".into())]);
        let enter = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        tall(&mut app, vec![enter(true), enter(false)]);
        tall(&mut app, vec![]);
        tall(&mut app, vec![]);
        assert_eq!(
            app.session.doc.get(a).unwrap().styles().effects,
            s,
            "the style stays"
        );
    }

    /// An undo that lands a chart style under a picker open on one of its look's
    /// colours closes the picker; one on a series' colour, the chart's own, stays.
    /// flip: `document_rewound` without its `PaintSlot::Chart` arm → fails at
    /// "the axis picker closes".
    #[test]
    fn an_undo_landing_a_chart_style_closes_a_look_picker() {
        use crate::panels::PaintSlot;
        use crate::panels::paint::ChartColour;
        use mastik_core::chart::{Chart, ChartKind};
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app(&ctx);
        let id = app.session.ids.mint();
        let page = app.session.doc.first_page();
        let tx = mastik_core::edit::create_chart(
            id,
            page,
            0,
            mastik_core::kurbo::Affine::IDENTITY,
            mastik_core::kurbo::Point::new(-4000.0, 0.0),
            mastik_core::kurbo::Point::new(-3520.0, 280.0),
            Some(Color::WHITE),
            Chart::sample(ChartKind::Column),
        );
        assert!(app.session.commit(tx));
        app.create_style(StyleSlot::Chart, &[id]);
        app.vars.style_naming = None;
        app.detach_styles(StyleSlot::Chart, &[id]);
        let styled = |app: &MastikApp| {
            app.session
                .doc
                .get(id)
                .is_some_and(|n| n.styles().get(StyleSlot::Chart).is_some())
        };
        assert!(!styled(&app), "detached");
        let open = |app: &mut MastikApp, c| {
            app.doc_now.picker = Some(crate::panels::Picker::new(
                id,
                PaintSlot::Chart(c),
                egui::pos2(500.0, 300.0),
            ));
        };
        let series = app
            .session
            .doc
            .get(id)
            .and_then(|n| n.chart())
            .unwrap()
            .mapping
            .series[0];
        open(&mut app, ChartColour::Series(series));
        app.undo();
        assert!(styled(&app), "the undo lands the style");
        assert!(app.doc_now.picker.is_some(), "a series picker stays");
        app.redo();
        open(&mut app, ChartColour::Axis(true));
        app.undo();
        assert!(app.doc_now.picker.is_none(), "the axis picker closes");
    }
}
