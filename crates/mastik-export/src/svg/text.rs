//! Text in the file: the glyph outlines the canvas draws, or `<tspan>` runs a
//! viewer re-shapes, and each run's attributes.

use super::*;

/// A text node as the glyph outlines the canvas draws ([`ExportText::Outlines`]),
/// in `scene::paint_shape`'s text order: each run in its own colour or under every
/// fill, the strokes along the whole outline, then the decoration bands.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_outlined_text(
    out: &mut String,
    doc: &Document,
    node: &Node,
    res: &Resolved,
    id: NodeId,
    transform: Affine,
    opacity: f32,
    defs: &Defs,
    pad: &str,
) {
    let Some(layout) = res.text_layout(id) else {
        return;
    };
    let paint = mastik_core::paint_box::node_paint(doc, res, id)
        .unwrap_or_else(|| doc.resolved_paint(id, node.paint()));
    let fills: Vec<(usize, &Fill)> = visible_fills(&paint).collect();
    let strokes: Vec<(usize, &Stroke)> = visible_strokes(&paint).collect();
    // Black only for text with no ink at all; with a stroke the letters stay hollow.
    let black = Brush::Solid(Color::BLACK);
    let inks: Vec<(String, &Brush)> = match fills.is_empty() && strokes.is_empty() {
        true => vec![(String::new(), &black)],
        false => fills
            .iter()
            .map(|(i, f)| (format!("fill-{i}"), f.brush.drawn()))
            .collect(),
    };
    let inner = format!("{pad}  ");
    let _ = writeln!(
        out,
        "{pad}<g{}{}{}>",
        name_attr(node),
        transform_attr(transform),
        opacity_attr(opacity)
    );
    let fill_path = |out: &mut String, path: &BezPath, brush: &Brush, slot: &str| {
        if path.is_empty() {
            return;
        }
        let clip = framing_of(doc, node, res, id, brush).and_then(|f| f.clip);
        with_image_clip(out, clip, id, slot, &inner, |out, pad| {
            let _ = writeln!(
                out,
                r#"{pad}<path d="{d}"{fill}/>"#,
                d = path_d(path),
                fill = paint_attr("fill", brush, id, slot, defs),
            );
        });
    };
    for run in &layout.runs {
        let glyphs = mastik_core::text::run_outline(run);
        match run.color {
            Some(c) => fill_path(out, &glyphs, &Brush::Solid(c), ""),
            None => {
                for (slot, brush) in &inks {
                    fill_path(out, &glyphs, brush, slot);
                }
            }
        }
    }
    emit_strokes(out, doc, node, res, id, &inner, &strokes, defs);
    for ink in &layout.decorations {
        let band = mastik_render::scene::decoration_path(ink);
        let band = match &layout.warp {
            Some(warp) => warp.warp(&band),
            None => band,
        };
        // Its own colour, else the first ink only, as the canvas draws it.
        match ink.color {
            Some(c) => fill_path(out, &band, &Brush::Solid(c), ""),
            None => {
                let (slot, brush) = inks.first().map_or(("", &black), |(s, b)| (s.as_str(), *b));
                fill_path(out, &band, brush, slot);
            }
        }
    }
    let _ = writeln!(out, "{pad}</g>");
}

/// The family name the PDF's font database files a font file under besides its
/// own (`pdf::pdf_framed`), so a run naming it finds the very file that drew it.
pub(crate) fn face_alias((blob, index): mastik_core::text::FaceFile) -> String {
    format!("mastik-face-{blob}-{index}")
}

/// `name` as one entry of a CSS `font-family` list: bare when it is a run of
/// identifiers, as most family names are, else a quoted string. An unquoted
/// word that is not an identifier (the `3` of *Source Sans 3*) makes browsers
/// and usvg drop the whole list, and a bare `serif` names the generic family.
fn css_family(name: &str) -> String {
    let ident = |w: &str| {
        let rest = w.strip_prefix('-').unwrap_or(w);
        let part = |c: char| c == '_' || c.is_ascii_alphanumeric() || !c.is_ascii();
        rest.chars()
            .next()
            .is_some_and(|c| part(c) && !c.is_ascii_digit())
            && rest.chars().all(|c| c == '-' || part(c))
    };
    const KEYWORDS: [&str; 14] = [
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "math",
        "emoji",
        "fangsong",
        "inherit",
        "initial",
        "unset",
        "revert",
        "default",
    ];
    let words: Vec<&str> = name.split_whitespace().collect();
    let bare = !words.is_empty()
        && words.join(" ") == name
        && words.iter().all(|w| ident(w))
        && !KEYWORDS.iter().any(|k| name.eq_ignore_ascii_case(k));
    // Quoted with the mark the name does not hold, so an apostrophe needs no
    // escape, which an importer that only strips the quotes would keep.
    let escaped = name.replace('\\', "\\\\");
    match (bare, name.contains('\''), name.contains('"')) {
        (true, ..) => name.to_owned(),
        (false, false, _) => format!("'{escaped}'"),
        (false, true, false) => format!("\"{escaped}\""),
        (false, true, true) => format!("'{}'", escaped.replace('\'', "\\'")),
    }
}

