use eframe::egui::Color32;

/// Declares [`Palette`]: one field per chrome colour, and a function of the
/// same name returning the current theme's value.
macro_rules! palette {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// One theme's chrome colours.
        struct Palette {
            $($name: Color32,)*
        }
        $(
            $(#[$doc])*
            pub fn $name() -> Color32 {
                palette().$name
            }
        )*
    };
}

palette! {
    /// `--color-text` — the one near-neutral foreground everything derives from.
    text,

    /// The ground of a page with no colour of its own (`Page::ground` is
    /// `None`). The dark value is `mastik_core::DEFAULT_CANVAS_BACKGROUND`,
    /// what everything headless draws such a page on.
    canvas,

    // Grounds (text mixed toward the far end).
    /// Main container, canvas, inspector pane.
    bg,
    /// Top bar.
    topbar,
    /// Layers pane.
    panel,
    /// Tool rail and inspector cards.
    card,
    /// Field/input ground inside a card (text 5% over the card).
    field,
    /// Hairline field border — text 8% over **[`field`], not over [`card`]**.
    ///
    /// A translucent CSS border composites over the element's own background
    /// (`background-clip: border-box`), so the 8% resolves against the field,
    /// not the card; resolved over the card it is too dim to register.
    /// [`card_border`] is the same 8% over the card, for boxes filled with
    /// [`card`].
    field_border,
    /// Hairline round a box filled with [`card`] — the dashboard's project and
    /// file cards, and the *New file* slot's dashed outline.
    ///
    /// Text 8% over [`card`]. Kept apart from [`field_border`]: against the
    /// card that would read as a lit edge, which is what a *hovered* card
    /// already means ([`accent_700`]).
    card_border,
    /// The ground every hovered control paints (§15 D484): egui's stock widgets
    /// (`install_style_into`), `ui::icon_button_padded`, `ui::button_face` and
    /// `inspector::frame::template_cell` all use it, and they must agree or the hover
    /// splits into two greys.
    hover,
    /// A ground a step above [`card`] — the insert picker's hover card, which
    /// floats over the picker's own card.
    raised,
    /// The document tab strip's ground, a step below [`topbar`]; a tab behind
    /// keeps [`tab_behind`], a step above the strip, and hover lifts it to
    /// [`tab_lifted`]. The front tab takes [`topbar`].
    tab_strip,
    /// A tab behind the front one.
    tab_behind,
    /// A tab behind the front one, under the pointer.
    tab_lifted,

    /// The accent (the ramp's 500). The ramp's steps count away from the
    /// ground: 900 is the subtle accent ground, 100 the ink on it.
    accent,
    accent_100,
    accent_200,
    accent_300,
    accent_400,
    accent_600,
    accent_700,
    accent_800,
    accent_900,
    /// A mark on a *solid* accent fill — a switch's knob, a slider's — which
    /// stays near-white in either theme, where [`accent_100`] (the ink on a
    /// pale accent tint) turns dark in the light one.
    on_accent,
    /// The word on a primary button's solid [`accent`] fill
    /// ([`super::super::ui::FieldButton::Primary`]): near-black in dark, where
    /// [`on_accent`]'s white would not reach a reading contrast on the lighter
    /// accent, and white in light.
    accent_ink,

    /// A layer the app cannot draw as the document describes it — today, one
    /// whose picture is missing (§15 D179).
    ///
    /// Amber rather than red: the usual cause is a moved file, a thing to fix
    /// rather than a mistake. It tints the row's existing kind glyph, which costs
    /// no width.
    warn,
    /// The star on a starred document's card.
    ///
    /// Its own colour rather than [`warn`], though near-identical: the two mean
    /// opposite things (*you marked this* / *this cannot be drawn*) and must be
    /// free to be re-tuned apart.
    star,
    /// A row that destroys something — today, *Delete* in a context menu.
    ///
    /// The app's one red, so the eye lands on the row work can be lost with.
    /// Distinct from [`warn`]: amber grades toward "cannot be drawn", red means
    /// "this click removes it".
    danger,
    /// The save dot once the file matches the document (§15 D962) — the app's
    /// one green, at [`danger`]'s OKLCH lightness and chroma, so neither state
    /// is louder than the other.
    saved,
    /// Ink of a green badge, [`saved`]'s twin of [`accent_100`] — the
    /// dashboard's *New* tag.
    saved_100,
    /// Ground of a green badge, [`saved`]'s twin of [`accent_900`].
    saved_900,
    /// A failed status message's ink: [`danger`] moved toward the text, so a
    /// line of small type stays readable.
    error,
    /// The steps a *filled* destructive button needs, mirroring
    /// [`accent_900`]/[`accent_700`]/[`accent_200`] — ground, border and ink for
    /// [`super::super::ui::FieldButton::Danger`] — and [`accent_800`] for its
    /// hovered ground. Derived from [`danger`] by the accent ramp's ratios, so
    /// the red button is the blue one's twin in weight.
    danger_900,
    /// [`danger_900`]'s hovered ground.
    danger_800,
    /// [`danger_900`]'s border.
    danger_700,
    /// [`danger_900`]'s ink.
    danger_200,
    /// **The leap-label ink** (`crate::navigate`): a labelled layer's pill and
    /// the outer line of its outline, with [`LEAP_INK`] for the dark half.
    /// Yellow, the one hue the selection, key, component and measure marks
    /// leave free, and light so a dark group label reads apart by lightness.
    leap,
    /// The Curves tab's red channel: its curve, its points and its histogram.
    /// The three channel inks share one lightness, so none reads louder.
    channel_red,
    /// The Curves tab's green channel.
    channel_green,
    /// The Curves tab's blue channel.
    channel_blue,
}

