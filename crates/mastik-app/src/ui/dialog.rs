//! The dialog kit: the card every modal and every card over the canvas is drawn
//! on, its title row, section heads, captions, footer and its labelled rows (a
//! name on the left, its control in the [`PREF_CONTROL_W`] column). Re-exported from
//! [`crate::ui`], so a caller writes `ui::card_head`.

use crate::theme::{self, color};
use crate::ui::{self, *};
use eframe::egui;

/// Width of a settings-shaped card, border and padding included: the library's
/// Settings and the confirmations.
pub const CARD_W: f32 = 376.0;
/// Clear air above and below a [`section`] header — the same number both sides.
///
/// Equal air is safe because the header carries a hairline, which reads as
/// everything below it however the space is divided. Spacing must not accumulate:
/// `item_spacing` and the eyebrow row's own height both add to an `add_space`.
pub const SECTION_AIR: f32 = 18.0;
/// Height the section header's row is allocated: exactly its galley, since a
/// `ui.horizontal` would add points above and below the label.
const EYEBROW_H: f32 = 12.0;
/// Under the modal's title row, **in total** ([`title_gap`]): where a canvas
/// card's body starts. A card opening on a [`section`] adds nothing, the
/// section's own [`SECTION_AIR`] standing in for it.
pub const TITLE_GAP: f32 = CANVAS_CARD_PAD;
/// Above the rule over the footer row, in total ([`modal_foot`]): where a canvas
/// card's body ends.
pub const FOOTER_GAP: f32 = 12.0;

/// [`card_modal`] shown, holding `Tab` among its own controls ([`ui::hold_tab`]).
pub fn modal_card<R>(
    id: &str,
    ctx: &egui::Context,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    show_card(card_modal(ctx, id), id, ctx, body)
}

/// [`modal_card`], movable by its title row ([`ui::card_drag`]): the larger cards
/// a person may want beside what they are working on (Settings, Version history).
pub fn movable_card<R>(
    id: &str,
    ctx: &egui::Context,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    let moved = ui::card_drag(ctx, egui::Id::unique(id));
    show_card(card_modal_moved(ctx, id, moved), id, ctx, body)
}

fn show_card<R>(
    modal: egui::Modal,
    id: &str,
    ctx: &egui::Context,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    let shown = modal.show(ctx, |ui| {
        ui::hold_tab(ui);
        let out = body(ui);
        // The card's rect, frame included, so the window's own controls laid over
        // the backdrop keep clear of it (`chrome::above_modal`).
        let rect = ui.min_rect().expand2(egui::vec2(CANVAS_CARD_PAD, 0.0));
        crate::platform::chrome::note_card(ui.ctx(), rect);
        out
    });
    settle_step(ctx, egui::Id::unique(id));
    shown
}

/// The card every settings-shaped modal is drawn on: [`ui::card_frame`]'s
/// ground, hairline, corner and shadow, [`CANVAS_CARD_PAD`] of side inset, and a
/// half-black backdrop. [`modal_title`] and the footer ([`footer_buttons`]) are
/// full-height rows, as on a [`canvas_card`].
///
/// Shared so every settings-shaped modal is the same object. The caller sets its
/// own width: [`CARD_W`] for a confirmation, wider for a modal with a wider row.
///
/// At [`ui::dialog_top`] (centred on the window's height by the height it
/// opened at, or its step began at), and across [`ui::card_lane`] when one is
/// set (the canvas short of the inspector), else across the window. The move off
/// the window's centre is cut short [`CARD_EDGE`] from the edge, measured on last
/// frame's card: not `Area::constrain_to`, which clips the backdrop the card
/// blocks clicks with.
pub fn card_modal(ctx: &egui::Context, id: &str) -> egui::Modal {
    card_modal_moved(ctx, id, egui::Vec2::ZERO)
}

/// [`card_modal`] dragged `moved` from where it opens: [`ui::card_drag`]'s
/// answer, for a modal that draws its own title row (the shortcuts sheet).
pub fn card_modal_moved(ctx: &egui::Context, id: &str, moved: egui::Vec2) -> egui::Modal {
    let id = egui::Id::unique(id);
    let screen = ctx.content_rect();
    let size = ctx
        .memory(|m| m.area_rect(id))
        .map_or(egui::Vec2::ZERO, |r| r.size());
    let room = ((screen.size() - size) / 2.0 - egui::Vec2::splat(CARD_EDGE)).max(egui::Vec2::ZERO);
    let x = ui::card_lane(ctx).map_or(0.0, |lane| {
        (lane.center().x - screen.center().x).clamp(-room.x, room.x)
    });
    let offset = egui::vec2(x, ui::dialog_top(ctx, id));
    egui::Modal::new(id)
        .area(egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, offset + moved))
        // Half black: a modal over a canvas must dim more than
        // egui's default 100/255, or a light document still reads as in focus.
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .frame(ui::card_frame().inner_margin(egui::Margin::symmetric(CANVAS_CARD_PAD as i8, 0)))
}

/// The least room a card moved toward the canvas keeps from the window's edge.
pub const CARD_EDGE: f32 = 24.0;

/// The title row every settings-shaped modal opens with, [`CANVAS_CARD_HEAD_H`]
/// tall as a canvas card's: the name on the left, the ✕ against the right
/// margin. Returns whether the ✕ was pressed. The caller follows it with
/// [`title_gap`], or with a [`section`].
///
/// The ✕ is [`ui::close_button`], as on every popover.
pub fn modal_title(ui: &mut egui::Ui, title: &str) -> bool {
    modal_title_noted(ui, title, None)
}

