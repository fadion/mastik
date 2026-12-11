//! The OpenType names the popup shows: axis prefixes, the feature registry, each
//! feature's label and the feature list's rows, reveal and samples.

use super::*;

/// A short prefix for an axis field.
pub(super) fn axis_prefix(tag: Tag) -> &'static str {
    // `Prefix::Text` wants a `'static str`: the rest share a marker rather than
    // leaking a string per frame.
    match tag.as_str() {
        "opsz" => "OS",
        "wdth" => "WD",
        "GRAD" => "GR",
        "slnt" => "SL",
        "ital" => "IT",
        "wght" => "WT",
        "XTRA" => "XT",
        "YOPQ" => "YO",
        _ => "AX",
    }
}

/// The sign convention of an axis that does not run the way a reader expects,
/// for the axis row's hover — `None` for the ones that need no warning.
///
/// Only `slnt`: `fvar` measures slant counter-clockwise, so a right-leaning
/// oblique is `slnt −10`.
pub(super) fn axis_sign_hint(tag: Tag) -> Option<&'static str> {
    match tag.as_str() {
        "slnt" => Some("counter-clockwise degrees, so a right-leaning oblique is negative"),
        _ => None,
    }
}

/// Sort key for the feature list — the tags worth finding first.
///
/// The stylistic-set arm asks `typography::stylistic_set` for a number, so `ssty`
/// (a shaping mechanic) is not filed under stylistic sets.
pub(super) fn feature_rank(tag: Tag) -> u8 {
    match tag.as_str() {
        "tnum" | "pnum" | "lnum" | "onum" => 0,
        "liga" | "dlig" | "clig" | "calt" => 1,
        "frac" | "ordn" | "zero" | "sups" | "subs" => 2,
        "smcp" | "c2sc" | "case" => 3,
        _ if stylistic_set(tag).is_some() => 4,
        _ if character_variant(tag).is_some() => 5,
        _ if registered(tag).is_some_and(|r| r.offered) => 6,
        _ => 7,
    }
}

/// One tag from the OpenType feature registry: its name, one line saying what it
/// does, and whether the registry's *UI suggestion* says a user should choose it.
struct Registered {
    name: &'static str,
    /// For the row's hover. `""` for every mechanic.
    what: &'static str,
    offered: bool,
}

/// The registry entry for `tag`, or `None` for a tag the registry does not have.
///
/// `None` means a private tag: four letters the font made up.
fn registered(tag: Tag) -> Option<Registered> {
    REGISTRY
        .iter()
        .find(|(t, ..)| *t == tag.as_str())
        .map(|&(_, name, what, offered)| Registered {
            name,
            what,
            offered,
        })
}

