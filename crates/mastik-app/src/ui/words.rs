//! The app's words on screen — notes, notices, empty states and the counting helpers.

use super::*;

pub use mastik_core::words::{count, count_as, upper_first};

/// What a list says when it has nothing to show (a search that matched
/// nothing, an empty list): one line of [`SMALL_PT`] `text::dim()`, without a
/// closing period. It paints no inset of its own; a caller wanting the rows'
/// places it.
pub fn empty_note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(SMALL_PT)
                .color(theme::text::dim()),
        )
        .wrap(),
    )
}

/// A card's note: in place of rows the selection cannot show (the layers
/// disagree, or the card edits one at a time), or under a row, what it does or
/// what holds it back. One sentence of [`SMALL_PT`] `text::faint()`, wrapped,
/// without a closing period, as [`empty_note`]'s.
pub fn selection_note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(SMALL_PT)
                .color(theme::text::faint()),
        )
        .wrap(),
    )
}

/// A glyph that leads a line of [`SMALL_PT`] words: smaller than
/// [`CONTROL_GLYPH_PT`], which leads a control rather than prose.
pub const NOTE_GLYPH_PT: f32 = 13.0;

/// A card's warning or notice under its controls (the design Export card's
/// merged colours, the prototype export's heavy pictures): `glyph` at
/// [`NOTE_GLYPH_PT`] in `ink`, then `text` wrapped at [`SMALL_PT`] in
/// `text::muted()`, and under it the [`word_link`] `act` when given. Answers
/// whether the act was clicked.
pub fn note_line(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    text: &str,
    act: Option<&str>,
) -> bool {
    note_line_acts(ui, glyph, ink, text, act.as_slice()).is_some()
}

/// A [`note_line`] whose [`word_link`] acts sit side by side under the words
/// (the brush layer's *Select them* and *Bake them*). Answers which was
/// clicked.
pub fn note_line_acts(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    text: &str,
    acts: &[&str],
) -> Option<usize> {
    note_line_full(ui, glyph, ink, None, theme::text::muted(), text, acts)
}

/// A [`note_line`] headed by `head` at [`CONTROL_PT`] in `text::strong()` over
/// its words, for a notice that takes a section's place and names a state (the
/// Layout card's *Absolutely positioned*, *Hidden*, *Mask*): the glyph in
/// `text::dim()` against the heading.
pub fn note_block(ui: &mut egui::Ui, glyph: &str, head: &str, text: &str) {
    note_line_full(
        ui,
        glyph,
        theme::text::dim(),
        Some(head),
        theme::text::muted(),
        text,
        &[],
    );
}

/// The ground a notice stands on when it must stand apart from the card or
/// pane around it, by [`Notice`] tone. Its body is a [`note_line`]'s parts.
pub fn notice_frame(tone: Notice) -> egui::Frame {
    let frame = egui::Frame::NONE
        .corner_radius(egui::CornerRadius::same(BUTTON_R))
        .inner_margin(egui::Margin::symmetric(10, 8));
    match tone {
        Notice::Plain => frame.stroke(egui::Stroke::new(1.0, color::field_border())),
        Notice::Accent => frame.fill(color::accent().gamma_multiply(0.14)),
        Notice::Danger => frame
            .fill(color::danger_900())
            .stroke(egui::Stroke::new(1.0, color::danger_800())),
    }
}

/// A [`notice_frame`]'s tone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    /// A hairline only: what holds a surface back, in its place (the assistant's
    /// composer when it cannot send).
    Plain,
    /// An accent wash: what the app just did on the person's behalf, which they
    /// may undo (the Layout card's resize receipt).
    Accent,
    /// The danger ground: something failed (the assistant's ended reply).
    Danger,
}

/// A [`note_line`] whose words wear `words` too, not the muted ink: a line that
/// is itself the warning (an import field's refusal in [`theme::color::warn`]),
/// or itself quiet (*Reading…* in the faint ink).
pub fn note_line_inked(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    words: egui::Color32,
    text: &str,
) {
    note_line_full(ui, glyph, ink, None, words, text, &[]);
}