/// The dark palette. Grounds are `color-mix(in srgb, var(--color-text) N%,
/// #000)` with text `#e9e9ed`: 10% the main ground, 13% the top bar, 14% the
/// layers pane, 16% the cards, 17% the raised ground.
const DARK: Palette = Palette {
    text: Color32::from_rgb(233, 233, 237),
    canvas: Color32::from_rgb(23, 23, 24),
    bg: Color32::from_rgb(23, 23, 24),
    topbar: Color32::from_rgb(30, 30, 31),
    panel: Color32::from_rgb(33, 33, 33),
    card: Color32::from_rgb(37, 37, 38),
    field: Color32::from_rgb(47, 47, 48),
    field_border: Color32::from_rgb(62, 62, 63),
    card_border: Color32::from_rgb(53, 53, 54),
    // One step from `card_border`, and not an alias: that is a hairline and this
    // a fill, so they never read as one. It cannot rise: text over it would fall
    // under the 10:1 floor (`every_ink_reads_on_every_ground_in_both_themes`).
    hover: Color32::from_rgb(52, 52, 54),
    raised: Color32::from_rgb(40, 40, 40),
    tab_strip: Color32::from_rgb(14, 14, 15),
    tab_behind: Color32::from_rgb(20, 20, 21),
    tab_lifted: Color32::from_rgb(25, 25, 26),
    accent: Color32::from_rgb(109, 140, 217),
    accent_100: Color32::from_rgb(226, 233, 248),
    accent_200: Color32::from_rgb(196, 211, 241),
    accent_300: Color32::from_rgb(166, 189, 234),
    accent_400: Color32::from_rgb(139, 165, 224),
    accent_600: Color32::from_rgb(87, 115, 189),
    accent_700: Color32::from_rgb(68, 92, 154),
    accent_800: Color32::from_rgb(47, 63, 102),
    accent_900: Color32::from_rgb(33, 44, 70),
    on_accent: Color32::from_rgb(226, 233, 248),
    accent_ink: Color32::from_rgb(16, 19, 27),
    warn: Color32::from_rgb(0xe0, 0xa0, 0x4a),
    star: Color32::from_rgb(0xe0, 0xa9, 0x3c),
    danger: Color32::from_rgb(0xe0, 0x73, 0x6b),
    saved: Color32::from_rgb(0x45, 0xb0, 0x70),
    saved_100: Color32::from_rgb(0xb4, 0xe8, 0xc8),
    saved_900: Color32::from_rgb(0x12, 0x30, 0x20),
    error: Color32::from_rgb(226, 138, 138),
    danger_900: Color32::from_rgb(69, 36, 33),
    danger_800: Color32::from_rgb(101, 52, 48),
    danger_700: Color32::from_rgb(148, 76, 71),
    danger_200: Color32::from_rgb(243, 201, 198),
    leap: Color32::from_rgb(0xf7, 0xd4, 0x4c),
    channel_red: Color32::from_rgb(0xe6, 0x6e, 0x6e),
    channel_green: Color32::from_rgb(0x5a, 0xb8, 0x6e),
    channel_blue: Color32::from_rgb(0x6e, 0x98, 0xf0),
};

