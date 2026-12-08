//! The command bar's painting: the head row, the field and its pills, the
//! footers, and the log, reply and completion rows.

use super::*;

/// A pill's size for `letters`: a leap label's, as the canvas draws it.
pub(super) fn pill_size(painter: &egui::Painter, letters: &str) -> egui::Vec2 {
    let font = egui::FontId::proportional(crate::ui::BADGE_PT);
    painter
        .layout_no_wrap(letters.to_owned(), font, egui::Color32::PLACEHOLDER)
        .size()
        + crate::navigate::LABEL_PAD * 2.0
}

/// One character's advance in the field's monospace face.
fn mono_advance(painter: &egui::Painter) -> f32 {
    painter
        .layout_no_wrap("m".to_owned(), mono(), egui::Color32::PLACEHOLDER)
        .size()
        .x
}

/// The field's galley: the line in `ink`; each label's letters hidden and laid
/// out wide enough to span its pill exactly, so the caret at either end of a
/// label stands at the pill's edge rather than inside it; room before each
/// subject dot for the subject's pill. Every run keeps the plain line's height.
pub(super) fn pill_galley(
    ui: &egui::Ui,
    text: &str,
    pills: &Pills,
    ink: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    let p = ui.painter();
    let advance = mono_advance(p);
    let row_h = p
        .layout_no_wrap("m".to_owned(), mono(), egui::Color32::PLACEHOLDER)
        .size()
        .y;
    // (range, room before, room after, the hidden letters' scale)
    let mut pieces: Vec<(std::ops::Range<usize>, f32, f32, Option<f32>)> = pills
        .named(text)
        .into_iter()
        .map(|(r, _)| {
            let label = &text[r.clone()];
            let span = label.chars().count() as f32 * advance;
            let scale = (pill_size(p, &label.to_uppercase()).x / span).max(1.0);
            (r, PILL_GAP, PILL_GAP, Some(scale))
        })
        .collect();
    if let Some((letters, _)) = &pills.subject {
        let room = PILL_GAP + pill_size(p, letters).x + 1.0;
        pieces.extend(
            pills
                .subject_dots(text)
                .into_iter()
                .map(|d| (d..d + 1, room, 0.0, None)),
        );
    }
    pieces.sort_by_key(|(r, ..)| r.start);
    let format = |hidden: Option<f32>| {
        let (size, color) = match hidden {
            Some(scale) => (crate::ui::HEAD_PT * scale, egui::Color32::TRANSPARENT),
            None => (crate::ui::HEAD_PT, ink),
        };
        egui::TextFormat {
            font_id: egui::FontId::monospace(size),
            color,
            line_height: Some(row_h),
            valign: egui::Align::Center,
            ..Default::default()
        }
    };
    let mut job = egui::text::LayoutJob::default();
    let (mut at, mut pending) = (0, 0.0);
    for (r, before, after, hidden) in pieces {
        if r.start > at {
            job.append(&text[at..r.start], pending, format(None));
            pending = 0.0;
        }
        job.append(&text[r.clone()], pending + before, format(hidden));
        pending = after;
        at = r.end;
    }
    if at < text.len() {
        job.append(&text[at..], pending, format(None));
    }
    job.wrap.max_width = f32::INFINITY;
    ui.fonts_mut(|f| f.layout_job(job))
}

/// The list in its inset, drawn into exactly `h` (from [`list_height`]) with
/// the rule under it, so a miscount can clip a row but never move the card.
pub(super) fn list_frame(ui: &mut egui::Ui, h: f32, add: impl FnOnce(&mut egui::Ui)) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(W, h - 1.0), egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(PAD))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.y = ROW_GAP;
    add(&mut child);
    crate::ui::card_rule(ui);
}

/// The monospace face at the palette field's size.
fn mono() -> egui::FontId {
    egui::FontId::monospace(crate::ui::HEAD_PT)
}

