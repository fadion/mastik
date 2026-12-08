use super::color::by_theme;
use eframe::egui::Color32;
/// `local`, `if`, `end`…
pub fn keyword() -> Color32 {
    by_theme(
        Color32::from_rgb(0xc4, 0x9c, 0xf0),
        Color32::from_rgb(0x7a, 0x3c, 0xb8),
    )
}
/// A number, and `true`, `false`, `nil`.
pub fn literal() -> Color32 {
    by_theme(
        Color32::from_rgb(0xf0, 0x9a, 0x6a),
        Color32::from_rgb(0xa4, 0x4a, 0x0a),
    )
}
pub fn string() -> Color32 {
    by_theme(
        Color32::from_rgb(0xa8, 0xd6, 0x8c),
        Color32::from_rgb(0x2f, 0x74, 0x18),
    )
}
/// The standard library: `math`, `ipairs`, `string.format`…
pub fn builtin() -> Color32 {
    by_theme(
        Color32::from_rgb(0x6c, 0xc8, 0xc8),
        Color32::from_rgb(0x0b, 0x6e, 0x72),
    )
}
/// A name called or defined that is neither Mastik's nor the library's.
pub fn function() -> Color32 {
    by_theme(
        Color32::from_rgb(0xe8, 0xd2, 0x8a),
        Color32::from_rgb(0x75, 0x5c, 0x00),
    )
}