/// The one painter behind [`note_line_acts`], [`note_line_inked`] and
/// [`note_block`].
fn note_line_full(
    ui: &mut egui::Ui,
    glyph: &str,
    ink: egui::Color32,
    head: Option<&str>,
    words: egui::Color32,
    text: &str,
    acts: &[&str],
) -> Option<usize> {
    /// Between the glyph and the words.
    const GAP: f32 = 6.0;
    /// Between the words and the acts under them.
    const ACT_GAP: f32 = 2.0;
    /// Between two acts.
    const ACTS_GAP: f32 = 12.0;
    let mut clicked = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.label(theme::icon_text(glyph, NOTE_GLYPH_PT, ink));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = ACT_GAP;
            if let Some(head) = head {
                ui.label(
                    egui::RichText::new(head)
                        .size(CONTROL_PT)
                        .color(theme::text::strong()),
                );
            }
            ui.add(egui::Label::new(egui::RichText::new(text).size(SMALL_PT).color(words)).wrap());
            if !acts.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ACTS_GAP;
                    for (i, act) in acts.iter().enumerate() {
                        if word_link(ui, act, false).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            }
        });
    });
    clicked
}

/// A [`note_line`] with no act whose whole line says `tip` under the pointer
/// (the List card's warnings naming the cells they count).
pub fn note_line_tip(ui: &mut egui::Ui, glyph: &str, ink: egui::Color32, text: &str, tip: &str) {
    let rect = ui
        .scope(|ui| note_line(ui, glyph, ink, text, None))
        .response
        .rect;
    // A scope's own response is never hovered, so the line is sensed on its rect.
    ui.interact(
        rect,
        ui.scope_id().with(("note-tip", text)),
        egui::Sense::hover(),
    )
    .on_hover_text(tip);
}

/// What a whole surface says when it is empty, where [`empty_note`] is too
/// little: an optional glyph, a [`CONTROL_PT`] heading in `text::strong()` and a
/// [`SMALL_PT`] `text::dim()` line saying how to fill it, centred. `below` adds
/// what follows inside the same centred column, such as a button. The caller sets
/// the air above, which depends on the surface; the gaps inside are its own, so
/// a panel laid out with no item spacing does not stack the lines onto the glyph.
pub fn empty_state<R>(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    head: &str,
    sub: &str,
    below: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    empty_state_ink(ui, glyph, theme::text::dim(), head, sub, below)
}

/// [`empty_state`] whose glyph wears `ink`: [`theme::color::warn`] for a surface
/// empty because something is wrong rather than because nothing is there yet
/// (the library's missing folder).
pub fn empty_state_ink<R>(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    ink: egui::Color32,
    head: &str,
    sub: &str,
    below: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = EMPTY_GAP;
        if let Some(g) = glyph {
            ui.label(theme::icon_text(g, EMPTY_GLYPH_PT, ink));
        }
        ui.label(
            egui::RichText::new(head)
                .size(CONTROL_PT)
                .color(theme::text::strong()),
        );
        ui.add_space(-4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(sub)
                    .size(SMALL_PT)
                    .color(theme::text::dim()),
            )
            .wrap(),
        );
        below(ui)
    })
    .inner
}

/// An [`empty_state`]'s glyph: larger than a row's, since it stands alone.
pub const EMPTY_GLYPH_PT: f32 = 18.0;

/// The air a panel leaves above its [`empty_state`] (the rail panels', the
/// assistant's, the variables browser's).
pub const EMPTY_AIR: f32 = 40.0;

/// A line saying what a panel is still waiting for (*Reading Phosphor…*), at
/// the caption size in the dim ink, with a little air under it before what
/// arrives.
pub fn pending_line(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(CAPTION_PT)
            .color(theme::text::dim()),
    );
    ui.add_space(4.0);
}

/// The gap between an [`empty_state`]'s lines: the styles and variables
/// browser's item spacing, which the heading pulls 4pt closer to its line.
const EMPTY_GAP: f32 = 10.0;