/// `(tag, name, what it does, offered to the user)`.
///
/// Every individually registered tag (OpenType 1.9.1) is here; one missing would be
/// reported to the user as private. `ss01`–`ss20` and `cv01`–`cv99` are font-defined
/// ([`mastik_core::text::FaceFeature`]) and resolved by [`feature_label`] first.
///
/// Names are the registry's *Friendly name* in sentence case. `offered` follows the
/// registry's UI suggestion: withheld are the required features (`ccmp`, `rvrn`),
/// those a shaper applies per script (`init`, `medi`, `fina`, `isol`, `mark`,
/// `mkmk`, `curs`, `dist`, `locl`, `rlig`, `rclt`) and corollaries (`numr`, `dnom`
/// under `frac`). Four departures, each because the switch would be a lie:
///
/// - The vertical-writing features (`vert`, `vrt2`, `vrtr`, `valt`, `vhal`, `vpal`,
///   `vchw`, `vkrn`, `vapk`, `vkna`): there is no vertical writing mode.
/// - `aalt` feeds a glyph palette and means nothing as a run-wide switch.
/// - `ital` is applied from the italic style, which the panel already controls.
/// - `size` carries a tracking curve; optical size lives on the `opsz` axis row.
pub(super) const REGISTRY: &[(&str, &str, &str, bool)] = &[
    // ---- Offered: the registry says a user may choose these ----------------
    // Figures and numbers.
    (
        "afrc",
        "Alternative fractions",
        "Fractions stacked over a horizontal bar rather than a diagonal one",
        true,
    ),
    ("dnom", "Denominators", "", false),
    (
        "frac",
        "Fractions",
        "Sets digits either side of a slash as one fraction glyph",
        true,
    ),
    (
        "lnum",
        "Lining figures",
        "Digits all at cap height, so they sit with capitals",
        true,
    ),
    ("numr", "Numerators", "", false),
    (
        "onum",
        "Oldstyle figures",
        "Digits with ascenders and descenders, for running text",
        true,
    ),
    (
        "ordn",
        "Ordinals",
        "Raised letters after a figure — 1st, 2.º",
        true,
    ),
    (
        "pnum",
        "Proportional figures",
        "Digits with their own widths, for running text",
        true,
    ),
    (
        "sinf",
        "Scientific inferiors",
        "Small lowered digits, for chemical formulae",
        true,
    ),
    (
        "subs",
        "Subscript",
        "Small lowered figures and letters",
        true,
    ),
    (
        "sups",
        "Superscript",
        "Small raised figures and letters",
        true,
    ),
    (
        "tnum",
        "Tabular figures",
        "Every digit the same width, so columns of numbers line up",
        true,
    ),
    (
        "zero",
        "Slashed zero",
        "A slash through the zero, so it cannot read as a capital O",
        true,
    ),
    // Ligatures and letterform alternates.
    (
        "calt",
        "Contextual alternates",
        "Forms that fit their neighbours better",
        true,
    ),
    (
        "clig",
        "Contextual ligatures",
        "Ligatures the design applies only in certain combinations",
        true,
    ),
    (
        "cswh",
        "Contextual swash",
        "Swash forms where the neighbouring letters leave room",
        true,
    ),
    (
        "dlig",
        "Discretionary ligatures",
        "Ligatures offered for effect rather than applied by default",
        true,
    ),
    (
        "hist",
        "Historical forms",
        "Period letterforms, such as the long s",
        true,
    ),
    (
        "hlig",
        "Historical ligatures",
        "Ligatures that read as archaic today",
        true,
    ),
    (
        "liga",
        "Standard ligatures",
        "The ligatures the design expects in ordinary text",
        true,
    ),
    (
        "rand",
        "Randomize",
        "Varies the glyph for repeated characters, for a written look",
        true,
    ),
    (
        "salt",
        "Stylistic alternates",
        "The designer's alternates that no other feature covers",
        true,
    ),
    (
        "swsh",
        "Swashes",
        "Flourished forms, usually for a first or last letter",
        true,
    ),
    (
        "titl",
        "Titling",
        "Lighter, wider capitals drawn for large sizes",
        true,
    ),
    // Case.
    (
        "c2pc",
        "Capitals to petite capitals",
        "Capitals as petite capitals, which sit at x-height",
        true,
    ),
    (
        "c2sc",
        "Capitals to small capitals",
        "Capitals as small capitals",
        true,
    ),
    (
        "case",
        "Case-sensitive forms",
        "Raises punctuation and lowers accents to suit all capitals",
        true,
    ),
    (
        "cpsp",
        "Capital spacing",
        "A little tracking added to runs of capitals",
        true,
    ),
    (
        "pcap",
        "Petite capitals",
        "Lowercase as capitals at x-height, smaller than small capitals",
        true,
    ),
    (
        "smcp",
        "Small capitals",
        "Lowercase as small capitals",
        true,
    ),
    (
        "unic",
        "Unicase",
        "One case throughout, mixing lowercase and small-capital shapes",
        true,
    ),
    // Symbols and notation.
    (
        "mgrk",
        "Mathematical Greek",
        "Greek letters as mathematical notation draws them",
        true,
    ),
    (
        "nalt",
        "Alternate annotation forms",
        "Circled, boxed or parenthesised forms",
        true,
    ),
    (
        "ornm",
        "Ornaments",
        "Fleurons, dingbats and border pieces in place of the bullet",
        true,
    ),
    (
        "ruby",
        "Ruby notation forms",
        "Glyphs drawn small enough to set as ruby annotation",
        true,
    ),
    // Line and paragraph fitting; nothing in this app applies them for you.
    (
        "falt",
        "Final glyph on line alternates",
        "Alternate forms for a line's last glyph, to help justification",
        true,
    ),
    (
        "jalt",
        "Justification alternates",
        "Wider or narrower forms a justification pass can use",
        true,
    ),
    (
        "lfbd",
        "Left bounds",
        "Aligns a line's left edge by the letters' apparent edge",
        true,
    ),
    (
        "opbd",
        "Optical bounds",
        "Aligns both edges by the letters' apparent edges. Deprecated",
        true,
    ),
    (
        "rtbd",
        "Right bounds",
        "Aligns a line's right edge by the letters' apparent edge",
        true,
    ),
    // CJK glyph widths and spacing, and the kerning that goes with them.
    (
        "apkn",
        "Kerning for alternate proportional widths",
        "Kerns the glyphs Proportional alternate widths has made proportional",
        true,
    ),
    (
        "chws",
        "Contextual half-width spacing",
        "Closes the gap between adjacent CJK punctuation",
        true,
    ),
    (
        "cpct",
        "Centered CJK punctuation",
        "Punctuation centred in its em box, as older Chinese setting sets it",
        true,
    ),
    (
        "fwid",
        "Full widths",
        "Every glyph on a full em width",
        true,
    ),
    (
        "halt",
        "Alternate half widths",
        "Re-spaces full-width glyphs onto half-em widths",
        true,
    ),
    (
        "hkna",
        "Horizontal kana alternates",
        "Kana drawn for horizontal setting",
        true,
    ),
    ("hwid", "Half widths", "Glyphs on half-em (en) widths", true),
    (
        "kern",
        "Kerning",
        "Closes or opens the space in specific letter pairs",
        true,
    ),
    (
        "palt",
        "Proportional alternate widths",
        "Re-spaces full-width glyphs onto their own widths",
        true,
    ),
    (
        "pkna",
        "Proportional kana",
        "Kana on their own widths rather than full-width",
        true,
    ),
    (
        "pwid",
        "Proportional widths",
        "Full-width glyphs on their own widths",
        true,
    ),
    (
        "qwid",
        "Quarter widths",
        "Glyphs on quarter-em widths",
        true,
    ),
    ("twid", "Third widths", "Glyphs on third-em widths", true),
    // CJK character sets — which form of a character, rather than which shape.
    (
        "expt",
        "Expert forms",
        "The JIS expert set of Japanese forms",
        true,
    ),
    (
        "hngl",
        "Hangul",
        "Hanja replaced by the matching hangul. Deprecated",
        true,
    ),
    (
        "hojo",
        "Hojo kanji forms",
        "The JIS X 0212-1990 form of a kanji",
        true,
    ),
    (
        "jp04",
        "JIS2004 forms",
        "Kanji as the JIS X 0213:2004 standard draws them",
        true,
    ),
    (
        "jp78",
        "JIS78 forms",
        "Kanji as the JIS C 6226-1978 standard drew them",
        true,
    ),
    (
        "jp83",
        "JIS83 forms",
        "Kanji as the JIS X 0208-1983 standard drew them",
        true,
    ),
    (
        "jp90",
        "JIS90 forms",
        "Kanji as the JIS X 0208-1990 standard drew them",
        true,
    ),
    (
        "nlck",
        "NLC kanji forms",
        "Kanji as Japan's National Language Council redrew them",
        true,
    ),
    (
        "smpl",
        "Simplified forms",
        "The simplified Chinese form of a character",
        true,
    ),
    (
        "tnam",
        "Traditional name forms",
        "Traditional forms of the characters used in Japanese names",
        true,
    ),
    (
        "trad",
        "Traditional forms",
        "The traditional Chinese form of a character",
        true,
    ),
    // ---- Withheld: required, or applied by the shaper, or by another feature -
    // No prose: these exist so that *Show all features* is a complete list,
    // not to talk anyone into switching one.
    ("aalt", "Access all alternates", "", false),
    ("abvf", "Above-base forms", "", false),
    ("abvm", "Above-base mark positioning", "", false),
    ("abvs", "Above-base substitutions", "", false),
    ("akhn", "Akhand", "", false),
    ("blwf", "Below-base forms", "", false),
    ("blwm", "Below-base mark positioning", "", false),
    ("blws", "Below-base substitutions", "", false),
    ("ccmp", "Glyph composition / decomposition", "", false),
    ("cfar", "Conjunct form after Ro", "", false),
    ("cjct", "Conjunct forms", "", false),
    ("curs", "Cursive positioning", "", false),
    ("dist", "Distances", "", false),
    ("dtls", "Dotless forms", "", false),
    ("fin2", "Terminal forms #2", "", false),
    ("fin3", "Terminal forms #3", "", false),
    ("fina", "Terminal forms", "", false),
    ("flac", "Flattened accent forms", "", false),
    ("half", "Half forms", "", false),
    ("haln", "Halant forms", "", false),
    ("init", "Initial forms", "", false),
    ("isol", "Isolated forms", "", false),
    ("ital", "Italics", "", false),
    ("ljmo", "Leading jamo forms", "", false),
    ("locl", "Localized forms", "", false),
    ("ltra", "Left-to-right alternates", "", false),
    ("ltrm", "Left-to-right mirrored forms", "", false),
    ("mark", "Mark positioning", "", false),
    ("med2", "Medial forms #2", "", false),
    ("medi", "Medial forms", "", false),
    ("mkmk", "Mark to mark positioning", "", false),
    ("mset", "Mark positioning via substitution", "", false),
    ("nukt", "Nukta forms", "", false),
    ("pref", "Pre-base forms", "", false),
    ("pres", "Pre-base substitutions", "", false),
    ("pstf", "Post-base forms", "", false),
    ("psts", "Post-base substitutions", "", false),
    ("rclt", "Required contextual alternates", "", false),
    ("rkrf", "Rakar forms", "", false),
    ("rlig", "Required ligatures", "", false),
    ("rphf", "Reph form", "", false),
    ("rtla", "Right-to-left alternates", "", false),
    ("rtlm", "Right-to-left mirrored forms", "", false),
    ("rvrn", "Required variation alternates", "", false),
    ("size", "Optical size", "", false),
    ("ssty", "Math script-style alternates", "", false),
    ("stch", "Stretching glyph decomposition", "", false),
    ("tjmo", "Trailing jamo forms", "", false),
    ("vatu", "Vattu variants", "", false),
    ("vjmo", "Vowel jamo forms", "", false),
    // Vertical writing, which this app does not have: switching one on in
    // horizontal text only mis-sets it.
    ("valt", "Alternate vertical metrics", "", false),
    (
        "vapk",
        "Kerning for alternate proportional vertical metrics",
        "",
        false,
    ),
    ("vchw", "Vertical contextual half-width spacing", "", false),
    ("vert", "Vertical alternates", "", false),
    ("vhal", "Alternate vertical half metrics", "", false),
    ("vkna", "Vertical kana alternates", "", false),
    ("vkrn", "Vertical kerning", "", false),
    ("vpal", "Proportional alternate vertical metrics", "", false),
    ("vrt2", "Vertical alternates and rotation", "", false),
    ("vrtr", "Vertical alternates for rotation", "", false),
];