/// The head row: the focus as one icon toggle (`icon::LEAP_LABEL`, on while the
/// bar picks), the path to where the selection sits, and the subject a line
/// acts on with its kind's glyph. Answers a click on the toggle: `true` to pick.
pub(super) fn head(
    ui: &mut egui::Ui,
    picking: bool,
    path: &[String],
    glyph: Option<&str>,
    subject: &str,
) -> Option<bool> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(W, HEAD_H), egui::Sense::hover());
    let inner = rect.shrink2(egui::vec2(FOOTER_INSET, 0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    // A card head's action icon, on while the bar picks; a click toggles it.
    let tip = match picking {
        true => "Back to typing (`)",
        false => "Pick layers by label (`)",
    };
    let head = crate::ui::IconButton::Head;
    let clicked = crate::ui::icon_button_as(&mut child, icon::LEAP_LABEL, head, picking, true)
        .on_hover_text(tip)
        .clicked()
        .then_some(!picking);
    let p = ui.painter().clone();
    let y = rect.center().y;
    let font = egui::FontId::proportional(crate::ui::SMALL_PT);
    // The subject first, from the right, so the path knows its room.
    let (ink, glyph_ink) = match glyph {
        Some(_) => (color::text(), theme::text::dim()),
        None => (theme::text::faint(), theme::text::faint()),
    };
    let g = p.layout_no_wrap(subject.to_owned(), font.clone(), ink);
    let mut right = inner.right() - g.size().x;
    p.galley(egui::pos2(right, y - g.size().y / 2.0), g, ink);
    if let Some(glyph) = glyph {
        right -= 6.0;
        let r = p.text(
            egui::pos2(right, y),
            egui::Align2::RIGHT_CENTER,
            glyph,
            theme::icon_font(crate::ui::CONTROL_GLYPH_PT),
            glyph_ink,
        );
        right = r.left();
    }
    let room = egui::Rect::from_min_max(
        egui::pos2(
            inner.left() + crate::ui::HEAD_ACTION_W + HEAD_GAP,
            rect.top(),
        ),
        egui::pos2(right - HEAD_GAP, rect.bottom()),
    );
    // A path of names is a crumb: cut with an ellipsis, whole on hover, where
    // the selection sits in the strong ink.
    let parts: Vec<&str> = path.iter().map(String::as_str).collect();
    let (at, cut) = crate::ui::paint_crumb(
        &p,
        egui::pos2(room.left(), y),
        room.width(),
        &parts,
        crate::ui::SMALL_PT,
        theme::text::faint(),
        theme::text::strong(),
    );
    if let Some(whole) = cut {
        ui.interact(at, ui.scope_id().with("command-path"), egui::Sense::hover())
            .on_hover_text(whole);
    }
    clicked
}

/// The field: the subject's pill, or with nothing selected the `:` prompt in the
/// accent; the line with its pills (`Pills`); a read's value at the right edge,
/// and a squiggle under the token an error names. Asleep (`sleep`, what Pick has
/// half typed) while the bar picks: the line is kept but dimmed and unfocused,
/// and the right edge shows what is half typed. Answers the layer of
/// the pill under the pointer.
pub(super) fn field(
    ui: &mut egui::Ui,
    bar: &mut Bar,
    error: Option<&mastik_vm::VmError>,
    value: Option<&str>,
    sleep: Option<&str>,
    pills: &Pills,
) -> Option<NodeId> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(W, FIELD_H), egui::Sense::empty());
    let mut p = ui.painter().clone();
    if sleep.is_some() {
        p.multiply_opacity(ASLEEP);
    }
    let pill = |p: &egui::Painter, at: egui::Pos2, align: egui::Align2, letters: &str, hue| {
        let pad = crate::navigate::LABEL_PAD;
        crate::ui::pill_shapes(p, at, align, letters, hue, pad, 0)
    };
    // The whole width is the line's, from the head row's inset: no prompt column.
    let text_left = rect.left() + FOOTER_INSET;
    let mut tips: Vec<(egui::Rect, String, Option<NodeId>)> = Vec::new();
    let edge = match sleep {
        // Already spelled for show (`MastikApp::pick_typed`): a filter keeps its case.
        Some(typed) => (!typed.is_empty()).then(|| (format!("{typed}…"), color::leap())),
        None => value.map(|v| (format!("= {v}"), theme::text::dim())),
    };
    let value_w = edge.map_or(0.0, |(v, ink)| {
        let g = p.layout_no_wrap(v, mono(), ink);
        let w = g.size().x;
        p.galley(
            egui::pos2(
                rect.right() - VALUE_INSET - w,
                rect.center().y - g.size().y / 2.0,
            ),
            g,
            theme::text::dim(),
        );
        w + VALUE_GAP
    });
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(text_left, rect.top()),
        egui::pos2(rect.right() - VALUE_INSET - value_w, rect.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ink = match sleep {
        Some(_) => theme::text::faint(),
        None => color::text(),
    };
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
        pill_galley(ui, buf.as_str(), pills, ink)
    };
    // The pills go under the caret, so their place is taken before the field draws.
    let under = p.add(egui::Shape::Noop);
    #[expect(
        clippy::disallowed_methods,
        reason = "the command bar's field: the palette's own scale, in the monospace face"
    )]
    let out = egui::TextEdit::singleline(&mut bar.text)
        .id(field_id())
        .frame(egui::Frame::NONE)
        .desired_width(f32::INFINITY)
        .font(mono())
        .interactive(sleep.is_none())
        .text_color(ink)
        .layouter(&mut layouter)
        .hint_text(
            egui::RichText::new(match sleep {
                Some(_) => "Picking: type a label",
                None => "Pick a layer and type a command",
            })
            .font(mono())
            .color(theme::text::faint()),
        )
        .show(&mut child);
    // Every frame: the field owns the keyboard while the bar types, and gives it
    // up while the bar picks, so the canvas's letters reach the labels.
    match sleep {
        None if !out.response.has_focus() => out.response.request_focus(),
        // By id: a field that is not interactive may not say it holds the focus.
        Some(_) => ui.memory_mut(|m| m.surrender_focus(field_id())),
        None => {}
    }
    if let Some(at) = bar.caret_to.take() {
        let mut state = out.state.clone();
        let chars = bar.text[..at.min(bar.text.len())].chars().count();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(chars),
            )));
        state.store(ui.ctx(), field_id());
    }
    if let Some(span) = error.and_then(|e| e.span.clone())
        && span.end <= bar.text.len()
        && span.start < span.end
        && bar.text.is_char_boundary(span.start)
        && bar.text.is_char_boundary(span.end)
    {
        let x = |b: usize| {
            let c = bar.text[..b].chars().count();
            out.galley_pos.x
                + out
                    .galley
                    .pos_from_cursor(egui::text::CCursor::new(c))
                    .min
                    .x
        };
        let y = out.galley_pos.y + out.galley.size().y + 1.0;
        crate::ui::paint_squiggle(&p, egui::pos2(x(span.start), y), egui::pos2(x(span.end), y));
    }
    // The pills, from the galley the field just drew, which the layouter made
    // room in. The text may have changed this frame, so it is read again.
    let text = &bar.text;
    let x_of = |b: usize| {
        let c = text[..b].chars().count();
        out.galley_pos.x
            + out
                .galley
                .pos_from_cursor(egui::text::CCursor::new(c))
                .min
                .x
    };
    let y = out.galley_pos.y + out.galley.size().y / 2.0;
    let clipped = p.with_clip_rect(text_rect.intersect(p.clip_rect()));
    let mut shapes = Vec::new();
    let hues = pills.hues(text);
    for (r, id) in pills.named(text) {
        // The layouter laid the hidden letters out as wide as the pill.
        let at = egui::pos2(x_of(r.start), y);
        let letters = text[r].to_uppercase();
        let hue = hues
            .iter()
            .find(|(h, _)| *h == id)
            .map_or(color::SELECT, |(_, c)| *c);
        let (rect, s) = pill(&clipped, at, egui::Align2::LEFT_CENTER, &letters, hue);
        shapes.extend(s);
        let name = pills.names.get(&id).cloned().unwrap_or_default();
        tips.push((rect.intersect(text_rect), name, Some(id)));
    }
    if let Some((letters, what)) = &pills.subject {
        for d in pills.subject_dots(text) {
            // Clear of the caret that stands before the dot.
            let at = egui::pos2(x_of(d) - 1.0, y);
            let (rect, s) = pill(
                &clipped,
                at,
                egui::Align2::RIGHT_CENTER,
                letters,
                color::SELECT,
            );
            shapes.extend(s);
            tips.push((rect.intersect(text_rect), what.clone(), None));
        }
    }
    clipped.set(under, egui::Shape::Vec(shapes));
    let mut hovered = None;
    for (i, (rect, tip, id)) in tips.into_iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        let resp = ui
            .interact(rect, field_id().with(("pill", i)), egui::Sense::hover())
            .on_hover_text(tip);
        if resp.hovered() {
            hovered = id;
        }
    }
    hovered
}

