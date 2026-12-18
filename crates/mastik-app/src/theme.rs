//! Visual theme for the app chrome: the "Nocturne" design realized in egui, in a
//! dark and a light palette.
//!
//! Every panel ground is the near-neutral text colour mixed toward black (dark)
//! or white (light), with a single steel-blue accent. The mixed values are frozen
//! here as `Color32` values, since egui has no `color-mix`.
//!
//! This module is where the design tokens become egui `Style`/`Visuals`/fonts;
//! [`apply`] switches the palette and restyles egui together.

use eframe::egui;
use std::sync::Arc;

/// Palette. The chrome's colours change with the theme, so each is read through
/// a function of its own name ([`color::bg`], [`text::dim`]). The canvas marks —
/// selection, key, component, measure, point — are drawn over artwork rather
/// than over the chrome, and stay constants.
///
/// No `#[allow(dead_code)]` here: `dead_code` reports a colour that loses its
/// last caller.
pub mod color;

/// Muted text tiers, named for what each is used for.
pub mod text;

/// The script editor's syntax inks. Their own set rather than the status
/// colours: a favourite's star and a warning are one orange, which made a
/// keyword and a string read alike. Mastik's own names keep the accent and a
/// comment [`text::faint`]; each ink here holds text contrast on every ground.
pub mod code;

/// The app's own icon glyphs, by name, in `assets/fonts/MastikIcons.ttf`. Render
/// with [`icon_text`] or [`icon_font`] so they use the icon family.
///
/// # Adding an icon
///
/// Draw it into **`assets/icons/glyphs.json`** on the 16-unit grid (a 1-unit
/// stroke centred on half units, so a straight line covers one pixel row at
/// 100%), under the name this module derives from the constant (`FOLDER_SIMPLE` →
/// `"folder-simple"`) and a free Private Use Area codepoint; rebuild the font with
/// `assets/icons/build_font.py`; add the constant and its `ALL` row. The tests
/// check that the JSON, the constants and the font agree, the font by a stamp of
/// the JSON it was built from.
///
/// The `#[allow(dead_code)]` sits on the individual unused constants, each with
/// its reason, not on the module, so the next glyph to lose its last call site
/// warns.
pub mod icon;

/// Name of the icon font family registered by [`install`].
const ICONS: &str = "mastik-icons";

/// Build a `RichText` that renders `glyph` from the icon font at `size`, in `col`.
pub fn icon_text(glyph: &str, size: f32, col: egui::Color32) -> egui::RichText {
    egui::RichText::new(glyph)
        .family(egui::FontFamily::Name(ICONS.into()))
        .size(size)
        .color(col)
}

/// A `FontId` for the icon font at `size` (for direct `painter.text`).
pub fn icon_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(ICONS.into()))
}

/// A test context's frames have no renderer to apply their texture updates, and
/// epaint asserts that a frame's output never drops them unhandled; this clears
/// them as each frame ends. Never installed outside tests, where eframe applies them.
#[cfg(test)]
pub(crate) struct DropTextures;

#[cfg(test)]
impl egui::Plugin for DropTextures {
    fn debug_name(&self) -> &'static str {
        "DropTextures"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        output.textures_delta.clear();
    }
}

/// A bare context for a test, with [`DropTextures`] and nothing else of the theme.
#[cfg(test)]
pub(crate) fn test_context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.add_plugin(DropTextures);
    ctx
}

/// egui's own `TextEdit` style without its height floor (`interact_size.y`): an
/// edit is as tall as its frame and line, so one `ui::edit_frame` sizes for a
/// box shorter than the floor stays inside that box.
struct EditStyle;

impl egui::theme::StyleProvider<egui::widget_style::TextEditStyle> for EditStyle {
    fn style(
        &mut self,
        args: &egui::widget_style::StyleArgs<'_>,
    ) -> egui::widget_style::TextEditStyle {
        let mut s = egui::theme::StyleProvider::<egui::widget_style::TextEditStyle>::style(
            &mut egui::theme::DefaultStyle,
            args,
        );
        s.atom_layout.min_size.y = 0.0;
        s
    }
}