/// What the list draws for one feature the face offers.
pub(super) struct FeatureLabel {
    /// The row's label.
    pub(super) name: String,
    /// The row's hover: the name, the tag, and whatever else is known.
    pub(super) hover: String,
    /// Whether it belongs in the list, or behind *Show all features*.
    pub(super) offered: bool,
    /// The feature's named values in order: index `k` is `FeatureSetting::value =
    /// k + 1`. Empty for on/off features; more than one entry makes a dropdown.
    pub(super) values: Vec<String>,
}

/// The *Show all features* / *Show fewer features* reveal: its text, or `None`
/// where it would be a control that cannot change anything.
///
/// `hidden` is not a property of the face: touching a withheld feature moves it
/// out of the count, so the way back when expanded is unconditional.
pub(super) fn features_reveal(show_all: bool, hidden: usize) -> Option<String> {
    match (show_all, hidden) {
        (true, _) => Some("Show fewer features".to_string()),
        (false, 0) => None,
        (false, n) => Some(format!("Show all features ({n} more)")),
    }
}

/// The [`features_reveal`] text as a clickable line: a quiet [`ui::word_link`].
pub(super) fn reveal_link(ui: &mut egui::Ui, text: String) -> egui::Response {
    ui::word_link(ui, &text, true)
}

