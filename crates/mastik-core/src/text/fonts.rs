//! Fonts: the per-thread shaping engine, the bundled Inter faces, registering and
//! evicting the app's families, and the metadata the Font tab builds itself from.

use super::*;

/// The two bundled Inter variable fonts (OFL, see `assets/fonts/OFL.txt`). One
/// covers the whole upright weight axis, the other italic. Always registered as
/// the default family and the fallback for any unknown `font_family`.
pub(super) static INTER_UPRIGHT: &[u8] = include_bytes!("../../assets/fonts/Inter-Variable.ttf");
pub(super) static INTER_ITALIC: &[u8] =
    include_bytes!("../../assets/fonts/Inter-Italic-Variable.ttf");

/// The bundled Inter faces' bytes, upright then italic — for a page that has to
/// shape type as the canvas does without the family installed.
pub fn bundled_inter() -> [&'static [u8]; 2] {
    [INTER_UPRIGHT, INTER_ITALIC]
}

/// Register font data (a `.ttf`/`.otf`) with the shaping engine on the current
/// thread, returning the family name(s) it contains.
///
/// Registration is per-thread (the engine is thread-local), so the app registers on
/// the thread it renders and measures on.
pub fn register_fonts(bytes: Vec<u8>) -> Vec<String> {
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let registered = engine
            .font_cx
            .collection
            .register_fonts(Blob::from(bytes), None);
        registered
            .iter()
            .filter_map(|(id, _)| {
                engine
                    .font_cx
                    .collection
                    .family_name(*id)
                    .map(str::to_string)
            })
            .collect()
    })
}

/// [`register_fonts`] under `family` instead of the name the font gives itself —
/// how a subset face is kept apart from its family's other files
/// (`fallback_fonts::subset_alias`). Returns whether anything registered.
pub fn register_fonts_as(bytes: Vec<u8>, family: &str) -> bool {
    let blob = Blob::from(bytes);
    let id = blob.id();
    let registered = ENGINE.with(|engine| {
        engine.borrow_mut().font_cx.collection.register_fonts(
            blob,
            Some(parley::fontique::FontInfoOverride {
                family_name: Some(family),
                ..Default::default()
            }),
        )
    });
    if registered.is_empty() {
        return false;
    }
    if let Ok(mut aliases) = ALIASES.lock() {
        aliases.insert(id, Arc::from(family));
    }
    true
}

/// The family each blob registered through [`register_fonts_as`] was given, by
/// blob id, so [`register_font_data`] on another thread names it the same way.
/// Process-wide: blob ids are, and the threads that need it never registered it.
static ALIASES: std::sync::LazyLock<std::sync::Mutex<HashMap<u64, Arc<str>>>> =
    std::sync::LazyLock::new(Default::default);

/// The family `font`'s file was registered under by [`register_fonts_as`], if it
/// was: what another engine shaping the same text registers it under.
pub fn font_alias(font: &FontData) -> Option<String> {
    let aliases = ALIASES.lock().ok()?;
    aliases.get(&font.data.id()).map(|f| f.to_string())
}

/// Whether `font` is one of the bundled Inter faces, which every engine holds.
pub fn is_bundled(font: &FontData) -> bool {
    let bytes = font.data.data();
    bundled_inter()
        .iter()
        .any(|b| std::ptr::eq(b.as_ptr(), bytes.as_ptr()) || *b == bytes)
}

/// [`register_fonts`] for faces a layout already holds, sharing their bytes.
///
/// A worker thread's engine holds only Inter, so one that shapes a document's
/// text again registers the document's faces (`Resolved::text_fonts`) first, or
/// every other family is laid out in Inter. A face registered under an alias is
/// registered under it again. Each blob registers once, whichever of its faces
/// are named: fontique registers every face of a collection file at once.
pub fn register_font_data(fonts: &[FontData]) {
    let aliases = ALIASES.lock().map(|a| a.clone()).unwrap_or_default();
    ENGINE.with(|engine| {
        let collection = &mut engine.borrow_mut().font_cx.collection;
        let mut seen = std::collections::HashSet::new();
        for font in fonts {
            if !seen.insert(font.data.id()) {
                continue;
            }
            let alias = aliases.get(&font.data.id());
            collection.register_fonts(
                font.data.clone(),
                alias.map(|family| parley::fontique::FontInfoOverride {
                    family_name: Some(family),
                    ..Default::default()
                }),
            );
        }
    });
}

