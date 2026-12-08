use super::color::text_a;
use eframe::egui::Color32;
/// ~88%.
pub fn strong() -> Color32 {
    text_a(224)
}
/// ~62%.
pub fn muted() -> Color32 {
    text_a(158)
}
/// ~45%.
pub fn dim() -> Color32 {
    text_a(115)
}
/// ~38%.
pub fn faint() -> Color32 {
    text_a(97)
}
/// **A control that cannot be used**, as distinct from one that is merely
/// quiet: ~31%, below [`faint`], which stays the tier for placeholders, hints
/// and secondary labels.
///
/// 79 is matched, not chosen: `Ui::disable` fades by `Visuals::disabled_alpha`
/// (0.5), so a [`muted`] glyph disabled that way paints at 79, and colour-based
/// disabling (`icon_button`'s `enabled: false`, `FieldButton::Disabled`) must
/// land on the same ink. It also stays well apart from the "off" tiers
/// (`HIDDEN_OPACITY` over muted is 95, a hidden or locked layer row is
/// [`off`]), so dimmed-because-off and dimmed-because-unavailable differ.
pub fn disabled() -> Color32 {
    text_a(79)
}
/// **A row that is off** — a hidden or locked layer, a style or variable that
/// does not apply: ~40%, a step above [`faint`] so the row still reads as its
/// list's own, and apart from [`disabled`].
pub fn off() -> Color32 {
    text_a(102)
}