/// One row of the feature list for a feature that offers more than one named
/// value (a `cvXX` choice). Returns the value to write when the user picked a
/// different one.
///
/// A dropdown under the name, since font-supplied value names are unbounded. `Off`
/// is an item in the list: `FeatureSetting::value` is one number (`0` off, `k` the
/// k-th named value), so two controls would write one field.
pub(super) fn feature_choice_row(
    ui: &mut egui::Ui,
    tag: Tag,
    label: &FeatureLabel,
    value: u16,
    mixed: bool,
) -> Option<u16> {
    // Over runs that disagree, `value` is the first run's: nothing is shown as
    // set, and picking that value still makes the rest agree.
    let value = if mixed { None } else { Some(value) };
    let mut pick = None;
    let drawn = ui.scope(|ui| {
        // Every gap is allocated and `item_spacing` is zero: egui pays a widget's
        // spacing on both sides, so it cannot be tighter inside than outside.
        ui.spacing_mut().item_spacing.y = 0.0;
        // Painted, to share the switch rows' baseline and left edge.
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ui::SWITCH_ROW_H),
            egui::Sense::empty(),
        );
        ui::paint_switch_row_label(
            ui.painter(),
            rect,
            &label.name,
            value.is_some_and(|v| v > 0),
        );
        resp.on_hover_text(label.hover.as_str());
        ui.allocate_space(egui::vec2(0.0, CHOICE_LABEL_GAP));
        ui::combo_height(ui);
        let face = match value {
            Some(v) => feature_value_label(label, v),
            None => ui::MIXED_WORD.to_owned(),
        };
        egui::ComboBox::from_id_salt(("type-feature-value", tag.to_string()))
            .icon(ui::combo_chevron)
            .width(rect.width())
            .selected_text(ui::combo_text(&face))
            .show_ui(ui, |ui| {
                ui::menu_rows(ui);
                if ui.selectable_label(value == Some(0), FEATURE_OFF).clicked() {
                    pick = Some(0);
                }
                for (v, name) in feature_values(label) {
                    if ui.selectable_label(value == Some(v), name).clicked() {
                        pick = Some(v);
                    }
                }
            });
        ui.allocate_space(egui::vec2(0.0, CHOICE_ROW_TAIL));
    });
    specimen::Memory::drew(
        ui.ctx(),
        Spec::Feature(tag),
        drawn.response.rect,
        ui.clip_rect(),
    );
    pick.filter(|p| Some(*p) != value)
}