/// A caption in the footer's place: the error, and *Tab fixes it* when it can.
pub(super) fn error_line(ui: &mut egui::Ui, e: &mastik_vm::VmError) {
    card_row::footer_line(
        ui,
        FooterLine {
            glyph: Some((icon::WARNING, color::error())),
            left: (&e.message, card_row::caption_font(), color::error()),
            right: e
                .fix
                .is_some()
                .then_some(("Tab fixes it", theme::text::faint())),
            ..Default::default()
        },
    );
}

/// The footer: the Luau (`code`) or a hint on the left, a hint or the read's
/// note on the right.
pub(super) fn footer(ui: &mut egui::Ui, left: &str, code: bool, right: &str) {
    footer_marked(ui, left, code, right, Mark::None);
}

/// What leads a footer: nothing, the spinner while an `/ai` request or a run is
/// on its way, or the proposal's sparkle in amber while it waits to be applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mark {
    None,
    Working,
    Waiting,
}

/// [`footer`] led by `mark`.
pub(super) fn footer_marked(ui: &mut egui::Ui, left: &str, code: bool, right: &str, mark: Mark) {
    let face = match code {
        true => egui::FontId::monospace(crate::ui::CAPTION_PT),
        false => card_row::caption_font(),
    };
    card_row::footer_line(
        ui,
        FooterLine {
            glyph: (mark == Mark::Waiting).then(|| (icon::SPARKLE, color::warn())),
            spinner: (mark == Mark::Working).then(theme::text::dim),
            left: (left, face, theme::text::dim()),
            right: Some((right, theme::text::muted())),
        },
    );
}