/// Install the theme's fonts and style onto the egui context. Call once at
/// startup.
pub fn install(ctx: &egui::Context) {
    #[cfg(test)]
    ctx.add_plugin(DropTextures);
    install_fonts(ctx);
    install_style(ctx);
    ctx.replace_widget_theme::<egui::widget_style::TextEditStyle>(EditStyle);
    // `Ctrl` and `+`/`−` zoom the artwork (`Action::ZoomIn`/`ZoomOut`), not the
    // app: egui's own chord handling would rescale `pixels_per_point` on the same
    // keystroke. The app owns the keymap (`input::resolve`).
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

fn install_fonts(ctx: &egui::Context) {
    // Bundled Inter (the same variable font core shapes text with) for all UI
    // text, and the app's own icon font for icon glyphs.
    static INTER: &[u8] = include_bytes!("../../mastik-core/assets/fonts/Inter-Variable.ttf");
    static ICONS_TTF: &[u8] = include_bytes!("../assets/fonts/MastikIcons.ttf");
    static NOTO_EMOJI: &[u8] = include_bytes!("../assets/fonts/NotoEmoji.ttf");

    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "inter".to_owned(),
        Arc::new(egui::FontData::from_static(INTER)),
    );
    fonts.font_data.insert(
        ICONS.to_owned(),
        Arc::new(egui::FontData::from_static(ICONS_TTF)),
    );

    // A current Noto Emoji, monochrome, ahead of egui's own, which predates
    // Unicode 12 and draws 🟪 or 🟡 in an imported page name as tofu. Scaled as
    // egui scales its copy.
    fonts.font_data.insert(
        "noto-emoji".to_owned(),
        Arc::new(
            egui::FontData::from_static(NOTO_EMOJI).tweak(egui::FontTweak {
                scale: 0.81,
                ..Default::default()
            }),
        ),
    );

    // Inter leads both text families, the emoji next (built-in fonts remain as
    // fallbacks).
    let proportional = fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    proportional.insert(0, "inter".to_owned());
    proportional.insert(1, "noto-emoji".to_owned());
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .insert(1, "noto-emoji".to_owned());

    // A dedicated family for icon glyphs; falls back to Inter for any stray text.
    fonts.families.insert(
        egui::FontFamily::Name(ICONS.into()),
        vec![ICONS.to_owned(), "inter".to_owned()],
    );

    ctx.set_fonts(fonts);
}

fn install_style(ctx: &egui::Context) {
    let preference = match color::theme() {
        color::Theme::Dark => egui::ThemePreference::Dark,
        color::Theme::Light => egui::ThemePreference::Light,
    };
    ctx.set_theme(preference);
    ctx.all_styles_mut(install_style_into);
}

/// Paint the chrome in `theme` from the next frame: the palette, and egui's own
/// style, whose widget colours are copied out of the palette when installed.
pub fn apply(ctx: &egui::Context, theme: color::Theme) {
    color::set_theme(theme);
    install_style(ctx);
    ctx.request_repaint();
}

/// Bring the chrome in line with `pref`, resolving *System* against the OS (dark
/// when it does not say). Cheap when nothing changed, so it runs every frame —
/// which is also how an OS switch under *System* is followed. True when it
/// changed the theme: a `Ui` built earlier in the pass still holds the old style.
pub fn follow(ctx: &egui::Context, pref: crate::prefs::ThemePref) -> bool {
    use crate::prefs::ThemePref;
    let want = match pref {
        ThemePref::Dark => color::Theme::Dark,
        ThemePref::Light => color::Theme::Light,
        ThemePref::System => match ctx.system_theme() {
            Some(egui::Theme::Light) => color::Theme::Light,
            _ => color::Theme::Dark,
        },
    };
    let changed = want != color::theme();
    if changed {
        apply(ctx, want);
    }
    changed
}