/// One line's runs as `<tspan>`s. Naming faces ([`Defs::faces`]), a run is cut
/// wherever its face or file changes and names its file's [`face_alias`] ahead
/// of its family; otherwise neighbouring runs of one style are one `<tspan>`, so
/// a face change alone writes nothing.
pub(super) fn tspans(runs: &[mastik_core::text::ExportRun], defs: &Defs) -> String {
    type Face<'a> = (Option<&'a str>, Option<mastik_core::text::FaceFile>);
    let mut merged: Vec<(String, &mastik_core::TextStyle, Face)> = Vec::new();
    for run in runs {
        let face = if defs.faces {
            (run.face.as_deref(), run.file)
        } else {
            (None, None)
        };
        match merged.last_mut() {
            Some((text, style, f)) if **style == run.style && *f == face => {
                text.push_str(&run.text);
            }
            _ => merged.push((run.text.clone(), &run.style, face)),
        }
    }
    let mut out = String::new();
    for (text, style, (face, file)) in merged {
        let _ = write!(
            out,
            "<tspan{attrs}>{text}</tspan>",
            attrs = run_attrs(style, face, file, defs),
            text = escape_xml(&text),
        );
    }
    out
}

/// Everything one run's style contributes to its `<tspan>`: face, spacing and
/// decorations, the family named `face` when one is given ([`Defs::faces`]),
/// after `file`'s [`face_alias`] when one is given.
/// `agreed` resolves an underline disagreeing with a strikethrough on the same run.
pub(super) fn run_attrs(
    style: &mastik_core::TextStyle,
    face: Option<&str>,
    file: Option<mastik_core::text::FaceFile>,
    defs: &Defs,
) -> String {
    let mut out = String::new();
    let family = css_family(face.unwrap_or(&style.font_family));
    let family = match file {
        Some(file) => format!("{}, {family}", face_alias(file)),
        None => family,
    };
    let _ = write!(
        out,
        r#" font-family="{family}" font-size="{size}" font-weight="{weight}""#,
        family = escape_xml(&family).replace("&apos;", "'"),
        size = fmt(style.font_size),
        weight = style.weight,
    );
    if style.italic {
        out.push_str(r#" font-style="italic""#);
    }
    // Axes and features have no presentation attribute, so they ride CSS in `style`,
    // spelled as the code export spells them. A tag is any four printable bytes, so
    // it is quoted as a CSS string; the XML escape then leaves `'` raw.
    let tag = |t: &mastik_core::Tag| {
        format!(
            "'{}'",
            t.as_str().replace('\\', "\\\\").replace('\'', "\\'")
        )
    };
    let mut css = Vec::new();
    if !style.variations.is_empty() {
        let axes: Vec<String> = style
            .variations
            .iter()
            .map(|a| format!("{} {}", tag(&a.tag), fmt(a.value)))
            .collect();
        css.push(format!("font-variation-settings:{}", axes.join(", ")));
    }
    if !style.features.is_empty() {
        let tags: Vec<String> = style
            .features
            .iter()
            .map(|f| format!("{} {}", tag(&f.tag), f.value))
            .collect();
        css.push(format!("font-feature-settings:{}", tags.join(", ")));
    }
    let decoration = decoration_css(style);
    if let Some((_, refinements)) = &decoration {
        css.extend(refinements.iter().cloned());
    }
    if !css.is_empty() {
        let css = css.join(";");
        let attr = escape_xml(&css).replace("&apos;", "'");
        let _ = write!(out, r#" style="{attr}""#);
    }
    // An attribute, not a `dy`: a positioned `<tspan>` would read back as a node of
    // its own. Positive raises, as the model's does.
    let shift = style.baseline_shift.resolve(style.font_size);
    if shift != 0.0 {
        let _ = write!(out, r#" baseline-shift="{}""#, fmt(shift));
    }
    if let Some(lang) = &style.locale {
        let _ = write!(out, r#" xml:lang="{}""#, escape_xml(lang));
    }
    // A run's own ink overrides the `<text>`'s; `None` inherits. Alpha rides
    // `fill-opacity`.
    if let Some(c) = style.color {
        out.push_str(&solid_attr("fill", c, defs));
    }
    if !style.letter_spacing.is_zero() {
        let _ = write!(
            out,
            r#" letter-spacing="{}""#,
            fmt(style.letter_spacing.resolve(style.font_size))
        );
    }
    if !style.word_spacing.is_zero() {
        let _ = write!(
            out,
            r#" word-spacing="{}""#,
            fmt(style.word_spacing.resolve(style.font_size))
        );
    }
    if let Some((names, _)) = decoration {
        let _ = write!(out, r#" text-decoration="{names}""#);
    }
    out
}

/// A run's decorations: the lines, for the `text-decoration` presentation
/// attribute, and the refinements as CSS declarations, since SVG has no
/// presentation attribute for any of them and a browser drops one written as
/// an attribute. `None` with no decoration.
fn decoration_css(style: &mastik_core::TextStyle) -> Option<(String, Vec<String>)> {
    let names: Vec<&str> = [
        style.underline.map(|_| "underline"),
        style.strikethrough.map(|_| "line-through"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if names.is_empty() {
        return None;
    }
    let each: Vec<Decoration> = [style.underline, style.strikethrough]
        .into_iter()
        .flatten()
        .collect();
    let mut css = Vec::new();
    // Each is written only when every decoration on the run agrees (CSS gives an
    // element one colour, thickness and style).
    if let Some(c) = agreed(&each, |d| d.color).flatten() {
        // No `text-decoration-color-opacity` exists, so alpha rides in CSS Color
        // 4's eight-digit hex, only when not opaque.
        let rgba = c.to_rgba8();
        let hex = if rgba.a == 255 {
            format!("#{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b, rgba.a)
        };
        css.push(format!("text-decoration-color:{hex}"));
    }
    if let Some(t) = agreed(&each, |d| d.thickness).flatten() {
        // `px`: CSS's unitless length is invalid, unlike `letter-spacing`'s.
        // Floored as the canvas floors it (`core::text::decoration_ink`); the
        // model's clamp is not reached from the op layer, so this is load-bearing:
        // removing it fails `a_decorations_colour_thickness_and_style_are_exported`.
        css.push(format!(
            "text-decoration-thickness:{}px",
            fmt(t.resolve(style.font_size).max(0.0))
        ));
    }
    // Solid is CSS's initial value as well as ours; writing it is noise.
    if let Some(s) = agreed(&each, |d| d.style).filter(|s| *s != LineStyle::Solid) {
        css.push(format!("text-decoration-style:{}", line_style_css(s)));
    }
    // Skip-ink, only when switched off: CSS's initial `auto` is what the canvas does.
    // Read off the underline alone (it never applies to a `line-through`). `auto`
    // agrees in kind, not pixels; exactness would mean a `<path>` from
    // `DecorationInk::gaps`, at the cost of the `text-decoration-*` family.
    if style.underline.is_some_and(|d| !d.skip_ink) {
        css.push("text-decoration-skip-ink:none".into());
    }
    // `text-underline-offset` is underline-only, so a run with both decorations
    // drops it. The sign flips: ours is positive up from the baseline, CSS's
    // positive outward, so a stored `+2` exports as `-2px`.
    if style.strikethrough.is_none()
        && let Some(offset) = style.underline.and_then(|d| d.offset)
    {
        css.push(format!(
            "text-underline-offset:{}px",
            fmt(-offset.resolve(style.font_size))
        ));
    }
    Some((names.join(" "), css))
}

/// The value every decoration on one element agrees on, or `None` when they
/// disagree or there are none; `text-decoration-*` is element-scoped in CSS.
pub(super) fn agreed<T: PartialEq>(ds: &[Decoration], f: impl Fn(&Decoration) -> T) -> Option<T> {
    let mut values = ds.iter().map(f);
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// The CSS keyword for a line style; all four of ours are CSS keywords verbatim.
pub(super) fn line_style_css(s: LineStyle) -> &'static str {
    match s {
        LineStyle::Solid => "solid",
        LineStyle::Dashed => "dashed",
        LineStyle::Dotted => "dotted",
        LineStyle::Wavy => "wavy",
    }
}