/// [`modal_title`] with a dim `note` after the name ([`title_row`]): the file
/// a card acts on.
pub fn modal_title_noted(ui: &mut egui::Ui, title: &str, note: Option<&str>) -> bool {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), CANVAS_CARD_HEAD_H),
        egui::Sense::hover(),
    );
    ui::card_drag_handle(ui, rect);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    title_row(&mut child, title, note)
}

/// The air under [`modal_title`]'s row, [`TITLE_GAP`] in total whatever the
/// card's `item_spacing`.
pub fn title_gap(ui: &mut egui::Ui) {
    ui.add_space((TITLE_GAP - ui.spacing().item_spacing.y).max(0.0));
}

/// The air between a title and its note: the theme's item spacing, fixed
/// because a canvas card zeroes its own.
const TITLE_NOTE_GAP: f32 = 7.0;

/// A title row's content: the name, then `note` dim and cut to the room the ✕
/// leaves (what the card is about, such as the file an import reads), then
/// the ✕.
fn title_row(ui: &mut egui::Ui, title: &str, note: Option<&str>) -> bool {
    ui.horizontal(|ui| {
        let shown = ui.label(
            egui::RichText::new(title)
                .font(egui::FontId::proportional(ui::TITLE_PT))
                .color(theme::text::strong()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let closed = ui::close_button(ui).clicked();
            if let Some(note) = note {
                title_note(ui, &shown, title, note);
            }
            closed
        })
        .inner
    })
    .inner
}

/// A card title's `note` (what the card is about: the file, the count), dim at
/// `ui::SMALL_PT` [`TITLE_NOTE_GAP`] after the title label `shown`, on the
/// title's baseline: the smaller type centred by its box sits high beside it.
/// Called inside the row's right-to-left run after its own controls, so it is
/// cut to the room they leave, the whole note its tooltip. Answers where it drew.
pub fn title_note(
    ui: &mut egui::Ui,
    shown: &egui::Response,
    title: &str,
    note: &str,
) -> egui::Rect {
    let ink = theme::text::dim();
    let left = shown.rect.right() + TITLE_NOTE_GAP;
    let room = ui.available_rect_before_wrap().right() - left;
    let mut job = egui::text::LayoutJob::simple_singleline(
        note.to_owned(),
        egui::FontId::proportional(ui::SMALL_PT),
        ink,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
    let galley = ui.painter().layout_job(job);
    let at = egui::pos2(left, on_title_baseline(ui, shown, title, &galley));
    let rect = egui::Rect::from_min_size(at, galley.size());
    let cut = galley.elided;
    ui.painter().galley(at, galley, ink);
    if cut {
        ui.interact(rect, ui.scope_id().with("title-note"), egui::Sense::hover())
            .on_hover_text(note);
    }
    rect
}

/// The top at which `galley`, a line beside the title label `shown`, sits on
/// the title's baseline.
fn on_title_baseline(
    ui: &egui::Ui,
    shown: &egui::Response,
    title: &str,
    galley: &egui::Galley,
) -> f32 {
    let title = ui.painter().layout_no_wrap(
        title.to_owned(),
        egui::FontId::proportional(ui::TITLE_PT),
        egui::Color32::PLACEHOLDER,
    );
    shown.rect.top() + ui::baseline_in(&title) - ui::baseline_in(galley)
}

/// [`card_head_noted`] whose note leads with `name`, renamed in place: a
/// double-click on the note turns the name into a field over it, `Enter` or a
/// click away keeps what was typed, `Escape` drops it. `edit` holds the text
/// while typing. Answers whether its ✕ was pressed, and a name kept.
pub fn card_head_renamable(
    ui: &mut egui::Ui,
    w: f32,
    title: &str,
    name: &str,
    rest: &str,
    edit: &mut Option<String>,
) -> (bool, Option<String>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, CANVAS_CARD_HEAD_H), egui::Sense::hover());
    ui::card_drag_handle(ui, rect);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(CANVAS_CARD_PAD, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let mut kept = None;
    let closed = child
        .horizontal(|ui| {
            let shown = ui.label(
                egui::RichText::new(title)
                    .font(egui::FontId::proportional(ui::TITLE_PT))
                    .color(theme::text::strong()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let closed = ui::close_button(ui).clicked();
                let id = ui.scope_id().with("rename-note");
                match edit {
                    Some(text) => {
                        let left = shown.rect.right() + TITLE_NOTE_GAP - ui::INLINE_EDIT_PAD_X;
                        let right = ui.available_rect_before_wrap().right();
                        // The field centres its line, so it is centred on the
                        // note's line, which sits on the title's baseline: on
                        // the title's centre the text jumps up as it opens.
                        let line = ui.painter().layout_no_wrap(
                            text.clone(),
                            egui::FontId::proportional(ui::SMALL_PT),
                            egui::Color32::PLACEHOLDER,
                        );
                        let mid = on_title_baseline(ui, &shown, title, &line) + line.size().y / 2.0;
                        let field = egui::Rect::from_min_max(
                            egui::pos2(left, mid - ui::CONTROL_H / 2.0),
                            egui::pos2(right.min(left + 240.0), mid + ui::CONTROL_H / 2.0),
                        );
                        let resp =
                            ui::label_edit_set(ui, field, text, id, ui::SMALL_PT, egui::Align::Min);
                        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if resp.lost_focus() {
                            if !escaped {
                                kept = Some(text.trim().to_string()).filter(|t| !t.is_empty());
                            }
                            *edit = None;
                        } else if !resp.has_focus() {
                            resp.request_focus();
                        }
                    }
                    None => {
                        let at = title_note(ui, &shown, title, &format!("{name}{rest}"));
                        let resp = ui
                            .interact(at, id, egui::Sense::click())
                            .on_hover_text("Double-click to rename");
                        if ui::double_clicked(ui, &resp) {
                            *edit = Some(name.to_string());
                        }
                    }
                }
                closed
            })
            .inner
        })
        .inner;
    (closed, kept)
}