fn install_style_into(style: &mut egui::Style) {
    use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

    // egui's text styles, from the chrome's type scale (`ui::*_PT`).
    use crate::ui::{BODY_PT, CAPTION_PT, CONTROL_PT, HEAD_PT};
    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(HEAD_PT, FontFamily::Proportional),
        ),
        (
            TextStyle::Body,
            FontId::new(BODY_PT, FontFamily::Proportional),
        ),
        // A button's word, a dropdown row, a `DragValue`'s number.
        (
            TextStyle::Button,
            FontId::new(CONTROL_PT, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(CAPTION_PT, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(CONTROL_PT, FontFamily::Monospace),
        ),
    ]
    .into();

    let v = &mut style.visuals;
    v.dark_mode = color::theme() == color::Theme::Dark;
    v.override_text_color = Some(color::text());
    v.panel_fill = color::bg();
    v.window_fill = color::card();
    v.extreme_bg_color = color::field(); // text-edit / input backgrounds
    v.faint_bg_color = color::card();
    v.hyperlink_color = color::accent();
    // `ui::menu_frame`'s hairline: egui strokes only its own popups with this
    // (every app window passes a frame), and a dropdown's list is a menu. Opaque
    // on the fill, as a popup's stroke is painted beside it.
    v.window_stroke = Stroke::new(crate::ui::MENU_BORDER, color::text_on(color::card(), 15));
    v.window_corner_radius = CornerRadius::same(6);
    // egui's own popups (a `ComboBox`'s list, `Popup::menu`, a tooltip) round as
    // `ui::menu_frame` does, so a flyout hung off one matches it.
    v.menu_corner_radius = CornerRadius::same(crate::ui::BUTTON_R);
    // egui's default is darker and tighter than a menu's.
    v.popup_shadow = crate::ui::MENU_SHADOW;

    // Selection (used by text fields, selectable_label highlight, etc.).
    v.selection.bg_fill = color::accent_800();
    v.selection.stroke = Stroke::new(1.0, color::accent_300());

    let r5 = CornerRadius::same(crate::ui::BUTTON_R);
    let w = &mut v.widgets;

    // Non-interactive (labels, separators): no fill, faint divider strokes.
    w.noninteractive.bg_fill = Color32::TRANSPARENT;
    w.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    w.noninteractive.bg_stroke = Stroke::new(1.0, color::divider());
    w.noninteractive.fg_stroke = Stroke::new(1.0, text::muted());
    w.noninteractive.corner_radius = r5;

    // Inactive (resting buttons / controls): field ground, hairline border.
    w.inactive.bg_fill = color::field();
    w.inactive.weak_bg_fill = color::field();
    w.inactive.bg_stroke = Stroke::new(1.0, color::field_border());
    w.inactive.fg_stroke = Stroke::new(1.0, text::strong());
    w.inactive.corner_radius = r5;
    w.inactive.expansion = 0.0;

    // Hovered and pressed: the hover ground, the hairline unchanged, as
    // `ui::button_face` hovers. Open (a dropdown's list is up) keeps that face and
    // takes the accent_700 hairline that ties the list to its field.
    for ws in [&mut w.hovered, &mut w.active, &mut w.open] {
        ws.bg_fill = color::hover();
        ws.weak_bg_fill = color::hover();
        ws.bg_stroke = Stroke::new(1.0, color::field_border());
        ws.fg_stroke = Stroke::new(1.0, color::text());
        ws.corner_radius = r5;
        ws.expansion = 0.0;
    }
    w.open.bg_stroke = Stroke::new(1.0, color::accent_700());

    // egui's "this rect changed id" warning is off: it paints a red outline for a
    // frame whenever a Fill or Stroke list gets shorter, because paint rows are
    // salted with the paint's index (`carried_unit`) and deleting one shifts the
    // top row's id. Its state should not carry over, so the warning is a false
    // positive. No per-widget switch exists; `warn_on_id_clash` stays on.
    //
    // Guarded because `Style::debug` does not exist in a release build, and only
    // `cargo build --release` would catch an unguarded line.
    #[cfg(debug_assertions)]
    {
        style.debug.warn_if_rect_changes_id = false;
    }

    // No label is selectable text: a selectable label shows an I-beam and drags
    // out a highlight, wrong for chrome, especially headers that toggle a card.
    // Off at the style rather than per label. Labels that act as buttons keep an
    // explicit `Sense::click()`, since `selectable` and `sense` are separate
    // fields; a `TextEdit` sets its own cursor.
    style.interaction.selectable_labels = false;

    // Dense spacing (Nocturne is 0.7× density).
    let s = &mut style.spacing;
    s.item_spacing = egui::vec2(7.0, 6.0);
    s.button_padding = egui::vec2(8.0, 4.0);
    s.interact_size = egui::vec2(24.0, 24.0);
    s.icon_width = 15.0;
    s.icon_width_inner = 10.0;
    s.menu_margin = egui::Margin::same(crate::ui::MENU_PAD as i8);
    s.indent = 16.0;
    // Every dropdown's list is as tall as its rows up to this, then scrolls.
    s.combo_height = crate::ui::DROPDOWN_MAX_H;
}