/// Every font blob registered with this thread's shaping engine, once each (a
/// collection file once, not once per face), the bundled Inter left out: what a
/// worker hands to [`register_font_data`] to measure as this thread would,
/// families the document does not use yet included. In family-name order, the
/// same every run.
pub fn registered_font_data() -> Vec<FontData> {
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let bundled = engine.bundled;
        let collection = &mut engine.font_cx.collection;
        // Sorted: the collection's map is seeded per process, and a reader that
        // takes the first face covering a character must pick the same one each run.
        let mut names: Vec<String> = collection.family_names().map(str::to_owned).collect();
        names.sort();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for name in names {
            let Some(info) = collection
                .family_id(&name)
                .and_then(|id| collection.family(id))
            else {
                continue;
            };
            for font in info.fonts() {
                if let parley::fontique::SourceKind::Memory(blob) = font.source().kind()
                    && !bundled.contains(&blob.id())
                    && seen.insert(blob.id())
                {
                    out.push(FontData::new(blob.clone(), font.index()));
                }
            }
        }
        out
    })
}

/// Un-register every face of `family` from this thread's shaping engine; returns
/// whether anything was removed.
///
/// The counterpart to [`register_fonts`]: the picker registers a family per row, so
/// without eviction scrolling leaks. The family *name* survives with an empty face
/// list, which is why [`is_family_available`] asks about faces.
pub fn unregister_family(family: &str) -> bool {
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let collection = &mut engine.font_cx.collection;
        let Some(id) = collection.family_id(family) else {
            return false;
        };
        let Some(info) = collection.family(id) else {
            return false;
        };
        // Collected first: `unregister_font` rebuilds the face list on each call.
        let faces: Vec<_> = info
            .fonts()
            .iter()
            .map(|f| (f.width(), f.style(), f.weight()))
            .collect();
        let mut any = false;
        for (width, style, weight) in faces {
            any |= collection.unregister_font(id, width, style, weight);
        }
        any
    })
}

/// Whether `family` is registered with the shaping engine on this thread.
///
/// A document may reference a family the machine lacks; it renders via the Inter
/// fallback and the UI warns (§5.4a). Checks faces, not the name, which
/// `unregister_family` leaves behind empty.
pub fn is_family_available(family: &str) -> bool {
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let collection = &mut engine.font_cx.collection;
        let Some(id) = collection.family_id(family) else {
            return false;
        };
        collection
            .family(id)
            .is_some_and(|info| !info.fonts().is_empty())
    })
}

// ---------------------------------------------------------------------------
// Font metadata — what the Font tab builds itself from
// ---------------------------------------------------------------------------

/// One variable-font axis, as the panel needs to draw a row for it. Read from the
/// font, never from a table of our own.
#[derive(Clone, Debug, PartialEq)]
pub struct FontAxis {
    pub tag: Tag,
    pub min: f64,
    pub default: f64,
    pub max: f64,
    /// The axis's own name from the font's `name` table, falling back to the tag.
    pub name: String,
    /// `fvar`'s hidden flag — an axis the typeface asks not to be shown.
    pub hidden: bool,
}

impl FontAxis {
    /// One axis as a font's `fvar` table states it, with the range made usable.
    ///
    /// `fvar` is validated by nothing, so a reversed or `NaN` range would otherwise
    /// panic `f64::clamp` (also in release) on the next layout.
    pub(super) fn from_fvar(
        tag: Tag,
        min: f64,
        default: f64,
        max: f64,
        name: String,
        hidden: bool,
    ) -> Self {
        let (min, max) = ordered(min, max);
        Self {
            tag,
            min,
            default: default.clamp(min, max),
            max,
            name,
            hidden,
        }
    }