/// A card's side inset, over the canvas or a modal's: its rows run their
/// dividers edge to edge, so the inset is each row's, not the frame's.
pub const CANVAS_CARD_PAD: f32 = 14.0;
/// A canvas card's title row ([`card_head`]).
pub const CANVAS_CARD_HEAD_H: f32 = 40.0;
/// A canvas card's footer row ([`card_foot`]).
pub const CANVAS_CARD_FOOT_H: f32 = 48.0;
/// A canvas card's section head ([`card_section_head`]).
pub const CANVAS_CARD_SECTION_H: f32 = 30.0;

/// How a [`canvas_card`] holds the window while it is open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CardHold {
    /// A modal with a clear backdrop: the selection stays outlined, and a click
    /// outside is answered for the caller to close on.
    Modal,
    /// The canvas stays live under it, and the card takes at most
    /// [`ui::canvas_popup_room`] of height.
    Open,
}

/// The frame every card over the canvas wears: [`ui::card_frame`]'s ground
/// without its margin, `w` wide, opened at [`ui::canvas_dialog_area`], with `Tab`
/// held inside and no spacing between rows. `body` lays the rows, [`card_head`]
/// first. Returns whether a [`CardHold::Modal`] card's backdrop was clicked.
pub fn canvas_card(
    ctx: &egui::Context,
    id: &str,
    canvas: egui::Rect,
    w: f32,
    hold: CardHold,
    body: impl FnOnce(&mut egui::Ui),
) -> bool {
    canvas_card_moved(ctx, id, canvas, w, hold, egui::Vec2::ZERO, body)
}

/// [`canvas_card`], movable by its [`card_head`] ([`ui::card_drag`]): a card a
/// person works in for a while, beside the layers it acts on.
pub fn movable_canvas_card(
    ctx: &egui::Context,
    id: &str,
    canvas: egui::Rect,
    w: f32,
    hold: CardHold,
    body: impl FnOnce(&mut egui::Ui),
) -> bool {
    let moved = ui::card_drag(ctx, egui::Id::unique(id));
    canvas_card_moved(ctx, id, canvas, w, hold, moved, body)
}

fn canvas_card_moved(
    ctx: &egui::Context,
    id: &str,
    canvas: egui::Rect,
    w: f32,
    hold: CardHold,
    moved: egui::Vec2,
    body: impl FnOnce(&mut egui::Ui),
) -> bool {
    let area = ui::canvas_dialog_area(ctx, egui::Id::unique(id), canvas, moved);
    let rows = |ui: &mut egui::Ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        ui::hold_tab(ui);
        body(ui)
    };
    let away = match hold {
        CardHold::Modal => {
            let mut modal = card_modal(ctx, id)
                .area(area)
                .backdrop_color(egui::Color32::TRANSPARENT);
            modal.frame = modal.frame.map(|f| f.inner_margin(egui::Margin::ZERO));
            let shown = modal.show(ctx, rows);
            crate::platform::chrome::note_card(ctx, shown.response.rect);
            shown.backdrop_response.clicked()
        }
        CardHold::Open => {
            let room = ui::canvas_popup_room(canvas);
            area.show(ctx, |ui| {
                ui::card_frame().show(ui, |ui| {
                    ui.set_max_height(room);
                    rows(ui);
                });
            });
            false
        }
    };
    settle_step(ctx, egui::Id::unique(id));
    away
}

/// A canvas card's title row, `w` wide: [`modal_title`] inside
/// [`CANVAS_CARD_PAD`]. Returns whether its ✕ was pressed.
pub fn card_head(ui: &mut egui::Ui, w: f32, title: &str) -> bool {
    card_head_noted(ui, w, title, None)
}

/// [`card_head`] with a dim `note` after the title ([`modal_title_noted`]).
pub fn card_head_noted(ui: &mut egui::Ui, w: f32, title: &str, note: Option<&str>) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, CANVAS_CARD_HEAD_H), egui::Sense::hover());
    ui::card_drag_handle(ui, rect);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(CANVAS_CARD_PAD, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    title_row(&mut child, title, note)
}

/// [`card_head`] with `after` drawn in the row [`TITLE_NOTE_GAP`] after the
/// title: a chip naming what the card shows now (the player's mode picked by
/// width). Returns whether its ✕ was pressed.
pub fn card_head_with(
    ui: &mut egui::Ui,
    w: f32,
    title: &str,
    after: impl FnOnce(&mut egui::Ui),
) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, CANVAS_CARD_HEAD_H), egui::Sense::hover());
    ui::card_drag_handle(ui, rect);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(CANVAS_CARD_PAD, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.label(
        egui::RichText::new(title)
            .font(egui::FontId::proportional(ui::TITLE_PT))
            .color(theme::text::strong()),
    );
    child.add_space(TITLE_NOTE_GAP);
    after(&mut child);
    child
        .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui::close_button(ui).clicked()
        })
        .inner
}