/// A row's line of code: the monospace face at the rows' size.
fn row_mono() -> egui::FontId {
    egui::FontId::monospace(crate::ui::CONTROL_PT)
}

/// One log row: where it came from as a glyph, the line in the monospace face
/// (dim for an edit made elsewhere), and its result or where it came from.
pub(super) fn log_row(ui: &mut egui::Ui, e: &log::Entry, picked: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        egui::Sense::click(),
    );
    let p = ui.painter().clone();
    card_row::row_ground(&p, rect, picked, true);
    let glyph = match &e.source {
        log::Source::Bar => icon::TERMINAL_WINDOW,
        log::Source::Ai => icon::SPARKLE,
        log::Source::Script(_) => icon::FILE_CODE,
        log::Source::Edit { glyph, .. } if !glyph.is_empty() => glyph.as_ref(),
        log::Source::Edit { .. } => icon::CURSOR,
    };
    card_row::row_glyph(&p, rect, glyph, theme::text::dim());
    let side = match &e.source {
        log::Source::Edit { label, .. } => label.clone(),
        log::Source::Script(_) => format!("Script · {}", e.result),
        log::Source::Bar | log::Source::Ai => e.result.clone(),
    };
    let side_ink = match e.failed {
        true => color::error(),
        false => theme::text::faint(),
    };
    let (text, ink) = match (&e.line, &e.source) {
        (Some(line), log::Source::Bar | log::Source::Ai) => (line.as_str(), color::text()),
        (Some(line), _) => (line.as_str(), theme::text::dim()),
        (None, _) => ("— no command yet —", theme::text::faint()),
    };
    let job = card_row::lit_label(text, &[], row_mono(), ink, ink);
    card_row::row_texts(&p, rect, rect.right() - 8.0, job, Some((&side, side_ink)));
    resp
}

/// An `/ai` reply's one row under its section label ([`reply_row`]): code in
/// the monospace face, a sentence in the rows' own, its note faint as the
/// log's results are.
pub(super) fn reply_rows(ui: &mut egui::Ui, row: &ReplyRow) {
    card_row::section_label(ui, row.label);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        egui::Sense::hover(),
    );
    // The sparkle every `/ai` row wears, in the log's glyph ink.
    card_row::row_glyph(ui.painter(), rect, icon::SPARKLE, theme::text::dim());
    let font = match row.mono {
        true => row_mono(),
        false => card_row::row_font(),
    };
    let job = card_row::lit_label(&row.line, &[], font, color::text(), color::text());
    let note = row.note.as_deref().map(|n| (n, theme::text::faint()));
    card_row::row_texts(ui.painter(), rect, rect.right() - 8.0, job, note);
}

/// One completion row: its glyph, the insert with the matched letters lit, and
/// its side note — a verb's arguments, a property's type, a layer's page, or an
/// almost-match's suggestion, dim.
pub(super) fn complete_row(
    ui: &mut egui::Ui,
    layer: Option<&mastik_core::Node>,
    row: &mastik_vm::Row,
    lit: bool,
) -> egui::Response {
    use mastik_vm::Section as S;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        egui::Sense::click(),
    );
    let p = ui.painter().clone();
    card_row::row_ground(&p, rect, lit, true);
    let glyph = match (row.section, layer) {
        (_, Some(node)) => crate::ui::node_icon(node).0,
        (S::Verbs, _) => icon::TERMINAL_WINDOW,
        (S::Properties | S::Names | S::Script | S::Luau, _) => icon::HASH,
        (S::Choices | S::Labels | S::Layers, None) => icon::CARET_RIGHT,
    };
    let glyph_ink = match lit {
        true => color::accent_200(),
        false => theme::text::dim(),
    };
    card_row::row_glyph(&p, rect, glyph, glyph_ink);
    let base = match (row.dim, lit) {
        (true, _) => theme::text::faint(),
        (false, true) => color::text(),
        (false, false) => theme::text::strong(),
    };
    let job = card_row::lit_label(
        &row.label,
        &row.matched,
        row_mono(),
        base,
        color::accent_300(),
    );
    card_row::row_texts(
        &p,
        rect,
        rect.right() - 8.0,
        job,
        Some((&row.detail, theme::text::faint())),
    );
    resp
}