    /// `value` brought inside this axis's range.
    ///
    /// Not `f64::clamp`, which panics on `min > max`; the fields are `pub`.
    pub fn clamp(&self, value: f64) -> f64 {
        value
            .max(self.min.min(self.max))
            .min(self.min.max(self.max))
    }
}

/// `(low, high)` from a pair a font asserted was one, with a non-finite end
/// replaced by the other.
///
/// A reversed pair and a `NaN` end each panic `f64::clamp`, and `NaN` survives
/// `f64::min`/`max`, so ordering alone would not close it.
fn ordered(a: f64, b: f64) -> (f64, f64) {
    match (a.is_finite(), b.is_finite()) {
        (true, true) => (a.min(b), a.max(b)),
        (true, false) => (a, a),
        (false, true) => (b, b),
        (false, false) => (0.0, 0.0),
    }
}

/// One of a variable font's named instances — "Condensed Bold", "Display".
#[derive(Clone, Debug, PartialEq)]
pub struct NamedInstance {
    pub name: String,
    /// The axis values this instance stands for, in user units.
    pub coords: Vec<AxisSetting>,
    /// Whether the face this instance was read from is italic.
    ///
    /// Not derivable from `coords`: a family keeping italics in a second file (as
    /// bundled Inter does) has no `ital` axis, so only the face's style bit says so.
    pub italic: bool,
}