/// A canvas card's section head, `w` wide: the eyebrow `label` inside
/// [`CANVAS_CARD_PAD`] and a dim caption `note` at the right, both on the line
/// 10 above the head's foot. Answers its rect and that line's y, for a control
/// put in the note's place.
pub fn card_section_head(
    ui: &mut egui::Ui,
    w: f32,
    label: &str,
    note: Option<&str>,
) -> (egui::Rect, f32) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(w, CANVAS_CARD_SECTION_H), egui::Sense::hover());
    let p = ui.painter();
    let y = rect.bottom() - 10.0;
    ui::paint_eyebrow(
        p,
        egui::pos2(rect.left() + CANVAS_CARD_PAD, y),
        egui::Align2::LEFT_CENTER,
        label,
    );
    if let Some(note) = note {
        p.text(
            egui::pos2(rect.right() - CANVAS_CARD_PAD, y),
            egui::Align2::RIGHT_CENTER,
            note,
            egui::FontId::proportional(ui::CAPTION_PT),
            theme::text::dim(),
        );
    }
    (rect, y)
}

/// A canvas card's footer row, `w` wide: `note` faint on the left, `buttons` on
/// the right as [`footer_row_noted`] lays them, `why_not` the commit's tooltip.
/// Returns the index of the button pressed.
pub fn card_foot(
    ui: &mut egui::Ui,
    w: f32,
    note: &str,
    buttons: &[(&str, FieldButton)],
    why_not: Option<&str>,
) -> Option<usize> {
    card_foot_with(ui, w, buttons, why_not, |ui, row| {
        // Cut short of the buttons, the whole note on hover, so a long one never
        // runs under *Cancel*.
        let room = row.width() - footer_row_w(ui, buttons) - FOOTER_ROW_GAP;
        let (galley, cut) = ui::cut_line(
            ui.painter(),
            note,
            egui::FontId::proportional(ui::CAPTION_PT),
            theme::text::faint(),
            room,
        );
        let at = egui::pos2(row.left(), row.center().y - galley.size().y / 2.0);
        let rect = egui::Rect::from_min_size(at, galley.size());
        ui.painter().galley(at, galley, theme::text::faint());
        if cut {
            let resp = ui.interact(
                rect,
                ui.auto_id_with("card-foot-note"),
                egui::Sense::hover(),
            );
            ui::say_whole_if_cut(resp, true, note);
        }
    })
}

/// [`card_foot`] with its own left side: `lead` draws into the row's content
/// rect, inside [`CANVAS_CARD_PAD`], before the buttons are laid.
pub fn card_foot_with(
    ui: &mut egui::Ui,
    w: f32,
    buttons: &[(&str, FieldButton)],
    why_not: Option<&str>,
    lead: impl FnOnce(&mut egui::Ui, egui::Rect),
) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, CANVAS_CARD_FOOT_H), egui::Sense::hover());
    let row = rect.shrink2(egui::vec2(
        CANVAS_CARD_PAD,
        (CANVAS_CARD_FOOT_H - ui::CONTROL_H) / 2.0,
    ));
    lead(ui, row);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    footer_row_noted(&mut child, buttons, why_not)
}

/// The *Cancel* / commit pair, right-aligned — `commit` is the commit's label,
/// *Save changes* or *Create project* — with the commit
/// [`FieldButton::Primary`] only when `enabled`: there is something to commit.
/// Returns the [`Decision`] a press made.
///
/// Shared so every card's commit lights on the same rule for *edited*.
pub fn modal_footer(ui: &mut egui::Ui, commit: &str, enabled: bool) -> Option<Decision> {
    let state = if enabled {
        FieldButton::Primary
    } else {
        FieldButton::Disabled
    };
    footer(ui, Some((commit, state)))
}

/// [`modal_footer`] for a card that destroys something: the commit red
/// (`FieldButton::Danger`), the blue commits' twin on the other ramp, and always
/// live — the card opening is the question.
pub fn danger_footer(ui: &mut egui::Ui, commit: &str) -> Option<Decision> {
    footer(ui, Some((commit, FieldButton::Danger)))
}

/// [`modal_footer`] for a card whose choice is made in its body: *Cancel*
/// alone. Answers whether it was pressed.
pub fn cancel_footer(ui: &mut egui::Ui) -> bool {
    matches!(footer(ui, None), Some(Decision::Cancel))
}

/// The one footer row: *Cancel*, with `commit`'s label and state to its right.
fn footer(ui: &mut egui::Ui, commit: Option<(&str, FieldButton)>) -> Option<Decision> {
    let mut buttons = vec![("Cancel", FieldButton::Off)];
    buttons.extend(commit);
    footer_buttons(ui, &buttons).map(|i| match i {
        0 => Decision::Cancel,
        _ => Decision::Save,
    })
}