/// WCAG contrast of the premultiplied `ink` composited over the opaque `ground`.
#[cfg(test)]
pub(crate) fn contrast(ink: egui::Color32, ground: egui::Color32) -> f32 {
    let lum = |c: [f32; 3]| {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    };
    let g = over(ink, ground);
    let (x, y) = (
        lum([
            g[0] as f32 / 255.0,
            g[1] as f32 / 255.0,
            g[2] as f32 / 255.0,
        ]),
        lum([
            ground[0] as f32 / 255.0,
            ground[1] as f32 / 255.0,
            ground[2] as f32 / 255.0,
        ]),
    );
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The premultiplied `top` composited over the opaque `ground`, opaque.
#[cfg(test)]
pub(crate) fn over(top: egui::Color32, ground: egui::Color32) -> egui::Color32 {
    let a = top.a() as f32 / 255.0;
    let c = |i: usize| (top[i] as f32 + ground[i] as f32 * (1.0 - a)).round() as u8;
    egui::Color32::from_rgb(c(0), c(1), c(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    /// Emoji a Penpot page name carries, Unicode 12's coloured squares and circles
    /// among them, draw a glyph rather than the missing-glyph box, in both text
    /// families. `Fonts::has_glyph` answers false for every emoji whatever the
    /// fonts hold, so this compares atlas rects with an unassigned code point's.
    /// flip: drop "noto-emoji" from the proportional family → fails on 🟪.
    #[test]
    fn emoji_in_a_name_draw_a_glyph_not_tofu() {
        let ctx = crate::theme::test_context();
        install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        for font in [
            egui::FontId::proportional(12.0),
            egui::FontId::monospace(12.0),
        ] {
            let uv = |s: &str| {
                let g = ctx.fonts_mut(|f| {
                    f.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE)
                });
                g.rows[0].glyphs[0].uv_rect
            };
            let tofu = uv("\u{10FFFD}");
            for c in ["🟪", "🟡", "❄", "🔶", "😀", "🫠"] {
                assert_ne!(uv(c), tofu, "{c} in {font:?}");
            }
        }
    }

    /// Every glyph the app names is laid out, read back out of the font atlas, and
    /// has to have ink that differs from the missing-glyph box: a wrong codepoint,
    /// or a font not rebuilt after `glyphs.json` changed, lays out fine and renders
    /// blank or as `.notdef`. It reads `icon::ALL`, so coverage cannot drift behind
    /// the constants; `the_glyph_source_names_every_icon_at_its_codepoint` pins
    /// each name to its codepoint.
    #[test]
    fn every_named_icon_has_a_glyph_behind_it() {
        let ctx = crate::theme::test_context();
        install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let icons: &[(&str, &str)] = icon::ALL;

        // The glyph's size and alpha out of the atlas, which for premultiplied
        // white text *is* the drawing. Counting ink is not enough: a codepoint the
        // font lacks lays out as a `.notdef` box, so a missing glyph is detected by
        // matching that box's fingerprint.
        let coverage = |glyph: &str| -> (usize, usize, Vec<u8>) {
            let galley = ctx.fonts_mut(|f| {
                f.layout_no_wrap(glyph.to_owned(), icon_font(16.0), egui::Color32::WHITE)
            });
            let Some(uv) = galley
                .rows
                .first()
                .and_then(|r| r.row.glyphs.first())
                .map(|g| g.uv_rect)
            else {
                return (0, 0, Vec::new());
            };
            if uv.is_nothing() {
                return (0, 0, Vec::new());
            }
            let image = ctx.fonts(|f| f.image());
            let (x0, x1) = (u32::from(uv.min[0]), u32::from(uv.max[0]));
            let (y0, y1) = (u32::from(uv.min[1]), u32::from(uv.max[1]));
            let mut px = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y as usize * image.width() + x as usize;
                    px.push(image.pixels().get(i).map_or(0, |p| p.a()));
                }
            }
            ((x1 - x0) as usize, (y1 - y0) as usize, px)
        };

        // A Private Use Area codepoint the icon font does not define, so the result
        // is the fallback's answer: the icon font's own `.notdef`, which may draw
        // nothing, in which case the ink check below is what catches a missing icon.
        let notdef = coverage("\u{efff}");

        for (name, glyph) in icons {
            let got = coverage(glyph);
            let ink = got.2.iter().filter(|a| **a > 0).count();
            assert!(
                ink > 8,
                "{name} (U+{:04X}) inked {ink} texels — the codepoint is wrong or the \
                 font does not have it",
                glyph.chars().next().map(u32::from).unwrap_or(0)
            );
            assert!(
                got != notdef,
                "{name} (U+{:04X}) came back as the *missing-glyph box*, not as an icon \
                 — the icon font does not define that codepoint; rebuild it from \
                 assets/icons/glyphs.json",
                glyph.chars().next().map(u32::from).unwrap_or(0)
            );
        }
    }

    /// The two block-indent arrows are different glyphs and each carries its bar on
    /// the edge its number measures from (see `icon::ARROW_LINE_LEFT`). Column ink
    /// is asserted rather than a pixel-exact mirror, since antialiasing is not
    /// mirrored.
    #[test]
    fn the_block_indent_arrows_bar_the_edge_they_measure_from() {
        let ctx = crate::theme::test_context();
        install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        // Per-column ink, read out of the font atlas.
        let columns = |glyph: &str| -> Vec<u32> {
            let galley = ctx.fonts_mut(|f| {
                f.layout_no_wrap(glyph.to_owned(), icon_font(24.0), egui::Color32::WHITE)
            });
            let uv = galley.rows[0].row.glyphs[0].uv_rect;
            let image = ctx.fonts(|f| f.image());
            let (x0, x1) = (u32::from(uv.min[0]), u32::from(uv.max[0]));
            let mut ink = vec![0_u32; (x1 - x0) as usize];
            for y in u32::from(uv.min[1])..u32::from(uv.max[1]) {
                for x in x0..x1 {
                    let i = y as usize * image.width() + x as usize;
                    ink[(x - x0) as usize] += u32::from(image.pixels().get(i).map_or(0, |p| p.a()));
                }
            }
            ink
        };
        let left = columns(icon::ARROW_LINE_LEFT);
        let right = columns(icon::ARROW_LINE_RIGHT);
        assert_ne!(
            left, right,
            "the start and end indents would draw the same icon"
        );
        for (name, ink, bar_at_start) in [
            ("arrow-line-left", &left, true),
            ("arrow-line-right", &right, false),
        ] {
            let (first, last) = (ink[0], ink[ink.len() - 1]);
            let (bar, away) = if bar_at_start {
                (first, last)
            } else {
                (last, first)
            };
            assert!(
                bar > away * 2,
                "{name} should be a solid bar against {} edge and near-empty at the \
                 other; column ink was {ink:?}",
                if bar_at_start { "the start" } else { "the end" }
            );
        }
    }

    /// Every icon constant the icon module's own source declares, as its name
    /// paired with the glyph behind it.
    ///
    /// Rust cannot enumerate `pub const`s, so this parses `theme/icon.rs`'s own
    /// source (`include_str!`). The name is derived from the identifier
    /// (`FOLDER_SIMPLE` → `"folder-simple"`), which lets the test below check the
    /// pairing as well as the membership.
    fn declared_icons() -> Vec<(String, String)> {
        let body = include_str!("theme/icon.rs");
        let mut out = Vec::new();
        for line in body.lines() {
            let Some(rest) = line.trim_start().strip_prefix("pub const ") else {
                continue;
            };
            let Some((name, rest)) = rest.split_once(':') else {
                continue;
            };
            // `ALL` is the catalogue, not an icon in it.
            if name == "ALL" {
                continue;
            }
            let hex = rest
                .split_once("\\u{")
                .unwrap_or_else(|| panic!("`{name}` is not a single `\\u{{…}}` escape: {rest}"))
                .1
                .split_once('}')
                .unwrap_or_else(|| panic!("`{name}` has an unterminated `\\u{{` escape"))
                .0;
            let glyph = u32::from_str_radix(hex, 16)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or_else(|| panic!("`{name}`'s escape U+{hex} is not a character"));
            out.push((
                name.to_ascii_lowercase().replace('_', "-"),
                glyph.to_string(),
            ));
        }
        out
    }

    /// `icon::ALL` has to list every constant the module declares, or the atlas
    /// test silently stops covering the newest icons. A mismatch means an icon was
    /// added without being listed: add it, do not relax this test. Count equality
    /// would miss a count-preserving corruption, so names, pairing and glyph
    /// distinctness are asserted separately.
    ///
    /// flip: `("selection", SELECTION)` → `("diamond", DIAMOND)` → fails at the
    /// duplicate-name assertion; one entry deleted → fails at the membership
    /// assertion; `("selection", DIAMOND)` beside `("diamond", DIAMOND)` → fails
    /// at the pairing assertion; `SELECTION`'s codepoint set to `DIAMOND`'s →
    /// fails at the distinctness assertion, with the other tests green.
    #[test]
    fn the_catalogue_lists_every_icon_it_declares() {
        let declared = declared_icons();
        let by_name: std::collections::BTreeMap<&str, &str> = declared
            .iter()
            .map(|(name, glyph)| (name.as_str(), glyph.as_str()))
            .collect();
        assert_eq!(
            by_name.len(),
            declared.len(),
            "two constants in the icon module derive one name, so one of \
             them can never be listed"
        );

        let mut listed: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
        for (name, glyph) in icon::ALL {
            assert!(
                listed.insert(name, glyph).is_none(),
                "`{name}` is listed twice in ALL, which means some other constant \
                 is listed not at all — and the atlas test above only ever sees ALL"
            );
        }

        let missing: Vec<&str> = by_name
            .keys()
            .copied()
            .filter(|name| !listed.contains_key(name))
            .collect();
        let unknown: Vec<&str> = listed
            .keys()
            .copied()
            .filter(|name| !by_name.contains_key(name))
            .collect();
        assert!(
            missing.is_empty() && unknown.is_empty(),
            "ALL and the constants disagree. Declared but not listed: {missing:?} — \
             add them to ALL, or the atlas test stops covering them. Listed but not \
             declared: {unknown:?} — a name in ALL that no constant derives is a \
             glyph nothing draws."
        );

        for (name, glyph) in &listed {
            assert_eq!(
                by_name[name], *glyph,
                "ALL pairs `{name}` with a glyph that is not the one the constant \
                 of that name holds — so one icon is drawn under another's name and \
                 the count, the names and the atlas test all agree it is fine"
            );
        }

        let mut glyphs: Vec<&str> = listed.values().copied().collect();
        glyphs.sort_unstable();
        let before = glyphs.len();
        glyphs.dedup();
        assert_eq!(
            before,
            glyphs.len(),
            "two names in ALL share one codepoint. That is the *two verbs, one \
             picture* failure `icon::BROOM`'s own comment is about, and it is what a \
             copy-paste slip in the table produces; {} of {before} entries are \
             distinct",
            glyphs.len()
        );
    }

    /// `assets/icons/glyphs.json`, the font's source, draws exactly the icons
    /// `icon::ALL` lists, each at the constant's codepoint. A drawing under another
    /// name or codepoint builds into a font that inks every glyph, so the atlas
    /// test cannot see it.
    ///
    /// flip: `hexagon-fill`'s codepoint in the JSON set to `U+E2AE` → fails at the
    /// codepoint assertion.
    #[test]
    fn the_glyph_source_names_every_icon_at_its_codepoint() {
        #[derive(serde::Deserialize)]
        struct Glyph {
            name: String,
            codepoint: String,
        }
        let source: Vec<Glyph> = serde_json::from_str(include_str!("../assets/icons/glyphs.json"))
            .expect("glyphs.json parses");
        let drawn: std::collections::BTreeMap<&str, &str> = source
            .iter()
            .map(|g| (g.name.as_str(), g.codepoint.as_str()))
            .collect();
        assert_eq!(
            drawn.len(),
            source.len(),
            "a name is drawn twice in glyphs.json"
        );

        let listed: std::collections::BTreeSet<&str> = icon::ALL.iter().map(|(n, _)| *n).collect();
        let undrawn: Vec<&&str> = listed.iter().filter(|n| !drawn.contains_key(**n)).collect();
        let unlisted: Vec<&&str> = drawn.keys().filter(|n| !listed.contains(**n)).collect();
        assert!(
            undrawn.is_empty() && unlisted.is_empty(),
            "glyphs.json and icon::ALL disagree. Listed but not drawn: {undrawn:?}. \
             Drawn but not listed: {unlisted:?}"
        );

        for (name, glyph) in icon::ALL {
            let want = format!("U+{:04X}", glyph.chars().next().map_or(0, u32::from));
            assert_eq!(
                drawn[name], want,
                "glyphs.json draws `{name}` at a codepoint the constant does not hold"
            );
        }
    }

    /// `MastikIcons.ttf` carries the stamp `build_font.py` writes from the
    /// `glyphs.json` it was built from, so a drawing edited without a rebuild
    /// fails here; the atlas test only sees that every codepoint inks.
    ///
    /// flip: one character of a path in glyphs.json changed without a rebuild →
    /// fails at the stamp assertion.
    #[test]
    fn the_font_was_built_from_the_current_glyphs() {
        // FNV-1a 64 with `\r` dropped, as `build_font.py`'s `source_stamp` does: a
        // CRLF checkout must stamp alike.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in include_str!("../assets/icons/glyphs.json")
            .bytes()
            .filter(|b| *b != b'\r')
        {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        let stamp = format!("glyphs {h:016x}");
        let font = include_bytes!("../assets/fonts/MastikIcons.ttf");
        assert!(
            font.windows(stamp.len()).any(|w| w == stamp.as_bytes()),
            "MastikIcons.ttf was not built from the current glyphs.json (want \
             `{stamp}`); rebuild it with `uv run crates/mastik-app/assets/icons/build_font.py`"
        );
    }

    /// Every chrome ink stays legible on every chrome ground in both palettes:
    /// each tier keeps a floor the dark theme was tuned to, and the light
    /// palette has to meet the same floors.
    /// flip: `text_a` without `LIGHT_INK_GAIN` → fails at `muted` over `bg`, Light;
    /// `on_scrim` returning `ink()` → `strong` on a wash; `select_ink` as `SELECT`
    /// → `select_ink/row`; no `LIGHT_INK_CAP` → "a step under text" (all Light).
    #[test]
    fn every_ink_reads_on_every_ground_in_both_themes() {
        let grounds = [
            ("bg", color::bg as fn() -> egui::Color32),
            ("topbar", color::topbar),
            ("panel", color::panel),
            ("card", color::card),
            ("field", color::field),
            ("hover", color::hover),
            ("raised", color::raised),
        ];
        // Text on a ground at 4.5:1 and up; a glyph or a hint at 3:1; the two
        // quiet tiers below that by design.
        let inks = [
            ("text", color::text as fn() -> egui::Color32, 10.0),
            ("strong", text::strong, 8.0),
            ("muted", text::muted, 4.5),
            ("dim", text::dim, 3.0),
            ("faint", text::faint, 2.5),
            ("disabled", text::disabled, 2.0),
            ("accent", color::accent, 3.5),
            ("accent_300", color::accent_300, 4.5),
            ("warn", color::warn, 3.0),
            ("star", color::star, 3.0),
            ("danger", color::danger, 3.0),
            ("saved", color::saved, 3.0),
            ("error", color::error, 4.5),
            ("code::keyword", code::keyword, 4.5),
            ("code::literal", code::literal, 4.5),
            ("code::string", code::string, 4.5),
            ("code::builtin", code::builtin, 4.5),
            ("code::function", code::function, 4.5),
        ];
        for theme in [color::Theme::Dark, color::Theme::Light] {
            color::set_theme(theme);
            for (i, ink, floor) in &inks {
                for (g, ground) in &grounds {
                    let c = contrast(ink(), ground());
                    assert!(
                        c >= *floor,
                        "{theme:?}: {i} over {g} is {c:.2}, under {floor}"
                    );
                }
            }
            // A ramp's ink on its own grounds, and white type on a filled accent.
            for (name, ink, ground) in [
                ("accent_100/900", color::accent_100(), color::accent_900()),
                ("accent_100/800", color::accent_100(), color::accent_800()),
                ("accent_300/800", color::accent_300(), color::accent_800()),
                ("danger_200/900", color::danger_200(), color::danger_900()),
                ("saved_100/900", color::saved_100(), color::saved_900()),
                ("accent_ink/accent", color::accent_ink(), color::accent()),
                ("accent_ink/400", color::accent_ink(), color::accent_400()),
                ("on_accent/accent", color::on_accent(), color::accent()),
                (
                    "on_accent/accent_600",
                    color::on_accent(),
                    color::accent_600(),
                ),
            ] {
                let c = contrast(ink, ground);
                let floor = if name.starts_with("on_accent") {
                    2.5
                } else {
                    4.5
                };
                assert!(c >= floor, "{theme:?}: {name} is {c:.2}, under {floor}");
            }
            // The chrome's selection ink on a selected layer row and on the
            // library's ground.
            let row = over(color::SELECT_ROW, color::panel());
            for (name, ground) in [("select_ink/row", row), ("select_ink/bg", color::bg())] {
                let c = contrast(color::select_ink(), ground);
                assert!(c >= 4.5, "{theme:?}: {name} is {c:.2}, under 4.5");
            }
            // Ink on its fixed black wash, over the lightest and darkest artwork:
            // present mode's pills (`SCRIM_STRONG`), a library card's chips
            // (`SCRIM`). A mark's hue on a wash over white is a short chip word, so
            // its floor is low.
            for (name, ink, wash, floor) in [
                (
                    "strong",
                    color::on_scrim(text::strong),
                    color::SCRIM_STRONG,
                    4.5,
                ),
                (
                    "kit",
                    color::on_scrim(|| color::text_a(179)),
                    color::SCRIM,
                    3.0,
                ),
                ("danger", color::on_scrim(color::danger), color::SCRIM, 1.5),
                ("warn", color::on_scrim(color::warn), color::SCRIM, 1.5),
            ] {
                for art in [egui::Color32::WHITE, egui::Color32::BLACK] {
                    let ground = over(wash, art);
                    let c = contrast(ink, ground);
                    assert!(
                        c >= floor,
                        "{theme:?}: {name} on a {} wash over {art:?} is {c:.2}",
                        wash.a()
                    );
                }
            }
            assert_ne!(
                text::strong(),
                color::text(),
                "{theme:?}: strong is a step under text"
            );
        }
    }

    /// Applying a theme swaps the palette and egui's own style together, so a
    /// stock widget and a hand-painted one agree.
    /// flip: `install_style_into` writing `dark_mode = true` → fails at `dark_mode`.
    #[test]
    fn applying_a_theme_restyles_egui_with_it() {
        let ctx = crate::theme::test_context();
        install(&ctx);
        apply(&ctx, color::Theme::Light);
        assert_eq!(color::theme(), color::Theme::Light);
        let v = ctx.global_style().visuals.clone();
        assert!(!v.dark_mode, "egui is told the theme is light");
        assert_eq!(v.panel_fill, color::bg());
        assert_eq!(
            v.panel_fill, LIGHT_BG,
            "the fixture reached the light palette"
        );
        follow(&ctx, crate::prefs::ThemePref::Dark);
        assert_eq!(ctx.global_style().visuals.panel_fill, color::bg());
        assert!(ctx.global_style().visuals.dark_mode, "and back");
    }

    /// The light palette's main ground, to check a fixture reached it.
    const LIGHT_BG: egui::Color32 = egui::Color32::from_rgb(236, 236, 238);
}