/// The light palette, the dark one's mirror: grounds are the text mixed
/// toward white, lighter as they rise (the main ground lowest, a card
/// near-white), and a field, a hover or a recessed tab sits *below* its
/// ground rather than above. The accent and danger ramps keep their roles —
/// 900 the pale ground, 100 the dark ink on it — and the hues are deepened
/// to hold contrast on white.
const LIGHT: Palette = Palette {
    text: Color32::from_rgb(30, 30, 33),
    canvas: Color32::from_rgb(238, 238, 240),
    bg: Color32::from_rgb(236, 236, 238),
    topbar: Color32::from_rgb(245, 245, 246),
    panel: Color32::from_rgb(247, 247, 248),
    card: Color32::from_rgb(252, 252, 252),
    field: Color32::from_rgb(241, 241, 242),
    field_border: Color32::from_rgb(224, 224, 225),
    card_border: Color32::from_rgb(234, 234, 235),
    hover: Color32::from_rgb(232, 232, 234),
    raised: Color32::from_rgb(255, 255, 255),
    tab_strip: Color32::from_rgb(226, 226, 228),
    // Aliases on purpose, in light only: a tab behind is `hover`'s grey, one
    // step off its strip as a hover is off its ground, and a lifted tab meets
    // the page in `canvas`'s. Neither pair is ever drawn side by side.
    tab_behind: Color32::from_rgb(232, 232, 234),
    tab_lifted: Color32::from_rgb(238, 238, 240),
    accent: Color32::from_rgb(74, 108, 196),
    accent_100: Color32::from_rgb(30, 48, 100),
    accent_200: Color32::from_rgb(44, 68, 138),
    accent_300: Color32::from_rgb(58, 88, 172),
    accent_400: Color32::from_rgb(66, 98, 186),
    accent_600: Color32::from_rgb(112, 140, 214),
    accent_700: Color32::from_rgb(160, 182, 234),
    accent_800: Color32::from_rgb(205, 217, 245),
    accent_900: Color32::from_rgb(228, 235, 251),
    on_accent: Color32::from_rgb(255, 255, 255),
    accent_ink: Color32::from_rgb(255, 255, 255),
    warn: Color32::from_rgb(0x96, 0x5f, 0x0a),
    star: Color32::from_rgb(0xaa, 0x73, 0x00),
    danger: Color32::from_rgb(0xc8, 0x3c, 0x34),
    saved: Color32::from_rgb(0x19, 0x7d, 0x46),
    saved_100: Color32::from_rgb(0x14, 0x5a, 0x32),
    saved_900: Color32::from_rgb(0xde, 0xf5, 0xe7),
    error: Color32::from_rgb(190, 50, 50),
    danger_900: Color32::from_rgb(251, 231, 229),
    danger_800: Color32::from_rgb(246, 214, 211),
    danger_700: Color32::from_rgb(226, 150, 144),
    danger_200: Color32::from_rgb(130, 35, 30),
    // A shade deeper than the dark theme's, as `warn` and `star` are; still
    // light enough to carry `LEAP_INK`.
    leap: Color32::from_rgb(0xf0, 0xc4, 0x1e),
    channel_red: Color32::from_rgb(0xc8, 0x3c, 0x3c),
    channel_green: Color32::from_rgb(0x23, 0x8a, 0x46),
    channel_blue: Color32::from_rgb(0x2f, 0x62, 0xd0),
};