/// Every dialog's footer: `buttons` left to right in a [`modal_foot`],
/// right-aligned, the way out first and the commit last, so the commit is
/// always rightmost. Answers the index pressed; a `Disabled` button
/// answers nothing.
pub fn footer_buttons(ui: &mut egui::Ui, buttons: &[(&str, FieldButton)]) -> Option<usize> {
    modal_foot(ui, |ui| footer_row(ui, buttons))
}

/// A modal's footer, the card's last row as on a canvas card: [`FOOTER_GAP`]
/// under the body whatever the card's `item_spacing`, a rule run out across
/// [`CANVAS_CARD_PAD`] to the card's edges, then a [`CANVAS_CARD_FOOT_H`] row
/// whose content `add` lays one [`ui::CONTROL_H`] high, centred on it.
pub fn modal_foot<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space((FOOTER_GAP - ui.spacing().item_spacing.y).max(0.0));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (rule, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        let y = ui::hairline_in_column(rule.center().y, ui.ctx().pixels_per_point(), 1.0);
        ui.painter().line_segment(
            [
                egui::pos2(rule.left() - CANVAS_CARD_PAD, y),
                egui::pos2(rule.right() + CANVAS_CARD_PAD, y),
            ],
            egui::Stroke::new(1.0, color::divider()),
        );
        let (row, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), CANVAS_CARD_FOOT_H),
            egui::Sense::hover(),
        );
        let inset = (CANVAS_CARD_FOOT_H - ui::CONTROL_H) / 2.0;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row.shrink2(egui::vec2(0.0, inset)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        add(&mut child)
    })
    .inner
}

/// [`footer_buttons`]' row without the gap above, for a popover, whose fields sit
/// closer than a dialog's.
pub fn footer_row(ui: &mut egui::Ui, buttons: &[(&str, FieldButton)]) -> Option<usize> {
    footer_row_noted(ui, buttons, None)
}

/// [`footer_row`], the last button (the commit) wearing `why_not` as its tooltip:
/// the reason it is `Disabled`.
pub fn footer_row_noted(
    ui: &mut egui::Ui,
    buttons: &[(&str, FieldButton)],
    why_not: Option<&str>,
) -> Option<usize> {
    let mut pressed = None;
    let row = footer_row_w(ui, buttons);
    // Laid left to right after the slack, not right to left: `Tab` follows the
    // order controls are added in, and it must read the way out first. One
    // button high, not the height left: in a popover sized to its content that
    // height is last frame's, and a centred row would hold the card at it.
    let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.spacing_mut().item_spacing.x = FOOTER_ROW_GAP;
        ui.add_space((ui.available_width() - row).max(0.0));
        for (i, (label, state)) in buttons.iter().enumerate() {
            let mut resp = ui::label_button_fit(ui, label, *state);
            if i + 1 == buttons.len()
                && let Some(why) = why_not
            {
                resp = resp.on_hover_text(why);
            }
            if resp.clicked() && *state != FieldButton::Disabled {
                pressed = Some(i);
            }
        }
    });
    pressed
}

/// The gap between a footer row's buttons.
const FOOTER_ROW_GAP: f32 = 8.0;

/// The width [`footer_row_noted`] lays `buttons` in, gaps included: what a caller
/// painting a note to the row's left keeps clear.
pub fn footer_row_w(ui: &egui::Ui, buttons: &[(&str, FieldButton)]) -> f32 {
    let widths: f32 = buttons
        .iter()
        .map(|(label, _)| ui::label_button_fit_w(ui.ctx(), label))
        .sum();
    widths + FOOTER_ROW_GAP * buttons.len().saturating_sub(1) as f32
}

/// Which way the modal was closed. `None` for "still open" is the third state and
/// lives in the caller's `Option`.
pub enum Decision {
    Save,
    Cancel,
}

/// A section eyebrow with a hairline running out to the card's edge.
///
/// Uses [`ui::eyebrow`]'s type and grey, as every other section label in the app.
/// The rule separates sections, which a modal card has no edges to do, and is
/// what lets the air around the header be equal ([`SECTION_AIR`]). The row is
/// allocated at [`EYEBROW_H`], not left to grow to `interact_size.y`.
pub fn section(ui: &mut egui::Ui, label: &str) {
    ui.add_space(SECTION_AIR);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), EYEBROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            ui.label(ui::eyebrow(label));
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::empty());
            // Whole device pixels, as `ui::hairline_in_column` explains.
            let ppp = ui.ctx().pixels_per_point();
            let y = ui::hairline_in_column(rect.center().y, ppp, 1.0);
            ui.painter().line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(1.0, theme::color::divider()),
            );
        },
    );
    ui.add_space(SECTION_AIR);
}

/// A sentence under the row above it, wrapped to the card.
///
/// Closer than [`ui::CARD_ROW_GAP`], because a caption belongs to the row above it.
pub fn caption(ui: &mut egui::Ui, text: &str) {
    caption_in(ui, text, theme::text::faint());
}

/// A path-bar card's note under a row's controls (Clean up, Distort): muted at
/// `SMALL_PT`, the controls' own neighbourhood rather than a Settings caption.
pub fn row_note(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(ui::SMALL_PT)
            .color(theme::text::muted()),
    );
}

/// A [`caption`] in a card that spaces its items itself (the script form, the
/// disclosure), so it takes no lead of its own.
pub fn caption_unled(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(ui::CAPTION_PT)
            .color(theme::text::faint()),
    );
}