/// The gap between an n-way row's name and the dropdown under it; smaller than
/// [`CHOICE_ROW_TAIL`] so the two lines read as one row.
const CHOICE_LABEL_GAP: f32 = 2.0;

/// The gap under an n-way row's dropdown, before the next feature.
const CHOICE_ROW_TAIL: f32 = 6.0;

/// The values a [`feature_choice_row`]'s list offers, as `(value, name)`.
///
/// The only place the `+ 1` lives: index `k` of the labels is the value `k + 1`.
pub(super) fn feature_values(label: &FeatureLabel) -> impl Iterator<Item = (u16, &str)> {
    label
        .values
        .iter()
        .enumerate()
        .map(|(k, name)| (k as u16 + 1, name.as_str()))
}

/// What the closed dropdown of a [`feature_choice_row`] shows.
///
/// A value the face does not offer shows as its number, so the row never
/// misreports the file.
pub(super) fn feature_value_label(label: &FeatureLabel, value: u16) -> String {
    if value == 0 {
        return FEATURE_OFF.to_string();
    }
    feature_values(label)
        .find(|(v, _)| *v == value)
        .map_or_else(|| format!("Value {value}"), |(_, name)| name.to_string())
}

/// The off state of a feature, read by both the item and the closed dropdown.
const FEATURE_OFF: &str = "Off";