/// The chrome's two palettes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

thread_local! {
    /// Per thread: the UI paints on one, and a test that switches theme
    /// cannot reach a test running beside it.
    static THEME: std::cell::Cell<Theme> = const { std::cell::Cell::new(Theme::Dark) };
}

/// The theme the chrome is painting in.
pub fn theme() -> Theme {
    THEME.get()
}

/// Switch the palette alone; [`super::apply`] also restyles egui.
pub(super) fn set_theme(theme: Theme) {
    THEME.set(theme);
}

/// The current theme's palette.
fn palette() -> &'static Palette {
    match theme() {
        Theme::Dark => &DARK,
        Theme::Light => &LIGHT,
    }
}

/// How much stronger the light theme draws a translucent text ink: dark ink
/// over a light ground reads fainter than light ink over a dark one at the
/// same alpha. Linear, so a tier halved by `Ui::disable` still lands on
/// [`super::text::disabled`].
const LIGHT_INK_GAIN: f32 = 1.2;
/// The most a gained light ink reaches: short of opaque, so
/// [`super::text::strong`] stays a step under [`text`] rather than equal to it.
const LIGHT_INK_CAP: f32 = 230.0;

/// Text at a given opacity over the ground. Used for the muted label tiers
/// (38% / 45% / 62% / 88% in the dark theme).
pub fn text_a(alpha: u8) -> Color32 {
    let alpha = match theme() {
        Theme::Dark => alpha,
        Theme::Light => (alpha as f32 * LIGHT_INK_GAIN)
            .round()
            .min(LIGHT_INK_CAP.max(alpha as f32)) as u8,
    };
    let [r, g, b, _] = text().to_array();
    let at = |c: u8| (c as u32 * alpha as u32 / 255) as u8;
    Color32::from_rgba_premultiplied(at(r), at(g), at(b), alpha)
}

/// [`text_a`] composited onto `ground`, opaque: the hairline of a card that
/// floats over other chrome. egui paints a frame's stroke beside its fill,
/// not on it, so a translucent one lets what lies under the card show through.
pub fn text_on(ground: Color32, alpha: u8) -> Color32 {
    ground.blend(text_a(alpha))
}