/// A [`caption`] in `ink`: the lit ink for an answer found, the error's for
/// one that was not (the Assistant tab's *Path* row).
pub fn caption_in(ui: &mut egui::Ui, text: &str, ink: egui::Color32) {
    ui.add_space(3.0);
    ui.label(egui::RichText::new(text).size(ui::CAPTION_PT).color(ink));
}

/// A [`caption`] in the warning amber: a setting that is valid and has a
/// consequence worth naming (autosave off, the trash emptied on delete).
pub fn warn_caption(ui: &mut egui::Ui, text: &str) {
    caption_in(ui, text, theme::color::warn());
}

/// The value column every labelled row's control fills (a dropdown, a colour row
/// with its reset, a field), so their left and right edges line up down a tab.
pub const PREF_CONTROL_W: f32 = 220.0;

/// A [`whole_row`]'s scrub rate for a short range set to the unit, as the nudge
/// fields are: 20pt of travel a step rather than the usual 2.
pub const SLOW_SCRUB: f64 = 0.1;

/// A row's label on the left, in a switch row's size and ink, and its controls on
/// the right: `controls` adds them right to left, first at the edge.
pub fn labelled_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    controls: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    labelled_row_busy(ui, label, false, controls)
}

/// [`labelled_row`] with the loading spinner after the label while `busy`.
pub fn labelled_row_busy<R>(
    ui: &mut egui::Ui,
    label: &str,
    busy: bool,
    controls: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    // A switch row's size and ink, because half these rows *are* switch rows
    // and a label beside one has to match it.
    ui::name_row(ui, label, None, false, busy, controls)
}

/// A labelled dropdown: the question on the left, a `width`-wide `ComboBox`
/// against the right margin holding `options` (`ui.selectable_value` rows).
/// Returns the closed combo's response, for a tooltip.
pub fn choice_row(
    ui: &mut egui::Ui,
    label: &str,
    id: &str,
    width: f32,
    selected: &str,
    options: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    labelled_row(ui, label, |ui| {
        ui.scope(|ui| {
            ui::combo_height(ui);
            egui::ComboBox::from_id_salt(id)
                .icon(ui::combo_chevron)
                .width(width)
                .selected_text(ui::combo_text(selected))
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    options(ui);
                })
                .response
        })
        .inner
    })
}

/// A labelled whole number in the value column, `unit` after it: the guide
/// thickness, the snap distance, the paste offset, the library's autosave, trash
/// and undo history. Rounded and held to `lo..=hi` here as well as by the scrub,
/// which settles a drag and leaves typing alone. `rate` is the scrub's units per
/// point: [`SLOW_SCRUB`] for a short range set to the unit, [`ui::Scrub::whole`]'s
/// usual 0.5 for a long one. Returns whether it is being scrubbed.
pub fn whole_row(
    ui: &mut egui::Ui,
    label: &str,
    unit: &'static str,
    tooltip: &str,
    value: &mut f64,
    (lo, hi): (f64, f64),
    rate: f64,
) -> bool {
    let dragging = labelled_row(ui, label, |ui| {
        let (resp, _) = ui::value_field_suffixed(
            ui,
            egui::vec2(PREF_CONTROL_W, ui::CONTROL_H),
            ui::Prefix::Text(""),
            Some(ui::Suffix {
                text: unit,
                clickable: false,
                tooltip: "",
            }),
            value,
            ui::Scrub::whole(rate).range(lo..=hi),
            |d| d.custom_formatter(ui::number(0)),
        );
        resp.on_hover_text(tooltip).dragged()
    });
    *value = value.round().clamp(lo, hi);
    dragging
}

/// The place every dialog card over the canvas opens — batch rename, tokens
/// import, Colour review and the other tool cards: centred across [`card_lane`]
/// (or else `canvas`), at [`dialog_top`], then `moved` by [`card_drag`]. The
/// command palette, which a person keeps working past, hangs from
/// [`canvas_popup_area`] instead.
pub fn canvas_dialog_area(
    ctx: &egui::Context,
    id: egui::Id,
    canvas: egui::Rect,
    moved: egui::Vec2,
) -> egui::Area {
    let screen = ctx.content_rect();
    let x = card_lane(ctx).unwrap_or(canvas).center().x;
    egui::Modal::default_area(id).anchor(
        egui::Align2::CENTER_TOP,
        egui::vec2(x - screen.center().x, dialog_top(ctx, id)) + moved,
    )
}

/// How far below the window's top the dialog `card` stands: centred on the
/// window's height by the height it opened at, or its [`dialog_step`] began at,
/// then kept, so a card whose rows fold or unfold stays under the pointer.
/// Lifted only as far as a card grown past the window's foot needs. A card not
/// shown last pass starts over.
pub fn dialog_top(ctx: &egui::Context, card: egui::Id) -> f32 {
    let pass = ctx.cumulative_pass_nr();
    let screen = ctx.content_rect();
    let now = ctx
        .memory(|m| m.area_rect(card))
        .map_or(0.0, |r| r.height());
    let kept = ctx.data_mut(|d| {
        let new = DialogTop {
            h: None,
            began: pass,
            pass,
            placed: now,
            stepped: false,
        };
        let e = d.get_temp_mut_or_insert_with(dialog_top_id(card), || new);
        if e.pass + 1 < pass {
            *e = new;
        }
        // Asked twice in a pass, as a modal canvas card does, the second answer is
        // the first's: compared again, `now` would agree with itself.
        if e.pass != pass {
            // `now` is last pass's card, so the first pass that can compare two of
            // this step's heights is the third. A list takes several to reach its own.
            if e.h.is_none() && pass > e.began + 1 && (now - e.placed).abs() < 0.5 {
                e.h = Some(now);
            }
            e.placed = now;
            e.pass = pass;
        }
        e.h
    });
    let top = (screen.height() - kept.unwrap_or(now)) / 2.0;
    top.min(screen.height() - now - SCREEN_MARGIN)
        .max(SCREEN_MARGIN)
}