/// The variation axes of `family`'s default face, in `fvar` order.
///
/// Empty for a family with no variable face. Default face only, unlike
/// [`family_named_instances`]: a union across faces would draw rows for axes the
/// shaping face lacks.
pub fn family_axes(family: &str) -> Vec<FontAxis> {
    with_family_font(family, |font| {
        use skrifa::MetadataProvider as _;
        let axes = font.axes();
        axes.iter()
            .map(|axis| {
                let tag = Tag::new(axis.tag().to_be_bytes());
                FontAxis::from_fvar(
                    tag,
                    f64::from(axis.min_value()),
                    f64::from(axis.default_value()),
                    f64::from(axis.max_value()),
                    localized_name(font, axis.name_id()).unwrap_or_else(|| tag.to_string()),
                    axis.is_hidden(),
                )
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The named instances of **every** face in `family`, the default face's first.
///
/// Every face, because a variable family often ships upright and italic as two
/// files and the italic file's `fvar` names the italic cuts. Deduplicated by name
/// and slope, first face winning.
pub fn family_named_instances(family: &str) -> Vec<NamedInstance> {
    let mut out: Vec<NamedInstance> = Vec::new();
    // A set, not a scan of `out`: the instance count is the font file's to set.
    let mut seen: rustc_hash::FxHashSet<(String, bool)> = Default::default();
    for face in with_family_fonts(family, |font, italic| {
        use skrifa::MetadataProvider as _;
        let axes: Vec<Tag> = font
            .axes()
            .iter()
            .map(|a| Tag::new(a.tag().to_be_bytes()))
            .collect();
        font.named_instances()
            .iter()
            .filter_map(|instance| {
                let name = localized_name(font, instance.subfamily_name_id())?;
                let coords = instance
                    .user_coords()
                    .zip(axes.iter())
                    .map(|(v, tag)| AxisSetting::new(*tag, f64::from(v)))
                    .collect();
                Some(NamedInstance {
                    name,
                    coords,
                    italic,
                })
            })
            .collect::<Vec<_>>()
    }) {
        for instance in face {
            if seen.insert((instance.name.clone(), instance.italic)) {
                out.push(instance);
            }
        }
    }
    out
}

/// One entry in the family's variant list — what the panel's *variant* dropdown
/// offers. A variable family answers with its `fvar` named instances, a static one
/// with its faces.
#[derive(Clone, Debug, PartialEq)]
pub struct FontVariant {
    pub name: String,
    pub weight: u16,
    pub italic: bool,
    /// The axis values this variant stands for — empty for a static face, where
    /// weight and slope are the whole story.
    pub coords: Vec<AxisSetting>,
}

/// The cuts of `family` a picker should offer.
pub fn family_variants(family: &str) -> Vec<FontVariant> {
    let instances = family_named_instances(family);
    if !instances.is_empty() {
        return instances
            .into_iter()
            .map(|i| {
                // Weight and slope are lifted out of `coords` into the fields that
                // drive their dedicated controls.
                let weight = axis_of(&i.coords, WGHT).unwrap_or(400.0).round() as u16;
                // Italic is an `ital` axis, a pushed `slnt`, or an italic second face.
                let italic = i.italic
                    || axis_of(&i.coords, ITAL).is_some_and(|v| v > 0.5)
                    || axis_of(&i.coords, SLNT).is_some_and(|v| v.abs() > 0.5);
                let coords = i
                    .coords
                    .into_iter()
                    .filter(|a| !AXES_DRIVEN_ELSEWHERE.contains(&a.tag))
                    .collect();
                FontVariant {
                    name: i.name,
                    weight,
                    italic,
                    coords,
                }
            })
            .collect();
    }
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let collection = &mut engine.font_cx.collection;
        let Some(id) = collection.family_id(family) else {
            return Vec::new();
        };
        let Some(info) = collection.family(id) else {
            return Vec::new();
        };
        let mut out: Vec<FontVariant> = info
            .fonts()
            .iter()
            .map(|f| {
                let weight = f.weight().value().round().clamp(1.0, 1000.0) as u16;
                let italic = !matches!(f.style(), parley::style::FontStyle::Normal);
                FontVariant {
                    name: face_name(weight, italic),
                    weight,
                    italic,
                    coords: Vec::new(),
                }
            })
            .collect();
        ordered_cuts(&mut out);
        out
    })
}

/// A static family's cuts in the order the picker draws them, one per cut.
///
/// Uprights before italics, ascending weight, a cut registered twice offered once.
/// Lifted out of [`family_variants`] so it can be tested: no fixture holds a static
/// face.
pub(super) fn ordered_cuts(out: &mut Vec<FontVariant>) {
    out.sort_by_key(|v| (v.italic, v.weight));
    out.dedup_by(|a, b| a.weight == b.weight && a.italic == b.italic);
}

/// What `family` can do about weight and slope — what *Bold* and *Italic* choose
/// from ([`bold_step`], [`italic_step`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceOffer {
    /// [`family_variants`]: named instances, else the registered faces.
    pub variants: Vec<FontVariant>,
    /// The default face's `wght` axis, when it has one.
    pub wght: Option<FontAxis>,
    /// Whether an `ital` or `slnt` axis slopes the default face.
    pub slope_axis: bool,
}

impl FaceOffer {
    /// Read off the registered faces of `family`. Empty for a family core has
    /// not been handed, which the steps treat as "unknown", not "lacking".
    pub fn of(family: &str) -> Self {
        let axes = family_axes(family);
        FaceOffer {
            variants: family_variants(family),
            wght: axes.iter().find(|a| a.tag == WGHT).cloned(),
            slope_axis: axes.iter().any(|a| a.tag == ITAL || a.tag == SLNT),
        }
    }

    fn is_unknown(&self) -> bool {
        self.variants.is_empty() && self.wght.is_none() && !self.slope_axis
    }
}

/// The weight at which *Bold* reads as on: semibold and up.
pub const BOLD_FROM: u16 = 600;

/// What *Bold* (`Ctrl+B`, the panel's toggle) writes over text at `weight` and
/// `italic`: the face to apply, or `None` when the family has nothing in that
/// direction.
///
/// On at [`BOLD_FROM`] and up, unless `mixed` (a selection of several weights
/// is made bold, never un-bolded). Off steps toward 400 and on toward 700: to
/// the variant of the same slope nearest the target in that direction, else
/// along `wght`. A mixed selection takes the variant nearest 700 whichever side
/// `weight`, its first run's, lies on. A family core knows nothing of gets the
/// bare weight.
pub fn bold_step(offer: &FaceOffer, weight: u16, italic: bool, mixed: bool) -> Option<FontVariant> {
    let on = weight >= BOLD_FROM && !mixed;
    let target: u16 = if on { 400 } else { 700 };
    let toward = |w: u16| mixed || if on { w < weight } else { w > weight };
    let bare = |w: u16| FontVariant {
        name: face_name(w, italic),
        weight: w,
        italic,
        coords: Vec::new(),
    };
    if offer.is_unknown() {
        return Some(bare(target));
    }
    let same_slope = offer.variants.iter().filter(|v| v.italic == italic);
    if let Some(v) = same_slope
        .filter(|v| toward(v.weight))
        .min_by_key(|v| v.weight.abs_diff(target))
    {
        return Some(v.clone());
    }
    let w = offer.wght.as_ref()?.clamp(f64::from(target)).round() as u16;
    toward(w).then(|| bare(w))
}

/// What *Italic* (`Ctrl+I`, the panel's toggle) writes over text at `weight` and
/// `italic`: the face to apply, or `None` when the family has no slope at all.
///
/// Prefers a variant of the other slope, nearest in weight; else the bare flag
/// when an `ital` or `slnt` axis can carry it ([`axis_settings`] leans `slnt`
/// itself). Upright is always reachable. A family core knows nothing of gets the
/// bare flag. Nothing is synthesized: a slanted copy of an upright face is not drawn.
pub fn italic_step(
    offer: &FaceOffer,
    weight: u16,
    italic: bool,
    mixed: bool,
) -> Option<FontVariant> {
    let target = !(italic && !mixed);
    if let Some(v) = offer
        .variants
        .iter()
        .filter(|v| v.italic == target)
        .min_by_key(|v| v.weight.abs_diff(weight))
    {
        return Some(v.clone());
    }
    (!target || offer.slope_axis || offer.is_unknown()).then(|| FontVariant {
        name: face_name(weight, target),
        weight,
        italic: target,
        coords: Vec::new(),
    })
}

fn axis_of(coords: &[AxisSetting], tag: Tag) -> Option<f64> {
    coords.iter().find(|a| a.tag == tag).map(|a| a.value)
}

/// The conventional name for a weight/slope pair — the CSS weight names, which
/// are what a font's own subfamily strings almost always say.
pub(super) fn face_name(weight: u16, italic: bool) -> String {
    let base = match weight {
        0..=149 => "Thin",
        150..=249 => "Extra Light",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "Semi Bold",
        650..=749 => "Bold",
        750..=849 => "Extra Bold",
        _ => "Black",
    };
    match (base, italic) {
        ("Regular", true) => "Italic".to_string(),
        (b, true) => format!("{b} Italic"),
        (b, false) => b.to_string(),
    }
}

/// One OpenType feature the face offers, plus whatever the font itself says
/// about it.
///
/// Only `ss01`–`ss20` and `cv01`–`cv99` are named by the font (a `FeatureParams`
/// table); every other tag's name belongs to the registry beside the panel. So
/// `None` means "the registry knows", not "unnamed".
#[derive(Clone, Debug, PartialEq)]
pub struct FaceFeature {
    pub tag: Tag,
    /// The font's own UI label (`ssXX`'s `UINameID`, `cvXX`'s `featUiLabelNameID`);
    /// `None` for other tags and NULL tables.
    pub name: Option<String>,
    /// `cvXX`'s `featUiTooltipTextNameID`, for a row's hover.
    pub tooltip: Option<String>,
    /// One entry per named value the `cvXX` feature declares, in value order:
    /// index `k` is `value = k + 1`. Empty for a plain on/off feature.
    ///
    /// Past one entry the feature is a 1..n choice ([`crate::FeatureSetting::value`]).
    pub values: Vec<Option<String>>,
}

/// The OpenType features `family`'s default face actually offers (`GSUB` and
/// `GPOS`), sorted by tag and de-duplicated.
///
/// Reads the default face ([`family_axes`]), so a feature only the italic face
/// carries is not offered; the panel curates what to show.
pub fn family_features(family: &str) -> Vec<FaceFeature> {
    with_family_font(family, |font| {
        use read_fonts::{TableProvider as _, tables::layout::FeatureList};
        let mut out: Vec<FaceFeature> = Vec::new();
        let mut seen: rustc_hash::FxHashSet<Tag> = Default::default();
        let mut collect = |list: Result<FeatureList<'_>, _>| {
            let Ok(list) = list else { return };
            for record in list.feature_records() {
                let tag = Tag::new(record.feature_tag().to_be_bytes());
                // A feature is listed once per script and language system; a
                // set, as the record count is the font file's to set.
                if !seen.insert(tag) {
                    continue;
                }
                out.push(
                    record
                        .feature(list.offset_data())
                        .ok()
                        .and_then(|f| feature_params(font, tag, &f))
                        .unwrap_or_else(|| FaceFeature {
                            tag,
                            name: None,
                            tooltip: None,
                            values: Vec::new(),
                        }),
                );
            }
        };
        collect(font.gsub().and_then(|t| t.feature_list()));
        collect(font.gpos().and_then(|t| t.feature_list()));
        out.sort_unstable_by_key(|f| f.tag);
        out
    })
    .unwrap_or_default()
}

/// The `FeatureParams` strings for a `ssXX` or `cvXX` tag, or `None`.
///
/// The tag gate is load bearing: read-fonts picks the params table from the first
/// two bytes of the tag, so `ssty` would be read as a stylistic set.
fn feature_params(
    font: &skrifa::FontRef<'_>,
    tag: Tag,
    feature: &read_fonts::tables::layout::Feature<'_>,
) -> Option<FaceFeature> {
    use read_fonts::tables::layout::FeatureParams;
    if crate::typography::stylistic_set(tag).is_none()
        && crate::typography::character_variant(tag).is_none()
    {
        return None;
    }
    let params = feature.feature_params()?.ok()?;
    let (name, tooltip, values) = match params {
        FeatureParams::StylisticSet(p) => (feature_string(font, p.ui_name_id()), None, Vec::new()),
        FeatureParams::CharacterVariant(p) => (
            feature_string(font, p.feat_ui_label_name_id()),
            feature_string(font, p.feat_ui_tooltip_text_name_id()),
            named_values(
                font,
                p.first_param_ui_label_name_id(),
                p.num_named_parameters(),
            ),
        ),
        // Unreachable past the tag gate above.
        FeatureParams::Size(_) => return None,
    };
    Some(FaceFeature {
        tag,
        name,
        tooltip,
        values,
    })
}

/// Run `f` against the raw bytes of every face in `family`, the default face
/// first, skipping any that will not load. `f`'s second argument is whether the
/// face is italic, from fontique's `FontInfo::style`.
fn with_family_fonts<T>(
    family: &str,
    mut f: impl FnMut(&skrifa::FontRef<'_>, bool) -> T,
) -> Vec<T> {
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let Some(id) = engine.font_cx.collection.family_id(family) else {
            return Vec::new();
        };
        let Some(info) = engine.font_cx.collection.family(id) else {
            return Vec::new();
        };
        // Copied out first: `load` needs `source_cache` mutably, a sibling of the collection.
        let mut fonts: Vec<_> = info.fonts().to_vec();
        // Moved rather than swapped, so the other faces keep their order.
        if info.default_font_index() < fonts.len() {
            let default = fonts.remove(info.default_font_index());
            fonts.insert(0, default);
        }
        fonts
            .iter()
            .filter_map(|font| {
                let blob = font.load(Some(&mut engine.font_cx.source_cache))?;
                let font_ref = skrifa::FontRef::from_index(blob.as_ref(), font.index()).ok()?;
                let italic = !matches!(font.style(), parley::style::FontStyle::Normal);
                Some(f(&font_ref, italic))
            })
            .collect()
    })
}