/// The accent at an alpha, for a wash over the chrome.
pub fn accent_a(alpha: u8) -> Color32 {
    let [r, g, b, _] = accent().to_array();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

/// `dark` or `light` by the current theme, for a colour too local to earn
/// a palette entry.
pub fn by_theme(dark: Color32, light: Color32) -> Color32 {
    match theme() {
        Theme::Dark => dark,
        Theme::Light => light,
    }
}

/// The black wash under words laid over a document's pixels: a library
/// card's chips, Compare's *Then* and *Now* tags. Dark in either theme, so
/// its ink is [`on_scrim`]'s.
pub const SCRIM: Color32 = Color32::from_black_alpha(150);
/// [`SCRIM`] deepened for words read across a whole screen: present mode's
/// counter and page chip.
pub const SCRIM_STRONG: Color32 = Color32::from_black_alpha(180);
/// A keycap's lower lip (`ui::keycap`), the shadow of a key's edge.
pub const KEYCAP_LIP: Color32 = Color32::from_black_alpha(90);

/// `ink` as the dark theme paints it, for ink on a fixed black wash — present
/// mode's counter, a library card's chips. The wash stays dark in either
/// theme, so the ink on it must stay light.
pub fn on_scrim(ink: impl FnOnce() -> Color32) -> Color32 {
    let was = THEME.replace(Theme::Dark);
    let c = ink();
    THEME.set(was);
    c
}

/// The chrome's selection ink: [`SELECT`] in the dark theme, a deepened sky
/// blue in the light one, where the canvas hue on a pale row reads under 2:1.
/// For text and glyphs on a chrome ground; the canvas keeps [`SELECT`].
pub fn select_ink() -> Color32 {
    by_theme(SELECT, Color32::from_rgb(24, 98, 168))
}

/// Hairline divider / faint border (text at ~9%).
pub fn divider() -> Color32 {
    text_a(23)
}

/// The size preview's two grounds, fixed whatever the chrome's theme: white,
/// and the dark theme's canvas, so an icon is judged on the grounds it ships on.
pub fn light_ground() -> Color32 {
    Color32::WHITE
}

/// See [`light_ground`].
pub fn dark_ground() -> Color32 {
    DARK.canvas
}

/// The theme's canvas colour as a document colour, opaque.
pub fn canvas_document() -> mastik_core::peniko::Color {
    let c = canvas();
    mastik_core::peniko::Color::from_rgb8(c.r(), c.g(), c.b())
}

/// The editor's save dot, red while the document differs from its file
/// (§15 D962). [`danger`]'s value under its own name: a dirty document is
/// not a click that destroys something, and the two must be free to part.
pub fn unsaved() -> Color32 {
    danger()
}

/// The selection colour on the canvas — a light sky blue, deliberately
/// *not* the chrome accent: the panels and much artwork are blue, and an
/// outline in that family disappears into both.
pub const SELECT: Color32 = Color32::from_rgb(0x63, 0xb3, 0xf5);
/// The same hue at ~55%, for the parts of the chrome that must not compete
/// with the outline itself: pen control handles, the entered-group hint.
pub const SELECT_DIM: Color32 = select_a(0x8c);
/// The layer-row highlight in the layers tree, at panel strength.
pub const SELECT_ROW: Color32 = select_a(43);
/// The ground inside a selection marquee, the box's and the lasso's loop
/// alike: faint, so the artwork it sweeps still reads.
pub const MARQUEE_FILL: Color32 = select_a(28);
/// A selected grid container's **gaps** on the canvas (§15 D921), and the
/// tint of every spacing band — a flex container's gaps and any container's
/// padding — while the pointer is inside it. Faint enough that the artwork
/// under a gap still reads.
pub const GRID_GAP: Color32 = select_a(30);
/// A spacing band under the pointer or being dragged: [`GRID_GAP`], stronger.
pub const SPACING_STRONG: Color32 = select_a(70);
/// The hatch marking a gap's stored part inside the space it lays out.
pub const SPACING_HATCH: Color32 = select_a(150);

/// The **key layer** outline: the one member of a selection that align aligns
/// to and that a boolean takes as its base.
///
/// A different hue rather than a shade of [`SELECT`], because every other
/// member of the selection already wears `SELECT` and this mark has to
/// separate one of them from the rest. Magenta is the far side of the wheel
/// from the blue and the steel panels; light because the artwork below is
/// unknown. The chrome's other hues are `MEASURE` and `COMPONENT` (§15 D13).
pub const KEY: Color32 = Color32::from_rgb(0xd2, 0x64, 0xc8);

/// **A component's hue on the canvas** — the outline, handles, size badge and
/// hover outline of a main or an instance, the main's chip and the instance's
/// tag (§15 D1001): a violet in [`SELECT`]'s register. A set keeps `SELECT`
/// and its neutral tab, and a layer inside a component keeps `SELECT`.
pub const COMPONENT: Color32 = Color32::from_rgb(0xa7, 0x8b, 0xfa);
/// [`COMPONENT`] at [`SELECT_DIM`]'s alpha, for a multi-selection's box and
/// the secondary words of an instance's tag.
pub const COMPONENT_DIM: Color32 =
    Color32::from_rgba_unmultiplied_const(COMPONENT.r(), COMPONENT.g(), COMPONENT.b(), 0x8c);
/// Ink on a [`COMPONENT`] badge or chip, for [`BADGE_INK`]'s reason.
pub const COMPONENT_INK: Color32 = Color32::from_rgb(0x1e, 0x12, 0x3d);
/// [`COMPONENT_INK`] faded, for the secondary words on a main's chip — its
/// instance count.
pub const COMPONENT_INK_DIM: Color32 = Color32::from_rgba_unmultiplied_const(
    COMPONENT_INK.r(),
    COMPONENT_INK.g(),
    COMPONENT_INK.b(),
    0xa6,
);

/// [`SELECT`] at an alpha, premultiplied. Derived so retuning the hue carries
/// every tier with it.
pub const fn select_a(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(SELECT.r(), SELECT.g(), SELECT.b(), alpha)
}
/// The ground of the dimension badge under a selection: the selection
/// colour itself, so the box and the number it quotes are one object.
pub const BADGE: Color32 = SELECT;
/// Ink on [`BADGE`]. The badge ground is light, so the dark theme's near-white
/// text tier would be unreadable on it; it stays the same in either theme.
pub const BADGE_INK: Color32 = Color32::from_rgb(0x0c, 0x25, 0x30);

/// **A labelled distance on the canvas** — the lines and pills of the Alt-hover
/// measure and of the gaps an equal-gap snap has just made (`mastik_core::measure`).
///
/// Red, as a distance annotation is in every tool that has one. Not a shade of
/// [`SELECT`], because the measure speaks about the gap between the selection
/// and something unselected. Light rather than the guides' dark red
/// ([`mastik_core::DEFAULT_GUIDE_COLOR`]), since measures are often drawn *to* a
/// guide and must not read as the same object. The Position card's pin diagram
/// also draws a centred axis's struts in it (§15 D891).
pub const MEASURE: Color32 = Color32::from_rgb(0xf2, 0x6d, 0x6d);
/// Ink on [`MEASURE`], for [`BADGE_INK`]'s reason: the pill's ground is light.
pub const MEASURE_INK: Color32 = Color32::from_rgb(0x2b, 0x0c, 0x0c);

/// The dark half of a leap label (`crate::navigate`): ink on a [`leap`] pill,
/// a group's or frame's pill itself, and the inner line of every outline.
pub const LEAP_INK: Color32 = Color32::from_rgb(0x26, 0x20, 0x08);

/// The hues the command bar gives the layers a line names other than its
/// subject (which wears [`SELECT`]), in order of first mention, cycling: a
/// layer's pill in the field and its outline on the canvas share one, so the
/// line says which layer is which. Light, so [`BADGE_INK`] reads on them, and
/// clear of [`SELECT`], [`KEY`], [`COMPONENT`], [`MEASURE`] and [`leap`].
pub const REFERENCE: [Color32; 4] = [
    Color32::from_rgb(0x5e, 0xd6, 0x8a),
    Color32::from_rgb(0xf5, 0x9e, 0x52),
    Color32::from_rgb(0x4f, 0xd1, 0xc5),
    Color32::from_rgb(0xf4, 0x9a, 0xc8),
];

/// The ground of an *unselected* point marker in the node tool.
///
/// Opaque rather than hollow like a resize handle (§15 D14): the anchor *is*
/// the target and sits on ink of any colour. Near-white because it has to
/// read on the canvas, not in a panel.
pub const POINT: Color32 = Color32::from_rgb(0xf2, 0xf4, 0xf8);