/// Names the `step` the card `id` shows this pass, for a card that swaps its
/// whole content while open (the file import): on a new step it centres on its
/// new height ([`dialog_top`]), unless it has been dragged. Call it every pass,
/// before the card. A row that folds or a note that comes and goes is no step.
pub fn dialog_step(ctx: &egui::Context, id: &str, step: &'static str) {
    let card = egui::Id::unique(id);
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let key = card.with("dialog-step");
        let last = d.get_temp::<&'static str>(key);
        d.insert_temp(key, step);
        let dragged = d
            .get_temp::<CardDrag>(card_drag_id(card))
            .is_some_and(|c| c.moved != egui::Vec2::ZERO);
        // None before the card's first pass, which `dialog_top` starts itself.
        if let Some(mut e) = d.get_temp::<DialogTop>(dialog_top_id(card))
            && last != Some(step)
        {
            e.stepped = true;
            if !dragged {
                e.h = None;
                e.began = pass;
            }
            d.insert_temp(dialog_top_id(card), e);
        }
    });
}

/// After a card is shown: lay the pass out again when a card that changed
/// [`dialog_step`] came out another height than it was placed by, so it is not
/// seen off its centre for a frame ([`ui::settle_size`] for a dialog).
fn settle_step(ctx: &egui::Context, card: egui::Id) {
    let Some(e) = ctx.data(|d| d.get_temp::<DialogTop>(dialog_top_id(card))) else {
        return;
    };
    let shown = ctx.memory(|m| m.area_rect(card)).map(|r| r.height());
    if e.stepped && shown.is_some_and(|h| (h - e.placed).abs() > 0.5) {
        ctx.request_discard("dialog step changed");
        // The redo may be refused, or its list still growing.
        ctx.request_repaint();
    }
}

fn dialog_top_id(card: egui::Id) -> egui::Id {
    card.with("dialog-top")
}

/// [`dialog_top`]'s memory of one card.
#[derive(Clone, Copy)]
struct DialogTop {
    /// The height it is centred by, once two passes running agree on it.
    h: Option<f32>,
    /// The pass it opened, or its step began, in.
    began: u64,
    /// The pass it was last shown in.
    pass: u64,
    /// The height it was last placed by.
    placed: f32,
    /// Whether it has changed step since it opened.
    stepped: bool,
}

/// Where this frame's cards centre across: the canvas up to the inspector's
/// cards in the editor, `None` elsewhere. Written by `MastikApp::ui` before
/// any card is shown.
pub fn set_card_lane(ctx: &egui::Context, lane: Option<egui::Rect>) {
    ctx.data_mut(|d| match lane {
        Some(l) => {
            d.insert_temp(card_lane_id(), l);
        }
        None => d.remove::<egui::Rect>(card_lane_id()),
    });
}

/// The rect [`set_card_lane`] wrote this frame, if any.
pub fn card_lane(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp::<egui::Rect>(card_lane_id()))
}

fn card_lane_id() -> egui::Id {
    egui::Id::unique("card-lane")
}

/// How far a movable card has been dragged from where it opens, how far it was
/// when last placed, and the pass it was last shown in.
#[derive(Clone, Copy)]
struct CardDrag {
    moved: egui::Vec2,
    placed: egui::Vec2,
    pass: u64,
}

fn card_drag_id(card: egui::Id) -> egui::Id {
    card.with("card-drag")
}

/// Makes the card whose area is `card` movable by its title row this pass
/// ([`card_drag_handle`]) and answers how far it has been dragged, cut so the
/// card stays [`SCREEN_MARGIN`] inside the window. A card not shown last pass
/// starts over, so a closed card reopens where it opens.
pub fn card_drag(ctx: &egui::Context, card: egui::Id) -> egui::Vec2 {
    let pass = ctx.cumulative_pass_nr();
    let shown = ctx.memory(|m| m.area_rect(card));
    let bound = ctx.content_rect().shrink(SCREEN_MARGIN);
    ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with(card_drag_id(card), || CardDrag {
            moved: egui::Vec2::ZERO,
            placed: egui::Vec2::ZERO,
            pass,
        });
        if e.pass + 1 < pass {
            e.moved = egui::Vec2::ZERO;
        } else if let Some(shown) = shown {
            // Measured on last pass's card, placed `e.placed` from where it opens.
            let opens = shown.translate(-e.placed);
            e.moved = keep_inside(opens, e.moved, bound);
        }
        e.placed = e.moved;
        e.pass = pass;
        e.moved
    })
}