/// Run `f` against the raw bytes of `family`'s default face.
///
/// The blob is held only for the call, so callers return owned data.
fn with_family_font<T>(family: &str, f: impl FnOnce(&skrifa::FontRef<'_>) -> T) -> Option<T> {
    ENGINE.with(|engine| {
        let engine = &mut *engine.borrow_mut();
        let collection = &mut engine.font_cx.collection;
        let id = collection.family_id(family)?;
        let info = collection.family(id)?;
        let font = info.default_font()?.clone();
        let blob = font.load(Some(&mut engine.font_cx.source_cache))?;
        let font_ref = skrifa::FontRef::from_index(blob.as_ref(), font.index()).ok()?;
        Some(f(&font_ref))
    })
}

/// The `ParamUILabelNameID` strings of a `cvXX` feature, one per named value.
///
/// The ids run consecutively: `count` of them from `first`, in value order. An
/// entry is `None` independently of its neighbours; the length still says how many
/// values there are.
fn named_values(
    font: &skrifa::FontRef<'_>,
    first: skrifa::string::StringId,
    count: u16,
) -> Vec<Option<String>> {
    // Each name is a scan of the name table, and the count is the font's to set;
    // no real `cvXX` names anywhere near this many values.
    const MAX_NAMED_VALUES: u16 = 100;
    (0..count.min(MAX_NAMED_VALUES))
        .map(|k| {
            first
                .to_u16()
                .checked_add(k)
                .and_then(|id| feature_string(font, skrifa::string::StringId::new(id)))
        })
        .collect()
}

/// A `FeatureParams` string, or `None` when the font left the id NULL.
///
/// A NULL id is `0`, the copyright notice, so a plain [`localized_name`] would put
/// it in a tooltip. Feature name ids are 256..=32767.
fn feature_string(font: &skrifa::FontRef<'_>, id: skrifa::string::StringId) -> Option<String> {
    if !(256..=32767).contains(&id.to_u16()) {
        return None;
    }
    localized_name(font, id)
}

/// The English (or first) localized string for a `name` table id.
pub(super) fn localized_name(
    font: &skrifa::FontRef<'_>,
    id: skrifa::string::StringId,
) -> Option<String> {
    use skrifa::MetadataProvider as _;
    let strings = font.localized_strings(id);
    let english = strings
        .clone()
        .find(|s| s.language().is_some_and(|l| l.starts_with("en")));
    let chosen = english.or_else(|| font.localized_strings(id).next())?;
    let name: String = chosen.chars().collect();
    (!name.is_empty()).then_some(name)
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

/// Per-thread parley resources: the font collection (bundled faces plus whatever
/// the app registered) and reusable layout scratch space.
pub(super) struct Engine {
    pub(super) font_cx: FontContext,
    pub(super) layout_cx: LayoutContext<RunIndex>,
    /// The bundled family name (Inter) — default and last-resort fallback.
    pub(super) default_family: String,
    /// The ids of the bundled Inter blobs this engine registered itself, which
    /// [`registered_font_data`] leaves out: every thread's engine holds its own.
    pub(super) bundled: [u64; 2],
}

impl Engine {
    fn new() -> Self {
        // `system_fonts: false` backs up the disabled `system` feature.
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        let upright = Blob::from(INTER_UPRIGHT.to_vec());
        let italic = Blob::from(INTER_ITALIC.to_vec());
        let bundled = [upright.id(), italic.id()];
        let registered = collection.register_fonts(upright, None);
        let default_family = registered
            .first()
            .and_then(|(id, _)| collection.family_name(*id))
            .unwrap_or("Inter")
            .to_string();
        collection.register_fonts(italic, None);
        Self {
            font_cx: FontContext {
                collection,
                source_cache: SourceCache::default(),
            },
            layout_cx: LayoutContext::new(),
            default_family,
            bundled,
        }
    }
}

thread_local! {
    pub(super) static ENGINE: RefCell<Engine> = RefCell::new(Engine::new());
}