/// The three-tier answer to "what is this tag", in order of authority:
///
/// 1. `ssXX` / `cvXX`: the font's own strings, with "Stylistic set 7" as fallback.
/// 2. A registered tag: [`REGISTRY`].
/// 3. Anything else: the raw tag, with no invented prose.
pub(super) fn feature_label(f: &FaceFeature) -> FeatureLabel {
    let tag = f.tag;
    let font_defined = |generic: String| {
        (
            f.name.clone().unwrap_or(generic),
            f.tooltip.clone().unwrap_or_default(),
            true,
        )
    };
    let (name, what, offered) = match (stylistic_set(tag), character_variant(tag)) {
        (Some(n), _) => font_defined(format!("Stylistic set {n}")),
        (_, Some(n)) => font_defined(format!("Character variant {n}")),
        _ => match registered(tag) {
            Some(r) => (r.name.to_string(), r.what.to_string(), r.offered),
            None => (
                tag.to_string(),
                "Not a registered feature — the font's own tag".to_string(),
                false,
            ),
        },
    };
    let mut hover = format!("{name} ({tag})");
    if !what.is_empty() {
        hover.push_str(" — ");
        hover.push_str(&what);
    }
    // A declared-but-unnamed value is "Alternate 2", not a gap.
    let values = f
        .values
        .iter()
        .enumerate()
        .map(|(k, v)| v.clone().unwrap_or_else(|| format!("Alternate {}", k + 1)))
        .collect();
    FeatureLabel {
        name,
        hover,
        offered,
        values,
    }
}

/// A feature row's before → after in the layer's face, right-aligned in `slot`:
/// the sample from `specimen::sample` set without the feature and with it. A tag
/// with no sample shows the tag, unless the row's label already is it. `fonts`
/// moves when fonts land (`EditorSession::shaped`).
pub(super) fn feature_row_sample(
    ui: &egui::Ui,
    slot: egui::Rect,
    subject: &TypeSubject,
    tag: Tag,
    name: &str,
    fonts: u64,
) {
    if !ui.is_rect_visible(slot) {
        return;
    }
    let painter = ui.painter_at(slot);
    let Some((sample, _)) = specimen::sample(tag) else {
        if name != tag.as_str() {
            painter.text(
                slot.right_center(),
                egui::Align2::RIGHT_CENTER,
                tag.as_str(),
                egui::FontId::monospace(ui::CAPTION_PT),
                theme::text::faint(),
            );
        }
        return;
    };
    let ctx = ui.ctx();
    let ppp = ctx.pixels_per_point();
    let style = subject.char_style();
    let on = style
        .features
        .iter()
        .find(|f| f.tag == tag)
        .map_or(1, |f| f.value.max(1));
    let ink = color_bytes(theme::text::muted());
    let side = |value: u16| {
        let features = specimen::with_feature(&style.features, tag, value);
        let key = specimen::row_sample_key(style, sample, &features, ink, ppp, fonts);
        let id = egui::Id::unique(("type-feature-sample", tag, value));
        ui::tile_image(ctx, id, key, || {
            specimen::draw_row_sample(style, sample, features, FEATURE_SAMPLE_PX, ink, ppp)
        })
    };
    let (off, after) = (side(0), side(on));
    let arrow = painter.layout_no_wrap(
        "\u{2192}".to_owned(),
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::faint(),
    );
    let gap = 3.0;
    let mut x = slot.right();
    for (k, img) in [after, off].iter().enumerate() {
        let size = img.size * (slot.height() / img.size.y.max(1.0)).min(1.0);
        x -= size.x;
        let at = egui::Rect::from_min_size(egui::pos2(x, slot.center().y - size.y / 2.0), size);
        painter.image(
            img.texture.id(),
            at,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        if k == 0 {
            x -= gap + arrow.size().x;
            let y = slot.center().y - arrow.size().y / 2.0;
            painter.galley(egui::pos2(x, y), arrow.clone(), theme::text::faint());
            x -= gap;
        }
    }
}