/// The title row `rect` of a card: drags the card when [`card_drag`] made it
/// movable this pass; otherwise nothing. Call it before the row's own
/// controls, which keep their clicks over the drag.
pub fn card_drag_handle(ui: &egui::Ui, rect: egui::Rect) {
    let ctx = ui.ctx();
    let card = ui.layer_id().id;
    let key = card_drag_id(card);
    let pass = ctx.cumulative_pass_nr();
    let movable = ctx
        .data(|d| d.get_temp::<CardDrag>(key))
        .is_some_and(|e| e.pass == pass);
    if !movable {
        return;
    }
    // No cursor of its own: the row keeps the arrow, as a window's title bar does.
    let resp = ui.interact(rect, key, egui::Sense::drag());
    let delta = resp.drag_delta();
    if delta == egui::Vec2::ZERO {
        return;
    }
    ctx.data_mut(|d| {
        if let Some(mut e) = d.get_temp::<CardDrag>(key) {
            e.moved += delta;
            d.insert_temp(key, e);
        }
    });
}

/// `delta` cut so `rect` moved by it stays inside `bound`. On an axis where
/// `rect` already lies past an edge it may move only back inward.
fn keep_inside(rect: egui::Rect, delta: egui::Vec2, bound: egui::Rect) -> egui::Vec2 {
    let axis = |lo: f32, hi: f32, min: f32, max: f32, d: f32| {
        d.clamp((min - lo).min(0.0), (max - hi).max(0.0))
    };
    egui::vec2(
        axis(
            rect.left(),
            rect.right(),
            bound.left(),
            bound.right(),
            delta.x,
        ),
        axis(
            rect.top(),
            rect.bottom(),
            bound.top(),
            bound.bottom(),
            delta.y,
        ),
    )
}

/// The most height a [`canvas_dialog_area`]'s card may take: the canvas's
/// height short of [`CANVAS_POPUP_TOP`] at either end.
pub fn canvas_popup_room(canvas: egui::Rect) -> f32 {
    (canvas.height() - 2.0 * CANVAS_POPUP_TOP).max(160.0)
}

#[cfg(test)]
mod card_foot_tests {
    use super::*;

    /// A long note in a card's footer is cut short of its buttons.
    /// flip: `card_foot` painting its note uncut → fails at "short of the
    /// buttons".
    #[test]
    fn a_long_footer_note_stops_short_of_the_buttons() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let note = "cannot trim the document to its flows: a reason that runs on and on";
        let buttons = [
            ("Cancel", FieldButton::Off),
            ("Export…", FieldButton::Primary),
        ];
        let mut first = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            let left = ui.cursor().left();
            let w = 380.0;
            let _ = card_foot(ui, w, note, &buttons, None);
            first = egui::Rect::from_min_max(
                egui::pos2(left + w - CANVAS_CARD_PAD - footer_row_w(ui, &buttons), 0.0),
                egui::pos2(left + w, 1000.0),
            );
        });
        let reach = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("cannot") => {
                    Some(t.visual_bounding_rect().right())
                }
                _ => None,
            })
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(reach.is_finite(), "the fixture: the note is drawn");
        assert!(
            reach <= first.left(),
            "short of the buttons: {reach} vs {}",
            first.left()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A modal card over the canvas whose content takes several passes to grow
    /// stands centred on the height it ends at.
    /// flip: `dialog_top` comparing heights again on a pass's second call → fails.
    #[test]
    fn a_modal_canvas_card_centres_once_it_has_grown() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
        for pass in 0..12 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let h = (100.0 + 60.0 * pass as f32).min(500.0);
            let _ = ctx.run_ui(input, |ui| {
                canvas_card(ui.ctx(), "grows", screen, 300.0, CardHold::Modal, |ui| {
                    ui.allocate_exact_size(egui::vec2(300.0, h), egui::Sense::hover());
                });
            });
        }
        let card = ctx.memory(|m| m.area_rect(egui::Id::unique("grows")));
        let card = card.expect("the card is shown");
        assert!(card.height() >= 500.0, "the fixture: it grew: {card:?}");
        assert!(
            (card.center().y - screen.center().y).abs() < 1.0,
            "{card:?}"
        );
    }

    /// A popover card of a `fit_scroll` list and a footer row shrinks with its
    /// list and grows back: the kit update popover's folds.
    /// flip: `footer_row_noted` laid in `with_layout` (the height left) → fails
    /// at "shrinks".
    #[test]
    fn a_fitted_popover_shrinks_and_grows_with_its_list() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let card = |rows: usize| {
            let mut h = 0.0;
            for _ in 0..4 {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    h = egui::Area::new(egui::Id::unique("fit-card"))
                        .fixed_pos(egui::pos2(10.0, 10.0))
                        .show(ui.ctx(), |ui| {
                            menu_frame(POPOVER_PAD).show(ui, |ui| {
                                ui.set_width(300.0);
                                fit_scroll(ui, "fit-list", 400.0, |ui| {
                                    for _ in 0..rows {
                                        ui.allocate_exact_size(
                                            egui::vec2(300.0, MENU_ROW_H),
                                            egui::Sense::hover(),
                                        );
                                    }
                                });
                                let buttons = [("Later", FieldButton::Off)];
                                crate::ui::footer_row(ui, &buttons);
                            });
                        })
                        .response
                        .rect
                        .height();
                });
            }
            h
        };
        let tall = card(10);
        let short = card(2);
        assert!(
            short < tall - 7.0 * MENU_ROW_H,
            "shrinks: {short:.1} after {tall:.1}"
        );
        let again = card(10);
        assert!(
            (again - tall).abs() < 1.0,
            "grows back: {again:.1}, was {tall:.1}"
        );
    }
}
